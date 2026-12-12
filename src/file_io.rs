//! File I/O primitives for the Ludwig file command system.

use std::fmt;
use std::fs;
use std::io::{self, BufRead, BufReader, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const TAB_WIDTH: usize = 8;

/// Read one line, or `None` at end of file.
///
/// `\n`, `\r`, `\v` and `\f` each end a line, so a CRLF pair gives an empty
/// line. Tabs expand to spaces, other control characters are dropped and
/// trailing spaces are removed, as in the Pascal original.
fn read_ludwig_line<R: BufRead + ?Sized>(reader: &mut R) -> Option<String> {
    let mut raw = Vec::new();
    let mut terminated = false;
    loop {
        let buf = match reader.fill_buf() {
            Ok(buf) if !buf.is_empty() => buf,
            _ => break,
        };
        if let Some(i) = buf
            .iter()
            .position(|b| matches!(b, b'\n' | b'\r' | 0x0b | 0x0c))
        {
            raw.extend_from_slice(&buf[..i]);
            reader.consume(i + 1);
            terminated = true;
            break;
        }
        let n = buf.len();
        raw.extend_from_slice(buf);
        reader.consume(n);
    }

    let mut line = String::with_capacity(raw.len());
    let mut col = 0usize;
    for c in String::from_utf8_lossy(&raw).chars() {
        if c == '\t' {
            let n = TAB_WIDTH - col % TAB_WIDTH;
            line.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else if !c.is_control() {
            line.push(c);
            col += 1;
        }
    }
    if !terminated && line.is_empty() {
        return None;
    }
    line.truncate(line.trim_end_matches(' ').len());
    Some(line)
}

/// Split file contents into lines using the same rules as [`read_lines`].
#[must_use]
pub fn read_text_lines(mut bytes: &[u8]) -> Vec<String> {
    std::iter::from_fn(|| read_ludwig_line(&mut bytes)).collect()
}

/// State of one open file (input or output).
pub struct FileHandle {
    /// The target path (real file, not temp).
    pub path: PathBuf,
    /// Temporary output path (`path-lw`, `path-lw1`, …). None for input-only.
    pub temp_path: Option<PathBuf>,
    /// Line-buffered reader (input files only).
    pub reader: Option<BufReader<fs::File>>,
    /// Buffered writer (output files only).
    pub writer: Option<BufWriter<fs::File>>,
    /// Total lines read from this file so far.
    pub lines_read: usize,
    /// True when reader has reached EOF.
    pub at_eof: bool,
    /// Convert leading spaces → tabs (8-column) on write.
    pub entab: bool,
    /// How many backup versions to keep (0 = none).
    pub versions: usize,
    /// If true, purge oldest backups beyond `versions`.
    pub purge: bool,
}

impl fmt::Debug for FileHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileHandle")
            .field("path", &self.path)
            .field("temp_path", &self.temp_path)
            .field("lines_read", &self.lines_read)
            .field("at_eof", &self.at_eof)
            .field("entab", &self.entab)
            .field("versions", &self.versions)
            .field("purge", &self.purge)
            .finish_non_exhaustive()
    }
}

/// Open a file for reading.
pub(crate) fn open_input(path: &Path) -> io::Result<FileHandle> {
    let file = fs::File::open(path)?;
    Ok(FileHandle {
        path: path.to_path_buf(),
        temp_path: None,
        reader: Some(BufReader::new(file)),
        writer: None,
        lines_read: 0,
        at_eof: false,
        entab: false,
        versions: 1,
        purge: false,
    })
}

/// Open a file for writing, using a temp path to avoid overwriting until finalized.
pub(crate) fn open_output(
    path: &Path,
    entab: bool,
    versions: usize,
    purge: bool,
) -> io::Result<FileHandle> {
    let base = path.to_string_lossy().into_owned();
    let mut temp_path = PathBuf::from(format!("{base}-lw"));
    let mut i = 1usize;
    while temp_path.exists() {
        temp_path = PathBuf::from(format!("{base}-lw{i}"));
        i += 1;
    }

    let file = fs::File::create(&temp_path)?;
    Ok(FileHandle {
        path: path.to_path_buf(),
        temp_path: Some(temp_path),
        reader: None,
        writer: Some(BufWriter::new(file)),
        lines_read: 0,
        at_eof: false,
        entab,
        versions,
        purge,
    })
}

/// Read all remaining content from a handle's reader, returning it as a String.
///
/// The returned string includes newlines. Sets `at_eof` when the reader is exhausted.
pub(crate) fn read_all(handle: &mut FileHandle) -> String {
    let mut result = String::new();
    if let Some(ref mut reader) = handle.reader {
        while let Some(line) = read_ludwig_line(reader) {
            handle.lines_read += 1;
            result.push_str(&line);
            result.push('\n');
        }
    }
    handle.at_eof = true;
    result
}

/// Run `command` with `sh -c` and return everything it writes to stdout and
/// stderr, with a line break added if its last line lacks one.
///
/// Stdin is closed so the command cannot consume the editor's input. The exit
/// status is ignored; only a command that cannot be started is an error.
pub(crate) fn command_output(command: &str) -> io::Result<String> {
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("exec 2>&1\n{command}"))
        .stdin(std::process::Stdio::null())
        .output()?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

/// Read up to `n` lines from a handle, returning them without trailing newlines.
///
/// Use `n = usize::MAX` to read until EOF.
/// Sets `at_eof` when the reader is exhausted.
pub(crate) fn read_lines(handle: &mut FileHandle, n: usize) -> Vec<String> {
    if handle.at_eof {
        return Vec::new();
    }
    let mut result = Vec::new();
    if let Some(ref mut reader) = handle.reader {
        while result.len() < n {
            if let Some(line) = read_ludwig_line(reader) {
                handle.lines_read += 1;
                result.push(line);
            } else {
                handle.at_eof = true;
                break;
            }
        }
    } else {
        handle.at_eof = true;
    }
    result
}

/// Write all text to the output file.
pub(crate) fn write_all(handle: &mut FileHandle, text: &str) -> io::Result<()> {
    if let Some(ref mut writer) = handle.writer {
        writer.write_all(text.as_bytes())?;
    }
    Ok(())
}

/// Write a slice of lines to the output file, appending `\n` to each.
///
/// If `handle.entab` is set, converts leading 8-space runs to tabs.
pub(crate) fn write_lines(handle: &mut FileHandle, lines: &[String]) -> io::Result<()> {
    if let Some(ref mut writer) = handle.writer {
        for line in lines {
            let out = if handle.entab {
                entab_line(line)
            } else {
                line.clone()
            };
            writer.write_all(out.as_bytes())?;
            writer.write_all(b"\n")?;
        }
    }
    Ok(())
}

/// Convert leading runs of 8 spaces to tab characters.
///
/// Only leading whitespace is converted; the rest of the line is left unchanged.
pub(crate) fn entab_line(line: &str) -> String {
    let mut leading = 0usize;
    let rest = line.trim_start_matches(|c| {
        if c == ' ' {
            leading += 1;
            true
        } else {
            false
        }
    });
    let tabs = leading / 8;
    let rem = leading % 8;
    let mut result = String::with_capacity(tabs + rem + rest.len());
    for _ in 0..tabs {
        result.push('\t');
    }
    for _ in 0..rem {
        result.push(' ');
    }
    result.push_str(rest);
    result
}

/// Flush, create backups if requested, then rename temp → real path.
///
/// `create_backups`: if true and `handle.versions > 0` and the real path exists,
/// rotate existing backups up (e.g. `path~1` → `path~2`) and rename `path` → `path~1`.
pub(crate) fn finalize_output(handle: &mut FileHandle, create_backups: bool) -> io::Result<()> {
    // Flush and close the writer.
    if let Some(mut w) = handle.writer.take() {
        w.flush()?;
        // w is dropped here, closing the file.
    }

    let Some(temp_path) = handle.temp_path.take() else {
        return Ok(());
    };

    // Create backup copies if requested.
    if create_backups && handle.versions > 0 && handle.path.exists() {
        // Shift existing backups up: path~(N-1) → path~N, ..., path~1 → path~2
        for i in (1..handle.versions).rev() {
            let from = backup_path(&handle.path, i);
            let to = backup_path(&handle.path, i + 1);
            if from.exists() {
                let _ = fs::rename(&from, &to);
            }
        }

        // Purge any extra backups beyond the version limit.
        if handle.purge {
            let mut n = handle.versions + 1;
            loop {
                let p = backup_path(&handle.path, n);
                if p.exists() {
                    let _ = fs::remove_file(&p);
                    n += 1;
                } else {
                    break;
                }
            }
        }

        // Rename the current real file to path~1.
        let backup1 = backup_path(&handle.path, 1);
        let _ = fs::rename(&handle.path, &backup1);
    }

    // Rename temp → real path.
    fs::rename(&temp_path, &handle.path)?;

    Ok(())
}

/// Delete the temp file without renaming it (used by FK / FGK / error paths).
pub(crate) fn delete_temp(handle: &FileHandle) {
    if let Some(ref tp) = handle.temp_path {
        let _ = fs::remove_file(tp);
    }
}

/// Rewind the reader to the beginning of the file.
///
/// Resets `at_eof` and `lines_read`.
pub(crate) fn rewind(handle: &mut FileHandle) -> io::Result<()> {
    handle.at_eof = false;
    handle.lines_read = 0;
    if let Some(ref mut reader) = handle.reader {
        reader.seek(SeekFrom::Start(0))?;
    }
    Ok(())
}

/// Build the path for backup version `n` (e.g. `path~1`, `path~2`).
fn backup_path(path: &Path, n: usize) -> PathBuf {
    PathBuf::from(format!("{}~{}", path.to_string_lossy(), n))
}

#[cfg(test)]
mod tests {
    use super::read_text_lines;

    #[test]
    fn tabs_expand_to_eight_column_stops() {
        assert_eq!(read_text_lines(b"a\tb\n\tc\n"), ["a       b", "        c"]);
    }

    #[test]
    fn trailing_spaces_and_tabs_are_removed() {
        assert_eq!(read_text_lines(b"ab  \na\t\n \t \n"), ["ab", "a", ""]);
    }

    #[test]
    fn cr_vt_and_ff_end_lines() {
        assert_eq!(
            read_text_lines(b"a\rb\x0bc\x0cd\r\ne\n"),
            ["a", "b", "c", "d", "", "e"]
        );
    }

    #[test]
    fn other_control_characters_are_dropped() {
        assert_eq!(read_text_lines(b"a\x01b\x7fc\n"), ["abc"]);
    }

    #[test]
    fn final_line_without_newline() {
        assert_eq!(read_text_lines(b"ab"), ["ab"]);
        assert_eq!(read_text_lines(b"ab\n  "), ["ab", ""]);
        assert_eq!(read_text_lines(b"ab\n\x01"), ["ab"]);
        assert!(read_text_lines(b"").is_empty());
    }
}
