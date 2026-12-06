//! Makes Cargo rebuild the crate when a migration or a dashboard file changes, and stamps
//! the dashboard's files so browsers can cache them for good.

use std::fs;
use std::path::Path;

fn main() {
    println!("cargo::rerun-if-changed=database/migrations");
    println!("cargo::rerun-if-changed=resources/dashboard");

    let mut stamp = Stamp::default();
    visit(Path::new("resources/dashboard"), &mut stamp);

    println!("cargo::rustc-env=OBSERVE_ASSETS={:016x}", stamp.0);
}

/// FNV-1a over every file's path and contents, in a fixed order.
struct Stamp(u64);

impl Default for Stamp {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Stamp {
    fn add(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

fn visit(directory: &Path, stamp: &mut Stamp) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };

    let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            visit(&path, stamp);
        } else if let Ok(contents) = fs::read(&path) {
            stamp.add(path.to_string_lossy().as_bytes());
            stamp.add(&contents);
        }
    }
}
