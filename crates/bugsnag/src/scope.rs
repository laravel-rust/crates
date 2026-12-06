//! What is known about the piece of work an error happened in: one request, one job, one
//! command.
//!
//! The logging layer makes a scope for every such piece of work and remembers which one each
//! thread is busy with. Where the layer isn't installed, as in tests, the request middleware
//! makes one for the request instead.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Map, Value};

use crate::breadcrumb::Breadcrumb;
use crate::event::{FeatureFlag, RequestInfo, Session, SessionEvents, User};
use crate::pending::Pending;

/// The most breadcrumbs a scope keeps. An event takes the newest `max_breadcrumbs` of them.
pub(crate) const BREADCRUMB_LIMIT: usize = 100;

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
    pub(crate) breadcrumbs: VecDeque<Breadcrumb>,
    /// How many breadcrumbs were forgotten to make room, which tells where a breadcrumb that
    /// was left earlier is now.
    pub(crate) forgotten: u64,
    pub(crate) request: Option<RequestInfo>,
    pub(crate) user: Option<User>,
    pub(crate) metadata: Map<String, Value>,
    pub(crate) context: Option<String>,
    pub(crate) feature_flags: Vec<FeatureFlag>,
    pub(crate) session: Option<Session>,
    /// The error the framework said the work failed with, before it reported that error.
    pub(crate) failure: Option<String>,
    /// An event that is held until it is known whether its error failed the work.
    pub(crate) pending: Option<Pending>,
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

    /// Leave a breadcrumb, forgetting the oldest one when there are too many.
    pub(crate) fn leave(&self, breadcrumb: Breadcrumb) {
        self.place(breadcrumb);
    }

    /// Leave a breadcrumb that isn't finished yet, and return its place for [`amend`].
    ///
    /// [`amend`]: Self::amend
    pub(crate) fn place(&self, breadcrumb: Breadcrumb) -> u64 {
        let mut data = self.lock();

        if data.breadcrumbs.len() >= BREADCRUMB_LIMIT {
            data.breadcrumbs.pop_front();
            data.forgotten += 1;
        }
        data.breadcrumbs.push_back(breadcrumb);

        data.forgotten + data.breadcrumbs.len() as u64 - 1
    }

    /// Change the breadcrumb that was left at `place`, unless it has been forgotten since.
    pub(crate) fn amend(&self, place: u64, change: impl FnOnce(&mut Breadcrumb)) {
        let mut data = self.lock();
        let index = place
            .checked_sub(data.forgotten)
            .and_then(|index| usize::try_from(index).ok());

        if let Some(breadcrumb) = index.and_then(|index| data.breadcrumbs.get_mut(index)) {
            change(breadcrumb);
        }
    }

    /// Count one event against the scope's session, and return the session as it then stands.
    pub(crate) fn count_event(&self, unhandled: bool) -> Option<Session> {
        let mut data = self.lock();
        let session = data.session.as_mut()?;

        if unhandled {
            session.events.unhandled += 1;
        } else {
            session.events.handled += 1;
        }

        Some(session.clone())
    }

    /// Start the scope's session, unless it has one.
    pub(crate) fn start_session(&self, id: String, started_at: String) -> bool {
        let mut data = self.lock();

        if data.session.is_some() {
            return false;
        }
        data.session = Some(Session {
            id,
            started_at,
            events: SessionEvents::default(),
        });

        true
    }

    /// Take the event the scope is holding, if it holds one.
    pub(crate) fn take_pending(&self) -> Option<Pending> {
        self.lock().pending.take()
    }
}

/// A span the logging layer knows: the scope it belongs to, and whether the framework has
/// marked it as failed.
#[derive(Debug)]
pub(crate) struct Node {
    pub(crate) scope: Arc<Scope>,
    pub(crate) failed: AtomicBool,
}

impl Node {
    pub(crate) fn new(scope: Arc<Scope>) -> Self {
        Self {
            scope,
            failed: AtomicBool::new(false),
        }
    }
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

/// The thread has left a span. Returns how many spans it is still inside of.
pub(crate) fn exit(id: u64) -> usize {
    ENTERED
        .try_with(|entered| {
            let mut entered = entered.borrow_mut();

            if let Some(position) = entered.iter().rposition(|(entered, _)| *entered == id) {
                entered.remove(position);
            }

            entered.len()
        })
        .unwrap_or(0)
}

/// How many spans the thread is inside of.
pub(crate) fn depth() -> usize {
    ENTERED
        .try_with(|entered| entered.borrow().len())
        .unwrap_or(0)
}

/// Whether the framework has marked one of the spans the thread is inside of as failed.
pub(crate) fn any_failed() -> bool {
    ENTERED
        .try_with(|entered| {
            entered
                .borrow()
                .iter()
                .any(|(_, node)| node.failed.load(Ordering::Relaxed))
        })
        .unwrap_or(false)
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
    use crate::breadcrumb::BreadcrumbType;

    #[test]
    fn a_scope_forgets_its_oldest_breadcrumbs() {
        let scope = Scope::new(Kind::Request);

        for number in 0..BREADCRUMB_LIMIT + 5 {
            scope.leave(Breadcrumb::new(
                format!("crumb {number}"),
                BreadcrumbType::Manual,
            ));
        }

        let data = scope.lock();
        assert_eq!(data.breadcrumbs.len(), BREADCRUMB_LIMIT);
        assert_eq!(data.breadcrumbs.front().unwrap().name, "crumb 5");
        assert_eq!(
            data.breadcrumbs.back().unwrap().name,
            format!("crumb {}", BREADCRUMB_LIMIT + 4)
        );
    }

    #[test]
    fn a_breadcrumb_is_amended_where_it_was_left() {
        let scope = Scope::new(Kind::Request);

        scope.leave(Breadcrumb::new("first", BreadcrumbType::Manual));
        let place = scope.place(Breadcrumb::new("query", BreadcrumbType::Process));
        scope.leave(Breadcrumb::new("last", BreadcrumbType::Manual));

        scope.amend(place, |breadcrumb| {
            breadcrumb
                .metadata
                .insert("time".to_owned(), "1.0ms".into());
        });
        assert_eq!(scope.lock().breadcrumbs[1].metadata["time"], "1.0ms");

        // It moves towards the front as older ones are forgotten, and is found all the same.
        for number in 0..BREADCRUMB_LIMIT - 2 {
            scope.leave(Breadcrumb::new(
                format!("crumb {number}"),
                BreadcrumbType::Manual,
            ));
        }
        scope.amend(place, |breadcrumb| {
            breadcrumb
                .metadata
                .insert("time".to_owned(), "2.0ms".into());
        });
        {
            let data = scope.lock();
            assert_eq!(data.breadcrumbs[0].name, "query");
            assert_eq!(data.breadcrumbs[0].metadata["time"], "2.0ms");
        }

        // Once it is forgotten itself, nothing else is changed in its place.
        scope.leave(Breadcrumb::new("one more", BreadcrumbType::Manual));
        scope.amend(place, |breadcrumb| {
            breadcrumb
                .metadata
                .insert("time".to_owned(), "3.0ms".into());
        });
        assert!(
            scope
                .lock()
                .breadcrumbs
                .iter()
                .all(|breadcrumb| breadcrumb.metadata.get("time") != Some(&"3.0ms".into()))
        );
    }

    #[test]
    fn a_session_counts_its_events() {
        let scope = Scope::new(Kind::Request);
        assert!(scope.count_event(true).is_none());

        assert!(scope.start_session("abc".to_owned(), "2026-12-05T19:46:00Z".to_owned()));
        assert!(!scope.start_session("def".to_owned(), "2026-12-05T19:47:00Z".to_owned()));

        scope.count_event(false);
        let session = scope.count_event(true).unwrap();
        assert_eq!(session.id, "abc");
        assert_eq!(
            session.events,
            SessionEvents {
                handled: 1,
                unhandled: 1
            }
        );
    }

    #[test]
    fn the_thread_knows_the_spans_it_is_inside_of() {
        let request = Arc::new(Node::new(Arc::new(Scope::new(Kind::Request))));
        let inner = Arc::new(Node::new(Arc::clone(&request.scope)));

        assert_eq!(depth(), 0);
        assert!(current().is_none());

        enter(1, Arc::clone(&request));
        enter(2, Arc::clone(&inner));
        assert_eq!(depth(), 2);
        assert!(Arc::ptr_eq(&current().unwrap(), &request.scope));
        assert!(!any_failed());

        inner.failed.store(true, Ordering::Relaxed);
        assert!(any_failed());

        // Leaving out of order still leaves the right span.
        assert_eq!(exit(1), 1);
        assert_eq!(exit(2), 0);
        assert_eq!(exit(2), 0);
        assert!(!any_failed());
    }
}
