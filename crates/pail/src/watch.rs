//! The files a `pail` command and the application meet at.
//!
//! A command that is tailing makes two files in `storage/pail`: `<id>.pail`, which the
//! application appends log messages to, and `<id>.alive`, which the command rewrites every
//! moment for as long as it runs. The application only writes while that second file is fresh,
//! so a command that was killed without tidying up stops costing anything a few seconds later.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// How old a command's sign of life may be before the application stops writing for it.
const STALE_AFTER: Duration = Duration::from_secs(10);

/// How long the application trusts what it last saw in the directory.
const LOOK_AGAIN_AFTER: Duration = Duration::from_millis(500);

/// How large a file may grow before the command starts a new one.
const ROTATE_AT: u64 = 4 * 1024 * 1024;

/// How long a file that was replaced is still read, so nothing written to it late is lost.
const KEEP_OLD_FOR: Duration = Duration::from_secs(3);

/// The application's side: which commands are tailing right now.
#[derive(Debug)]
pub(crate) struct Watchers {
    directory: PathBuf,
    seen: Mutex<Seen>,
}

#[derive(Debug)]
struct Seen {
    at: Option<Instant>,
    files: Arc<[PathBuf]>,
}

impl Watchers {
    pub(crate) fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            seen: Mutex::new(Seen {
                at: None,
                files: Arc::from([]),
            }),
        }
    }

    /// The files to append a message to. The directory is only looked at now and then, so
    /// this costs next to nothing while nobody is tailing.
    pub(crate) fn files(&self) -> Arc<[PathBuf]> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);

        if seen.at.is_none_or(|at| at.elapsed() >= LOOK_AGAIN_AFTER) {
            seen.files = self.look();
            seen.at = Some(Instant::now());
        }

        Arc::clone(&seen.files)
    }

    /// Append one line to every file a command is tailing.
    pub(crate) fn write(&self, line: &str) {
        for path in self.files().iter() {
            // `create(false)`: a file its command has just deleted must not come back.
            if let Ok(mut file) = OpenOptions::new().append(true).open(path) {
                let _ = file.write_all(format!("{line}\n").as_bytes());
            }
        }
    }

    fn look(&self) -> Arc<[PathBuf]> {
        let Ok(entries) = fs::read_dir(&self.directory) else {
            return Arc::from([]);
        };

        let mut files = Vec::new();

        for entry in entries.flatten() {
            let path = entry.path();

            if path
                .extension()
                .is_some_and(|extension| extension == "pail")
            {
                if is_alive(&path) {
                    files.push(path);
                } else {
                    // Its command is gone. Stop collecting messages nobody will read.
                    let _ = fs::remove_file(path.with_extension("alive"));
                    let _ = fs::remove_file(&path);
                }
            }
        }

        files.sort();
        Arc::from(files)
    }
}

/// Whether the command behind a file has shown a sign of life lately.
fn is_alive(file: &Path) -> bool {
    fs::metadata(file.with_extension("alive"))
        .and_then(|metadata| metadata.modified())
        .ok()
        .is_some_and(|modified| {
            SystemTime::now()
                .duration_since(modified)
                // A sign of life from the future is a clock that moved. It still counts.
                .map_or(true, |age| age < STALE_AFTER)
        })
}

/// The command's side: the file it reads new lines from.
#[derive(Debug)]
pub(crate) struct Watch {
    directory: PathBuf,
    current: Tail,
    old: Option<(Tail, Instant)>,
}

impl Watch {
    /// Start tailing. The directory is made if it isn't there, with a `.gitignore` so that
    /// what is in it is never committed.
    pub(crate) fn create(directory: &Path) -> std::io::Result<Self> {
        if !directory.is_dir() {
            fs::create_dir_all(directory)?;
            fs::write(directory.join(".gitignore"), "*\n!.gitignore\n")?;
        }

        Ok(Self {
            directory: directory.to_owned(),
            current: Tail::create(directory)?,
            old: None,
        })
    }

    /// The file the application is appending to.
    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path {
        &self.current.path
    }

    /// Tell the application that the command is still there.
    pub(crate) fn beat(&self) -> std::io::Result<()> {
        self.current.beat()?;

        if let Some((old, _)) = &self.old {
            old.beat()?;
        }

        Ok(())
    }

    /// The lines written since the last call, oldest first.
    pub(crate) fn read(&mut self) -> std::io::Result<Vec<String>> {
        let mut lines = Vec::new();

        if let Some((old, since)) = &mut self.old {
            lines.extend(old.read()?);

            if since.elapsed() >= KEEP_OLD_FOR {
                self.old = None;
            }
        }

        lines.extend(self.current.read()?);

        // A long session doesn't keep one file growing. Once everything in it has been
        // read, a new one takes over, and the old one is read a little longer for
        // whatever the application was still writing to it.
        if self.old.is_none() && self.current.offset >= ROTATE_AT {
            let fresh = Tail::create(&self.directory)?;
            let full = std::mem::replace(&mut self.current, fresh);

            self.old = Some((full, Instant::now()));
        }

        Ok(lines)
    }
}

/// One file being read from where the last read stopped.
#[derive(Debug)]
struct Tail {
    path: PathBuf,
    offset: u64,
    /// The start of a line whose end hasn't been written yet.
    partial: Vec<u8>,
}

impl Tail {
    fn create(directory: &Path) -> std::io::Result<Self> {
        let path = directory.join(format!("{}.pail", laravel::str::random(16)));
        let tail = Self {
            path,
            offset: 0,
            partial: Vec::new(),
        };

        // The sign of life comes first, so the application never sees the file without it.
        tail.beat()?;
        File::create(&tail.path)?;

        Ok(tail)
    }

    fn beat(&self) -> std::io::Result<()> {
        fs::write(self.path.with_extension("alive"), b"alive")
    }

    fn read(&mut self) -> std::io::Result<Vec<String>> {
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(self.offset))?;

        let mut bytes = std::mem::take(&mut self.partial);
        let read = file.read_to_end(&mut bytes)?;
        self.offset += read as u64;

        let mut lines = Vec::new();
        let mut rest = bytes.as_slice();

        while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
            let line = String::from_utf8_lossy(&rest[..end]).into_owned();

            if !line.trim().is_empty() {
                lines.push(line);
            }

            rest = &rest[end + 1..];
        }

        self.partial = rest.to_vec();

        Ok(lines)
    }
}

/// A command that ends, however it ends, takes its files with it.
impl Drop for Tail {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(self.path.with_extension("alive"));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A directory of its own for a test.
    pub(crate) fn directory(name: &str) -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);

        let directory = std::env::temp_dir().join(format!(
            "laravel-pail-{}-{name}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&directory);

        directory.join("storage").join("pail")
    }

    fn files_in(directory: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(directory)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn nobody_is_tailing_until_a_command_starts() {
        let directory = directory("idle");
        let watchers = Watchers::new(directory.clone());

        // The directory doesn't even exist yet.
        assert!(watchers.files().is_empty());
        watchers.write("lost");
        assert!(!directory.exists());
    }

    #[test]
    fn a_command_reads_what_the_application_writes() {
        let directory = directory("tail");
        let mut watch = Watch::create(&directory).unwrap();

        assert_eq!(
            fs::read_to_string(directory.join(".gitignore")).unwrap(),
            "*\n!.gitignore\n"
        );
        assert_eq!(watch.read().unwrap(), Vec::<String>::new());

        let watchers = Watchers::new(directory.clone());
        assert_eq!(watchers.files().as_ref(), [watch.path().to_owned()]);

        watchers.write("one");
        watchers.write("two");
        assert_eq!(watch.read().unwrap(), ["one", "two"]);
        assert_eq!(watch.read().unwrap(), Vec::<String>::new());

        watchers.write("three");
        assert_eq!(watch.read().unwrap(), ["three"]);
    }

    #[test]
    fn a_line_that_is_half_written_waits_for_its_end() {
        let directory = directory("partial");
        let mut watch = Watch::create(&directory).unwrap();
        let mut file = OpenOptions::new().append(true).open(watch.path()).unwrap();

        file.write_all(b"whole\nhal").unwrap();
        assert_eq!(watch.read().unwrap(), ["whole"]);

        file.write_all(b"f\n\nlast\n").unwrap();
        assert_eq!(watch.read().unwrap(), ["half", "last"]);
    }

    #[test]
    fn two_commands_both_get_every_line() {
        let directory = directory("two");
        let mut first = Watch::create(&directory).unwrap();
        let mut second = Watch::create(&directory).unwrap();
        let watchers = Watchers::new(directory);

        assert_eq!(watchers.files().len(), 2);
        watchers.write("for both");

        assert_eq!(first.read().unwrap(), ["for both"]);
        assert_eq!(second.read().unwrap(), ["for both"]);
    }

    #[test]
    fn a_command_that_ends_takes_its_files_with_it() {
        let directory = directory("drop");
        let watch = Watch::create(&directory).unwrap();
        assert_eq!(files_in(&directory).len(), 3, "{:?}", files_in(&directory));

        let path = watch.path().to_owned();
        drop(watch);
        assert_eq!(files_in(&directory), [".gitignore"]);

        // And the application doesn't bring a deleted file back by writing to it.
        let watchers = Watchers::new(directory.clone());
        assert!(watchers.files().is_empty());
        if let Ok(mut file) = OpenOptions::new().append(true).open(&path) {
            file.write_all(b"x").unwrap();
        }
        assert!(!path.exists());
    }

    #[test]
    fn a_command_that_was_killed_is_cleaned_up_after() {
        let directory = directory("stale");
        let watch = Watch::create(&directory).unwrap();
        let path = watch.path().to_owned();

        // Killed: its files stay behind, and its sign of life grows old.
        std::mem::forget(watch);
        let long_ago = SystemTime::now() - Duration::from_secs(60);
        File::options()
            .write(true)
            .open(path.with_extension("alive"))
            .unwrap()
            .set_modified(long_ago)
            .unwrap();

        let watchers = Watchers::new(directory.clone());
        assert!(watchers.files().is_empty());
        assert_eq!(files_in(&directory), [".gitignore"]);

        // A file with no sign of life at all is treated the same way.
        fs::write(directory.join("orphan.pail"), "").unwrap();
        let watchers = Watchers::new(directory.clone());
        assert!(watchers.files().is_empty());
        assert_eq!(files_in(&directory), [".gitignore"]);
    }

    #[test]
    fn a_sign_of_life_keeps_a_command_listed() {
        let directory = directory("beat");
        let watch = Watch::create(&directory).unwrap();
        let alive = watch.path().with_extension("alive");

        let old = SystemTime::now() - Duration::from_secs(60);
        File::options()
            .write(true)
            .open(&alive)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(!is_alive(watch.path()));

        watch.beat().unwrap();
        assert!(is_alive(watch.path()));
    }

    #[test]
    fn a_file_that_grew_large_is_replaced_without_losing_lines() {
        let directory = directory("rotate");
        let mut watch = Watch::create(&directory).unwrap();
        let first = watch.path().to_owned();

        let line = "x".repeat(1023);
        let mut file = OpenOptions::new().append(true).open(&first).unwrap();
        for _ in 0..(ROTATE_AT / 1024) {
            file.write_all(format!("{line}\n").as_bytes()).unwrap();
        }

        assert_eq!(watch.read().unwrap().len() as u64, ROTATE_AT / 1024);

        // A new file has taken over, and the old one is still read for late lines.
        let second = watch.path().to_owned();
        assert_ne!(second, first);
        assert!(first.exists() && second.exists());

        file.write_all(b"late\n").unwrap();
        OpenOptions::new()
            .append(true)
            .open(&second)
            .unwrap()
            .write_all(b"new\n")
            .unwrap();
        assert_eq!(watch.read().unwrap(), ["late", "new"]);

        // Both are alive while both are read.
        watch.beat().unwrap();
        assert!(is_alive(&first) && is_alive(&second));
    }
}
