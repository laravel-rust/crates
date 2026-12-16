//! What Elasticsearch answered.

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::Error;

/// An answer from Elasticsearch: its HTTP status, and its body.
///
/// Calls that return a `Response` have checked the status already: a failure is an
/// [`Error::Response`]. Only [`Request::send_any`](crate::Request::send_any) hands back
/// whatever came.
#[derive(Clone, Debug)]
pub struct Response {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
}

impl Response {
    /// The HTTP status.
    #[must_use]
    pub fn status(&self) -> u16 {
        self.status
    }

    /// Whether the status is in the 200s.
    #[must_use]
    pub fn successful(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The body, as it came.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.body
    }

    /// The body as text: what the `_cat` APIs answer when they are asked for `text/plain`.
    #[must_use]
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The body, read as a type of yours.
    ///
    /// # Errors
    ///
    /// [`Error::Decode`] when the body isn't JSON of that shape.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, Error> {
        serde_json::from_slice(&self.body).map_err(|error| Error::Decode {
            method: self.method.clone(),
            path: self.path.clone(),
            reason: error.to_string(),
        })
    }

    /// The body as a JSON value. An empty body, such as the answer to a `HEAD`, is `null`.
    ///
    /// # Errors
    ///
    /// [`Error::Decode`] when the body isn't JSON.
    pub fn value(&self) -> Result<Value, Error> {
        if self.body.iter().all(u8::is_ascii_whitespace) {
            return Ok(Value::Null);
        }

        self.json()
    }

    /// The error this answer is, when its status says that it is one.
    pub(crate) fn into_error(self) -> Error {
        let body: Value = serde_json::from_slice(&self.body).unwrap_or(Value::Null);
        let (kind, reason) = describe(&body, &self.body);

        Error::Response {
            method: self.method,
            path: self.path,
            status: self.status,
            kind,
            reason,
            body: Box::new(body),
        }
    }
}

/// Elasticsearch's name for an error and what it says about it. An error is an object with
/// a `type` and a `reason`; a proxy in front of the cluster, and some old calls, answer
/// with a string or with something that isn't JSON at all.
fn describe(body: &Value, raw: &[u8]) -> (String, String) {
    match body.get("error") {
        Some(Value::Object(error)) => {
            let kind = error
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let reason = error
                .get("reason")
                .and_then(Value::as_str)
                .filter(|reason| !reason.is_empty());
            let cause = error
                .get("root_cause")
                .and_then(|causes| causes.get(0))
                .and_then(|cause| cause.get("reason"))
                .and_then(Value::as_str)
                .filter(|reason| !reason.is_empty());

            // A search that fails says "all shards failed", and why only in its first cause.
            let reason = match (reason, cause) {
                (Some(reason), Some(cause)) if !reason.contains(cause) => {
                    format!("{reason}: {cause}")
                }
                (Some(reason), _) => reason.to_owned(),
                (None, Some(cause)) => cause.to_owned(),
                (None, None) => kind.to_owned(),
            };

            (kind.to_owned(), reason)
        }
        Some(Value::String(error)) => (String::new(), error.clone()),
        _ => {
            // A document that isn't there is answered with `"found": false` and no error.
            if body.get("found") == Some(&Value::Bool(false)) {
                return (String::new(), "not found".to_owned());
            }
            if body.get("result").and_then(Value::as_str) == Some("not_found") {
                return (String::new(), "not found".to_owned());
            }

            let text = String::from_utf8_lossy(raw);
            let text = text.trim();
            let mut end = text.len().min(300);
            while !text.is_char_boundary(end) {
                end -= 1;
            }

            (
                String::new(),
                if text.is_empty() {
                    "no reason was given".to_owned()
                } else {
                    text[..end].to_owned()
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_that_fails_says_why_in_its_first_cause() {
        let error = answer(400, r#"{"error":{"root_cause":[{"type":"illegal_argument_exception","reason":"Fielddata access on the _id field is disallowed"}],"type":"search_phase_execution_exception","reason":"all shards failed","phase":"query","grouped":true,"failed_shards":[]},"status":400}"#).into_error();

        assert_eq!(error.kind(), Some("search_phase_execution_exception"));
        assert_eq!(
            error.to_string(),
            "Elasticsearch answered 400 to GET /posts: all shards failed: Fielddata access on the _id field is disallowed"
        );
    }

    fn answer(status: u16, body: &str) -> Response {
        Response {
            method: "GET".to_owned(),
            path: "/posts".to_owned(),
            status,
            body: body.as_bytes().to_vec(),
        }
    }

    #[test]
    fn an_error_names_its_type_and_its_reason() {
        let error = answer(404, r#"{"error":{"root_cause":[{"type":"index_not_found_exception","reason":"no such index [posts]"}],"type":"index_not_found_exception","reason":"no such index [posts]","index":"posts"},"status":404}"#).into_error();

        assert_eq!(error.status(), Some(404));
        assert_eq!(error.kind(), Some("index_not_found_exception"));
        assert!(error.is_not_found());
        assert_eq!(
            error.to_string(),
            "Elasticsearch answered 404 to GET /posts: no such index [posts]"
        );
    }

    #[test]
    fn an_error_without_a_reason_takes_its_first_cause_s() {
        let error = answer(400, r#"{"error":{"root_cause":[{"type":"parsing_exception","reason":"unknown query [matc]"}],"type":"x_content_parse_exception","reason":""},"status":400}"#).into_error();

        assert!(
            error.to_string().ends_with("unknown query [matc]"),
            "{error}"
        );
    }

    #[test]
    fn answers_that_are_no_error_object_still_say_what_they_can() {
        assert!(
            answer(401, r#"{"error":"Unauthorized"}"#)
                .into_error()
                .to_string()
                .ends_with(": Unauthorized")
        );
        assert!(
            answer(404, r#"{"_index":"posts","_id":"9","found":false}"#)
                .into_error()
                .to_string()
                .ends_with(": not found")
        );
        assert!(
            answer(502, "<html>Bad Gateway</html>")
                .into_error()
                .to_string()
                .ends_with(": <html>Bad Gateway</html>")
        );
        assert!(
            answer(503, "")
                .into_error()
                .to_string()
                .ends_with(": no reason was given")
        );
    }

    #[test]
    fn an_empty_body_is_null() {
        assert_eq!(answer(200, "").value().unwrap(), Value::Null);
        assert_eq!(
            answer(200, r#"{"acknowledged":true}"#).value().unwrap()["acknowledged"],
            true
        );
        assert!(matches!(
            answer(200, "green open posts").value(),
            Err(Error::Decode { .. })
        ));
        assert_eq!(
            answer(200, "green open posts\n").text(),
            "green open posts\n"
        );
    }
}
