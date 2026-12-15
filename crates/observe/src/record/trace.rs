//! A trace across services: what goes along with a request to another service, what is read
//! from a request that arrives, and which traces are kept whole.
//!
//! The wire format is the W3C's trace context, so that a service traced by something else
//! joins the same trace:
//!
//! - `traceparent: 00-{trace}-{span}-{flags}` carries the trace.
//! - `tracestate: observe={uid}` says which execution made the call, in Observe's own
//!   member. Another service that records with Observe puts its request under that
//!   execution. Members of other tracers are passed on as they came.
//!
//! Only identifiers travel. Nothing about the application does.

use laravel::http::client::PendingRequest;
use laravel::http::{Next, Request, Response, middleware};

use super::ids;
use super::layer::{CONTINUE_TARGET, TIE_TARGET, TRACE_KEY, carried};
use crate::ObserveConfig;

/// The hidden context value that keeps what other tracers wrote into `tracestate`, to pass
/// it on with the requests this execution makes.
pub(crate) const TRACESTATE_KEY: &str = "observe.tracestate";

/// The name of Observe's member of `tracestate`.
const MEMBER: &str = "observe";

/// No more of other tracers' members than this is passed on: the standard asks for at
/// least 512 characters, and allows 32 members.
const OTHERS_MOST: usize = 512;
const MEMBERS_MOST: usize = 32;

/// What a request that arrives says about the trace it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Incoming {
    /// The trace, as 32 lowercase hexadecimal characters.
    pub(crate) trace: String,
    /// The execution that made the call, when it was recorded by Observe.
    pub(crate) parent: Option<String>,
    /// What other tracers wrote into `tracestate`.
    pub(crate) others: Option<String>,
}

fn is_hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn is_uid(text: &str) -> bool {
    text.len() == 26 && text.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// Read `traceparent` and `tracestate`. A `traceparent` that isn't what the standard says
/// is no trace at all, whatever `tracestate` holds.
pub(crate) fn read(traceparent: &str, tracestate: Option<&str>) -> Option<Incoming> {
    let mut parts = traceparent.trim().split('-');
    let (version, trace, span, flags) =
        (parts.next()?, parts.next()?, parts.next()?, parts.next()?);

    // Version `ff` is forbidden. Version `00` has exactly four parts; a later version may
    // add more after them.
    if !is_hex(version, 2) || version.eq_ignore_ascii_case("ff") {
        return None;
    }

    if version == "00" && parts.next().is_some() {
        return None;
    }

    if !is_hex(trace, 32) || !is_hex(span, 16) || !is_hex(flags, 2) {
        return None;
    }

    if trace.bytes().all(|byte| byte == b'0') || span.bytes().all(|byte| byte == b'0') {
        return None;
    }

    let mut parent = None;
    let mut others: Vec<&str> = Vec::new();

    for member in tracestate
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|member| !member.is_empty())
    {
        match member.split_once('=') {
            Some((MEMBER, uid)) => {
                if parent.is_none() && is_uid(uid) {
                    parent = Some(uid.to_owned());
                }
            }
            // A member is a key and a value. Anything else is left behind.
            Some((key, _)) if !key.is_empty() => others.push(member),
            _ => {}
        }
    }

    let mut kept = String::new();

    for member in others.into_iter().take(MEMBERS_MOST - 1) {
        if kept.len() + member.len() + 1 > OTHERS_MOST {
            break;
        }

        if !kept.is_empty() {
            kept.push(',');
        }

        kept.push_str(member);
    }

    Some(Incoming {
        trace: trace.to_ascii_lowercase(),
        parent,
        others: (!kept.is_empty()).then_some(kept),
    })
}

/// The span identifier an execution is known by on the wire: 16 hexadecimal characters,
/// the same every time for the same execution, and never all zeros.
fn span_id(uid: &str) -> String {
    let hash = ids::hash(&["span", uid]);
    let span = &hash[16..];

    if span.bytes().all(|byte| byte == b'0') {
        "0000000000000001".to_owned()
    } else {
        span.to_owned()
    }
}

/// The `traceparent` an execution sends with a request it makes.
pub(crate) fn traceparent(trace: &str, uid: &str, kept: bool) -> String {
    format!(
        "00-{trace}-{}-{}",
        span_id(uid),
        if kept { "01" } else { "00" }
    )
}

/// The `tracestate` an execution sends: its own member first, as the standard asks of
/// whoever changes the header, then what other tracers wrote.
pub(crate) fn tracestate(uid: &str, others: Option<&str>) -> String {
    let own = format!("{MEMBER}={uid}");
    let others: Vec<&str> = others
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|member| {
            !member.is_empty()
                && member
                    .split_once('=')
                    .is_some_and(|(key, _)| !key.is_empty() && key != MEMBER)
        })
        .take(MEMBERS_MOST - 1)
        .collect();

    if others.is_empty() {
        own
    } else {
        format!("{own},{}", others.join(","))
    }
}

/// Whether a trace is one of the share that is kept whole.
///
/// The answer comes from the trace's identifier alone, so every service that records with
/// the same share keeps the same traces: a request, the jobs it dispatched and the requests
/// it made to other services are kept together or not at all. The standard asks tracers to
/// make the last seven bytes of an identifier random, and those are what is read.
pub(crate) fn kept(trace: &str, rate: f64) -> bool {
    if rate >= 1.0 {
        return true;
    }

    if rate <= 0.0 {
        return false;
    }

    let Some(tail) = trace
        .len()
        .checked_sub(14)
        .and_then(|from| trace.get(from..))
        .and_then(|tail| u64::from_str_radix(tail, 16).ok())
    else {
        return true;
    };

    // The share as a whole number of the 2^56 identifiers there are. Multiplying by a
    // power of two changes nothing but the exponent, so the bound is exact.
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let bound = (rate * (1_u64 << 56) as f64) as u64;

    tail < bound
}

/// Send the trace of what is running along with a request to another service.
///
/// Laravel's HTTP client calls this for every request it makes, once the package is
/// installed: the request gets a `traceparent` header that names the trace, and a
/// `tracestate` header that names the request, job, command or task that made the call. A
/// service that records with Observe too puts its request on the same trace, under that
/// execution. Only identifiers are sent.
///
/// Your application's `Client` gets this on its own, unless you register a `Client` of your
/// own with `app.instance(..)`, or build one where you need it. Then add it yourself:
///
/// ```
/// use laravel::http::client::Client;
///
/// let client = Client::new()
///     .user_agent("Acme/1.0")
///     .before_sending(laravel_observe::propagate);
/// # let _ = client;
/// ```
///
/// A request that already has a `traceparent` header is left as it is. Outside a request,
/// job, command or task there is no trace, and nothing is added. `OBSERVE_PROPAGATE=false`
/// switches it off.
pub fn propagate(request: PendingRequest) -> PendingRequest {
    if laravel::context::Context::current().is_none() {
        return request;
    }

    let rate = {
        let config = laravel::config();

        match config.get::<ObserveConfig>() {
            Some(config) if config.enabled && config.records() && config.propagate.sends() => {
                config.sample_rate
            }
            _ => return request,
        }
    };

    // Another tracer's header, or the application's own: theirs to decide.
    if request.header_value("traceparent").is_some() {
        return request;
    }

    // The context says which execution is running once something was seen inside it. A
    // job whose first act is this request has shown nothing yet: this is something.
    tracing::debug!(target: TIE_TARGET, "An outgoing request takes its trace along");

    let Some((trace, uid)) = laravel::context::get_hidden::<String>(TRACE_KEY)
        .as_deref()
        .and_then(carried)
    else {
        return request;
    };

    let others = request
        .header_value("tracestate")
        .map(str::to_owned)
        .or_else(|| laravel::context::get_hidden::<String>(TRACESTATE_KEY));

    request
        .header("traceparent", traceparent(&trace, &uid, kept(&trace, rate)))
        .header("tracestate", tracestate(&uid, others.as_deref()))
}

/// Puts a request that arrives with a trace on that trace. It runs before everything else
/// of the request, inside the request's span and context, and tells the recorder with a
/// line of its own.
#[middleware]
pub(crate) async fn continue_trace(request: Request, next: Next) -> Response {
    let incoming = request
        .header("traceparent")
        .and_then(|traceparent| read(traceparent, request.header("tracestate")));

    if let Some(incoming) = incoming {
        if let Some(others) = &incoming.others {
            laravel::context::add_hidden(TRACESTATE_KEY, others);
        }

        tracing::debug!(
            target: CONTINUE_TARGET,
            trace = %incoming.trace,
            parent = incoming.parent.as_deref().unwrap_or_default(),
            "Trace continued"
        );
    }

    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACE: &str = "4bf92f3577b34da6a3ce929d0e0e4736";
    const UID: &str = "01JEXAMPLE0000000000000000";

    #[test]
    fn a_traceparent_is_read_as_the_standard_writes_it() {
        let incoming = read(&format!("00-{TRACE}-00f067aa0ba902b7-01"), None).expect("a trace");
        assert_eq!(incoming.trace, TRACE);
        assert_eq!(incoming.parent, None);
        assert_eq!(incoming.others, None);

        // Uppercase is read, and written down in lowercase.
        let upper = format!("00-{}-00F067AA0BA902B7-00", TRACE.to_uppercase());
        assert_eq!(read(&upper, None).expect("a trace").trace, TRACE);

        // A later version may say more after the flags.
        assert!(
            read(
                &format!("01-{TRACE}-00f067aa0ba902b7-01-what-comes-later"),
                None
            )
            .is_some()
        );

        for wrong in [
            String::new(),
            "00".to_owned(),
            format!("00-{TRACE}-00f067aa0ba902b7"),
            format!("00-{TRACE}-00f067aa0ba902b7-01-more"),
            format!("ff-{TRACE}-00f067aa0ba902b7-01"),
            format!("0-{TRACE}-00f067aa0ba902b7-01"),
            format!("00-{}-00f067aa0ba902b7-01", &TRACE[1..]),
            format!("00-{}-00f067aa0ba902b7-01", "0".repeat(32)),
            format!("00-{TRACE}-{}-01", "0".repeat(16)),
            format!("00-{TRACE}-00f067aa0ba902b7-1"),
            format!("00-{}-00f067aa0ba902b7-01", "g".repeat(32)),
            format!("00-{TRACE}-00f067aa0ba902b7-zz"),
        ] {
            assert_eq!(read(&wrong, Some("observe=x")), None, "{wrong}");
        }
    }

    #[test]
    fn tracestate_names_the_execution_that_called_and_keeps_what_others_wrote() {
        let traceparent = format!("00-{TRACE}-00f067aa0ba902b7-01");
        let read = |tracestate: &str| read(&traceparent, Some(tracestate)).expect("a trace");

        let incoming = read(&format!("observe={UID}"));
        assert_eq!(incoming.parent.as_deref(), Some(UID));
        assert_eq!(incoming.others, None);

        let incoming = read(&format!(
            "rojo=00f067aa0ba902b7, observe={UID} ,congo=t61rcWkgMzE"
        ));
        assert_eq!(incoming.parent.as_deref(), Some(UID));
        assert_eq!(
            incoming.others.as_deref(),
            Some("rojo=00f067aa0ba902b7,congo=t61rcWkgMzE")
        );

        // A member of ours that names no execution is dropped, and the trace still stands.
        for odd in [
            "observe=",
            "observe=short",
            "observe=01JEXAMPLE000000000000000!",
            "observe",
        ] {
            let incoming = read(odd);
            assert_eq!((incoming.parent, incoming.others), (None, None), "{odd}");
        }

        // What is passed on has an end.
        let many: Vec<String> = (0..60)
            .map(|index| format!("vendor{index}={}", "v".repeat(20)))
            .collect();
        let others = read(&many.join(",")).others.expect("some are kept");
        assert!(others.len() <= OTHERS_MOST);
        assert!(others.split(',').count() < MEMBERS_MOST);
        assert!(others.starts_with("vendor0="));
    }

    #[test]
    fn what_is_sent_can_be_read_again() {
        let sent = traceparent(TRACE, UID, true);
        assert_eq!(sent.len(), 55);
        assert!(sent.starts_with(&format!("00-{TRACE}-")) && sent.ends_with("-01"));
        assert!(traceparent(TRACE, UID, false).ends_with("-00"));
        // The same execution is the same span every time, and another one is another.
        assert_eq!(sent, traceparent(TRACE, UID, true));
        assert_ne!(sent, traceparent(TRACE, "01JEXAMPLE0000000000000001", true));

        let state = tracestate(
            UID,
            Some("rojo=1, observe=01JOLDER00000000000000000A,congo=2,,broken"),
        );
        assert_eq!(state, format!("observe={UID},rojo=1,congo=2"));
        assert_eq!(tracestate(UID, None), format!("observe={UID}"));

        let incoming = read(&sent, Some(&state)).expect("a trace");
        assert_eq!(incoming.trace, TRACE);
        assert_eq!(incoming.parent.as_deref(), Some(UID));
        assert_eq!(incoming.others.as_deref(), Some("rojo=1,congo=2"));
    }

    #[test]
    fn a_share_of_traces_is_kept_and_everyone_agrees_which() {
        let trace = |tail: u64| format!("{}{tail:014x}", "ab".repeat(9));

        assert!(kept(&trace(0), 0.25));
        assert!(kept(&trace((1 << 54) - 1), 0.25));
        assert!(!kept(&trace(1 << 54), 0.25));
        assert!(!kept(&trace((1 << 56) - 1), 0.999));
        assert!(kept(&trace((1 << 56) - 1), 1.0));
        assert!(!kept(&trace(0), 0.0));

        // What a smaller share keeps, a larger share keeps too.
        for tail in (0..1_000).map(|index| index * ((1 << 56) / 1_000)) {
            if kept(&trace(tail), 0.1) {
                assert!(kept(&trace(tail), 0.5));
            }
        }

        // Identifiers as they are made here fall on both sides, in about the share asked for.
        let share = (0..4_000).filter(|_| kept(&ids::trace_id(), 0.25)).count();
        assert!((800..1_200).contains(&share), "{share} of 4000");

        // Whatever can't be read is kept: better one too many than a trace with a hole.
        assert!(kept("short", 0.01));
    }
}
