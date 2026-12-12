//! Command registry: per-command-set name tables, command attributes and
//! leading-parameter validation.

use phf::{Map, phf_map};

use super::CommandSet;
use crate::code::CmdOp;

macro_rules! lead_param_mask {
    ($($kind:ident),* $(,)?) => {
        {
            0u8 $(| (1u8 << (LeadParamKind::$kind as u8)))*
        }
    };
}

/// Which kinds of leading parameter are accepted (used for validation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LeadParamKind {
    None = 0,
    Plus = 1,
    Minus = 2,
    Pint = 3,
    Nint = 4,
    Pindef = 5,
    Nindef = 6,
    Marker = 7,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CmdInfo {
    pub(super) op: CmdOp,
    pub(super) allowed_leads: u8,
    pub(super) tpar_count: u8,
}

impl CmdInfo {
    pub(super) fn allows_lead(&self, kind: LeadParamKind) -> bool {
        (self.allowed_leads & (1u8 << (kind as u8))) != 0
    }
}

/// Command names of the old command set, mapped to their opcodes.
static OLD_NAMES: Map<&'static str, CmdOp> = phf_map! {
    "a" => CmdOp::Advance,
    "br" => CmdOp::Bridge,
    "c" => CmdOp::InsertChar,
    "d" => CmdOp::DeleteChar,
    "ed" => CmdOp::FrameEdit,
    "ek" => CmdOp::FrameKill,
    "en" => CmdOp::SpanExecuteNoRecompile,
    "eof" => CmdOp::EqualEof,
    "eol" => CmdOp::EqualEol,
    "eop" => CmdOp::EqualEop,
    "ep" => CmdOp::FrameParameters,
    "eqc" => CmdOp::EqualColumn,
    "eqm" => CmdOp::EqualMark,
    "eqs" => CmdOp::EqualString,
    "er" => CmdOp::FrameReturn,
    "ex" => CmdOp::SpanExecute,
    "fb" => CmdOp::FileRewind,
    "fe" => CmdOp::FileEdit,
    "fgb" => CmdOp::FileGlobalRewind,
    "fgi" => CmdOp::FileGlobalInput,
    "fgk" => CmdOp::FileGlobalKill,
    "fgo" => CmdOp::FileGlobalOutput,
    "fgr" => CmdOp::FileRead,
    "fgw" => CmdOp::FileWrite,
    "fi" => CmdOp::FileInput,
    "fk" => CmdOp::FileKill,
    "fo" => CmdOp::FileOutput,
    "fs" => CmdOp::FileSave,
    "ft" => CmdOp::FileTable,
    "fx" => CmdOp::FileExecute,
    "g" => CmdOp::Get,
    "i" => CmdOp::InsertText,
    "j" => CmdOp::Jump,
    "k" => CmdOp::DeleteLine,
    "l" => CmdOp::InsertLine,
    "m" => CmdOp::Mark,
    "n" => CmdOp::Next,
    "o" => CmdOp::OvertypeText,
    "q" => CmdOp::Quit,
    "r" => CmdOp::Replace,
    "sa" => CmdOp::SpanAssign,
    "sc" => CmdOp::SpanCopy,
    "sd" => CmdOp::SpanDefine,
    "si" => CmdOp::SpanIndex,
    "sj" => CmdOp::SpanJump,
    "sl" => CmdOp::SplitLine,
    "sr" => CmdOp::SpanCompile,
    "st" => CmdOp::SpanTransfer,
    "sw" => CmdOp::SwapLine,
    "uc" => CmdOp::UserCommandIntroducer,
    "uk" => CmdOp::UserKey,
    "up" => CmdOp::UserParent,
    "us" => CmdOp::UserSubprocess,
    "v" => CmdOp::Verify,
    "wb" => CmdOp::WindowBackward,
    "we" => CmdOp::WindowEnd,
    "wf" => CmdOp::WindowForward,
    "wh" => CmdOp::WindowSetHeight,
    "wl" => CmdOp::WindowLeft,
    "wm" => CmdOp::WindowMiddle,
    "wn" => CmdOp::WindowNew,
    "wr" => CmdOp::WindowRight,
    "ws" => CmdOp::WindowScroll,
    "wt" => CmdOp::WindowTop,
    "wu" => CmdOp::WindowUpdate,
    "xa" => CmdOp::ExitAbort,
    "xf" => CmdOp::ExitFailure,
    "xs" => CmdOp::ExitSuccess,
    "ya" => CmdOp::WordAdvance,
    "yc" => CmdOp::LineCentre,
    "yd" => CmdOp::WordDelete,
    "yf" => CmdOp::LineFill,
    "yj" => CmdOp::LineJustify,
    "yl" => CmdOp::LineLeft,
    "yr" => CmdOp::LineRight,
    "ys" => CmdOp::LineSquash,
    "zb" => CmdOp::Backtab,
    "zc" => CmdOp::Return,
    "zd" => CmdOp::Down,
    "zh" => CmdOp::Home,
    "zl" => CmdOp::Left,
    "zr" => CmdOp::Right,
    "zt" => CmdOp::Tab,
    "zu" => CmdOp::Up,
    "zz" => CmdOp::Rubout,
    "\"" => CmdOp::DittoUp,
    "'" => CmdOp::DittoDown,
    "*e" => CmdOp::CaseEdit,
    "*l" => CmdOp::CaseLow,
    "*u" => CmdOp::CaseUp,
    "?" => CmdOp::InsertInvisible,
    "^" => CmdOp::ExecuteString,
    "{" => CmdOp::SetMarginLeft,
    "}" => CmdOp::SetMarginRight,
};

/// Command names of the new command set, mapped to their opcodes.
static NEW_NAMES: Map<&'static str, CmdOp> = phf_map! {
    "ac" => CmdOp::Jump,
    "al" => CmdOp::Advance,
    "ao" => CmdOp::Bridge,
    "ap" => CmdOp::AdvanceParagraph,
    "as" => CmdOp::Noop,
    "at" => CmdOp::Next,
    "aw" => CmdOp::NewWordAdvance,
    "bb" => CmdOp::Noop,
    "bc" => CmdOp::Noop,
    "bd" => CmdOp::Noop,
    "bi" => CmdOp::Noop,
    "bk" => CmdOp::Noop,
    "bm" => CmdOp::Noop,
    "bo" => CmdOp::Noop,
    "cc" => CmdOp::InsertChar,
    "cl" => CmdOp::InsertLine,
    "dc" => CmdOp::DeleteChar,
    "dl" => CmdOp::DeleteLine,
    "dp" => CmdOp::DeleteParagraph,
    "ds" => CmdOp::Noop,
    "dw" => CmdOp::NewWordDelete,
    "ed" => CmdOp::FrameEdit,
    "ek" => CmdOp::FrameKill,
    "eof" => CmdOp::EqualEof,
    "eol" => CmdOp::EqualEol,
    "eop" => CmdOp::EqualEop,
    "ep" => CmdOp::FrameParameters,
    "eqc" => CmdOp::EqualColumn,
    "eql" => CmdOp::Noop,
    "eqm" => CmdOp::EqualMark,
    "eqs" => CmdOp::EqualString,
    "er" => CmdOp::FrameReturn,
    "fb" => CmdOp::FileRewind,
    "fe" => CmdOp::FileEdit,
    "fgb" => CmdOp::FileGlobalRewind,
    "fgi" => CmdOp::FileGlobalInput,
    "fgk" => CmdOp::FileGlobalKill,
    "fgo" => CmdOp::FileGlobalOutput,
    "fgr" => CmdOp::FileRead,
    "fgw" => CmdOp::FileWrite,
    "fi" => CmdOp::FileInput,
    "fk" => CmdOp::FileKill,
    "fo" => CmdOp::FileOutput,
    "fs" => CmdOp::FileSave,
    "ft" => CmdOp::FileTable,
    "fx" => CmdOp::FileExecute,
    "g" => CmdOp::Get,
    "kb" => CmdOp::Backtab,
    "kc" => CmdOp::Return,
    "kd" => CmdOp::Down,
    "kh" => CmdOp::Home,
    "ki" => CmdOp::InsertMode,
    "kl" => CmdOp::Left,
    "km" => CmdOp::UserKey,
    "ko" => CmdOp::OvertypeMode,
    "kr" => CmdOp::Right,
    "kt" => CmdOp::Tab,
    "ku" => CmdOp::Up,
    "kx" => CmdOp::Rubout,
    "lr" => CmdOp::Noop,
    "ls" => CmdOp::Noop,
    "m" => CmdOp::Mark,
    "op" => CmdOp::UserParent,
    "os" => CmdOp::UserSubprocess,
    "ox" => CmdOp::OpSysCommand,
    "pc" => CmdOp::PositionColumn,
    "pl" => CmdOp::PositionLine,
    "q" => CmdOp::Quit,
    "r" => CmdOp::Replace,
    "sa" => CmdOp::SpanAssign,
    "sc" => CmdOp::SpanCopy,
    "sd" => CmdOp::SpanDefine,
    "se" => CmdOp::SpanExecuteNoRecompile,
    "sj" => CmdOp::SpanJump,
    "sm" => CmdOp::SpanTransfer,
    "sr" => CmdOp::SpanCompile,
    "st" => CmdOp::SpanIndex,
    "sx" => CmdOp::SpanExecute,
    "tb" => CmdOp::SplitLine,
    "tce" => CmdOp::CaseEdit,
    "tcl" => CmdOp::CaseLow,
    "tcu" => CmdOp::CaseUp,
    "tfc" => CmdOp::LineCentre,
    "tff" => CmdOp::LineFill,
    "tfj" => CmdOp::LineJustify,
    "tfl" => CmdOp::LineLeft,
    "tfr" => CmdOp::LineRight,
    "tfs" => CmdOp::LineSquash,
    "ti" => CmdOp::InsertText,
    "tn" => CmdOp::InsertInvisible,
    "to" => CmdOp::OvertypeText,
    "tr" => CmdOp::Noop,
    "ts" => CmdOp::SwapLine,
    "tx" => CmdOp::ExecuteString,
    "uc" => CmdOp::UserCommandIntroducer,
    "v" => CmdOp::Verify,
    "wb" => CmdOp::WindowBackward,
    "wc" => CmdOp::WindowMiddle,
    "we" => CmdOp::WindowEnd,
    "wf" => CmdOp::WindowForward,
    "wh" => CmdOp::WindowSetHeight,
    "wl" => CmdOp::WindowLeft,
    "wm" => CmdOp::WindowScroll,
    "wn" => CmdOp::WindowNew,
    "wo" => CmdOp::Noop,
    "wr" => CmdOp::WindowRight,
    "ws" => CmdOp::Noop,
    "wt" => CmdOp::WindowTop,
    "wu" => CmdOp::WindowUpdate,
    "xa" => CmdOp::ExitAbort,
    "xf" => CmdOp::ExitFailure,
    "xs" => CmdOp::ExitSuccess,
    "\"" => CmdOp::DittoUp,
    "'" => CmdOp::DittoDown,
    "{" => CmdOp::SetMarginLeft,
    "}" => CmdOp::SetMarginRight,
};

fn names(command_set: CommandSet) -> &'static Map<&'static str, CmdOp> {
    match command_set {
        CommandSet::Old => &OLD_NAMES,
        CommandSet::New => &NEW_NAMES,
    }
}

/// Allowed leading parameters and trailing parameter count for each opcode,
/// shared by both command sets. `None` for opcodes the compiler cannot emit.
fn attributes(op: CmdOp) -> Option<(u8, u8)> {
    let any = lead_param_mask!(None, Plus, Minus, Pint, Nint, Pindef, Nindef, Marker);
    let any_but_marker = lead_param_mask!(None, Plus, Minus, Pint, Nint, Pindef, Nindef);
    let counted = lead_param_mask!(None, Plus, Minus, Pint, Nint);
    let directional = lead_param_mask!(None, Plus, Minus);
    let forward_count = lead_param_mask!(None, Plus, Pint);
    let forward_repeat = lead_param_mask!(None, Plus, Pint, Pindef);
    let indefinite = lead_param_mask!(None, Plus, Minus, Pindef, Nindef);
    let plus = lead_param_mask!(None, Plus);
    let none = lead_param_mask!(None);

    let attrs = match op {
        CmdOp::Advance
        | CmdOp::AdvanceParagraph
        | CmdOp::DeleteChar
        | CmdOp::DeleteLine
        | CmdOp::DeleteParagraph
        | CmdOp::ExitAbort
        | CmdOp::ExitFailure
        | CmdOp::ExitSuccess
        | CmdOp::Jump
        | CmdOp::Noop
        | CmdOp::Return
        | CmdOp::SwapLine => (any, 0),

        CmdOp::CaseEdit
        | CmdOp::CaseLow
        | CmdOp::CaseUp
        | CmdOp::DittoDown
        | CmdOp::DittoUp
        | CmdOp::WordAdvance
        | CmdOp::WordDelete
        | CmdOp::NewWordAdvance
        | CmdOp::NewWordDelete => (any_but_marker, 0),
        CmdOp::Replace => (any_but_marker, 2),

        CmdOp::InsertChar | CmdOp::InsertLine | CmdOp::Mark => (counted, 0),
        CmdOp::Get | CmdOp::Next => (counted, 1),

        CmdOp::EqualEof | CmdOp::EqualEop => (directional, 0),
        CmdOp::Bridge
        | CmdOp::FileEdit
        | CmdOp::FileGlobalInput
        | CmdOp::FileGlobalOutput
        | CmdOp::FileInput
        | CmdOp::FileOutput
        | CmdOp::SpanJump => (directional, 1),

        CmdOp::Backtab
        | CmdOp::FrameReturn
        | CmdOp::PositionColumn
        | CmdOp::PositionLine
        | CmdOp::Tab
        | CmdOp::WindowSetHeight => (forward_count, 0),
        CmdOp::InsertText | CmdOp::OvertypeText | CmdOp::SpanCopy => (forward_count, 1),

        CmdOp::Down
        | CmdOp::FileRead
        | CmdOp::FileWrite
        | CmdOp::InsertInvisible
        | CmdOp::Left
        | CmdOp::LineCentre
        | CmdOp::LineFill
        | CmdOp::LineJustify
        | CmdOp::LineLeft
        | CmdOp::LineRight
        | CmdOp::LineSquash
        | CmdOp::Right
        | CmdOp::Rubout
        | CmdOp::Up
        | CmdOp::WindowBackward
        | CmdOp::WindowForward
        | CmdOp::WindowLeft
        | CmdOp::WindowRight => (forward_repeat, 0),
        CmdOp::SpanExecute | CmdOp::SpanExecuteNoRecompile => (forward_repeat, 1),

        CmdOp::EqualEol => (indefinite, 0),
        CmdOp::EqualColumn | CmdOp::EqualMark | CmdOp::EqualString => (indefinite, 1),

        CmdOp::FileGlobalKill
        | CmdOp::FileGlobalRewind
        | CmdOp::FileKill
        | CmdOp::FileRewind
        | CmdOp::FileSave
        | CmdOp::FileTable => (plus, 0),
        CmdOp::FileExecute | CmdOp::SpanCompile | CmdOp::SpanTransfer => (plus, 1),
        CmdOp::SpanAssign => (plus, 2),

        CmdOp::Home
        | CmdOp::InsertMode
        | CmdOp::OvertypeMode
        | CmdOp::Quit
        | CmdOp::SpanIndex
        | CmdOp::SplitLine
        | CmdOp::UserCommandIntroducer
        | CmdOp::UserParent
        | CmdOp::UserSubprocess
        | CmdOp::WindowEnd
        | CmdOp::WindowMiddle
        | CmdOp::WindowNew
        | CmdOp::WindowTop
        | CmdOp::WindowUpdate => (none, 0),
        CmdOp::ExecuteString
        | CmdOp::FrameEdit
        | CmdOp::FrameKill
        | CmdOp::FrameParameters
        | CmdOp::OpSysCommand
        | CmdOp::Verify => (none, 1),
        CmdOp::UserKey => (none, 2),

        CmdOp::SetMarginLeft | CmdOp::SetMarginRight => (lead_param_mask!(None, Minus), 0),
        CmdOp::SpanDefine => (lead_param_mask!(None, Plus, Minus, Pint, Marker), 1),
        CmdOp::WindowScroll => (lead_param_mask!(None, Plus, Pint, Nint, Pindef, Nindef), 0),

        _ => return None,
    };
    Some(attrs)
}

/// Look up a lower-case command name in `command_set`.
pub(super) fn name_to_info(command_set: CommandSet, name: &str) -> Option<CmdInfo> {
    let op = *names(command_set).get(name)?;
    let (allowed_leads, tpar_count) = attributes(op)?;
    Some(CmdInfo {
        op,
        allowed_leads,
        tpar_count,
    })
}

/// Check if a character is valid in a command name.
pub(super) fn is_command_char(ch: char) -> bool {
    matches!(ch, '\\' | '"' | '\'' | '*' | '{' | '}' | '?' | '^') || ch.is_ascii_alphabetic()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_named_command_has_attributes() {
        for command_set in [CommandSet::Old, CommandSet::New] {
            for (name, op) in names(command_set).entries() {
                assert!(
                    attributes(*op).is_some(),
                    "{command_set:?} command {name:?} ({op:?}) has no attributes"
                );
            }
        }
    }

    /// The compiler takes the first name that matches as it reads characters,
    /// so a name that is a prefix of another would hide the longer one.
    #[test]
    fn no_name_is_a_prefix_of_another() {
        for command_set in [CommandSet::Old, CommandSet::New] {
            let table = names(command_set);
            for short in table.keys() {
                for long in table.keys() {
                    assert!(
                        short == long || !long.starts_with(short),
                        "{command_set:?} command {short:?} hides {long:?}"
                    );
                }
            }
        }
    }
}
