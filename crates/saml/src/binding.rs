//! The HTTP-Redirect and HTTP-POST bindings.

use std::io::{Read as _, Write as _};

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

use crate::crypto::{Certificate, PrivateKey, SignatureAlgorithm, base64_decode, base64_encode};
use crate::error::Invalid;
use crate::xml::escape_attribute;

/// The longest RelayState accepted. SAML asks for at most 80 bytes; some identity providers
/// send a whole URL.
pub(crate) const MAX_RELAY_STATE: usize = 8 * 1024;

/// What PHP's `urlencode` leaves alone: letters, digits and `-_.`. Spaces become `+`.
const QUERY_VALUE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.');

/// Encode a query string value as PHP's `urlencode` does.
pub(crate) fn encode(value: &str) -> String {
    utf8_percent_encode(value, QUERY_VALUE)
        .to_string()
        .replace("%20", "+")
}

/// Whether a message is a request or a response, which names its parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Request,
    Response,
}

impl Kind {
    pub(crate) const fn parameter(self) -> &'static str {
        match self {
            Self::Request => "SAMLRequest",
            Self::Response => "SAMLResponse",
        }
    }
}

/// Deflate and base64 a message for the HTTP-Redirect binding.
fn deflate(xml: &str) -> String {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(xml.as_bytes())
        .expect("writing to memory works");
    base64_encode(&encoder.finish().expect("deflating in memory works"))
}

/// Undo the HTTP-Redirect binding's DEFLATE, refusing more than `max_bytes` of output.
fn inflate(data: &[u8], max_bytes: usize) -> Option<String> {
    let limit = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut output = Vec::new();
    DeflateDecoder::new(data)
        .take(limit)
        .read_to_end(&mut output)
        .ok()?;
    if output.len() > max_bytes {
        return None;
    }
    String::from_utf8(output).ok()
}

/// The URL that carries a message with the HTTP-Redirect binding: the endpoint with
/// `SAMLRequest` (or `SAMLResponse`), `RelayState`, and with a key, `SigAlg` and `Signature`
/// over the exact bytes of the query string.
pub(crate) fn redirect_url(
    endpoint: &str,
    kind: Kind,
    xml: &str,
    relay_state: Option<&str>,
    signer: Option<(&PrivateKey, SignatureAlgorithm)>,
    extra: &[(String, String)],
) -> Result<String, String> {
    let mut query = format!("{}={}", kind.parameter(), encode(&deflate(xml)));
    if let Some(relay_state) = relay_state {
        query.push_str("&RelayState=");
        query.push_str(&encode(relay_state));
    }
    if let Some((key, algorithm)) = signer {
        query.push_str("&SigAlg=");
        query.push_str(&encode(algorithm.uri()));
        let signature = key.sign(algorithm, query.as_bytes())?;
        query.push_str("&Signature=");
        query.push_str(&encode(&base64_encode(&signature)));
    }
    for (name, value) in extra {
        query.push('&');
        query.push_str(&encode(name));
        query.push('=');
        query.push_str(&encode(value));
    }

    let separator = if endpoint.contains('?') { '&' } else { '?' };
    Ok(format!("{endpoint}{separator}{query}"))
}

/// The page that posts a message with the HTTP-POST binding. One script submits it once (with
/// the Content Security Policy nonce, when the request has one), and a button does for browsers
/// without JavaScript. The message is base64 of its XML, and every value is escaped.
pub(crate) fn post_form(
    endpoint: &str,
    kind: Kind,
    xml: &str,
    relay_state: Option<&str>,
    nonce: Option<&str>,
) -> String {
    let relay = relay_state.map_or_else(String::new, |relay_state| {
        format!(
            "<input type=\"hidden\" name=\"RelayState\" value=\"{}\">",
            escape_attribute(relay_state)
        )
    });
    let nonce = nonce.map_or_else(String::new, |nonce| {
        format!(" nonce=\"{}\"", escape_attribute(nonce))
    });
    format!(
        concat!(
            "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\">",
            "<meta name=\"robots\" content=\"noindex\"><title>Continue</title></head><body>",
            "<form method=\"post\" action=\"{action}\">",
            "<input type=\"hidden\" name=\"{name}\" value=\"{message}\">",
            "{relay}",
            "<noscript><button type=\"submit\">Continue</button></noscript>",
            "</form>",
            "<script{nonce}>document.forms[0].submit()</script>",
            "</body></html>\n"
        ),
        action = escape_attribute(endpoint),
        name = kind.parameter(),
        message = base64_encode(xml.as_bytes()),
        relay = relay,
        nonce = nonce,
    )
}

/// The query string signature of an HTTP-Redirect message.
#[derive(Debug, Clone)]
pub(crate) struct QuerySignature {
    pub(crate) algorithm: SignatureAlgorithm,
    pub(crate) signature: Vec<u8>,
    /// `SAMLRequest=...&RelayState=...&SigAlg=...` as it came, still encoded.
    pub(crate) signed: Vec<u8>,
}

impl QuerySignature {
    /// Whether one of the certificates made it.
    pub(crate) fn verify(&self, certificates: &[Certificate]) -> bool {
        certificates
            .iter()
            .any(|certificate| certificate.verify(self.algorithm, &self.signed, &self.signature))
    }
}

/// A message received with a binding.
#[derive(Debug, Clone)]
pub(crate) struct Received {
    pub(crate) kind: Kind,
    pub(crate) xml: String,
    pub(crate) relay_state: Option<String>,
    /// The query string signature, for the HTTP-Redirect binding.
    pub(crate) query_signature: Option<QuerySignature>,
    /// Whether it came with the HTTP-Redirect binding.
    pub(crate) redirect: bool,
}

/// Read an HTTP-Redirect message from the raw query string.
///
/// The signature is checked over the parameters exactly as they were sent, so the encoding the
/// identity provider chose (upper- or lower-case escapes, as ADFS sends) doesn't matter. A
/// query string with two of `SAMLRequest`, `SAMLResponse`, `RelayState`, `SigAlg` or
/// `Signature` is refused, and so is one with both a request and a response.
pub(crate) fn read_redirect(
    query: &str,
    allow_sha1: bool,
    max_bytes: usize,
) -> Result<Received, Invalid> {
    let invalid = |reason: &str| Invalid::new("invalid_binding", reason.to_owned());

    let mut message = None;
    let mut relay_state = None;
    let mut sig_alg = None;
    let mut signature = None;
    for field in query.split('&').filter(|field| !field.is_empty()) {
        let (raw_name, raw_value) = field.split_once('=').unwrap_or((field, ""));
        let name = percent_decode_str(&raw_name.replace('+', " "))
            .decode_utf8()
            .map_err(|_| invalid("the query string isn't UTF-8"))?
            .into_owned();
        let slot = match name.as_str() {
            "SAMLRequest" | "SAMLResponse" => &mut message,
            "RelayState" => &mut relay_state,
            "SigAlg" => &mut sig_alg,
            "Signature" => &mut signature,
            _ => continue,
        };
        if slot.is_some() {
            return Err(invalid(&format!("the query string has {name} twice")));
        }
        *slot = Some((name, raw_value));
    }

    let Some((name, raw_message)) = message else {
        return Err(invalid(
            "the query string has no SAMLRequest or SAMLResponse",
        ));
    };
    let kind = if name == "SAMLRequest" {
        Kind::Request
    } else {
        Kind::Response
    };
    // Base64 never holds spaces, so `+` there is a `+` that wasn't escaped.
    let decoded = percent_decode_str(raw_message).collect::<Vec<u8>>();
    let deflated = std::str::from_utf8(&decoded)
        .ok()
        .and_then(base64_decode)
        .ok_or_else(|| invalid("the message isn't base64"))?;
    let xml = inflate(&deflated, max_bytes).ok_or_else(|| {
        Invalid::new(
            "invalid_binding",
            format!(
                "the message isn't DEFLATE-compressed XML, or is larger than {} KiB",
                max_bytes / 1024
            ),
        )
    })?;

    let relay = relay_state
        .as_ref()
        .map(|(_, raw)| {
            percent_decode_str(&raw.replace('+', " "))
                .decode_utf8()
                .map(|value| value.into_owned())
                .map_err(|_| invalid("RelayState isn't UTF-8"))
        })
        .transpose()?;
    if relay
        .as_ref()
        .is_some_and(|relay| relay.len() > MAX_RELAY_STATE)
    {
        return Err(invalid("RelayState is longer than 8 KiB"));
    }

    let query_signature = match (sig_alg, signature) {
        (None, None) => None,
        (Some((_, raw_algorithm)), Some((_, raw_signature))) => {
            let spaced = raw_algorithm.replace('+', " ");
            let uri = percent_decode_str(&spaced)
                .decode_utf8()
                .map_err(|_| invalid("SigAlg isn't UTF-8"))?;
            let algorithm = SignatureAlgorithm::from_uri(&uri).ok_or_else(|| {
                Invalid::new(
                    "unsupported_algorithm",
                    format!("the query string signature algorithm `{uri}` isn't supported"),
                )
            })?;
            if algorithm.is_sha1() && !allow_sha1 {
                return Err(Invalid::new(
                    "sha1_refused",
                    "the message is signed with SHA-1, which isn't allowed",
                ));
            }
            let bytes = percent_decode_str(raw_signature).collect::<Vec<u8>>();
            let signature = std::str::from_utf8(&bytes)
                .ok()
                .and_then(base64_decode)
                .filter(|signature| !signature.is_empty())
                .ok_or_else(|| invalid("the Signature isn't base64"))?;

            let mut signed = format!("{name}={raw_message}");
            if let Some((_, raw)) = relay_state {
                signed.push_str("&RelayState=");
                signed.push_str(raw);
            }
            signed.push_str("&SigAlg=");
            signed.push_str(raw_algorithm);

            Some(QuerySignature {
                algorithm,
                signature,
                signed: signed.into_bytes(),
            })
        }
        _ => {
            return Err(invalid(
                "the query string has SigAlg or Signature without the other",
            ));
        }
    };

    Ok(Received {
        kind,
        xml,
        relay_state: relay,
        query_signature,
        redirect: true,
    })
}

/// Read an HTTP-POST message from the raw `application/x-www-form-urlencoded` body: exactly one
/// `SAMLRequest` or `SAMLResponse` of at most `max_bytes` once decoded, and at most one
/// `RelayState`.
pub(crate) fn read_post(body: &str, max_bytes: usize) -> Result<Received, Invalid> {
    let invalid = |reason: &str| Invalid::new("invalid_binding", reason.to_owned());

    let mut message = None;
    let mut relay_state = None;
    for field in body.split('&').filter(|field| !field.is_empty()) {
        let (raw_name, raw_value) = field.split_once('=').unwrap_or((field, ""));
        let name = percent_decode_str(&raw_name.replace('+', " "))
            .decode_utf8()
            .map_err(|_| invalid("the form isn't UTF-8"))?
            .into_owned();
        match name.as_str() {
            "SAMLRequest" | "SAMLResponse" => {
                if message.is_some() {
                    return Err(invalid("the form has more than one SAML message"));
                }
                message = Some((name, raw_value));
            }
            "RelayState" => {
                if relay_state.is_some() {
                    return Err(invalid("the form has RelayState twice"));
                }
                relay_state = Some(
                    percent_decode_str(&raw_value.replace('+', " "))
                        .decode_utf8()
                        .map_err(|_| invalid("RelayState isn't UTF-8"))?
                        .into_owned(),
                );
            }
            _ => {}
        }
    }

    let Some((name, raw_message)) = message else {
        return Err(invalid("the form has no SAMLRequest or SAMLResponse"));
    };
    let kind = if name == "SAMLRequest" {
        Kind::Request
    } else {
        Kind::Response
    };
    let decoded = percent_decode_str(raw_message).collect::<Vec<u8>>();
    let bytes = std::str::from_utf8(&decoded)
        .ok()
        .and_then(base64_decode)
        .ok_or_else(|| invalid("the message isn't base64"))?;
    if bytes.len() > max_bytes {
        return Err(Invalid::new(
            "xml",
            format!("the XML message is larger than {} KiB", max_bytes / 1024),
        ));
    }
    if relay_state
        .as_ref()
        .is_some_and(|relay_state| relay_state.len() > MAX_RELAY_STATE)
    {
        return Err(invalid("RelayState is longer than 8 KiB"));
    }
    let xml = String::from_utf8(bytes).map_err(|_| invalid("the message isn't UTF-8 XML"))?;

    Ok(Received {
        kind,
        xml,
        relay_state,
        query_signature: None,
        redirect: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_encoded_like_php() {
        assert_eq!(encode("a b+c/d=e&f-_.~"), "a+b%2Bc%2Fd%3De%26f-_.%7E");
    }

    #[test]
    fn redirect_messages_round_trip() {
        let url = redirect_url(
            "https://idp.example.com/sso?tenant=1",
            Kind::Request,
            "<samlp:AuthnRequest/>",
            Some("/dash board"),
            None,
            &[],
        )
        .unwrap();
        assert!(url.starts_with("https://idp.example.com/sso?tenant=1&SAMLRequest="));
        let query = url.split_once("?tenant=1&").unwrap().1;
        let received = read_redirect(query, false, 1024 * 1024).unwrap();
        assert_eq!(received.kind, Kind::Request);
        assert_eq!(received.xml, "<samlp:AuthnRequest/>");
        assert_eq!(received.relay_state.as_deref(), Some("/dash board"));
        assert!(received.query_signature.is_none());
    }

    #[test]
    fn duplicated_and_mixed_parameters_are_refused() {
        let message = encode(&deflate("<x/>"));
        assert!(
            read_redirect(
                &format!("SAMLRequest={message}&SAMLRequest={message}"),
                false,
                1024 * 1024
            )
            .is_err()
        );
        assert!(
            read_redirect(
                &format!("SAMLRequest={message}&SAMLResponse={message}"),
                false,
                1024 * 1024
            )
            .is_err()
        );
        assert!(
            read_redirect(
                &format!("SAMLRequest={message}&RelayState=a&RelayState=b"),
                false,
                1024 * 1024
            )
            .is_err()
        );
        assert!(
            read_redirect(
                &format!("SAMLRequest={message}&%53igAlg=x&SigAlg=y"),
                false,
                1024 * 1024
            )
            .is_err()
        );
        assert!(
            read_redirect(
                &format!("SAMLRequest={message}&Signature=abc"),
                false,
                1024 * 1024
            )
            .is_err()
        );
        assert!(read_redirect("RelayState=x", false, 1024 * 1024).is_err());
    }

    #[test]
    fn sha1_query_signatures_are_refused_unless_allowed() {
        let message = encode(&deflate("<x/>"));
        let query = format!(
            "SAMLRequest={message}&SigAlg={}&Signature=AAAA",
            encode(SignatureAlgorithm::RsaSha1.uri())
        );
        assert_eq!(
            read_redirect(&query, false, 1024 * 1024).unwrap_err().code,
            "sha1_refused"
        );
        let received = read_redirect(&query, true, 1024 * 1024).unwrap();
        let signature = received.query_signature.unwrap();
        assert_eq!(
            String::from_utf8(signature.signed).unwrap(),
            format!(
                "SAMLRequest={message}&SigAlg={}",
                encode(SignatureAlgorithm::RsaSha1.uri())
            )
        );
    }

    #[test]
    fn deflate_bombs_are_refused() {
        let big = "a".repeat(1024 * 1024 + 10);
        let message = encode(&deflate(&big));
        assert!(read_redirect(&format!("SAMLRequest={message}"), false, 1024 * 1024).is_err());
    }

    #[test]
    fn post_forms_escape_their_values() {
        let page = post_form(
            "https://idp/x?a=1&b=\"2\"",
            Kind::Response,
            "<x/>",
            Some("\"><script>"),
            None,
        );
        assert!(page.contains("action=\"https://idp/x?a=1&amp;b=&quot;2&quot;\""));
        assert!(page.contains("value=\"&quot;&gt;&lt;script&gt;\""));
        assert!(page.contains(&format!("value=\"{}\"", base64_encode(b"<x/>"))));
        // Submitted once, by one script.
        assert_eq!(page.matches("submit()").count(), 1);
        assert!(page.contains("<script>document.forms[0].submit()</script>"));
        assert!(!page.contains("onload"));

        let page = post_form("/acs", Kind::Request, "<x/>", None, Some("r4nd\"om"));
        assert!(page.contains("<script nonce=\"r4nd&quot;om\">"));
        assert!(page.contains("name=\"SAMLRequest\""));
        assert!(!page.contains("RelayState"));
    }

    #[test]
    fn post_messages_are_read() {
        let body = format!(
            "SAMLResponse={}&RelayState=%2Fhome+page",
            encode(&base64_encode(b"<samlp:Response/>"))
        );
        let received = read_post(&body, 1024 * 1024).unwrap();
        assert_eq!(received.kind, Kind::Response);
        assert_eq!(received.xml, "<samlp:Response/>");
        assert_eq!(received.relay_state.as_deref(), Some("/home page"));
        assert!(read_post("RelayState=x", 1024 * 1024).is_err());
    }
}
