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
//! - `&prompt&` asks the user for the value, showing `prompt`, or the
//!   command's own prompt when it is empty. Without a terminal it fails, as
//!   Go does in batch mode.
//!
//! Parameters delimited by a backtick, `"` or `'` are used as they are.

use std::borrow::Cow;

use crate::code::{CmdOp, ExecOutcome};
use crate::compiler::CommandSet;
use crate::file_io::FileHandle;
use crate::frame::KeyboardMode;
use crate::keybind::{self, PromptAction};
use crate::terminal::Terminal;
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

impl ExecutionContext<'_> {
    /// Analyse a command's trailing parameters.
    ///
    /// Returns the parameters unchanged (borrowed) when none of them need
    /// analysis. On error, returns the outcome the command should have:
    /// `Abort` for an unknown enquiry item, `Failure` for anything else.
    pub(crate) fn analyse_tpars<'t>(
        &mut self,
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
        &mut self,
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
                TPD_PROMPT => self.prompt_tpar(op, index, tpar)?,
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
                "COMMAND_INTRODUCER" => Some(
                    self.frame_set
                        .command_introducer_char()
                        .map(String::from)
                        .unwrap_or_default(),
                ),
                "INSERT_MODE" => Some(yes_no(self.frame_set.keyboard_mode == KeyboardMode::Insert)),
                "OVERTYPE_MODE" => Some(yes_no(
                    self.frame_set.keyboard_mode == KeyboardMode::Overtype,
                )),
                _ => None,
            },
            _ => None,
        }
    }

    /// Replace a `&prompt&` trailing parameter with the user's reply.
    ///
    /// An empty prompt stands for the command's own prompt for parameter
    /// `index` (`Span   :` for `EX`). `V` waits for one of `Y`, `N`, `A` or
    /// `Q`; every other command reads a line. Fails without a terminal, or if
    /// the prompt spans several lines.
    fn prompt_tpar(
        &mut self,
        op: CmdOp,
        index: usize,
        tpar: &mut TrailParam,
    ) -> Result<(), ExecOutcome> {
        let Some(terminal) = self.terminal.as_deref_mut() else {
            return Err(ExecOutcome::Failure);
        };
        if tpar.content.contains('\n') {
            return Err(ExecOutcome::Failure);
        }
        let prompt = if tpar.content.is_empty() {
            command_prompt(op, index)
        } else {
            tpar.content.as_str()
        };
        let reply = if op == CmdOp::Verify {
            read_verify_reply(terminal, prompt)?.to_string()
        } else {
            read_line_reply(terminal, prompt)?
        };
        tpar.delim = TPD_NONE;
        tpar.content = reply;
        Ok(())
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

/// The prompt shown when the user is asked for parameter `index` of `op`
/// (Go's command-table prompt names).
fn command_prompt(op: CmdOp, index: usize) -> &'static str {
    match (op, index) {
        (CmdOp::OpSysCommand | CmdOp::ExecuteString, _) | (CmdOp::UserKey, 1) => "Command:",
        (CmdOp::UserKey, _) => "Key    :",
        (CmdOp::Get, _) => "Get    :",
        (CmdOp::Next | CmdOp::Bridge, _) => "Charset:",
        (CmdOp::Replace, 0) => "Replace:",
        (CmdOp::Replace, _) => "By     :",
        (CmdOp::EqualString, _) => "Equal  :",
        (CmdOp::EqualColumn, _) => "Column :",
        (CmdOp::EqualMark, _) => "Mark   :",
        (CmdOp::OvertypeText | CmdOp::InsertText | CmdOp::TypeText, _) | (CmdOp::SpanAssign, 1) => {
            "Text   :"
        }
        (
            CmdOp::SpanDefine
            | CmdOp::SpanTransfer
            | CmdOp::SpanCopy
            | CmdOp::SpanCompile
            | CmdOp::SpanJump
            | CmdOp::SpanAssign
            | CmdOp::SpanExecute
            | CmdOp::SpanExecuteNoRecompile,
            _,
        ) => "Span   :",
        (CmdOp::FrameKill | CmdOp::FrameEdit, _) => "Frame  :",
        (CmdOp::FrameParameters, _) => "Param  :",
        (
            CmdOp::FileInput
            | CmdOp::FileOutput
            | CmdOp::FileEdit
            | CmdOp::FileExecute
            | CmdOp::FileGlobalInput
            | CmdOp::FileGlobalOutput,
            _,
        ) => "File   :",
        (CmdOp::Help, _) => "Topic  :",
        (CmdOp::Verify, _) => "Verify ?",
        _ => "        ",
    }
}

/// Show `prompt` on the bottom line, ready for the reply. Returns the row used.
fn show_prompt(terminal: &mut dyn Terminal, prompt: &str) -> u16 {
    let row = terminal.size().height.saturating_sub(1);
    terminal.move_cursor(0, row);
    terminal.clear_eol();
    terminal.write_str(prompt);
    terminal.write_char(' ');
    terminal.flush();
    row
}

fn clear_prompt(terminal: &mut dyn Terminal, row: u16) {
    terminal.move_cursor(0, row);
    terminal.clear_eol();
    terminal.flush();
}

/// Show `prompt` on the bottom line and read a one-line reply. Enter accepts
/// it and Esc fails the command. The line is cleared afterwards.
fn read_line_reply(terminal: &mut dyn Terminal, prompt: &str) -> Result<String, ExecOutcome> {
    use crossterm::event::KeyEventKind;

    let row = show_prompt(terminal, prompt);
    let mut reply = String::new();
    let result = loop {
        let Ok(key) = terminal.read_key() else {
            break Err(ExecOutcome::Failure);
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        match keybind::resolve_prompt_key(key) {
            PromptAction::Accept => break Ok(reply),
            PromptAction::Cancel => break Err(ExecOutcome::Failure),
            PromptAction::Backspace => {
                if reply.pop().is_some() {
                    show_prompt(terminal, prompt);
                    terminal.write_str(&reply);
                    terminal.flush();
                }
            }
            PromptAction::Char(ch) => {
                reply.push(ch);
                terminal.write_char(ch);
                terminal.flush();
            }
            PromptAction::Ignore => {}
        }
    };
    clear_prompt(terminal, row);
    result
}

/// Show `prompt` on the bottom line and wait for Y, N, A or Q (either case).
/// Esc counts as Q; any other key beeps. The line is cleared afterwards.
fn read_verify_reply(terminal: &mut dyn Terminal, prompt: &str) -> Result<char, ExecOutcome> {
    use crossterm::event::{KeyCode, KeyEventKind};

    let row = show_prompt(terminal, prompt);

    let reply = loop {
        let key = terminal.read_key().map_err(|_| ExecOutcome::Failure)?;
        if key.kind == KeyEventKind::Release {
            continue;
        }
        match key.code {
            KeyCode::Char(c) if matches!(c.to_ascii_uppercase(), 'Y' | 'N' | 'A' | 'Q') => {
                break c.to_ascii_uppercase();
            }
            KeyCode::Esc => break 'Q',
            _ => {
                terminal.beep();
                terminal.flush();
            }
        }
    };

    clear_prompt(terminal, row);
    Ok(reply)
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
