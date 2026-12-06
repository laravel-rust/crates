//! Requests to Algolia's Search API, through the framework's HTTP client.
//!
//! Searches go to the read hosts with the search key, when there is one. Everything else goes
//! to the write hosts with the admin key. A host that can't be reached, times out, or answers
//! with a server error is followed by the next one, as Algolia's own clients do, and a `429`
//! waits as long as Algolia asks before it's tried again.

use std::time::Duration;

use laravel::http::Method;
use laravel::http::client;
use laravel::time::ExactDuration;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value as Json;

use crate::fake::Fakes;
use crate::{AlgoliaConfig, Error};

/// How a request is routed and authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// A search: the read hosts, the search key when there is one, and the read timeout.
    Search,
    /// Anything else: the write hosts, the admin key, and the write timeout.
    Admin,
}

/// A request to send.
#[derive(Debug, Clone)]
pub(crate) struct Call {
    pub(crate) method: Method,
    /// The path, such as `/1/indexes/posts/query`, with the index name already encoded.
    pub(crate) path: String,
    pub(crate) query: Vec<(String, String)>,
    pub(crate) body: Option<Json>,
    pub(crate) route: Route,
    /// What the request does, for messages, such as ``save records into index `posts` ``.
    pub(crate) action: String,
}

impl Call {
    pub(crate) fn new(
        method: Method,
        path: String,
        route: Route,
        action: impl Into<String>,
    ) -> Self {
        Self {
            method,
            path,
            query: Vec::new(),
            body: None,
            route,
            action: action.into(),
        }
    }

    #[must_use]
    pub(crate) fn json(mut self, body: Json) -> Self {
        self.body = Some(body);
        self
    }
}

/// What Algolia answered.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Reply {
    /// A `2xx` with its JSON.
    Found(Json),
    /// A `404`: the index, or the record, doesn't exist.
    Missing,
}

impl Reply {
    /// The answer, or `None` for a `404`.
    pub(crate) fn found(self) -> Option<Json> {
        match self {
            Self::Found(json) => Some(json),
            Self::Missing => None,
        }
    }
}

/// How many times a `429` is waited out before it's an error.
const RATE_LIMIT_RETRIES: u32 = 3;

/// The longest wait for a `429` the engine accepts.
const RATE_LIMIT_WAIT: Duration = Duration::from_secs(10);

/// How long the engine waits for a task to be published before it gives up.
const TASK_WAIT: Duration = Duration::from_secs(300);

/// The client of the engine and its commands.
#[derive(Clone)]
pub(crate) struct Api {
    pub(crate) config: AlgoliaConfig,
}

impl Api {
    pub(crate) const fn new(config: AlgoliaConfig) -> Self {
        Self { config }
    }

    /// The client of the current application.
    pub(crate) fn current() -> Result<Self, Error> {
        Ok(Self::new(AlgoliaConfig::current()?))
    }

    /// Send `call` and return Algolia's answer, trying each host in turn. While a test's
    /// [`fake`](crate::fake()) is active, the fake answers instead.
    pub(crate) async fn send(&self, call: Call) -> Result<Reply, Error> {
        if let Some(fake) = Fakes::active() {
            let (status, body) = fake.answer(&call);
            if status >= 500 {
                return Err(Error::Unreachable {
                    action: call.action,
                    reason: format!("the fake answered with HTTP {status}"),
                });
            }
            return reply(&call, status, &body.to_string());
        }

        let headers = headers(&self.config, call.route)?;
        let (hosts, timeout) = match call.route {
            Route::Search => (self.config.read_hosts(), self.config.read_timeout),
            Route::Admin => (self.config.write_hosts(), self.config.write_timeout),
        };

        let mut reason = String::from("no host is configured");
        for host in hosts {
            let mut waits = 0;
            loop {
                let mut request =
                    client::request(call.method.clone(), format!("{host}{}", call.path))
                        .headers(headers.iter().map(|(name, value)| (*name, value.as_str())))
                        .accept_json()
                        .timeout(timeout);
                if !call.query.is_empty() {
                    request = request.query(&call.query);
                }
                if let Some(body) = &call.body {
                    request = request.json(body);
                }

                match request.send().await {
                    Ok(response) if response.status() == 429 && waits < RATE_LIMIT_RETRIES => {
                        waits += 1;
                        laravel::task::sleep(ExactDuration::from(retry_after(
                            response.header("retry-after"),
                        )))
                        .await;
                    }
                    Ok(response) if response.status().is_server_error() => {
                        reason =
                            format!("{host} answered with HTTP {}", response.status().as_u16());
                        break;
                    }
                    Ok(response) => {
                        return reply(&call, response.status().as_u16(), &response.text());
                    }
                    // A request the client won't send, such as one a test's fake doesn't
                    // expect, fails the same on every host.
                    Err(error @ client::Error::Invalid(_)) => {
                        return Err(Error::Unreachable {
                            action: call.action,
                            reason: error.to_string(),
                        });
                    }
                    Err(error) => {
                        reason = if error.is_timeout() {
                            format!("{host} didn't answer in time")
                        } else {
                            format!("{host} couldn't be reached ({error})")
                        };
                        break;
                    }
                }
            }
        }

        Err(Error::Unreachable {
            action: call.action,
            reason,
        })
    }

    /// Wait until Algolia has published the task `task` of index `index`, which does `action`.
    pub(crate) async fn wait(&self, index: &str, task: &Json, action: &str) -> Result<(), Error> {
        let Some(task) = task.as_u64() else {
            return Err(Error::UnreadableAnswer {
                action: action.to_owned(),
            });
        };
        let path = format!("/1/indexes/{}/task/{task}", segment(index));
        let mut delay = Duration::from_millis(50);
        let mut waited = Duration::ZERO;

        loop {
            let call = Call::new(
                Method::GET,
                path.clone(),
                Route::Admin,
                format!("check the task to {action}"),
            );
            // The task of an index that a later task deleted or moved still answers, and a
            // missing one has nothing left to wait for.
            let Some(status) = self.send(call).await?.found() else {
                return Ok(());
            };
            if status["status"] == "published" {
                return Ok(());
            }
            if waited >= TASK_WAIT {
                return Err(Error::TaskTimedOut {
                    action: action.to_owned(),
                    seconds: waited.as_secs(),
                });
            }
            laravel::task::sleep(ExactDuration::from(delay)).await;
            waited += delay;
            delay = (delay * 2).min(Duration::from_secs(1));
        }
    }
}

/// The authentication headers of a request on `route`.
pub(crate) fn headers(
    config: &AlgoliaConfig,
    route: Route,
) -> Result<Vec<(&'static str, String)>, Error> {
    let app_id = config.app_id.clone().ok_or(Error::MissingAppId)?;
    let key = match route {
        Route::Search => config
            .search_key
            .clone()
            .or_else(|| config.admin_key.clone()),
        Route::Admin => config.admin_key.clone(),
    }
    .ok_or(Error::MissingAdminKey)?;

    Ok(vec![
        ("x-algolia-application-id", app_id),
        ("x-algolia-api-key", key),
        (
            "x-algolia-agent",
            format!("Laravel Rust Scout Algolia ({})", env!("CARGO_PKG_VERSION")),
        ),
    ])
}

/// Algolia's answer as a [`Reply`], or the error it stands for.
fn reply(call: &Call, status: u16, body: &str) -> Result<Reply, Error> {
    match status {
        200..=299 => {
            serde_json::from_str(body)
                .map(Reply::Found)
                .map_err(|_| Error::UnreadableAnswer {
                    action: call.action.clone(),
                })
        }
        404 => Ok(Reply::Missing),
        status => Err(Error::Refused {
            action: call.action.clone(),
            status,
            message: message(body),
        }),
    }
}

/// What an error answer says: its `message`, or the start of its body.
fn message(body: &str) -> String {
    const LIMIT: usize = 300;

    let said = serde_json::from_str::<Json>(body)
        .ok()
        .and_then(|answer| answer["message"].as_str().map(str::to_owned))
        .unwrap_or_else(|| body.trim().to_owned());
    if said.is_empty() {
        return "The answer had no body.".to_owned();
    }

    match said.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}...", &said[..end]),
        None => said,
    }
}

/// How long a `429` asks to wait, from its `Retry-After` header in seconds, one second without
/// one, and at most [`RATE_LIMIT_WAIT`].
fn retry_after(header: Option<&str>) -> Duration {
    header
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map_or(Duration::from_secs(1), Duration::from_secs)
        .min(RATE_LIMIT_WAIT)
}

/// The characters RFC 3986 leaves unencoded: letters, digits, `-`, `_`, `.` and `~`.
pub(crate) const UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// An index name as a URL path segment.
pub(crate) fn segment(name: &str) -> String {
    utf8_percent_encode(name, UNRESERVED).to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn configured() -> AlgoliaConfig {
        AlgoliaConfig {
            app_id: Some("APP".into()),
            admin_key: Some("admin".into()),
            search_key: Some("search".into()),
            ..AlgoliaConfig::default()
        }
    }

    #[test]
    fn searches_use_the_search_key_and_the_rest_the_admin_key() {
        let config = configured();

        let search = headers(&config, Route::Search).unwrap();
        assert_eq!(search[0], ("x-algolia-application-id", "APP".to_owned()));
        assert_eq!(search[1], ("x-algolia-api-key", "search".to_owned()));
        assert!(search[2].1.starts_with("Laravel Rust Scout Algolia ("));

        let admin = headers(&config, Route::Admin).unwrap();
        assert_eq!(admin[1], ("x-algolia-api-key", "admin".to_owned()));
    }

    #[test]
    fn without_a_search_key_searches_use_the_admin_key() {
        let config = AlgoliaConfig {
            search_key: None,
            ..configured()
        };

        assert_eq!(
            headers(&config, Route::Search).unwrap()[1],
            ("x-algolia-api-key", "admin".to_owned())
        );
    }

    #[test]
    fn the_application_and_the_admin_key_are_required() {
        let config = AlgoliaConfig {
            app_id: None,
            ..configured()
        };
        assert_eq!(headers(&config, Route::Admin), Err(Error::MissingAppId));

        let config = AlgoliaConfig {
            admin_key: None,
            ..configured()
        };
        assert_eq!(headers(&config, Route::Admin), Err(Error::MissingAdminKey));
        // A search key is enough to search.
        assert!(headers(&config, Route::Search).is_ok());
    }

    #[test]
    fn answers_become_replies_or_errors() {
        let call = Call::new(
            Method::POST,
            "/1/indexes/posts/query".into(),
            Route::Search,
            "search index `posts`",
        );

        assert_eq!(
            reply(&call, 200, r#"{"hits":[]}"#),
            Ok(Reply::Found(json!({ "hits": [] })))
        );
        assert_eq!(
            reply(&call, 404, r#"{"message":"Index does not exist"}"#),
            Ok(Reply::Missing)
        );
        assert_eq!(
            reply(&call, 400, r#"{"message":"Invalid filter","status":400}"#),
            Err(Error::Refused {
                action: "search index `posts`".into(),
                status: 400,
                message: "Invalid filter".into(),
            })
        );
        assert_eq!(
            reply(&call, 403, ""),
            Err(Error::Refused {
                action: "search index `posts`".into(),
                status: 403,
                message: "The answer had no body.".into(),
            })
        );
        assert_eq!(
            reply(&call, 200, "<html>"),
            Err(Error::UnreadableAnswer {
                action: "search index `posts`".into()
            })
        );
    }

    #[test]
    fn long_error_bodies_are_cut() {
        let long = "x".repeat(400);

        assert_eq!(message(&long).len(), 303);
        assert!(message(&long).ends_with("..."));
    }

    #[test]
    fn a_rate_limit_waits_as_asked_up_to_a_limit() {
        assert_eq!(retry_after(Some("3")), Duration::from_secs(3));
        assert_eq!(retry_after(Some("3600")), RATE_LIMIT_WAIT);
        assert_eq!(retry_after(Some("soon")), Duration::from_secs(1));
        assert_eq!(retry_after(None), Duration::from_secs(1));
    }

    #[test]
    fn index_names_are_encoded_in_paths() {
        assert_eq!(segment("posts"), "posts");
        assert_eq!(segment("staging_posts-2.v1~x"), "staging_posts-2.v1~x");
        assert_eq!(segment("my posts/é"), "my%20posts%2F%C3%A9");
    }
}
