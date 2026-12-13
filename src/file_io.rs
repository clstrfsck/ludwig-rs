//! File I/O primitives for the Ludwig file command system.

use std::fmt;
use std::fs;
use std::io::{self, BufRead, BufReader, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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
    /// Permission bits the file gets when it is saved: those of the file it
    /// replaces, or `0o666` less the umask for a new file. `None` for input
    /// files and on platforms without Unix permissions.
    pub mode: Option<u32>,
    /// Modification time of `path` when an output file was opened, or `None`
    /// if it did not exist (always `None` for input files). Checked by
    /// [`changed_on_disk_warning`] before the file is replaced, as Ludwig
    /// does with `previous_file_id`.
    pub opened_mtime: Option<SystemTime>,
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
            .field("mode", &self.mode.map(|m| format!("{m:o}")))
            .field("opened_mtime", &self.opened_mtime)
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
        mode: None,
        opened_mtime: None,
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

    let opened_mtime = fs::metadata(path).and_then(|m| m.modified()).ok();
    let (file, mode) = create_temp(&temp_path, path)?;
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
        mode,
        opened_mtime,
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

/// Write lines to the output file, ending each one with `\n`.
///
/// The lines must not contain their own line breaks. If `handle.entab` is set,
/// leading runs of 8 spaces are converted to tabs. Returns the number of lines
/// written.
pub(crate) fn write_lines<I>(handle: &mut FileHandle, lines: I) -> io::Result<usize>
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    let entab = handle.entab;
    let Some(writer) = handle.writer.as_mut() else {
        return Ok(0);
    };
    let mut count = 0;
    for line in lines {
        let line = line.as_ref();
        if entab {
            writer.write_all(entab_line(line).as_bytes())?;
        } else {
            writer.write_all(line.as_bytes())?;
        }
        writer.write_all(b"\n")?;
        count += 1;
    }
    Ok(count)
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

/// Flush, back up the file being replaced if requested, then rename temp → real path.
///
/// `create_backups`: if true, old backups are pruned and the file being
/// replaced is renamed to the next backup, as Ludwig does (see
/// `back_up_existing`), before the temp file is renamed onto it.
pub(crate) fn finalize_output(handle: &mut FileHandle, create_backups: bool) -> io::Result<()> {
    // Flush and close the writer.
    if let Some(mut w) = handle.writer.take() {
        w.flush()?;
        // w is dropped here, closing the file.
    }

    let Some(temp_path) = handle.temp_path.take() else {
        return Ok(());
    };

    if create_backups {
        back_up_existing(&handle.path, handle.versions, handle.purge);
    }

    // Rename temp → real path.
    apply_mode(&temp_path, handle.mode);
    fs::rename(&temp_path, &handle.path)?;

    Ok(())
}

/// Warning for an output file whose target changed on disk since it was opened.
///
/// Mirrors Ludwig's check in `filesys_close`: if `path` exists and its
/// modification time differs from the one recorded when the output was opened
/// (none if the file did not exist then), someone else changed it while it was
/// being edited. Call this before [`finalize_output`], which replaces the file.
/// Returns `None` if the file is missing or its time cannot be read.
pub(crate) fn changed_on_disk_warning(handle: &FileHandle) -> Option<String> {
    let current = fs::metadata(&handle.path).and_then(|m| m.modified()).ok()?;
    (handle.opened_mtime != Some(current))
        .then(|| format!("{} was modified by another process", handle.path.display()))
}

/// Prune old backups of `path`, then rename `path` to the next backup, as
/// Ludwig does.
///
/// Backups are named `path~N`. Existing backups are never renumbered: the new
/// one is numbered one more than the highest backup left after pruning.
///
/// - With `purge`, only the newest `versions - 1` backups are kept.
/// - Without `purge`, the oldest backup is deleted if there are already
///   `versions` or more.
///
/// `path` is then backed up if `versions` is not zero, or if `purge` is off
/// and a backup was found. Failures are ignored, as in Ludwig: a backup that
/// cannot be made does not stop the save.
fn back_up_existing(path: &Path, versions: usize, purge: bool) {
    let mut backups = list_backups(path);
    backups.sort_unstable_by_key(|b| std::cmp::Reverse(b.0)); // newest first

    let max_vnum = if purge {
        let keep = versions.saturating_sub(1);
        for (_, p) in backups.iter().skip(keep) {
            let _ = fs::remove_file(p);
        }
        if keep > 0 {
            backups.first().map_or(0, |b| b.0)
        } else {
            0
        }
    } else {
        if backups.len() >= versions
            && let Some((_, oldest)) = backups.last()
        {
            let _ = fs::remove_file(oldest);
        }
        backups.first().map_or(0, |b| b.0)
    };

    if (versions != 0 || (!purge && max_vnum != 0))
        && path.exists()
        && let Some(next) = max_vnum.checked_add(1)
    {
        let _ = fs::rename(path, backup_path(path, next));
    }
}

/// Find the backups of `path` in its directory: entries named `NAME~DIGITS`,
/// where `NAME` is the file name of `path`.
///
/// Unlike Ludwig's `sscanf`, the suffix must be all digits, so names such as
/// `NAME~+2` or `NAME~1.bak` are left alone. A directory that cannot be read
/// has no backups.
fn list_backups(path: &Path) -> Vec<(u64, PathBuf)> {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let prefix = format!("{name}~");
    entries
        .flatten()
        .filter_map(|e| {
            let file_name = e.file_name();
            let suffix = file_name.to_str()?.strip_prefix(&prefix)?;
            if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some((suffix.parse().ok()?, e.path()))
        })
        .collect()
}

/// Delete the temp file without renaming it, ignoring failure (used when an
/// unmodified or abandoned output file is closed).
pub(crate) fn delete_temp(handle: &FileHandle) {
    if let Some(ref tp) = handle.temp_path {
        let _ = fs::remove_file(tp);
    }
}

/// Delete an output file's temp file, leaving `path` untouched, as `FK` and
/// `FGK` do.
///
/// Returns Ludwig's "Output file ... deleted." message, which names the temp
/// file.
///
/// # Errors
/// Fails if the handle has no temp file or it cannot be deleted.
pub(crate) fn kill_output(handle: &FileHandle) -> io::Result<String> {
    let temp_path = handle
        .temp_path
        .as_ref()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not an output file"))?;
    fs::remove_file(temp_path)?;
    Ok(format!("Output file {} deleted.", temp_path.display()))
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

/// Create the temp file for an output file and work out the mode `path` should
/// get when it is saved.
///
/// As in the Pascal and Go versions, the mode is that of the file being
/// replaced, or `0o666` less the umask for a new file, and the temp file is
/// readable only by its owner while it is written. Setuid, setgid and sticky
/// bits are not kept, as in the Go version.
#[cfg(unix)]
fn create_temp(temp_path: &Path, path: &Path) -> io::Result<(fs::File, Option<u32>)> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    // Creating with 0o666 lets the kernel apply the umask, which gives the
    // mode for a new file without having to read the umask itself.
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o666)
        .open(temp_path)?;
    let new_file_mode = file.metadata()?.permissions().mode() & 0o777;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;

    let mode = fs::metadata(path)
        .ok()
        .filter(fs::Metadata::is_file)
        .map_or(new_file_mode, |m| m.permissions().mode() & 0o777);
    Ok((file, Some(mode)))
}

#[cfg(not(unix))]
fn create_temp(temp_path: &Path, _path: &Path) -> io::Result<(fs::File, Option<u32>)> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temp_path)?;
    Ok((file, None))
}

/// Give the temp file its final mode just before it is renamed. As in the
/// Pascal and Go versions, a failure here does not stop the save.
#[cfg(unix)]
fn apply_mode(temp_path: &Path, mode: Option<u32>) {
    use std::os::unix::fs::PermissionsExt;

    if let Some(mode) = mode {
        let _ = fs::set_permissions(temp_path, fs::Permissions::from_mode(mode));
    }
}

#[cfg(not(unix))]
fn apply_mode(_temp_path: &Path, _mode: Option<u32>) {}

/// Build the path for backup version `n` (e.g. `path~1`, `path~2`).
fn backup_path(path: &Path, n: u64) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(format!("~{n}"));
    PathBuf::from(s)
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

    #[cfg(unix)]
    mod modes {
        use super::super::{delete_temp, finalize_output, open_output, write_lines};
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        use std::path::{Path, PathBuf};

        fn scratch_dir(name: &str) -> PathBuf {
            let dir =
                std::env::temp_dir().join(format!("ludwig-mode-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            dir
        }

        fn mode_of(path: &Path) -> u32 {
            fs::metadata(path).unwrap().permissions().mode() & 0o7777
        }

        #[test]
        fn saving_keeps_the_mode_of_the_replaced_file() {
            let dir = scratch_dir("keep");
            let path = dir.join("script.sh");
            fs::write(&path, "old\n").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
            let mut fh = open_output(&path, false, 0, false).unwrap();
            write_lines(&mut fh, ["new"]).unwrap();
            finalize_output(&mut fh, false).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), "new\n");
            assert_eq!(mode_of(&path), 0o750);
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn new_file_gets_the_default_mode() {
            let dir = scratch_dir("new");
            let reference = dir.join("reference");
            fs::File::create(&reference).unwrap(); // 0o666 less the umask
            let path = dir.join("new.txt");
            let mut fh = open_output(&path, false, 0, false).unwrap();
            finalize_output(&mut fh, false).unwrap();
            assert_eq!(mode_of(&path), mode_of(&reference));
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn temp_file_is_private_while_open() {
            let dir = scratch_dir("private");
            let path = dir.join("f.txt");
            fs::write(&path, "x\n").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            let fh = open_output(&path, false, 0, false).unwrap();
            assert_eq!(mode_of(fh.temp_path.as_ref().unwrap()), 0o600);
            delete_temp(&fh);
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    mod backups {
        use super::super::{finalize_output, open_output, write_lines};
        use std::fs;
        use std::path::{Path, PathBuf};

        fn scratch_dir(name: &str) -> PathBuf {
            let dir =
                std::env::temp_dir().join(format!("ludwig-backup-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            dir
        }

        fn assert_names(dir: &Path, expected: &[&str]) {
            let mut names: Vec<String> = fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            let mut expected: Vec<String> = expected.iter().map(|s| (*s).to_string()).collect();
            expected.sort();
            assert_eq!(names, expected);
        }

        fn save(path: &Path, text: &str, versions: usize, purge: bool) {
            let mut fh = open_output(path, false, versions, purge).unwrap();
            write_lines(&mut fh, text.split_terminator('\n')).unwrap();
            finalize_output(&mut fh, true).unwrap();
        }

        fn read(path: &Path) -> String {
            fs::read_to_string(path).unwrap()
        }

        #[test]
        fn one_version_keeps_numbering_up() {
            let dir = scratch_dir("one");
            let f = dir.join("f");
            save(&f, "1\n", 1, false);
            assert_names(&dir, &["f"]);
            save(&f, "2\n", 1, false);
            assert_names(&dir, &["f", "f~1"]);
            assert_eq!(read(&dir.join("f~1")), "1\n");
            save(&f, "3\n", 1, false);
            assert_names(&dir, &["f", "f~2"]);
            assert_eq!(read(&dir.join("f~2")), "2\n");
            assert_eq!(read(&f), "3\n");
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn purge_keeps_the_newest_and_ignores_other_names() {
            let dir = scratch_dir("purge");
            let f = dir.join("f");
            for (name, text) in [
                ("f", "old\n"),
                ("f~1", "a\n"),
                ("f~3", "c\n"),
                ("f~10", "j\n"),
                ("f~x", ""),
                ("f~+2", ""),
                ("f~1.bak", ""),
                ("g~1", ""),
            ] {
                fs::write(dir.join(name), text).unwrap();
            }
            save(&f, "new\n", 2, true);
            assert_names(
                &dir,
                &["f", "f~10", "f~11", "f~x", "f~+2", "f~1.bak", "g~1"],
            );
            assert_eq!(read(&dir.join("f~10")), "j\n");
            assert_eq!(read(&dir.join("f~11")), "old\n");
            assert_eq!(read(&f), "new\n");
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn purge_with_one_version_restarts_at_one() {
            let dir = scratch_dir("purge1");
            let f = dir.join("f");
            for name in ["f", "f~4", "f~7"] {
                fs::write(dir.join(name), "old\n").unwrap();
            }
            save(&f, "new\n", 1, true);
            assert_names(&dir, &["f", "f~1"]);
            assert_eq!(read(&dir.join("f~1")), "old\n");
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn zero_versions_backs_up_only_after_an_older_backup() {
            let dir = scratch_dir("zero");
            let f = dir.join("f");
            fs::write(&f, "old\n").unwrap();
            save(&f, "1\n", 0, false);
            assert_names(&dir, &["f"]);
            fs::write(dir.join("f~3"), "three\n").unwrap();
            save(&f, "2\n", 0, false);
            assert_names(&dir, &["f", "f~4"]);
            assert_eq!(read(&dir.join("f~4")), "1\n");
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn purge_with_zero_versions_removes_all_backups() {
            let dir = scratch_dir("purge0");
            let f = dir.join("f");
            for name in ["f", "f~1", "f~2"] {
                fs::write(dir.join(name), "old\n").unwrap();
            }
            save(&f, "new\n", 0, true);
            assert_names(&dir, &["f"]);
            assert_eq!(read(&f), "new\n");
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn no_backup_processing_when_not_requested() {
            let dir = scratch_dir("off");
            let f = dir.join("f");
            fs::write(&f, "old\n").unwrap();
            fs::write(dir.join("f~1"), "one\n").unwrap();
            let mut fh = open_output(&f, false, 2, true).unwrap();
            write_lines(&mut fh, ["new"]).unwrap();
            finalize_output(&mut fh, false).unwrap();
            assert_names(&dir, &["f", "f~1"]);
            assert_eq!(read(&dir.join("f~1")), "one\n");
            assert_eq!(read(&f), "new\n");
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    mod writing {
        use super::super::{finalize_output, open_output, write_lines};
        use std::fs;

        fn saved(lines: &[&str], entab: bool) -> (usize, String) {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("f.txt");
            let mut fh = open_output(&path, false, 0, false).unwrap();
            fh.entab = entab;
            let count = write_lines(&mut fh, lines).unwrap();
            finalize_output(&mut fh, false).unwrap();
            (count, fs::read_to_string(&path).unwrap())
        }

        #[test]
        fn every_line_ends_with_a_newline() {
            assert_eq!(saved(&["a", "b"], false), (2, "a\nb\n".into()));
        }

        #[test]
        fn blank_last_line_is_kept() {
            assert_eq!(saved(&["a", ""], false), (2, "a\n\n".into()));
        }

        #[test]
        fn no_lines_gives_an_empty_file() {
            assert_eq!(saved(&[], false), (0, String::new()));
        }

        #[test]
        fn entab_converts_leading_spaces() {
            let lines = ["        x", "          y", "   z  w"];
            assert_eq!(saved(&lines, true), (3, "\tx\n\t  y\n   z  w\n".into()));
        }

        #[test]
        fn spaces_are_kept_without_entab() {
            assert_eq!(saved(&["        x"], false), (1, "        x\n".into()));
        }
    }

    mod changed_on_disk {
        use super::super::{changed_on_disk_warning, delete_temp, open_output};
        use std::fs;
        use std::path::{Path, PathBuf};
        use std::time::{Duration, SystemTime};

        fn scratch_dir(name: &str) -> PathBuf {
            let dir =
                std::env::temp_dir().join(format!("ludwig-changed-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            dir
        }

        fn set_mtime(path: &Path, secs: u64) {
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
                .unwrap();
        }

        #[test]
        fn untouched_file_gives_no_warning() {
            let dir = scratch_dir("untouched");
            let f = dir.join("f");
            fs::write(&f, "old").unwrap();
            let fh = open_output(&f, false, 1, false).unwrap();
            assert_eq!(changed_on_disk_warning(&fh), None);
            delete_temp(&fh);
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn rewritten_file_gives_warning() {
            let dir = scratch_dir("rewritten");
            let f = dir.join("f");
            fs::write(&f, "old").unwrap();
            set_mtime(&f, 1_000_000);
            let fh = open_output(&f, false, 1, false).unwrap();
            fs::write(&f, "theirs").unwrap();
            set_mtime(&f, 2_000_000);
            assert_eq!(
                changed_on_disk_warning(&fh),
                Some(format!("{} was modified by another process", f.display()))
            );
            delete_temp(&fh);
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn file_created_after_open_gives_warning() {
            let dir = scratch_dir("created");
            let f = dir.join("f");
            let fh = open_output(&f, false, 1, false).unwrap();
            fs::write(&f, "theirs").unwrap();
            assert!(changed_on_disk_warning(&fh).is_some());
            delete_temp(&fh);
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn missing_file_gives_no_warning() {
            let dir = scratch_dir("missing");
            let f = dir.join("f");
            let fh = open_output(&f, false, 1, false).unwrap();
            assert_eq!(changed_on_disk_warning(&fh), None);
            delete_temp(&fh);
            fs::remove_dir_all(&dir).unwrap();
        }
    }
}
