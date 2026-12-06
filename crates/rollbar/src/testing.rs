//! A fake for your application's own tests: items are kept instead of sent.

use std::sync::{Arc, Mutex, PoisonError};

use tracing::subscriber::{DefaultGuard, NoSubscriber};
use tracing::{Dispatch, Level};
use tracing_subscriber::Layer;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::SubscriberExt;

use crate::client::Rollbar;
use crate::delivery::Deploy;
use crate::item::Item;
use crate::layer::RollbarLayer;

/// What a faked client kept.
#[derive(Debug, Default)]
pub(crate) struct Recorder {
    items: Mutex<Vec<Item>>,
    deploys: Mutex<Vec<Deploy>>,
}

impl Recorder {
    pub(crate) fn record(&self, item: Item) {
        self.items
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(item);
    }

    pub(crate) fn deploy(&self, deploy: Deploy) {
        self.deploys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(deploy);
    }
}

/// Keeps the items your application reports instead of sending them, so a test can look at
/// them. [`fake`] makes one.
///
/// While it lives, nothing is sent to Rollbar, and the application reports whatever its access
/// token and `ROLLBAR_ENABLED` say. `ROLLBAR_LEVEL` still decides what is reported. Dropping it
/// puts things back.
///
/// A test's application doesn't install its logging, which is what follows requests, jobs and
/// commands for Rollbar. So the fake installs [`RollbarLayer`] for the test's thread, unless the
/// test has a `tracing` subscriber of its own. With it, items come with their telemetry and the
/// job or command they happened in, as they do in production.
#[derive(Debug)]
#[must_use = "the fake stops as soon as it is dropped"]
pub struct RollbarFake {
    client: Rollbar,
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

impl RollbarFake {
    /// Every item reported so far, oldest first, as it would have been sent: after your
    /// callbacks, with secrets scrubbed.
    #[must_use]
    pub fn items(&self) -> Vec<Item> {
        // The items of messages logged a moment ago may still wait to be finished.
        crate::client::settle();

        self.recorder
            .items
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The deploy notifications that were asked for.
    #[must_use]
    pub fn deploys(&self) -> Vec<Deploy> {
        self.recorder
            .deploys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Assert that an item was reported for which `matches` returns `true`.
    ///
    /// # Panics
    ///
    /// Panics when no such item was reported.
    #[track_caller]
    pub fn assert_reported(&self, matches: impl Fn(&Item) -> bool) -> &Self {
        let items = self.items();

        assert!(
            items.iter().any(matches),
            "no item that matches was reported to Rollbar. Reported: {}",
            summary(&items)
        );
        self
    }

    /// Assert that no item was reported for which `matches` returns `true`.
    ///
    /// # Panics
    ///
    /// Panics when such an item was reported.
    #[track_caller]
    pub fn assert_not_reported(&self, matches: impl Fn(&Item) -> bool) -> &Self {
        let items = self.items();

        assert!(
            !items.iter().any(matches),
            "an item that matches was reported to Rollbar. Reported: {}",
            summary(&items)
        );
        self
    }

    /// Assert how many items were reported.
    ///
    /// # Panics
    ///
    /// Panics when a different number of items was reported.
    #[track_caller]
    pub fn assert_reported_count(&self, count: usize) -> &Self {
        let items = self.items();

        assert!(
            items.len() == count,
            "expected {count} items to be reported to Rollbar, and {} were. Reported: {}",
            items.len(),
            summary(&items)
        );
        self
    }

    /// Assert that nothing was reported.
    ///
    /// # Panics
    ///
    /// Panics when an item was reported.
    #[track_caller]
    pub fn assert_nothing_reported(&self) -> &Self {
        self.assert_reported_count(0)
    }
}

impl Drop for RollbarFake {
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

fn summary(items: &[Item]) -> String {
    if items.is_empty() {
        return "nothing".to_owned();
    }

    items
        .iter()
        .map(|item| match item.class() {
            Some(class) => format!("[{}] {class}: {}", item.level, item.message()),
            None => format!("[{}] {}", item.level, item.message()),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

impl Rollbar {
    /// Keep the items this client reports instead of sending them, until the fake is dropped.
    pub fn fake(&self) -> RollbarFake {
        let recorder = Arc::new(Recorder::default());
        *self.0.fake.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&recorder));

        let config = self.config();
        let logged = config.level.map_or(Level::INFO, |level| {
            std::cmp::max(level.as_log(), Level::INFO)
        });

        RollbarFake {
            client: self.clone(),
            recorder,
            _following: follow_the_application(
                logged,
                config.telemetry && config.telemetry_queries,
            ),
        }
    }
}

/// Install the layer for this thread, when nothing else is installed: what the application logs
/// at `info` and above, or from the level it reports at, the spans that say what it is doing,
/// and its queries when they are wanted.
fn follow_the_application(logged: Level, queries: bool) -> Following {
    let unset = tracing::dispatcher::get_default(|dispatch| dispatch.is::<NoSubscriber>());
    let counted = Dispatch::new(NoSubscriber::default());

    let installed = unset.then(|| {
        let wanted = filter_fn(move |metadata| {
            if metadata.is_span() {
                *metadata.level() <= Level::INFO || (queries && metadata.target() == "laravel::db")
            } else {
                *metadata.level() <= logged
            }
        });

        tracing::subscriber::set_default(
            tracing_subscriber::registry().with(RollbarLayer::new().with_filter(wanted)),
        )
    });

    // What other threads reached in the meantime is asked again, now of every subscriber.
    tracing::callsite::rebuild_interest_cache();

    Following {
        _installed: installed,
        _counted: counted,
    }
}

/// Keep the items your application reports instead of sending them, so a test can look at them.
///
/// ```no_run
/// use laravel::testing::prelude::*;
///
/// # fn create() -> Application { unimplemented!() }
/// #[laravel::test(app = create)]
/// async fn a_failed_checkout_is_reported(app: Application) {
///     let rollbar = laravel_rollbar::fake();
///
///     app.post("/checkout").await.assert_server_error();
///
///     rollbar.assert_reported(|item| item.context.as_deref() == Some("POST /checkout"));
/// }
/// ```
///
/// # Panics
///
/// Panics when [`RollbarServiceProvider`](crate::RollbarServiceProvider) isn't registered in
/// the application the test runs in.
#[track_caller]
pub fn fake() -> RollbarFake {
    Rollbar::current()
        .expect("`laravel_rollbar::fake()` needs `RollbarServiceProvider` in the application's `with_providers`")
        .fake()
}
