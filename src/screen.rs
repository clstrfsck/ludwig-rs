//! Screen rendering for interactive mode.
//!
//! The [`Screen`] struct reads Frame state through public accessors and uses a
//! [`Terminal`] to render the visible portion of text. It uses a double-buffered
//! cell grid: render into `next`, diff against `current`, emit only changed
//! cells, then swap.
//!
//! [`Screen`] also implements the [`ScreenBackend`] trait for interactive use.
//! The [`BatchScreenBackend`] unit struct provides a no-op implementation for
//! batch mode. The interpreter dispatches window commands and output messages
//! through this trait so that both modes share a single execution path.

use std::io::{self, Write};

use crate::cell_buffer::CellBuffer;
use crate::code::CmdOp;
use crate::frame::Frame;
use crate::lead_param::LeadParam;
use crate::position::Position;
use crate::terminal::{TermSize, Terminal};
use crate::viewport::{FixupAction, Viewport, ViewportParams};

#[cfg(test)]
mod tests;

// ---------------------------------------------------------------------------
// ScreenBackend trait
// ---------------------------------------------------------------------------

/// Terminal details reported by `?terminal-...?` trailing-parameter enquiries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalInfo {
    /// Terminal type name.
    pub name: String,
    /// Width in columns.
    pub width: usize,
    /// Height in rows.
    pub height: usize,
}

/// The interface between the interpreter and the display layer.
///
/// Both batch mode ([`BatchScreenBackend`]) and interactive mode ([`Screen`])
/// implement this trait. The interpreter dispatches window commands and output
/// messages through it, keeping the execution path identical for both modes.
pub trait ScreenBackend {
    /// Number of visible text rows. Used for WF/WB distance calculations.
    fn text_height(&self) -> usize;

    /// Dispatch a window command.
    ///
    /// Returns `Some(new_dot)` if the command should reposition the dot cursor
    /// (WF/WB move dot forward/backward by N screen-heights). Returns `None`
    /// for commands that only affect the viewport (WT/WE/WM/WN/WL/WR) or for
    /// unrecognised/invalid lead params.
    fn handle_window_cmd(
        &mut self,
        op: CmdOp,
        lead: LeadParam,
        dot: Position,
        line_count: usize,
    ) -> Option<Position>;

    /// Emit a line of output text (SI listings, FT table, info messages, ...).
    ///
    /// In batch mode this writes directly to stdout. In interactive mode the
    /// line is buffered and displayed by `App` after execution completes.
    fn output_line(&mut self, msg: &str);

    /// Terminal details reported by `?terminal-...?` enquiries.
    ///
    /// The default is what the Go port reports in batch mode: no name,
    /// 80 columns and 4 rows.
    fn terminal_info(&self) -> TerminalInfo {
        TerminalInfo {
            name: String::new(),
            width: 80,
            height: 4,
        }
    }
}

// ---------------------------------------------------------------------------
// BatchScreenBackend
// ---------------------------------------------------------------------------

/// [`ScreenBackend`] implementation for batch mode.
///
/// All window commands are no-ops; output lines go directly to stdout.
pub struct BatchScreenBackend;

impl ScreenBackend for BatchScreenBackend {
    fn text_height(&self) -> usize {
        24 // conventional terminal height; exact value does not matter in batch
    }

    fn handle_window_cmd(
        &mut self,
        op: CmdOp,
        _lead: LeadParam,
        _dot: Position,
        _line_count: usize,
    ) -> Option<Position> {
        match op {
            // ZH: go to beginning of frame in batch mode
            CmdOp::Home => Some(Position::new(0, 0)),
            // All other window commands are no-ops in batch mode
            _ => None,
        }
    }

    fn output_line(&mut self, msg: &str) {
        let _ = writeln!(io::stdout(), "{msg}");
    }
}

// ---------------------------------------------------------------------------
// Screen
// ---------------------------------------------------------------------------

/// Marker text for end of file.
const EOF_MARKER: &str = "<End of File>";

enum RelativeToEOF {
    Before,
    At,
    After,
}

/// Manages screen rendering for interactive mode.
pub struct Screen {
    /// The viewport tracking visible region.
    pub viewport: Viewport,
    /// What is currently on the terminal screen.
    current: Box<CellBuffer>,
    /// What we are rendering into before diffing.
    next: Box<CellBuffer>,
    /// Number of bottom rows currently used for messages.
    pub msg_rows: usize,
    /// Output messages buffered during command execution; drained by `App` after
    /// each command via [`Screen::drain_messages`].
    pub messages: Vec<String>,
}

// --- ScreenBackend impl for Screen (interactive mode) ---

impl ScreenBackend for Screen {
    fn text_height(&self) -> usize {
        self.viewport.params.height.saturating_sub(self.msg_rows)
    }

    fn terminal_info(&self) -> TerminalInfo {
        TerminalInfo {
            name: std::env::var("TERM").unwrap_or_default(),
            width: self.viewport.params.width,
            height: self.viewport.params.height,
        }
    }

    fn handle_window_cmd(
        &mut self,
        op: CmdOp,
        lead: LeadParam,
        dot: Position,
        line_count: usize,
    ) -> Option<Position> {
        // Parse the repeat count from the lead param.
        let count: usize = match lead {
            LeadParam::None | LeadParam::Plus => 1,
            LeadParam::Pint(n) => n,
            LeadParam::Pindef => usize::MAX / 2, // effectively "to end"
            _ => return None,                    // invalid lead for window commands
        };

        let height = self.text_height();

        match op {
            CmdOp::Home => {
                // ZH: move dot to top-left corner of the visible viewport.
                Some(Position::new(self.viewport.top_line, self.viewport.offset))
            }
            CmdOp::WindowForward => {
                let new_line = dot
                    .line
                    .saturating_add(count.saturating_mul(height))
                    .min(line_count);
                Some(Position::new(new_line, dot.column))
            }
            CmdOp::WindowBackward => {
                let new_line = dot.line.saturating_sub(count.saturating_mul(height));
                Some(Position::new(new_line, dot.column))
            }
            CmdOp::WindowTop => {
                self.viewport.top_line = dot.line;
                None
            }
            CmdOp::WindowEnd => {
                self.viewport.top_line = dot.line.saturating_sub(height.saturating_sub(1));
                None
            }
            CmdOp::WindowMiddle => {
                self.viewport.top_line = dot.line.saturating_sub(height / 2);
                None
            }
            CmdOp::WindowNew => {
                self.invalidate();
                None
            }
            CmdOp::WindowLeft => {
                let scroll = count.min(self.viewport.offset);
                self.viewport.offset -= scroll;
                None
            }
            CmdOp::WindowRight => {
                self.viewport.offset = self.viewport.offset.saturating_add(count);
                None
            }
            CmdOp::WindowScroll => {
                // WS: scroll the viewport by count lines without moving dot.
                let count_signed: i64 = match lead {
                    LeadParam::None | LeadParam::Plus => 0,
                    LeadParam::Pint(n) => n as i64,
                    LeadParam::Nint(n) => -(n as i64),
                    LeadParam::Pindef => line_count as i64,
                    LeadParam::Nindef => -(line_count as i64),
                    _ => return None,
                };
                if count_signed > 0 {
                    self.viewport.top_line = self
                        .viewport
                        .top_line
                        .saturating_add(count_signed as usize)
                        .min(line_count);
                } else if count_signed < 0 {
                    self.viewport.top_line = self
                        .viewport
                        .top_line
                        .saturating_sub((-count_signed) as usize);
                }
                None // dot does not move
            }
            // WH (WindowSetHeight) and WU (WindowUpdate): no-op; the app calls
            // fixup after every command so the screen is always refreshed.
            _ => None,
        }
    }

    fn output_line(&mut self, msg: &str) {
        self.messages.push(msg.to_string());
    }
}

// --- Screen inherent methods ---

impl Screen {
    #[must_use]
    pub fn new(term_size: TermSize) -> Self {
        let height = term_size.height as usize;
        let width = term_size.width as usize;
        Self {
            viewport: Viewport::new(ViewportParams::new(height, width)),
            current: Box::new(CellBuffer::new(width, height)),
            next: Box::new(CellBuffer::new(width, height)),
            msg_rows: 0,
            messages: Vec::new(),
        }
    }

    /// Resize the screen (e.g. on terminal resize).
    pub fn resize(&mut self, term_size: TermSize) {
        let height = term_size.height as usize;
        let width = term_size.width as usize;
        self.viewport.resize(height, width);
        self.current.resize(width, height);
        self.next.resize(width, height);
        self.invalidate();
    }

    /// Invalidate the screen, forcing a full redraw on next diff.
    pub fn invalidate(&mut self) {
        self.current.clear();
    }

    /// Take all buffered output messages, clearing the internal buffer.
    pub fn drain_messages(&mut self) -> Vec<String> {
        std::mem::take(&mut self.messages)
    }

    /// Perform a fixup: ensure dot is visible and update the screen.
    pub fn fixup(&mut self, frame: &Frame, terminal: &mut dyn Terminal) {
        let dot = frame.dot();
        let line_count = frame.line_count();
        let text_height = self.text_height();

        // Temporarily adjust viewport height for fixup computation if messages visible
        let saved_height = self.viewport.params.height;
        self.viewport.params.height = text_height;
        let action = self
            .viewport
            .compute_fixup(dot.line, dot.column, line_count);
        self.viewport.params.height = saved_height;

        match &action {
            FixupAction::None => {}
            FixupAction::ScrollV(n) => {
                self.viewport.apply_fixup(&action);
                self.scroll_terminal(terminal, *n);
            }
            FixupAction::SlideH(_) | FixupAction::ScrollAndSlide { .. } => {
                self.viewport.apply_fixup(&action);
            }
            FixupAction::Redraw => {
                self.viewport.center_on(dot.line, dot.column, line_count);
            }
        }

        // Render into next buffer, diff, and swap
        self.render_and_flush(frame, terminal);

        // Position the cursor at dot
        self.position_cursor(frame, terminal);
        terminal.flush();
    }

    /// Full screen redraw: invalidate, render, diff, and flush.
    pub fn redraw(&mut self, frame: &Frame, terminal: &mut dyn Terminal) {
        self.render_and_flush(frame, terminal);
    }

    /// Render all visible lines into `next`, diff against `current`, emit changes, swap.
    fn render_and_flush(&mut self, frame: &Frame, terminal: &mut dyn Terminal) {
        let text_height = self.text_height();
        self.next.clear();
        for row in 0..text_height {
            self.render_line(frame, row);
        }
        // Preserve message rows in next buffer from current (messages are managed separately)
        let height = self.viewport.params.height;
        for row in text_height..height {
            self.next.copy_row_from(row, &self.current, row);
        }
        CellBuffer::diff(&self.current, &self.next, terminal);
        std::mem::swap(&mut self.current, &mut self.next);
    }

    /// Render a single screen row from the frame into the `next` buffer.
    fn render_line(&mut self, frame: &Frame, screen_row: usize) {
        let frame_line = self.viewport.top_line + screen_row;
        let offset = self.viewport.offset;
        let width = self.viewport.params.width;

        let content = self.build_line_content(frame, frame_line, offset, width);
        self.next.write_str(0, screen_row, &content);
    }

    /// Scroll the physical terminal and shift `current` to match.
    /// After this, `current` accurately reflects what is on the terminal,
    /// so the subsequent `render_and_flush` diff only emits newly revealed rows.
    fn scroll_terminal(&mut self, terminal: &mut dyn Terminal, amount: i32) {
        let text_height = self.text_height();

        if amount.unsigned_abs() as usize >= text_height {
            // Scroll exceeds screen - no point in terminal scroll, full diff will handle it
            return;
        }

        // Constrain scroll region to the text area if messages are visible
        if self.msg_rows > 0 {
            terminal.set_scroll_region(0, (text_height - 1) as u16);
        }

        if amount > 0 {
            terminal.scroll_up(amount as u16);
        } else {
            terminal.scroll_down((-amount) as u16);
        }

        if self.msg_rows > 0 {
            terminal.reset_scroll_region();
        }

        // Shift `current` the same way so it matches the terminal
        self.current.shift_rows(0, text_height, amount);
    }

    fn at_or_past_last_line(&self, frame: &Frame, line: usize) -> RelativeToEOF {
        let line_count = frame.line_count();

        if line_count == 0 {
            return if line == 0 {
                RelativeToEOF::At
            } else {
                RelativeToEOF::After
            };
        }

        let last_line = line_count - 1;

        if line < last_line {
            RelativeToEOF::Before
        } else if line == last_line {
            if frame.line_length_excluding_newline(last_line) == 0 {
                RelativeToEOF::At
            } else {
                RelativeToEOF::Before
            }
        } else if line == line_count {
            if frame.line_length_excluding_newline(last_line) != 0 {
                RelativeToEOF::At
            } else {
                RelativeToEOF::After
            }
        } else {
            RelativeToEOF::After
        }
    }

    /// Build the visible portion of a frame line as a string.
    pub(super) fn build_line_content(
        &self,
        frame: &Frame,
        frame_line: usize,
        offset: usize,
        width: usize,
    ) -> String {
        match self.at_or_past_last_line(frame, frame_line) {
            RelativeToEOF::Before => {}
            RelativeToEOF::At => return format!("{}   {}", EOF_MARKER, frame.name()),
            RelativeToEOF::After => return String::new(),
        }

        // Get the line content
        let line_len = frame.line_length_including_newline(frame_line);
        if offset >= line_len {
            return String::new(); // Entirely scrolled past
        }

        let slice = frame
            .line_content(frame_line)
            .expect("line index should be valid");
        let start_char = offset;
        let end_char = (offset + width).min(line_len);

        // Extract the visible portion
        let mut result = String::with_capacity(width);
        for ch in slice.chars().skip(start_char).take(end_char - start_char) {
            if ch == '\n' || ch == '\r' {
                break;
            }
            if ch == '\t' {
                // Expand tab to spaces (8-col tab stops)
                let col = result.len() + offset;
                let next_tab = ((col / 8) + 1) * 8;
                let spaces = next_tab - col;
                for _ in 0..spaces.min(width - result.len()) {
                    result.push(' ');
                }
            } else if ch.is_control() {
                // Show control chars as ^X
                result.push('^');
                if result.len() < width {
                    result.push((ch as u8 + b'@') as char);
                }
            } else {
                result.push(ch);
            }
            if result.len() >= width {
                break;
            }
        }

        result
    }

    /// Position the terminal cursor at the frame's dot position.
    fn position_cursor(&self, frame: &Frame, terminal: &mut dyn Terminal) {
        let dot = frame.dot();
        let col = dot.column.saturating_sub(self.viewport.offset) as u16;
        let row = dot.line.saturating_sub(self.viewport.top_line) as u16;
        terminal.move_cursor(col, row);
    }

    // --- Message display ---

    /// Show a message on the bottom line of the screen.
    pub fn show_message(&mut self, terminal: &mut dyn Terminal, msg: &str) {
        let height = self.viewport.params.height;
        let width = self.viewport.params.width;
        let row = height - 1;
        self.msg_rows = 1;

        // Write message into next buffer, diff, swap
        self.next.clear_row(row);
        self.next.write_str(0, row, &msg[..msg.len().min(width)]);
        // Copy all other rows from current
        for r in 0..row {
            self.next.copy_row_from(r, &self.current, r);
        }
        CellBuffer::diff(&self.current, &self.next, terminal);
        std::mem::swap(&mut self.current, &mut self.next);
        terminal.flush();
    }

    /// Update the message row content and position cursor at a given column.
    /// Used by `command_input` to keep the prompt line in sync with the cell buffer.
    pub fn update_message_row(
        &mut self,
        terminal: &mut dyn Terminal,
        content: &str,
        cursor_col: usize,
    ) {
        let height = self.viewport.params.height;
        let width = self.viewport.params.width;
        let row = height - 1;

        self.next.clear_row(row);
        self.next
            .write_str(0, row, &content[..content.len().min(width)]);
        // Copy all other rows from current
        for r in 0..row {
            self.next.copy_row_from(r, &self.current, r);
        }
        CellBuffer::diff(&self.current, &self.next, terminal);
        std::mem::swap(&mut self.current, &mut self.next);
        terminal.move_cursor(cursor_col as u16, row as u16);
        terminal.flush();
    }

    /// Return the screen row used for messages (bottom row).
    #[must_use]
    pub fn message_row(&self) -> u16 {
        (self.viewport.params.height - 1) as u16
    }

    /// Clear the message area. The next `render_and_flush` will overwrite the
    /// prompt on screen because `current` still holds the prompt text — the
    /// diff against the freshly rendered frame content emits every differing
    /// cell, including trailing spaces that erase leftover prompt characters.
    pub fn clear_message(&mut self, _frame: &Frame, _terminal: &mut dyn Terminal) {
        self.msg_rows = 0;
    }
}
