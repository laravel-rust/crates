//! Running a step: finding elements in the page, acting on them, and waiting for what follows.

use std::sync::Arc;
use std::time::{Duration, Instant};

use chromiumoxide::cdp::browser_protocol::dom::DescribeNodeParams;
use chromiumoxide::cdp::browser_protocol::input::{
    DispatchKeyEventParams, DispatchKeyEventType, DispatchMouseEventParams, DispatchMouseEventType,
    MouseButton,
};
use chromiumoxide::cdp::browser_protocol::page::{
    GetNavigationHistoryParams, NavigateToHistoryEntryParams, ReloadParams,
};
use chromiumoxide::cdp::js_protocol::runtime::{
    EvaluateParams, ExceptionDetails, ExecutionContextId, RemoteObjectId,
};
use futures::future::BoxFuture;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use crate::error::{Error, Result};
use crate::js;
use crate::keys::{Key, Stroke};
use crate::scope::Scope;
use crate::window::Window;

/// How often a wait looks again.
const INTERVAL: Duration = Duration::from_millis(100);

/// How long a page may take to load.
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);

/// A step at work: the browser, where in the page it looks, and how long its waits wait.
pub(crate) struct Run {
    pub(crate) window: Arc<Window>,
    pub(crate) scope: Scope,
    pub(crate) wait: Duration,
    frame: OnceCell<FrameContext>,
}

/// Where the scope's iframe is: the context to evaluate in, and where its viewport starts in
/// the window's.
#[derive(Debug, Clone, Copy, Default)]
struct FrameContext {
    context: Option<ExecutionContextId>,
    offset: (f64, f64),
}

/// What evaluating an expression gave.
enum Outcome {
    Value(Value),
    /// A JavaScript dialog opened, so the page stopped before it answered.
    Dialog,
}

/// A place to click an element, from the page.
#[derive(Debug, Deserialize)]
pub(crate) struct Point {
    #[serde(default)]
    pub(crate) x: f64,
    #[serde(default)]
    pub(crate) y: f64,
    #[serde(default)]
    pub(crate) hidden: bool,
    pub(crate) covered: Option<String>,
}

/// Where the page's navigation events were before an action: the number of the last one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Marker {
    seq: u64,
}

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Button {
    Left,
    Right,
}

impl Button {
    const fn cdp(self) -> MouseButton {
        match self {
            Self::Left => MouseButton::Left,
            Self::Right => MouseButton::Right,
        }
    }

    const fn bits(self) -> i64 {
        match self {
            Self::Left => 1,
            Self::Right => 2,
        }
    }
}

/// `value` quoted for a CSS attribute selector.
pub(crate) fn quote(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
}

/// The selectors Dusk tries for a field one types in.
pub(crate) fn typing(field: &str) -> Vec<String> {
    let name = quote(field);
    vec![
        format!("input[name='{name}']"),
        format!("textarea[name='{name}']"),
        field.to_owned(),
    ]
}

/// The selectors Dusk tries for any form field.
pub(crate) fn field(field: &str) -> Vec<String> {
    let name = quote(field);
    vec![
        format!("input[name='{name}']"),
        format!("textarea[name='{name}']"),
        format!("select[name='{name}']"),
        format!("button[name='{name}']"),
        field.to_owned(),
    ]
}

/// The selectors Dusk tries for a select field.
pub(crate) fn selection(field: &str) -> Vec<String> {
    vec![format!("select[name='{}']", quote(field)), field.to_owned()]
}

/// The selectors Dusk tries for a radio button.
pub(crate) fn radio(field: &str, value: &str) -> Vec<String> {
    vec![
        format!(
            "input[type=radio][name='{}'][value='{}']",
            quote(field),
            quote(value)
        ),
        field.to_owned(),
    ]
}

/// The selectors Dusk tries for a checkbox.
pub(crate) fn checkbox(field: &str, value: Option<&str>) -> Vec<String> {
    let mut selector = format!("input[type=checkbox][name='{}']", quote(field));
    if let Some(value) = value {
        selector.push_str(&format!("[value='{}']", quote(value)));
    }
    vec![selector, field.to_owned()]
}

/// The selectors Dusk tries for a file input.
pub(crate) fn attachment(field: &str) -> Vec<String> {
    vec![
        format!("input[type=file][name='{}']", quote(field)),
        field.to_owned(),
    ]
}

/// The selectors Dusk tries for a button before it looks at buttons' values and text.
pub(crate) fn button(button: &str) -> Vec<String> {
    let name = quote(button);
    vec![
        button.to_owned(),
        format!("input[type=submit][name='{name}']"),
        format!("input[type=button][value='{name}']"),
        format!("button[name='{name}']"),
    ]
}

/// A JavaScript exception, as a message.
fn exception(details: &ExceptionDetails) -> String {
    details
        .exception
        .as_ref()
        .and_then(|exception| exception.description.clone())
        .map(|description| description.lines().next().unwrap_or_default().to_owned())
        .unwrap_or_else(|| details.text.clone())
}

/// Whether a value from JavaScript counts as true.
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number
            .as_f64()
            .is_some_and(|number| number != 0.0 && !number.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

impl Run {
    pub(crate) fn new(window: Arc<Window>, scope: Scope, wait: Duration) -> Self {
        Self {
            window,
            scope,
            wait,
            frame: OnceCell::new(),
        }
    }

    /// How many seconds this step's waits wait, for messages.
    pub(crate) fn seconds(&self) -> String {
        let seconds = self.wait.as_secs_f64();
        if seconds.fract() == 0.0 {
            format!("{}", self.wait.as_secs())
        } else {
            format!("{seconds}")
        }
    }

    /// The page's shortcuts, then the ones for every page.
    fn page_elements(&self) -> Vec<(String, String)> {
        let mut elements = self.window.settings().page_elements.clone();
        elements.extend(self.window.config.elements.iter().cloned());
        elements
    }

    /// `selector` as CSS in this step's scope.
    pub(crate) fn css(&self, selector: &str) -> String {
        self.scope.format(
            selector,
            &self.page_elements(),
            &self.window.config.selector_attribute,
        )
    }

    /// The CSS of the scope's own element, such as `body` or `body .modal`.
    pub(crate) fn root(&self) -> String {
        self.scope.root(
            &self.page_elements(),
            &self.window.config.selector_attribute,
        )
    }

    /// The candidates the page's `dusk.first` takes.
    pub(crate) fn candidates(&self, selectors: &[String]) -> Value {
        Value::Array(
            selectors
                .iter()
                .map(|selector| json!({ "raw": selector, "css": self.css(selector) }))
                .collect(),
        )
    }

    /// The URL `path` is at: the path on the server Dusk started, or `path` itself when it is
    /// a whole URL.
    pub(crate) fn url(&self, path: &str) -> String {
        if path.starts_with("http://") || path.starts_with("https://") || path.starts_with("about:")
        {
            return path.to_owned();
        }
        let base = self.window.server.base_url().as_str().trim_end_matches('/');
        format!("{base}/{}", path.trim_start_matches('/'))
    }

    /// Fail when a JavaScript dialog is open, since the page can't run scripts until it closes.
    pub(crate) fn ensure_no_dialog(&self) -> Result<()> {
        match self.window.dialog() {
            Some(dialog) => Err(Error::failed(format!(
                "A JavaScript {} is open: \"{}\". Accept it or dismiss it first.",
                dialog.kind, dialog.message
            ))),
            None => Ok(()),
        }
    }

    /// Wait until a JavaScript dialog opens.
    async fn until_dialog(&self) {
        loop {
            if self.window.dialog().is_some() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Evaluate `expression` in `context`, or until a dialog opens.
    async fn evaluate_in(
        &self,
        context: Option<ExecutionContextId>,
        expression: String,
    ) -> Result<Outcome> {
        if self.window.dialog().is_some() {
            return Ok(Outcome::Dialog);
        }

        let mut params = EvaluateParams::new(expression);
        params.await_promise = Some(true);
        params.return_by_value = Some(true);
        params.context_id = context;

        let response = tokio::select! {
            response = self.window.page.execute(params) => response?,
            () = self.until_dialog() => return Ok(Outcome::Dialog),
        };
        if let Some(details) = &response.result.exception_details {
            return Err(Error::Chrome(format!(
                "JavaScript failed: {}",
                exception(details)
            )));
        }

        Ok(Outcome::Value(
            response.result.result.value.clone().unwrap_or(Value::Null),
        ))
    }

    /// The scope's frame, found once per step.
    async fn frame(&self) -> Result<FrameContext> {
        self.frame
            .get_or_try_init(|| async {
                let mut frame = FrameContext::default();
                let page = self.page_elements();
                for iframe in self.scope.frames() {
                    let css = iframe.outer.format(
                        &iframe.raw,
                        &page,
                        &self.window.config.selector_attribute,
                    );
                    frame = self.enter(frame, &iframe.raw, &css).await?;
                }
                Ok::<_, Error>(frame)
            })
            .await
            .copied()
    }

    /// The context and offset of the iframe at `css` in `outer`.
    async fn enter(&self, outer: FrameContext, raw: &str, css: &str) -> Result<FrameContext> {
        let expression = js::call(
            "const frame = dusk.one(args.frame);\n  if (!frame) return null;\n  frame.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' });\n  const rect = frame.getBoundingClientRect();\n  return [rect.left + frame.clientLeft, rect.top + frame.clientTop];",
            &json!({ "frame": { "raw": raw, "css": css } }),
        );
        let Outcome::Value(position) = self.evaluate_in(outer.context, expression).await? else {
            return Err(self.dialog_error());
        };
        let Some([left, top]) = serde_json::from_value::<Option<[f64; 2]>>(position)
            .ok()
            .flatten()
        else {
            return Err(Error::failed(format!("Unable to locate iframe [{css}].")));
        };

        let object = self
            .object_in(
                outer.context,
                js::call(
                    "return dusk.one(args.frame);",
                    &json!({ "frame": { "raw": raw, "css": css } }),
                ),
            )
            .await?
            .ok_or_else(|| Error::failed(format!("Unable to locate iframe [{css}].")))?;
        let describe = DescribeNodeParams {
            object_id: Some(object),
            ..DescribeNodeParams::default()
        };
        let node = self.window.page.execute(describe).await?.result.node;
        let frame_id = node
            .frame_id
            .ok_or_else(|| Error::failed(format!("The element [{css}] isn't an iframe.")))?;

        let mut context = None;
        for _ in 0..50 {
            context = self
                .window
                .page
                .frame_execution_context(frame_id.clone())
                .await?;
            if context.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let context =
            context.ok_or_else(|| Error::failed(format!("The iframe [{css}] hasn't loaded.")))?;

        Ok(FrameContext {
            context: Some(context),
            offset: (outer.offset.0 + left, outer.offset.1 + top),
        })
    }

    fn dialog_error(&self) -> Error {
        self.ensure_no_dialog()
            .err()
            .unwrap_or_else(|| Error::failed("A JavaScript dialog opened."))
    }

    /// Evaluate `expression` in the scope's frame. Fails when a dialog is or becomes open.
    pub(crate) async fn evaluate(&self, expression: String) -> Result<Value> {
        self.ensure_no_dialog()?;
        let frame = self.frame().await?;
        match self.evaluate_in(frame.context, expression).await? {
            Outcome::Value(value) => Ok(value),
            Outcome::Dialog => Err(self.dialog_error()),
        }
    }

    /// Evaluate `expression` in the scope's frame. Returns `None` when a dialog opened, which
    /// the expression may well have done on purpose.
    pub(crate) async fn evaluate_or_dialog(&self, expression: String) -> Result<Option<Value>> {
        self.ensure_no_dialog()?;
        let frame = self.frame().await?;
        match self.evaluate_in(frame.context, expression).await? {
            Outcome::Value(value) => Ok(Some(value)),
            Outcome::Dialog => Ok(None),
        }
    }

    /// Run `body` with the helpers in the scope's frame.
    pub(crate) async fn call(&self, body: &str, args: &Value) -> Result<Value> {
        self.evaluate(js::call(body, args)).await
    }

    /// Run `body` with the first element of `selectors` as `element`. `None` when no element
    /// matches.
    pub(crate) async fn with_element<T: DeserializeOwned>(
        &self,
        selectors: &[String],
        body: &str,
        args: Value,
    ) -> Result<Option<T>> {
        let mut args = args;
        args["candidates"] = self.candidates(selectors);
        let body = format!(
            "const element = dusk.first(args.candidates);\n  if (!element) return {{ found: false }};\n  return {{ found: true, value: await (async () => {{ {body} }})() }};"
        );
        let answer = self.call(&body, &args).await?;
        if answer["found"] != Value::Bool(true) {
            return Ok(None);
        }

        serde_json::from_value(answer["value"].clone())
            .map(Some)
            .map_err(|error| Error::Chrome(format!("the page answered unexpectedly: {error}")))
    }

    /// The page's object for the first element of `selectors`.
    pub(crate) async fn element_object(
        &self,
        selectors: &[String],
    ) -> Result<Option<RemoteObjectId>> {
        let frame = self.frame().await?;
        let expression = js::call(
            "return dusk.first(args.candidates);",
            &json!({ "candidates": self.candidates(selectors) }),
        );
        self.object_in(frame.context, expression).await
    }

    async fn object_in(
        &self,
        context: Option<ExecutionContextId>,
        expression: String,
    ) -> Result<Option<RemoteObjectId>> {
        self.ensure_no_dialog()?;
        let mut params = EvaluateParams::new(expression);
        params.await_promise = Some(true);
        params.return_by_value = Some(false);
        params.context_id = context;
        let response = self.window.page.execute(params).await?;
        if let Some(details) = &response.result.exception_details {
            return Err(Error::Chrome(format!(
                "JavaScript failed: {}",
                exception(details)
            )));
        }

        Ok(response.result.result.object_id.clone())
    }

    /// Where the page's navigations are, before an action.
    pub(crate) fn started(&self) -> Marker {
        Marker {
            seq: self.window.pump().seq,
        }
    }

    /// After an action: when it started a navigation, such as a form's or a link's, wait for
    /// the new page to finish loading, as WebDriver does before its next command.
    pub(crate) async fn settle(&self, before: Marker) -> Result<()> {
        if self.window.dialog().is_some() {
            return Ok(());
        }
        // Input reaches the page before its next animation frame, and a form's submission is a
        // task of its own, so once a frame and a task have passed, the page has asked for the
        // navigation the action started. A plain round trip after that lets Chrome report it.
        let barrier = "new Promise((resolve) => requestAnimationFrame(() => setTimeout(() => resolve(1), 0)))";
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            self.evaluate_in(None, barrier.to_owned()),
        )
        .await;
        let _ = self.evaluate_in(None, "1".to_owned()).await;

        let requested = {
            let state = self.window.pump();
            state.requested > before.seq || state.started > before.seq
        };
        if !requested {
            return Ok(());
        }

        self.until_loaded(before, None, Duration::from_secs(5))
            .await
    }

    /// Wait until the document `loader` loads has committed and finished loading. Without a
    /// loader, wait for the first document that commits after `after`, giving a navigation
    /// `start` to commit before deciding it didn't happen, such as a download. Then wait for a
    /// frame, since a window doesn't take input before a new page has drawn itself.
    async fn until_loaded(
        &self,
        after: Marker,
        loader: Option<&str>,
        start: Duration,
    ) -> Result<()> {
        let started_at = Instant::now();
        let deadline = started_at + LOAD_TIMEOUT;

        loop {
            {
                let state = self.window.pump();
                if state.dialog.is_some() {
                    return Ok(());
                }
                let committed = match loader {
                    Some(loader) => state.committed(loader).is_some(),
                    None => state.commits.iter().any(|(_, seq)| *seq > after.seq),
                };
                if committed {
                    break;
                }
                if loader.is_none() {
                    // Moving within the page loads nothing.
                    if state.within > after.seq {
                        return Ok(());
                    }
                    // A navigation that started and stopped without a new document was a
                    // download, an empty response, or was cancelled.
                    if state.started > after.seq && state.stopped > state.started {
                        return Ok(());
                    }
                    if state.started <= after.seq && Instant::now() >= started_at + start {
                        return Ok(());
                    }
                }
            }
            if Instant::now() >= deadline {
                return Err(self.not_loaded().await);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        // The new document is the page's now, so the page itself says when it has loaded.
        loop {
            match self
                .evaluate_in(None, "document.readyState".to_owned())
                .await
            {
                Ok(Outcome::Dialog) => return Ok(()),
                Ok(Outcome::Value(state)) if state == "complete" => break,
                _ => {}
            }
            if Instant::now() >= deadline {
                return Err(self.not_loaded().await);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let painted = "new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve(1))))";
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            self.evaluate_in(None, painted.to_owned()),
        )
        .await;
        Ok(())
    }

    /// The error for a page that took too long to load.
    async fn not_loaded(&self) -> Error {
        let url = self
            .window
            .page
            .url()
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        Error::failed(format!(
            "The page [{url}] didn't finish loading within {} seconds.",
            LOAD_TIMEOUT.as_secs()
        ))
    }

    /// Open `url` and wait for it to load, as WebDriver's "navigate to" does.
    ///
    /// `Page.navigate` goes to Chrome over a connection of Dusk's own, and Dusk follows the
    /// navigation from the page's events: chromiumoxide answers only once it has seen the page's
    /// `load`, and when it misses that, only when the request times out (see
    /// [`crate::devtools`]). A visit of a part of the same page waits until the page has moved
    /// there; one of an empty `204` answer or of a file to save goes on at once.
    pub(crate) async fn navigate(&self, url: &str) -> Result<()> {
        self.ensure_no_dialog()?;
        let before = self.started();

        let page = self.window.page_ws_url();
        let target = url.to_owned();
        let command = tokio::task::spawn_blocking(move || {
            crate::devtools::navigate(&page, &target, LOAD_TIMEOUT)
        });
        let returns = tokio::select! {
            returns = command => returns
                .map_err(|error| Error::Chrome(error.to_string()))?
                .map_err(|error| Error::failed(format!("Chrome couldn't open [{url}]: {error}.")))?,
            () = self.until_dialog() => return Ok(()),
        };
        if let Some(error) = returns
            .error_text
            .as_deref()
            .filter(|error| !error.is_empty())
        {
            // A download or a `204` stops the navigation, and the page stays where it was.
            if error == "net::ERR_ABORTED" {
                return Ok(());
            }
            return Err(Error::failed(format!(
                "Chrome couldn't open [{url}]: {error}."
            )));
        }
        // A visit of a part of the same page loads no new document. Chrome answers it as soon
        // as it has asked the page to move, before the page has moved and before Chrome's
        // history has the new address, so wait until the page reports the move. The page
        // reports it after it has told Chrome, so the steps after the visit see the new address.
        let Some(loader) = returns.loader_id else {
            return self
                .until_loaded(before, None, Duration::from_secs(5))
                .await;
        };

        self.until_loaded(before, Some(&loader), LOAD_TIMEOUT).await
    }

    /// Go `delta` entries back or forward in the history.
    pub(crate) async fn history(&self, delta: i64) -> Result<()> {
        self.ensure_no_dialog()?;
        let history = self
            .window
            .page
            .execute(GetNavigationHistoryParams::default())
            .await?
            .result;
        let Ok(index) = usize::try_from(history.current_index + delta) else {
            return Ok(());
        };
        let Some(entry) = history.entries.get(index) else {
            return Ok(());
        };

        let before = self.started();
        self.window
            .page
            .execute(NavigateToHistoryEntryParams::new(entry.id))
            .await?;
        self.until_loaded(before, None, Duration::from_secs(5))
            .await
    }

    /// Load the page again.
    pub(crate) async fn reload(&self) -> Result<()> {
        self.ensure_no_dialog()?;
        let before = self.started();
        tokio::select! {
            response = self.window.page.execute(ReloadParams::default()) => { response?; }
            () = self.until_dialog() => return Ok(()),
        }
        self.until_loaded(before, None, Duration::from_secs(5))
            .await
    }

    /// Send one mouse event. Returns `true` when a dialog opened before Chrome answered.
    async fn mouse_event(
        &self,
        kind: DispatchMouseEventType,
        (x, y): (f64, f64),
        button: Option<Button>,
        clicks: i64,
        modifiers: i64,
    ) -> Result<bool> {
        let mut params = DispatchMouseEventParams::new(kind.clone(), x, y);
        params.modifiers = Some(modifiers);
        params.click_count = Some(clicks);
        params.button = Some(button.map_or(MouseButton::None, Button::cdp));
        params.buttons = Some(match (kind, button) {
            (DispatchMouseEventType::MousePressed, Some(button)) => button.bits(),
            (DispatchMouseEventType::MouseMoved, Some(button)) => button.bits(),
            _ => 0,
        });

        tokio::select! {
            response = self.window.page.execute(params) => { response?; Ok(false) }
            () = self.until_dialog() => Ok(true),
        }
    }

    /// Move the mouse to `point`, in the window's coordinates, with `held` pressed.
    pub(crate) async fn move_mouse(&self, point: (f64, f64), held: Option<Button>) -> Result<()> {
        self.mouse_event(DispatchMouseEventType::MouseMoved, point, held, 0, 0)
            .await?;
        self.window.settings().mouse = point;
        Ok(())
    }

    /// Press a mouse button where the mouse is, or let it go.
    pub(crate) async fn mouse_button(&self, pressed: bool, button: Button) -> Result<()> {
        let point = self.window.settings().mouse;
        let kind = if pressed {
            DispatchMouseEventType::MousePressed
        } else {
            DispatchMouseEventType::MouseReleased
        };
        self.mouse_event(kind, point, Some(button), 1, 0).await?;
        Ok(())
    }

    /// Click at `point`, in the window's coordinates, then wait for what the click loads.
    pub(crate) async fn click_at(
        &self,
        point: (f64, f64),
        button: Button,
        clicks: i64,
        modifiers: i64,
    ) -> Result<()> {
        self.ensure_no_dialog()?;
        let before = self.started();

        self.move_mouse(point, None).await?;
        for count in 1..=clicks {
            if self
                .mouse_event(
                    DispatchMouseEventType::MousePressed,
                    point,
                    Some(button),
                    count,
                    modifiers,
                )
                .await?
                || self
                    .mouse_event(
                        DispatchMouseEventType::MouseReleased,
                        point,
                        Some(button),
                        count,
                        modifiers,
                    )
                    .await?
            {
                break;
            }
        }

        self.settle(before).await
    }

    /// Where to click an element, in the window's coordinates.
    pub(crate) async fn point(&self, point: Point, what: &str) -> Result<(f64, f64)> {
        if point.hidden {
            return Err(Error::failed(format!(
                "{what} isn't visible, so it can't be clicked."
            )));
        }
        if let Some(covered) = point.covered {
            return Err(Error::failed(format!(
                "{what} can't be clicked, because [{covered}] is in front of it."
            )));
        }
        let offset = self.frame().await?.offset;
        Ok((point.x + offset.0, point.y + offset.1))
    }

    /// Where to click the first element of `selectors`, in the window's coordinates.
    pub(crate) async fn element_point(
        &self,
        selectors: &[String],
        what: &str,
    ) -> Result<(f64, f64)> {
        let point: Point = self
            .with_element(selectors, "return dusk.point(element);", json!({}))
            .await?
            .ok_or_else(|| Error::failed(format!("Unable to locate {what}.")))?;
        self.point(point, what).await
    }

    /// Send keystrokes to whatever has the focus, then wait for what they load.
    pub(crate) async fn keystrokes(&self, strokes: &[Stroke]) -> Result<()> {
        self.ensure_no_dialog()?;
        let before = self.started();

        for stroke in strokes {
            let mut held = self.window.settings().held;
            let (kind, key) = match stroke {
                Stroke::Down(key) => {
                    held |= key.modifier;
                    let kind = if key.text.is_some() {
                        DispatchKeyEventType::KeyDown
                    } else {
                        DispatchKeyEventType::RawKeyDown
                    };
                    (kind, key)
                }
                Stroke::Up(key) => (DispatchKeyEventType::KeyUp, key),
            };
            let params = key_event(kind, key, held);
            if let Stroke::Up(key) = stroke {
                held &= !key.modifier;
            }
            self.window.settings().held = held;

            let dialog = tokio::select! {
                response = self.window.page.execute(params) => { response?; false }
                () = self.until_dialog() => true,
            };
            if dialog {
                break;
            }
        }

        self.settle(before).await
    }

    /// Wait until `check` says yes, looking every 100 milliseconds. A check that fails counts
    /// as no, as in Dusk's `waitUsing`. `%s` in `message` becomes the seconds waited.
    pub(crate) async fn wait_until<'f>(
        &'f self,
        message: String,
        mut check: impl FnMut() -> BoxFuture<'f, Result<bool>> + Send + 'f,
    ) -> Result<()> {
        if self.window.config.pause_before_waiting {
            tokio::time::sleep(INTERVAL).await;
        }
        let deadline = Instant::now() + self.wait;
        loop {
            if matches!(check().await, Ok(true)) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(Error::failed(message.replace("%s", &self.seconds())));
            }
            tokio::time::sleep(INTERVAL).await;
        }
    }
}

/// The key event for `key`, with the modifier keys `held`.
fn key_event(kind: DispatchKeyEventType, key: &Key, held: i64) -> DispatchKeyEventParams {
    let key = key.clone().with_modifiers(held);
    let mut params = DispatchKeyEventParams::new(kind.clone());
    params.modifiers = Some(held);
    params.key = Some(key.key.clone());
    params.code = Some(key.code.clone());
    params.windows_virtual_key_code = Some(key.key_code);
    params.native_virtual_key_code = Some(key.key_code);
    params.location = Some(key.location);
    params.is_keypad = Some(key.location == 3);
    if kind == DispatchKeyEventType::KeyDown {
        params.text.clone_from(&key.text);
        params.unmodified_text.clone_from(&key.text);
    }
    params
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_selectors_follow_dusks_resolver() {
        assert_eq!(
            typing("email"),
            ["input[name='email']", "textarea[name='email']", "email"]
        );
        assert_eq!(
            radio("size", "large"),
            ["input[type=radio][name='size'][value='large']", "size"]
        );
        assert_eq!(
            checkbox("tags[]", Some("rust")),
            [
                "input[type=checkbox][name='tags[]'][value='rust']",
                "tags[]"
            ]
        );
        assert_eq!(typing("o'brien")[0], "input[name='o\\'brien']");
    }

    #[test]
    fn javascript_truthiness() {
        assert!(truthy(&json!(true)));
        assert!(truthy(&json!(1)));
        assert!(truthy(&json!("x")));
        assert!(truthy(&json!([])));
        assert!(!truthy(&json!(0)));
        assert!(!truthy(&json!("")));
        assert!(!truthy(&Value::Null));
    }
}
