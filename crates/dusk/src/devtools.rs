//! A plain DevTools connection to a page, beside chromiumoxide's: for what has to reach Chrome
//! without passing through chromiumoxide.
//!
//! A failed test's screenshot is taken through one while the test's runtime unwinds, and
//! [`navigate`] sends `Page.navigate` through one. chromiumoxide holds the answer to
//! `Page.navigate` back until it has seen the new page's `load` itself, and it forgets a `load`
//! it saw when Chrome reports the frame as loading again, which Chrome does when a page changes
//! its own address with `history.replaceState` or `pushState` just after it loaded. The answer
//! then comes only when the request times out, and every later navigation waits behind it. For
//! a navigation that loads no new page, of a part of the same page, an empty `204` answer or a
//! download, it comes only then every time. Through a connection of Dusk's own, Chrome answers
//! once a navigation to a new document has committed or failed, and one within the same
//! document as soon as it has asked the page to move, before the page has; Dusk follows both
//! from the page's events.

use std::net::TcpStream;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// A plain DevTools connection to a page.
pub(crate) struct DevTools {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    next: u64,
    /// How long Chrome has to answer a command.
    timeout: Duration,
}

impl DevTools {
    /// Connect to the page whose DevTools address is `url`, and give Chrome up to `timeout`
    /// to answer each command.
    pub(crate) fn connect(url: &str, timeout: Duration) -> Result<Self, String> {
        let (socket, _) = tungstenite::connect(url).map_err(|error| error.to_string())?;
        let mut devtools = Self {
            socket,
            next: 0,
            timeout,
        };
        devtools.timeout(timeout);
        Ok(devtools)
    }

    /// Give Chrome up to `timeout` to answer each command from now on.
    pub(crate) fn timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
        if let MaybeTlsStream::Plain(stream) = self.socket.get_mut() {
            let _ = stream.set_read_timeout(Some(timeout));
        }
    }

    /// Send a command and wait for its answer, passing over the events that come first.
    pub(crate) fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        let command = json!({ "id": id, "method": method, "params": params });
        self.socket
            .send(Message::text(command.to_string()))
            .map_err(|error| error.to_string())?;

        loop {
            let message = self.socket.read().map_err(|error| match error {
                tungstenite::Error::Io(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    format!(
                        "Chrome didn't answer within {} seconds",
                        self.timeout.as_secs()
                    )
                }
                error => error.to_string(),
            })?;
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

    /// Close the connection.
    pub(crate) fn close(mut self) {
        let _ = self.socket.close(None);
    }
}

/// What Chrome answers to `Page.navigate`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Navigated {
    /// The loader of the document that the navigation loads; none for a navigation within the
    /// same document, such as to a part of the same page, which Chrome answers before the page
    /// has moved.
    pub(crate) loader_id: Option<String>,
    /// Why the navigation didn't happen, such as `net::ERR_ABORTED` for a download or an empty
    /// `204` answer.
    pub(crate) error_text: Option<String>,
}

/// Sends `Page.navigate` to the page at the DevTools address `page`, over a connection of its
/// own, and returns Chrome's answer. This blocks: run it where blocking is allowed.
pub(crate) fn navigate(page: &str, url: &str, timeout: Duration) -> Result<Navigated, String> {
    let mut devtools = DevTools::connect(page, timeout)?;
    let answer = devtools.call("Page.navigate", json!({ "url": url }));
    devtools.close();
    serde_json::from_value(answer?).map_err(|error| error.to_string())
}
