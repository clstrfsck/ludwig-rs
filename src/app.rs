//! Application event loop for interactive mode.
//!
//! The `App` struct ties together the `FrameSet`, Screen, Terminal, and key bindings
//! into a main event loop.  Command execution always goes through the interpreter
//! via [`FrameSet::execute_with_screen`]; there is no parallel instruction loop here.

use anyhow::Result;

use crate::cmd_result::CmdResult;
use crate::compiler::compile_immediate;
use crate::frame::{EditCommands, KeyboardMode};
use crate::frame_set::FrameSet;
use crate::keybind::{self, KeyAction, PromptAction};
use crate::lead_param::LeadParam;
use crate::marks::MarkId;
use crate::position::Position;
use crate::screen::Screen;
use crate::terminal::Terminal;
use crate::trail_param::TrailParam;
use crossterm::event::{KeyEvent, KeyEventKind};

/// The characters of the keys typed at the terminal. Ends at the first key
/// that is not a plain character (Esc, Enter, ...), which cancels the command
/// being typed.
struct CommandKeys<'t> {
    terminal: &'t mut dyn Terminal,
}

impl Iterator for CommandKeys<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        loop {
            let key = self.terminal.read_key().ok()?;
            if key.kind == KeyEventKind::Release {
                continue;
            }
            return match keybind::resolve_prompt_key(key) {
                PromptAction::Char(ch) => Some(ch),
                PromptAction::Ignore => continue,
                PromptAction::Accept | PromptAction::Cancel | PromptAction::Backspace => None,
            };
        }
    }
}

/// The interactive application state.
pub struct App {
    pub frame_set: FrameSet,
    pub screen: Screen,
    pub file_path: Option<String>,
    pub running: bool,
    // Wrapping waits for the next typed character, because a typed space is
    // consumed by the wrap rather than inserted.
    wrap_pending: bool,
    // Where the current run of typed text began. As in Ludwig, a run of typed
    // keys is one edit, so the Equals mark stays at its start; any other key,
    // or a wrap onto a new line, ends the run.
    typing_run_start: Option<Position>,
}

impl App {
    #[must_use]
    pub fn new(frame_set: FrameSet, screen: Screen, file_path: Option<String>) -> Self {
        Self {
            frame_set,
            screen,
            file_path,
            running: true,
            wrap_pending: false,
            typing_run_start: None,
        }
    }

    /// Run the main event loop.
    ///
    /// # Errors
    /// Returns an error if terminal initialization or cleanup fails.
    pub fn run(&mut self, terminal: &mut dyn Terminal) -> Result<()> {
        terminal.init()?;

        // Initial full redraw
        self.screen.invalidate();
        self.screen.redraw(self.frame_set.current_frame(), terminal);
        self.screen.fixup(self.frame_set.current_frame(), terminal);

        while self.running {
            self.screen.redraw(self.frame_set.current_frame(), terminal);
            let Ok(key) = terminal.read_key() else {
                continue;
            };

            // Check user-defined key bindings (UK command) first.
            if self.dispatch_user_key(key, terminal) {
                self.wrap_pending = false;
                self.typing_run_start = None;
                continue;
            }

            let action = keybind::resolve_key(key, &self.frame_set.command_introducer);
            self.handle_action(action, terminal);
        }

        terminal.cleanup()?;
        Ok(())
    }

    /// Handle a resolved key action.
    fn handle_action(&mut self, action: KeyAction, terminal: &mut dyn Terminal) {
        // Clear any message before processing
        self.screen
            .clear_message(self.frame_set.current_frame(), terminal);

        let wrap_pending = std::mem::take(&mut self.wrap_pending);
        let typing_run_start = self.typing_run_start.take();
        match action {
            KeyAction::InsertChar(ch) => {
                self.handle_insert_char(ch, wrap_pending, typing_run_start);
            }
            KeyAction::Command(cmd_str) => {
                self.execute_command_string(&cmd_str, terminal);
            }
            KeyAction::CommandIntroducer => {
                self.command_input(terminal);
            }
            KeyAction::ToggleMode => {
                self.frame_set.keyboard_mode = match self.frame_set.keyboard_mode {
                    KeyboardMode::Insert => KeyboardMode::Overtype,
                    KeyboardMode::Overtype => KeyboardMode::Insert,
                    KeyboardMode::Command => KeyboardMode::Insert,
                };
            }
            KeyAction::Resize => {
                let size = terminal.size();
                self.screen.resize(size);
                self.screen.redraw(self.frame_set.current_frame(), terminal);
            }
            KeyAction::Ignore => {}
        }

        self.screen.fixup(self.frame_set.current_frame(), terminal);
    }

    /// Handle inserting a character in insert or overtype mode.
    ///
    /// `run_start` is where the run of typed text this key continues began, if
    /// any. The Equals mark is left there, so the whole run reads as one edit.
    fn handle_insert_char(&mut self, ch: char, wrap_pending: bool, run_start: Option<Position>) {
        let keyboard_mode = self.frame_set.keyboard_mode;
        if matches!(keyboard_mode, KeyboardMode::Command) {
            return;
        }
        let frame = self.frame_set.current_frame_mut();
        let line_before = frame.dot().line;
        let consumed = wrap_pending && frame.wrap_at_right_margin(ch);
        let run_start = run_start.filter(|_| frame.dot().line == line_before);
        if consumed {
            return;
        }
        let start = run_start.unwrap_or_else(|| frame.dot());
        let tpar = TrailParam::from_str(&ch.to_string());
        let result = if matches!(keyboard_mode, KeyboardMode::Insert) {
            frame.cmd_insert_text(LeadParam::None, &tpar)
        } else {
            frame.cmd_overtype_text(LeadParam::None, &tpar)
        };
        if !matches!(result, CmdResult::Success) {
            return;
        }
        frame.set_mark_at(MarkId::Equals, start);
        self.wrap_pending = frame.options.auto_wrap && frame.dot().column == frame.right_margin;
        self.typing_run_start = Some(start);
    }

    /// Compile and execute a Ludwig command string through the interpreter.
    ///
    /// Window commands are dispatched via the [`ScreenBackend`] impl on [`Screen`];
    /// the viewport is updated in place and the normal `fixup` call at the end of
    /// `handle_action` handles the subsequent terminal render.
    fn execute_command_string(&mut self, cmd_str: &str, terminal: &mut dyn Terminal) {
        match self.frame_set.compile(cmd_str) {
            Ok(code) => {
                self.execute_compiled_code(&code, terminal);
            }
            Err(e) => {
                self.screen.show_message(terminal, &format!("Error: {e}"));
                terminal.beep();
            }
        }
    }

    /// Compile and run one command typed after the command introducer.
    ///
    /// The command is read key by key straight from the terminal and runs as
    /// soon as it is complete; its trailing parameters are prompted for when
    /// it runs.
    fn command_input(&mut self, terminal: &mut dyn Terminal) {
        let keys = CommandKeys {
            terminal: &mut *terminal,
        };
        match compile_immediate(keys, self.frame_set.command_set) {
            Ok(code) => self.execute_compiled_code(&code, terminal),
            Err(e) => {
                self.screen.show_message(terminal, &format!("Error: {e}"));
                terminal.beep();
            }
        }
    }

    /// Check whether the key event matches a user-defined binding (UK).
    /// If a binding is found, execute it and return `true`; otherwise return `false`.
    fn dispatch_user_key(&mut self, key: KeyEvent, terminal: &mut dyn Terminal) -> bool {
        let Some(name) = keybind::key_event_to_name(key) else {
            return false;
        };
        // Clone the code out to avoid holding a borrow on frame_set.
        let code = match self.frame_set.user_key_bindings.get(&name) {
            Some(c) => c.clone(),
            None => return false,
        };
        self.screen
            .clear_message(self.frame_set.current_frame(), terminal);
        self.execute_compiled_code(&code, terminal);
        self.screen.fixup(self.frame_set.current_frame(), terminal);
        true
    }

    /// Execute already-compiled code through the interpreter.
    fn execute_compiled_code(
        &mut self,
        code: &crate::code::CompiledCode,
        terminal: &mut dyn Terminal,
    ) {
        let outcome = self.frame_set.execute_with_screen_and_terminal(
            code,
            &mut self.screen,
            Some(&mut *terminal),
        );

        let messages = self.screen.drain_messages();
        for msg in messages {
            self.screen.show_message(terminal, &msg);
        }

        if self.frame_set.quit_requested {
            self.frame_set.quit_requested = false;
            // FK in the main frame discards its output file, so nothing is
            // saved there. On failure stay open so the text is not lost.
            match self.frame_set.close_files_with_screen(&mut self.screen) {
                Ok(_) => self.running = false,
                Err(e) => {
                    for msg in self.screen.drain_messages() {
                        self.screen.show_message(terminal, &msg);
                    }
                    self.screen.show_message(terminal, &format!("{e:#}"));
                }
            }
        }

        if self.frame_set.suspend_requested {
            self.frame_set.suspend_requested = false;
            self.handle_suspend(terminal);
        }

        if self.frame_set.subprocess_requested {
            self.frame_set.subprocess_requested = false;
            self.handle_subprocess(terminal);
        }

        if !outcome.is_success() {
            terminal.beep();
        }
    }

    /// Handle UP — suspend the editor process and return control to the parent shell.
    ///
    /// Cleans up the terminal first, sends SIGTSTP, then reinitialises and redraws
    /// after the process is resumed.
    fn handle_suspend(&mut self, terminal: &mut dyn Terminal) {
        terminal.cleanup().ok();
        // Send SIGTSTP to the current process using the `kill` shell command.
        // This avoids requiring a libc dependency for a rarely-used feature.
        let pid = std::process::id();
        std::process::Command::new("kill")
            .args(["-TSTP", &pid.to_string()])
            .status()
            .ok();
        // When resumed (fg), reinitialise and redraw.
        terminal.init().ok();
        self.screen.invalidate();
        self.screen.redraw(self.frame_set.current_frame(), terminal);
    }

    /// Handle US — spawn a subprocess shell.
    ///
    /// Cleans up the terminal, runs the user's shell, then reinitialises and
    /// redraws after the shell exits.
    fn handle_subprocess(&mut self, terminal: &mut dyn Terminal) {
        terminal.cleanup().ok();
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
        std::process::Command::new(&shell).status().ok();
        terminal.init().ok();
        self.screen.invalidate();
        self.screen.redraw(self.frame_set.current_frame(), terminal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::MockTerminal;

    fn app(text: &str, mode: KeyboardMode) -> (App, MockTerminal) {
        let terminal = MockTerminal::new(80, 24);
        let mut frame_set = FrameSet::from_str(text);
        frame_set.keyboard_mode = mode;
        let screen = Screen::new(terminal.size());
        (App::new(frame_set, screen, None), terminal)
    }

    fn type_keys(app: &mut App, terminal: &mut MockTerminal, keys: &str) {
        for ch in keys.chars() {
            app.handle_action(KeyAction::InsertChar(ch), terminal);
        }
    }

    fn equals(app: &App) -> Option<Position> {
        app.frame_set.current_frame().get_mark(MarkId::Equals)
    }

    #[test]
    fn equals_mark_stays_at_the_start_of_typed_text() {
        let (mut app, mut terminal) = app("package main\n", KeyboardMode::Insert);
        type_keys(&mut app, &mut terminal, "xyz");
        assert_eq!(equals(&app), Some(Position::new(0, 0)));
        app.execute_command_string("=D", &mut terminal);
        assert_eq!(app.frame_set.current_frame().text(), "package main\n");
    }

    #[test]
    fn equals_mark_stays_at_the_start_of_overtyped_text() {
        let (mut app, mut terminal) = app("package main\n", KeyboardMode::Overtype);
        type_keys(&mut app, &mut terminal, "xyz");
        assert_eq!(app.frame_set.current_frame().text(), "xyzkage main\n");
        assert_eq!(equals(&app), Some(Position::new(0, 0)));
    }

    #[test]
    fn another_key_starts_a_new_run() {
        let (mut app, mut terminal) = app("package main\n", KeyboardMode::Insert);
        type_keys(&mut app, &mut terminal, "ab");
        app.handle_action(KeyAction::Ignore, &mut terminal);
        type_keys(&mut app, &mut terminal, "cd");
        assert_eq!(app.frame_set.current_frame().text(), "abcdpackage main\n");
        assert_eq!(equals(&app), Some(Position::new(0, 2)));
    }
}
