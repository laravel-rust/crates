#![doc = include_str!("../README.md")]

mod advise;
mod command;
mod config;
mod error;
mod http;
mod kql;
mod provider;
mod record;
mod store;

pub use config::{Mode, ObserveConfig, Propagate};
pub use error::Error;
pub use provider::ObserveServiceProvider;
pub use record::trace::propagate;

/// Name who is using the application, for the request or job that is running.
///
/// The name can be anything that tells your users apart: an identifier, an email address.
/// Call it wherever the user is known, for example in a middleware after the session
/// starts:
///
/// ```
/// laravel_observe::identify(42);
/// laravel_observe::identify("taylor@example.com");
/// ```
///
/// Without it, the dashboard looks for the user under the keys `user.id`, `user_id`,
/// `auth.id` and `auth_id` of Laravel's context.
pub fn identify(user: impl std::fmt::Display) {
    tracing::debug!(target: "laravel_observe::identify", user = %user);
}

/// Time a piece of asynchronous work, and show it as a function of its own in the dashboard.
///
/// Laravel's spans say how long a request spent in the database or waiting for another
/// service. What your own code did with the rest of the time is one block until you name
/// its parts. Wrap a part in `measure` and it gets a row on the Slow functions page, with how
/// often it runs, how long it takes, how long it keeps a thread, and which routes and jobs
/// call it:
///
/// ```
/// # async fn build_report(_month: u32) -> Vec<u8> { Vec::new() }
/// # async fn example() {
/// let report = laravel_observe::measure("build_report", build_report(11)).await;
/// # let _ = report;
/// # }
/// ```
///
/// Use a fixed name: every different name is a function of its own. The place `measure` is
/// called from is recorded with it.
///
/// A function you already mark with `#[tracing::instrument]` is shown the same way, and
/// needs no `measure`.
#[track_caller]
pub fn measure<W: Future>(name: &'static str, work: W) -> impl Future<Output = W::Output> {
    tracing::Instrument::instrument(work, measured(name, std::panic::Location::caller()))
}

/// Time a piece of code that doesn't await anything, and show it as a function of its own in
/// the dashboard. See [`measure`].
///
/// ```
/// let total = laravel_observe::measure_sync("sum_totals", || (1..=100_u64).sum::<u64>());
///
/// assert_eq!(total, 5_050);
/// ```
///
/// The code runs right here, on the thread that calls it. When it takes long, the dashboard
/// says so: code that keeps a thread busy holds up every other request waiting for that
/// thread.
#[track_caller]
pub fn measure_sync<T>(name: &'static str, work: impl FnOnce() -> T) -> T {
    measured(name, std::panic::Location::caller()).in_scope(work)
}

fn measured(name: &'static str, at: &std::panic::Location<'_>) -> tracing::Span {
    tracing::info_span!(
        target: "laravel_observe::measure",
        "measure",
        name,
        code.location = %format_args!("{}:{}", at.file(), at.line()),
    )
}

/// Helpers for this package's own tests.
#[doc(hidden)]
pub mod testing {
    use std::sync::Arc;

    use tracing_subscriber::layer::SubscriberExt;

    use crate::store::Observe;

    /// What the access cookie holds for a visitor who signed in with `token`.
    #[must_use]
    pub fn access_cookie(token: &str) -> String {
        crate::http::gate::pass(token)
    }

    /// What keeps the recorder on the thread of a test. Dropping it takes the recorder away.
    #[derive(Debug)]
    #[must_use = "the recorder is taken away when this is dropped"]
    pub struct Recording {
        _installed: tracing::subscriber::DefaultGuard,
        /// A subscriber that wants nothing and is only there to be counted.
        ///
        /// While a process has a single subscriber, `tracing` asks whichever thread reaches
        /// a span or a log line first what that thread's subscriber wants, and remembers
        /// the answer for everyone. Tests run side by side, so a test without a subscriber
        /// could switch off what this test's recorder follows. With a second subscriber
        /// around, `tracing` asks them all.
        _counted: tracing::Dispatch,
    }

    /// Record what the application does on the current thread, until what this returns is
    /// dropped. Laravel installs no log layers in tests, so a test that wants to see what
    /// would be recorded installs the recorder itself.
    ///
    /// # Errors
    ///
    /// Fails when the package is disabled, so that there is no recorder.
    pub async fn record(app: &laravel::Application) -> laravel::Result<Recording> {
        let observe = app
            .scope(async || laravel::resolve::<Observe>().await)
            .await?;

        if !observe.config.records() {
            return Err(laravel::Error::msg(
                "this application only serves the dashboard (OBSERVE_MODE=dashboard), so it records nothing",
            ));
        }
        let level = &app.config().logging.level;
        let layer = crate::provider::layer(
            Arc::clone(&observe.recorder),
            tracing_subscriber::EnvFilter::new(level.as_str()),
            tracing_subscriber::EnvFilter::new(level.as_str()),
            false,
        );
        let installed =
            tracing::subscriber::set_default(tracing_subscriber::registry().with(layer));

        Ok(Recording {
            _installed: installed,
            _counted: tracing::Dispatch::new(tracing::subscriber::NoSubscriber::new()),
        })
    }

    /// Have the application's process count as a `server`, a `worker`, a `daemon` or a
    /// `command` from here on. Laravel knows a test as a command that runs once, which is
    /// no instance of its service: a test of what a server's process shows says so first.
    ///
    /// # Errors
    ///
    /// Fails when the package is disabled.
    pub async fn act_as(app: &laravel::Application, role: &'static str) -> laravel::Result<()> {
        let observe = app
            .scope(async || laravel::resolve::<Observe>().await)
            .await?;

        observe.act_as(role);

        Ok(())
    }
}
