//! Key bindings for interactive mode.
//!
//! Maps crossterm `KeyEvents` to Ludwig actions.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// An action resulting from a key press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    /// Insert a character at the cursor.
    InsertChar(char),
    /// Execute a Ludwig command string.
    Command(String),
    /// Enter command input mode (command introducer).
    CommandIntroducer,
    /// Toggle insert/overtype mode.
    ToggleMode,
    /// Terminal was resized.
    Resize,
    /// No action (ignore the key).
    Ignore,
}

/// The key name of the command introducer until `EP C=` changes it.
pub const DEFAULT_COMMAND_INTRODUCER: &str = "\\";

fn cmd(s: &str) -> KeyAction {
    KeyAction::Command(s.to_string())
}

/// Resolve a `KeyEvent` to a `KeyAction`.
///
/// `introducer` is the command introducer's key name, as produced by
/// [`key_event_to_name`]. It is the only key that introduces a command.
pub fn resolve_key(key: KeyEvent, introducer: &str) -> KeyAction {
    // F63 is our resize sentinel from CrosstermTerminal
    if key.code == KeyCode::F(63) && key.modifiers == KeyModifiers::NONE {
        return KeyAction::Resize;
    }

    if key_event_to_name(key).as_deref() == Some(introducer) {
        return KeyAction::CommandIntroducer;
    }

    // Ctrl combinations (Ludwig default key bindings).
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return match key.code {
            KeyCode::Char('b') => cmd("WB"),
            KeyCode::Char('d') => cmd("D"),
            KeyCode::Char('e') => cmd("WE"),
            KeyCode::Char('f') => cmd("WF"),
            KeyCode::Char('i') => cmd("ZT"),
            KeyCode::Char('k') => cmd("K"),
            KeyCode::Char('l') => cmd("L"),
            KeyCode::Char('n') => cmd("WN"),
            KeyCode::Char('r') => cmd("ZR"),
            KeyCode::Char('t') => cmd("WT"),
            KeyCode::Char('u') => cmd("ZU"),
            KeyCode::Char('z') => cmd("UP"),
            _ => KeyAction::Ignore,
        };
    }

    match key.code {
        // Arrow keys -> cursor movement
        KeyCode::Up => cmd("ZU"),
        KeyCode::Down => cmd("ZD"),
        KeyCode::Left => cmd("ZL"),
        KeyCode::Right => cmd("ZR"),

        // Editing keys
        KeyCode::Backspace => cmd("ZZ"),
        KeyCode::Delete => cmd("D"),
        KeyCode::Enter => cmd("ZC"),
        KeyCode::Tab => cmd("ZT"),
        KeyCode::BackTab => cmd("ZB"),
        KeyCode::Home => cmd(">ZL"),
        KeyCode::End => cmd(">ZR"),
        KeyCode::PageUp => cmd("WB"),
        KeyCode::PageDown => cmd("WF"),

        // Insert key toggles insert/overtype
        KeyCode::Insert => KeyAction::ToggleMode,

        // Printable characters
        KeyCode::Char(ch) => KeyAction::InsertChar(ch),

        _ => KeyAction::Ignore,
    }
}

/// An action from a key press inside the command input prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptAction {
    /// Confirm the current input and execute it.
    Accept,
    /// Discard the input and exit prompt mode.
    Cancel,
    /// Delete the last character.
    Backspace,
    /// Append a printable character to the input.
    Char(char),
    /// No action (ignore the key).
    Ignore,
}

/// Convert a `KeyEvent` to a canonical key name string for UK user-key bindings.
///
/// Returns `None` for events that cannot be named (e.g. unknown modifiers).
/// Single printable characters map to themselves (as a one-char string); all
/// other keys use human-readable names like `"UP-ARROW"`, `"F1"`, etc.
pub fn key_event_to_name(key: KeyEvent) -> Option<String> {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        if let KeyCode::Char(ch) = key.code {
            return Some(format!("CTRL-{}", ch.to_ascii_uppercase()));
        }
        return None;
    }
    match key.code {
        KeyCode::Char(ch) => Some(ch.to_string()),
        KeyCode::Up => Some("UP-ARROW".to_string()),
        KeyCode::Down => Some("DOWN-ARROW".to_string()),
        KeyCode::Left => Some("LEFT-ARROW".to_string()),
        KeyCode::Right => Some("RIGHT-ARROW".to_string()),
        KeyCode::Home => Some("HOME".to_string()),
        KeyCode::End => Some("END".to_string()),
        KeyCode::PageUp => Some("PAGE-UP".to_string()),
        KeyCode::PageDown => Some("PAGE-DOWN".to_string()),
        KeyCode::Backspace => Some("BACKSPACE".to_string()),
        KeyCode::Delete => Some("DELETE".to_string()),
        KeyCode::Insert => Some("INSERT".to_string()),
        KeyCode::Tab => Some("TAB".to_string()),
        KeyCode::BackTab => Some("BACK-TAB".to_string()),
        KeyCode::Enter => Some("RETURN".to_string()),
        KeyCode::Esc => Some("ESCAPE".to_string()),
        KeyCode::F(n) => Some(format!("F{n}")),
        _ => None,
    }
}

/// Keys with multi-character names, besides function and control keys.
const NAMED_KEYS: &[&str] = &[
    "UP-ARROW",
    "DOWN-ARROW",
    "LEFT-ARROW",
    "RIGHT-ARROW",
    "HOME",
    "END",
    "PAGE-UP",
    "PAGE-DOWN",
    "BACKSPACE",
    "DELETE",
    "INSERT",
    "TAB",
    "BACK-TAB",
    "RETURN",
    "ESCAPE",
];

fn canonical_key_name(name: &str) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    let is_function_key = upper
        .strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=12).contains(&n) && upper == format!("F{n}"));
    let is_ctrl_key = upper
        .strip_prefix("CTRL-")
        .is_some_and(|c| c.len() == 1 && c.bytes().all(|b| b.is_ascii_uppercase()));
    (NAMED_KEYS.contains(&upper.as_str()) || is_function_key || is_ctrl_key).then_some(upper)
}

/// Validate an `EP C=` command introducer, returning its key name.
///
/// A single character must be ASCII punctuation. Anything longer must name a
/// key the way [`key_event_to_name`] does; case is ignored.
pub fn parse_command_introducer(name: &str) -> Option<String> {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) => ch.is_ascii_punctuation().then(|| ch.to_string()),
        _ => canonical_key_name(name),
    }
}

/// Resolve a `KeyEvent` to a [`PromptAction`] for use inside the command-input prompt.
pub fn resolve_prompt_key(key: KeyEvent) -> PromptAction {
    match key.code {
        KeyCode::Enter => PromptAction::Accept,
        KeyCode::Esc => PromptAction::Cancel,
        KeyCode::Backspace => PromptAction::Backspace,
        KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
            PromptAction::Char(ch)
        }
        _ => PromptAction::Ignore,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl_key(ch: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
    }

    fn resolve(event: KeyEvent) -> KeyAction {
        resolve_key(event, DEFAULT_COMMAND_INTRODUCER)
    }

    #[test]
    fn test_arrow_keys() {
        assert_eq!(
            resolve(key(KeyCode::Up)),
            KeyAction::Command("ZU".to_string())
        );
        assert_eq!(
            resolve(key(KeyCode::Down)),
            KeyAction::Command("ZD".to_string())
        );
        assert_eq!(
            resolve(key(KeyCode::Left)),
            KeyAction::Command("ZL".to_string())
        );
        assert_eq!(
            resolve(key(KeyCode::Right)),
            KeyAction::Command("ZR".to_string())
        );
    }

    #[test]
    fn test_printable_char() {
        assert_eq!(resolve(key(KeyCode::Char('a'))), KeyAction::InsertChar('a'));
    }

    #[test]
    fn test_tab_keys() {
        assert_eq!(
            resolve(key(KeyCode::Tab)),
            KeyAction::Command("ZT".to_string())
        );
        // crossterm reports Shift-Tab as BackTab with the SHIFT modifier.
        assert_eq!(
            resolve(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)),
            KeyAction::Command("ZB".to_string())
        );
        assert_eq!(
            resolve(key(KeyCode::BackTab)),
            KeyAction::Command("ZB".to_string())
        );
        assert!(crate::compiler::compile("ZB").is_ok());
    }

    const CTRL_COMMANDS: &[(char, &str)] = &[
        ('b', "WB"),
        ('d', "D"),
        ('e', "WE"),
        ('f', "WF"),
        ('i', "ZT"),
        ('k', "K"),
        ('l', "L"),
        ('n', "WN"),
        ('r', "ZR"),
        ('t', "WT"),
        ('u', "ZU"),
        ('z', "UP"),
    ];

    #[test]
    fn test_ctrl_default_bindings() {
        for &(ch, cmd) in CTRL_COMMANDS {
            assert_eq!(
                resolve(ctrl_key(ch)),
                KeyAction::Command(cmd.to_string()),
                "Ctrl-{ch}"
            );
        }
    }

    #[test]
    fn test_ctrl_default_bindings_compile() {
        for &(ch, cmd) in CTRL_COMMANDS {
            assert!(
                crate::compiler::compile(cmd).is_ok(),
                "Ctrl-{ch} -> {cmd} does not compile"
            );
        }
    }

    #[test]
    fn test_unbound_ctrl_keys_ignored() {
        for ch in ['g', 'q', 's', 'x'] {
            assert_eq!(resolve(ctrl_key(ch)), KeyAction::Ignore, "Ctrl-{ch}");
        }
    }

    #[test]
    fn test_escape_is_not_default_introducer() {
        assert_eq!(resolve(key(KeyCode::Esc)), KeyAction::Ignore);
    }

    #[test]
    fn test_escape_introducer() {
        assert_eq!(
            resolve_key(key(KeyCode::Esc), "ESCAPE"),
            KeyAction::CommandIntroducer
        );
        assert_eq!(
            resolve_key(key(KeyCode::Char('\\')), "ESCAPE"),
            KeyAction::InsertChar('\\')
        );
    }

    #[test]
    fn test_backslash_is_default_introducer() {
        assert_eq!(
            resolve(key(KeyCode::Char('\\'))),
            KeyAction::CommandIntroducer
        );
    }

    #[test]
    fn test_changed_introducer_frees_backslash() {
        assert_eq!(
            resolve_key(key(KeyCode::Char('/')), "/"),
            KeyAction::CommandIntroducer
        );
        assert_eq!(
            resolve_key(key(KeyCode::Char('\\')), "/"),
            KeyAction::InsertChar('\\')
        );
        assert_eq!(resolve_key(key(KeyCode::Esc), "/"), KeyAction::Ignore);
    }

    #[test]
    fn test_named_key_introducer() {
        assert_eq!(
            resolve_key(key(KeyCode::F(1)), "F1"),
            KeyAction::CommandIntroducer
        );
        assert_eq!(
            resolve_key(ctrl_key('x'), "CTRL-X"),
            KeyAction::CommandIntroducer
        );
    }

    #[test]
    fn test_parse_command_introducer() {
        assert_eq!(parse_command_introducer("!"), Some("!".to_string()));
        assert_eq!(parse_command_introducer("A"), None);
        assert_eq!(parse_command_introducer(""), None);
        assert_eq!(parse_command_introducer("F1"), Some("F1".to_string()));
        assert_eq!(
            parse_command_introducer("ctrl-x"),
            Some("CTRL-X".to_string())
        );
        assert_eq!(parse_command_introducer("F13"), None);
        assert_eq!(parse_command_introducer("F01"), None);
        assert_eq!(parse_command_introducer("NO-SUCH-KEY"), None);
    }

    #[test]
    fn test_backspace() {
        assert_eq!(
            resolve(key(KeyCode::Backspace)),
            KeyAction::Command("ZZ".to_string())
        );
    }

    #[test]
    fn test_enter() {
        assert_eq!(
            resolve(key(KeyCode::Enter)),
            KeyAction::Command("ZC".to_string())
        );
    }
}
