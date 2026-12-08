//! Mounting a component, updating it from the browser, and rendering it with its children.

use std::fmt;
use std::sync::Arc;

use indexmap::IndexMap;
use laravel::validation::{InvalidInput, ValidationError};
use serde_json::{Map, Value};

use crate::BoxFuture;
use crate::component::{Args, Attempt, Hook, HookOutcome, InputError};
use crate::config::LivewireConfig;
use crate::errors::{ErrorBag, refused, within, within_pattern};
use crate::frame::{Frame, LEVELS_PER_TASK, PendingChild, Scope};
use crate::html::{root_elements, root_tag, with_root_attributes};
use crate::registry::{AnyComponent, Registration, Registry};
use crate::snapshot::{Keys, MAX_CHILD_KEY_BYTES, Snapshot, SnapshotError, encode_child_key};
use crate::value::{self, MAX_INPUT_DEPTH, MAX_SNAPSHOT_DEPTH, REMOVAL};

/// Children of a render, by key: their tag and ID.
pub(crate) type Children = IndexMap<String, (String, String)>;

/// The parameters each child was mounted with, by key, as digests that the parent's snapshot
/// signs.
pub(crate) type Mounts = IndexMap<String, String>;

/// What a parent's last render left: the children the browser still has, which the browser may
/// change, and the digests of the parameters those children were mounted with, which it can't.
#[derive(Debug, Clone, Default)]
pub(crate) struct Previous {
    pub children: Children,
    pub mounts: Mounts,
}

/// A mounted component's HTML, ready for the page.
#[derive(Debug, Clone)]
pub(crate) struct Mounted {
    pub id: String,
    pub html: String,
    pub tag: String,
    pub title: Option<String>,
    pub snapshot: String,
    pub effects: Map<String, Value>,
}

/// A component redirected while a page rendered: the whole page becomes the redirect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Redirecting(pub String);

impl fmt::Display for Redirecting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a component redirected to {}", self.0)
    }
}

impl std::error::Error for Redirecting {}

/// The URL a component redirected to while a page rendered, if that is what `error` is.
pub(crate) fn redirect_of(error: &laravel::Error) -> Option<&str> {
    error
        .downcast_ref::<Redirecting>()
        .map(|redirecting| redirecting.0.as_str())
}

/// A call's arguments, by name or by position.
enum Arguments {
    Named(Map<String, Value>),
    Positional(Vec<Value>),
}

/// One call the browser sends.
#[derive(Debug, Clone)]
pub(crate) struct Call {
    pub method: String,
    pub params: Vec<Value>,
}

/// One component of an update request.
#[derive(Debug, Clone)]
pub(crate) struct ComponentUpdate {
    pub snapshot: String,
    pub updates: Vec<(String, Value)>,
    pub calls: Vec<Call>,
}

/// The page a component belongs to, as its snapshot's memo remembers it: the request that
/// rendered the page, and the route that handled it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Origin {
    pub path: String,
    pub method: String,
    pub origin: String,
    /// The route's URI pattern and domain pattern, or `None` when no route handled the request.
    pub route: Option<(String, Option<String>)>,
}

impl Origin {
    /// The page the current request renders.
    pub(crate) fn of(scope: &Scope) -> Self {
        scope.request().map_or_else(Self::default, |request| Self {
            path: request.path().to_owned(),
            method: request.method().to_string(),
            origin: request.origin(),
            route: request
                .current_route()
                .map(|route| (route.uri().to_owned(), route.domain().map(str::to_owned))),
        })
    }

    /// The page a snapshot belongs to.
    pub(crate) fn of_snapshot(snapshot: &Snapshot) -> Self {
        let route = snapshot
            .memo
            .get("route")
            .and_then(Value::as_object)
            .and_then(|route| {
                let uri = route.get("uri")?.as_str()?.to_owned();
                let domain = route
                    .get("domain")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                Some((uri, domain))
            });
        Self {
            path: snapshot.memo_str("path").unwrap_or_default().to_owned(),
            method: snapshot.memo_str("method").unwrap_or_default().to_owned(),
            origin: snapshot.memo_str("origin").unwrap_or_default().to_owned(),
            route,
        }
    }

    fn route_value(&self) -> Value {
        self.route.as_ref().map_or(Value::Null, |(uri, domain)| {
            let mut route = Map::new();
            route.insert("uri".to_owned(), Value::String(uri.clone()));
            route.insert(
                "domain".to_owned(),
                domain.clone().map_or(Value::Null, Value::String),
            );
            Value::Object(route)
        })
    }

    /// The page, as one string, to pass its persistent middleware once per request.
    pub(crate) fn page_key(&self) -> String {
        let (uri, domain) = self.route.as_ref().map_or(("", ""), |(uri, domain)| {
            (uri.as_str(), domain.as_deref().unwrap_or(""))
        });
        format!("{} {} {uri} {domain}", self.method, self.path)
    }
}

/// How a component comes to mount: as a page's or a view's own component, or as the child of
/// another, and with what it knows about the page.
#[derive(Debug, Clone, Default)]
pub(crate) struct Mounting {
    /// The parent's ID and the key the parent mounts the child under.
    pub parent: Option<(String, String)>,
    /// The page the component belongs to.
    pub origin: Origin,
    /// A full-page component's route parameters, by name, as the route has them.
    pub route_params: Vec<(String, String)>,
}

/// The view a component renders when it has no `render` method: `livewire.<name>`. The prefix is
/// read as `make:livewire` reads it, with `.` or `/` between its directories, so the component
/// renders the view that the command wrote.
pub(crate) fn default_view(config: &LivewireConfig, name: &str) -> String {
    crate::commands::view_directories(&config.view_prefix)
        .chain(std::iter::once(name))
        .collect::<Vec<_>>()
        .join(".")
}

/// Mounts a component, renders it with its children and returns its HTML with its snapshot.
pub(crate) fn mount<'a>(
    registration: &'static Registration,
    props: Map<String, Value>,
    mounting: Mounting,
    scope: &'a Arc<Scope>,
) -> BoxFuture<'a, laravel::Result<Mounted>> {
    Box::pin(async move {
        let max = LivewireConfig::current().max_mounts;
        if scope.count_mount() > max {
            return Err(laravel::Error::msg(format!(
                "the request mounts more than {max} components: does a template render components without end?"
            )));
        }
        let mut component = registration.create();
        let frame = Frame::new(
            laravel::str::random(20),
            registration.name(),
            session_errors(scope),
        );
        frame.state().route_params = mounting.route_params.clone();
        frame
            .run(mount_in_frame(
                &mut *component,
                registration,
                &frame,
                props,
                mounting,
                scope,
            ))
            .await
    })
}

/// The errors that a form elsewhere left in the session, for its default form, as a redirect
/// back after failed validation flashes them: a component starts with them when it mounts, as
/// Livewire's does, so its view shows them like the page's other views.
fn session_errors(scope: &Scope) -> ErrorBag {
    scope
        .session()
        .and_then(|session| session.get::<Value>("errors"))
        .and_then(|mut forms| forms.get_mut("default").map(Value::take))
        .and_then(|errors| serde_json::from_value::<IndexMap<String, Vec<String>>>(errors).ok())
        .map(ErrorBag::from_map)
        .unwrap_or_default()
}

async fn mount_in_frame(
    component: &mut dyn AnyComponent,
    registration: &'static Registration,
    frame: &Arc<Frame>,
    props: Map<String, Value>,
    mounting: Mounting,
    scope: &Arc<Scope>,
) -> laravel::Result<Mounted> {
    let name = registration.name();
    // Parameters named like public properties set them, as in Livewire: by the name the browser
    // knows, or by the field's name in Rust, since the server is the one that names them...
    let mut given = Vec::new();
    for (parameter, value) in &props {
        let property = crate::component::wire_name(registration.fields(), parameter);
        if registration.property(property).is_none() {
            continue;
        }
        given.push(property);
        match component.set_property(property, value.clone()).await {
            Ok(()) | Err(InputError::Unknown(_)) => {}
            // A full page's route parameter that doesn't fit its property is no page, as a
            // parameter that doesn't parse is for the framework's own handlers. The route has
            // it under the name it was given by, which may be the field's.
            Err(InputError::Invalid(_))
                if mounting
                    .route_params
                    .iter()
                    .any(|(param, _)| param == parameter) =>
            {
                return Err(laravel::abort(404));
            }
            Err(InputError::Invalid(invalid)) => {
                return Err(laravel::Error::msg(format!(
                    "the `{parameter}` passed to `{name}` doesn't fit the property: {invalid}"
                )));
            }
            Err(InputError::Failed(error)) => return Err(error),
        }
    }

    let from_url = init_from_url(component, registration, &given, scope).await?;

    let args = Args::Named(&props);
    // Until `authorize` runs, the component's code may read the page's address, as
    // `Paginators::page` does: the hook then sees what the code made of it. Later, it couldn't...
    frame.state().reads_address = true;
    let booted = boot_and_mount(component, &args).await;
    frame.state().reads_address = false;
    booted?;
    // What the address set is a change the visitor made, as an update is: `authorize` hears of
    // it, so a rule about who may change a property holds for the first value too...
    let mut attempt = Attempt {
        mounting: true,
        ..Attempt::default()
    };
    for path in from_url {
        attempt.add_update(registration, path, false);
    }
    authorize(component, attempt).await?;
    refuse_unsafe_redirect(frame)?;

    let rendered = render(
        component,
        registration,
        frame,
        &Previous::default(),
        scope,
        &mounting.origin,
    )
    .await?;
    component.hook(Hook::Dehydrate).await?;
    refuse_unsafe_redirect(frame)?;
    let title = match component.hook(Hook::Title).await? {
        HookOutcome::Title(title) => title,
        _ => registration.info().title.map(str::to_owned),
    };

    // livewire.js saves a file when a request of its own is answered, not when a page loads...
    if frame.state().download.is_some() {
        return Err(laravel::Error::msg(format!(
            "`{name}` has a download while it mounts: the browser saves a file as the answer to an action, so send it from one"
        )));
    }

    let redirect = frame.state().redirect.clone();
    if let Some(url) = redirect {
        if !scope.update {
            return Err(laravel::Error::new(302, Redirecting(url)));
        }
        scope.mark_redirected();
    }

    // With APP_DEBUG on, a view with more than one root element fails, as Livewire's does: livewire.js
    // keeps only the first one in step with the component...
    if laravel::config().app.debug
        && let Some((html, _, _)) = &rendered
        && root_elements(html) > 1
    {
        return Err(laravel::Error::msg(format!(
            "Livewire supports one root element per component, and the view of the `{name}` component renders more than one: wrap them in a single element, such as `<div>..</div>`. `<script>` elements may follow it. (Checked while APP_DEBUG is on.)"
        )));
    }

    let (html, children, mounts) = rendered.unwrap_or_else(|| {
        (
            format!("<div wire:id=\"{}\"></div>", frame.id),
            Children::new(),
            Mounts::new(),
        )
    });
    let snapshot = snapshot(
        component,
        registration,
        frame,
        &Previous { children, mounts },
        mounting.parent.as_ref(),
        &mounting.origin,
        scope,
    )?;
    let mut effects = effects(frame, registration, true, None, None);
    // livewire.js keeps the query string in step with the `#[url]` properties from here on...
    let url = url_effect(component);
    if !url.is_empty() {
        effects.insert("url".to_owned(), Value::Object(url));
    }
    let encoded = snapshot.encode();
    let html = with_root_attributes(
        &html,
        &[
            ("wire:snapshot", &encoded),
            ("wire:effects", &Value::Object(effects.clone()).to_string()),
        ],
    )
    .map_err(|_| missing_root(name))?;
    let tag = root_tag(&html).unwrap_or("div").to_owned();
    Ok(Mounted {
        id: frame.id.clone(),
        html,
        tag,
        title,
        snapshot: encoded,
        effects,
    })
}

/// Runs the hooks of a component that mounts, up to `authorize`: `boot`, `mount` and `booted`.
async fn boot_and_mount(component: &mut dyn AnyComponent, args: &Args<'_>) -> laravel::Result<()> {
    component.hook(Hook::Boot).await?;
    component.hook(Hook::Mount(args)).await?;
    component.hook(Hook::Booted).await?;
    Ok(())
}

/// Gives the `#[url]` properties their first values from the page's query string, read the way
/// form input is, and returns the paths that took one, as the browser names them.
/// What the server chose itself, as a route's or a page's parameter or as a parameter in a
/// template, stays; so does the default, where the query string's value doesn't fit, nests too
/// deeply, or would name a model.
async fn init_from_url(
    component: &mut dyn AnyComponent,
    registration: &'static Registration,
    given: &[&str],
    scope: &Scope,
) -> laravel::Result<Vec<String>> {
    let mut set = Vec::new();
    let bindings = component.url_bindings();
    if bindings.is_empty() {
        return Ok(set);
    }
    let query = scope.query();
    for binding in bindings {
        let Some(value) = query.get(&binding.alias) else {
            continue;
        };
        let Some(segments) = value::segments(&binding.path) else {
            continue;
        };
        let root = segments[0];
        // What the server gave stays, and so does a model. The word that removes an item in an
        // update removes nothing here...
        if given.contains(&root)
            || registration.property(root).is_none()
            || component.is_model_property(root)
            || value.as_str() == Some(REMOVAL)
            || value::depth(value) > MAX_INPUT_DEPTH
            || value::contains_model(value)
        {
            continue;
        }
        let Some(Ok(tree)) = component.get_property(root) else {
            continue;
        };
        // What the query string changes, path by path, as an update would name it: a key of a
        // map that it names, and not the map around it...
        let mut changed = Vec::new();
        let merged = if segments.len() == 1 {
            value::merged_paths(&tree, value, &binding.path, &mut changed);
            value::merge(tree.clone(), value.clone())
        } else {
            let mut candidate = tree.clone();
            let tombstone = Value::Null;
            if value::set_path(&mut candidate, &segments[1..], value.clone(), &tombstone).is_err() {
                continue;
            }
            changed.push(binding.path.clone());
            candidate
        };
        // A model that the property keeps by its key stays as it is: the query string neither
        // makes one, nor changes or drops the one that is there...
        if !value::same_markers(&tree, &merged)
            || value::depth(&merged) > MAX_INPUT_DEPTH.max(value::depth(&tree))
        {
            continue;
        }
        match component.set_property(root, merged).await {
            Ok(()) => set.append(&mut changed),
            // A value that doesn't fit leaves the property as it was...
            Err(InputError::Invalid(_) | InputError::Unknown(_)) => {}
            Err(InputError::Failed(error)) => return Err(error),
        }
    }
    Ok(set)
}

/// The `url` effect: what livewire.js keeps in the query string, by property or path.
fn url_effect(component: &dyn AnyComponent) -> Map<String, Value> {
    component
        .url_bindings()
        .into_iter()
        .map(|binding| {
            let mut entry = Map::new();
            entry.insert("as".to_owned(), Value::String(binding.alias));
            entry.insert(
                "use".to_owned(),
                Value::String(if binding.history { "push" } else { "replace" }.to_owned()),
            );
            entry.insert("alwaysShow".to_owned(), Value::Bool(binding.keep));
            entry.insert("except".to_owned(), binding.except.unwrap_or(Value::Null));
            (binding.path, Value::Object(entry))
        })
        .collect()
}

fn missing_root(name: &str) -> laravel::Error {
    laravel::Error::msg(format!(
        "the view of the `{name}` component must render one root element, such as `<div>..</div>`"
    ))
}

async fn authorize(component: &mut dyn AnyComponent, attempt: Attempt) -> laravel::Result<()> {
    match component.hook(Hook::Authorize(&attempt)).await? {
        HookOutcome::Allowed(false) => Err(laravel::abort(403)),
        _ => Ok(()),
    }
}

/// Fails when the component tried to redirect to something other than a path or an http(s)
/// URL, such as a `javascript:` URL that a browser would run.
fn refuse_unsafe_redirect(frame: &Frame) -> laravel::Result<()> {
    match frame.state().refused_redirect.take() {
        Some(url) => Err(refused(
            400,
            format!(
                "refused to redirect to `{}`: a redirect goes to a path or an http(s) URL",
                url.chars().take(80).collect::<String>()
            ),
        )),
        None => Ok(()),
    }
}

/// Renders a component's view, unless it skips rendering, and mounts or keeps its children.
fn render<'a>(
    component: &'a mut dyn AnyComponent,
    registration: &'static Registration,
    frame: &'a Arc<Frame>,
    previous: &'a Previous,
    scope: &'a Arc<Scope>,
    origin: &'a Origin,
) -> BoxFuture<'a, laravel::Result<Option<(String, Children, Mounts)>>> {
    Box::pin(async move {
        if frame.state().skip_render {
            return Ok(None);
        }
        let config = LivewireConfig::current();
        // From here on, a child that the component's own code places, with `child()` in
        // `render` or in a computed property, or its template, with `livewire()`, is its own...
        scope.collect();
        frame.state().rendering = true;
        let prepared = async {
            component.hook(Hook::Rendering).await?;
            let computed = component.computed().await?;
            let view = component.render().await?;
            laravel::Result::Ok((computed, view))
        }
        .await;
        let (computed, view) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                frame.state().rendering = false;
                drop(scope.collected());
                return Err(error);
            }
        };

        let mut data = component.template_properties()?;
        data.extend(computed);
        data.insert("errors".to_owned(), frame.state().errors.to_json());
        let name = match &view {
            Some(view) => {
                for (key, value) in view.data().iter() {
                    data.insert(key.to_owned(), value.clone());
                }
                view.name().to_owned()
            }
            None => default_view(&config, registration.name()),
        };

        let rendered = laravel::view::view(name, data).render();
        frame.state().rendering = false;
        let pending = scope.collected();
        let html = rendered?.into_string();
        let html = with_root_attributes(&html, &[("wire:id", &frame.id)])
            .map_err(|_| missing_root(registration.name()))?;
        let (html, children, mounts) =
            resolve_children(html, pending, Some(&frame.id), previous, scope, origin).await?;
        component.hook(Hook::Rendered(&html)).await?;
        scope.mark_rendered();
        Ok(Some((html, children, mounts)))
    })
}

/// What a child is mounted with, as the text its digest signs: its component's name and its
/// parameters, as canonical JSON.
fn mount_text(name: &str, props: &Map<String, Value>) -> String {
    let mut text = String::new();
    crate::snapshot::canonical(
        &mut text,
        &Value::Array(vec![
            Value::String(name.to_owned()),
            Value::Object(props.clone()),
        ]),
    );
    text
}

/// Puts each child where its marker is: a child the parent's last render left in the browser
/// stays there as an empty element with its ID, and a new one is mounted.
///
/// A child of the parent's last render that the browser no longer has mounts again only with the
/// parameters it had: the browser may drop a child from the snapshot's `children`, which it
/// doesn't sign, and parameters can come from state the browser changes. A child that the parent
/// itself stopped rendering is forgotten, and mounts afresh when the parent renders it again, as
/// in PHP.
pub(crate) fn resolve_children<'a>(
    mut html: String,
    pending: Vec<PendingChild>,
    parent: Option<&'a str>,
    previous: &'a Previous,
    scope: &'a Arc<Scope>,
    origin: &'a Origin,
) -> BoxFuture<'a, laravel::Result<(String, Children, Mounts)>> {
    Box::pin(async move {
        let keys = if parent.is_some() && !pending.is_empty() {
            Some(Keys::current()?)
        } else {
            None
        };
        let mut children = Children::new();
        let mut mounts = Mounts::new();
        for (index, child) in pending.into_iter().enumerate() {
            // A child whose place isn't in the HTML, such as one that a computed property placed
            // and the view didn't show, isn't there...
            if !html.contains(&child.marker) {
                continue;
            }
            let raw = child.key.clone().unwrap_or_else(|| format!("lw-{index}"));
            if raw.is_empty() || raw.len() > MAX_CHILD_KEY_BYTES {
                return Err(laravel::Error::msg(format!(
                    "a child's key is empty or longer than {MAX_CHILD_KEY_BYTES} bytes"
                )));
            }
            let key = encode_child_key(&raw);
            if parent.is_some() && children.contains_key(&key) {
                return Err(laravel::Error::msg(format!(
                    "two child components have the key `{raw}`: give each child its own `key`"
                )));
            }
            let replacement = match (parent, previous.children.get(&key)) {
                (Some(parent), Some((tag, id))) => {
                    // The browser keeps a child: one this parent mounted, under this key...
                    let Some(digest) = previous.mounts.get(&key) else {
                        return Err(refused(
                            419,
                            "the browser claims a child that its parent never mounted",
                        ));
                    };
                    scope.stub(id, parent, &key);
                    children.insert(key.clone(), (tag.clone(), id.clone()));
                    mounts.insert(key, digest.clone());
                    format!("<{tag} wire:id=\"{id}\"></{tag}>")
                }
                _ => {
                    let text = mount_text(&child.name, &child.props);
                    let digest = keys
                        .as_ref()
                        .map(|keys| keys.digest("mount", text.as_bytes()));
                    if let (Some(keys), Some(signed)) = (&keys, previous.mounts.get(&key))
                        && !keys.verify_digest("mount", text.as_bytes(), signed)
                    {
                        return Err(refused(
                            419,
                            format!(
                                "the child under the key `{raw}` would mount again with other parameters, though its parent never stopped rendering it"
                            ),
                        ));
                    }
                    let registration = Registry::get().find(&child.name).ok_or_else(|| {
                        laravel::Error::msg(format!(
                            "there's no Livewire component named `{}`",
                            child.name
                        ))
                    })?;
                    let nesting = scope.nest()?;
                    let mounting = Mounting {
                        parent: parent.map(|parent| (parent.to_owned(), key.clone())),
                        origin: origin.clone(),
                        route_params: Vec::new(),
                    };
                    let mounted = if nesting.depth() % LEVELS_PER_TASK == 0 {
                        mount_on_new_task(registration, child.props, mounting, scope).await?
                    } else {
                        mount(registration, child.props, mounting, scope).await?
                    };
                    drop(nesting);
                    if parent.is_some() {
                        children.insert(key.clone(), (mounted.tag, mounted.id));
                        if let Some(digest) = digest {
                            mounts.insert(key, digest);
                        }
                    }
                    mounted.html
                }
            };
            html = html.replacen(&child.marker, &replacement, 1);
        }
        Ok((html, children, mounts))
    })
}

/// [`mount`] on a task of its own, with the request's context and scope, so that deep nesting
/// starts again from an empty stack.
async fn mount_on_new_task(
    registration: &'static Registration,
    props: Map<String, Value>,
    mounting: Mounting,
    scope: &Arc<Scope>,
) -> laravel::Result<Mounted> {
    let scope = Arc::clone(scope);
    let task = laravel::task::spawn(async move {
        Arc::clone(&scope)
            .run(async { mount(registration, props, mounting, &scope).await })
            .await
    });
    match task.await {
        Ok(mounted) => mounted,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(error) => Err(laravel::Error::msg(format!(
            "a child component's task ended: {error}"
        ))),
    }
}

fn snapshot(
    component: &dyn AnyComponent,
    registration: &'static Registration,
    frame: &Frame,
    previous: &Previous,
    parent: Option<&(String, String)>,
    origin: &Origin,
    scope: &Scope,
) -> laravel::Result<Snapshot> {
    let config = LivewireConfig::current();
    let keys = Keys::current()?;
    let data = component.dehydrate_properties()?;
    if value::depth(&Value::Object(data.clone())) > MAX_SNAPSHOT_DEPTH {
        return Err(laravel::Error::msg(format!(
            "the state of the `{}` component nests too deeply to send to the browser",
            registration.name()
        )));
    }
    let mut errors = frame.state().errors.clone();
    crate::testing::record_errors(&frame.id, &errors);
    errors.retain_fields(|property| registration.property(property).is_some());

    let mut memo = Map::new();
    memo.insert("id".to_owned(), Value::String(frame.id.clone()));
    memo.insert(
        "name".to_owned(),
        Value::String(registration.name().to_owned()),
    );
    memo.insert("path".to_owned(), Value::String(origin.path.clone()));
    memo.insert("method".to_owned(), Value::String(origin.method.clone()));
    memo.insert("origin".to_owned(), Value::String(origin.origin.clone()));
    memo.insert("route".to_owned(), origin.route_value());
    memo.insert(
        "children".to_owned(),
        Value::Object(
            previous
                .children
                .iter()
                .map(|(key, (tag, id))| {
                    (
                        key.clone(),
                        Value::Array(vec![tag.clone().into(), id.clone().into()]),
                    )
                })
                .collect(),
        ),
    );
    memo.insert(
        "mounts".to_owned(),
        Value::Object(
            previous
                .mounts
                .iter()
                .map(|(key, digest)| (key.clone(), Value::String(digest.clone())))
                .collect(),
        ),
    );
    memo.insert("scripts".to_owned(), Value::Array(Vec::new()));
    memo.insert("assets".to_owned(), Value::Array(Vec::new()));
    memo.insert("errors".to_owned(), errors.to_json());
    memo.insert(
        "release".to_owned(),
        Value::String(config.release_token.clone()),
    );
    memo.insert("issued".to_owned(), Value::from(now_seconds()));
    memo.insert(
        "session".to_owned(),
        Value::String(keys.digest("session", session_token(scope).as_bytes())),
    );
    if let Some((parent, key)) = parent {
        memo.insert(
            "parent".to_owned(),
            Value::Array(vec![parent.clone().into(), key.clone().into()]),
        );
    }
    Ok(Snapshot::sign(data, memo, &keys))
}

/// The CSRF token of the request's session, which a snapshot is bound to, or an empty string
/// without a session.
fn session_token(scope: &Scope) -> String {
    scope
        .session()
        .map(|session| session.token())
        .unwrap_or_default()
}

/// The application's time, in seconds since 1970.
fn now_seconds() -> u64 {
    u64::try_from(laravel::now().timestamp().as_second()).unwrap_or_default()
}

fn effects(
    frame: &Frame,
    registration: &'static Registration,
    mounting: bool,
    html: Option<String>,
    returns: Option<Vec<Value>>,
) -> Map<String, Value> {
    let state = frame.state();
    let mut effects = Map::new();
    if let Some(html) = html {
        effects.insert("html".to_owned(), Value::String(html));
    }
    if let Some(returns) = returns {
        effects.insert("returns".to_owned(), Value::Array(returns));
    }
    if mounting {
        let events: Vec<Value> = registration.info().events().map(Value::from).collect();
        if !events.is_empty() {
            effects.insert("listeners".to_owned(), Value::Array(events));
        }
    }
    if !state.dispatched.is_empty() {
        effects.insert(
            "dispatches".to_owned(),
            Value::Array(
                state
                    .dispatched
                    .iter()
                    .map(crate::frame::Dispatched::to_json)
                    .collect(),
            ),
        );
    }
    if let Some(redirect) = &state.redirect {
        effects.insert("redirect".to_owned(), Value::String(redirect.clone()));
        if state.navigate {
            effects.insert("redirectUsingNavigate".to_owned(), Value::Bool(true));
        }
    }
    for (name, value) in &state.effects {
        effects.insert(name.clone(), value.clone());
    }
    if let Some(download) = &state.download {
        effects.insert("download".to_owned(), download.to_effect());
    }
    if !state.js.is_empty() {
        effects.insert(
            "xjs".to_owned(),
            Value::Array(
                state
                    .js
                    .iter()
                    .map(|expression| {
                        let mut js = Map::new();
                        js.insert("expression".to_owned(), Value::String(expression.clone()));
                        js.insert("params".to_owned(), Value::Array(Vec::new()));
                        Value::Object(js)
                    })
                    .collect(),
            ),
        );
    }
    effects
}

/// Reads and checks a snapshot from the browser: its checksum, the session and the release it
/// belongs to, its age, the site it comes from, and the component it names.
pub(crate) fn verified_snapshot(
    text: &str,
    keys: &Keys,
    scope: &Scope,
    config: &LivewireConfig,
) -> laravel::Result<(Snapshot, &'static Registration)> {
    let snapshot = Snapshot::parse(text).map_err(|SnapshotError::Malformed(what)| {
        refused(400, format!("the snapshot is malformed ({what})"))
    })?;
    if !snapshot.verify(keys) {
        return Err(refused(
            419,
            "the snapshot was tampered with: its checksum doesn't match",
        ));
    }
    let id = snapshot.id().unwrap_or_default();
    if let Some(stubbed) = scope.stubbed(id)
        && snapshot.parent().as_ref() != Some(&stubbed)
    {
        return Err(refused(419, "a parent kept a child it didn't mount"));
    }
    if snapshot.memo_str("release") != Some(config.release_token.as_str()) {
        return Err(refused(419, "the page was rendered by another release"));
    }
    let bound = snapshot.memo_str("session").is_some_and(|digest| {
        keys.verify_digest("session", session_token(scope).as_bytes(), digest)
    });
    if !bound {
        return Err(refused(
            419,
            "the page belongs to another session, or to one that ended",
        ));
    }
    let issued = snapshot
        .memo_u64("issued")
        .ok_or_else(|| refused(419, "the snapshot has no time"))?;
    let lifetime = config.snapshot_lifetime().as_secs();
    if now_seconds().saturating_sub(issued) > lifetime {
        return Err(refused(419, "the page has expired"));
    }
    let registration = Registry::get()
        .find(snapshot.name().unwrap_or_default())
        .ok_or_else(|| refused(419, "the snapshot names a component that doesn't exist"))?;
    if let Some(request) = scope.request()
        && snapshot.memo_str("origin") != Some(request.origin().as_str())
    {
        return Err(refused(404, "the snapshot belongs to another site"));
    }
    if !scope.first_sight(id) {
        return Err(refused(400, "the update carries the same component twice"));
    }
    Ok((snapshot, registration))
}

/// Brings a component back from its snapshot, applies the browser's updates and calls, renders
/// it, and returns its new snapshot and effects.
pub(crate) async fn update(
    update: ComponentUpdate,
    scope: &Arc<Scope>,
    keys: &Keys,
) -> laravel::Result<Value> {
    let config = LivewireConfig::current();
    let (snapshot, registration) = verified_snapshot(&update.snapshot, keys, scope, &config)?;
    let origin = Origin::of_snapshot(&snapshot);
    crate::persistent::pass(&origin, scope).await?;

    let mut component = registration.create();
    let frame = Frame::new(
        snapshot.id().unwrap_or_default().to_owned(),
        registration.name(),
        ErrorBag::from_map(snapshot.errors()),
    );
    frame
        .run(update_in_frame(
            &mut *component,
            registration,
            &frame,
            snapshot,
            update,
            scope,
            origin,
        ))
        .await
}

impl Attempt {
    /// Adds a path that the request changes, as the browser names it. `removes` says that the
    /// change takes the item at the path out of its list.
    fn add_update(&mut self, registration: &'static Registration, path: String, removes: bool) {
        // Under the field's name too, where Rust has another: `authorize` may ask by either...
        let (root, rest) = path
            .split_once('.')
            .map_or((path.as_str(), None), |(root, rest)| (root, Some(rest)));
        let field = registration.field(root);
        if field != root {
            let renamed = match rest {
                Some(rest) => format!("{field}.{rest}"),
                None => field.to_owned(),
            };
            if removes {
                self.removals.push(renamed.clone());
            }
            self.field_updates.push(renamed);
        }
        if removes {
            self.removals.push(path.clone());
        }
        self.updates.push(path);
    }
}

/// What the browser asks of a component in one request, for its `authorize` hook: the paths it
/// changes, the actions it calls and the events it sends, with the methods the events run.
fn attempt_of(update: &ComponentUpdate, registration: &'static Registration) -> Attempt {
    let info = registration.info();
    let mut attempt = Attempt::default();
    for (path, value) in &update.updates {
        let removes = value.as_str() == Some(REMOVAL);
        attempt.add_update(registration, path.clone(), removes);
    }
    for call in &update.calls {
        if call.method == "__dispatch" {
            if let Some(Value::String(event)) = call.params.first() {
                attempt.events.push(event.clone());
                for method in info.listeners_of(event) {
                    if !attempt.calls.iter().any(|call| call == method) {
                        attempt.calls.push(method.to_owned());
                    }
                }
            }
        } else if !attempt.calls.contains(&call.method) {
            attempt.calls.push(call.method.clone());
        }
    }
    for call in &attempt.calls {
        let method = registration.method(call);
        if method != call {
            attempt.methods.push(method.to_owned());
        }
    }
    attempt
}

async fn update_in_frame(
    component: &mut dyn AnyComponent,
    registration: &'static Registration,
    frame: &Arc<Frame>,
    snapshot: Snapshot,
    update: ComponentUpdate,
    scope: &Arc<Scope>,
    origin: Origin,
) -> laravel::Result<Value> {
    let info = registration.info();
    component.hydrate_properties(&snapshot.data).await?;
    // `authorize` sees the state the browser sent back, with its models read again, and decides
    // before any hook runs...
    authorize(component, attempt_of(&update, registration)).await?;
    component.hook(Hook::Boot).await?;
    component.hook(Hook::Hydrate).await?;
    component.hook(Hook::Booted).await?;

    apply_updates(component, registration, frame, update.updates).await?;

    let mut returns = Vec::with_capacity(update.calls.len());
    for call in update.calls {
        if call
            .params
            .iter()
            .any(|param| value::contains_model(param) || value::depth(param) > MAX_INPUT_DEPTH)
        {
            return Err(refused(
                400,
                "an argument nests too deeply or names a model as the server keeps it",
            ));
        }
        let (methods, arguments) = if call.method == "__dispatch" {
            let [Value::String(event), detail] = call.params.as_slice() else {
                return Err(refused(400, "an event needs its name and its parameters"));
            };
            let methods: Vec<&'static str> = info.listeners_of(event).collect();
            if methods.is_empty() {
                return Err(refused(
                    404,
                    format!("`{}` doesn't listen to `{event}`", registration.name()),
                ));
            }
            let arguments = match detail {
                Value::Object(named) => Arguments::Named(named.clone()),
                Value::Array(items) => Arguments::Positional(items.clone()),
                Value::Null => Arguments::Named(Map::new()),
                other => Arguments::Positional(vec![other.clone()]),
            };
            (methods, arguments)
        } else {
            let method = info
                .actions
                .iter()
                .find(|action| **action == call.method)
                .ok_or_else(|| {
                    refused(
                        404,
                        format!(
                            "`{}` isn't an action of the `{}` component",
                            call.method,
                            registration.name()
                        ),
                    )
                })?;
            (vec![*method], Arguments::Positional(call.params))
        };
        let args = match &arguments {
            Arguments::Named(named) => Args::Named(named),
            Arguments::Positional(items) => Args::Positional(items),
        };
        let mut returned = Value::Null;
        for method in methods {
            let result = component.call(method, args).await;
            let value = guard(component, frame, result).await?;
            returned = value.unwrap_or(Value::Null);
            if info.renderless.contains(&method) {
                frame.state().skip_render = true;
            }
        }
        returns.push(returned);
        refuse_unsafe_redirect(frame)?;
    }

    let previous = Previous {
        children: snapshot.children().unwrap_or_default(),
        mounts: snapshot.mounts(),
    };
    let rendered = render(component, registration, frame, &previous, scope, &origin).await?;
    component.hook(Hook::Dehydrate).await?;
    refuse_unsafe_redirect(frame)?;

    if frame.state().redirect.is_some() {
        scope.mark_redirected();
    }
    let (html, kept) = match rendered {
        Some((html, children, mounts)) => (Some(html), Previous { children, mounts }),
        None => (None, previous),
    };
    let new_snapshot = crate::lifecycle::snapshot(
        component,
        registration,
        frame,
        &kept,
        snapshot.parent().as_ref(),
        &origin,
        scope,
    )?;
    let effects = effects(frame, registration, false, html, Some(returns));

    let mut response = Map::new();
    response.insert("snapshot".to_owned(), Value::String(new_snapshot.encode()));
    response.insert("effects".to_owned(), Value::Object(effects));
    Ok(Value::Object(response))
}

/// Applies the browser's updates in order. A value that doesn't fit its property goes in the
/// error bag and leaves the property as it was. The `updated` hooks and validation run once
/// every update is applied, as in Livewire.
async fn apply_updates(
    component: &mut dyn AnyComponent,
    registration: &'static Registration,
    frame: &Arc<Frame>,
    updates: Vec<(String, Value)>,
) -> laravel::Result<()> {
    let tombstone = Value::String(format!(
        "\u{0}livewire-removed-{}",
        laravel::str::random(24)
    ));
    let mut trees: IndexMap<String, Value> = IndexMap::new();
    let mut applied: Vec<(String, String, Option<String>, Value)> = Vec::new();

    for (path, value) in updates {
        let segments =
            value::segments(&path).ok_or_else(|| refused(400, "a property path is malformed"))?;
        if segments.contains(&value::MODEL_MARKER) {
            return Err(refused(
                419,
                "the browser can't name a model as the server keeps it",
            ));
        }
        let root = segments[0].to_owned();
        let property = registration.property(&root).ok_or_else(|| {
            refused(
                404,
                format!("`{}` has no public property `{root}`", registration.name()),
            )
        })?;
        if property.locked {
            return Err(refused(419, format!("the `{root}` property is locked")));
        }
        if component.is_model_property(&root) {
            return Err(refused(
                419,
                format!("the browser can't change the `{root}` model"),
            ));
        }
        if segments.len() == 1 && value.as_str() == Some(REMOVAL) {
            return Err(refused(400, format!("`{root}` can't be removed")));
        }
        if value::depth(&value) > MAX_INPUT_DEPTH {
            return Err(refused(
                400,
                format!("the value for `{root}` nests more than {MAX_INPUT_DEPTH} levels deep"),
            ));
        }
        if value::contains_model(&value) {
            return Err(refused(
                419,
                "the browser can't send a model as the server keeps it",
            ));
        }
        let key = (segments.len() > 1).then(|| segments[1..].join("."));

        let tree = match trees.get(&root) {
            Some(tree) => tree.clone(),
            None => component
                .get_property(&root)
                .ok_or_else(|| refused(404, format!("no public property `{root}`")))??,
        };
        if value::touches_model(&tree, &segments[1..]) {
            return Err(refused(
                419,
                format!("the browser can't change the model in `{path}`"),
            ));
        }

        let result = component
            .hook(Hook::Updating {
                path: &path,
                value: &value,
            })
            .await;
        if guard(component, frame, result).await?.is_none() {
            continue;
        }
        let result = component
            .hook(Hook::UpdatingProperty {
                property: registration.field(&root),
                value: &value,
                key: key.as_deref(),
            })
            .await;
        if guard(component, frame, result).await?.is_none() {
            continue;
        }

        let tree_depth = value::depth(&tree);
        let before = tree.clone();
        let mut candidate = tree;
        if let Err(error) =
            value::set_path(&mut candidate, &segments[1..], value.clone(), &tombstone)
        {
            let mut state = frame.state();
            state.errors.forget(&path);
            state.errors.add(
                path.clone(),
                format!("The {} field is invalid ({error}).", value::words(&path)),
            );
            continue;
        }
        let compacted = value::compact(&candidate, &tombstone);
        if value::makes_marker(&before, &compacted) {
            return Err(refused(
                419,
                format!("`{path}` would make a model the server never kept"),
            ));
        }
        if value::depth(&compacted) > MAX_INPUT_DEPTH.max(tree_depth) {
            return Err(refused(
                400,
                format!("`{path}` would nest more than {MAX_INPUT_DEPTH} levels deep"),
            ));
        }
        match component.set_property(&root, compacted).await {
            Ok(()) => {
                trees.insert(root.clone(), candidate);
                frame.state().errors.forget(&path);
                applied.push((path, root, key, value));
            }
            Err(InputError::Invalid(invalid)) => {
                let mut state = frame.state();
                state.errors.forget(&path);
                state.errors.add(path.clone(), invalid.message(&path));
            }
            Err(InputError::Unknown(_)) => {
                return Err(refused(404, format!("no public property `{root}`")));
            }
            Err(InputError::Failed(error)) => return Err(error),
        }
    }

    for (index, (path, root, key, value)) in applied.iter().enumerate() {
        let result = component.hook(Hook::Updated { path, value }).await;
        guard(component, frame, result).await?;
        let result = component
            .hook(Hook::UpdatedProperty {
                property: registration.field(root),
                value,
                key: key.as_deref(),
            })
            .await;
        guard(component, frame, result).await?;
        // A property's rules run once in a request, after the last change to the property, for
        // every path of it that the request changed: however often the page changes a
        // property, its rules, which may ask the database, don't run more often...
        let last_of_its_property = !applied[index + 1..]
            .iter()
            .any(|(_, later, _, _)| later == root);
        if last_of_its_property
            && registration
                .property(root)
                .is_some_and(|property| property.validated)
        {
            let fields: Vec<&str> = applied
                .iter()
                .filter(|(_, changed, _, _)| changed == root)
                .map(|(path, _, _, _)| path.as_str())
                .collect();
            let result = only(frame, &fields, component.validate_property(root).await);
            guard(component, frame, result).await?;
        }
    }
    Ok(())
}

/// The error bag after checking some fields: their new messages, the other fields' old ones.
/// The fields are paths the browser changed, so a `*` in them is a key like any other.
pub(crate) fn only(
    frame: &Frame,
    fields: &[&str],
    result: Result<(), ValidationError>,
) -> laravel::Result<()> {
    checked(frame, fields, within, result)
}

/// [`only`] for the field that code gave `validate_only`, where a `*` matches any one segment,
/// as in `items.*.name`.
pub(crate) fn only_matching(
    frame: &Frame,
    field: &str,
    result: Result<(), ValidationError>,
) -> laravel::Result<()> {
    checked(frame, &[field], within_pattern, result)
}

fn checked(
    frame: &Frame,
    fields: &[&str],
    names: fn(&str, &str) -> bool,
    result: Result<(), ValidationError>,
) -> laravel::Result<()> {
    let found = match result {
        Ok(()) => ErrorBag::new(),
        Err(ValidationError::Invalid(invalid)) => ErrorBag::from_invalid(&invalid),
        Err(ValidationError::Failed(error)) => return Err(error),
    };
    let mut errors = frame.state().errors.clone();
    for field in fields {
        errors.forget_where(|key| names(field, key));
    }
    let mut failed = false;
    for (key, messages) in found.iter() {
        if fields.iter().any(|field| names(field, key)) {
            failed = true;
            for message in messages {
                errors.add(key, message.clone());
            }
        }
    }
    if failed {
        let invalid: InvalidInput = errors.to_invalid();
        return Err(invalid.into());
    }
    frame.state().errors = errors;
    Ok(())
}

/// What an action, listener or hook returned: a validation failure fills the error bag and lets
/// the request go on, as does an error the `exception` hook handles. `None` when it failed.
async fn guard<T>(
    component: &mut dyn AnyComponent,
    frame: &Frame,
    result: laravel::Result<T>,
) -> laravel::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) => {
            if let Some(invalid) = error.downcast_ref::<InvalidInput>() {
                // A method names a field as Rust does, as `invalid!(table_search => ..)` must:
                // the bag holds it under the name the browser and the template know...
                let fields = Registry::get()
                    .find(frame.name)
                    .map_or(&[][..], Registration::fields);
                frame.state().errors = ErrorBag::from_invalid(invalid)
                    .renamed(|field| crate::component::wire_path(fields, field).into_owned());
                return Ok(None);
            }
            if error.downcast_ref::<crate::errors::Refused>().is_some()
                || redirect_of(&error).is_some()
            {
                return Err(error);
            }
            match component.hook(Hook::Exception(&error)).await? {
                HookOutcome::Handled(true) => Ok(None),
                _ => Err(error),
            }
        }
    }
}
