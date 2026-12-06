//! A fake for your application's own tests: events are kept instead of sent.

use std::sync::{Arc, Mutex, PoisonError};

use tracing::subscriber::{DefaultGuard, NoSubscriber};
use tracing::{Dispatch, Level};
use tracing_subscriber::Layer;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::SubscriberExt;

use crate::client::{Bugsnag, BuildInfo};
use crate::event::Event;
use crate::layer::BugsnagLayer;
use crate::pending;

/// What a faked client kept.
#[derive(Debug, Default)]
pub(crate) struct Recorder {
    events: Mutex<Vec<Event>>,
    sessions: Mutex<u32>,
    builds: Mutex<Vec<BuildInfo>>,
}

impl Recorder {
    pub(crate) fn record(&self, event: Event) {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }

    pub(crate) fn session_started(&self) {
        *self.sessions.lock().unwrap_or_else(PoisonError::into_inner) += 1;
    }

    pub(crate) fn build(&self, build: BuildInfo) {
        self.builds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(build);
    }
}

/// Keeps the events your application reports instead of sending them, so a test can look at
/// them. [`fake`] makes one.
///
/// While it lives, nothing is sent to Bugsnag, and the application reports whatever its API
/// key and its release stage: tests run in the `testing` stage, which an application that
/// names its reporting stages leaves out. Dropping it puts things back.
///
/// A test's application doesn't install its logging, which is what follows requests, jobs and
/// commands for Bugsnag. So the fake installs [`BugsnagLayer`] for the test's thread, unless
/// the test has a `tracing` subscriber of its own. With it, events come with their
/// breadcrumbs, and failed commands, jobs and tasks are told from errors that were only
/// reported, as they are in production.
#[derive(Debug)]
#[must_use = "the fake stops as soon as it is dropped"]
pub struct BugsnagFake {
    client: Bugsnag,
    recorder: Arc<Recorder>,
    _following: Following,
}

/// What follows the application for a fake.
#[derive(Debug)]
struct Following {
    /// The layer as this thread's subscriber, unless the test has its own.
    _installed: Option<DefaultGuard>,
    /// A subscriber that wants nothing and only exists to be counted.
    ///
    /// While a process has a single subscriber, `tracing` asks whichever thread reaches a log
    /// line or a span first what that thread's subscriber wants, and remembers the answer for
    /// everyone. Tests run side by side, so a test without a subscriber could switch off what
    /// this test's layer follows. With a second subscriber around, `tracing` asks them all.
    _counted: Dispatch,
}

impl BugsnagFake {
    /// Every event reported so far, oldest first, as it would have been sent: after your
    /// callbacks, with secrets replaced.
    #[must_use]
    pub fn events(&self) -> Vec<Event> {
        // An error that was reported a moment ago may still be waiting to learn whether it
        // failed the request. A test has seen the response by now, so it has waited enough.
        pending::settle();

        self.recorder
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// How many sessions were started.
    #[must_use]
    pub fn sessions_started(&self) -> u32 {
        *self
            .recorder
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The build notifications that were asked for.
    #[must_use]
    pub fn builds(&self) -> Vec<BuildInfo> {
        self.recorder
            .builds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Assert that an event was reported for which `matches` returns `true`.
    ///
    /// # Panics
    ///
    /// Panics when no such event was reported.
    #[track_caller]
    pub fn assert_notified(&self, matches: impl Fn(&Event) -> bool) -> &Self {
        let events = self.events();

        assert!(
            events.iter().any(matches),
            "no event that matches was reported to Bugsnag. Reported: {}",
            summary(&events)
        );
        self
    }

    /// Assert that no event was reported for which `matches` returns `true`.
    ///
    /// # Panics
    ///
    /// Panics when such an event was reported.
    #[track_caller]
    pub fn assert_not_notified(&self, matches: impl Fn(&Event) -> bool) -> &Self {
        let events = self.events();

        assert!(
            !events.iter().any(matches),
            "an event that matches was reported to Bugsnag. Reported: {}",
            summary(&events)
        );
        self
    }

    /// Assert how many events were reported.
    ///
    /// # Panics
    ///
    /// Panics when a different number of events was reported.
    #[track_caller]
    pub fn assert_notified_count(&self, count: usize) -> &Self {
        let events = self.events();

        assert!(
            events.len() == count,
            "expected {count} events to be reported to Bugsnag, and {} were. Reported: {}",
            events.len(),
            summary(&events)
        );
        self
    }

    /// Assert that nothing was reported.
    ///
    /// # Panics
    ///
    /// Panics when an event was reported.
    #[track_caller]
    pub fn assert_nothing_notified(&self) -> &Self {
        self.assert_notified_count(0)
    }
}

impl Drop for BugsnagFake {
    fn drop(&mut self) {
        let mut fake = self
            .client
            .0
            .fake
            .lock()
            .unwrap_or_else(PoisonError::into_inner);

        if fake
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &self.recorder))
        {
            *fake = None;
        }
    }
}

fn summary(events: &[Event]) -> String {
    if events.is_empty() {
        return "nothing".to_owned();
    }

    events
        .iter()
        .map(|event| {
            format!(
                "{}: {} ({})",
                event.error_class(),
                event.message(),
                if event.unhandled {
                    "unhandled"
                } else {
                    "handled"
                }
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

impl Bugsnag {
    /// Keep the events this client reports instead of sending them, until the fake is
    /// dropped.
    pub fn fake(&self) -> BugsnagFake {
        let recorder = Arc::new(Recorder::default());
        *self.0.fake.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&recorder));

        BugsnagFake {
            client: self.clone(),
            recorder,
            _following: follow_the_application(self.config().query),
        }
    }
}

/// Install the layer for this thread, when nothing else is installed: what the application
/// logs at `info` and above, the spans that say what it is doing, and its queries when they
/// are wanted.
fn follow_the_application(queries: bool) -> Following {
    let unset = tracing::dispatcher::get_default(|dispatch| dispatch.is::<NoSubscriber>());
    let counted = Dispatch::new(NoSubscriber::default());

    let installed = unset.then(|| {
        let wanted = filter_fn(move |metadata| {
            *metadata.level() <= Level::INFO
                || (queries && metadata.is_span() && metadata.target() == "laravel::db")
        });

        tracing::subscriber::set_default(
            tracing_subscriber::registry().with(BugsnagLayer::new().with_filter(wanted)),
        )
    });

    // What other threads reached in the meantime is asked again, now of every subscriber.
    tracing::callsite::rebuild_interest_cache();

    Following {
        _installed: installed,
        _counted: counted,
    }
}

/// Keep the events your application reports instead of sending them, so a test can look at
/// them.
///
/// ```no_run
/// use laravel::testing::prelude::*;
///
/// # fn create() -> Application { unimplemented!() }
/// #[laravel::test(app = create)]
/// async fn a_failed_checkout_is_reported(app: Application) {
///     let bugsnag = laravel_bugsnag::fake();
///
///     app.post("/checkout").await.assert_server_error();
///
///     bugsnag.assert_notified(|event| event.unhandled && event.context.as_deref() == Some("POST /checkout"));
/// }
/// ```
///
/// # Panics
///
/// Panics when [`BugsnagServiceProvider`](crate::BugsnagServiceProvider) isn't registered in
/// the application the test runs in.
#[track_caller]
pub fn fake() -> BugsnagFake {
    Bugsnag::current()
        .expect("`laravel_bugsnag::fake()` needs `BugsnagServiceProvider` in the application's `with_providers`")
        .fake()
}
