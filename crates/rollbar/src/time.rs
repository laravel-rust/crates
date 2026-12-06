//! Times, as Rollbar reads them.

use laravel::context::Context;
use laravel::time::Timestamp;

/// The application's time: the real time, or the time a test has travelled to.
pub(crate) fn now() -> Timestamp {
    if Context::current().is_some() {
        laravel::now().timestamp()
    } else {
        Timestamp::now()
    }
}

/// Seconds since the Unix epoch, as an item's `timestamp`.
pub(crate) fn seconds() -> i64 {
    now().as_second()
}

/// Milliseconds since the Unix epoch, as a telemetry event's `timestamp_ms`.
pub(crate) fn milliseconds() -> i64 {
    now().as_millisecond()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outside_an_application_the_clock_is_the_real_one() {
        let before = Timestamp::now().as_millisecond();
        let now = milliseconds();

        assert!(now >= before);
        assert!(seconds() >= before / 1000);
    }
}
