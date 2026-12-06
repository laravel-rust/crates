//! Times, written the way Bugsnag reads them.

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

/// A time as `2026-12-06T02:41:07.123Z`.
pub(crate) fn iso(time: Timestamp) -> String {
    time.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// The minute a time falls in, as `2026-12-06T02:41:00Z`. Sessions are counted by the minute.
pub(crate) fn minute(time: Timestamp) -> String {
    time.strftime("%Y-%m-%dT%H:%M:00Z").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_in_utc_with_milliseconds() {
        let time = Timestamp::from_millisecond(1_796_500_000_123).unwrap();

        assert_eq!(iso(time), "2026-12-05T19:46:40.123Z");
        assert_eq!(minute(time), "2026-12-05T19:46:00Z");
    }
}
