//! Stack frames: where an error came from, as far as Rust can say.
//!
//! Every Laravel error knows the file and line it was created at, which gives one frame. With
//! `RUST_BACKTRACE=1` it also carries a backtrace, which gives the whole stack.

use std::panic::Location;
use std::path::{Path, PathBuf};

use crate::item::{CodeContext, Frame};

/// How many lines of code are sent on each side of a frame's line.
const LINES_EACH_SIDE: usize = 3;

/// The longest line of code sent.
const CODE_LINE_LIMIT: usize = 200;

/// Source files larger than this aren't read for code context.
const SOURCE_LIMIT: u64 = 2 * 1024 * 1024;

/// The most frames sent for one error.
const FRAME_LIMIT: usize = 100;

/// The most frames of dependencies and the runtime sent for one error. An async stack is
/// mostly made of those, and the application's own frames are sent whatever their number.
const OUTSIDE_LIMIT: usize = 40;

/// A frame that has no file.
const UNKNOWN_FILE: &str = "[unknown]";

/// How file paths are written and judged.
#[derive(Debug, Clone, Default)]
pub(crate) struct Paths {
    /// Where the application's code is.
    pub(crate) root: Option<PathBuf>,
    /// Whether the lines of code around the application's frames are sent.
    pub(crate) include_code: bool,
}

/// A frame, and whether it is in the application's own code.
struct Placed {
    frame: Frame,
    in_project: bool,
}

impl Paths {
    /// The frame for the place an error was created at.
    pub(crate) fn frame_at(&self, location: &Location<'_>) -> Frame {
        self.frame(
            location.file(),
            location.line(),
            Some(location.column()),
            None,
        )
    }

    /// One frame. Without a function's name, the module the file holds stands in for it.
    pub(crate) fn frame(
        &self,
        file: &str,
        line: u32,
        column: Option<u32>,
        method: Option<&str>,
    ) -> Frame {
        self.place(file, line, column, method).frame
    }

    /// The frames of a backtrace as Rust prints it, the most recent call last, without the
    /// frames that only captured the backtrace.
    pub(crate) fn frames_of(&self, backtrace: &str) -> Vec<Frame> {
        let mut frames: Vec<(String, Option<SourcePlace>)> = Vec::new();

        for line in backtrace.lines() {
            let line = line.trim_start();

            if let Some(place) = line.strip_prefix("at ") {
                if let Some((_, at)) = frames.last_mut()
                    && at.is_none()
                {
                    *at = parse_place(place);
                }
            } else if let Some((index, symbol)) = line.split_once(": ")
                && !index.is_empty()
                && index.bytes().all(|byte| byte.is_ascii_digit())
            {
                frames.push((clean_symbol(symbol), None));
            }
        }

        // The stack starts with the frames that captured it and turned the error into
        // Laravel's. The error came from the first frame after those.
        let first = frames
            .iter()
            .position(|(symbol, _)| !is_capture(symbol))
            .unwrap_or(frames.len());

        let mut outside = 0;
        let mut kept: Vec<Frame> = frames
            .into_iter()
            .skip(first)
            .map(|(symbol, at)| match at {
                Some((file, line, column)) => self.place(&file, line, column, Some(&symbol)),
                None => Placed {
                    frame: Frame {
                        filename: UNKNOWN_FILE.to_owned(),
                        lineno: None,
                        colno: None,
                        method: Some(symbol),
                        code: None,
                        context: None,
                    },
                    in_project: false,
                },
            })
            .filter(|placed| {
                if !placed.in_project {
                    outside += 1;
                }

                placed.in_project || outside <= OUTSIDE_LIMIT
            })
            .take(FRAME_LIMIT)
            .map(|placed| placed.frame)
            .collect();

        // Rust prints the most recent call first, and Rollbar wants it last.
        kept.reverse();
        kept
    }

    /// A frame with its file written the way Rollbar shows it.
    fn place(&self, file: &str, line: u32, column: Option<u32>, method: Option<&str>) -> Placed {
        let file = file.replace('\\', "/");
        let file = file.strip_prefix("./").unwrap_or(&file);

        let (shown, on_disk) = if let Some((_, rest)) = file.split_once("/registry/src/") {
            // A dependency from crates.io: `~/.cargo/registry/src/<index>/<crate>-<version>/...`.
            (
                rest.split_once('/')
                    .map_or(rest, |(_, in_crate)| in_crate)
                    .to_owned(),
                None,
            )
        } else if let Some((_, rest)) = file.split_once("/git/checkouts/") {
            // A git dependency.
            (rest.to_owned(), None)
        } else if let Some(rest) = file.strip_prefix("/rustc/") {
            // The standard library: `/rustc/<hash>/library/...`.
            (
                rest.split_once('/')
                    .map_or(rest, |(_, in_rust)| in_rust)
                    .to_owned(),
                None,
            )
        } else if Path::new(file).is_absolute() {
            let in_project = self
                .root
                .as_deref()
                .is_some_and(|root| Path::new(file).starts_with(root));

            (file.to_owned(), in_project.then(|| PathBuf::from(file)))
        } else if Path::new(file)
            .extension()
            .is_some_and(|extension| extension == "rs")
        {
            // The compiler writes the application's own files relative to its workspace. Under
            // the root, Rollbar knows them for the application's own.
            let on_disk = self
                .root
                .as_deref()
                .map_or_else(|| PathBuf::from(file), |root| root.join(file));

            (on_disk.to_string_lossy().into_owned(), Some(on_disk))
        } else {
            // The C libraries the process is linked to, such as `nptl/pthread_create.c` at the
            // bottom of every thread's stack.
            (file.to_owned(), None)
        };

        let in_project = on_disk.is_some();
        let (code, context) = on_disk
            .filter(|_| self.include_code)
            .and_then(|path| code_around(&path, line))
            .map_or((None, None), |(code, context)| (Some(code), Some(context)));

        Placed {
            frame: Frame {
                method: Some(method.map_or_else(|| module_of(file), str::to_owned)),
                filename: shown,
                lineno: (line > 0).then_some(line),
                colno: column,
                code,
                context,
            },
            in_project,
        }
    }
}

/// A file, a line in it, and the column when it is known.
type SourcePlace = (String, u32, Option<u32>);

/// `src/http/handlers/orders.rs:42:31` as its file, line and column.
fn parse_place(place: &str) -> Option<SourcePlace> {
    let (rest, last) = place.trim().rsplit_once(':')?;
    let last: u32 = last.parse().ok()?;

    match rest.rsplit_once(':') {
        Some((file, line))
            if line.bytes().all(|byte| byte.is_ascii_digit()) && !line.is_empty() =>
        {
            Some((file.to_owned(), line.parse().ok()?, Some(last)))
        }
        _ => Some((rest.to_owned(), last, None)),
    }
}

/// A function's name without the hash Rust adds to it.
fn clean_symbol(symbol: &str) -> String {
    let symbol = symbol.trim();

    if let Some((name, hash)) = symbol.rsplit_once("::h")
        && hash.len() == 16
        && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return name.to_owned();
    }

    symbol.to_owned()
}

/// Whether a frame only captured the backtrace or turned an error into Laravel's.
fn is_capture(symbol: &str) -> bool {
    const CAPTURE: [&str; 9] = [
        "std::backtrace",
        "backtrace::",
        "<std::backtrace",
        "anyhow::",
        "<anyhow::",
        "laravel::error::",
        "<laravel::error::",
        "laravel_core::error::",
        "<laravel_core::error::",
    ];

    CAPTURE.iter().any(|prefix| symbol.starts_with(prefix))
        || symbol.contains("core::ops::try_trait::FromResidual")
        || (symbol.contains(" as core::convert::Into<") && symbol.ends_with(">::into"))
        || (symbol.contains(" as core::convert::From<") && symbol.ends_with(">::from"))
}

/// The module a source file holds, to stand in for a function's name:
/// `src/http/handlers/orders.rs` holds `http::handlers::orders`.
fn module_of(file: &str) -> String {
    let (before, inside) = match file.rsplit_once("src/") {
        Some((before, inside)) => (before, inside),
        None => ("", file),
    };
    let inside = inside.strip_suffix(".rs").unwrap_or(inside);
    let inside = inside.strip_suffix("/mod").unwrap_or(inside);

    if matches!(inside, "lib" | "main" | "mod" | "") {
        // The crate's root: name it after its directory, when the path says what that is.
        return before
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .filter(|directory| !directory.is_empty())
            .map_or_else(|| "crate".to_owned(), str::to_owned);
    }

    inside.replace('/', "::")
}

/// A line of code and the lines around it, when the file can be read.
fn code_around(path: &Path, line: u32) -> Option<(String, CodeContext)> {
    let index = usize::try_from(line).ok()?.checked_sub(1)?;
    if std::fs::metadata(path).ok()?.len() > SOURCE_LIMIT {
        return None;
    }

    let source = std::fs::read_to_string(path).ok()?;
    let lines: Vec<String> = source
        .lines()
        .map(|text| crate::item::clip(text, CODE_LINE_LIMIT))
        .collect();

    let code = lines.get(index)?.clone();
    let pre = lines[index.saturating_sub(LINES_EACH_SIDE)..index].to_vec();
    let post = lines[index + 1..(index + 1 + LINES_EACH_SIDE).min(lines.len())].to_vec();

    Some((code, CodeContext { pre, post }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The start and the end of a backtrace as Rust prints one for an error a handler returned.
    const BACKTRACE: &str = "\
   0: <app::errors::PaymentError as core::convert::Into<anyhow::Error>>::into
             at /rustc/20ddd01716a87c0fcf06ae4752d85a4abc15bcdf/library/core/src/convert/mod.rs:780:9
   1: <laravel::error::Error>::from_error::<app::errors::PaymentError>
             at /home/ci/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/laravel-rust-core-0.2.0/src/error.rs:124:20
   2: <laravel::error::Error as core::convert::From<app::errors::PaymentError>>::from
             at /home/ci/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/laravel-rust-core-0.2.0/src/error.rs:458:9
   3: <app::errors::PaymentError as core::convert::Into<laravel::error::Error>>::into
             at /rustc/20ddd01716a87c0fcf06ae4752d85a4abc15bcdf/library/core/src/convert/mod.rs:780:9
   4: app::http::handlers::orders::show::{closure#0}
             at ./src/http/handlers/orders.rs:42:31
   5: tokio::runtime::task::core::Core<T,S>::poll::h0123456789abcdef
   6: std::sys::thread::unix::Thread::new::thread_start
             at /rustc/20ddd01716a87c0fcf06ae4752d85a4abc15bcdf/library/std/src/sys/thread/unix.rs:118
";

    fn paths(root: &str) -> Paths {
        Paths {
            root: Some(PathBuf::from(root)),
            include_code: false,
        }
    }

    #[test]
    fn the_applications_own_files_are_written_under_the_root() {
        let frame = paths("/srv/app").frame("src/http/handlers/orders.rs", 42, Some(31), None);

        assert_eq!(frame.filename, "/srv/app/src/http/handlers/orders.rs");
        assert_eq!(frame.lineno, Some(42));
        assert_eq!(frame.colno, Some(31));
        assert_eq!(frame.method.as_deref(), Some("http::handlers::orders"));
    }

    #[test]
    fn absolute_paths_stay_as_they_are() {
        let frame = paths("/srv/app").frame(
            "/srv/app/src/jobs/send_invoice.rs",
            7,
            None,
            Some("app::jobs::run"),
        );
        assert_eq!(frame.filename, "/srv/app/src/jobs/send_invoice.rs");
        assert_eq!(frame.method.as_deref(), Some("app::jobs::run"));

        let elsewhere = paths("/srv/app").frame("/opt/other/src/lib.rs", 1, None, None);
        assert_eq!(elsewhere.filename, "/opt/other/src/lib.rs");
    }

    #[test]
    fn dependencies_and_the_standard_library_are_shortened() {
        let paths = paths("/srv/app");

        let dependency = paths.frame(
            "/home/ci/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/sqlx-core-0.9.0/src/pool/mod.rs",
            310,
            Some(9),
            None,
        );
        assert_eq!(dependency.filename, "sqlx-core-0.9.0/src/pool/mod.rs");
        assert_eq!(dependency.method.as_deref(), Some("pool"));

        let std = paths.frame(
            "/rustc/1159e78c4747b02ef996e55082b704c09b970588/library/core/src/option.rs",
            2000,
            None,
            None,
        );
        assert_eq!(std.filename, "library/core/src/option.rs");

        let git = paths.frame(
            "/home/ci/.cargo/git/checkouts/thing-1a2b3c/abc1234/src/lib.rs",
            3,
            None,
            None,
        );
        assert_eq!(git.filename, "thing-1a2b3c/abc1234/src/lib.rs");

        // The C library under every thread isn't the application's.
        let glibc = paths.frame("nptl/pthread_create.c", 447, None, Some("start_thread"));
        assert_eq!(glibc.filename, "nptl/pthread_create.c");
    }

    #[test]
    fn a_file_stands_in_for_the_function_it_holds() {
        assert_eq!(
            module_of("src/http/handlers/orders.rs"),
            "http::handlers::orders"
        );
        assert_eq!(module_of("src/models/mod.rs"), "models");
        assert_eq!(module_of("crates/billing/src/lib.rs"), "billing");
        assert_eq!(module_of("src/main.rs"), "crate");
        assert_eq!(module_of("build.rs"), "build");
    }

    #[test]
    fn a_backtrace_becomes_frames_with_the_most_recent_call_last() {
        let frames = paths("/srv/app").frames_of(BACKTRACE);

        assert_eq!(frames.len(), 3);

        assert_eq!(frames[0].filename, "library/std/src/sys/thread/unix.rs");
        assert_eq!(frames[0].lineno, Some(118));
        assert_eq!(frames[0].colno, None);

        assert_eq!(
            frames[1].method.as_deref(),
            Some("tokio::runtime::task::core::Core<T,S>::poll")
        );
        assert_eq!(frames[1].filename, "[unknown]");
        assert_eq!(frames[1].lineno, None);

        assert_eq!(
            frames[2].method.as_deref(),
            Some("app::http::handlers::orders::show::{closure#0}")
        );
        assert_eq!(frames[2].filename, "/srv/app/src/http/handlers/orders.rs");
        assert_eq!(frames[2].lineno, Some(42));
        assert_eq!(frames[2].colno, Some(31));
    }

    #[test]
    fn a_long_stack_keeps_the_applications_frames_and_some_of_the_rest() {
        let mut backtrace = String::new();
        backtrace.push_str(
            "   0: app::middleware::tenant::{closure#0}\n             at ./src/middleware.rs:9:5\n",
        );
        for index in 1..=200 {
            backtrace.push_str(&format!("{index:>4}: tokio::runtime::poll_{index}\n"));
            backtrace.push_str("             at /home/ci/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tokio-1.54.1/src/runtime/task.rs:10:5\n");
        }

        let frames = paths("/srv/app").frames_of(&backtrace);

        assert_eq!(frames.len(), OUTSIDE_LIMIT + 1);
        assert_eq!(
            frames.last().unwrap().method.as_deref(),
            Some("app::middleware::tenant::{closure#0}")
        );
        assert_eq!(frames[0].method.as_deref(), Some("tokio::runtime::poll_40"));
    }

    #[test]
    fn text_that_isnt_a_backtrace_has_no_frames() {
        assert!(paths("/srv/app").frames_of("disabled backtrace").is_empty());
        assert!(paths("/srv/app").frames_of("").is_empty());
    }

    #[test]
    fn code_context_is_sent_for_the_applications_own_files_when_asked() {
        let directory =
            std::env::temp_dir().join(format!("laravel-rollbar-code-{}", std::process::id()));
        std::fs::create_dir_all(directory.join("src")).unwrap();
        let source: String = (1..=10)
            .map(|line| format!("let line_{line} = {line};\n"))
            .collect();
        std::fs::write(directory.join("src/sample.rs"), source).unwrap();

        let mut paths = Paths {
            root: Some(directory.clone()),
            include_code: true,
        };

        let frame = paths.frame("src/sample.rs", 5, None, None);
        assert_eq!(frame.code.as_deref(), Some("let line_5 = 5;"));
        let context = frame.context.unwrap();
        assert_eq!(
            context.pre,
            ["let line_2 = 2;", "let line_3 = 3;", "let line_4 = 4;"]
        );
        assert_eq!(
            context.post,
            ["let line_6 = 6;", "let line_7 = 7;", "let line_8 = 8;"]
        );

        let top = paths.frame("src/sample.rs", 1, None, None);
        assert!(top.context.unwrap().pre.is_empty());
        let bottom = paths.frame("src/sample.rs", 10, None, None);
        assert!(bottom.context.unwrap().post.is_empty());

        // A line the file doesn't have, a file that isn't there, and code switched off.
        assert!(paths.frame("src/sample.rs", 99, None, None).code.is_none());
        assert!(paths.frame("src/missing.rs", 1, None, None).code.is_none());
        paths.include_code = false;
        assert!(paths.frame("src/sample.rs", 5, None, None).code.is_none());

        std::fs::remove_dir_all(directory).unwrap();
    }
}
