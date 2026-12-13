//! `FrameSet`: collection of named frames and the global span registry.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::code::{CompiledCode, ExecOutcome};
use crate::compiler::{CommandSet, compile_for};
use crate::exec_context::ExecutionContext;
use crate::file_io::{self, FileHandle};
use crate::frame::{Frame, FrameOptions, FrameRegistry, KeyboardMode, default_tab_stops};
use crate::interpreter;
use crate::keybind::DEFAULT_COMMAND_INTRODUCER;
use crate::marks::MarkId;
use crate::screen::{BatchScreenBackend, ScreenBackend};
use crate::span::{Span, SpanRegistry};
use crate::terminal::Terminal;

pub const DEFAULT_FRAME_NAME: &str = "LUDWIG";
pub const COMMAND_FRAME_NAME: &str = "COMMAND";
pub const HEAP_FRAME_NAME: &str = "HEAP";
pub const OOPS_FRAME_NAME: &str = "OOPS";
pub const SPECIAL_FRAME_NAMES: &[&str] = &[COMMAND_FRAME_NAME, HEAP_FRAME_NAME, OOPS_FRAME_NAME];

/// Default parameters applied to newly-created frames.
/// Updated by EP with the `$` prefix.
#[derive(Debug, Clone)]
pub struct FrameDefaults {
    pub left_margin: usize,
    pub right_margin: usize,
    pub margin_top: usize,
    pub margin_bottom: usize,
    pub tab_stops: Vec<bool>,
    pub options: FrameOptions,
}

impl Default for FrameDefaults {
    fn default() -> Self {
        Self {
            left_margin: 0,
            right_margin: 79,
            margin_top: 0,
            margin_bottom: 0,
            tab_stops: default_tab_stops(),
            options: FrameOptions::default(),
        }
    }
}

/// A collection of named [`Frame`]s plus the global [`SpanRegistry`].
pub struct FrameSet {
    /// Global frame registry — no two frames may share a name.
    frames: FrameRegistry,
    /// Global span registry — no two spans may share a name.
    spans: SpanRegistry,
    current_name: String,
    next_bound_id: u32,
    /// Default parameters for newly-created frames (EP `$` prefix).
    pub defaults: FrameDefaults,
    /// Global keyboard mode (EP `K=`).
    pub keyboard_mode: KeyboardMode,
    /// Global input file (FGI) — shared across all frames.
    pub global_input: Option<FileHandle>,
    /// Global output file (FGO) — shared across all frames.
    pub global_output: Option<FileHandle>,
    /// Set to `true` by the `Q` command to signal that the editor should exit.
    pub quit_requested: bool,
    /// Set to `true` by the `UP` command to request suspension (interactive only).
    pub suspend_requested: bool,
    /// Set to `true` by the `US` command to request a subprocess shell (interactive only).
    pub subprocess_requested: bool,
    /// User-defined key bindings installed by the `UK` command.
    /// Key: canonical key name (e.g. "UP-ARROW", "a", "F1").
    /// Value: compiled procedure to execute when the key is pressed.
    pub user_key_bindings: HashMap<String, CompiledCode>,
    /// Command names recognised when compiling command strings.
    pub command_set: CommandSet,
    /// Key name that starts a command in interactive mode (EP `C=`): a
    /// single punctuation character or a named key such as `"F1"`.
    pub command_introducer: String,
}

impl FrameSet {
    /// Create a new empty frame set with the default main frame.
    #[must_use]
    pub fn empty() -> Self {
        Self::new(Frame::new(DEFAULT_FRAME_NAME))
    }

    /// Create a frame set from an initial buffer string.
    #[allow(clippy::should_implement_trait)]
    #[must_use]
    pub fn from_str(s: &str) -> Self {
        Self::new(Frame::from_str(DEFAULT_FRAME_NAME, s))
    }

    /// Wrap an existing frame as the default / current frame.
    /// Fresh special frames are also created.
    #[must_use]
    pub fn new(main_frame: Frame) -> Self {
        let mut frames = FrameRegistry::new();
        let main_name = main_frame.name().to_string();
        frames.insert(main_name.clone(), main_frame);
        for &name in SPECIAL_FRAME_NAMES {
            frames.insert(name.into(), Frame::new(name));
        }
        Self {
            frames,
            spans: SpanRegistry::new(),
            current_name: main_name,
            next_bound_id: 0,
            defaults: FrameDefaults::default(),
            keyboard_mode: KeyboardMode::default(),
            global_input: None,
            global_output: None,
            quit_requested: false,
            suspend_requested: false,
            subprocess_requested: false,
            user_key_bindings: HashMap::new(),
            command_set: CommandSet::default(),
            command_introducer: DEFAULT_COMMAND_INTRODUCER.to_string(),
        }
    }

    /// The command introducer as a character, or `None` when it is a named key.
    #[must_use]
    pub fn command_introducer_char(&self) -> Option<char> {
        let mut chars = self.command_introducer.chars();
        match (chars.next(), chars.next()) {
            (Some(ch), None) => Some(ch),
            _ => None,
        }
    }

    /// Compile a command string using this frame set's command set.
    ///
    /// # Errors
    /// Returns an error if the input has invalid syntax or unknown commands.
    pub fn compile(&self, input: &str) -> anyhow::Result<CompiledCode> {
        compile_for(input, self.command_set)
    }

    /// Create a new frame whose parameters are initialised from `defaults`.
    #[must_use]
    pub fn create_frame_from_defaults(&self, name: &str) -> Frame {
        let mut f = Frame::new(name);
        f.left_margin = self.defaults.left_margin;
        f.right_margin = self.defaults.right_margin;
        f.margin_top = self.defaults.margin_top;
        f.margin_bottom = self.defaults.margin_bottom;
        f.tab_stops.clone_from(&self.defaults.tab_stops);
        f.options = self.defaults.options.clone();
        f
    }

    /// Set the current frame name directly (used by ED/ER).
    pub fn set_current_name(&mut self, name: String) {
        self.current_name = name;
    }

    /// Insert a frame by name (name is normalised to UPPERCASE).
    pub fn insert_frame(&mut self, name: &str, frame: Frame) {
        self.frames.insert(normalise(name), frame);
    }

    /// Remove a frame by name. Returns the removed frame if it existed.
    pub fn remove_frame(&mut self, name: &str) -> Option<Frame> {
        self.frames.remove(&normalise(name))
    }

    /// Return all frame names (for iterating to fix return pointers in EK).
    #[must_use]
    pub fn frame_names(&self) -> Vec<String> {
        self.frames.names()
    }

    /// Name of the current frame.
    #[must_use]
    pub fn current_name(&self) -> &str {
        &self.current_name
    }

    /// Name of the HEAP frame.
    #[must_use]
    pub fn heap_name(&self) -> &str {
        HEAP_FRAME_NAME
    }

    /// Immutable reference to the current frame.
    ///
    /// # Panics
    /// Panics if the current frame does not exist. This should never happen if the frame set is manipulated correctly.
    #[must_use]
    pub fn current_frame(&self) -> &Frame {
        self.frames
            .get(&self.current_name)
            .expect("current frame must exist")
    }

    /// Mutable reference to the current frame.
    pub fn current_frame_mut(&mut self) -> &mut Frame {
        self.frames
            .get_mut(&self.current_name)
            .expect("current frame must exist")
    }

    /// Check whether the current frame has been modified.
    #[must_use]
    pub fn modified(&self) -> bool {
        self.current_frame().get_mark(MarkId::Modified).is_some()
    }

    /// Execute compiled code with a caller-provided screen backend.
    ///
    /// Pass `&mut screen` (a [`Screen`]) in interactive mode so that window
    /// commands update the viewport and output is buffered for display.
    pub fn execute_with_screen(
        &mut self,
        code: &CompiledCode,
        screen: &mut dyn ScreenBackend,
    ) -> ExecOutcome {
        self.execute_with_screen_and_terminal(code, screen, None)
    }

    pub fn execute_with_screen_and_terminal(
        &mut self,
        code: &CompiledCode,
        screen: &mut dyn ScreenBackend,
        terminal: Option<&mut dyn Terminal>,
    ) -> ExecOutcome {
        let mut ctx = match terminal {
            Some(t) => ExecutionContext::with_terminal(self, screen, t),
            None => ExecutionContext::new(self, screen),
        };
        interpreter::execute(&mut ctx, code)
    }

    /// Execute compiled code in batch mode (no-op screen backend, output to stdout).
    ///
    /// All existing callers and tests use this convenience wrapper.
    pub fn execute(&mut self, code: &CompiledCode) -> ExecOutcome {
        let mut screen = BatchScreenBackend;
        self.execute_with_screen(code, &mut screen)
    }

    /// Mutable reference to the HEAP frame.
    pub fn heap_frame_mut(&mut self) -> &mut Frame {
        self.frames
            .get_mut(HEAP_FRAME_NAME)
            .expect("HEAP frame must exist")
    }

    /// Mutable reference to the OOPS frame.
    pub fn oops_frame_mut(&mut self) -> &mut Frame {
        self.frames
            .get_mut(OOPS_FRAME_NAME)
            .expect("OOPS frame must exist")
    }

    /// Immutable reference to a frame by name.
    #[must_use]
    pub fn get_frame(&self, name: &str) -> Option<&Frame> {
        self.frames.get(&normalise(name))
    }

    /// Mutable reference to a frame by name.
    pub fn get_frame_mut(&mut self, name: &str) -> Option<&mut Frame> {
        self.frames.get_mut(&normalise(name))
    }

    /// Test whether a frame exists.
    #[must_use]
    pub fn contains_frame(&self, name: &str) -> bool {
        self.frames.contains(&normalise(name))
    }

    /// Look up a span by name (case-insensitive).
    #[must_use]
    pub fn get_span(&self, name: &str) -> Option<&Span> {
        self.spans.get(&normalise(name))
    }

    /// Look up a span by name (case-insensitive), mutable.
    pub fn get_span_mut(&mut self, name: &str) -> Option<&mut Span> {
        self.spans.get_mut(&normalise(name))
    }

    /// Insert or replace a span by name. Name is normalised to UPPERCASE.
    pub fn insert_span(&mut self, name: &str, span: Span) {
        self.spans.insert(normalise(name), span);
    }

    /// Remove a span by name, returning it if it existed.
    pub fn remove_span(&mut self, name: &str) -> Option<Span> {
        self.spans.remove(&normalise(name))
    }

    /// Test whether a span exists.
    #[must_use]
    pub fn contains_span(&self, name: &str) -> bool {
        self.spans.contains(&normalise(name))
    }

    /// Get a list of all span names, sorted case-insensitively.
    #[must_use]
    pub fn sorted_span_names(&self) -> Vec<&str> {
        self.spans.sorted_names()
    }

    /// Get a list of all frame names, sorted case-insensitively.
    #[must_use]
    pub fn sorted_frame_names(&self) -> Vec<&str> {
        self.frames.sorted_names()
    }

    /// Path of the input file attached to frame `name`, if any.
    #[must_use]
    pub fn frame_input_path(&self, name: &str) -> Option<&std::path::Path> {
        self.get_frame(name)?
            .input_file
            .as_ref()
            .map(|fh| fh.path.as_path())
    }

    /// Path of the output file for frame `name`, if any.
    ///
    /// The file named on the command line is the main frame's output file
    /// (see [`open_main_output`](Self::open_main_output)).
    #[must_use]
    pub fn frame_output_path(&self, name: &str) -> Option<&std::path::Path> {
        self.get_frame(name)?
            .output_file
            .as_ref()
            .map(|fh| fh.path.as_path())
    }

    /// Whether frame `name` has been modified.
    #[must_use]
    pub fn frame_modified(&self, name: &str) -> bool {
        self.get_frame(name)
            .is_some_and(|f| f.get_mark(MarkId::Modified).is_some())
    }

    /// Open `path` as the main frame's output file.
    ///
    /// Mirrors Ludwig's start-up handling of the file named on the command
    /// line: output goes to a temp file beside `path`, which
    /// [`close_files`](Self::close_files) renames into place if the main
    /// frame was modified, and which `FK` discards.
    ///
    /// # Errors
    /// Returns an error naming `path` if the temp file cannot be created.
    pub fn open_main_output(&mut self, path: &Path) -> anyhow::Result<()> {
        let fh = file_io::open_output(path, false, 1, false).map_err(|e| {
            anyhow::Error::new(e).context(format!("Failed to open {}", path.display()))
        })?;
        let Some(main) = self.frames.get_mut(DEFAULT_FRAME_NAME) else {
            file_io::delete_temp(&fh);
            anyhow::bail!("main frame missing");
        };
        if let Some(old) = main.output_file.replace(fh) {
            file_io::delete_temp(&old);
        }
        Ok(())
    }

    /// Close every open file before the editor exits.
    ///
    /// Mirrors Ludwig's `quit_close_files`:
    /// - every frame's input file is closed;
    /// - a modified frame's output file (for the main frame, the file named
    ///   on the command line) receives the frame's text and is renamed into
    ///   place; an unmodified frame's temp file is deleted;
    /// - the global input file is closed and the global output file is
    ///   renamed into place.
    ///
    /// Every file is attempted even if an earlier one fails, so one bad path
    /// does not lose the others.
    ///
    /// Returns the path and line count of each frame output file written,
    /// in frame-name order.
    ///
    /// An output file whose target was changed on disk since it was opened
    /// gets Ludwig's "... was modified by another process" warning before it
    /// is replaced. Warnings go to stdout; use
    /// [`close_files_with_screen`](Self::close_files_with_screen) to send them
    /// elsewhere.
    ///
    /// # Errors
    /// Returns the first failure, naming the file that could not be saved.
    pub fn close_files(&mut self) -> anyhow::Result<Vec<(PathBuf, usize)>> {
        self.close_files_with_screen(&mut BatchScreenBackend)
    }

    /// [`close_files`](Self::close_files), sending warnings to `screen`.
    ///
    /// # Errors
    /// As for [`close_files`](Self::close_files).
    pub fn close_files_with_screen(
        &mut self,
        screen: &mut dyn ScreenBackend,
    ) -> anyhow::Result<Vec<(PathBuf, usize)>> {
        let mut errors: Vec<anyhow::Error> = Vec::new();
        let mut saved = Vec::new();

        let mut names = self.frame_names();
        names.sort();
        for name in names {
            let Some(frame) = self.frames.get_mut(&name) else {
                continue;
            };
            frame.input_file = None;
            let Some(mut fh) = frame.output_file.take() else {
                continue;
            };
            if frame.get_mark(MarkId::Modified).is_none() {
                file_io::delete_temp(&fh);
                continue;
            }
            if let Some(msg) = file_io::changed_on_disk_warning(&fh) {
                screen.output_line(&msg);
            }
            let text = frame.text();
            let result = file_io::write_all(&mut fh, &text)
                .and_then(|()| file_io::finalize_output(&mut fh, true));
            match result {
                Ok(()) => saved.push((fh.path.clone(), text.lines().count())),
                Err(e) => errors.push(save_error(e, &fh.path)),
            }
        }

        self.global_input = None;
        if let Some(mut fh) = self.global_output.take() {
            if let Some(msg) = file_io::changed_on_disk_warning(&fh) {
                screen.output_line(&msg);
            }
            if let Err(e) = file_io::finalize_output(&mut fh, true) {
                errors.push(save_error(e, &fh.path));
            }
        }

        match errors.into_iter().next() {
            Some(e) => Err(e),
            None => Ok(saved),
        }
    }

    /// Allocate two fresh `SpanBound` mark IDs. IDs are monotone and never reused.
    ///
    /// The returned `MarkId::SpanBound` values are NOT yet placed in the `MarkSet`;
    /// call [`set_mark_at`](Frame::set_mark_at) to record their positions.
    pub fn alloc_span_bounds(&mut self) -> (MarkId, MarkId) {
        let a = self.next_bound_id;
        self.next_bound_id += 1;
        let b = self.next_bound_id;
        self.next_bound_id += 1;
        (MarkId::SpanBound(a), MarkId::SpanBound(b))
    }
}

fn normalise(s: &str) -> String {
    s.to_uppercase()
}

/// Wrap an I/O error with the name of the file that could not be saved.
fn save_error(e: io::Error, path: &Path) -> anyhow::Error {
    anyhow::Error::new(e).context(format!("Failed to save {}", path.display()))
}

impl fmt::Display for FrameSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.current_frame())
    }
}

#[cfg(test)]
#[path = "frame_set/integration_tests.rs"]
mod integration_tests;
