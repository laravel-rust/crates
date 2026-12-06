//! Events that wait a moment, until it is known whether their error failed the work.
//!
//! The framework hands every reported error to its reporters the same way, whether a handler
//! reported it with `laravel::report` and carried on, or the handler failed with it. What
//! tells the two apart comes right after: the framework renders the error as the request's
//! response, or marks the job, command or task as failed. So an event is held until one of
//! those happens, or until the thread moves on to something else, which means neither did.

use std::cell::RefCell;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use laravel::context::Context;

use crate::client::Bugsnag;
use crate::event::{Event, RequestInfo, SeverityReason};
use crate::scope::{self, Scope};

/// An event on hold.
pub(crate) struct Pending {
    client: Bugsnag,
    event: Option<Event>,
    scope: Option<Arc<Scope>>,
    context: Option<Context>,
    signature: String,
    /// How many spans the thread was inside of when the event was made.
    depth: usize,
}

impl fmt::Debug for Pending {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Pending")
            .field("signature", &self.signature)
            .field("depth", &self.depth)
            .finish_non_exhaustive()
    }
}

impl Pending {
    pub(crate) fn new(
        client: Bugsnag,
        event: Event,
        scope: Option<Arc<Scope>>,
        signature: String,
    ) -> Self {
        Self {
            client,
            event: Some(event),
            scope,
            context: Context::current(),
            signature,
            depth: 0,
        }
    }

    /// Send the event on its way as it stands.
    pub(crate) fn finish(mut self) {
        if let Some(event) = self.event.take() {
            self.client
                .finalize(event, self.scope.as_ref(), self.context.take());
        }
    }

    /// The error did fail the work.
    fn failed_the_work(&mut self, reason: SeverityReason) {
        if let Some(event) = &mut self.event {
            event.mark_unhandled(reason);
        }
    }

    fn give_request(&mut self, request: impl FnOnce() -> RequestInfo) {
        if let Some(event) = &mut self.event
            && event.request.is_none()
            && self.client.config().callbacks
        {
            event.request = Some(request());
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        // An event that was never settled, because its request was cancelled or its thread
        // ended, is still sent.
        if let Some(event) = self.event.take() {
            let (client, scope, context) = (&self.client, self.scope.as_ref(), self.context.take());
            let _ = catch_unwind(AssertUnwindSafe(|| client.finalize(event, scope, context)));
        }
    }
}

thread_local! {
    /// The event this thread is holding.
    static HELD: RefCell<Option<Pending>> = const { RefCell::new(None) };
}

fn take_held() -> Option<Pending> {
    HELD.try_with(|held| held.borrow_mut().take())
        .ok()
        .flatten()
}

fn take_any() -> Option<Pending> {
    take_held().or_else(|| scope::of_request().and_then(|scope| scope.take_pending()))
}

/// Hold an event until it is known whether its error failed the work it happened in.
pub(crate) fn hold(mut pending: Pending) {
    let depth = scope::depth();

    let previous = if depth > 0 {
        // The logging layer says when this thread leaves the span the error was reported in.
        pending.depth = depth;

        HELD.try_with(|held| held.borrow_mut().replace(pending))
            .ok()
            .flatten()
    } else if let Some(scope) = scope::of_request() {
        // Without the layer, the request middleware settles the event when the request ends.
        scope.lock().pending.replace(pending)
    } else {
        Some(pending)
    };

    if let Some(previous) = previous {
        previous.finish();
    }
}

/// Send the events on hold on their way as they stand.
pub(crate) fn settle() {
    while let Some(pending) = take_any() {
        pending.finish();
    }
}

/// The thread left a span, and is now inside of `depth` spans. An event made deeper than that
/// has waited long enough: its error didn't fail anything.
pub(crate) fn left_span(depth: usize) {
    let done = HELD
        .try_with(|held| {
            let mut held = held.borrow_mut();

            if held.as_ref().is_some_and(|pending| pending.depth > depth) {
                held.take()
            } else {
                None
            }
        })
        .ok()
        .flatten();

    if let Some(pending) = done {
        pending.finish();
    }
}

/// The framework marked the work this thread is busy with as failed. The error just reported
/// is the one that failed it.
pub(crate) fn work_failed() {
    if let Some(mut pending) = take_held() {
        pending.failed_the_work(SeverityReason::unhandled_exception());
        pending.finish();
    }
}

/// The framework rendered an error as a request's response. When it is the error just
/// reported, that error failed the request.
pub(crate) fn rendered(signature: &str, request: impl FnOnce() -> RequestInfo) {
    if let Some(mut pending) = take_any() {
        if pending.signature == signature {
            pending.failed_the_work(SeverityReason::unhandled_in_request());
            pending.give_request(request);
        }
        pending.finish();
    }
}
