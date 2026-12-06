//! Stack frames: where an error came from, as far as Rust can say.
//!
//! Every Laravel error knows the file and line it was created at, which gives one frame. With
//! `RUST_BACKTRACE=1` it also carries a backtrace, which gives the whole stack.

use std::collections::BTreeMap;
use std::panic::Location;
use std::path::{Path, PathBuf};

use crate::event::Stackframe;

/// How many lines of code are sent on each side of a frame's line.
const LINES_EACH_SIDE: u32 = 3;

/// The longest line of code sent.
const CODE_LINE_LIMIT: usize = 200;

/// Source files larger than this aren't read for a code snippet.
const SOURCE_LIMIT: u64 = 2 * 1024 * 1024;

/// The most frames sent for one error.
const FRAME_LIMIT: usize = 100;

/// The most frames of dependencies and the runtime sent for one error. An async stack is
/// mostly made of those, and the application's own frames are sent whatever their number.
const OUTSIDE_LIMIT: usize = 40;

/// A frame that has no file.
const UNKNOWN_FILE: &str = "[unknown]";

/// How file paths are shown and judged.
#[derive(Debug, Clone, Default)]
pub(crate) struct Paths {
    /// Files under this directory belong to the application.
    pub(crate) project_root: Option<PathBuf>,
    /// This directory is taken off the front of file paths.
    pub(crate) strip_path: Option<PathBuf>,
    /// Whether a few lines of code are sent with each of the application's frames.
    pub(crate) send_code: bool,
}

impl Paths {
    /// The frame for the place an error was created at.
    pub(crate) fn frame_at(&self, location: &Location<'_>) -> Stackframe {
        self.frame(
            location.file(),
            location.line(),
            Some(location.column()),
            None,
        )
    }

    /// The frames of a backtrace as Rust prints it, innermost first, without the frames that
    /// only captured the backtrace.
    pub(crate) fn frames_of(&self, backtrace: &str) -> Vec<Stackframe> {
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

        frames
            .into_iter()
            .skip(first)
            .map(|(symbol, at)| match at {
                Some((file, line, column)) => self.frame(&file, line, column, Some(&symbol)),
                None => Stackframe {
                    file: UNKNOWN_FILE.to_owned(),
                    line_number: 0,
                    column_number: None,
                    method: symbol,
                    in_project: false,
                    code: None,
                },
            })
            .filter(|frame| {
                if !frame.in_project {
                    outside += 1;
                }

                frame.in_project || outside <= OUTSIDE_LIMIT
            })
            .take(FRAME_LIMIT)
            .collect()
    }

    /// One frame. Without a function's name, the module the file holds stands in for it.
    pub(crate) fn frame(
        &self,
        file: &str,
        line: u32,
        column: Option<u32>,
        method: Option<&str>,
    ) -> Stackframe {
        let place = self.place(file);
        let code = (self.send_code && place.in_project)
            .then(|| {
                place
                    .on_disk
                    .as_deref()
                    .and_then(|path| code_around(path, line))
            })
            .flatten();

        Stackframe {
            method: method.map_or_else(|| module_of(&place.shown), str::to_owned),
            file: place.shown,
            line_number: line,
            column_number: column,
            in_project: place.in_project,
            code,
        }
    }

    /// How a file path is shown, whether it belongs to the application, and where to read it.
    fn place(&self, file: &str) -> Place {
        let file = file.replace('\\', "/");
        let file = file.strip_prefix("./").unwrap_or(&file);

        // A dependency from crates.io: `~/.cargo/registry/src/<index>/<crate>-<version>/src/...`.
        if let Some((_, rest)) = file.split_once("/registry/src/") {
            let shown = rest.split_once('/').map_or(rest, |(_, in_crate)| in_crate);

            return Place::outside(shown);
        }
        // A git dependency.
        if let Some((_, rest)) = file.split_once("/git/checkouts/") {
            return Place::outside(rest);
        }
        // The standard library: `/rustc/<hash>/library/...`.
        if let Some(rest) = file.strip_prefix("/rustc/") {
            let shown = rest.split_once('/').map_or(rest, |(_, in_rust)| in_rust);

            return Place::outside(shown);
        }

        let path = Path::new(file);

        if path.is_absolute() {
            let in_project = self
                .project_root
                .as_deref()
                .is_some_and(|root| path.starts_with(root));
            let shown = self
                .strip_path
                .as_deref()
                .or(self.project_root.as_deref())
                .and_then(|strip| path.strip_prefix(strip).ok())
                .map_or_else(
                    || file.to_owned(),
                    |rest| rest.to_string_lossy().into_owned(),
                );

            return Place {
                shown,
                in_project,
                on_disk: in_project.then(|| path.to_path_buf()),
            };
        }

        // The compiler writes the application's own files relative to its workspace. So do
        // the C libraries the process is linked to, such as `nptl/pthread_create.c` at the
        // bottom of every thread's stack, and those aren't the application's.
        if path.extension().is_none_or(|extension| extension != "rs") {
            return Place::outside(file);
        }

        Place {
            shown: file.to_owned(),
            in_project: true,
            on_disk: Some(
                self.project_root
                    .as_deref()
                    .map_or_else(|| path.to_path_buf(), |root| root.join(path)),
            ),
        }
    }
}

struct Place {
    shown: String,
    in_project: bool,
    on_disk: Option<PathBuf>,
}

impl Place {
    fn outside(shown: &str) -> Self {
        Self {
            shown: shown.to_owned(),
            in_project: false,
            on_disk: None,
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

/// The lines of code around a line, by line number, when the file can be read.
fn code_around(path: &Path, line: u32) -> Option<BTreeMap<u32, String>> {
    if line == 0 || std::fs::metadata(path).ok()?.len() > SOURCE_LIMIT {
        return None;
    }

    let source = std::fs::read_to_string(path).ok()?;
    let first = line.saturating_sub(LINES_EACH_SIDE).max(1);
    let last = line.saturating_add(LINES_EACH_SIDE);

    let code: BTreeMap<u32, String> = source
        .lines()
        .enumerate()
        .filter_map(|(index, text)| {
            let number = u32::try_from(index).ok()?.checked_add(1)?;

            (first..=last).contains(&number).then(|| {
                let mut text = text.to_owned();
                if text.len() > CODE_LINE_LIMIT {
                    let mut end = CODE_LINE_LIMIT;
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text.truncate(end);
                }

                (number, text)
            })
        })
        .collect();

    (code.contains_key(&line)).then_some(code)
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
            project_root: Some(PathBuf::from(root)),
            strip_path: None,
            send_code: false,
        }
    }

    #[test]
    fn the_applications_own_files_are_in_the_project() {
        let frame = paths("/srv/app").frame("src/http/handlers/orders.rs", 42, Some(31), None);

        assert_eq!(frame.file, "src/http/handlers/orders.rs");
        assert_eq!(frame.line_number, 42);
        assert_eq!(frame.column_number, Some(31));
        assert_eq!(frame.method, "http::handlers::orders");
        assert!(frame.in_project);
    }

    #[test]
    fn an_absolute_path_loses_the_project_root() {
        let frame = paths("/srv/app").frame(
            "/srv/app/src/jobs/send_invoice.rs",
            7,
            None,
            Some("app::jobs::run"),
        );

        assert_eq!(frame.file, "src/jobs/send_invoice.rs");
        assert_eq!(frame.method, "app::jobs::run");
        assert!(frame.in_project);

        let elsewhere = paths("/srv/app").frame("/opt/other/src/lib.rs", 1, None, None);
        assert_eq!(elsewhere.file, "/opt/other/src/lib.rs");
        assert!(!elsewhere.in_project);
    }

    #[test]
    fn dependencies_and_the_standard_library_are_not_in_the_project() {
        let paths = paths("/srv/app");

        let dependency = paths.frame(
            "/home/ci/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/sqlx-core-0.9.0/src/pool/mod.rs",
            310,
            Some(9),
            None,
        );
        assert_eq!(dependency.file, "sqlx-core-0.9.0/src/pool/mod.rs");
        assert_eq!(dependency.method, "pool");
        assert!(!dependency.in_project);

        let std = paths.frame(
            "/rustc/1159e78c4747b02ef996e55082b704c09b970588/library/core/src/option.rs",
            2000,
            None,
            None,
        );
        assert_eq!(std.file, "library/core/src/option.rs");
        assert!(!std.in_project);

        let git = paths.frame(
            "/home/ci/.cargo/git/checkouts/thing-1a2b3c/abc1234/src/lib.rs",
            3,
            None,
            None,
        );
        assert_eq!(git.file, "thing-1a2b3c/abc1234/src/lib.rs");
        assert!(!git.in_project);
    }

    #[test]
    fn the_c_libraries_under_every_stack_are_not_in_the_project() {
        let paths = paths("/srv/app");

        // The bottom of a thread's stack, as glibc's debug information names it.
        for file in [
            "nptl/pthread_create.c",
            "./nptl/pthread_create.c",
            "misc/../sysdeps/unix/sysv/linux/x86_64/clone3.S",
        ] {
            let frame = paths.frame(file, 447, None, Some("start_thread"));
            assert!(!frame.in_project, "{file}");
            assert!(frame.code.is_none(), "{file}");
        }

        // A workspace member's file is still the application's own.
        assert!(
            paths
                .frame("crates/billing/src/lib.rs", 1, None, None)
                .in_project
        );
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
    fn a_backtrace_becomes_frames_without_the_frames_that_captured_it() {
        let frames = paths("/srv/app").frames_of(BACKTRACE);

        assert_eq!(frames.len(), 3);

        assert_eq!(
            frames[0].method,
            "app::http::handlers::orders::show::{closure#0}"
        );
        assert_eq!(frames[0].file, "src/http/handlers/orders.rs");
        assert_eq!(frames[0].line_number, 42);
        assert_eq!(frames[0].column_number, Some(31));
        assert!(frames[0].in_project);

        assert_eq!(
            frames[1].method,
            "tokio::runtime::task::core::Core<T,S>::poll"
        );
        assert_eq!(frames[1].file, "[unknown]");
        assert_eq!(frames[1].line_number, 0);
        assert!(!frames[1].in_project);

        assert_eq!(frames[2].file, "library/std/src/sys/thread/unix.rs");
        assert_eq!(frames[2].line_number, 118);
        assert_eq!(frames[2].column_number, None);
    }

    #[test]
    fn where_the_applications_frames_cant_be_told_the_capturing_frames_are_still_left_out() {
        // Built on another machine: the application's files are absolute paths from there.
        let elsewhere = BACKTRACE.replace("./src/", "/build/shop/src/");
        let frames = paths("/srv/app").frames_of(&elsewhere);

        assert_eq!(frames.len(), 3);
        assert_eq!(
            frames[0].method,
            "app::http::handlers::orders::show::{closure#0}"
        );
        assert_eq!(frames[0].file, "/build/shop/src/http/handlers/orders.rs");
        assert!(!frames[0].in_project);

        // Told where it was built, the frames are the application's again.
        let frames = paths("/build/shop").frames_of(&elsewhere);
        assert_eq!(frames[0].file, "src/http/handlers/orders.rs");
        assert!(frames[0].in_project);
    }

    #[test]
    fn a_long_stack_keeps_the_applications_frames_and_some_of_the_rest() {
        let mut backtrace = String::new();
        for index in 0..200 {
            backtrace.push_str(&format!("{index:>4}: tokio::runtime::poll_{index}\n"));
            backtrace.push_str("             at /home/ci/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tokio-1.54.1/src/runtime/task.rs:10:5\n");
        }
        backtrace.push_str(
            " 200: app::middleware::tenant::{closure#0}\n             at ./src/middleware.rs:9:5\n",
        );

        let frames = paths("/srv/app").frames_of(&backtrace);

        assert_eq!(frames.len(), OUTSIDE_LIMIT + 1);
        assert_eq!(frames[0].method, "tokio::runtime::poll_0");
        assert_eq!(
            frames.last().unwrap().method,
            "app::middleware::tenant::{closure#0}"
        );
        assert!(frames.last().unwrap().in_project);
    }

    #[test]
    fn text_that_isnt_a_backtrace_has_no_frames() {
        assert!(paths("/srv/app").frames_of("disabled backtrace").is_empty());
        assert!(paths("/srv/app").frames_of("").is_empty());
    }

    #[test]
    fn code_is_sent_for_the_applications_own_files_when_asked() {
        let directory =
            std::env::temp_dir().join(format!("laravel-bugsnag-code-{}", std::process::id()));
        std::fs::create_dir_all(directory.join("src")).unwrap();
        let source: String = (1..=10)
            .map(|line| format!("let line_{line} = {line};\n"))
            .collect();
        std::fs::write(directory.join("src/sample.rs"), source).unwrap();

        let mut paths = Paths {
            project_root: Some(directory.clone()),
            strip_path: None,
            send_code: true,
        };

        let frame = paths.frame("src/sample.rs", 5, None, None);
        let code = frame.code.unwrap();
        assert_eq!(
            code.keys().copied().collect::<Vec<_>>(),
            vec![2, 3, 4, 5, 6, 7, 8]
        );
        assert_eq!(code[&5], "let line_5 = 5;");

        let top = paths.frame("src/sample.rs", 1, None, None).code.unwrap();
        assert_eq!(top.keys().copied().collect::<Vec<_>>(), vec![1, 2, 3, 4]);

        // A line the file doesn't have, a file that isn't there, and code switched off.
        assert!(paths.frame("src/sample.rs", 99, None, None).code.is_none());
        assert!(paths.frame("src/missing.rs", 1, None, None).code.is_none());
        paths.send_code = false;
        assert!(paths.frame("src/sample.rs", 5, None, None).code.is_none());

        std::fs::remove_dir_all(directory).unwrap();
    }
}
