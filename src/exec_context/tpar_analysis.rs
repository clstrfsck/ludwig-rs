//! Trailing-parameter analysis, run on every command's trailing parameters
//! before the command executes.
//!
//! This follows the Go port's `tparAnalyse` (`internal/ludwig/tpar.go`):
//!
//! - A parameter whose text starts and ends with the same special delimiter
//!   (`$`, `&`, `?`, `"`, `'` or a backtick) is nested: the outer characters
//!   are removed and the inner delimiter is analysed in turn, so `/$t$/`
//!   means `$t$`.
//! - `$name$` is replaced by the text of span or frame `name`.
//! - `?item?` is replaced by the value of a Ludwig variable. The old command
//!   set reserves `?`, so there it fails.
//! - `&prompt&` asks the user for the value. Rust has no prompting yet, so it
//!   fails, as Go does in batch mode.
//!
//! Parameters delimited by a backtick, `"` or `'` are used as they are.

use std::borrow::Cow;

use crate::code::{CmdOp, ExecOutcome};
use crate::compiler::CommandSet;
use crate::file_io::FileHandle;
use crate::frame::KeyboardMode;
use crate::trail_param::TrailParam;

use super::ExecutionContext;

/// `$name$`: replaced by the text of a span or frame.
const TPD_SPAN: char = '$';
/// `&prompt&`: the user is asked for the value.
const TPD_PROMPT: char = '&';
/// `?item?`: replaced by the value of a Ludwig variable.
const TPD_ENVIRONMENT: char = '?';
/// Pattern delimiter.
const TPD_SMART: char = '`';
/// Case-sensitive delimiter.
const TPD_EXACT: char = '"';
/// Case-insensitive delimiter.
const TPD_LIT: char = '\'';

/// Delimiter of a parameter whose text came from a substitution or an
/// enquiry. It is none of the special delimiters, so the text is used as is.
const TPD_NONE: char = '\0';

/// Deepest nesting allowed (Go's `maxTparRecursion`).
const MAX_TPAR_RECURSION: usize = 100;
/// Width that numeric enquiry values are right-aligned to (Go's `enquiryNumLen`).
const ENQUIRY_NUM_LEN: usize = 20;
/// Longest value an `?env-...?` enquiry returns (Go's `MaxStrLen`).
const MAX_ENQUIRY_LEN: usize = 400;
/// Reported by `?ludwig-version?`.
const LUDWIG_VERSION: &str = "X5.0-006";
/// Reported by `?ludwig-command_introducer?`.
const COMMAND_INTRODUCER: &str = "\\";

impl ExecutionContext<'_> {
    /// Analyse a command's trailing parameters.
    ///
    /// Returns the parameters unchanged (borrowed) when none of them need
    /// analysis. On error, returns the outcome the command should have:
    /// `Abort` for an unknown enquiry item, `Failure` for anything else.
    pub(crate) fn analyse_tpars<'t>(
        &self,
        op: CmdOp,
        tpars: &'t [TrailParam],
    ) -> Result<Cow<'t, [TrailParam]>, ExecOutcome> {
        if !tpars.iter().any(needs_analysis) {
            return Ok(Cow::Borrowed(tpars));
        }
        let mut analysed = tpars.to_vec();
        for (index, tpar) in analysed.iter_mut().enumerate() {
            self.analyse_tpar(op, index, tpar, 1)?;
        }
        Ok(Cow::Owned(analysed))
    }

    /// Analyse one trailing parameter in place. `index` is its position in
    /// the command's parameter list, which decides whether it may hold
    /// several lines.
    fn analyse_tpar(
        &self,
        op: CmdOp,
        index: usize,
        tpar: &mut TrailParam,
        depth: usize,
    ) -> Result<(), ExecOutcome> {
        if depth > MAX_TPAR_RECURSION {
            return Err(ExecOutcome::Failure);
        }
        if matches!(tpar.delim, TPD_SMART | TPD_EXACT | TPD_LIT) {
            return Ok(());
        }
        loop {
            let delim = tpar.delim;
            if let Some(inner) = nested_delim(&tpar.content) {
                tpar.delim = inner;
                tpar.content = tpar.content[1..tpar.content.len() - 1].to_string();
                self.analyse_tpar(op, index, tpar, depth + 1)?;
            }
            match delim {
                TPD_SPAN => self.substitute_span(op, index, tpar)?,
                TPD_ENVIRONMENT => {
                    if matches!(self.frame_set.command_set, CommandSet::Old) {
                        return Err(ExecOutcome::Failure);
                    }
                    self.enquire(tpar)?;
                }
                TPD_PROMPT => return Err(ExecOutcome::Failure),
                _ => return Ok(()),
            }
        }
    }

    /// Replace `$name$` with the text of span or frame `name`.
    fn substitute_span(
        &self,
        op: CmdOp,
        index: usize,
        tpar: &mut TrailParam,
    ) -> Result<(), ExecOutcome> {
        // Span names are one line.
        if tpar.content.contains('\n') {
            return Err(ExecOutcome::Failure);
        }
        let name = tpar.content.to_uppercase();
        let Some(text) = self.read_span_or_frame_text(&name) else {
            return Err(ExecOutcome::Failure);
        };
        if text.contains('\n') && !multi_line_allowed(op, index) {
            return Err(ExecOutcome::Failure);
        }
        tpar.delim = TPD_NONE;
        tpar.content = text;
        Ok(())
    }

    /// Replace `?item?` with the item's value. An unknown item aborts, as in Go.
    fn enquire(&self, tpar: &mut TrailParam) -> Result<(), ExecOutcome> {
        let Some(value) = self.find_enquiry(&tpar.content) else {
            return Err(ExecOutcome::Abort);
        };
        tpar.delim = TPD_NONE;
        tpar.content = value;
        Ok(())
    }

    /// The value of enquiry item `name` (`terminal-width`, `env-HOME`, ...),
    /// or `None` if there is no such item. Only `env-` names are case-sensitive.
    fn find_enquiry(&self, name: &str) -> Option<String> {
        let (kind, item) = name.split_once('-')?;
        let upper = item.to_uppercase();
        match kind.to_uppercase().as_str() {
            "TERMINAL" => {
                let info = self.screen.terminal_info();
                match upper.as_str() {
                    "NAME" => Some(info.name),
                    "HEIGHT" => Some(pad_number(info.height)),
                    "WIDTH" => Some(pad_number(info.width)),
                    "SPEED" => Some(pad_number(0)),
                    _ => None,
                }
            }
            "FRAME" => {
                let frame = self.current_frame();
                match upper.as_str() {
                    "NAME" => Some(frame.name().to_string()),
                    "INPUTFILE" => Some(file_name(frame.input_file.as_ref())),
                    "OUTPUTFILE" => Some(file_name(frame.output_file.as_ref())),
                    "MODIFIED" => Some(yes_no(self.frame_set.modified())),
                    _ => None,
                }
            }
            "ENV" => std::env::var(item)
                .ok()
                .map(|value| value.chars().take(MAX_ENQUIRY_LEN).collect()),
            "LUDWIG" => match upper.as_str() {
                "VERSION" => Some(LUDWIG_VERSION.to_string()),
                "OPSYS" => Some(std::env::consts::OS.to_string()),
                "COMMAND_INTRODUCER" => Some(COMMAND_INTRODUCER.to_string()),
                "INSERT_MODE" => Some(yes_no(self.frame_set.keyboard_mode == KeyboardMode::Insert)),
                "OVERTYPE_MODE" => Some(yes_no(
                    self.frame_set.keyboard_mode == KeyboardMode::Overtype,
                )),
                _ => None,
            },
            _ => None,
        }
    }
}

/// Whether a parameter could change under analysis.
fn needs_analysis(tpar: &TrailParam) -> bool {
    !matches!(tpar.delim, TPD_SMART | TPD_EXACT | TPD_LIT)
        && (matches!(tpar.delim, TPD_SPAN | TPD_PROMPT | TPD_ENVIRONMENT)
            || nested_delim(&tpar.content).is_some())
}

/// The inner delimiter if `content` is itself a delimited parameter: at least
/// two characters, starting and ending with the same special delimiter.
fn nested_delim(content: &str) -> Option<char> {
    let mut chars = content.chars();
    let first = chars.next()?;
    let last = chars.next_back()?;
    let special = matches!(
        first,
        TPD_SPAN | TPD_PROMPT | TPD_ENVIRONMENT | TPD_SMART | TPD_EXACT | TPD_LIT
    );
    (special && first == last).then_some(first)
}

/// Whether parameter `index` of `op` may hold several lines (Go's
/// `multiLine` command-table flag).
fn multi_line_allowed(op: CmdOp, index: usize) -> bool {
    matches!(
        (op, index),
        (
            CmdOp::InsertText | CmdOp::TypeText | CmdOp::ExecuteString,
            0
        ) | (CmdOp::Replace | CmdOp::SpanAssign | CmdOp::UserKey, 1)
    )
}

fn pad_number(value: usize) -> String {
    format!("{value:>width$}", width = ENQUIRY_NUM_LEN)
}

fn yes_no(value: bool) -> String {
    if value { "Y" } else { "N" }.to_string()
}

fn file_name(file: Option<&FileHandle>) -> String {
    file.map(|f| f.path.display().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_delim_needs_the_same_special_character_at_both_ends() {
        assert_eq!(nested_delim("$t$"), Some('$'));
        assert_eq!(nested_delim("?a\nb?"), Some('?'));
        assert_eq!(nested_delim("\"x\""), Some('"'));
        assert_eq!(nested_delim("$$"), Some('$'));
        assert_eq!(nested_delim("$"), None);
        assert_eq!(nested_delim("$t?"), None);
        assert_eq!(nested_delim("/t/"), None);
        assert_eq!(nested_delim(""), None);
    }

    #[test]
    fn only_plain_and_special_delimiters_need_analysis() {
        assert!(needs_analysis(&TrailParam::new('$', "t".into())));
        assert!(needs_analysis(&TrailParam::new('/', "$t$".into())));
        assert!(!needs_analysis(&TrailParam::new('/', "abc".into())));
        assert!(!needs_analysis(&TrailParam::new('"', "$t$".into())));
    }

    #[test]
    fn numeric_enquiries_are_right_aligned_to_twenty_columns() {
        assert_eq!(pad_number(80), format!("{}80", " ".repeat(18)));
    }

    #[test]
    fn multi_line_values_are_allowed_only_where_go_allows_them() {
        assert!(multi_line_allowed(CmdOp::InsertText, 0));
        assert!(multi_line_allowed(CmdOp::Replace, 1));
        assert!(!multi_line_allowed(CmdOp::Replace, 0));
        assert!(!multi_line_allowed(CmdOp::SpanAssign, 0));
    }
}
