//! Recursive descent compiler for Ludwig command strings.
//!
//! Transforms a textual command string into a tree-structured [`CompiledCode`].

mod cmd_table;
use cmd_table::{CmdInfo, LeadParamKind, is_command_char, name_to_info};

#[cfg(test)]
mod tests;

use itertools::Itertools;
use std::iter::Peekable;

use anyhow::{Result, bail};

use crate::code::{CmdOp, CompiledCode, ExitHandler, ExitLevels, Instruction, RepeatCount};
use crate::lead_param::LeadParam;
use crate::marks::{MarkId, NUMBERED_MARK_RANGE};
use crate::trail_param::TrailParam;

const MAX_COUNT: usize = 65535;

/// Selects which of Ludwig's two sets of command names the compiler accepts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CommandSet {
    /// The original command names (`A`, `YA`, `*U`, ...), selected by `-o`.
    #[default]
    Old,
    /// The revised command names (`AL`, `AW`, `TCU`, ...), selected by `-O`.
    New,
}

/// Delimiter of a trailing parameter whose value the user is asked for when
/// the command runs.
const PROMPT_DELIM: char = '&';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompileMode {
    /// Everything comes from the source text, including trailing parameters.
    Full,
    /// One command typed at the keyboard; its trailing parameters are prompted for.
    Immediate,
}

/// Compile a Ludwig command string using the old command set.
///
/// # Errors
/// Returns an error if the input has invalid syntax or unknown commands.
pub fn compile(input: &str) -> Result<CompiledCode> {
    compile_for(input, CommandSet::Old)
}

/// Compile a Ludwig command string into a [`CompiledCode`] tree, recognising
/// the command names of `command_set`.
///
/// # Errors
/// Returns an error if the input has invalid syntax or unknown commands.
pub fn compile_for(input: &str, command_set: CommandSet) -> Result<CompiledCode> {
    let mut compiler = Compiler {
        chars: input.chars().peekable(),
        command_set,
        mode: CompileMode::Full,
    };
    let code = compiler.compile_sequence()?;
    compiler.skip_whitespace_and_comments();
    if compiler.chars.peek().is_some() {
        bail!("Syntax error: unexpected characters after commands.");
    }
    Ok(code)
}

/// Compile one command typed at the keyboard after the command introducer.
///
/// Keys are taken from `keys` only up to the end of the command, so `keys`
/// may block waiting for the user. Trailing parameters are not read from
/// `keys`: each becomes an empty `&`-delimited parameter, so the user is
/// prompted for its value when the command runs. A compound command
/// `n(...)` is read in full, including the trailing parameters of the
/// commands inside it. Neither form takes an exit handler.
///
/// # Errors
/// Returns an error if the keys do not form a valid command.
pub fn compile_immediate(
    keys: impl Iterator<Item = char>,
    command_set: CommandSet,
) -> Result<CompiledCode> {
    let mut compiler = Compiler {
        chars: keys.peekable(),
        command_set,
        mode: CompileMode::Immediate,
    };
    let instruction = compiler.compile_command()?;
    Ok(CompiledCode::new(vec![instruction]))
}

struct Compiler<I: Iterator<Item = char>> {
    chars: Peekable<I>,
    command_set: CommandSet,
    mode: CompileMode,
}

impl<I: Iterator<Item = char>> Compiler<I> {
    /// Parse a sequence of instructions until a terminator (EOF, `)`, `]`, `:`).
    fn compile_sequence(&mut self) -> Result<CompiledCode> {
        let mut instructions = Vec::new();
        loop {
            self.skip_whitespace_and_comments();
            match self.chars.peek() {
                None | Some(')' | ']' | ':') => break,
                _ => {
                    let instr = self.compile_command()?;
                    instructions.push(instr);
                }
            }
        }
        Ok(CompiledCode::new(instructions))
    }

    /// Parse one command: leading param, then `(` for compound or command name for simple.
    fn compile_command(&mut self) -> Result<Instruction> {
        self.skip_whitespace_and_comments();
        let lead = self.parse_leading_param()?;

        self.skip_whitespace_and_comments();
        match self.chars.peek() {
            Some(&'(') => self.compile_compound(lead),
            _ => self.compile_simple(lead),
        }
    }

    /// Parse a compound command: `(body)` with optional exit handler.
    fn compile_compound(&mut self, lead: LeadParam) -> Result<Instruction> {
        // Consume '('
        self.chars.next();

        let repeat = match lead {
            LeadParam::None | LeadParam::Plus => RepeatCount::Once,
            LeadParam::Pint(n) => RepeatCount::Times(n),
            LeadParam::Pindef => RepeatCount::Indefinite,
            _ => bail!("Syntax error: invalid leading parameter for compound command."),
        };

        let mode = std::mem::replace(&mut self.mode, CompileMode::Full);
        let body = self.compile_sequence();
        self.mode = mode;
        let body = body?;

        // Expect ')'
        match self.chars.next() {
            Some(')') => {}
            _ => bail!("Syntax error: unclosed parenthesis."),
        }

        let exit_handler = self.parse_exit_handler()?;

        Ok(Instruction::CompoundCmd {
            repeat,
            body,
            exit_handler,
        })
    }

    /// Parse a simple command (or exit command) with optional trailing param and exit handler.
    fn compile_simple(&mut self, lead: LeadParam) -> Result<Instruction> {
        let cmd = self.parse_command()?;

        // Handle exit commands
        match cmd.op {
            CmdOp::ExitSuccess => {
                let levels = match lead {
                    LeadParam::None | LeadParam::Plus => ExitLevels::Count(1),
                    LeadParam::Pint(n) => ExitLevels::Count(n),
                    LeadParam::Pindef => ExitLevels::All,
                    _ => bail!("Syntax error: invalid leading parameter for XS."),
                };
                let _ = self.parse_exit_handler()?;
                return Ok(Instruction::ExitSuccess(levels));
            }
            CmdOp::ExitFailure => {
                let levels = match lead {
                    LeadParam::None | LeadParam::Plus => ExitLevels::Count(1),
                    LeadParam::Pint(n) => ExitLevels::Count(n),
                    LeadParam::Pindef => ExitLevels::All,
                    _ => bail!("Syntax error: invalid leading parameter for XF."),
                };
                let _ = self.parse_exit_handler()?;
                return Ok(Instruction::ExitFailure(levels));
            }
            CmdOp::ExitAbort => {
                if lead != LeadParam::None && lead != LeadParam::Plus {
                    bail!("Syntax error: XA does not accept a leading parameter.");
                }
                let _ = self.parse_exit_handler()?;
                return Ok(Instruction::ExitAbort);
            }
            _ => {}
        }

        // Validate leading parameter
        let kind = lead_param_kind(&lead);
        if !cmd.allows_lead(kind) {
            bail!("Syntax error.");
        }
        // A zero count is meaningless for G (Go rejects it as a syntax error).
        if cmd.op == CmdOp::Get && lead == LeadParam::Pint(0) {
            bail!("Syntax error.");
        }

        // Parse trailing parameters if needed.
        // For multi-tpar commands (like R/search/replace/), all tpars share the
        // same delimiter: delim text1 delim text2 delim ...
        let mut tpars = Vec::new();
        if self.mode == CompileMode::Immediate {
            tpars.resize(
                usize::from(cmd.tpar_count),
                TrailParam::new(PROMPT_DELIM, String::new()),
            );
        } else if cmd.tpar_count > 0 {
            let first = self.parse_trailing_param()?;
            let delim = first.delim;
            tpars.push(first);
            for _ in 1..cmd.tpar_count {
                tpars.push(self.parse_trailing_param_with_delim(delim)?);
            }
        }

        let exit_handler = self.parse_exit_handler()?;

        Ok(Instruction::SimpleCmd {
            op: cmd.op,
            lead,
            tpars,
            exit_handler,
        })
    }

    /// Parse an optional exit handler: `[success_code : fail_code]`.
    fn parse_exit_handler(&mut self) -> Result<Option<ExitHandler>> {
        // Looking for `[` would wait for a key that belongs to whatever the
        // user does after this command.
        if self.mode == CompileMode::Immediate {
            return Ok(None);
        }
        self.skip_whitespace_and_comments();
        if self.chars.peek() != Some(&'[') {
            return Ok(None);
        }
        self.chars.next(); // consume '['

        let on_success = {
            let code = self.compile_sequence()?;
            if code.instructions().is_empty() {
                None
            } else {
                Some(code)
            }
        };

        // Check for ':' separator or ']' end
        let on_failure = match self.chars.peek() {
            Some(&':') => {
                self.chars.next(); // consume ':'
                let code = self.compile_sequence()?;
                if code.instructions().is_empty() {
                    None
                } else {
                    Some(code)
                }
            }
            _ => None,
        };

        match self.chars.next() {
            Some(']') => {}
            _ => bail!("Syntax error: unclosed exit handler bracket."),
        }

        Ok(Some(ExitHandler {
            on_success,
            on_failure,
        }))
    }

    /// Parse leading parameter (digits, +, -, >, <, @, =, %).
    fn parse_leading_param(&mut self) -> Result<LeadParam> {
        let buf: String = self
            .chars
            .peeking_take_while(|&ch| {
                ch.is_ascii_digit()
                    || matches!(ch, '-' | '+' | '=' | '%' | '@' | '<' | '>' | ',' | '.')
            })
            .collect();
        if buf.is_empty() {
            return Ok(LeadParam::None);
        }
        match buf.as_str() {
            "+" => Ok(LeadParam::Plus),
            "-" => Ok(LeadParam::Minus),
            ">" | "." => Ok(LeadParam::Pindef),
            "<" | "," => Ok(LeadParam::Nindef),
            "@" => Ok(LeadParam::Marker(MarkId::Numbered(1))),
            s if s.starts_with('@') => {
                let id = s[1..].parse::<u8>()?;
                if !NUMBERED_MARK_RANGE.contains(&id) {
                    bail!("Syntax error: marker ID must be between 1 and 9.");
                }
                Ok(LeadParam::Marker(MarkId::Numbered(id)))
            }
            s if s.starts_with('=') => Ok(LeadParam::Marker(MarkId::Equals)),
            s if s.starts_with('%') => Ok(LeadParam::Marker(MarkId::Modified)),
            s if s.starts_with('+') => Ok(LeadParam::Pint(parse_count(&s[1..], &buf)?)),
            s if s.starts_with('-') => Ok(LeadParam::Nint(parse_count(&s[1..], &buf)?)),
            s => Ok(LeadParam::Pint(parse_count(s, &buf)?)),
        }
    }

    /// Parse a command name (1-3 chars, may start with `*` for prefix commands).
    fn parse_command(&mut self) -> Result<CmdInfo> {
        let mut name = String::new();
        // Collect up to 3 alphabetic chars
        while let Some(&ch) = self.chars.peek() {
            if is_command_char(ch) && name.len() < 3 {
                name.push(ch.to_ascii_lowercase());
                self.chars.next();
                // Check if this is a known command name
                if let Some(info) = name_to_info(self.command_set, &name) {
                    // If it's known, we can return it immediately
                    return Ok(info);
                }
            } else {
                break;
            }
        }
        if name.is_empty() {
            bail!("Syntax error: expected command name.");
        }
        bail!("Syntax error: unknown command '{}'.", name.to_uppercase());
    }

    /// Parse a trailing parameter: delimiter-bounded string.
    fn parse_trailing_param(&mut self) -> Result<TrailParam> {
        let delim = match self.chars.next() {
            Some(c) if c.is_ascii_punctuation() => c,
            _ => bail!("Syntax error: expected trailing parameter delimiter."),
        };
        self.parse_trailing_param_with_delim(delim)
    }

    /// Parse a trailing parameter using a known delimiter.
    fn parse_trailing_param_with_delim(&mut self, delim: char) -> Result<TrailParam> {
        let mut content = String::new();
        loop {
            match self.chars.next() {
                Some(c) if c == delim => return Ok(TrailParam::new(delim, content)),
                Some(c) => content.push(c),
                None => bail!("Syntax error: unclosed trailing parameter."),
            }
        }
    }

    /// Skip whitespace and `!`-to-end-of-line comments.
    fn skip_whitespace_and_comments(&mut self) {
        loop {
            match self.chars.peek() {
                Some(&ch) if ch.is_ascii_whitespace() => {
                    self.chars.next();
                }
                Some(&'!') => {
                    // Skip to end of line
                    self.chars.next();
                    while let Some(&ch) = self.chars.peek() {
                        if ch == '\n' {
                            self.chars.next();
                            break;
                        }
                        self.chars.next();
                    }
                }
                _ => break,
            }
        }
    }
}

fn lead_param_kind(lp: &LeadParam) -> LeadParamKind {
    match lp {
        LeadParam::None => LeadParamKind::None,
        LeadParam::Plus => LeadParamKind::Plus,
        LeadParam::Minus => LeadParamKind::Minus,
        LeadParam::Pint(_) => LeadParamKind::Pint,
        LeadParam::Nint(_) => LeadParamKind::Nint,
        LeadParam::Pindef => LeadParamKind::Pindef,
        LeadParam::Nindef => LeadParamKind::Nindef,
        LeadParam::Marker(_) => LeadParamKind::Marker,
    }
}

fn parse_count(digits: &str, lead: &str) -> Result<usize> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        bail!("Invalid leading parameter: {lead}");
    }
    digits.bytes().try_fold(0usize, |count, b| {
        let count = count * 10 + usize::from(b - b'0');
        if count > MAX_COUNT {
            bail!("Count too large.");
        }
        Ok(count)
    })
}
