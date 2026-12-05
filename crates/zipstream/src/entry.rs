use std::collections::HashMap;
use std::path::PathBuf;

use bytes::Bytes;

use crate::Conflict;

/// Where a file's contents come from.
#[derive(Debug, Clone)]
pub(crate) enum Source {
    /// A file on this machine.
    Path(PathBuf),
    /// Bytes held in memory.
    Raw(Bytes),
    /// A file on a storage disk. `None` is the default disk.
    Disk { disk: Option<String>, path: String },
    /// A file to download.
    Url(String),
}

/// One file to put in the zip, under `name`.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub(crate) name: String,
    pub(crate) source: Source,
}

/// Make a name safe to store in a zip.
///
/// Zip paths use forward slashes and are relative. A name with `..`, a leading slash, or a
/// drive letter can make a careless unzip tool write outside its folder, so those parts are
/// dropped. Returns `None` when nothing is left.
pub(crate) fn clean_name(name: &str) -> Option<String> {
    let parts: Vec<&str> = name
        .split(['/', '\\'])
        .map(str::trim)
        .filter(|part| !part.is_empty() && *part != "." && *part != ".." && !is_drive(part))
        .collect();

    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// Whether a path component is a Windows drive, such as `C:`.
fn is_drive(part: &str) -> bool {
    let bytes = part.as_bytes();

    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// The last component of a path or URL, without a query string or fragment.
pub(crate) fn base_name(path: &str) -> &str {
    let path = path.split(['?', '#']).next().unwrap_or(path);

    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
}

/// Settle files that were added under the same name, comparing names without letter case.
pub(crate) fn resolve_conflicts(entries: Vec<Entry>, strategy: Conflict) -> Vec<Entry> {
    let mut taken: HashMap<String, usize> = HashMap::new();
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let mut resolved: Vec<Option<Entry>> = Vec::with_capacity(entries.len());

    for mut entry in entries {
        let key = entry.name.to_lowercase();

        match (taken.get(&key).copied(), strategy) {
            (None, _) => {
                taken.insert(key, resolved.len());
                resolved.push(Some(entry));
            }
            (Some(_), Conflict::Skip) => {}
            (Some(earlier), Conflict::Replace) => {
                resolved[earlier] = None;
                taken.insert(key, resolved.len());
                resolved.push(Some(entry));
            }
            (Some(_), Conflict::Rename) => {
                // Numbering carries on from the last number this name was given, so a
                // thousand files with one name don't each count up from one.
                let number = numbers.entry(key).or_insert(1);

                let name = loop {
                    let candidate = numbered(&entry.name, *number);
                    *number += 1;

                    if !taken.contains_key(&candidate.to_lowercase()) {
                        break candidate;
                    }
                };

                taken.insert(name.to_lowercase(), resolved.len());
                entry.name = name;
                resolved.push(Some(entry));
            }
        }
    }

    resolved.into_iter().flatten().collect()
}

/// `reports/q3.pdf` with number 2 is `reports/q3_2.pdf`.
fn numbered(name: &str, number: usize) -> String {
    let (folder, file) = match name.rsplit_once('/') {
        Some((folder, file)) => (Some(folder), file),
        None => (None, name),
    };

    let file = match file.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => format!("{stem}_{number}.{extension}"),
        _ => format!("{file}_{number}"),
    };

    match folder {
        Some(folder) => format!("{folder}/{file}"),
        None => file,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, contents: &'static str) -> Entry {
        Entry {
            name: name.to_owned(),
            source: Source::Raw(Bytes::from_static(contents.as_bytes())),
        }
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    fn contents(entry: &Entry) -> &[u8] {
        match &entry.source {
            Source::Raw(bytes) => bytes,
            _ => unreachable!(),
        }
    }

    #[test]
    fn names_are_made_relative_and_use_forward_slashes() {
        assert_eq!(clean_name("report.pdf").as_deref(), Some("report.pdf"));
        assert_eq!(clean_name("/etc/passwd").as_deref(), Some("etc/passwd"));
        assert_eq!(
            clean_name("../../secrets.txt").as_deref(),
            Some("secrets.txt")
        );
        assert_eq!(clean_name("a/./b//c.txt").as_deref(), Some("a/b/c.txt"));
        assert_eq!(
            clean_name(r"C:\Users\me\file.txt").as_deref(),
            Some("Users/me/file.txt")
        );
        assert_eq!(
            clean_name(r"logs\today.txt").as_deref(),
            Some("logs/today.txt")
        );
        assert_eq!(
            clean_name("Résumé – final.pdf").as_deref(),
            Some("Résumé – final.pdf")
        );
        assert_eq!(clean_name("../.."), None);
        assert_eq!(clean_name("  "), None);
    }

    #[test]
    fn base_names_come_from_paths_and_urls() {
        assert_eq!(base_name("/path/to/Some File.pdf"), "Some File.pdf");
        assert_eq!(base_name("reports/2026/q3.pdf"), "q3.pdf");
        assert_eq!(
            base_name("https://example.com/files/logo.png?v=2#top"),
            "logo.png"
        );
        assert_eq!(base_name(r"C:\exports\orders.csv"), "orders.csv");
        assert_eq!(base_name("folder/"), "folder");
    }

    #[test]
    fn skipping_keeps_the_first_file() {
        let resolved = resolve_conflicts(
            vec![
                entry("a.txt", "first"),
                entry("b.txt", "b"),
                entry("A.TXT", "second"),
            ],
            Conflict::Skip,
        );

        assert_eq!(names(&resolved), ["a.txt", "b.txt"]);
        assert_eq!(contents(&resolved[0]), b"first");
    }

    #[test]
    fn replacing_keeps_the_last_file() {
        let resolved = resolve_conflicts(
            vec![
                entry("a.txt", "first"),
                entry("b.txt", "b"),
                entry("A.TXT", "second"),
            ],
            Conflict::Replace,
        );

        assert_eq!(names(&resolved), ["b.txt", "A.TXT"]);
        assert_eq!(contents(&resolved[1]), b"second");
    }

    #[test]
    fn renaming_numbers_later_files() {
        let resolved = resolve_conflicts(
            vec![
                entry("docs/report.pdf", "1"),
                entry("docs/report.pdf", "2"),
                entry("docs/REPORT.pdf", "3"),
                entry("docs/report_1.pdf", "4"),
                entry("README", "5"),
                entry("README", "6"),
                entry(".env", "7"),
                entry(".env", "8"),
            ],
            Conflict::Rename,
        );

        assert_eq!(
            names(&resolved),
            [
                "docs/report.pdf",
                "docs/report_1.pdf",
                "docs/REPORT_2.pdf",
                "docs/report_1_1.pdf",
                "README",
                "README_1",
                ".env",
                ".env_1",
            ]
        );
    }
}
