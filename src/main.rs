use clap::Parser;
use std::fs;
use std::io::{self, IsTerminal, Read};

use ludwig::app::App;
use ludwig::frame_set::FrameSet;
use ludwig::screen::Screen;
use ludwig::terminal::{CrosstermTerminal, Terminal};
use ludwig::{CommandSet, ExecOutcome, compile_for, read_text_lines};

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None, disable_help_flag = true)]
struct Args {
    /// Print help
    #[arg(long, action = clap::ArgAction::Help)]
    help: Option<bool>,

    /// File to edit
    #[arg(value_name = "FILE")]
    file: Option<String>,

    /// Create a file if it does not exist
    #[arg(short = 'c', long)]
    create: bool,

    /// No initialisation file
    #[arg(short = 'I', long)]
    init_stdin: bool,

    /// Initialisation file
    #[arg(short = 'i', long, value_name = "FILE")]
    init: Option<String>,

    /// No memory file
    #[arg(short = 'M', long)]
    no_memory: bool,

    /// Highlight syntax
    #[arg(short = 'h', long, overrides_with = "no_highlighting")]
    highlighting: bool,

    /// Do not highlight syntax (the default)
    #[arg(short = 'H', long, overrides_with = "highlighting")]
    no_highlighting: bool,

    /// Use old command names (the default)
    #[arg(short = 'o', long, overrides_with = "new_cmds")]
    old_cmds: bool,

    /// Use new command names
    #[arg(short = 'O', long, overrides_with = "old_cmds")]
    new_cmds: bool,

    /// Open in read-only mode
    #[arg(short = 'r', long)]
    read_only: bool,
}

fn main() {
    let args = Args::parse();

    let interactive = io::stdin().is_terminal();

    let maybe_path = args.file.map(|s| {
        if std::path::Path::new(&s).exists() {
            fs::canonicalize(&s).unwrap().to_string_lossy().to_string()
        } else {
            std::path::absolute(&s).map_or(s, |p| p.to_string_lossy().to_string())
        }
    });

    let command_set = if args.new_cmds {
        CommandSet::New
    } else {
        CommandSet::Old
    };

    if interactive {
        run_interactive(maybe_path, command_set);
    } else {
        run_batch(maybe_path.as_ref(), command_set);
    }
}

fn run_interactive(maybe_path: Option<String>, command_set: CommandSet) {
    let file_contents = if let Some(path) = maybe_path.as_ref() {
        if std::path::Path::new(path).exists() {
            load_file(path)
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let mut frame_set = FrameSet::from_str(&file_contents);
    frame_set.command_set = command_set;
    if let Some(path) = maybe_path.as_ref()
        && let Err(e) = frame_set.open_main_output(std::path::Path::new(path))
    {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
    let mut terminal = CrosstermTerminal::new();
    let screen = Screen::new(terminal.size());
    let mut app = App::new(frame_set, screen, maybe_path);

    if let Err(e) = app.run(&mut terminal) {
        // Make sure terminal is cleaned up even on error
        let _ = terminal.cleanup();
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

/// Read a file into editor text, applying the input line rules.
fn load_file(path: &str) -> String {
    let bytes = fs::read(path).unwrap_or_else(|err| {
        eprintln!("Failed to read {path}: {err}");
        std::process::exit(1);
    });
    read_text_lines(&bytes)
        .into_iter()
        .fold(String::new(), |mut text, line| {
            text.push_str(&line);
            text.push('\n');
            text
        })
}

fn run_batch(maybe_path: Option<&String>, command_set: CommandSet) {
    let mut output = Vec::<String>::new();

    // A command-line file that does not exist yet has no input to close.
    let file_contents = if let Some(path) = maybe_path
        && std::path::Path::new(path).exists()
    {
        let file_contents = load_file(path);
        output.push(format!(
            "{path} closed ({} line{} read).",
            file_contents.lines().count(),
            if file_contents.lines().count() == 1 {
                ""
            } else {
                "s"
            }
        ));
        file_contents
    } else {
        String::new()
    };

    let mut stdin_contents = String::new();
    io::stdin()
        .read_to_string(&mut stdin_contents)
        .unwrap_or_else(|err| {
            eprintln!("Failed to read stdin: {err}");
            std::process::exit(1);
        });

    let code = compile_for(&stdin_contents, command_set).unwrap_or_else(|err| {
        println!("{err}");
        for line in output.clone() {
            println!("{line}");
        }
        std::process::exit(0);
    });

    let mut frame_set = FrameSet::from_str(&file_contents);
    frame_set.command_set = command_set;
    if let Some(path) = maybe_path
        && let Err(e) = frame_set.open_main_output(std::path::Path::new(path))
    {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
    let outcome = frame_set.execute(&code);

    let failed = !matches!(
        outcome,
        ExecOutcome::Success | ExecOutcome::ExitSuccess { .. } | ExecOutcome::ExitSuccessAll
    );
    if failed {
        println!("\x07COMMAND FAILED");
    }

    for line in output {
        println!("{line}");
    }
    // On abort nothing is closed, so output temp files are left unrenamed.
    if !matches!(outcome, ExecOutcome::Abort) {
        match frame_set.close_files() {
            Ok(saved) => {
                for (path, line_count) in saved {
                    println!(
                        "{} created ({line_count} line{} written).",
                        path.display(),
                        if line_count == 1 { "" } else { "s" }
                    );
                }
            }
            Err(e) => {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_command_set_flag_wins() {
        assert!(!Args::parse_from(["ludwig", "-O", "-o"]).new_cmds);
        assert!(Args::parse_from(["ludwig", "-o", "-O"]).new_cmds);
    }

    #[test]
    fn short_h_selects_highlighting_not_help() {
        let args = Args::parse_from(["ludwig", "-M", "-h", "-I", "f.txt"]);
        assert!(args.highlighting);
        assert!(args.no_memory);
        assert_eq!(args.file.as_deref(), Some("f.txt"));
    }
}
