//! AWS Signature Version 4, as DynamoDB requires it.
//!
//! The steps are those of AWS's "Create a signed AWS API request": a canonical request, a string
//! to sign over its hash, a key derived from the secret for the day, region and service, and an
//! `Authorization` header with the signature. The tests check the result against the signatures
//! botocore, AWS's Python SDK core, computes for the same requests.

use std::fmt::Write as _;
use std::time::SystemTime;

use hmac::{Hmac, KeyInit, Mac};
use laravel::http::client::reqwest::Url;
use laravel::time::Timestamp;
use sha2::{Digest, Sha256};

const ALGORITHM: &str = "AWS4-HMAC-SHA256";

/// What a request is signed with.
#[derive(Clone, Copy)]
pub(crate) struct Signer<'a> {
    pub access_key_id: &'a str,
    pub secret_access_key: &'a str,
    pub session_token: Option<&'a str>,
    pub region: &'a str,
    pub service: &'a str,
}

impl Signer<'_> {
    /// The headers to add to a request: `x-amz-date`, `x-amz-security-token` when there is a
    /// session token, and `authorization`.
    ///
    /// `headers` are the request's own headers that are signed, such as `content-type` and
    /// `x-amz-target`. The `host` header is signed as the HTTP client sends it: the URL's host,
    /// with the port when it isn't the scheme's default.
    pub(crate) fn sign(
        &self,
        method: &str,
        url: &Url,
        headers: &[(&str, &str)],
        body: &[u8],
        amz_date: &str,
    ) -> Vec<(&'static str, String)> {
        let date = &amz_date[..8];
        let mut signed: Vec<(String, String)> = headers
            .iter()
            .map(|(name, value)| (name.to_ascii_lowercase(), canonical_value(value)))
            .collect();
        signed.push(("host".to_owned(), host(url)));
        signed.push(("x-amz-date".to_owned(), amz_date.to_owned()));
        if let Some(token) = self.session_token {
            signed.push(("x-amz-security-token".to_owned(), canonical_value(token)));
        }
        signed.sort();

        let signed_headers = signed
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(";");
        let mut canonical = String::new();
        let _ = writeln!(canonical, "{method}");
        let _ = writeln!(canonical, "{}", encode(url.path(), true));
        let _ = writeln!(canonical, "{}", canonical_query(url));
        for (name, value) in &signed {
            let _ = writeln!(canonical, "{name}:{value}");
        }
        let _ = writeln!(canonical);
        let _ = writeln!(canonical, "{signed_headers}");
        canonical.push_str(&hex(&Sha256::digest(body)));

        let scope = format!("{date}/{}/{}/aws4_request", self.region, self.service);
        let string_to_sign = format!(
            "{ALGORITHM}\n{amz_date}\n{scope}\n{}",
            hex(&Sha256::digest(canonical.as_bytes()))
        );

        let key = [date, self.region, self.service, "aws4_request"]
            .iter()
            .fold(
                format!("AWS4{}", self.secret_access_key).into_bytes(),
                |key, part| hmac(&key, part.as_bytes()),
            );
        let signature = hex(&hmac(&key, string_to_sign.as_bytes()));

        let mut added = vec![("x-amz-date", amz_date.to_owned())];
        if let Some(token) = self.session_token {
            added.push(("x-amz-security-token", token.to_owned()));
        }
        added.push((
            "authorization",
            format!(
                "{ALGORITHM} Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
                self.access_key_id
            ),
        ));
        added
    }
}

/// The time a request is signed at, as `x-amz-date` writes it: `20261207T120000Z`.
///
/// It is the machine's clock, not the application's: a test that freezes `laravel::now()`
/// still signs with the real time, as AWS requires.
pub(crate) fn amz_date(now: SystemTime) -> String {
    Timestamp::try_from(now)
        .unwrap_or(Timestamp::UNIX_EPOCH)
        .strftime("%Y%m%dT%H%M%SZ")
        .to_string()
}

/// The `Host` header the HTTP client sends for this URL.
pub(crate) fn host(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

/// A header value as it is signed: trimmed, with runs of spaces made one.
fn canonical_value(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The query string's parameters, each encoded and in order.
fn canonical_query(url: &Url) -> String {
    let mut pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(key, value)| (encode(&key, false), encode(&value, false)))
        .collect();
    pairs.sort();
    pairs
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// Percent-encode everything but the unreserved characters, and `/` in a path.
fn encode(text: &str, path: bool) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'~')
            || (path && byte == b'/')
        {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    if encoded.is_empty() && path {
        encoded.push('/');
    }
    encoded
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    // The values below are what botocore 1.44 computes for the same requests
    // (/home/claude/scripts/dynamodb/sigv4_vectors.py in the crate's development notes). The
    // first is also the worked example in AWS's documentation of Signature Version 4.
    const KEY: &str = "AKIDEXAMPLE";
    const SECRET: &str = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY";
    const BODY: &[u8] = br#"{"TableName":"orders","Key":{"id":{"S":"o-1"}}}"#;
    const TARGET: (&str, &str) = ("X-Amz-Target", "DynamoDB_20120810.GetItem");
    const JSON: (&str, &str) = ("Content-Type", "application/x-amz-json-1.0");

    fn signer<'a>(region: &'a str, service: &'a str, token: Option<&'a str>) -> Signer<'a> {
        Signer {
            access_key_id: KEY,
            secret_access_key: SECRET,
            session_token: token,
            region,
            service,
        }
    }

    fn authorization<'a>(headers: &'a [(&'static str, String)]) -> &'a str {
        &headers
            .iter()
            .find(|(name, _)| *name == "authorization")
            .expect("an authorization header")
            .1
    }

    #[test]
    fn the_example_in_the_aws_documentation_gets_its_signature() {
        let url =
            Url::parse("https://iam.amazonaws.com/?Action=ListUsers&Version=2010-05-08").unwrap();
        let headers = signer("us-east-1", "iam", None).sign(
            "GET",
            &url,
            &[(
                "Content-Type",
                "application/x-www-form-urlencoded; charset=utf-8",
            )],
            b"",
            "20150830T123600Z",
        );

        assert_eq!(
            authorization(&headers),
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/iam/aws4_request, \
             SignedHeaders=content-type;host;x-amz-date, \
             Signature=5d672d79c15b13162d9279b0855cfba6789a8edb4c82c400e06b5924a6f2b5d7"
        );
    }

    #[test]
    fn a_dynamodb_request_is_signed_as_botocore_signs_it() {
        let url = Url::parse("https://dynamodb.eu-west-1.amazonaws.com/").unwrap();
        let headers = signer("eu-west-1", "dynamodb", None).sign(
            "POST",
            &url,
            &[JSON, TARGET],
            BODY,
            "20261207T120000Z",
        );

        assert_eq!(headers[0], ("x-amz-date", "20261207T120000Z".to_owned()));
        assert_eq!(
            authorization(&headers),
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20261207/eu-west-1/dynamodb/aws4_request, \
             SignedHeaders=content-type;host;x-amz-date;x-amz-target, \
             Signature=7f0f6e6851a3794c16373cb3b05e1b7880fde8f1ad18899577bef1b1c9e259d2"
        );
    }

    #[test]
    fn a_session_token_is_sent_and_signed() {
        let url = Url::parse("https://dynamodb.eu-west-1.amazonaws.com/").unwrap();
        let headers = signer("eu-west-1", "dynamodb", Some("FQoGZXIvYXdzEXAMPLETOKEN")).sign(
            "POST",
            &url,
            &[JSON, TARGET],
            BODY,
            "20261207T120000Z",
        );

        assert!(headers.contains(&(
            "x-amz-security-token",
            "FQoGZXIvYXdzEXAMPLETOKEN".to_owned()
        )));
        assert_eq!(
            authorization(&headers),
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20261207/eu-west-1/dynamodb/aws4_request, \
             SignedHeaders=content-type;host;x-amz-date;x-amz-security-token;x-amz-target, \
             Signature=4ac588a0f1a429f3da608ec70bd088eed190f9d481e91ffb6062d0f7a701654e"
        );
    }

    #[test]
    fn a_local_endpoint_signs_its_port_in_the_host() {
        let url = Url::parse("http://127.0.0.1:8000/").unwrap();
        let headers = signer("us-east-1", "dynamodb", None).sign(
            "POST",
            &url,
            &[JSON, TARGET],
            BODY,
            "20261207T120000Z",
        );

        assert_eq!(
            authorization(&headers),
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20261207/us-east-1/dynamodb/aws4_request, \
             SignedHeaders=content-type;host;x-amz-date;x-amz-target, \
             Signature=4e603454f7e51776fc5e970c24fcbcb7527ae8aace98c9e16c60ed72c0b081fd"
        );
    }

    #[test]
    fn the_default_port_stays_out_of_the_host() {
        assert_eq!(
            host(&Url::parse("https://dynamodb.us-east-1.amazonaws.com:443/").unwrap()),
            "dynamodb.us-east-1.amazonaws.com"
        );
        assert_eq!(
            host(&Url::parse("http://localhost:8000/").unwrap()),
            "localhost:8000"
        );
    }

    #[test]
    fn the_date_is_written_in_the_basic_format() {
        let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_765_108_800);

        assert_eq!(amz_date(time), "20251207T120000Z");
    }

    #[test]
    fn paths_and_query_values_are_encoded_as_aws_requires() {
        assert_eq!(encode("/a b/c~d", true), "/a%20b/c~d");
        assert_eq!(encode("a/b=c", false), "a%2Fb%3Dc");
        assert_eq!(encode("", true), "/");
    }
}
