//! `ExecutionContext`: wraps `FrameSet` with interpreter state.
//!
//! This is the main "environment" passed through the interpreter.
//! Using a context type (rather than a bare `&mut Frame`) lets span commands
//! reach across frames and lets us track recursion depth.

use std::collections::HashSet;

use crate::cmd_result::CmdResult;
use crate::frame::Frame;
use crate::frame_set::{FrameSet, OOPS_FRAME_NAME};
use crate::screen::ScreenBackend;
use crate::terminal::Terminal;

mod file_cmds;
mod frame_cmds;
mod span_cmds;
mod tpar_analysis;

pub(crate) use span_cmds::parse_span_name;

/// The execution environment for the Ludwig interpreter.
pub(crate) struct ExecutionContext<'a> {
    /// The set of all frames and the global span registry.
    pub(crate) frame_set: &'a mut FrameSet,
    /// Current EX/EN nesting depth; capped at [`MAX_RECURSION_DEPTH`].
    pub(crate) recursion_depth: u32,
    /// Display backend for window commands and output messages.
    pub(crate) screen: &'a mut dyn ScreenBackend,
    /// Terminal for interactive prompting (None in batch mode).
    pub(crate) terminal: Option<&'a mut dyn Terminal>,
    /// V instructions answered A (always) during this run, keyed by
    /// instruction address. They succeed without prompting again.
    pub(crate) verify_always: HashSet<usize>,
}

/// Maximum allowed EX/EN recursion depth (spec section 9.8).
pub(crate) const MAX_RECURSION_DEPTH: u32 = 100;

impl<'a> ExecutionContext<'a> {
    pub(crate) fn new(frame_set: &'a mut FrameSet, screen: &'a mut dyn ScreenBackend) -> Self {
        Self {
            frame_set,
            recursion_depth: 0,
            screen,
            terminal: None,
            verify_always: HashSet::new(),
        }
    }

    pub(crate) fn with_terminal(
        frame_set: &'a mut FrameSet,
        screen: &'a mut dyn ScreenBackend,
        terminal: &'a mut dyn Terminal,
    ) -> Self {
        Self {
            frame_set,
            recursion_depth: 0,
            screen,
            terminal: Some(terminal),
            verify_always: HashSet::new(),
        }
    }

    /// Immutable reference to the current frame.
    pub(crate) fn current_frame(&self) -> &Frame {
        self.frame_set.current_frame()
    }

    /// Mutable reference to the current frame.
    pub(crate) fn current_frame_mut(&mut self) -> &mut Frame {
        self.frame_set.current_frame_mut()
    }

    /// Run a deleting command on the current frame, which appends the text it
    /// deletes to the given string, and move that text to the end of the OOPS
    /// frame. Text deleted from OOPS itself is discarded.
    pub(crate) fn delete_to_oops(
        &mut self,
        delete: impl FnOnce(&mut Frame, &mut String) -> CmdResult,
    ) -> CmdResult {
        let mut removed = String::new();
        let result = delete(self.current_frame_mut(), &mut removed);
        if !removed.is_empty() && self.current_frame().name() != OOPS_FRAME_NAME {
            self.frame_set.oops_frame_mut().append_deleted(&removed);
        }
        result
    }
}
