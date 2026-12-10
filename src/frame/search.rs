//! Search commands: Next (N) and Bridge (BR).

use std::collections::HashSet;

use crate::cmd_result::{CmdFailure, CmdResult};
use crate::lead_param::LeadParam;
use crate::marks::MarkId;
use crate::position::Position;
use crate::sat;
use crate::trail_param::TrailParam;

use super::Frame;

/// Commands for searching within the frame.
pub trait SearchCommands {
    /// Next character command (N): find Nth occurrence of a character from a set.
    fn cmd_next(&mut self, lead_param: LeadParam, tpar: &TrailParam) -> CmdResult;

    /// Bridge command (BR): skip over consecutive occurrences of characters in a set.
    fn cmd_bridge(&mut self, lead_param: LeadParam, tpar: &TrailParam) -> CmdResult;

    /// Replace command (R): find and replace literal text.
    fn cmd_replace(
        &mut self,
        lead_param: LeadParam,
        search: &TrailParam,
        replace: &TrailParam,
    ) -> CmdResult;

    /// Get (Search) command (G): search for literal text.
    /// On success: dot → after match, Equals → start of match.
    fn cmd_get(&mut self, lead_param: LeadParam, tpar: &TrailParam) -> CmdResult;
}

impl SearchCommands for Frame {
    fn cmd_next(&mut self, lead_param: LeadParam, tpar: &TrailParam) -> CmdResult {
        let count = match lead_param {
            LeadParam::None | LeadParam::Plus => 1,
            LeadParam::Pint(n) => sat::usize_to_signed(n),
            LeadParam::Minus => -1,
            LeadParam::Nint(n) => -sat::usize_to_signed::<isize>(n),
            _ => return CmdResult::Failure(CmdFailure::SyntaxError),
        };
        self.nextbridge(count, tpar, false)
    }

    fn cmd_bridge(&mut self, lead_param: LeadParam, tpar: &TrailParam) -> CmdResult {
        let count = match lead_param {
            LeadParam::None | LeadParam::Plus => 1,
            LeadParam::Minus => -1,
            _ => return CmdResult::Failure(CmdFailure::SyntaxError),
        };
        self.nextbridge(count, tpar, true)
    }

    fn cmd_replace(
        &mut self,
        lead_param: LeadParam,
        search: &TrailParam,
        replace: &TrailParam,
    ) -> CmdResult {
        if search.delim == '`' {
            return self.cmd_replace_pattern(lead_param, search, replace);
        }

        // Determine count and direction
        let (count, replace_all) = match lead_param {
            LeadParam::None | LeadParam::Plus => (1, false),
            LeadParam::Pint(n) => (sat::usize_to_signed(n), false),
            LeadParam::Minus => (-1, false),
            LeadParam::Nint(n) => (-sat::usize_to_signed::<isize>(n), false),
            LeadParam::Pindef => (1, true), // >R: replace all forward
            LeadParam::Nindef => (-1, true), // <R: replace all backward
            LeadParam::Marker(_) => return CmdResult::Failure(CmdFailure::SyntaxError),
        };

        if search.content.is_empty() {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }

        if count == 0 {
            return CmdResult::Success;
        }

        // Case sensitivity: / = insensitive, " = exact, others = insensitive
        let case_sensitive = search.delim == '"';

        let mut replacements = 0usize;

        if replace_all {
            // Replace all occurrences
            loop {
                let found = if count > 0 {
                    self.find_literal_forward(&search.content, case_sensitive)
                } else {
                    self.find_literal_backward(&search.content, case_sensitive)
                };
                match found {
                    Some((start, end)) => {
                        self.do_replace(start, end, &replace.content, count > 0);
                        replacements += 1;
                    }
                    None => break,
                }
            }
        } else {
            // Replace count occurrences
            let abs_count = count.unsigned_abs();
            for _ in 0..abs_count {
                let found = if count > 0 {
                    self.find_literal_forward(&search.content, case_sensitive)
                } else {
                    self.find_literal_backward(&search.content, case_sensitive)
                };
                if let Some((start, end)) = found {
                    self.do_replace(start, end, &replace.content, count > 0);
                    replacements += 1;
                } else {
                    break;
                }
            }
        }

        if replacements > 0 {
            self.set_mark(MarkId::Modified);
        }
        // Replacements made before a count runs short are kept, but the
        // command still fails; `>` and `<` succeed however many they find.
        if replace_all || replacements == count.unsigned_abs() {
            CmdResult::Success
        } else {
            CmdResult::Failure(CmdFailure::OutOfRange)
        }
    }

    fn cmd_get(&mut self, lead_param: LeadParam, tpar: &TrailParam) -> CmdResult {
        if tpar.delim == '`' {
            return self.cmd_get_pattern(lead_param, tpar);
        }

        let (count, forward) = match lead_param {
            LeadParam::None | LeadParam::Plus => (1usize, true),
            LeadParam::Pint(n) => (n, true),
            LeadParam::Minus => (1, false),
            LeadParam::Nint(n) => (n, false),
            _ => return CmdResult::Failure(CmdFailure::SyntaxError),
        };

        if tpar.content.is_empty() {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }

        let case_sensitive = tpar.delim == '"';

        for _ in 0..count {
            let found = if forward {
                self.find_literal_forward(&tpar.content, case_sensitive)
            } else {
                self.find_literal_backward(&tpar.content, case_sensitive)
            };
            match found {
                Some((new_equals, new_dot)) => {
                    self.set_mark_at(MarkId::Equals, new_equals);
                    self.set_dot(new_dot);
                }
                None => {
                    return CmdResult::Failure(CmdFailure::OutOfRange);
                }
            }
        }

        CmdResult::Success
    }
}

/// Parse the trailing parameter into a character set.
///
/// Supports single characters and `..` ranges: `'abc'`, `'a..z'`, `'0..9A..Z'`.
fn parse_char_set(tpar: &TrailParam) -> HashSet<char> {
    let mut chars = HashSet::new();
    let s: Vec<char> = tpar.content.chars().collect();
    let len = s.len();
    let mut i = 0;
    while i < len {
        let ch1 = s[i];
        i += 1;
        // Check for range: ch1..ch2
        if i + 2 < len && s[i] == '.' && s[i + 1] == '.' {
            let ch2 = s[i + 2];
            i += 3;
            // Insert all chars in the range (inclusive)
            let start = ch1 as u32;
            let end = ch2 as u32;
            if start <= end {
                for code in start..=end {
                    if let Some(c) = char::from_u32(code) {
                        chars.insert(c);
                    }
                }
            }
        } else {
            chars.insert(ch1);
        }
    }
    chars
}

impl Frame {
    /// Shared implementation for N (next) and BR (bridge) commands.
    ///
    /// `count` > 0 searches forward, `count` < 0 searches backward.
    /// For bridge mode, the character set is complemented (search for chars NOT in set).
    fn nextbridge(&mut self, count: isize, tpar: &TrailParam, bridge: bool) -> CmdResult {
        if count == 0 {
            // Zero count: just set Equals mark to current dot
            self.set_mark_at(MarkId::Equals, self.dot());
            return CmdResult::Success;
        }

        let chars = parse_char_set(tpar);
        let original_dot = self.dot();
        let num_lines = self.line_count();

        if count > 0 {
            match self.nextbridge_forward(sat::signed_to_usize(count), &chars, bridge, num_lines) {
                Some(pos) => {
                    self.set_mark_at(MarkId::Equals, original_dot);
                    self.set_dot(pos);
                    CmdResult::Success
                }
                None => CmdResult::Failure(CmdFailure::OutOfRange),
            }
        } else {
            match self.nextbridge_back(sat::signed_to_usize(-count), &chars, bridge, num_lines) {
                Some(pos) => {
                    self.set_mark_at(MarkId::Equals, original_dot);
                    self.set_dot(pos);
                    CmdResult::Success
                }
                None => CmdResult::Failure(CmdFailure::OutOfRange),
            }
        }
    }

    /// Forward search: find count'th character matching the set.
    ///
    /// For N: skips char at dot, searches for chars IN set.
    /// For BR: does NOT skip char at dot, searches for chars NOT IN set.
    fn nextbridge_forward(
        &self,
        mut count: usize,
        chars: &HashSet<char>,
        bridge: bool,
        num_lines: usize,
    ) -> Option<Position> {
        let dot = self.dot();
        let mut line = dot.line;
        let mut col = dot.column;

        // N skips the character at dot; BR does not
        if !bridge {
            col += 1;
        }

        loop {
            if line >= num_lines {
                return None;
            }
            let line_len = self.line_length_excluding_newline(line);
            let line_start = self.rope.line_to_char(line);

            // Scan characters on this line starting from col
            let mut i = col;
            while i < line_len {
                let ch = self.rope.char(line_start + i);
                if char_matches(ch, chars, bridge) {
                    // Found a match
                    count -= 1;
                    if count == 0 {
                        return Some(Position::new(line, i));
                    }
                    // For N with count > 1, continue from next char
                    i += 1;
                    continue;
                }
                i += 1;
            }

            // Check for space at EOL (virtual space)
            if i == line_len && char_matches(' ', chars, bridge) {
                count -= 1;
                if count == 0 {
                    return Some(Position::new(line, line_len));
                }
            }

            // Move to next line
            line += 1;
            col = 0;
        }
    }

    /// Backward search: find count'th character matching the set.
    ///
    /// For N: starts from dot-1, searches for chars IN set.
    /// For BR: starts from dot-1, searches for chars NOT IN set.
    ///
    /// Returns position AFTER the found character (dot lands after the match).
    fn nextbridge_back(
        &self,
        mut count: usize,
        chars: &HashSet<char>,
        bridge: bool,
        num_lines: usize,
    ) -> Option<Position> {
        let dot = self.dot();
        let mut line = dot.line;

        // Start column: for both N and BR, start from dot.column - 1.
        // But for bridge, we don't skip an additional char.
        let start_offset: isize = if bridge {
            sat::usize_to_signed::<isize>(dot.column) - 1
        } else {
            sat::usize_to_signed::<isize>(dot.column) - 2
        };

        // If start_offset < 0, we need to go to previous line
        let mut col = start_offset;

        loop {
            if line >= num_lines && line > 0 {
                // dot was past last line; go to last real line
                line = num_lines - 1;
                let line_len = self.line_length_excluding_newline(line);
                col = sat::usize_to_signed(line_len); // virtual space at EOL
            }

            if col < 0 {
                // Need to go to previous line
                if line == 0 {
                    // At the very beginning
                    if bridge {
                        // Bridge succeeds at current position
                        count -= 1;
                        if count == 0 {
                            // Position after found char: col+2 for N offset adjustment
                            // Since we're at the beginning, result is column 0
                            return Some(Position::new(0, 0));
                        }
                    }
                    return None;
                }
                line -= 1;
                let line_len = self.line_length_excluding_newline(line);
                // Check virtual space (space at EOL) first
                col = sat::usize_to_signed(line_len);
            }

            let line_len = self.line_length_excluding_newline(line);
            let line_start = self.rope.line_to_char(line);

            // Check virtual space at EOL
            if sat::signed_to_usize(col) > line_len {
                if char_matches(' ', chars, bridge) {
                    count -= 1;
                    if count == 0 {
                        return Some(Position::new(line, sat::signed_to_usize(col) + 1));
                    }
                }
                col = sat::usize_to_signed::<isize>(line_len) - 1;
            }

            // Scan backward on this line
            while col >= 0 {
                let ch = self.rope.char(line_start + sat::signed_to_usize(col));
                if char_matches(ch, chars, bridge) {
                    count -= 1;
                    if count == 0 {
                        // Result position is AFTER the found char
                        return Some(Position::new(line, sat::signed_to_usize(col) + 1));
                    }
                }
                col -= 1;
            }

            // Move to previous line
            if line == 0 {
                if bridge {
                    count -= 1;
                    if count == 0 {
                        return Some(Position::new(0, 0));
                    }
                }
                return None;
            }
            line -= 1;
            let prev_line_len = self.line_length_excluding_newline(line);
            col = sat::usize_to_signed::<isize>(prev_line_len) - 1;
        }
    }
}

// Private helpers for Replace command
impl Frame {
    /// Search forward from dot for a literal string.
    /// Returns `(start_position, end_position)` of match.
    /// Dot is NOT moved by this method — the caller handles positioning.
    fn find_literal_forward(
        &self,
        pattern: &str,
        case_sensitive: bool,
    ) -> Option<(Position, Position)> {
        let dot = self.dot();
        let num_lines = self.line_count();
        let pat_chars: Vec<char> = pattern.chars().collect();
        let pat_len = pat_chars.len();

        if pat_len == 0 {
            return None;
        }

        let mut line = dot.line;
        let mut col = dot.column;

        while line < num_lines {
            let line_len = self.line_length_excluding_newline(line);
            let line_start = self.rope.line_to_char(line);

            while col + pat_len <= line_len {
                if self.matches_at_pos(line_start + col, &pat_chars, case_sensitive) {
                    return Some((Position::new(line, col), Position::new(line, col + pat_len)));
                }
                col += 1;
            }
            line += 1;
            col = 0;
        }
        None
    }

    /// Search backward from dot for a literal string.
    /// Returns `(end_position, start_position)` of match.
    fn find_literal_backward(
        &self,
        pattern: &str,
        case_sensitive: bool,
    ) -> Option<(Position, Position)> {
        let dot = self.dot();
        let pat_chars: Vec<char> = pattern.chars().collect();
        let pat_len = pat_chars.len();

        if pat_len == 0 {
            return None;
        }

        let mut line = dot.line;
        let line_len = self.line_length_excluding_newline(line);
        // Start searching from one position before dot (or end of line if dot is beyond)
        let effective_col = dot.column.min(line_len);
        let mut col = sat::usize_to_signed::<isize>(effective_col.saturating_sub(1));

        loop {
            let line_len = self.line_length_excluding_newline(line);
            let line_start = self.rope.line_to_char(line);

            while col >= 0 {
                let c = sat::signed_to_usize(col);
                if c + pat_len <= line_len
                    && self.matches_at_pos(line_start + c, &pat_chars, case_sensitive)
                {
                    return Some((Position::new(line, c + pat_len), Position::new(line, c)));
                }
                col -= 1;
            }

            if line == 0 {
                return None;
            }
            line -= 1;
            let prev_line_len = self.line_length_excluding_newline(line);
            col = sat::usize_to_signed::<isize>(prev_line_len.saturating_sub(1));
        }
    }

    /// Check if pattern matches at a specific char index in the rope.
    fn matches_at_pos(&self, char_idx: usize, pat_chars: &[char], case_sensitive: bool) -> bool {
        for (i, &pc) in pat_chars.iter().enumerate() {
            let rc = self.rope.char(char_idx + i);
            if case_sensitive {
                if rc != pc {
                    return false;
                }
            } else if !unicode_case_eq_char(rc, pc) {
                return false;
            }
        }
        true
    }

    fn do_replace(&mut self, start: Position, end: Position, replacement: &str, forward: bool) {
        let (start, end) = if (end.line, end.column) < (start.line, start.column) {
            (end, start)
        } else {
            (start, end)
        };
        self.set_dot(start);
        self.delete(start, end);
        self.insert(replacement);
        // Dot ends on the side facing the search direction, so a repeated
        // replacement continues past the text just inserted.
        if forward {
            self.set_mark_at(MarkId::Equals, start);
        } else {
            let after = self.dot();
            self.set_mark_at(MarkId::Equals, after);
            self.set_dot(start);
        }
    }
}

// ─── Pattern search helpers ───────────────────────────────────────────────────

impl Frame {
    /// G command via pattern (backtick delimiter).
    fn cmd_get_pattern(&mut self, lead_param: LeadParam, tpar: &TrailParam) -> CmdResult {
        let (count, forward) = match lead_param {
            LeadParam::None | LeadParam::Plus => (1usize, true),
            LeadParam::Pint(n) => (n, true),
            LeadParam::Minus => (1, false),
            LeadParam::Nint(n) => (n, false),
            _ => return CmdResult::Failure(CmdFailure::SyntaxError),
        };

        if tpar.content.is_empty() {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }

        let Ok(pattern) = crate::pattern::parse(&tpar.content) else {
            return CmdResult::Failure(CmdFailure::SyntaxError);
        };

        for _ in 0..count {
            let found = if forward {
                self.find_pattern_forward(&pattern)
            } else {
                self.find_pattern_backward(&pattern)
            };
            match found {
                Some((line, mid_start, mid_end)) => {
                    self.set_mark_at(MarkId::Equals, Position::new(line, mid_start));
                    self.set_dot(Position::new(line, mid_end));
                }
                None => return CmdResult::Failure(CmdFailure::OutOfRange),
            }
        }
        CmdResult::Success
    }

    /// R command via pattern (backtick delimiter on search tpar).
    fn cmd_replace_pattern(
        &mut self,
        lead_param: LeadParam,
        search: &TrailParam,
        replace: &TrailParam,
    ) -> CmdResult {
        let (count, replace_all) = match lead_param {
            LeadParam::None | LeadParam::Plus => (1, false),
            LeadParam::Pint(n) => (sat::usize_to_signed::<isize>(n), false),
            LeadParam::Minus => (-1, false),
            LeadParam::Nint(n) => (-sat::usize_to_signed::<isize>(n), false),
            LeadParam::Pindef => (1, true),
            LeadParam::Nindef => (-1, true),
            LeadParam::Marker(_) => return CmdResult::Failure(CmdFailure::SyntaxError),
        };

        if search.content.is_empty() {
            return CmdResult::Failure(CmdFailure::OutOfRange);
        }

        if count == 0 {
            return CmdResult::Success;
        }

        let Ok(pattern) = crate::pattern::parse(&search.content) else {
            return CmdResult::Failure(CmdFailure::SyntaxError);
        };

        let mut replacements = 0usize;

        if replace_all {
            loop {
                let found = if count > 0 {
                    self.find_pattern_forward(&pattern)
                } else {
                    self.find_pattern_backward(&pattern)
                };
                match found {
                    Some((line, start_col, end_col)) => {
                        let start = Position::new(line, start_col);
                        let end = Position::new(line, end_col);
                        self.do_replace(start, end, &replace.content, count > 0);
                        replacements += 1;
                    }
                    None => break,
                }
            }
        } else {
            let abs_count = count.unsigned_abs();
            for _ in 0..abs_count {
                let found = if count > 0 {
                    self.find_pattern_forward(&pattern)
                } else {
                    self.find_pattern_backward(&pattern)
                };
                if let Some((line, start_col, end_col)) = found {
                    let start = Position::new(line, start_col);
                    let end = Position::new(line, end_col);
                    self.do_replace(start, end, &replace.content, count > 0);
                    replacements += 1;
                } else {
                    break;
                }
            }
        }

        if replacements > 0 {
            self.set_mark(MarkId::Modified);
        }
        // Replacements made before a count runs short are kept, but the
        // command still fails; `>` and `<` succeed however many they find.
        if replace_all || replacements == count.unsigned_abs() {
            CmdResult::Success
        } else {
            CmdResult::Failure(CmdFailure::OutOfRange)
        }
    }

    /// Search forward from dot for a pattern, line by line.
    /// Returns `(line_idx, middle_start, middle_end)`.
    fn find_pattern_forward(
        &self,
        pattern: &crate::pattern::ast::PatternDef,
    ) -> Option<(usize, usize, usize)> {
        let dot = self.dot();
        let num_lines = self.line_count();

        for line_idx in dot.line..num_lines {
            if let Some(ctx) = self.make_match_ctx(line_idx) {
                let start_col = if line_idx == dot.line { dot.column } else { 0 };
                if let Some(result) = crate::pattern::find_forward(pattern, &ctx, start_col) {
                    return Some((line_idx, result.middle_start, result.middle_end));
                }
            }
        }
        None
    }

    /// Search backward from dot for a pattern, line by line.
    /// Returns `(line_idx, middle_start, middle_end)`.
    fn find_pattern_backward(
        &self,
        pattern: &crate::pattern::ast::PatternDef,
    ) -> Option<(usize, usize, usize)> {
        let dot = self.dot();

        for line_idx in (0..=dot.line).rev() {
            if let Some(ctx) = self.make_match_ctx(line_idx) {
                let start_col = if line_idx == dot.line {
                    // Only find matches that start before dot
                    if dot.column == 0 {
                        continue;
                    }
                    dot.column - 1
                } else {
                    ctx.line.len()
                };
                if let Some(result) = crate::pattern::find_backward(pattern, &ctx, start_col) {
                    return Some((line_idx, result.middle_start, result.middle_end));
                }
            }
        }
        None
    }
}

/// Check if a character matches the search criteria.
///
/// For N (bridge=false): matches if char IS in the set.
/// For BR (bridge=true): matches if char is NOT in the set (complement).
fn char_matches(ch: char, chars: &HashSet<char>, bridge: bool) -> bool {
    chars.contains(&ch) ^ bridge
}

/// Unicode-aware, case-insensitive equality for single scalar values.
///
/// This compares lowercase expansions, so it handles mappings where
/// a single character lowercases to multiple code points.
fn unicode_case_eq_char(a: char, b: char) -> bool {
    a.to_lowercase().eq(b.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_char_set_tail_missing() {
        let tp = TrailParam {
            content: String::from("a.."),
            delim: '\'',
        };

        let result = parse_char_set(&tp);
        assert_eq!(result.len(), 2, "Expected 'a' and '.' in the set only");
        assert!(result.contains(&'a'), "Expected 'a' in the set");
        assert!(result.contains(&'.'), "Expected '.' in the set");
    }

    #[test]
    fn test_parse_char_set_range_wrong_order() {
        let tp = TrailParam {
            content: String::from("z..a"),
            delim: '\'',
        };

        let result = parse_char_set(&tp);
        assert!(
            result.is_empty(),
            "Expected empty set for range in wrong order"
        );
    }

    #[test]
    fn test_parse_char_set_range() {
        let tp = TrailParam {
            content: String::from("a..j"),
            delim: '\'',
        };

        let result = parse_char_set(&tp);
        assert_eq!(result.len(), 10, "Expected 10 characters in the set");
        assert!(result.contains(&'a'), "Expected 'a' in the set");
        assert!(result.contains(&'j'), "Expected 'j' in the set");
    }
}
