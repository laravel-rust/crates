//! Records which compiler built the crate, so events can say which Rust the application runs on.

use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");

    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let version = Command::new(rustc)
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|version| version.trim().to_owned())
        .unwrap_or_default();

    println!("cargo::rustc-env=LARAVEL_BUGSNAG_RUSTC={version}");
}
