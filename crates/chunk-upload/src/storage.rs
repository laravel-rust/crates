//! Where chunks wait for the rest of their file.
//!
//! Everything lives in one folder of a local disk, two levels deep:
//!
//! ```text
//! chunks/
//!   4f/                                   the first two characters of the upload's key
//!     4f9a…c1/                            numbered chunks of one upload
//!       1.part  2.part  5.part
//!       merge.lock                        held by the request that puts the file together
//!     4f9a…c1.part                        an upload that arrives as byte ranges, so far
//!     4f9a…c1.Xk3…9Q.part                 a finished file, until the application collects it
//! ```
//!
//! The key is a hash, and a chunk's number is a number, so nothing the browser sends is ever
//! part of a path.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use laravel::config::Config;
use laravel::config::filesystems::DiskConfig;

use crate::{ChunkUploadConfig, Error};

/// The files this crate creates, and so the only files it ever deletes.
const EXTENSIONS: [&str; 3] = ["part", "tmp", "lock"];

/// A request that died while it was putting a file together leaves its lock behind. After this
/// long another request may take over.
const STALE_LOCK: Duration = Duration::from_secs(10 * 60);

/// How much of a finished file is read to tell what kind of file it is.
const SNIFFED: u64 = 8192;

/// The chunk folder of the configured disk.
#[derive(Debug, Clone)]
pub(crate) struct Store {
    /// The chunk folder.
    root: PathBuf,
    /// The disk's root as the application configured it, which may be relative to the base path.
    disk_root: PathBuf,
    /// The chunk folder's path on the disk, such as `chunks`.
    directory: String,
}

/// What became of a chunk.
#[derive(Debug)]
pub(crate) enum Stored {
    /// The file isn't complete. `percentage` is how much of it has arrived, at most 99.
    Waiting { percentage: u8 },
    /// That was the last piece, and the file is put together.
    Complete(Assembled),
}

/// A finished file in the chunk folder.
#[derive(Debug, Clone)]
pub(crate) struct Assembled {
    /// Where the file is.
    pub(crate) path: PathBuf,
    /// The same place as a path on the disk, such as `chunks/4f/4f9a…c1.Xk3…9Q.part`.
    pub(crate) relative: String,
    /// The disk's root as the application configured it.
    pub(crate) disk_root: PathBuf,
    /// The file's size in bytes.
    pub(crate) size: u64,
    /// The kind of file its first bytes say it is.
    pub(crate) detected: Option<infer::Type>,
}

/// What `uploads:clear` found.
#[derive(Debug, Default)]
pub(crate) struct Swept {
    pub(crate) deleted: Vec<PathBuf>,
    pub(crate) failed: Vec<(PathBuf, String)>,
    pub(crate) bytes: u64,
}

impl Store {
    /// The chunk folder the running application's configuration names.
    pub(crate) fn from_config(config: &ChunkUploadConfig) -> Result<Self, Error> {
        Self::resolve(config, &laravel::config())
    }

    /// The chunk folder `config` names, among the disks of `application`.
    pub(crate) fn resolve(config: &ChunkUploadConfig, application: &Config) -> Result<Self, Error> {
        let disk_root = match application.filesystems.disks.get(&config.disk) {
            Some(DiskConfig::Local(local)) => local.root.clone(),
            Some(_) => {
                return Err(Error::Disk {
                    disk: config.disk.clone(),
                    problem: "isn't a local disk",
                });
            }
            None => {
                return Err(Error::Disk {
                    disk: config.disk.clone(),
                    problem: "isn't one of the application's disks",
                });
            }
        };

        let directory = folder(&config.directory).ok_or_else(|| Error::Directory {
            directory: config.directory.clone(),
        })?;

        let root = application.app.base_path.join(&disk_root).join(&directory);
        let root = std::path::absolute(&root).unwrap_or(root);

        Ok(Self {
            root,
            disk_root,
            directory,
        })
    }

    #[cfg(test)]
    pub(crate) fn at(disk_root: &Path, directory: &str) -> Self {
        Self {
            root: disk_root.join(directory),
            disk_root: disk_root.to_path_buf(),
            directory: directory.to_owned(),
        }
    }

    /// The chunk folder.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    fn shard(&self, key: &str) -> PathBuf {
        self.root.join(&key[..2])
    }

    fn parts(&self, key: &str) -> PathBuf {
        self.shard(key).join(key)
    }

    fn range_file(&self, key: &str) -> PathBuf {
        self.shard(key).join(format!("{key}.part"))
    }

    fn assembled(&self, key: &str, token: &str, size: u64) -> Result<Assembled, Error> {
        let name = format!("{key}.{token}.part");
        let path = self.shard(key).join(&name);

        Ok(Assembled {
            detected: sniff(&path)?,
            relative: format!("{}/{}/{name}", self.directory, &key[..2]),
            disk_root: self.disk_root.clone(),
            path,
            size,
        })
    }

    /// Keep chunk `number` of `of`, and put the file together when it was the last one missing.
    ///
    /// `expected` is the size the library announced for the whole file, and `limit` the largest
    /// file the application accepts.
    pub(crate) fn save_part(
        &self,
        key: &str,
        token: &str,
        (number, of): (u64, u64),
        source: &Path,
        expected: Option<u64>,
        limit: Option<u64>,
    ) -> Result<Stored, Error> {
        let directory = self.parts(key);
        fs::create_dir_all(&directory)?;

        // A chunk appears under its name only once it is whole, so the request that puts the
        // file together never reads half of one.
        let arriving = directory.join(format!("{number}.{token}.tmp"));
        let placed = fs::copy(source, &arriving)
            .and_then(|_| fs::rename(&arriving, directory.join(format!("{number}.part"))));
        if let Err(error) = placed {
            let _ = fs::remove_file(&arriving);
            return Err(error.into());
        }

        let (arrived, bytes) = count(&directory, of)?;

        if let Some(limit) = limit
            && bytes > limit
        {
            let _ = fs::remove_dir_all(&directory);
            return Err(Error::TooLarge { limit });
        }

        if arrived < of {
            return Ok(Stored::Waiting {
                percentage: percentage(arrived, of),
            });
        }

        // Two requests can each bring what the other was waiting for. One of them puts the file
        // together, and the other reports that the file is all but done.
        let Some(_lock) = Lock::take(&directory)? else {
            return Ok(Stored::Waiting { percentage: 99 });
        };

        self.merge(key, token, &directory, of, expected, limit)
            .map(Stored::Complete)
    }

    fn merge(
        &self,
        key: &str,
        token: &str,
        directory: &Path,
        of: u64,
        expected: Option<u64>,
        limit: Option<u64>,
    ) -> Result<Assembled, Error> {
        let building = self.shard(key).join(format!("{key}.{token}.tmp"));

        let built = (|| {
            let mut file = File::create(&building)?;
            let mut size = 0_u64;

            for number in 1..=of {
                let mut part = File::open(directory.join(format!("{number}.part")))?;
                size += io::copy(&mut part, &mut file)?;

                if let Some(limit) = limit
                    && size > limit
                {
                    return Err(Error::TooLarge { limit });
                }
            }

            match expected {
                Some(expected) if expected != size => Err(Error::SizeMismatch {
                    expected,
                    actual: size,
                }),
                _ => Ok(size),
            }
        })();

        let size = match built {
            Ok(size) => size,
            Err(error) => {
                let _ = fs::remove_file(&building);
                // Chunks that don't add up to the file never will, so the upload starts over.
                if matches!(error, Error::TooLarge { .. } | Error::SizeMismatch { .. }) {
                    let _ = fs::remove_dir_all(directory);
                }
                return Err(error);
            }
        };

        let assembled = self.shard(key).join(format!("{key}.{token}.part"));
        if let Err(error) = fs::rename(&building, &assembled) {
            let _ = fs::remove_file(&building);
            return Err(error.into());
        }
        let _ = fs::remove_dir_all(directory);

        self.assembled(key, token, size)
    }

    /// Write the bytes `start..=end` of a file of `total` bytes. The bytes in front of them have
    /// to be there already.
    pub(crate) fn save_range(
        &self,
        key: &str,
        token: &str,
        (start, end, total): (u64, u64, u64),
        source: &Path,
    ) -> Result<Stored, Error> {
        if start == 0 {
            fs::create_dir_all(self.shard(key))?;
        }

        let path = self.range_file(key);

        // Only the first range may start the file. It starts the file over, too, so a second
        // attempt never builds on the first.
        let opened = OpenOptions::new()
            .write(true)
            .create(start == 0)
            .truncate(false)
            .open(&path);
        let mut file = match opened {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(Error::OutOfOrder { expected: 0, start });
            }
            Err(error) => return Err(error.into()),
        };

        let received = if start == 0 {
            0
        } else {
            file.metadata()?.len()
        };
        if start > received {
            return Err(Error::OutOfOrder {
                expected: received,
                start,
            });
        }

        // A range sent again replaces what it sent before, and whatever came after it.
        file.set_len(start)?;
        file.seek(SeekFrom::Start(start))?;
        io::copy(&mut File::open(source)?, &mut file)?;
        drop(file);

        if end.saturating_add(1) < total {
            return Ok(Stored::Waiting {
                percentage: percentage(end + 1, total),
            });
        }

        fs::rename(&path, self.shard(key).join(format!("{key}.{token}.part")))?;

        self.assembled(key, token, total).map(Stored::Complete)
    }

    /// Whether chunk `number` of the upload has arrived.
    pub(crate) fn has_part(&self, key: &str, number: u64) -> bool {
        self.parts(key).join(format!("{number}.part")).is_file()
    }

    /// How many bytes of an upload that arrives as byte ranges are here.
    pub(crate) fn range_received(&self, key: &str) -> u64 {
        fs::metadata(self.range_file(key)).map_or(0, |metadata| metadata.len())
    }

    /// Delete the chunks of every upload that hasn't received one for `age`, and the finished
    /// files nobody collected in that time.
    pub(crate) fn sweep(&self, age: Duration) -> Swept {
        let mut swept = Swept::default();
        let Some(before) = SystemTime::now().checked_sub(age) else {
            return swept;
        };

        for shard in directories(&self.root) {
            for entry in entries(&shard) {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };

                if kind.is_dir() {
                    // An upload is as old as its newest chunk. One that is still receiving
                    // chunks keeps all of them, however long it has been going.
                    let files: Vec<_> = entries(&entry.path())
                        .filter(|file| file.file_type().is_ok_and(|kind| kind.is_file()))
                        .filter(|file| ours(&file.path()))
                        .collect();
                    let newest = files.iter().filter_map(modified).max();

                    if newest.is_some_and(|newest| newest < before) {
                        for file in files {
                            delete(&file, &mut swept);
                        }
                    }
                    let _ = fs::remove_dir(entry.path());
                } else if kind.is_file()
                    && ours(&entry.path())
                    && modified(&entry).is_some_and(|modified| modified < before)
                {
                    delete(&entry, &mut swept);
                }
            }

            let _ = fs::remove_dir(&shard);
        }

        swept.deleted.sort();
        swept
    }
}

/// The right to put one upload's chunks together. Whoever creates the lock file holds it.
struct Lock(PathBuf);

impl Lock {
    fn take(directory: &Path) -> io::Result<Option<Self>> {
        let path = directory.join("merge.lock");

        for attempt in 0..2 {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => return Ok(Some(Self(path))),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let abandoned = fs::metadata(&path)
                        .and_then(|metadata| metadata.modified())
                        .ok()
                        .and_then(|modified| modified.elapsed().ok())
                        .is_some_and(|age| age > STALE_LOCK);

                    if !(abandoned && attempt == 0) {
                        return Ok(None);
                    }
                    let _ = fs::remove_file(&path);
                }
                Err(error) => return Err(error),
            }
        }

        Ok(None)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// How many of an upload's `of` chunks have arrived, and their size together.
fn count(directory: &Path, of: u64) -> io::Result<(u64, u64)> {
    let mut arrived = 0;
    let mut bytes = 0_u64;

    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(number) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".part"))
            .filter(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|number| number.parse::<u64>().ok())
        else {
            continue;
        };

        if (1..=of).contains(&number) {
            arrived += 1;
            bytes = bytes.saturating_add(entry.metadata()?.len());
        }
    }

    Ok((arrived, bytes))
}

/// How much of an upload has arrived. 100 is kept for a file that is put together.
fn percentage(arrived: u64, of: u64) -> u8 {
    if of == 0 {
        return 0;
    }

    let percentage = u128::from(arrived) * 100 / u128::from(of);
    u8::try_from(percentage.min(99)).unwrap_or(99)
}

fn sniff(path: &Path) -> io::Result<Option<infer::Type>> {
    let mut start = Vec::new();
    File::open(path)?.take(SNIFFED).read_to_end(&mut start)?;

    Ok(infer::get(&start))
}

/// A folder's path on a disk: plain names, with nothing that climbs out of the disk.
fn folder(directory: &str) -> Option<String> {
    let names: Vec<_> = directory
        .split(['/', '\\'])
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();

    if names.is_empty()
        || names
            .iter()
            .any(|name| matches!(*name, "." | "..") || name.contains(':'))
    {
        return None;
    }

    Some(names.join("/"))
}

fn entries(directory: &Path) -> impl Iterator<Item = fs::DirEntry> + use<> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
}

fn directories(directory: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    entries(directory)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
}

fn ours(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| EXTENSIONS.contains(&extension))
}

fn modified(entry: &fs::DirEntry) -> Option<SystemTime> {
    entry
        .metadata()
        .and_then(|metadata| metadata.modified())
        .ok()
}

fn delete(entry: &fs::DirEntry, swept: &mut Swept) {
    let path = entry.path();
    let bytes = entry.metadata().map_or(0, |metadata| metadata.len());

    match fs::remove_file(&path) {
        Ok(()) => {
            swept.bytes = swept.bytes.saturating_add(bytes);
            swept.deleted.push(path);
        }
        Err(error) => swept.failed.push((path, error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use std::time::UNIX_EPOCH;

    use super::*;

    const KEY: &str = "4f9a00000000000000000000000000000000000000000000000000000000c1";

    /// A folder of its own for one test, deleted when the test is over.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "laravel-chunk-upload-{name}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_nanos()),
            ));
            fs::create_dir_all(&path).unwrap();

            Self(path)
        }

        fn store(&self) -> Store {
            Store::at(&self.0.join("disk"), "chunks")
        }

        fn file(&self, name: &str, contents: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, contents).unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn complete(stored: Stored) -> Assembled {
        match stored {
            Stored::Complete(assembled) => assembled,
            Stored::Waiting { percentage } => panic!("still waiting at {percentage}%"),
        }
    }

    fn waiting(stored: Stored) -> u8 {
        match stored {
            Stored::Waiting { percentage } => percentage,
            Stored::Complete(assembled) => panic!("already complete: {assembled:?}"),
        }
    }

    fn age(path: &Path, seconds: u64) {
        let then = SystemTime::now() - Duration::from_secs(seconds);
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(then)
            .unwrap();
    }

    #[test]
    fn chunks_in_any_order_become_the_file() {
        let scratch = Scratch::new("order");
        let store = scratch.store();
        let pieces = [b"aaaa".as_slice(), b"bbbb", b"cc"];

        let third = scratch.file("3", pieces[2]);
        assert_eq!(
            waiting(
                store
                    .save_part(KEY, "t3", (3, 3), &third, Some(10), None)
                    .unwrap()
            ),
            33
        );

        let first = scratch.file("1", pieces[0]);
        assert_eq!(
            waiting(
                store
                    .save_part(KEY, "t1", (1, 3), &first, Some(10), None)
                    .unwrap()
            ),
            66
        );

        let second = scratch.file("2", pieces[1]);
        let assembled = complete(
            store
                .save_part(KEY, "t2", (2, 3), &second, Some(10), None)
                .unwrap(),
        );

        assert_eq!(fs::read(&assembled.path).unwrap(), b"aaaabbbbcc");
        assert_eq!(assembled.size, 10);
        assert_eq!(assembled.relative, format!("chunks/4f/{KEY}.t2.part"));
        assert!(
            !store.parts(KEY).exists(),
            "the chunks are gone once the file is whole"
        );
    }

    #[test]
    fn a_chunk_sent_twice_counts_once() {
        let scratch = Scratch::new("twice");
        let store = scratch.store();
        let first = scratch.file("1", b"old!");
        let again = scratch.file("1b", b"new!");
        let second = scratch.file("2", b"end");

        assert_eq!(
            waiting(
                store
                    .save_part(KEY, "a", (1, 2), &first, None, None)
                    .unwrap()
            ),
            50
        );
        assert_eq!(
            waiting(
                store
                    .save_part(KEY, "b", (1, 2), &again, None, None)
                    .unwrap()
            ),
            50
        );
        assert!(store.has_part(KEY, 1));
        assert!(!store.has_part(KEY, 2));

        let assembled = complete(
            store
                .save_part(KEY, "c", (2, 2), &second, None, None)
                .unwrap(),
        );
        assert_eq!(fs::read(assembled.path).unwrap(), b"new!end");
    }

    #[test]
    fn one_chunk_is_a_whole_file() {
        let scratch = Scratch::new("one");
        let store = scratch.store();
        let only = scratch.file("1", b"\x89PNG\r\n\x1a\n rest of an image");

        let assembled = complete(
            store
                .save_part(KEY, "t", (1, 1), &only, None, None)
                .unwrap(),
        );

        assert_eq!(
            assembled.detected.map(|kind| kind.mime_type()),
            Some("image/png")
        );
        assert_eq!(assembled.detected.map(|kind| kind.extension()), Some("png"));
    }

    #[test]
    fn chunks_that_do_not_add_up_are_thrown_away() {
        let scratch = Scratch::new("mismatch");
        let store = scratch.store();
        let first = scratch.file("1", b"aaaa");
        let second = scratch.file("2", b"bb");

        store
            .save_part(KEY, "a", (1, 2), &first, Some(8), None)
            .unwrap();
        let error = store
            .save_part(KEY, "b", (2, 2), &second, Some(8), None)
            .unwrap_err();

        assert!(
            matches!(
                error,
                Error::SizeMismatch {
                    expected: 8,
                    actual: 6
                }
            ),
            "{error:?}"
        );
        assert!(!store.parts(KEY).exists());
        assert_eq!(
            entries(&store.shard(KEY)).count(),
            0,
            "nothing half-built is left behind"
        );
    }

    #[test]
    fn an_upload_over_the_limit_is_thrown_away_as_soon_as_it_is() {
        let scratch = Scratch::new("limit");
        let store = scratch.store();
        let chunk = scratch.file("chunk", b"12345678");

        store
            .save_part(KEY, "a", (1, 9), &chunk, None, Some(20))
            .unwrap();
        store
            .save_part(KEY, "b", (2, 9), &chunk, None, Some(20))
            .unwrap();
        let error = store
            .save_part(KEY, "c", (3, 9), &chunk, None, Some(20))
            .unwrap_err();

        assert!(matches!(error, Error::TooLarge { limit: 20 }), "{error:?}");
        assert!(!store.parts(KEY).exists());
    }

    #[test]
    fn a_held_lock_leaves_the_file_to_its_holder() {
        let scratch = Scratch::new("lock");
        let store = scratch.store();
        let first = scratch.file("1", b"aa");
        let second = scratch.file("2", b"bb");

        store
            .save_part(KEY, "a", (1, 2), &first, None, None)
            .unwrap();
        let held = Lock::take(&store.parts(KEY))
            .unwrap()
            .expect("nobody holds the lock yet");

        assert_eq!(
            waiting(
                store
                    .save_part(KEY, "b", (2, 2), &second, None, None)
                    .unwrap()
            ),
            99
        );

        drop(held);
        let assembled = complete(
            store
                .save_part(KEY, "c", (2, 2), &second, None, None)
                .unwrap(),
        );
        assert_eq!(fs::read(assembled.path).unwrap(), b"aabb");
    }

    #[test]
    fn an_abandoned_lock_is_taken_over() {
        let scratch = Scratch::new("stale");
        let store = scratch.store();
        let first = scratch.file("1", b"aa");
        let second = scratch.file("2", b"bb");

        store
            .save_part(KEY, "a", (1, 2), &first, None, None)
            .unwrap();
        let lock = store.parts(KEY).join("merge.lock");
        fs::write(&lock, b"").unwrap();
        age(&lock, 11 * 60);

        let assembled = complete(
            store
                .save_part(KEY, "b", (2, 2), &second, None, None)
                .unwrap(),
        );
        assert_eq!(fs::read(assembled.path).unwrap(), b"aabb");
    }

    #[test]
    fn byte_ranges_in_order_become_the_file() {
        let scratch = Scratch::new("ranges");
        let store = scratch.store();

        let first = scratch.file("a", b"01234");
        assert_eq!(
            waiting(store.save_range(KEY, "a", (0, 4, 12), &first).unwrap()),
            41
        );
        assert_eq!(store.range_received(KEY), 5);

        let second = scratch.file("b", b"56789");
        assert_eq!(
            waiting(store.save_range(KEY, "b", (5, 9, 12), &second).unwrap()),
            83
        );

        let third = scratch.file("c", b"ab");
        let assembled = complete(store.save_range(KEY, "c", (10, 11, 12), &third).unwrap());

        assert_eq!(fs::read(&assembled.path).unwrap(), b"0123456789ab");
        assert_eq!(assembled.size, 12);
        assert_eq!(
            store.range_received(KEY),
            0,
            "the next upload of the file starts from nothing"
        );
    }

    #[test]
    fn a_range_that_skips_ahead_is_refused() {
        let scratch = Scratch::new("gap");
        let store = scratch.store();
        let first = scratch.file("a", b"01234");
        let later = scratch.file("b", b"xxxxx");

        store.save_range(KEY, "a", (0, 4, 20), &first).unwrap();
        let error = store
            .save_range(KEY, "b", (10, 14, 20), &later)
            .unwrap_err();

        assert!(
            matches!(
                error,
                Error::OutOfOrder {
                    expected: 5,
                    start: 10
                }
            ),
            "{error:?}"
        );
        assert_eq!(
            store.range_received(KEY),
            5,
            "what was there is still there"
        );
    }

    #[test]
    fn a_range_that_is_not_the_first_starts_nothing() {
        let scratch = Scratch::new("unstarted");
        let store = scratch.store();
        let later = scratch.file("b", b"xxxxx");

        let error = store
            .save_range(KEY, "b", (10, 14, 20), &later)
            .unwrap_err();

        assert!(
            matches!(
                error,
                Error::OutOfOrder {
                    expected: 0,
                    start: 10
                }
            ),
            "{error:?}"
        );
        assert!(!store.range_file(KEY).exists(), "not even an empty file");
    }

    #[test]
    fn a_range_sent_again_replaces_what_followed_it() {
        let scratch = Scratch::new("resend");
        let store = scratch.store();
        let first = scratch.file("a", b"01234");
        let second = scratch.file("b", b"56789");
        let again = scratch.file("c", b"ABCDE");
        let last = scratch.file("d", b"!");

        store.save_range(KEY, "a", (0, 4, 11), &first).unwrap();
        store.save_range(KEY, "b", (5, 9, 11), &second).unwrap();
        store.save_range(KEY, "c", (0, 4, 11), &again).unwrap();
        assert_eq!(store.range_received(KEY), 5);

        store.save_range(KEY, "d", (5, 9, 11), &second).unwrap();
        let assembled = complete(store.save_range(KEY, "e", (10, 10, 11), &last).unwrap());
        assert_eq!(fs::read(assembled.path).unwrap(), b"ABCDE56789!");
    }

    #[test]
    fn old_uploads_are_swept_and_fresh_ones_are_kept() {
        let scratch = Scratch::new("sweep");
        let store = scratch.store();
        let chunk = scratch.file("chunk", b"1234");
        let fresh = "aa11000000000000000000000000000000000000000000000000000000000000";
        let stale = "bb22000000000000000000000000000000000000000000000000000000000000";
        let slow = "cc33000000000000000000000000000000000000000000000000000000000000";
        let range = "dd44000000000000000000000000000000000000000000000000000000000000";

        store
            .save_part(fresh, "t", (1, 3), &chunk, None, None)
            .unwrap();

        store
            .save_part(stale, "t", (1, 3), &chunk, None, None)
            .unwrap();
        store
            .save_part(stale, "t", (2, 3), &chunk, None, None)
            .unwrap();
        age(&store.parts(stale).join("1.part"), 4 * 3600);
        age(&store.parts(stale).join("2.part"), 4 * 3600);

        // Started long ago, and still receiving chunks.
        store
            .save_part(slow, "t", (1, 3), &chunk, None, None)
            .unwrap();
        store
            .save_part(slow, "t", (2, 3), &chunk, None, None)
            .unwrap();
        age(&store.parts(slow).join("1.part"), 4 * 3600);

        store.save_range(range, "t", (0, 3, 9), &chunk).unwrap();
        age(&store.range_file(range), 4 * 3600);

        // A file somebody else put in the folder.
        let foreign = store.shard(stale).join("notes.txt");
        fs::write(&foreign, b"keep me").unwrap();
        age(&foreign, 4 * 3600);

        let swept = store.sweep(Duration::from_secs(3 * 3600));

        assert_eq!(swept.deleted.len(), 3, "{swept:?}");
        assert_eq!(swept.bytes, 12);
        assert!(swept.failed.is_empty());
        assert!(store.has_part(fresh, 1));
        assert!(!store.parts(stale).exists());
        assert!(store.has_part(slow, 1) && store.has_part(slow, 2));
        assert!(!store.range_file(range).exists());
        assert!(!store.shard(range).exists(), "an emptied folder goes too");
        assert!(foreign.exists());
    }

    #[test]
    fn sweeping_a_folder_that_was_never_made_finds_nothing() {
        let scratch = Scratch::new("nothing");

        let swept = scratch.store().sweep(Duration::ZERO);

        assert!(swept.deleted.is_empty() && swept.failed.is_empty());
    }

    #[test]
    fn the_chunk_folder_is_a_plain_folder_on_the_disk() {
        assert_eq!(folder("chunks").as_deref(), Some("chunks"));
        assert_eq!(
            folder("/uploads/chunks/").as_deref(),
            Some("uploads/chunks")
        );
        assert_eq!(folder("uploads\\chunks").as_deref(), Some("uploads/chunks"));

        for directory in ["", "/", "..", "chunks/../..", "./chunks", "C:/chunks"] {
            assert_eq!(folder(directory), None, "{directory:?}");
        }
    }

    #[test]
    fn progress_stops_short_of_done() {
        assert_eq!(percentage(0, 4), 0);
        assert_eq!(percentage(1, 4), 25);
        assert_eq!(percentage(1, 3), 33);
        assert_eq!(percentage(4, 4), 99);
        assert_eq!(percentage(u64::MAX, u64::MAX), 99);
        assert_eq!(percentage(1, 0), 0);
    }
}
