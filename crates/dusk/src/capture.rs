//! What a failed test leaves behind: a screenshot of each browser, its console log, and the
//! page's source.
//!
//! A test fails by panicking. While the panic unwinds, the test's runtime can no longer drive
//! Chrome, so each browser opens a DevTools connection of its own to its page, on a thread of
//! its own, and takes the screenshot and the source through it.

use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

use crate::window::Window;

/// How long Chrome gets to answer each command.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Save what the browser showed when the test failed, and say where it went.
pub(crate) fn failure(window: &Window) {
    let name = window.failure_name();
    let mut saved: Vec<PathBuf> = Vec::new();

    let console = window.console();
    if !console.is_empty() {
        let path = window
            .path(&window.config.console_path)
            .join(format!("{name}.log"));
        match serde_json::to_string_pretty(&console) {
            Ok(log) if write(&path, log.as_bytes()) => saved.push(path),
            _ => {}
        }
    }

    let url = window.page_ws_url();
    let full_page = window.settings().fit_on_failure;
    let snapshot = std::thread::spawn(move || snapshot(&url, full_page)).join();
    match snapshot {
        Ok(Ok((screenshot, source))) => {
            let path = window
                .path(&window.config.screenshots_path)
                .join(format!("failure-{name}.png"));
            if write(&path, &screenshot) {
                saved.push(path);
            }
            if let Some(source) = source {
                let path = window
                    .path(&window.config.source_path)
                    .join(format!("{name}.txt"));
                if write(&path, source.as_bytes()) {
                    saved.push(path);
                }
            }
        }
        Ok(Err(error)) => eprintln!("Dusk couldn't take a screenshot of the failure: {error}"),
        Err(_) => eprintln!("Dusk couldn't take a screenshot of the failure"),
    }

    if !saved.is_empty() {
        eprintln!(
            "Dusk saved what browser {} showed when the test failed:\n{}",
            window.index,
            saved
                .iter()
                .map(|path| format!("  {}", path.display()))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

/// Write a file, creating its directory. Says so on the standard error when it can't.
pub(crate) fn write(path: &Path, contents: &[u8]) -> bool {
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path, contents));

    match written {
        Ok(()) => true,
        Err(error) => {
            eprintln!("Dusk couldn't write {}: {error}", path.display());
            false
        }
    }
}

/// A screenshot of the page and its source, through a DevTools connection of their own.
fn snapshot(url: &str, full_page: bool) -> Result<(Vec<u8>, Option<String>), String> {
    let (socket, _) = tungstenite::connect(url).map_err(|error| error.to_string())?;
    let mut devtools = DevTools { socket, next: 0 };
    devtools.timeout(TIMEOUT);

    let params = if full_page {
        let metrics = devtools.call("Page.getLayoutMetrics", json!({}))?;
        let size = &metrics["cssContentSize"];
        match (size["width"].as_f64(), size["height"].as_f64()) {
            (Some(width), Some(height)) if width > 0.0 && height > 0.0 => json!({
                "format": "png",
                "captureBeyondViewport": true,
                "clip": { "x": 0, "y": 0, "width": width, "height": height, "scale": 1 },
            }),
            _ => json!({ "format": "png" }),
        }
    } else {
        json!({ "format": "png" })
    };
    let screenshot = devtools.call("Page.captureScreenshot", params)?;
    let screenshot = base64::engine::general_purpose::STANDARD
        .decode(screenshot["data"].as_str().unwrap_or_default())
        .map_err(|error| error.to_string())?;

    // A dialog keeps the page from running scripts, so the source is given up on soon.
    devtools.timeout(Duration::from_secs(2));
    let source = devtools
        .call(
            "Runtime.evaluate",
            json!({ "expression": "document.documentElement.outerHTML", "returnByValue": true }),
        )
        .ok()
        .and_then(|result| result["result"]["value"].as_str().map(str::to_owned));

    let _ = devtools.socket.close(None);

    Ok((screenshot, source))
}

/// A plain DevTools connection to a page.
struct DevTools {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    next: u64,
}

impl DevTools {
    fn timeout(&mut self, timeout: Duration) {
        if let MaybeTlsStream::Plain(stream) = self.socket.get_mut() {
            let _ = stream.set_read_timeout(Some(timeout));
        }
    }

    /// Send a command and wait for its answer, passing over the events that come first.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        let command = json!({ "id": id, "method": method, "params": params });
        self.socket
            .send(Message::text(command.to_string()))
            .map_err(|error| error.to_string())?;

        loop {
            let message = self.socket.read().map_err(|error| error.to_string())?;
            let Message::Text(text) = message else {
                continue;
            };
            let Ok(answer) = serde_json::from_str::<Value>(text.as_str()) else {
                continue;
            };
            if answer["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(error) = answer.get("error") {
                return Err(error["message"]
                    .as_str()
                    .unwrap_or("Chrome refused")
                    .to_owned());
            }
            return Ok(answer["result"].clone());
        }
    }
}
