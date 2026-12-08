//! What Livewire keeps while it handles a request (the scope) and while it runs one component
//! (the frame). Both live in task-locals, so a component's methods reach them through `self`
//! without taking them as arguments.

use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use laravel::http::Request;
use laravel::session::Session;
use serde_json::{Map, Value};

use crate::errors::ErrorBag;

tokio::task_local! {
    static SCOPE: Arc<Scope>;
    static FRAME: Arc<Frame>;
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A request's Livewire state: the components rendered and the children waiting to be mounted.
pub(crate) struct Scope {
    request: OnceLock<Arc<Request>>,
    session: OnceLock<Option<Session>>,
    /// The update request's method, URI, headers and extensions, for persistent middleware.
    parts: OnceLock<laravel::axum::http::request::Parts>,
    pub(crate) update: bool,
    state: Mutex<ScopeState>,
}

impl std::fmt::Debug for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scope")
            .field("update", &self.update)
            .finish_non_exhaustive()
    }
}

/// A child component that a template asked for, waiting to be mounted where its marker is.
#[derive(Debug, Clone)]
pub(crate) struct PendingChild {
    pub marker: String,
    pub name: String,
    pub key: Option<String>,
    pub props: Map<String, Value>,
}

#[derive(Debug, Default)]
struct ScopeState {
    nonce: String,
    markers: usize,
    collectors: Vec<Vec<PendingChild>>,
    loose: Vec<PendingChild>,
    rendered_component: bool,
    rendered_scripts: bool,
    rendered_styles: bool,
    redirected: bool,
    stubbed: HashMap<String, (String, String)>,
    /// How deep the component being mounted sits among the components mounting it.
    depth: usize,
    /// The components of this request, by ID, so that none comes twice.
    seen: HashSet<String>,
    /// The pages whose persistent middleware this request already passed.
    passed: HashSet<String>,
    /// The page's query string, once it was asked for.
    query: Option<Map<String, Value>>,
    /// How many components this request mounted.
    mounted: usize,
    /// How many models this request read by their keys, for properties and arguments.
    lookups: usize,
    /// How many bytes of files this request's components answer with.
    downloads: usize,
    /// The models Livewire read for properties and arguments, by type and key, since a
    /// component's own code last ran: a `None` is a key that no record has.
    models: HashMap<(TypeId, String), Arc<dyn Any + Send + Sync>>,
}

/// The deepest that components may nest in one render, counting from the component or page
/// that starts it, as a component that renders itself without end would.
pub(crate) const MAX_NESTING: usize = 64;

/// Each level of nesting mounts the next while it renders, which takes stack space, so every
/// this many levels a child mounts on a task of its own, which starts with an empty stack.
pub(crate) const LEVELS_PER_TASK: usize = 16;

/// Holds one level of nesting while a child mounts; dropping it leaves the level.
#[derive(Debug)]
pub(crate) struct Nesting(Arc<Scope>, usize);

impl Nesting {
    /// How deep the child sits, from 1.
    pub(crate) const fn depth(&self) -> usize {
        self.1
    }
}

impl Drop for Nesting {
    fn drop(&mut self) {
        let mut state = lock(&self.0.state);
        state.depth = state.depth.saturating_sub(1);
    }
}

impl Scope {
    pub(crate) fn new(update: bool) -> Arc<Self> {
        Arc::new(Self {
            request: OnceLock::new(),
            session: OnceLock::new(),
            parts: OnceLock::new(),
            update,
            state: Mutex::new(ScopeState {
                nonce: laravel::str::random(16),
                ..ScopeState::default()
            }),
        })
    }

    /// The scope of the current task, if Livewire set one up.
    pub(crate) fn current() -> Option<Arc<Self>> {
        SCOPE.try_with(Arc::clone).ok()
    }

    /// Runs `future` with this scope as the current one.
    pub(crate) async fn run<F: Future>(self: Arc<Self>, future: F) -> F::Output {
        SCOPE.scope(self, future).await
    }

    pub(crate) fn set_request(&self, request: Arc<Request>) {
        let session = request.session().ok().cloned();
        let _ = self.session.set(session);
        let _ = self.request.set(request);
    }

    pub(crate) fn set_session(&self, session: Option<Session>) {
        let _ = self.session.set(session);
    }

    pub(crate) fn request(&self) -> Option<Arc<Request>> {
        self.request.get().cloned()
    }

    pub(crate) fn set_parts(&self, parts: laravel::axum::http::request::Parts) {
        let _ = self.parts.set(parts);
    }

    /// A copy of the update request's parts.
    pub(crate) fn parts(&self) -> Option<laravel::axum::http::request::Parts> {
        self.parts.get().cloned()
    }

    pub(crate) fn session(&self) -> Option<Session> {
        self.session.get().cloned().flatten()
    }

    /// The query string of the page the request is about, as a tree of text: the request's own
    /// when it renders a page, and the one of the page that sent it, from its `Referer`, when it
    /// is an update. That is where `#[url]` properties take their first values from.
    pub(crate) fn query(&self) -> Map<String, Value> {
        if let Some(query) = &lock(&self.state).query {
            return query.clone();
        }
        let query = self.request().map_or_else(Map::new, |request| {
            let text = if self.update {
                request
                    .header("referer")
                    .and_then(|referer| referer.split_once('?'))
                    .map(|(_, query)| query.split('#').next().unwrap_or(query).to_owned())
            } else {
                request.uri().query().map(str::to_owned)
            };
            crate::value::from_query(text.as_deref().unwrap_or_default())
        });
        lock(&self.state).query = Some(query.clone());
        query
    }

    /// Starts collecting the children that templates ask for.
    pub(crate) fn collect(&self) {
        lock(&self.state).collectors.push(Vec::new());
    }

    /// Stops collecting, and returns the children collected since the matching [`collect`].
    pub(crate) fn collected(&self) -> Vec<PendingChild> {
        lock(&self.state).collectors.pop().unwrap_or_default()
    }

    /// Records a child that a template asked for, and returns the marker that holds its place.
    pub(crate) fn add_child(
        &self,
        name: String,
        key: Option<String>,
        props: Map<String, Value>,
    ) -> String {
        let mut state = lock(&self.state);
        state.markers += 1;
        let marker = crate::html::marker(&state.nonce, state.markers);
        let child = PendingChild {
            marker: marker.clone(),
            name,
            key,
            props,
        };
        match state.collectors.last_mut() {
            Some(collector) => collector.push(child),
            None => state.loose.push(child),
        }
        marker
    }

    /// The children that templates outside a component asked for, such as a page's view.
    pub(crate) fn take_loose(&self) -> Vec<PendingChild> {
        std::mem::take(&mut lock(&self.state).loose)
    }

    pub(crate) fn has_loose(&self) -> bool {
        !lock(&self.state).loose.is_empty()
    }

    pub(crate) fn mark_rendered(&self) {
        lock(&self.state).rendered_component = true;
    }

    pub(crate) fn rendered_component(&self) -> bool {
        lock(&self.state).rendered_component
    }

    pub(crate) fn mark_scripts(&self) {
        lock(&self.state).rendered_scripts = true;
    }

    pub(crate) fn rendered_scripts(&self) -> bool {
        lock(&self.state).rendered_scripts
    }

    pub(crate) fn mark_styles(&self) {
        lock(&self.state).rendered_styles = true;
    }

    pub(crate) fn rendered_styles(&self) -> bool {
        lock(&self.state).rendered_styles
    }

    pub(crate) fn mark_redirected(&self) {
        lock(&self.state).redirected = true;
    }

    pub(crate) fn redirected(&self) -> bool {
        lock(&self.state).redirected
    }

    /// Remembers that a parent left its child `id` in place under `key` in this request.
    pub(crate) fn stub(&self, id: &str, parent: &str, key: &str) {
        lock(&self.state)
            .stubbed
            .insert(id.to_owned(), (parent.to_owned(), key.to_owned()));
    }

    /// The parent and key a parent left the child `id` in place under, in this request.
    pub(crate) fn stubbed(&self, id: &str) -> Option<(String, String)> {
        lock(&self.state).stubbed.get(id).cloned()
    }

    /// Enters one more level of nesting for a child that is about to mount.
    ///
    /// # Errors
    ///
    /// Fails past [`MAX_NESTING`] levels, as a component that renders itself without end would.
    pub(crate) fn nest(self: &Arc<Self>) -> laravel::Result<Nesting> {
        let mut state = lock(&self.state);
        if state.depth >= MAX_NESTING {
            return Err(laravel::Error::msg(format!(
                "components nest more than {MAX_NESTING} levels deep: does a component render itself without end?"
            )));
        }
        state.depth += 1;
        Ok(Nesting(Arc::clone(self), state.depth))
    }

    /// Counts one more component that this request mounts, and returns how many that makes.
    pub(crate) fn count_mount(&self) -> usize {
        let mut state = lock(&self.state);
        state.mounted += 1;
        state.mounted
    }

    /// Makes room for a file of `added` bytes, which takes the place of one of `replaced` bytes,
    /// among the files this request answers with, where all of them together then have `limit`
    /// bytes at most. Returns whether there was room: a file without room isn't counted, so an
    /// action that goes on after the refusal leaves the other components the room they had.
    pub(crate) fn admit_download(&self, added: usize, replaced: usize, limit: usize) -> bool {
        let mut state = lock(&self.state);
        let together = state
            .downloads
            .saturating_sub(replaced)
            .saturating_add(added);
        if together > limit {
            return false;
        }
        state.downloads = together;
        true
    }

    /// Counts one more model that this request reads by its key, and returns how many that makes.
    pub(crate) fn count_lookup(&self) -> usize {
        let mut state = lock(&self.state);
        state.lookups += 1;
        state.lookups
    }

    /// The model of type `T` with `key` as this request read it, if it did since a component's
    /// code last ran: `Some(None)` when no record has the key.
    pub(crate) fn model<T: Clone + Send + Sync + 'static>(&self, key: &str) -> Option<Option<T>> {
        lock(&self.state)
            .models
            .get(&(TypeId::of::<T>(), key.to_owned()))
            .and_then(|found| found.downcast_ref::<Option<T>>())
            .cloned()
    }

    /// Remembers what reading the model of type `T` with `key` found.
    pub(crate) fn remember_model<T: Clone + Send + Sync + 'static>(
        &self,
        key: String,
        model: Option<T>,
    ) {
        lock(&self.state)
            .models
            .insert((TypeId::of::<T>(), key), Arc::new(model));
    }

    /// Forgets the models this request read: a component's code ran, and may have changed them.
    pub(crate) fn forget_models(&self) {
        lock(&self.state).models.clear();
    }

    /// Records that this request updates the component `id`, and whether it already did.
    pub(crate) fn first_sight(&self, id: &str) -> bool {
        lock(&self.state).seen.insert(id.to_owned())
    }

    /// Whether this request already passed the persistent middleware of `page`.
    pub(crate) fn passed(&self, page: &str) -> bool {
        lock(&self.state).passed.contains(page)
    }

    /// Records that this request passed the persistent middleware of `page`.
    pub(crate) fn mark_passed(&self, page: String) {
        lock(&self.state).passed.insert(page);
    }
}

/// A `dispatch` waiting to go to the browser.
#[derive(Debug, Clone)]
pub(crate) struct Dispatched {
    pub name: String,
    pub params: Value,
    pub to_self: bool,
    pub to: Option<String>,
}

impl Dispatched {
    pub(crate) fn to_json(&self) -> Value {
        let mut event = Map::new();
        event.insert("name".to_owned(), Value::String(self.name.clone()));
        event.insert("params".to_owned(), self.params.clone());
        if self.to_self {
            event.insert("self".to_owned(), Value::Bool(true));
        }
        if let Some(to) = &self.to {
            event.insert("to".to_owned(), Value::String(to.clone()));
        }
        Value::Object(event)
    }
}

/// What one component did while it ran.
#[derive(Default)]
pub(crate) struct FrameState {
    pub errors: ErrorBag,
    pub dispatched: Vec<Dispatched>,
    pub redirect: Option<String>,
    pub navigate: bool,
    /// A URL the component tried to redirect to that isn't a path or an http(s) URL.
    pub refused_redirect: Option<String>,
    pub skip_render: bool,
    /// Whether the component is rendering: from its `rendering` hook until its view is done,
    /// which is when its own code may place children.
    pub rendering: bool,
    /// Whether the component's code may read the page's address: while it mounts, until its
    /// `authorize` hook runs, which then sees what the code made of it.
    pub reads_address: bool,
    pub js: Vec<String>,
    /// Effects of the application's own, by name.
    pub effects: indexmap::IndexMap<String, Value>,
    /// A file an action returned for the browser to save.
    pub download: Option<crate::component::Download>,
    pub computed: HashMap<&'static str, Arc<dyn Any + Send + Sync>>,
    /// The route parameters a full-page component mounts with, by name, as the route has them:
    /// models among them are found through the route's binding.
    pub route_params: Vec<(String, String)>,
    /// The field that `validate_only` checks while it runs, such as `items.0.name`: the rules
    /// see it even where its list item or key isn't in the data, as Livewire's `validateOnly`
    /// does.
    pub validating_only: Option<String>,
}

/// The component being run.
pub(crate) struct Frame {
    pub(crate) id: String,
    pub(crate) name: &'static str,
    state: Mutex<FrameState>,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Frame")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Frame {
    pub(crate) fn new(id: String, name: &'static str, errors: ErrorBag) -> Arc<Self> {
        Arc::new(Self {
            id,
            name,
            state: Mutex::new(FrameState {
                errors,
                ..FrameState::default()
            }),
        })
    }

    /// The frame of the component the current task runs, if any.
    pub(crate) fn current() -> Option<Arc<Self>> {
        FRAME.try_with(Arc::clone).ok()
    }

    /// The frame of the component the current task runs.
    ///
    /// # Panics
    ///
    /// Panics outside a component, naming `what` the caller tried.
    #[track_caller]
    pub(crate) fn expect(what: &str) -> Arc<Self> {
        Self::current().unwrap_or_else(|| {
            panic!("`{what}` works only while Livewire runs a component, such as in an action or a hook")
        })
    }

    /// Runs `future` with this frame as the current one.
    pub(crate) async fn run<F: Future>(self: &Arc<Self>, future: F) -> F::Output {
        FRAME.scope(Arc::clone(self), future).await
    }

    pub(crate) fn state(&self) -> MutexGuard<'_, FrameState> {
        lock(&self.state)
    }
}
