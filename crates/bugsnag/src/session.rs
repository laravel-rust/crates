//! Counting sessions. Bugsnag works out an application's stability from how many sessions
//! there were and how many of them had an unhandled error.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long counts are gathered before they are sent.
pub(crate) const DELIVERY_INTERVAL: Duration = Duration::from_secs(30);

/// How many minutes of counts are kept while Bugsnag can't be reached.
const MINUTES_KEPT: usize = 50;

/// How many sessions started in each minute, until they are sent.
#[derive(Debug)]
pub(crate) struct SessionTracker {
    counts: Mutex<BTreeMap<String, u64>>,
    last_sent: Mutex<Instant>,
}

impl Default for SessionTracker {
    fn default() -> Self {
        Self {
            counts: Mutex::new(BTreeMap::new()),
            last_sent: Mutex::new(Instant::now()),
        }
    }
}

impl SessionTracker {
    /// Count sessions that started in a minute.
    pub(crate) fn count(&self, minute: String, sessions: u64) {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        *counts.entry(minute).or_default() += sessions;

        // The minutes are written so that they sort by time: the first is the oldest.
        while counts.len() > MINUTES_KEPT {
            counts.pop_first();
        }
    }

    /// Whether there are counts that have waited long enough.
    pub(crate) fn due(&self) -> bool {
        let waited = self
            .last_sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed();

        waited >= DELIVERY_INTERVAL && !self.is_empty()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    /// Take the counts to send them.
    pub(crate) fn take(&self) -> BTreeMap<String, u64> {
        *self
            .last_sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Instant::now();

        std::mem::take(&mut *self.counts.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Put counts back that couldn't be sent.
    pub(crate) fn put_back(&self, counts: BTreeMap<String, u64>) {
        for (minute, sessions) in counts {
            self.count(minute, sessions);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_are_counted_by_the_minute() {
        let tracker = SessionTracker::default();
        tracker.count("2026-12-05T19:46:00Z".to_owned(), 1);
        tracker.count("2026-12-05T19:46:00Z".to_owned(), 1);
        tracker.count("2026-12-05T19:47:00Z".to_owned(), 1);

        assert_eq!(
            tracker.take(),
            BTreeMap::from([
                ("2026-12-05T19:46:00Z".to_owned(), 2),
                ("2026-12-05T19:47:00Z".to_owned(), 1),
            ])
        );
        assert!(tracker.is_empty());
    }

    #[test]
    fn counts_that_couldnt_be_sent_are_put_back() {
        let tracker = SessionTracker::default();
        tracker.count("2026-12-05T19:46:00Z".to_owned(), 2);

        let taken = tracker.take();
        tracker.count("2026-12-05T19:46:00Z".to_owned(), 1);
        tracker.put_back(taken);

        assert_eq!(
            tracker.take(),
            BTreeMap::from([("2026-12-05T19:46:00Z".to_owned(), 3)])
        );
    }

    #[test]
    fn only_the_newest_minutes_are_kept() {
        let tracker = SessionTracker::default();
        for minute in 0..70 {
            tracker.count(format!("2026-12-05T19:{minute:02}:00Z"), 1);
        }

        let counts = tracker.take();
        assert_eq!(counts.len(), MINUTES_KEPT);
        assert_eq!(counts.keys().next().unwrap(), "2026-12-05T19:20:00Z");
    }

    #[test]
    fn counts_wait_before_they_are_due() {
        let tracker = SessionTracker::default();
        assert!(!tracker.due());

        tracker.count("2026-12-05T19:46:00Z".to_owned(), 1);
        assert!(!tracker.due());

        *tracker.last_sent.lock().unwrap() = Instant::now() - DELIVERY_INTERVAL;
        assert!(tracker.due());
    }
}
