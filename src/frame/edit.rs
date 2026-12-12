//! Text editing commands (insert, delete, overtype).

use crate::anchor::EditKind;
use crate::cmd_result::{CmdFailure, CmdResult};
use crate::lead_param::LeadParam;
use crate::marks::MarkId;
use crate::position::Position;
use crate::trail_param::TrailParam;

use super::Frame;

/// The case-change mode for the `*` command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseMode {
    Upper,
    Lower,
    Edit,
}

/// Commands for editing text in the frame.
pub trait EditCommands {
    /// Insert character(s) command.
    fn cmd_insert_char(&mut self, lead_param: LeadParam) -> CmdResult;

    /// Insert line(s) command.
    fn cmd_insert_line(&mut self, lead_param: LeadParam) -> CmdResult;

    /// Insert text command.
    fn cmd_insert_text(&mut self, lead_param: LeadParam, text: &TrailParam) -> CmdResult;

    /// Delete character(s) command (D). With a mark as the leading parameter, the
    /// deleted text is appended to `removed`.
    fn cmd_delete_char(&mut self, lead_param: LeadParam, removed: &mut String) -> CmdResult;

    /// Overtype text command.
    fn cmd_overtype_text(&mut self, lead_param: LeadParam, text: &TrailParam) -> CmdResult;

    /// Split line command.
    fn cmd_split_line(&mut self, lead_param: LeadParam) -> CmdResult;

    /// Case change command (*U, *L, *E).
    fn cmd_case_change(&mut self, lead_param: LeadParam, mode: CaseMode) -> CmdResult;

    /// Delete (kill) line(s) command (K), appending the deleted lines to `removed`.
    fn cmd_delete_line(&mut self, lead_param: LeadParam, removed: &mut String) -> CmdResult;

    /// Rubout (backspace) command (ZZ) in insert mode: delete the characters
    /// left of dot.
    fn cmd_rubout(&mut self, lead_param: LeadParam) -> CmdResult;

    /// Rubout command (ZZ) in overtype and command modes: replace the
    /// characters left of dot with spaces and move dot back over them. `=` is
    /// left at the old dot. Fails if there are fewer columns left of dot than
    /// the count.
    fn cmd_rubout_overtype(&mut self, lead_param: LeadParam) -> CmdResult;

    /// Swap line command (SW).
    fn cmd_swap_line(&mut self, lead_param: LeadParam) -> CmdResult;
}

impl EditCommands for Frame {
    fn cmd_insert_char(&mut self, lead_param: LeadParam) -> CmdResult {
        match lead_param {
            LeadParam::None | LeadParam::Plus => self.insert_chars(1, false),
            LeadParam::Pint(n) => self.insert_chars(n, false),
            LeadParam::Minus => self.insert_chars(1, true),
            LeadParam::Nint(n) => self.insert_chars(n, true),
            _ => CmdResult::Failure(CmdFailure::SyntaxError),
        }
    }

    fn cmd_insert_line(&mut self, lead_param: LeadParam) -> CmdResult {
        match lead_param {
            LeadParam::None | LeadParam::Plus => self.insert_lines(1, false),
            LeadParam::Pint(n) => self.insert_lines(n, false),
            LeadParam::Minus => self.insert_lines(1, true),
            LeadParam::Nint(n) => self.insert_lines(n, true),
            _ => CmdResult::Failure(CmdFailure::SyntaxError),
        }
    }

    fn cmd_insert_text(&mut self, lead_param: LeadParam, text: &TrailParam) -> CmdResult {
        match lead_param {
            LeadParam::None | LeadParam::Plus => self.cmd_ins_text(1, &text.content),
            LeadParam::Pint(n) => self.cmd_ins_text(n, &text.content),
            _ => CmdResult::Failure(CmdFailure::SyntaxError),
        }
    }

    fn cmd_delete_char(&mut self, lead_param: LeadParam, removed: &mut String) -> CmdResult {
        match lead_param {
            LeadParam::None | LeadParam::Plus => self.cmd_del_forward(1),
            LeadParam::Pint(n) => self.cmd_del_forward(n),
            LeadParam::Pindef => {
                let dot = self.dot();
                let line_len = self.line_length_excluding_newline(dot.line);
                self.cmd_del_forward(line_len.saturating_sub(dot.column))
            }
            LeadParam::Minus => self.cmd_del_backward(1),
            LeadParam::Nint(n) => self.cmd_del_backward(n),
            LeadParam::Nindef => self.cmd_del_backward(self.dot().column),
            LeadParam::Marker(id) => self.cmd_del_to_mark(id, removed),
        }
    }

    fn cmd_overtype_text(&mut self, lead_param: LeadParam, text: &TrailParam) -> CmdResult {
        match lead_param {
            LeadParam::None | LeadParam::Plus => self.cmd_ovr_text(1, &text.content),
            LeadParam::Pint(n) => self.cmd_ovr_text(n, &text.content),
            _ => CmdResult::Failure(CmdFailure::SyntaxError),
        }
    }

    fn cmd_split_line(&mut self, lead_param: LeadParam) -> CmdResult {
        if lead_param == LeadParam::None {
            let original_dot = self.dot();
            // We are not going to extend the line, so just clamp the dot to the actual text.
            let clamped_dot = self.clamp_to_text(&original_dot);
            self.set_dot(clamped_dot);
            self.insert_at(Position::new(clamped_dot.line, clamped_dot.column), "\n");
            self.set_mark(MarkId::Modified);
            self.set_mark_at(MarkId::Equals, original_dot);
            CmdResult::Success
        } else {
            CmdResult::Failure(CmdFailure::SyntaxError)
        }
    }

    fn cmd_case_change(&mut self, lead_param: LeadParam, mode: CaseMode) -> CmdResult {
        match lead_param {
            LeadParam::None | LeadParam::Plus => self.case_change_forward(1, mode),
            LeadParam::Pint(n) => self.case_change_forward(n, mode),
            LeadParam::Pindef => {
                let line_len = self.line_length_excluding_newline(self.dot().line);
                let count = line_len.saturating_sub(self.dot().column);
                self.case_change_forward(count, mode)
            }
            LeadParam::Minus => self.case_change_backward(1, mode),
            LeadParam::Nint(n) => self.case_change_backward(n, mode),
            LeadParam::Nindef => {
                let count = self.dot().column;
                self.case_change_backward(count, mode)
            }
            LeadParam::Marker(_) => CmdResult::Failure(CmdFailure::SyntaxError),
        }
    }

    fn cmd_rubout(&mut self, lead_param: LeadParam) -> CmdResult {
        // ZZ: Delete the character to the left of Dot (backspace).
        // Insert mode behavior: equivalent to -J D (move back, delete forward).
        match lead_param {
            LeadParam::None | LeadParam::Plus => self.cmd_del_backward(1),
            LeadParam::Pint(n) => self.cmd_del_backward(n),
            LeadParam::Pindef => self.cmd_del_backward(self.dot().column),
            _ => CmdResult::Failure(CmdFailure::SyntaxError),
        }
    }

    fn cmd_rubout_overtype(&mut self, lead_param: LeadParam) -> CmdResult {
        let dot = self.dot();
        let count = match lead_param {
            LeadParam::None | LeadParam::Plus => 1,
            LeadParam::Pint(n) => n,
            LeadParam::Pindef => dot.column,
            _ => return CmdResult::Failure(CmdFailure::SyntaxError),
        };
        if count > dot.column {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }
        let start = Position::new(dot.line, dot.column - count);
        // Virtual space already reads as spaces, so only real text is overtyped.
        let real_end = dot.column.min(self.line_length_excluding_newline(dot.line));
        if real_end > start.column {
            self.set_dot(start);
            self.overtype(&" ".repeat(real_end - start.column));
        }
        self.set_mark_at(MarkId::Equals, dot);
        self.set_dot(start);
        self.set_mark(MarkId::Modified);
        CmdResult::Success
    }

    fn cmd_delete_line(&mut self, lead_param: LeadParam, removed: &mut String) -> CmdResult {
        let dot = self.dot();
        let text_lines = self.line_count().saturating_sub(1);
        match lead_param {
            LeadParam::None | LeadParam::Plus => self.kill_lines_forward(1, removed),
            LeadParam::Pint(n) => self.kill_lines_forward(n, removed),
            LeadParam::Pindef => {
                self.kill_lines_forward(text_lines.saturating_sub(dot.line), removed)
            }
            LeadParam::Minus => self.kill_lines_backward(1, removed),
            LeadParam::Nint(n) => self.kill_lines_backward(n, removed),
            LeadParam::Nindef => self.kill_lines_backward(dot.line, removed),
            LeadParam::Marker(id) => match self.get_mark(id) {
                None => CmdResult::Failure(CmdFailure::MarkNotDefined),
                Some(mark) if mark.line < dot.line => {
                    self.kill_lines_backward(dot.line - mark.line, removed)
                }
                Some(mark) => self.kill_lines_forward(mark.line - dot.line, removed),
            },
        }
    }

    fn cmd_swap_line(&mut self, lead_param: LeadParam) -> CmdResult {
        let dot = self.dot();
        let num_lines = self.line_count();
        // The final line of the rope is the empty line after the text; it can't be moved.
        if dot.line + 1 >= num_lines {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }
        let before_line = match lead_param {
            LeadParam::None | LeadParam::Plus => Some(dot.line + 2),
            LeadParam::Pint(n) => Some(dot.line + 1 + n),
            LeadParam::Minus => dot.line.checked_sub(1),
            LeadParam::Nint(n) => dot.line.checked_sub(n),
            LeadParam::Pindef => Some(num_lines - 1),
            LeadParam::Nindef => Some(0),
            LeadParam::Marker(id) => match self.get_mark(id) {
                Some(mark) => Some(mark.line),
                None => return CmdResult::Failure(CmdFailure::MarkNotDefined),
            },
        };
        let Some(before_line) = before_line.filter(|&line| line < num_lines) else {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        };
        if before_line != dot.line && before_line != dot.line + 1 {
            let new_line = self.move_line_before(dot.line, before_line);
            self.set_dot(Position::new(new_line, dot.column));
            self.set_mark(MarkId::Modified);
        }
        self.unset_mark(MarkId::Equals);
        CmdResult::Success
    }
}

// Private implementation helpers for insertion
impl Frame {
    fn insert_lines(&mut self, count: usize, move_dot: bool) -> CmdResult {
        if count == 0 {
            return CmdResult::Success;
        }
        let original_dot = self.dot();
        let insert_pos = Position::new(original_dot.line, 0);
        self.insert_at(insert_pos, &"\n".repeat(count));
        self.set_mark(MarkId::Modified);
        self.set_mark_at(MarkId::Equals, original_dot);
        if !move_dot {
            // After insert_at, dot has been shifted down by count lines.
            // Reset it to the original position (now an empty inserted line).
            self.set_dot(Position::new(original_dot.line, original_dot.column));
        }
        CmdResult::Success
    }

    fn insert_chars(&mut self, count: usize, move_dot: bool) -> CmdResult {
        if count == 0 {
            return CmdResult::Success;
        }
        let original_dot = self.dot();
        self.insert(&" ".repeat(count));
        self.set_mark(MarkId::Modified);
        self.set_mark_at(MarkId::Equals, original_dot);
        if !move_dot {
            // Dot moves when the text is inserted, so we need to move it back.
            self.set_dot(original_dot);
        }
        CmdResult::Success
    }

    fn cmd_ins_text(&mut self, count: usize, text: &str) -> CmdResult {
        if count == 0 {
            return CmdResult::Success;
        }
        let last = self.dot();
        self.insert(&text.repeat(count));
        self.set_mark(MarkId::Modified);
        self.set_mark_at(MarkId::Equals, last);
        CmdResult::Success
    }
}

// Private implementation helpers for deletion
impl Frame {
    fn cmd_del_forward(&mut self, count: usize) -> CmdResult {
        if self.delete_forward(count) {
            self.set_mark(MarkId::Modified);
        }
        self.unset_mark(MarkId::Equals);
        CmdResult::Success
    }

    fn cmd_del_backward(&mut self, count: usize) -> CmdResult {
        let start_position = self.dot();
        if start_position.column < count {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }
        let final_dot = Position::new(
            start_position.line,
            start_position.column.saturating_sub(count),
        );
        if self.delete_backward(count) {
            self.set_mark_at(MarkId::Modified, final_dot);
        }
        self.unset_mark(MarkId::Equals);
        self.set_mark_at(MarkId::Dot, final_dot);
        CmdResult::Success
    }

    fn cmd_del_to_mark(&mut self, mark_id: MarkId, removed: &mut String) -> CmdResult {
        if let Some(mark_pos) = self.get_mark(mark_id) {
            let start = std::cmp::min(self.dot(), mark_pos);
            if let Some(text) = self.remove(self.dot(), mark_pos) {
                removed.push_str(&text);
                self.set_mark(MarkId::Modified);
            }
            // Dot always ends at the start of the range, even when the range
            // lay entirely in virtual space and nothing was removed.
            self.set_dot(start);
            self.unset_mark(MarkId::Equals);
            CmdResult::Success
        } else {
            CmdResult::Failure(CmdFailure::MarkNotDefined)
        }
    }

    /// Delete `count` characters forward from dot.
    fn delete_forward(&mut self, count: usize) -> bool {
        let from = self.dot();
        let to = Position::new(from.line, from.column + count);
        self.delete(from, to)
    }

    /// Delete `count` characters backward from dot.
    fn delete_backward(&mut self, count: usize) -> bool {
        let to = self.dot();
        let from = Position::new(to.line, to.column.saturating_sub(count));
        self.delete(from, to)
    }
}

// Private implementation helpers for overtyping
impl Frame {
    fn cmd_ovr_text(&mut self, count: usize, text: &str) -> CmdResult {
        if count == 0 {
            return CmdResult::Success;
        }
        let last = self.dot();
        self.overtype(&text.repeat(count));
        self.set_mark(MarkId::Modified);
        self.set_mark_at(MarkId::Equals, last);
        CmdResult::Success
    }
}

// Private implementation helpers for line deletion
impl Frame {
    /// Deletes `count` lines starting at dot's line. Dot keeps its column and lands on
    /// the line that followed them. Fails, changing nothing, if the range would include
    /// the empty line after the text, which can't be deleted.
    fn kill_lines_forward(&mut self, count: usize, removed: &mut String) -> CmdResult {
        if count == 0 {
            return CmdResult::Success;
        }
        let dot = self.dot();
        if dot.line.saturating_add(count) >= self.line_count() {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }
        self.delete_line_range(dot.line, dot.line + count - 1, removed);
        self.set_dot(dot);
        self.set_mark(MarkId::Modified);
        CmdResult::Success
    }

    /// Deletes the `count` lines above dot. Dot stays on its own line and keeps its column.
    fn kill_lines_backward(&mut self, count: usize, removed: &mut String) -> CmdResult {
        if count == 0 {
            return CmdResult::Success;
        }
        let dot = self.dot();
        if count > dot.line {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }
        self.delete_line_range(dot.line - count, dot.line - 1, removed);
        self.set_dot(Position::new(dot.line - count, dot.column));
        self.set_mark(MarkId::Modified);
        CmdResult::Success
    }

    /// Deletes lines `from_line` through `to_line` inclusive, appending them to
    /// `removed`. `to_line` must be before the last line of the rope.
    fn delete_line_range(&mut self, from_line: usize, to_line: usize, removed: &mut String) {
        if let Some(text) = self.remove(Position::new(from_line, 0), Position::new(to_line + 1, 0))
        {
            removed.push_str(&text);
        }
    }
}

// Private implementation helpers for swap line
impl Frame {
    /// Moves `source_line`, and the marks on it, in front of the line currently at
    /// `before_line`. Returns the moved line's new index.
    fn move_line_before(&mut self, source_line: usize, before_line: usize) -> usize {
        let riders: Vec<(MarkId, usize)> = self
            .mark_positions()
            .into_iter()
            .filter(|(_, pos)| pos.line == source_line)
            .map(|(id, pos)| (id, pos.column))
            .collect();

        let start = self.rope.line_to_char(source_line);
        let end = if source_line + 1 < self.line_count() {
            self.rope.line_to_char(source_line + 1)
        } else {
            self.rope.len_chars()
        };
        let source_text = self.rope.slice(start..end).to_string();
        self.splice(start, end - start, "", EditKind::Text);
        let dest_line = if before_line > source_line {
            before_line - 1
        } else {
            before_line
        };
        let dest_start = self.rope.line_to_char(dest_line);
        self.splice(dest_start, 0, &source_text, EditKind::Text);

        for (id, column) in riders {
            self.set_mark_at(id, Position::new(dest_line, column));
        }
        dest_line
    }
}

// Private implementation helpers for case change
impl Frame {
    fn case_change_forward(&mut self, count: usize, mode: CaseMode) -> CmdResult {
        if count == 0 {
            return CmdResult::Success;
        }
        let dot = self.dot();
        let line_len = self.line_length_excluding_newline(dot.line);
        // In virtual space or nothing to change
        if dot.column >= line_len {
            return CmdResult::Success;
        }
        let actual_count = count.min(line_len - dot.column);
        let line_start = self.rope.line_to_char(dot.line);
        let start_idx = line_start + dot.column;

        self.apply_case_change(start_idx, actual_count, dot.column, mode);

        let original_dot = dot;
        self.set_dot(Position::new(dot.line, dot.column + actual_count));
        self.set_mark(MarkId::Modified);
        self.set_mark_at(MarkId::Equals, original_dot);
        CmdResult::Success
    }

    fn case_change_backward(&mut self, count: usize, mode: CaseMode) -> CmdResult {
        if count == 0 {
            return CmdResult::Success;
        }
        let dot = self.dot();
        if dot.column == 0 {
            return CmdResult::Success;
        }
        let line_len = self.line_length_excluding_newline(dot.line);
        // Clamp dot to actual text for the purpose of the backward range
        let effective_col = dot.column.min(line_len);
        let actual_count = count.min(effective_col);
        let new_col = effective_col - actual_count;
        let line_start = self.rope.line_to_char(dot.line);
        let start_idx = line_start + new_col;

        self.apply_case_change(start_idx, actual_count, new_col, mode);

        let original_dot = dot;
        self.set_dot(Position::new(dot.line, new_col));
        self.set_mark(MarkId::Modified);
        self.set_mark_at(MarkId::Equals, original_dot);
        CmdResult::Success
    }

    /// Apply case change to `count` chars starting at rope index `start_idx`.
    /// `start_column` is the column of `start_idx` on its line (used for *E logic).
    fn apply_case_change(
        &mut self,
        start_idx: usize,
        count: usize,
        start_column: usize,
        mode: CaseMode,
    ) {
        // Collect the characters we need to change
        let chars: Vec<char> = self.rope.chars_at(start_idx).take(count).collect();

        let new_chars: Vec<char> = match mode {
            CaseMode::Upper => chars.iter().map(char::to_ascii_uppercase).collect(),
            CaseMode::Lower => chars.iter().map(char::to_ascii_lowercase).collect(),
            CaseMode::Edit => {
                // For *E: if preceding char is a letter → lowercase, else → uppercase.
                // The "preceding char" for position i is the result of changing position i-1.
                let mut result = Vec::with_capacity(count);
                let mut prev = if start_column > 0 {
                    // Get the character before the range
                    self.rope.char(start_idx - 1)
                } else {
                    ' ' // Before column 0, treat as non-letter
                };
                for &ch in &chars {
                    let new_ch = if prev.is_ascii_alphabetic() {
                        ch.to_ascii_lowercase()
                    } else {
                        ch.to_ascii_uppercase()
                    };
                    prev = new_ch;
                    result.push(new_ch);
                }
                result
            }
        };

        // Check if anything actually changed
        if chars == new_chars {
            return;
        }

        let new_str: String = new_chars.into_iter().collect();
        self.splice(start_idx, count, &new_str, EditKind::Overwrite);
    }
}

impl Frame {
    /// Wraps the dot's line when auto-wrap is on and the dot sits just past the
    /// right margin, in preparation for typing `next`.
    ///
    /// The line is split after the last space that lies right of the left
    /// margin, or at the right margin when no such space exists. A typed space
    /// splits at the right margin. Spaces left at the end of the first part are
    /// removed, and any text after the split moves to a new line starting at the
    /// indent column, with the dot keeping its place in that text.
    ///
    /// Returns `true` when `next` is a space, which the wrap consumes.
    pub fn wrap_at_right_margin(&mut self, next: char) -> bool {
        let dot = self.dot();
        let left = self.left_margin;
        let right = self.right_margin;
        if !self.options.auto_wrap || dot.column != right {
            return false;
        }
        let line_len = self.line_length_excluding_newline(dot.line);
        let mut line: Vec<char> = match self.line_content(dot.line) {
            Some(slice) => slice.chars().take(line_len).collect(),
            None => return false,
        };
        // Typed trailing spaces stay virtual, so the text can end short of the dot.
        line.resize(line_len.max(right), ' ');

        let consumed = next == ' ';
        let mut split = right;
        if !consumed {
            while split > left && line[split - 1] != ' ' {
                split -= 1;
            }
            if split <= left {
                split = right;
            }
        }
        let mut trim = split;
        while trim > 0 && line[trim - 1] == ' ' {
            trim -= 1;
        }

        let indent = if self.options.auto_indent {
            line.iter()
                .position(|ch| !ch.is_whitespace())
                .unwrap_or(left)
        } else {
            left
        };

        let moves_text = line_len > split;
        let delete_end = split.min(line_len);
        if trim < delete_end {
            self.delete(
                Position::new(dot.line, trim),
                Position::new(dot.line, delete_end),
            );
        }
        self.insert_at(Position::new(dot.line, trim), "\n");
        let new_line = dot.line + 1;
        if moves_text && indent > 0 {
            self.insert_at(Position::new(new_line, 0), &" ".repeat(indent));
        }
        self.set_dot(Position::new(new_line, indent + dot.column - split));
        self.set_mark(MarkId::Modified);
        consumed
    }
}
