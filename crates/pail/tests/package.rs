//! The `pail` command inside a booted application. The tests play the application's part by
//! appending log records to the file the command is tailing, as the logging layer does.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use laravel::console::Signal;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel_pail::{PailConfig, PailServiceProvider};
use serde_json::{Value, json};

/// A base path of its own for a test, so tests don't see each other's files.
fn base_path(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pail-{}-{name}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();

    path
}

fn configure(base: &Path) -> ApplicationBuilder {
    Application::configure()
        .for_testing(base.to_str().unwrap())
        .with_providers(|providers| {
            providers.add(PailServiceProvider);
        })
}

fn pail_directory(base: &Path) -> PathBuf {
    base.join("storage").join("pail")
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

/// The file a running command is tailing, once it has made it.
fn tailed_file(directory: &Path) -> PathBuf {
    let started = Instant::now();

    loop {
        let found = fs::read_dir(directory).ok().and_then(|entries| {
            entries.flatten().map(|entry| entry.path()).find(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "pail")
            })
        });

        if let Some(path) = found {
            return path;
        }

        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the command never started tailing in {}",
            directory.display()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// Play the application: wait for a command to start tailing, then log these records.
fn log(base: &Path, records: Vec<Value>) -> JoinHandle<PathBuf> {
    let directory = pail_directory(base);

    thread::spawn(move || {
        let path = tailed_file(&directory);
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();

        for record in records {
            file.write_all(format!("{record}\n").as_bytes()).unwrap();
        }

        path
    })
}

fn payment_failed() -> Value {
    json!({
        "time": 1_796_500_000_000_i64,
        "level": "ERROR",
        "target": "app::billing",
        "message": "Payment failed",
        "fields": { "order.id": 42, "reason": "card declined" },
        "spans": [{
            "name": "request",
            "fields": { "id": "4bf92f3577b34da6", "method": "POST", "path": "/checkout", "route": "/checkout" },
        }],
        "context": { "user.id": 7, "tenant": "acme" },
        "file": "src/billing.rs",
        "line": 88,
    })
}

fn user_registered() -> Value {
    json!({
        "time": 1_796_500_001_000_i64,
        "level": "INFO",
        "target": "app::users",
        "message": "User registered",
        "fields": { "email": "taylor@example.com" },
        "spans": [{ "name": "request", "fields": { "method": "POST", "path": "/register" } }],
        "context": { "user.id": 12 },
    })
}

fn report_generated() -> Value {
    json!({
        "time": 1_796_500_002_000_i64,
        "level": "WARN",
        "target": "app::reports",
        "message": "The monthly report took a long time",
        "fields": { "seconds": 94 },
        "spans": [{ "name": "command", "fields": { "command": "reports:generate" } }],
    })
}

fn everything() -> Vec<Value> {
    vec![payment_failed(), user_registered(), report_generated()]
}

#[laravel::test]
async fn the_command_shows_what_the_application_logs() {
    let base = base_path("shows");
    let app = configure(&base).create();
    let application = log(&base, everything());

    let output = app.command("pail --timeout=2").await;
    application.join().unwrap();

    output
        .assert_successful()
        .assert_error_output_contains("Tailing application logs. Press Ctrl+C to exit.")
        .assert_error_output_contains("Use -v to see each message's fields")
        .assert_output_contains("ERROR")
        .assert_output_contains("Payment failed")
        .assert_output_contains("app::billing · POST /checkout · user 7")
        .assert_output_contains("INFO")
        .assert_output_contains("User registered")
        .assert_output_contains("app::users · POST /register · user 12")
        .assert_output_contains("WARN")
        .assert_output_contains("The monthly report took a long time")
        .assert_output_contains("app::reports · command reports:generate")
        // Fields, the source and spans are for -v and -vv.
        .assert_output_missing("card declined")
        .assert_output_missing("src/billing.rs")
        .assert_output_missing("4bf92f3577b34da6");

    // In the order they were logged.
    let text = output.output();
    let at = |needle: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("`{needle}` is missing"))
    };
    assert!(at("Payment failed") < at("User registered"));
    assert!(at("User registered") < at("The monthly report"));
}

#[laravel::test]
async fn the_command_tidies_up_when_it_ends() {
    let base = base_path("tidy");
    let app = configure(&base).create();
    let directory = pail_directory(&base);
    let application = log(&base, vec![payment_failed()]);

    let output = app.command("pail --timeout=2").await;
    let tailed = application.join().unwrap();

    output
        .assert_successful()
        .assert_output_contains("Payment failed");

    // Its two files are gone. The directory stays, with the file that keeps it out of git.
    assert!(!tailed.exists());
    assert!(!tailed.with_extension("alive").exists());
    assert_eq!(files_in(&directory), [".gitignore"]);
    assert_eq!(
        fs::read_to_string(directory.join(".gitignore")).unwrap(),
        "*\n!.gitignore\n"
    );
}

#[laravel::test]
async fn the_command_keeps_showing_a_sign_of_life() {
    let base = base_path("alive");
    let app = configure(&base).create();
    let directory = pail_directory(&base);

    let watcher = thread::spawn(move || {
        let alive = tailed_file(&directory).with_extension("alive");
        let first = fs::metadata(&alive).unwrap().modified().unwrap();

        // After more than a second the command has rewritten it.
        thread::sleep(Duration::from_millis(2300));
        let later = fs::metadata(&alive).unwrap().modified().unwrap();

        (first, later)
    });

    app.command("pail --timeout=4").await.assert_successful();

    let (first, later) = watcher.join().unwrap();
    assert!(later > first, "{first:?} {later:?}");
}

#[laravel::test]
async fn verbose_shows_fields_and_very_verbose_shows_the_source() {
    let base = base_path("verbose");
    let app = configure(&base).create();

    let application = log(&base, everything());
    let verbose = app.command("pail --timeout=2 -v").await;
    application.join().unwrap();

    verbose
        .assert_successful()
        .assert_output_contains("Payment failed")
        .assert_output_contains("order.id=42  reason=\"card declined\"")
        .assert_output_contains("user.id=7  tenant=acme")
        .assert_output_contains("email=taylor@example.com")
        .assert_output_contains("seconds=94")
        .assert_output_missing("src/billing.rs")
        .assert_output_missing("in request");
    assert!(
        !verbose.error_output().contains("Use -v"),
        "{}",
        verbose.error_output()
    );

    let application = log(&base, everything());
    let very_verbose = app.command("pail --timeout=2 -vv").await;
    application.join().unwrap();

    very_verbose
        .assert_successful()
        .assert_output_contains("order.id=42  reason=\"card declined\"")
        .assert_output_contains("at src/billing.rs:88")
        .assert_output_contains(
            "in request id=4bf92f3577b34da6  method=POST  path=/checkout  route=/checkout",
        )
        .assert_output_contains("in command command=reports:generate");
}

#[laravel::test]
async fn filters_choose_which_messages_are_shown() {
    let base = base_path("filters");
    let app = configure(&base).create();

    let shown = async |arguments: &str| {
        let application = log(&base, everything());
        let output = app.command(&format!("pail --timeout=1 {arguments}")).await;
        application.join().unwrap();
        output.assert_successful();

        let text = output.output().to_owned();
        ["Payment failed", "User registered", "The monthly report"]
            .into_iter()
            .filter(|message| text.contains(message))
            .collect::<Vec<_>>()
    };

    // Anywhere: a field, the target, the origin, the level. Case doesn't matter.
    assert_eq!(
        shown("--filter=\"card declined\"").await,
        ["Payment failed"]
    );
    assert_eq!(shown("--filter=APP::USERS").await, ["User registered"]);
    assert_eq!(
        shown("--filter=reports:generate").await,
        ["The monthly report"]
    );
    assert_eq!(
        shown("--filter=POST").await,
        ["Payment failed", "User registered"]
    );
    assert_eq!(
        shown("--filter=nothing-like-this").await,
        Vec::<&str>::new()
    );

    // The message alone.
    assert_eq!(shown("--message=registered").await, ["User registered"]);
    assert_eq!(shown("--message=checkout").await, Vec::<&str>::new());

    // One level.
    assert_eq!(shown("--level=error").await, ["Payment failed"]);
    assert_eq!(shown("--level=warning").await, ["The monthly report"]);
    assert_eq!(shown("--level=INFO").await, ["User registered"]);
    assert_eq!(shown("--level=debug").await, Vec::<&str>::new());

    // One signed-in user, by either name of the option.
    assert_eq!(shown("--user=7").await, ["Payment failed"]);
    assert_eq!(shown("--auth=12").await, ["User registered"]);
    assert_eq!(shown("--user=1").await, Vec::<&str>::new());

    // Together, all of them have to match.
    assert_eq!(
        shown("--filter=POST --level=info").await,
        ["User registered"]
    );
    assert_eq!(
        shown("--filter=POST --level=warn").await,
        Vec::<&str>::new()
    );
}

#[laravel::test]
async fn a_level_that_isnt_one_is_refused_before_tailing() {
    let base = base_path("level");
    let app = configure(&base).create();

    let output = app.command("pail --level=loud").await;

    output.assert_failed();
    assert!(
        output
            .error_output()
            .contains("`loud` isn't a log level. Use error, warn, info, debug or trace."),
        "{}",
        output.error_output()
    );
    assert!(!pail_directory(&base).exists());
}

#[laravel::test]
async fn ctrl_c_stops_the_command_and_tidies_up() {
    let base = base_path("signal");
    let app = configure(&base).create();
    let directory = pail_directory(&base);
    let started = Instant::now();

    let output = app.command("pail").sends_signal(Signal::Interrupt).await;

    output
        .assert_successful()
        .assert_error_output_contains("Tailing application logs.");

    // Long before the hour the command would otherwise run.
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(files_in(&directory), [".gitignore"]);
}

#[laravel::test]
async fn lines_that_arent_records_are_skipped() {
    let base = base_path("garbage");
    let app = configure(&base).create();
    let application = log(
        &base,
        vec![
            json!("just a string"),
            json!(["not", "a", "record"]),
            payment_failed(),
            // A record from a newer version, with something this one doesn't know.
            json!({ "level": "INFO", "message": "From the future", "new_thing": { "a": 1 } }),
        ],
    );

    let output = app.command("pail --timeout=2").await;
    application.join().unwrap();

    output
        .assert_successful()
        .assert_output_contains("Payment failed")
        .assert_output_contains("From the future")
        .assert_output_missing("just a string");
}

#[laravel::test]
async fn text_from_the_application_is_shown_as_it_is() {
    let base = base_path("markup");
    let app = configure(&base).create();
    let application = log(
        &base,
        vec![json!({
            "time": 1_796_500_000_000_i64,
            "level": "INFO",
            "target": "app",
            "message": "Rendered <fg=red>not red</> and <b>bold</b> \\ done",
        })],
    );

    let output = app.command("pail --timeout=2").await;
    application.join().unwrap();

    output
        .assert_successful()
        .assert_output_contains("Rendered <fg=red>not red</> and <b>bold</b> \\ done");
}

#[laravel::test]
async fn the_command_says_so_when_pail_is_switched_off() {
    let base = base_path("off");
    let app = configure(&base).with_env("PAIL_ENABLED", "false").create();

    let output = app.command("pail --timeout=1").await;

    output.assert_failed();
    assert!(
        output.error_output().contains("Pail is switched off"),
        "{}",
        output.error_output()
    );
    assert!(!pail_directory(&base).exists());

    // Switched off in code, which wins over the environment.
    let app = configure(&base)
        .with_env("PAIL_ENABLED", "true")
        .with_config(|config, _| {
            config.section_mut::<PailConfig>().enabled = false;
        })
        .create();

    app.command("pail --timeout=1").await.assert_failed();
}
