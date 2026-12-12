/// The result of executing a Ludwig command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CmdResult {
    Success,
    Failure(CmdFailure),
}

/// The reason a command failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CmdFailure {
    /// Not implemeneted yet, or doesn't exist
    NotImplemented,
    /// Movement or deletion past frame boundaries.
    OutOfRange,
    /// A mark referenced by the command is not set.
    MarkNotDefined,
    /// The leading parameter is not valid for this command.
    SyntaxError,
    /// A frame with the given name already exists.
    FrameExists,
    /// ED: a span with the target name already exists.
    SpanOfThatNameExists,
    /// EK: frame is the current frame, a special frame, or has files attached.
    CantKillFrame,
    /// ER: the return-frame chain is empty.
    NoReturnFrame,
    /// FI/FO/FE/FGI/FGO: a file is already open for this frame/global slot.
    FileAlreadyOpen,
    /// FI/FO/FE/FGI/FGO: the specified file does not exist or cannot be opened.
    FileOpenError,
    /// FK/FB/FS/FGR/FGW/FGB/FGK: no file is open for the requested slot.
    FileNotOpen,
    /// FS: frame has no output file open.
    NoOutputFile,
    /// OX: the command could not be started, or wrote nothing.
    CommandFailed,
    /// SD/ST/SJ/...: the named span does not exist.
    NoSuchSpan,
    /// UC: the command introducer is a named key, so it cannot be typed as text.
    NonprintableIntroducer,
    /// The command needs a terminal, so it cannot run in batch mode.
    ScreenModeOnly,
}

impl CmdFailure {
    /// The message Ludwig shows for this failure, if any. Failures without a
    /// message (e.g. out of range) fail silently apart from COMMAND FAILED.
    pub fn message(&self) -> Option<&'static str> {
        match self {
            CmdFailure::MarkNotDefined => Some("Mark Not Defined."),
            CmdFailure::NoSuchSpan => Some("No such span."),
            CmdFailure::NonprintableIntroducer => Some("Command Introducer is not printable"),
            CmdFailure::ScreenModeOnly => Some("Command allowed in screen mode only."),
            _ => None,
        }
    }
}

impl CmdResult {
    pub fn is_success(&self) -> bool {
        matches!(self, CmdResult::Success)
    }
}
