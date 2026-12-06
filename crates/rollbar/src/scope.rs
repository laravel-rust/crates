//! What is known about the piece of work an item happened in: one request, one job, one
//! command.
//!
//! The logging layer makes a scope for every such piece of work and remembers which one each
//! thread is busy with. Where the layer isn't installed, the request middleware makes one for
//! the request instead.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Map, Value};

use crate::item::{Item, Person, RequestInfo, TelemetryEvent};

/// The most telemetry events a scope keeps. An item takes the newest
/// `telemetry_max_events` of them.
pub(crate) const TELEMETRY_LIMIT: usize = 100;

/// The kind of work a scope is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Kind {
    /// An HTTP request.
    Request,
    /// One attempt of a queued job.
    Job,
    /// A console command.
    Command,
    /// A scheduled task.
    ScheduledTask,
    /// A tick.
    Tick,
    /// Anything else.
    #[default]
    Other,
}

/// What a scope has gathered.
#[derive(Debug, Default)]
pub(crate) struct ScopeData {
    pub(crate) kind: Kind,
    /// The fields of the span the work runs in: a request's method and route, a job's name.
    pub(crate) fields: Map<String, Value>,
    pub(crate) telemetry: VecDeque<TelemetryEvent>,
    /// How many telemetry events were forgotten to make room, which tells where an event that
    /// was left earlier is now.
    pub(crate) forgotten: u64,
    pub(crate) request: Option<RequestInfo>,
    pub(crate) person: Option<Person>,
    pub(crate) custom: Map<String, Value>,
    pub(crate) context: Option<String>,
    /// How many items the work has reported, for `max_items`.
    pub(crate) reported: usize,
    /// Whether items wait for the request to end, to learn who made it.
    pub(crate) holding: bool,
    /// The items that wait.
    pub(crate) held: Vec<Item>,
}

/// One piece of work, and what is known about it.
#[derive(Debug, Default)]
pub(crate) struct Scope(Mutex<ScopeData>);

impl Scope {
    pub(crate) fn new(kind: Kind) -> Self {
        Self(Mutex::new(ScopeData {
            kind,
            ..ScopeData::default()
        }))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, ScopeData> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Add an event to the trail, forgetting the oldest one when there are too many.
    pub(crate) fn record(&self, event: TelemetryEvent) {
        self.place(event);
    }

    /// Add an event that isn't finished yet, and return its place for [`amend`].
    ///
    /// [`amend`]: Self::amend
    pub(crate) fn place(&self, event: TelemetryEvent) -> u64 {
        let mut data = self.lock();

        if data.telemetry.len() >= TELEMETRY_LIMIT {
            data.telemetry.pop_front();
            data.forgotten += 1;
        }
        data.telemetry.push_back(event);

        data.forgotten + data.telemetry.len() as u64 - 1
    }

    /// Change the event that was added at `place`, unless it has been forgotten since.
    pub(crate) fn amend(&self, place: u64, change: impl FnOnce(&mut TelemetryEvent)) {
        let mut data = self.lock();
        let index = place
            .checked_sub(data.forgotten)
            .and_then(|index| usize::try_from(index).ok());

        if let Some(event) = index.and_then(|index| data.telemetry.get_mut(index)) {
            change(event);
        }
    }

    /// Count an item against `max_items`. Returns `false` when the work has sent as many as
    /// it may.
    pub(crate) fn count_item(&self, max_items: usize) -> bool {
        let mut data = self.lock();

        if max_items > 0 && data.reported >= max_items {
            return false;
        }
        data.reported += 1;

        true
    }
}

/// A span the logging layer knows, and the scope it belongs to.
#[derive(Debug)]
pub(crate) struct Node {
    pub(crate) scope: Arc<Scope>,
}

thread_local! {
    /// The spans this thread is inside of, outermost first.
    static ENTERED: RefCell<Vec<(u64, Arc<Node>)>> = const { RefCell::new(Vec::new()) };
}

tokio::task_local! {
    /// The scope of the request this task is answering, set by the request middleware.
    static REQUEST: Arc<Scope>;
}

/// The thread has entered a span.
pub(crate) fn enter(id: u64, node: Arc<Node>) {
    let _ = ENTERED.try_with(|entered| entered.borrow_mut().push((id, node)));
}

/// The thread has left a span.
pub(crate) fn exit(id: u64) {
    let _ = ENTERED.try_with(|entered| {
        let mut entered = entered.borrow_mut();

        if let Some(position) = entered.iter().rposition(|(entered, _)| *entered == id) {
            entered.remove(position);
        }
    });
}

/// The scope of the work this thread is busy with.
pub(crate) fn current() -> Option<Arc<Scope>> {
    ENTERED
        .try_with(|entered| {
            entered
                .borrow()
                .last()
                .map(|(_, node)| Arc::clone(&node.scope))
        })
        .ok()
        .flatten()
        .or_else(of_request)
}

/// The scope the request middleware made or adopted for this task's request.
pub(crate) fn of_request() -> Option<Arc<Scope>> {
    REQUEST.try_with(Arc::clone).ok()
}

/// Run the rest of a request with its scope at hand.
pub(crate) async fn with_request<F: Future>(scope: Arc<Scope>, rest: F) -> F::Output {
    REQUEST.scope(scope, rest).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::TelemetryKind;
    use crate::level::Level;

    fn event(message: &str) -> TelemetryEvent {
        TelemetryEvent::new(TelemetryKind::Log, Level::Info, 0).with("message", message)
    }

    #[test]
    fn a_scope_forgets_its_oldest_events() {
        let scope = Scope::new(Kind::Request);

        for number in 0..TELEMETRY_LIMIT + 5 {
            scope.record(event(&format!("event {number}")));
        }

        let data = scope.lock();
        assert_eq!(data.telemetry.len(), TELEMETRY_LIMIT);
        assert_eq!(data.telemetry.front().unwrap().body["message"], "event 5");
    }

    #[test]
    fn an_event_is_amended_where_it_was_added() {
        let scope = Scope::new(Kind::Request);

        scope.record(event("first"));
        let place = scope.place(event("query"));
        scope.record(event("last"));

        scope.amend(place, |event| {
            event.body.insert("time".to_owned(), "1.0ms".into());
        });
        assert_eq!(scope.lock().telemetry[1].body["time"], "1.0ms");

        // It moves towards the front as older ones are forgotten, and is found all the same.
        for number in 0..TELEMETRY_LIMIT - 2 {
            scope.record(event(&format!("event {number}")));
        }
        scope.amend(place, |event| {
            event.body.insert("time".to_owned(), "2.0ms".into());
        });
        assert_eq!(scope.lock().telemetry[0].body["time"], "2.0ms");

        // Once it is forgotten itself, nothing else is changed in its place.
        scope.record(event("one more"));
        scope.amend(place, |event| {
            event.body.insert("time".to_owned(), "3.0ms".into());
        });
        assert!(
            scope
                .lock()
                .telemetry
                .iter()
                .all(|event| event.body.get("time") != Some(&"3.0ms".into()))
        );
    }

    #[test]
    fn a_scope_counts_its_items_up_to_the_limit() {
        let scope = Scope::new(Kind::Job);

        assert!(scope.count_item(2));
        assert!(scope.count_item(2));
        assert!(!scope.count_item(2));

        // No limit.
        assert!(scope.count_item(0));
    }

    #[test]
    fn the_thread_knows_the_spans_it_is_inside_of() {
        let request = Arc::new(Node {
            scope: Arc::new(Scope::new(Kind::Request)),
        });
        let inner = Arc::new(Node {
            scope: Arc::clone(&request.scope),
        });

        assert!(current().is_none());

        enter(1, Arc::clone(&request));
        enter(2, Arc::clone(&inner));
        assert!(Arc::ptr_eq(&current().unwrap(), &request.scope));

        // Leaving out of order still leaves the right span.
        exit(1);
        exit(2);
        exit(2);
        assert!(current().is_none());
    }
}
