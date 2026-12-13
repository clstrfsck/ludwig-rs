//! The main Frame type that combines a Rope with marks and handles virtual space.

mod edit;
mod line_format;
mod motion;
pub(crate) mod params;
mod predicate;
mod search;
mod word;

pub use edit::{CaseMode, EditCommands};
pub use line_format::LineFormatCommands;
pub use motion::MotionCommands;
pub use predicate::PredicateCommands;
pub use search::SearchCommands;
pub use word::WordCommands;

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::ops::RangeBounds;

use ropey::Rope;

use crate::anchor::{Anchor, Edit, EditKind};
use crate::code::CompiledCode;
use crate::file_io::FileHandle;
use crate::marks::{MarkId, MarkSet};
use crate::position::Position;

/// Number of tab-stop slots (columns 0..=TAB_STOPS_LEN-1).
pub(crate) const TAB_STOPS_LEN: usize = 401;

/// Build the default tab-stop array: stops at every column where `col % 8 == 0`.
pub(crate) fn default_tab_stops() -> Vec<bool> {
    (0..TAB_STOPS_LEN).map(|i| i % 8 == 0).collect()
}

/// Options flags for a frame (EP `O=` sub-command).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrameOptions {
    pub auto_indent: bool, // O=I
    pub auto_wrap: bool,   // O=W
    pub newline: bool,     // O=N
}

/// Keyboard mode (EP `K=` sub-command). Global to the session, not per-frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyboardMode {
    Overtype,
    #[default]
    Insert,
    Command,
}

/// An editable text frame with support for virtual space and marks.
#[derive(Debug)]
pub struct Frame {
    /// The name of the frame.
    name: String,
    /// The underlying rope data structure.
    rope: Rope,
    /// All marks (including dot) in this frame.
    marks: MarkSet,
    /// Compiled code for the frame
    code: Option<CompiledCode>,
    /// Left margin column (0-based). Text should start at or after this column.
    pub left_margin: usize,
    /// Right margin: maximum line length. Lines should be at most this many characters.
    pub right_margin: usize,
    /// Frame to return to after ER (set by ED when switching to this frame).
    pub return_frame_name: Option<String>,
    /// Option flags (auto-indent, auto-wrap, newline).
    pub options: FrameOptions,
    /// Tab-stop bitmap, indexed by 0-based column (len = `TAB_STOPS_LEN`).
    pub tab_stops: Vec<bool>,
    /// Top scroll margin (rows from top of screen, default 0).
    pub margin_top: usize,
    /// Bottom scroll margin (rows from bottom of screen, default 0).
    pub margin_bottom: usize,
    /// Input file opened on this frame (FI / FE).
    pub input_file: Option<FileHandle>,
    /// Output file opened on this frame (FO / FE).
    pub output_file: Option<FileHandle>,
    /// Last non-empty reply given to V, used when a later V gets an empty
    /// reply (Go's `VerifyTpar`).
    pub verify_default: Option<String>,
}

impl Default for Frame {
    fn default() -> Self {
        Self::new("")
    }
}

impl fmt::Display for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.rope)
    }
}

// Constructors
impl Frame {
    /// Create a new empty frame with default parameters.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            rope: Rope::new(),
            marks: MarkSet::new(),
            code: None,
            left_margin: 0,
            right_margin: 80,
            return_frame_name: None,
            options: FrameOptions::default(),
            tab_stops: default_tab_stops(),
            margin_top: 0,
            margin_bottom: 0,
            input_file: None,
            output_file: None,
            verify_default: None,
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(name: &str, s: &str) -> Self {
        let mut r = Rope::from_str(s);
        if !s.is_empty() && !s.ends_with('\n') {
            r.insert_char(r.len_chars(), '\n');
        }
        Self {
            name: name.into(),
            rope: r,
            marks: MarkSet::new(),
            code: None,
            left_margin: 0,
            right_margin: 80,
            return_frame_name: None,
            options: FrameOptions::default(),
            tab_stops: default_tab_stops(),
            margin_top: 0,
            margin_bottom: 0,
            input_file: None,
            output_file: None,
            verify_default: None,
        }
    }
}

// Core Frame methods (used by command implementations)
impl Frame {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn dot(&self) -> Position {
        self.position_of(self.marks.dot())
    }

    /// Move dot. A line beyond the end of the frame is clamped to the last line.
    pub fn set_dot(&mut self, position: Position) {
        self.set_mark_at(MarkId::Dot, position);
    }

    pub fn get_mark(&self, id: MarkId) -> Option<Position> {
        self.marks.get(id).map(|anchor| self.position_of(anchor))
    }

    /// Create a new mark at the current dot position
    fn set_mark(&mut self, id: MarkId) {
        let dot = self.marks.dot();
        self.marks.set(id, dot.offset, dot.overhang);
    }

    /// Set a mark at a specific position. A line beyond the end of the frame
    /// is clamped to the last line.
    pub fn set_mark_at(&mut self, id: MarkId, pos: Position) {
        let (offset, overhang) = self.anchor_parts(pos);
        self.marks.set(id, offset, overhang);
    }

    /// Unset a mark
    pub fn unset_mark(&mut self, id: MarkId) {
        self.marks.unset(id);
    }

    /// Clear all text content and marks, leaving frame settings (margins, tab stops, etc.) intact.
    ///
    /// After this call the frame is equivalent to a freshly created empty frame with the
    /// same name and settings.  Dot is reset to (0, 0).
    pub fn clear_content(&mut self) {
        self.rope = Rope::new();
        self.marks = MarkSet::new();
        self.code = None;
    }

    /// Get the compiled code for the frame
    pub fn get_code(&self) -> Option<&CompiledCode> {
        self.code.as_ref()
    }

    /// Set the compiled code for the frame
    pub fn set_code(&mut self, code: CompiledCode) {
        self.code = Some(code);
    }

    /// Unset the compiled code for the frame
    pub fn clear_code(&mut self) {
        self.code = None;
    }

    /// Get the number of lines in the frame
    pub fn line_count(&self) -> usize {
        if self.rope.len_chars() == 0 {
            return 0;
        }
        self.rope.len_lines()
    }

    /// Get the content of a line as a `RopeSlice`, including the trailing newline.
    /// Returns `None` if the line index is out of range.
    pub fn line_content(&self, line: usize) -> Option<ropey::RopeSlice<'_>> {
        if line >= self.line_count() {
            return None;
        }
        Some(self.rope.line(line))
    }

    /// Get the length of a line excluding its newline character.
    /// Returns 0 if the line index is out of range.
    pub fn line_length_excluding_newline(&self, line: usize) -> usize {
        line_length_excluding_newline(&self.rope, line)
    }

    /// Get the length of a line excluding its newline character.
    /// Returns 0 if the line index is out of range.
    pub fn line_length_including_newline(&self, line: usize) -> usize {
        if line >= self.line_count() {
            return 0;
        }
        self.rope.line(line).len_chars()
    }

    /// Returns true if the specified line is empty or consists entirely of whitespace.
    /// Returns true if the line index is out of range.
    pub fn is_blank_line(&self, line: usize) -> bool {
        if line >= self.line_count() {
            return true;
        }
        self.rope.line(line).chars().all(char::is_whitespace)
    }

    /// Get a slice of the underlying data.
    /// FIXME: Come up with a better way of copying bits of rope around.
    pub fn slice<R>(&self, char_range: R) -> String
    where
        R: RangeBounds<usize>,
    {
        self.rope.slice(char_range).to_string()
    }

    /// Get the full text of the frame.
    /// FIXME: Come up with a better way of copying bits of rope around.
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// Iterate over the frame's lines, without their line breaks.
    ///
    /// The empty line after a final line break is not included, so `"a\nb\n"`
    /// and `"a\nb"` both yield `a`, `b`, and an empty frame yields nothing.
    /// These are the lines Ludwig writes when it saves the frame.
    pub fn text_lines(&self) -> impl Iterator<Item = Cow<'_, str>> {
        let len = self.rope.len_chars();
        let mut count = self.rope.len_lines();
        if len == 0 || matches!(self.rope.char(len - 1), '\n' | '\r') {
            count -= 1;
        }
        self.rope
            .lines()
            .take(count)
            .map(|line| without_line_break(line.into()))
    }

    /// Make `pos` real text by adding lines and padding its line with spaces.
    /// Marks keep their screen positions.
    fn materialize_virtual_space(&mut self, pos: Position) {
        let total_lines = self.rope.len_lines();
        if pos.line >= total_lines {
            let len = self.rope.len_chars();
            let mut tail = String::new();
            if len > 0 && !matches!(self.rope.char(len - 1), '\n' | '\r') {
                tail.push('\n');
            }
            tail.push_str(&"\n".repeat(pos.line - total_lines + 1));
            // Nothing follows the end of the rope, so no anchor needs to move.
            self.rope.insert(len, &tail);
        }

        let line_len = self.line_length_excluding_newline(pos.line);
        if pos.column > line_len {
            let line_end = self.rope.line_to_char(pos.line) + line_len;
            let padding = " ".repeat(pos.column - line_len);
            self.splice(line_end, 0, &padding, EditKind::Padding);
        }
    }

    /// Insert text at a specific position.
    ///
    /// If the position is in virtual space, materializes the space first.
    /// Marks at or after the position move with the text that follows them.
    pub fn insert_at(&mut self, pos: Position, text: &str) {
        if text.is_empty() {
            return;
        }
        self.materialize_virtual_space(pos);
        let char_idx = self.to_char_index(&pos);
        self.splice(char_idx, 0, text, EditKind::Text);
    }

    /// Append text deleted from another frame, the way the OOPS frame keeps it.
    ///
    /// The text goes in front of the empty line after the frame's text, followed by
    /// a line break if it doesn't end with one. `=` is left at the start of the
    /// appended text, and dot and `%` at its end.
    pub fn append_deleted(&mut self, text: &str) {
        let mut start = self.rope.len_chars();
        if start > 0 && !matches!(self.rope.char(start - 1), '\n' | '\r') {
            self.splice(start, 0, "\n", EditKind::Text);
            start += 1;
        }
        let mut appended = text.to_string();
        if !appended.ends_with(['\n', '\r']) {
            appended.push('\n');
        }
        let first = self.char_position(start);
        let end = end_of_text(first, text);
        self.splice(start, 0, &appended, EditKind::Text);
        self.set_mark_at(MarkId::Equals, first);
        self.set_dot(end);
        self.set_mark(MarkId::Modified);
    }

    /// Insert whole lines in front of the line dot is on. `text` must end with
    /// a line break. `=` is left at the start of the first inserted line, and
    /// dot and `%` at the start of the line dot was on.
    pub fn inject_lines(&mut self, text: &str) {
        let start = self.to_char_index(&Position::new(self.dot().line, 0));
        let first = self.char_position(start);
        let end = end_of_text(first, text);
        self.splice(start, 0, text, EditKind::Text);
        self.set_mark_at(MarkId::Equals, first);
        self.set_dot(end);
        self.set_mark(MarkId::Modified);
    }

    /// Insert `count` copies of `text` at dot. `=` is left at the start of the
    /// inserted text and dot at its end; `%` is set at the end only if
    /// something was inserted.
    pub fn insert_copies(&mut self, text: &str, count: usize) {
        let start = self.dot();
        for _ in 0..count {
            self.insert(text);
        }
        self.set_mark_at(MarkId::Equals, start);
        if count > 0 && !text.is_empty() {
            self.set_mark(MarkId::Modified);
        }
    }

    /// Insert text at the current dot position.
    ///
    /// If dot is in virtual space, materializes the space first.
    /// Updates all marks appropriately.
    /// Dot ends up at the end of the inserted text.
    fn insert(&mut self, text: &str) {
        self.insert_at(self.dot(), text);
    }

    /// Overtype (replace) text at the current dot position.
    ///
    /// This replaces existing characters with the new text.
    /// If dot is in virtual space, materializes the space first.
    /// If the text extends beyond the line, the extra characters are inserted.
    fn overtype(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }

        let pos = self.dot();

        // Materialize virtual space if needed
        self.materialize_virtual_space(pos);

        // Figure out how many characters we can replace on this line
        let line_len = self.line_length_excluding_newline(pos.line);
        let chars_after_cursor = line_len.saturating_sub(pos.column);

        // Count chars in text (handling multi-line text)
        let first_line_chars = Self::first_line_length(text);
        let chars_to_replace = first_line_chars.min(chars_after_cursor);

        let (pos, to_insert) = if chars_to_replace > 0 {
            let overwrite_position = self.to_char_index(&pos);
            self.splice(
                overwrite_position,
                chars_to_replace,
                &text[..chars_to_replace],
                EditKind::Overwrite,
            );
            // Dot moves to the end of the overwritten part
            let new_dot = Position::new(pos.line, pos.column + chars_to_replace);
            self.set_dot(new_dot);
            (new_dot, &text[chars_to_replace..])
        } else {
            (pos, text)
        };

        // Now insert the text
        self.insert_at(pos, to_insert);
    }

    /// Delete text from `from` to `to` (exclusive).
    ///
    /// Positions are clamped to actual text (virtual space is ignored).
    /// Updates all marks appropriately.
    pub fn delete(&mut self, from: Position, to: Position) -> bool {
        self.remove(from, to).is_some()
    }

    /// Delete the text between two positions, given in either order, and return it.
    /// Returns `None`, changing nothing, if the range holds no real text.
    pub fn remove(&mut self, from: Position, to: Position) -> Option<String> {
        let (from, to) = if from <= to { (from, to) } else { (to, from) };
        if self.clamp_to_text(&from) == self.clamp_to_text(&to) {
            return None;
        }
        self.materialize_virtual_space(from);
        let clamp_to = self.clamp_to_text(&to);
        let from_idx = self.to_char_index(&from);
        let to_idx = self.to_char_index(&clamp_to);
        let removed = self.slice(from_idx..to_idx);
        self.splice(from_idx, to_idx - from_idx, "", EditKind::Text);
        Some(removed)
    }

    /// Delete all of the frame's text and return it, ending with a line break
    /// if there was any text. Marks collapse to the start of the frame.
    pub fn take_text(&mut self) -> String {
        let len = self.rope.len_chars();
        if len == 0 {
            return String::new();
        }
        let mut text = self.slice(0..len);
        self.splice(0, len, "", EditKind::Text);
        if !text.ends_with(['\n', '\r']) {
            text.push('\n');
        }
        self.set_mark_at(MarkId::Modified, Position::new(0, 0));
        text
    }

    fn first_line_length(text: &str) -> usize {
        text.find(['\r', '\n']).unwrap_or(text.len())
    }

    /// Replace `old_len` chars at rope index `start` with `text`, moving marks
    /// as `kind` directs.
    ///
    /// After a text or overwrite edit, the lines it touched lose their
    /// trailing spaces, as no line in Ludwig ends in a space.
    fn splice(&mut self, start: usize, old_len: usize, text: &str, kind: EditKind) {
        self.rope.remove(start..start + old_len);
        self.rope.insert(start, text);
        let new_len = text.chars().count();
        self.marks.apply(
            &Edit {
                start,
                old_len,
                new_len,
            },
            kind,
        );
        if kind != EditKind::Padding {
            let first = self.rope.char_to_line(start);
            let last = self.rope.char_to_line(start + new_len);
            for line in (first..=last).rev() {
                self.trim_line_end(line);
            }
        }
    }

    /// Turn the spaces at the end of `line` into virtual space. Marks keep
    /// their screen columns.
    fn trim_line_end(&mut self, line: usize) {
        let len = self.line_length_excluding_newline(line);
        if len == 0 {
            return;
        }
        let line_start = self.rope.line_to_char(line);
        let line_end = line_start + len;
        let mut spaces = 0;
        while spaces < len && self.rope.char(line_end - 1 - spaces) == ' ' {
            spaces += 1;
        }
        if spaces == 0 {
            return;
        }
        let start = line_start + len - spaces;
        self.rope.remove(start..start + spaces);
        self.marks.apply(
            &Edit {
                start,
                old_len: spaces,
                new_len: 0,
            },
            EditKind::Padding,
        );
    }

    fn anchor_parts(&self, pos: Position) -> (usize, usize) {
        let line = pos.line.min(self.rope.len_lines().saturating_sub(1));
        let line_len = self.line_length_excluding_newline(line);
        let real = pos.column.min(line_len);
        (self.rope.line_to_char(line) + real, pos.column - real)
    }

    fn char_position(&self, char_idx: usize) -> Position {
        let line = self.rope.char_to_line(char_idx);
        Position::new(line, char_idx - self.rope.line_to_char(line))
    }

    fn position_of(&self, anchor: Anchor) -> Position {
        let offset = anchor.offset.min(self.rope.len_chars());
        let line = self.rope.char_to_line(offset);
        let column = offset - self.rope.line_to_char(line);
        Position::new(line, column + anchor.overhang)
    }

    fn mark_positions(&self) -> HashMap<MarkId, Position> {
        self.marks
            .iter()
            .map(|(id, anchor)| (id, self.position_of(anchor)))
            .collect()
    }

    /// Convert this position to a char index in the rope.
    ///
    /// If the position is in virtual space, this returns the index at the
    /// end of the line (or end of the document if beyond the last line).
    pub fn to_char_index(&self, pos: &Position) -> usize {
        let total_lines = self.rope.len_lines();

        // Clamp line to valid range
        let line = pos.line.min(total_lines.saturating_sub(1));
        let line_start = self.rope.line_to_char(line);
        let line_len = self.line_length_excluding_newline(line);

        // Clamp column to actual line length
        let column = pos.column.min(line_len);

        line_start + column
    }

    /// Build a [`crate::pattern::MatchCtx`] for the given line.
    ///
    /// Returns `None` if `line_idx` is out of range.
    pub fn make_match_ctx(&self, line_idx: usize) -> Option<crate::pattern::MatchCtx> {
        if line_idx >= self.line_count() {
            return None;
        }
        let line_chars: Vec<char> = self
            .rope
            .line(line_idx)
            .chars()
            .filter(|&c| c != '\n' && c != '\r')
            .collect();
        Some(crate::pattern::MatchCtx {
            line: line_chars,
            dot_col: self.dot().column,
            left_margin: self.left_margin,
            right_margin: self.right_margin.saturating_sub(1),
            line_idx,
            marks: self.mark_positions(),
        })
    }

    /// Clamp this position to be within the actual text (no virtual space).
    pub fn clamp_to_text(&self, pos: &Position) -> Position {
        let total_lines = self.rope.len_lines();

        if total_lines == 0 {
            return Position::zero();
        }

        let line = pos.line.min(total_lines.saturating_sub(1));
        let line_len = self.line_length_excluding_newline(line);
        let column = pos.column.min(line_len);

        Position::new(line, column)
    }
}

/// Get the length of a line excluding any trailing newline character.
/// Where `text` ends if inserted at `start`, counting line breaks as the rope
/// does.
fn end_of_text(start: Position, text: &str) -> Position {
    let rope = Rope::from_str(text);
    let last = rope.len_lines() - 1;
    let tail = rope.line(last).len_chars();
    if last == 0 {
        Position::new(start.line, start.column + tail)
    } else {
        Position::new(start.line + last, tail)
    }
}

pub(crate) fn line_length_excluding_newline(rope: &Rope, line: usize) -> usize {
    if line >= rope.len_lines() {
        return 0;
    }

    let line_slice = rope.line(line);
    let mut len = line_slice.len_chars();
    if len > 0 && line_slice.char(len - 1) == '\n' {
        len -= 1;
    }
    if len > 0 && line_slice.char(len - 1) == '\r' {
        len -= 1;
    }
    len
}

/// Global registry of all frames, keyed by UPPERCASE name.
pub(crate) struct FrameRegistry {
    frames: HashMap<String, Frame>,
}

impl Default for FrameRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameRegistry {
    pub(crate) fn new() -> Self {
        Self {
            frames: HashMap::new(),
        }
    }

    /// Insert or replace a frame by name
    pub(crate) fn insert(&mut self, name: String, frame: Frame) {
        self.frames.insert(name, frame);
    }

    /// Look up a frame by name
    pub(crate) fn get(&self, name: &str) -> Option<&Frame> {
        self.frames.get(name)
    }

    /// Mutable look-up by name
    pub(crate) fn get_mut(&mut self, name: &str) -> Option<&mut Frame> {
        self.frames.get_mut(name)
    }

    /// Test whether a frame exists.
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.frames.contains_key(name)
    }

    /// Remove a frame by name, returning it if it existed.
    pub(crate) fn remove(&mut self, name: &str) -> Option<Frame> {
        self.frames.remove(name)
    }

    /// Return all frame names (for iteration, e.g. fixing return pointers).
    pub(crate) fn names(&self) -> Vec<String> {
        self.frames.keys().cloned().collect()
    }

    pub fn sorted_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.frames.keys().map(String::as_str).collect();
        names.sort_unstable();
        names
    }
}

/// Remove one trailing line break (`\n`, `\r\n` or `\r`) from `line`.
fn without_line_break(line: Cow<'_, str>) -> Cow<'_, str> {
    match line {
        Cow::Borrowed(s) => Cow::Borrowed(strip_line_break(s)),
        Cow::Owned(mut s) => {
            let len = strip_line_break(&s).len();
            s.truncate(len);
            Cow::Owned(s)
        }
    }
}

fn strip_line_break(s: &str) -> &str {
    let s = s.strip_suffix('\n').unwrap_or(s);
    s.strip_suffix('\r').unwrap_or(s)
}

#[cfg(test)]
mod tests;
