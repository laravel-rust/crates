//! One Chrome, its page, and what Dusk keeps track of in it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chromiumoxide::Page;
use chromiumoxide::browser::BrowserConfig;
use chromiumoxide::cdp::browser_protocol::emulation::SetFocusEmulationEnabledParams;
use chromiumoxide::cdp::browser_protocol::log::{
    EnableParams as EnableLog, EventEntryAdded, LogEntryLevel,
};
use chromiumoxide::cdp::browser_protocol::page::{
    ClientNavigationDisposition, EventFrameNavigated, EventFrameRequestedNavigation,
    EventFrameStartedLoading, EventFrameStoppedLoading, EventJavascriptDialogClosed,
    EventJavascriptDialogOpening, EventNavigatedWithinDocument,
};
use chromiumoxide::cdp::browser_protocol::target::{CloseTargetParams, GetTargetsParams};
use chromiumoxide::cdp::js_protocol::runtime::{
    ConsoleApiCalledType, EventConsoleApiCalled, EventExceptionThrown, RemoteObject,
};
use chromiumoxide::listeners::EventStream;
use futures::{FutureExt, StreamExt};
use laravel::Application;
use tokio::task::JoinHandle;

use crate::chrome;
use crate::config::DuskConfig;
use crate::console::{ConsoleMessage, Level};
use crate::error::{Error, Result};
use crate::server::{self, Server};

/// A JavaScript dialog that is open in the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Dialog {
    /// `alert`, `confirm`, `prompt` or `beforeunload`.
    pub(crate) kind: String,
    pub(crate) message: String,
    pub(crate) default_prompt: Option<String>,
}

/// What the page's events say. Navigation events are numbered in the order they arrived, so a
/// step can tell an event that came after it began from one that was already on its way.
#[derive(Debug, Default)]
pub(crate) struct State {
    /// The number of the last navigation event.
    pub(crate) seq: u64,
    /// The number of the last navigation the page asked for in its own tab, such as by a form
    /// or a link.
    pub(crate) requested: u64,
    /// The number of the last time the main frame started loading.
    pub(crate) started: u64,
    /// The number of the last time it stopped.
    pub(crate) stopped: u64,
    /// The number of the last time it moved within the same document, such as to a `#fragment`.
    pub(crate) within: u64,
    /// The documents the main frame committed to, by loader, with the number of the commit.
    pub(crate) commits: Vec<(String, u64)>,
    /// The dialog that is open.
    pub(crate) dialog: Option<Dialog>,
    /// Everything the console got.
    pub(crate) console: Vec<ConsoleMessage>,
}

impl State {
    /// The number of the commit of the document that `loader` loads, once it has committed.
    pub(crate) fn committed(&self, loader: &str) -> Option<u64> {
        self.commits
            .iter()
            .find(|(committed, _)| committed == loader)
            .map(|(_, seq)| *seq)
    }
}

/// What a test changed about the window as it went.
#[derive(Debug, Default)]
pub(crate) struct Settings {
    /// The current page's selector shortcuts.
    pub(crate) page_elements: Vec<(String, String)>,
    /// Whether a failure's screenshot shows the whole page.
    pub(crate) fit_on_failure: bool,
    /// Where the mouse is.
    pub(crate) mouse: (f64, f64),
    /// The text to answer a prompt with when it is accepted.
    pub(crate) prompt_text: Option<String>,
    /// The modifier keys held down, as CDP's bits.
    pub(crate) held: i64,
}

/// The page's event streams, drained by [`Window::pump`].
struct Events {
    navigated: EventStream<EventFrameNavigated>,
    requested: EventStream<EventFrameRequestedNavigation>,
    within: EventStream<EventNavigatedWithinDocument>,
    started: EventStream<EventFrameStartedLoading>,
    stopped: EventStream<EventFrameStoppedLoading>,
    opening: EventStream<EventJavascriptDialogOpening>,
    closed: EventStream<EventJavascriptDialogClosed>,
    console: EventStream<EventConsoleApiCalled>,
    exceptions: EventStream<EventExceptionThrown>,
    log: EventStream<EventEntryAdded>,
}

/// One Chrome with one page, opened for a test.
pub(crate) struct Window {
    pub(crate) app: Application,
    pub(crate) config: Arc<DuskConfig>,
    pub(crate) server: Arc<Server>,
    /// Which of the test's browsers this is, from 0.
    pub(crate) index: usize,
    /// The test's name, for the files a failure saves.
    pub(crate) test: String,
    pub(crate) page: Page,
    /// The page's target ID, which is also its main frame's ID.
    target: String,
    /// The DevTools address of the browser.
    ws_url: String,
    devtools_port: Option<u16>,
    browser: Mutex<Option<chromiumoxide::Browser>>,
    handler: JoinHandle<()>,
    events: Mutex<Events>,
    state: Mutex<State>,
    settings: Mutex<Settings>,
    profile: PathBuf,
}

impl std::fmt::Debug for Window {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Window")
            .field("index", &self.index)
            .field("test", &self.test)
            .field("url", &self.server.base_url().as_str())
            .finish_non_exhaustive()
    }
}

/// A profile directory of its own for each Chrome, since two Chromes can't share one.
fn profile_directory() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    std::env::temp_dir().join(format!(
        "laravel-dusk-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

/// The preferences of a new profile: Chrome doesn't offer to save a password, an address or a card
/// after a form is sent, or check a password against leaks. The bubble that offers it takes the
/// keyboard from the page, so the keys a test types next would go nowhere.
const PREFERENCES: &str = r#"{
  "credentials_enable_service": false,
  "profile": { "password_manager_enabled": false, "password_manager_leak_detection": false },
  "autofill": { "profile_enabled": false, "credit_card_enabled": false }
}"#;

/// Give a new profile directory its preferences.
fn prepare_profile(profile: &Path) -> std::io::Result<()> {
    let default = profile.join("Default");
    std::fs::create_dir_all(&default)?;
    std::fs::write(default.join("Preferences"), PREFERENCES)
}

/// Add a command-line argument as written, such as `--lang=fr`. chromiumoxide adds the dashes
/// itself and wants the name and the value apart.
fn with_argument(
    builder: chromiumoxide::browser::BrowserConfigBuilder,
    argument: &str,
) -> chromiumoxide::browser::BrowserConfigBuilder {
    let argument = argument.trim_start_matches('-');
    match argument.split_once('=') {
        Some((key, value)) => builder.arg((key, value)),
        None => builder.arg(argument),
    }
}

impl Window {
    /// Start Chrome and open its page.
    pub(crate) async fn launch(
        app: Application,
        config: Arc<DuskConfig>,
        server: Arc<Server>,
        index: usize,
        test: String,
    ) -> Result<Self> {
        let binary = chrome::chrome_binary(&config)?;

        // Chrome can fail to start for a moment's reason, such as a display that is busy or a
        // port another process took, so it gets a second try.
        let mut attempt = 0;
        let (browser, handler, page, profile, devtools_port) = loop {
            attempt += 1;
            let profile = profile_directory();
            let _ = std::fs::remove_dir_all(&profile);
            let devtools_port = server::reserve(config.port)?;

            match Self::start(
                &binary,
                &profile,
                devtools_port,
                &config,
                server.chrome_arguments(),
            )
            .await
            {
                Ok((browser, handler, page)) => {
                    break (browser, handler, page, profile, devtools_port);
                }
                Err(error) => {
                    if let Some(port) = devtools_port {
                        server::release(port);
                    }
                    let _ = std::fs::remove_dir_all(&profile);
                    if attempt >= 2 || !matches!(error, Error::Launch(_)) {
                        return Err(error);
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
        };

        let events = Events {
            navigated: page.event_listener::<EventFrameNavigated>().await?,
            requested: page
                .event_listener::<EventFrameRequestedNavigation>()
                .await?,
            within: page
                .event_listener::<EventNavigatedWithinDocument>()
                .await?,
            started: page.event_listener::<EventFrameStartedLoading>().await?,
            stopped: page.event_listener::<EventFrameStoppedLoading>().await?,
            opening: page
                .event_listener::<EventJavascriptDialogOpening>()
                .await?,
            closed: page.event_listener::<EventJavascriptDialogClosed>().await?,
            console: page.event_listener::<EventConsoleApiCalled>().await?,
            exceptions: page.event_listener::<EventExceptionThrown>().await?,
            log: page.event_listener::<EventEntryAdded>().await?,
        };
        page.execute(EnableLog::default()).await?;
        // The page acts as if its window had the focus, as it does without a window. With windows,
        // the newest one takes the focus, so tests running at the same time would take the
        // keyboard from each other.
        page.execute(SetFocusEmulationEnabledParams::new(true))
            .await?;

        let fit_on_failure = config.fit_on_failure;
        Ok(Self {
            app,
            config,
            server,
            index,
            test,
            target: page.target_id().as_ref().to_owned(),
            ws_url: browser.websocket_address().clone(),
            page,
            devtools_port,
            browser: Mutex::new(Some(browser)),
            handler,
            events: Mutex::new(events),
            state: Mutex::new(State::default()),
            settings: Mutex::new(Settings {
                fit_on_failure,
                ..Settings::default()
            }),
            profile,
        })
    }

    async fn start(
        binary: &Path,
        profile: &Path,
        devtools_port: Option<u16>,
        config: &DuskConfig,
        arguments: &[(String, String)],
    ) -> Result<(chromiumoxide::Browser, JoinHandle<()>, Page)> {
        prepare_profile(profile).map_err(|error| {
            Error::Launch(format!(
                "Dusk couldn't write Chrome's profile in {}: {error}",
                profile.display()
            ))
        })?;
        let mut builder = BrowserConfig::builder()
            .chrome_executable(binary)
            .user_data_dir(profile)
            .viewport(None)
            .launch_timeout(Duration::from_secs(30))
            .request_timeout(Duration::from_secs(config.wait_seconds.max(30)))
            .arg("disable-search-engine-choice-screen")
            .arg("disable-smooth-scrolling");
        if let Some(port) = devtools_port {
            builder = builder.port(port);
        }
        builder = if config.headless {
            builder.new_headless_mode().arg("disable-gpu")
        } else {
            builder.with_head()
        };
        builder = if config.start_maximized {
            builder.arg("start-maximized")
        } else {
            builder.window_size(config.window_size.width, config.window_size.height)
        };
        if chrome::running_as_root() {
            builder = builder.no_sandbox();
        }
        for (name, value) in arguments {
            builder = builder.arg((name.as_str(), value.as_str()));
        }
        for extra in &config.chrome_arguments {
            builder = with_argument(builder, extra);
        }
        let browser_config = builder.build().map_err(Error::Launch)?;

        let (browser, mut handler) = chromiumoxide::Browser::launch(browser_config)
            .await
            .map_err(|error| Error::Launch(format!("{error} ({})", binary.display())))?;

        let handler = tokio::spawn(async move {
            let mut failures = 0;
            while let Some(event) = handler.next().await {
                failures = if event.is_err() { failures + 1 } else { 0 };
                // A connection that only fails is gone.
                if failures > 50 {
                    break;
                }
            }
        });

        let page = match browser.new_page("about:blank").await {
            Ok(page) => page,
            Err(error) => {
                handler.abort();
                return Err(error.into());
            }
        };

        // Chrome opens a tab of its own at start. Close it, so the window shows the test's page.
        if let Ok(targets) = browser.execute(GetTargetsParams::default()).await {
            for target in targets.result.target_infos {
                if target.r#type == "page" && &target.target_id != page.target_id() {
                    let _ = browser
                        .execute(CloseTargetParams::new(target.target_id))
                        .await;
                }
            }
        }

        Ok((browser, handler, page))
    }

    /// Take the events that arrived since the last call into [`State`].
    pub(crate) fn pump(&self) -> MutexGuard<'_, State> {
        let mut events = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);

        // Each stream is in order, but the streams aren't in order with each other. A page's
        // navigation events come seconds or at least milliseconds apart from the next
        // navigation's, so numbering them stream by stream keeps them in order where it matters.
        while let Some(Some(event)) = events.requested.next().now_or_never() {
            if event.frame_id.as_ref() == self.target
                && event.disposition == ClientNavigationDisposition::CurrentTab
            {
                state.seq += 1;
                state.requested = state.seq;
            }
        }
        while let Some(Some(event)) = events.started.next().now_or_never() {
            if event.frame_id.as_ref() == self.target {
                state.seq += 1;
                state.started = state.seq;
            }
        }
        while let Some(Some(event)) = events.navigated.next().now_or_never() {
            if event.frame.id.as_ref() == self.target {
                state.seq += 1;
                let seq = state.seq;
                state
                    .commits
                    .push((event.frame.loader_id.as_ref().to_owned(), seq));
                let excess = state.commits.len().saturating_sub(16);
                state.commits.drain(..excess);
            }
        }
        while let Some(Some(event)) = events.within.next().now_or_never() {
            if event.frame_id.as_ref() == self.target {
                state.seq += 1;
                state.within = state.seq;
            }
        }
        while let Some(Some(event)) = events.stopped.next().now_or_never() {
            if event.frame_id.as_ref() == self.target {
                state.seq += 1;
                state.stopped = state.seq;
            }
        }
        while let Some(Some(event)) = events.opening.next().now_or_never() {
            state.dialog = Some(Dialog {
                kind: event.r#type.as_ref().to_ascii_lowercase(),
                message: event.message.clone(),
                default_prompt: event.default_prompt.clone(),
            });
        }
        while let Some(Some(_)) = events.closed.next().now_or_never() {
            state.dialog = None;
        }
        while let Some(Some(event)) = events.console.next().now_or_never() {
            state.console.push(console_message(&event));
        }
        while let Some(Some(event)) = events.exceptions.next().now_or_never() {
            state.console.push(exception_message(&event));
        }
        while let Some(Some(event)) = events.log.next().now_or_never() {
            state.console.push(log_message(&event));
        }

        state
    }

    /// The dialog that is open, if any.
    pub(crate) fn dialog(&self) -> Option<Dialog> {
        self.pump().dialog.clone()
    }

    /// Note that the open dialog was answered.
    pub(crate) fn dialog_closed(&self) {
        self.pump().dialog = None;
    }

    /// The console's messages, without the ones the configuration ignores.
    pub(crate) fn console(&self) -> Vec<ConsoleMessage> {
        let ignored = &self.config.ignore_console_messages;
        self.pump()
            .console
            .iter()
            .filter(|message| {
                !ignored
                    .iter()
                    .any(|ignored| message.message.contains(ignored.as_str()))
            })
            .cloned()
            .collect()
    }

    pub(crate) fn settings(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `path` from the application's directory, unless it is absolute.
    pub(crate) fn path(&self, path: &Path) -> PathBuf {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.app.config().app.base_path.join(path)
        }
    }

    /// The name of the files this browser saves for a failure, from the test's name.
    pub(crate) fn failure_name(&self) -> String {
        format!("{}-{}", self.test, self.index)
    }

    /// The DevTools address of the page itself, for a connection of its own.
    pub(crate) fn page_ws_url(&self) -> String {
        match self.ws_url.split_once("/devtools/browser/") {
            Some((root, _)) => format!("{root}/devtools/page/{}", self.target),
            None => self.ws_url.clone(),
        }
    }
}

/// Start Chrome as the tests do, and return its version.
pub(crate) async fn version(binary: &Path, config: &DuskConfig) -> Result<String> {
    let profile = profile_directory();
    let devtools_port = server::reserve(config.port)?;
    let started = Window::start(binary, &profile, devtools_port, config, &[]).await;

    let version = match started {
        Ok((mut browser, handler, _page)) => {
            let version = browser.version().await.map(|version| version.product);
            let _ = browser.close().await;
            let _ = browser.wait().await;
            handler.abort();
            version.map_err(Error::from)
        }
        Err(error) => Err(error),
    };

    if let Some(port) = devtools_port {
        server::release(port);
    }
    let _ = std::fs::remove_dir_all(&profile);

    version
}

impl Drop for Window {
    fn drop(&mut self) {
        if std::thread::panicking() {
            crate::capture::failure(self);
        }

        let browser = self
            .browser
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(mut browser) = browser {
            if let Some(child) = browser.get_mut_child() {
                let child = child.as_mut_inner();
                let _ = child.start_kill();
                for _ in 0..200 {
                    if matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            drop(browser);
        }
        self.handler.abort();

        if let Some(port) = self.devtools_port {
            server::release(port);
        }
        // Chrome's helpers may still be writing to the profile for a moment.
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.profile).is_ok() || !self.profile.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// When an event happened, in milliseconds since the Unix epoch.
fn milliseconds(timestamp: f64) -> i64 {
    // CDP times are milliseconds since the epoch, with a fraction.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a timestamp in milliseconds fits an i64"
    )]
    let milliseconds = timestamp as i64;
    milliseconds
}

/// What a console argument says: a string as it is, other values as JSON or as Chrome
/// describes them.
fn describe(argument: &RemoteObject) -> String {
    match &argument.value {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(value) => value.to_string(),
        None => argument
            .description
            .clone()
            .or_else(|| {
                argument
                    .unserializable_value
                    .as_ref()
                    .map(|value| value.as_ref().to_owned())
            })
            .unwrap_or_else(|| argument.r#type.as_ref().to_owned()),
    }
}

fn console_message(event: &EventConsoleApiCalled) -> ConsoleMessage {
    let level = match event.r#type {
        ConsoleApiCalledType::Error | ConsoleApiCalledType::Assert => Level::Severe,
        ConsoleApiCalledType::Warning => Level::Warning,
        ConsoleApiCalledType::Debug => Level::Debug,
        _ => Level::Info,
    };

    ConsoleMessage {
        level,
        message: event
            .args
            .iter()
            .map(describe)
            .collect::<Vec<_>>()
            .join(" "),
        source: "console-api".to_owned(),
        timestamp: milliseconds(*event.timestamp.inner()),
    }
}

fn exception_message(event: &EventExceptionThrown) -> ConsoleMessage {
    let details = &event.exception_details;
    let description = details
        .exception
        .as_ref()
        .and_then(|exception| exception.description.clone())
        .map(|description| description.lines().next().unwrap_or_default().to_owned())
        .unwrap_or_else(|| details.text.clone());
    let message = match &details.url {
        Some(url) if !url.is_empty() => format!(
            "{url} {}:{} Uncaught {description}",
            details.line_number + 1,
            details.column_number + 1
        ),
        _ => format!("Uncaught {description}"),
    };

    ConsoleMessage {
        level: Level::Severe,
        message,
        source: "javascript".to_owned(),
        timestamp: milliseconds(*event.timestamp.inner()),
    }
}

fn log_message(event: &EventEntryAdded) -> ConsoleMessage {
    let entry = &event.entry;
    let level = match entry.level {
        LogEntryLevel::Error => Level::Severe,
        LogEntryLevel::Warning => Level::Warning,
        LogEntryLevel::Info => Level::Info,
        LogEntryLevel::Verbose => Level::Debug,
    };
    let message = match &entry.url {
        Some(url) if !url.is_empty() => format!("{url} - {}", entry.text),
        _ => entry.text.clone(),
    };

    ConsoleMessage {
        level,
        message,
        source: entry.source.as_ref().to_owned(),
        timestamp: milliseconds(*entry.timestamp.inner()),
    }
}
