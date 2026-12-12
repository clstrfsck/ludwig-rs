//! Word processing commands: YA (word advance), YD (word delete), YS (line squeeze),
//! `"` (ditto up), `'` (ditto down).

use std::cmp::min;

use crate::cmd_result::{CmdFailure, CmdResult};
use crate::lead_param::LeadParam;
use crate::marks::MarkId;
use crate::position::Position;

use super::Frame;

/// Commands for word-level text processing.
pub trait WordCommands {
    /// YA: Move to the beginning of the Nth word.
    /// `0YA` = beginning of current word.
    /// `>YA` = beginning of next paragraph.
    /// `<YA` = beginning of current paragraph.
    fn cmd_word_advance(&mut self, lead_param: LeadParam) -> CmdResult;

    /// YD: Delete the same words that YA would advance over, appending the
    /// deleted text to `removed`.
    fn cmd_word_delete(&mut self, lead_param: LeadParam, removed: &mut String) -> CmdResult;

    /// AW: As YA, except that `>AW` moves to just past the last word of the
    /// current paragraph instead of to the start of the next paragraph.
    fn cmd_new_word_advance(&mut self, lead_param: LeadParam) -> CmdResult;

    /// DW: As YD, except that `>DW` deletes from the start of the current word
    /// to the end of the current paragraph.
    fn cmd_new_word_delete(&mut self, lead_param: LeadParam, removed: &mut String) -> CmdResult;

    /// YS: Squeeze multiple consecutive spaces into single spaces within lines.
    fn cmd_line_squeeze(&mut self, lead_param: LeadParam) -> CmdResult;

    /// Ditto Up ("): Copy character(s) from line above at current column.
    fn cmd_ditto_up(&mut self, lead_param: LeadParam, insert: bool) -> CmdResult;

    /// Ditto Down ('): Copy character(s) from line below at current column.
    fn cmd_ditto_down(&mut self, lead_param: LeadParam, insert: bool) -> CmdResult;
}

impl WordCommands for Frame {
    fn cmd_word_advance(&mut self, lead_param: LeadParam) -> CmdResult {
        match lead_param {
            LeadParam::None | LeadParam::Plus => self.word_advance_forward(1),
            LeadParam::Pint(0) => self.word_advance_backward(0),
            LeadParam::Pint(n) => self.word_advance_forward(n),
            LeadParam::Minus => self.word_advance_backward(1),
            LeadParam::Nint(n) => self.word_advance_backward(n),
            LeadParam::Pindef => self.word_advance_paragraph_forward(),
            LeadParam::Nindef => self.word_advance_paragraph_backward(),
            LeadParam::Marker(_) => CmdResult::Failure(CmdFailure::SyntaxError),
        }
    }

    fn cmd_word_delete(&mut self, lead_param: LeadParam, removed: &mut String) -> CmdResult {
        if matches!(lead_param, LeadParam::Marker(_)) {
            return CmdResult::Failure(CmdFailure::SyntaxError);
        }

        let original_dot = self.dot();

        // Step 1: Get to the start of the current word.
        // A single backward scan iteration that leaves dot at the beginning
        // of whatever word it's in.
        let word_start = match self.find_current_word_start(original_dot.line, original_dot.column)
        {
            Some((l, c)) => Position::new(l, c),
            None => return CmdResult::Failure(CmdFailure::OutOfRange),
        };

        // Step 2: Advance word(s) from word_start to find the deletion endpoint.
        let Some(advance_end) = self.find_word_delete_end(word_start, lead_param) else {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        };

        // Save advance_end column before any modification.
        // Used to re-establish the correct indentation if the deletion crossed a line.
        let advance_end_col = advance_end.column;

        // Step 3: Determine ordered deletion range.
        let (del_start, del_end) = if advance_end >= word_start {
            (word_start, advance_end)
        } else {
            (advance_end, word_start)
        };

        let start_line = del_start.line;
        let end_line = del_end.line;

        // Step 4: Delete text. If nothing is deleted (same position) treat as failure.
        let Some(text) = self.remove(del_start, del_end) else {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        };
        removed.push_str(&text);
        self.set_dot(del_start);

        // Step 5: If the deletion crossed a line boundary, re-insert the newline.
        // The indent reproduces the original indentation of the advance-end position.
        if start_line != end_line {
            let indent = " ".repeat(advance_end_col);
            self.insert(&format!("\n{indent}"));
        }

        // Step 6: Update marks.
        self.set_mark_at(MarkId::Equals, original_dot);
        self.set_mark(MarkId::Modified);

        CmdResult::Success
    }

    fn cmd_new_word_advance(&mut self, lead_param: LeadParam) -> CmdResult {
        match lead_param {
            LeadParam::Pindef => self.word_advance_paragraph_end(),
            _ => self.cmd_word_advance(lead_param),
        }
    }

    fn cmd_new_word_delete(&mut self, lead_param: LeadParam, removed: &mut String) -> CmdResult {
        match lead_param {
            LeadParam::Pindef => self.word_delete_to_paragraph_end(removed),
            _ => self.cmd_word_delete(lead_param, removed),
        }
    }

    fn cmd_line_squeeze(&mut self, lead_param: LeadParam) -> CmdResult {
        let (mut count, is_pindef) = match lead_param {
            LeadParam::Pindef => (usize::MAX, true),
            LeadParam::None | LeadParam::Plus => (1, false),
            LeadParam::Pint(n) => (n, false),
            _ => return CmdResult::Failure(CmdFailure::SyntaxError),
        };

        // Pre-check (for non-pindef, non-zero count): verify that `count` consecutive
        // non-empty lines exist starting from dot.line, and that a line follows the
        // last one (needed to advance dot after processing).
        if !is_pindef && count > 0 {
            let start_line = self.dot().line;
            for i in 0..count {
                let check_line = start_line + i;
                if check_line >= self.line_count()
                    || self.line_length_excluding_newline(check_line) == 0
                {
                    return CmdResult::Failure(CmdFailure::OutOfRange);
                }
            }
            if start_line.saturating_add(count) >= self.line_count() {
                return CmdResult::Failure(CmdFailure::OutOfRange);
            }
        }

        // Main loop: process one line per iteration.
        while count > 0 {
            let line = self.dot().line;
            let line_len = self.line_length_excluding_newline(line);

            // Stop if current line is empty (pindef succeeds; pint checked by pre-check).
            if line_len == 0 {
                break;
            }

            // EOP check: must have a next line to advance dot into.
            if line + 1 >= self.line_count() {
                if is_pindef {
                    break;
                }
                return CmdResult::Failure(CmdFailure::OutOfRange);
            }

            // Skip leading spaces (ASCII space only, matching C++ behaviour).
            let mut start = {
                let line_start = self.rope.line_to_char(line);
                let mut s = 0usize;
                while s < line_len && self.rope.char(line_start + s) == ' ' {
                    s += 1;
                }
                s
            };

            // Inner loop: find and squeeze runs of 2+ spaces.
            loop {
                let line_len = self.line_length_excluding_newline(line);
                let line_start = self.rope.line_to_char(line);

                // Skip the current word (non-space chars).
                while start < line_len && self.rope.char(line_start + start) != ' ' {
                    start += 1;
                }

                // If at or past end of line, this line is done.
                if start >= line_len {
                    break;
                }

                // Found a space; scan to end of the space run.
                let mut end = start;
                while end < line_len && self.rope.char(line_start + end) == ' ' {
                    end += 1;
                }

                if end - start > 1 {
                    // More than one space: delete [start, end-1), keeping the last space.
                    self.delete(Position::new(line, start), Position::new(line, end - 1));
                    // `start` stays at the same column (now the single remaining space).
                } else {
                    // Exactly one space: move past it.
                    start = end;
                }
            }

            // Advance to next line and record the modification.
            count = count.saturating_sub(1);
            self.set_dot(Position::new(line + 1, self.left_margin));
            self.set_mark(MarkId::Modified);
        }

        if count == 0 || is_pindef {
            CmdResult::Success
        } else {
            CmdResult::Failure(CmdFailure::OutOfRange)
        }
    }

    fn cmd_ditto_up(&mut self, lead_param: LeadParam, insert: bool) -> CmdResult {
        self.ditto(-1, lead_param, insert)
    }

    fn cmd_ditto_down(&mut self, lead_param: LeadParam, insert: bool) -> CmdResult {
        self.ditto(1, lead_param, insert)
    }
}

// Private helpers for word commands
impl Frame {
    /// Find the start of the word at (line, col).
    ///
    /// If the cursor is in the middle of a word, returns the word's first character;
    /// if it is already at a word start, it stays there; if it is in whitespace, it
    /// returns the start of the preceding word.
    fn find_current_word_start(&self, mut line: usize, mut col: usize) -> Option<(usize, usize)> {
        let mut line_len = self.line_length_excluding_newline(line);

        if col >= line_len {
            col = line_len.saturating_sub(1);
        }

        // If the line is empty go to the previous non-empty line.
        if line_len == 0 {
            let (pl, plen) = self.goto_prev_nonempty_line(line)?;
            line = pl;
            line_len = plen;
            col = line_len.saturating_sub(1);
        }

        // Step 2: skip whitespace backward.
        {
            let lc = self.rope.line(line);
            while col > 0 && lc.char(col).is_whitespace() {
                col -= 1;
            }
            // Step 3: if we are at col==0 and it is still whitespace, jump to the
            // previous non-empty line.
            if col == 0
                && self.line_length_excluding_newline(line) > 0
                && lc.char(0).is_whitespace()
            {
                let (pl, _plen) = self.goto_prev_nonempty_line(line)?;
                line = pl;
                col = self.line_length_excluding_newline(line).saturating_sub(1);
            }
        }

        // Step 4: scan backward while char(col)!=' ' and col > 0.
        {
            let lc = self.rope.line(line);
            while col > 0 && !lc.char(col).is_whitespace() {
                col -= 1;
            }
        }

        // Step 5: if now pointing at a space, advance one to reach the word start.
        {
            let lc = self.rope.line(line);
            let ll = self.line_length_excluding_newline(line);
            if col < ll && lc.char(col).is_whitespace() {
                col += 1;
            }
        }

        Some((line, col))
    }

    /// Compute the deletion end-point for YD, starting from `word_start`.
    ///
    /// Uses low-level finders directly to avoid side-effects on marks.
    /// Returns None if the advance is not possible (triggers failure).
    fn find_word_delete_end(
        &self,
        word_start: Position,
        lead_param: LeadParam,
    ) -> Option<Position> {
        match lead_param {
            LeadParam::Pint(0) | LeadParam::Marker(_) => None,
            LeadParam::None | LeadParam::Plus => self.find_next_word_start_from(word_start),
            LeadParam::Pint(n) => {
                let mut pos = word_start;
                for _ in 0..n {
                    pos = self.find_next_word_start_from(pos)?;
                }
                Some(pos)
            }
            LeadParam::Pindef => {
                // Advance to start of next paragraph (same logic as word_advance_paragraph_forward).
                let mut line = word_start.line;
                while line < self.line_count() && !self.is_blank_line(line) {
                    line += 1;
                }
                self.find_next_word_start_from(Position::new(line, 0))
            }
            LeadParam::Minus => {
                // Go back 1 word from word_start. One call to find_prev_word_start_from
                // suffices because word_start is already at a word boundary; the cursor-
                // convention col value happens to give the right previous-word result.
                let (l, c) = self.find_prev_word_start_from(word_start.line, word_start.column)?;
                Some(Position::new(l, c))
            }
            LeadParam::Nint(n) => {
                // Go back n words from word_start.
                let mut l = word_start.line;
                let mut c = word_start.column;
                for _ in 0..n {
                    let (nl, nc) = self.find_prev_word_start_from(l, c)?;
                    l = nl;
                    c = nc;
                }
                Some(Position::new(l, c))
            }
            LeadParam::Nindef => {
                // Advance to start of previous paragraph (same logic as word_advance_paragraph_backward).
                let mut line = word_start.line;
                while line > 0 && self.is_blank_line(line) {
                    line -= 1;
                }
                while line > 0 && !self.is_blank_line(line) {
                    line -= 1;
                }
                while self.is_blank_line(line) {
                    if line + 1 >= self.line_count() {
                        return None;
                    }
                    line += 1;
                }
                let pos = self
                    .rope
                    .line(line)
                    .chars()
                    .position(|ch| !ch.is_whitespace())
                    .unwrap_or(0);
                Some(Position::new(line, pos))
            }
        }
    }

    /// Ludwig lets dot sit up to two columns past the end of a line and still
    /// be inside the paragraph; further right only counts if the paragraph
    /// continues on the next line.
    fn is_beyond_paragraph_end(&self, pos: Position) -> bool {
        let next_line_continues = pos.line + 1 < self.line_count()
            && self.line_length_excluding_newline(pos.line + 1) > 0;
        pos.column > self.line_length_excluding_newline(pos.line) + 1 && !next_line_continues
    }

    fn is_before_first_word_of_paragraph(&self, pos: Position) -> bool {
        let len = self.line_length_excluding_newline(pos.line);
        let last = pos.column.min(len.saturating_sub(1));
        let chars = self.rope.line(pos.line);
        let in_leading_space = (0..=last).all(|c| chars.char(c).is_whitespace());
        in_leading_space && (pos.line == 0 || self.line_length_excluding_newline(pos.line - 1) == 0)
    }

    /// End-of-paragraph position used by `>AW` and `>DW`: one column past the
    /// last character of the last line of the paragraph containing `line`
    /// (Ludwig's `used + 2` sentinel). Paragraphs are separated by empty lines.
    /// Returns `None` if `line` is itself empty.
    fn paragraph_end_from(&self, line: usize) -> Option<Position> {
        if line >= self.line_count() || self.line_length_excluding_newline(line) == 0 {
            return None;
        }
        let mut last = line;
        while last + 1 < self.line_count() && self.line_length_excluding_newline(last + 1) > 0 {
            last += 1;
        }
        Some(Position::new(
            last,
            self.line_length_excluding_newline(last) + 1,
        ))
    }

    /// `>AW`: move to just past the last word of the current paragraph.
    fn word_advance_paragraph_end(&mut self) -> CmdResult {
        let dot = self.dot();
        if self.is_beyond_paragraph_end(dot) {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }
        let Some(end) = self.paragraph_end_from(dot.line) else {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        };
        self.set_mark_at(MarkId::Equals, dot);
        self.set_dot(end);
        CmdResult::Success
    }

    /// `>DW`: delete from the start of the current word to the end of the
    /// current paragraph. As with YD, a deletion that spans lines keeps one
    /// line break; no indent is inserted, so no trailing spaces are left.
    fn word_delete_to_paragraph_end(&mut self, removed: &mut String) -> CmdResult {
        let original_dot = self.dot();
        if self.line_length_excluding_newline(original_dot.line) == 0
            || self.is_beyond_paragraph_end(original_dot)
            || self.is_before_first_word_of_paragraph(original_dot)
        {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }
        let Some((line, col)) =
            self.find_current_word_start(original_dot.line, original_dot.column)
        else {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        };
        let word_start = Position::new(line, col);
        let Some(end) = self.paragraph_end_from(line) else {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        };
        // `end` is in virtual space; the text itself stops one column earlier.
        let del_end = Position::new(end.line, self.line_length_excluding_newline(end.line));
        let Some(text) = self.remove(word_start, del_end) else {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        };
        removed.push_str(&text);
        self.set_dot(word_start);
        if word_start.line != del_end.line {
            self.insert("\n");
            self.set_dot(Position::new(word_start.line + 1, end.column));
        }
        self.set_mark_at(MarkId::Equals, original_dot);
        self.set_mark(MarkId::Modified);
        CmdResult::Success
    }

    /// Move forward to the start of the next paragraph.
    /// A paragraph is defined as a block of non-empty lines separated by empty lines.
    fn word_advance_paragraph_forward(&mut self) -> CmdResult {
        // Get to blank line between paragraphs
        let dot = self.dot();
        let mut line = dot.line;
        while line < self.line_count() && !self.is_blank_line(line) {
            line += 1;
        }
        let Some(new_pos) = self.find_next_word_start_from(Position::new(line, 0)) else {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        };

        self.set_mark_at(MarkId::Equals, dot);
        self.set_dot(new_pos);
        CmdResult::Success
    }

    fn word_advance_paragraph_backward(&mut self) -> CmdResult {
        let dot = self.dot();
        let mut line = dot.line;

        // Find non-blank line in paragraph
        while line > 0 && self.is_blank_line(line) {
            line -= 1;
        }
        // Find blank line separating this para from previous
        while line > 0 && !self.is_blank_line(line) {
            line -= 1;
        }
        // Find first non-blank
        while self.is_blank_line(line) {
            if line + 1 >= self.line_count() {
                return CmdResult::Failure(CmdFailure::OutOfRange);
            }
            line += 1;
        }
        // This line is not blank, so find first non-blank char
        let line_data = self.rope.line(line);
        let pos = line_data
            .chars()
            .position(|ch| !ch.is_whitespace())
            .unwrap_or(0);

        self.set_mark_at(MarkId::Equals, dot);
        self.set_dot(Position::new(line, pos));
        CmdResult::Success
    }

    /// Move backwards count words.  If count == 0, move to start of current word.
    fn word_advance_backward(&mut self, count: usize) -> CmdResult {
        let dot = self.dot();
        let mut line = dot.line;
        let mut pos = min(dot.column, self.line_length_excluding_newline(line));

        for i in 0..=count {
            // Find start of previous word (or current word if i==0)
            match self.find_prev_word_start_from(line, pos) {
                Some((new_line, new_pos)) => {
                    line = new_line;
                    pos = new_pos;
                }
                None => {
                    return if i == 0 {
                        CmdResult::Success // At beginning already
                    } else {
                        CmdResult::Failure(CmdFailure::OutOfRange)
                    };
                }
            }
        }

        self.set_mark_at(MarkId::Equals, dot);
        self.set_dot(Position::new(line, pos));
        CmdResult::Success
    }

    /// Find the start of the word to the left of (line, col).
    /// Returns None if at the beginning of the file.
    fn find_prev_word_start_from(&self, mut line: usize, mut col: usize) -> Option<(usize, usize)> {
        // Move to previous non-empty line if needed
        if col == 0 {
            (line, col) = self.goto_prev_nonempty_line(line)?;
        }

        // Skip whitespace backwards
        let line_chars = self.rope.line(line);
        while col > 0 && line_chars.char(col - 1).is_whitespace() {
            col -= 1;
        }

        // If still at whitespace, go to previous line
        if col == 0 && line_chars.char(0).is_whitespace() {
            (line, col) = self.goto_prev_nonempty_line(line)?;
        }

        // Scan backwards to find word start
        let line_chars = self.rope.line(line);
        while col > 0 && !line_chars.char(col - 1).is_whitespace() {
            col -= 1;
        }

        // Adjust for leading space
        if col < line_chars.len_chars() && line_chars.char(col) == ' ' {
            col += 1;
        }

        Some((line, col))
    }

    /// Move to the previous non-empty line. Returns None if at beginning.
    fn goto_prev_nonempty_line(&self, mut line: usize) -> Option<(usize, usize)> {
        loop {
            if line == 0 {
                return None;
            }
            line -= 1;
            let len = self.line_length_excluding_newline(line);
            if len > 0 {
                return Some((line, len));
            }
        }
    }

    /// Move forward to the start of the Nth word.
    fn word_advance_forward(&mut self, count: usize) -> CmdResult {
        let original_dot = self.dot();
        let mut pos = original_dot;

        for _ in 0..count {
            match self.find_next_word_start_from(pos) {
                Some(new_pos) => pos = new_pos,
                None => return CmdResult::Failure(CmdFailure::OutOfRange),
            }
        }

        self.set_mark_at(MarkId::Equals, original_dot);
        self.set_dot(pos);
        CmdResult::Success
    }

    /// Find the start of the next word after `pos`.
    fn find_next_word_start_from(&self, pos: Position) -> Option<Position> {
        let mut line = pos.line;
        let mut col = pos.column;

        // First, skip over the current word (non-space chars)
        while line < self.line_count() {
            let line_len = self.line_length_excluding_newline(line);
            let line_start = self.rope.line_to_char(line);

            while col < line_len {
                let ch = self.rope.char(line_start + col);
                if ch.is_ascii_whitespace() {
                    break;
                }
                col += 1;
            }

            // Skip spaces
            while col < line_len {
                let ch = self.rope.char(line_start + col);
                if !ch.is_ascii_whitespace() {
                    return Some(Position::new(line, col));
                }
                col += 1;
            }

            // Move to next line
            line += 1;
            col = 0;

            // If next line starts with non-space, that's the word start
            if line < self.line_count() {
                let next_line_len = self.line_length_excluding_newline(line);
                if next_line_len > 0 {
                    let next_line_start = self.rope.line_to_char(line);
                    let ch = self.rope.char(next_line_start);
                    if !ch.is_ascii_whitespace() {
                        return Some(Position::new(line, 0));
                    }
                }
            }
        }
        None
    }

    /// Ditto: copy character(s) from line above (direction=-1) or below (direction=1).
    /// Ditto from the line above (`direction < 0`) or below (`direction > 0`).
    ///
    /// Mirrors Ludwig's caseditto:
    /// - `+n`: copy `n` chars from dot rightwards; fails if they extend past
    ///   the end of the other line (unless `n` is zero). Dot ends after them.
    /// - `>`: copy from dot to the end of the other line.
    /// - `-n`: copy the `n` chars left of dot; dot ends at the first of them.
    /// - `<`: copy everything left of dot; dot ends at column 0.
    ///
    /// In insert mode the copy is inserted and negative forms are refused;
    /// otherwise the copy overtypes the current line.
    fn ditto(&mut self, direction: isize, lead_param: LeadParam, insert: bool) -> CmdResult {
        let dot = self.dot();

        let backward = matches!(
            lead_param,
            LeadParam::Minus | LeadParam::Nint(_) | LeadParam::Nindef
        );
        if insert && backward {
            // Go: "not allowed in insert mode"
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }

        if direction < 0 && dot.line == 0 {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }
        let source_line = dot.line.saturating_add_signed(direction);
        if direction > 0 && source_line >= self.line_count() {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }

        let other_len = self.line_length_excluding_newline(source_line);
        let col = dot.column;

        let (first_col, count, new_col) = match lead_param {
            LeadParam::None | LeadParam::Plus | LeadParam::Pint(_) => {
                let n = if let LeadParam::Pint(n) = lead_param {
                    n
                } else {
                    1
                };
                if n != 0 && col + n > other_len {
                    return CmdResult::Failure(CmdFailure::OutOfRange);
                }
                (col, n, col + n)
            }
            LeadParam::Pindef => {
                if col > other_len {
                    return CmdResult::Failure(CmdFailure::OutOfRange);
                }
                (col, other_len - col, other_len)
            }
            LeadParam::Minus | LeadParam::Nint(_) => {
                let n = if let LeadParam::Nint(n) = lead_param {
                    n
                } else {
                    1
                };
                if n > col {
                    return CmdResult::Failure(CmdFailure::OutOfRange);
                }
                (col - n, n, col - n)
            }
            LeadParam::Nindef => (0, col, 0),
            LeadParam::Marker(_) => return CmdResult::Failure(CmdFailure::SyntaxError),
        };

        let start = self.rope.line_to_char(source_line);
        let text: String = (first_col..first_col + count)
            .map(|c| {
                if c < other_len {
                    self.rope.char(start + c)
                } else {
                    ' '
                }
            })
            .collect();

        self.set_dot(Position::new(dot.line, first_col));
        if insert {
            self.insert(&text);
        } else {
            self.overtype(&text);
        }
        self.set_dot(Position::new(dot.line, new_col));
        self.set_mark(MarkId::Modified);
        self.set_mark_at(MarkId::Equals, dot);
        CmdResult::Success
    }
}
