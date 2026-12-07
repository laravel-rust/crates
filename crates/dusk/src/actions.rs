//! What steps do in the page: navigate, click, type, choose, wait, and save what the page shows.

use std::path::Path;
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::browser::{
    Bounds, GetWindowForTargetParams, SetWindowBoundsParams, WindowState,
};
use chromiumoxide::cdp::browser_protocol::dom::SetFileInputFilesParams;
use chromiumoxide::cdp::browser_protocol::network::{
    Cookie, CookieParam, DeleteCookiesParams, GetCookiesParams,
};
use chromiumoxide::cdp::browser_protocol::page::{
    CaptureScreenshotFormat, CaptureScreenshotParams, HandleJavaScriptDialogParams, Viewport,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::capture;
use crate::cookies;
use crate::error::{Error, Result};
use crate::js;
use crate::keys::{self, Key, Stroke};
use crate::run::{self, Button, Point, Run};

/// One thing [`Keyboard`](crate::Keyboard) does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KeyboardAction {
    Press(String),
    Release(String),
    Type(String),
    Pause(u64),
}

/// The key a keyboard action names: `{shift}`, `shift`, or a single character.
fn key(name: &str) -> Result<Key> {
    let trimmed = name.trim_start_matches('{').trim_end_matches('}');
    if let Some(key) = Key::named(trimmed) {
        return Ok(key);
    }
    let mut characters = name.chars();
    match (characters.next(), characters.next()) {
        (Some(character), None) => Ok(Key::character(character)),
        _ => Err(Error::failed(format!("There is no key named [{name}]."))),
    }
}

/// A rectangle of the page, from the page.
#[derive(Debug, Deserialize)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Run {
    /// Open `url`, relative to the application unless it is a whole URL.
    pub(crate) async fn visit(&self, url: &str) -> Result<()> {
        self.navigate(&self.url(url)).await
    }

    async fn window_id(&self) -> Result<chromiumoxide::cdp::browser_protocol::browser::WindowId> {
        let params = GetWindowForTargetParams {
            target_id: Some(self.window.page.target_id().clone()),
        };
        Ok(self.window.page.execute(params).await?.result.window_id)
    }

    async fn set_bounds(&self, bounds: Bounds) -> Result<()> {
        let window = self.window_id().await?;
        self.window
            .page
            .execute(SetWindowBoundsParams::new(window, bounds))
            .await?;
        Ok(())
    }

    /// Give the window this size, browser toolbar included.
    pub(crate) async fn resize(&self, width: u32, height: u32) -> Result<()> {
        let normal = Bounds {
            window_state: Some(WindowState::Normal),
            ..Bounds::default()
        };
        self.set_bounds(normal).await?;

        let bounds = Bounds {
            width: Some(i64::from(width)),
            height: Some(i64::from(height)),
            ..Bounds::default()
        };
        self.set_bounds(bounds).await?;
        // Let the page see its new size before the next step looks at it.
        let _ = self
            .evaluate(
                "new Promise((resolve) => requestAnimationFrame(() => resolve(true)))".to_owned(),
            )
            .await;
        Ok(())
    }

    pub(crate) async fn maximize(&self) -> Result<()> {
        let bounds = Bounds {
            window_state: Some(WindowState::Maximized),
            ..Bounds::default()
        };
        self.set_bounds(bounds).await
    }

    pub(crate) async fn move_window(&self, x: i64, y: i64) -> Result<()> {
        let normal = Bounds {
            window_state: Some(WindowState::Normal),
            ..Bounds::default()
        };
        self.set_bounds(normal).await?;

        let bounds = Bounds {
            left: Some(x),
            top: Some(y),
            ..Bounds::default()
        };
        self.set_bounds(bounds).await
    }

    /// Make the window as large as the page, so the whole page shows.
    pub(crate) async fn fit_content(&self) -> Result<()> {
        let sizes: [f64; 6] = serde_json::from_value(
            self.evaluate(
                "(() => { const html = document.documentElement; return [html.scrollWidth, html.scrollHeight, innerWidth, innerHeight, outerWidth, outerHeight]; })()"
                    .to_owned(),
            )
            .await?,
        )
        .map_err(|error| Error::Chrome(error.to_string()))?;
        let [
            width,
            height,
            inner_width,
            inner_height,
            outer_width,
            outer_height,
        ] = sizes;
        if width <= 0.0 || height <= 0.0 {
            return Ok(());
        }
        let size = |content: f64, outer: f64, inner: f64| -> u32 {
            let size = (content + (outer - inner).max(0.0))
                .ceil()
                .clamp(1.0, 16_384.0);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "clamped to a window's size"
            )]
            let size = size as u32;
            size
        };
        self.resize(
            size(width, outer_width, inner_width),
            size(height, outer_height, inner_height),
        )
        .await
    }

    pub(crate) async fn scroll_into_view(&self, selector: &str) -> Result<()> {
        self.with_element::<Value>(
            &[selector.to_owned()],
            "element.scrollIntoView(); return null;",
            json!({}),
        )
        .await?
        .map(|_| ())
        .ok_or_else(|| self.missing(selector))
    }

    pub(crate) async fn scroll_to(&self, selector: &str) -> Result<()> {
        self.with_element::<Value>(
            &[selector.to_owned()],
            "window.scrollTo({ top: element.getBoundingClientRect().top + window.scrollY, behavior: 'instant' }); return null;",
            json!({}),
        )
        .await?
        .map(|_| ())
        .ok_or_else(|| self.missing(selector))
    }

    /// The error for a selector that matched nothing.
    pub(crate) fn missing(&self, selector: &str) -> Error {
        Error::failed(format!(
            "Unable to locate element [{}].",
            self.css(selector)
        ))
    }

    /// A screenshot of the window, or of a part of the page.
    async fn capture(&self, clip: Option<Viewport>) -> Result<Vec<u8>> {
        self.ensure_no_dialog()?;
        let params = CaptureScreenshotParams {
            format: Some(CaptureScreenshotFormat::Png),
            capture_beyond_viewport: Some(clip.is_some()),
            clip,
            ..CaptureScreenshotParams::default()
        };
        let response = self.window.page.execute(params).await?;
        let data: &str = response.result.data.as_ref();
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|error| Error::Chrome(error.to_string()))
    }

    fn save(&self, directory: &Path, name: &str, extension: &str, contents: &[u8]) -> Result<()> {
        let path = self
            .window
            .path(directory)
            .join(format!("{name}.{extension}"));
        if capture::write(&path, contents) {
            Ok(())
        } else {
            Err(Error::failed(format!(
                "The file [{}] couldn't be written.",
                path.display()
            )))
        }
    }

    pub(crate) async fn screenshot(&self, name: &str) -> Result<()> {
        let png = self.capture(None).await?;
        self.save(&self.window.config.screenshots_path, name, "png", &png)
    }

    pub(crate) async fn screenshot_element(&self, selector: &str, name: &str) -> Result<()> {
        let rect: Rect = self
            .with_element(
                &[selector.to_owned()],
                "element.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' }); const rect = element.getBoundingClientRect(); return { x: rect.left + window.scrollX, y: rect.top + window.scrollY, width: rect.width, height: rect.height };",
                json!({}),
            )
            .await?
            .ok_or_else(|| self.missing(selector))?;
        if rect.width <= 0.0 || rect.height <= 0.0 {
            return Err(Error::failed(format!(
                "Element [{}] has no size, so there is nothing to take a screenshot of.",
                self.css(selector)
            )));
        }
        let png = self
            .capture(Some(Viewport {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
                scale: 1.0,
            }))
            .await?;
        self.save(&self.window.config.screenshots_path, name, "png", &png)
    }

    pub(crate) async fn responsive_screenshots(&self, name: &str) -> Result<()> {
        let name = if name.ends_with('/') {
            name.to_owned()
        } else {
            format!("{name}-")
        };
        for (device, size) in &self.window.config.responsive_sizes {
            self.resize(size.width, size.height).await?;
            self.screenshot(&format!("{name}{device}")).await?;
        }
        Ok(())
    }

    pub(crate) fn store_console_log(&self, name: &str) -> Result<()> {
        let console = self.window.console();
        if console.is_empty() {
            return Ok(());
        }
        let log = serde_json::to_string_pretty(&console)
            .map_err(|error| Error::failed(error.to_string()))?;
        self.save(
            &self.window.config.console_path,
            name,
            "log",
            log.as_bytes(),
        )
    }

    pub(crate) async fn store_source(&self, name: &str) -> Result<()> {
        let source = self.source().await?;
        if source.is_empty() {
            return Ok(());
        }
        self.save(
            &self.window.config.source_path,
            name,
            "txt",
            source.as_bytes(),
        )
    }

    /// The page's HTML as it is now.
    pub(crate) async fn source(&self) -> Result<String> {
        Ok(self
            .evaluate(
                "document.documentElement ? document.documentElement.outerHTML : ''".to_owned(),
            )
            .await?
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }

    /// Click the first element `selector` matches that can be clicked, as Dusk's `click` does.
    pub(crate) async fn click(&self, selector: &str) -> Result<()> {
        #[derive(Deserialize)]
        struct Found {
            point: Option<Point>,
            count: usize,
        }

        let found: Found = serde_json::from_value(
            self.call(
                "const elements = /^#[\\w\\-:]+$/.test(args.raw) ? [document.getElementById(args.raw.slice(1))].filter(Boolean) : dusk.all(args.css);\n  let last = null;\n  for (const element of elements) {\n    const point = dusk.point(element);\n    if (!point.hidden && !point.covered) return { point, count: elements.length };\n    last = point;\n  }\n  return { point: last, count: elements.length };",
                &json!({ "raw": selector, "css": self.css(selector) }),
            )
            .await?,
        )
        .map_err(|error| Error::Chrome(error.to_string()))?;

        let Some(point) = found.point.filter(|_| found.count > 0) else {
            return Err(Error::failed(format!(
                "Unable to locate element with selector [{}].",
                self.css(selector)
            )));
        };
        let point = self
            .point(point, &format!("Element [{}]", self.css(selector)))
            .await?;
        self.click_at(point, Button::Left, 1, 0).await
    }

    /// Click the visible link whose text contains `text`.
    pub(crate) async fn click_link(&self, text: &str, element: &str) -> Result<()> {
        let point: Option<Point> = serde_json::from_value(
            self.call(
                "const link = dusk.all(args.css).find((link) => dusk.displayed(link) && (link.textContent || '').includes(args.text));\n  return link ? dusk.point(link) : null;",
                &json!({ "css": self.css(element), "text": text }),
            )
            .await?,
        )
        .map_err(|error| Error::Chrome(error.to_string()))?;
        let point =
            point.ok_or_else(|| Error::failed(format!("Unable to locate link [{text}].")))?;
        let point = self.point(point, &format!("Link [{text}]")).await?;
        self.click_at(point, Button::Left, 1, 0).await
    }

    pub(crate) async fn click_at_point(&self, x: f64, y: f64) -> Result<()> {
        self.click_at((x, y), Button::Left, 1, 0).await
    }

    pub(crate) async fn click_at_xpath(&self, expression: &str) -> Result<()> {
        let point: Option<Point> = serde_json::from_value(
            self.call(
                "let element = null;\n  try { element = document.evaluate(args.expression, document, null, XPathResult.FIRST_ORDERED_NODE_TYPE, null).singleNodeValue; } catch (error) { return null; }\n  return element ? dusk.point(element) : null;",
                &json!({ "expression": expression }),
            )
            .await?,
        )
        .map_err(|error| Error::Chrome(error.to_string()))?;
        let point = point.ok_or_else(|| {
            Error::failed(format!(
                "Unable to locate element with XPath [{expression}]."
            ))
        })?;
        let point = self
            .point(point, &format!("Element [{expression}]"))
            .await?;
        self.click_at(point, Button::Left, 1, 0).await
    }

    /// Click `selector`, or where the mouse is.
    pub(crate) async fn click_with(
        &self,
        selector: Option<&str>,
        button: Button,
        clicks: i64,
        modifiers: i64,
    ) -> Result<()> {
        let point = match selector {
            Some(selector) => {
                self.element_point(
                    &[selector.to_owned()],
                    &format!("element [{}]", self.css(selector)),
                )
                .await?
            }
            None => self.window.settings().mouse,
        };
        self.click_at(point, button, clicks, modifiers).await
    }

    pub(crate) async fn click_and_hold(&self, selector: Option<&str>) -> Result<()> {
        self.ensure_no_dialog()?;
        if let Some(selector) = selector {
            let point = self
                .element_point(
                    &[selector.to_owned()],
                    &format!("element [{}]", self.css(selector)),
                )
                .await?;
            self.move_mouse(point, None).await?;
        }
        self.mouse_button(true, Button::Left).await
    }

    pub(crate) async fn release_mouse(&self) -> Result<()> {
        let before = self.started();
        self.mouse_button(false, Button::Left).await?;
        self.settle(before).await
    }

    pub(crate) async fn mouseover(&self, selector: &str) -> Result<()> {
        self.ensure_no_dialog()?;
        let point = self
            .element_point(
                &[selector.to_owned()],
                &format!("element [{}]", self.css(selector)),
            )
            .await?;
        self.move_mouse(point, None).await
    }

    pub(crate) async fn move_mouse_by(&self, x: f64, y: f64) -> Result<()> {
        self.ensure_no_dialog()?;
        let (left, top) = self.window.settings().mouse;
        self.move_mouse((left + x, top + y), None).await
    }

    /// Press the mouse on `from`, move it to `to` in a few steps, and let go.
    pub(crate) async fn drag_between(&self, from: (f64, f64), to: (f64, f64)) -> Result<()> {
        self.ensure_no_dialog()?;
        let before = self.started();
        self.move_mouse(from, None).await?;
        self.mouse_button(true, Button::Left).await?;
        let steps = 5;
        for step in 1..=steps {
            let progress = f64::from(step) / f64::from(steps);
            let point = (
                from.0 + (to.0 - from.0) * progress,
                from.1 + (to.1 - from.1) * progress,
            );
            self.move_mouse(point, Some(Button::Left)).await?;
        }
        self.mouse_button(false, Button::Left).await?;
        self.settle(before).await
    }

    pub(crate) async fn drag(&self, from: &str, to: &str) -> Result<()> {
        let start = self
            .element_point(&[from.to_owned()], &format!("element [{}]", self.css(from)))
            .await?;
        let end = self
            .element_point(&[to.to_owned()], &format!("element [{}]", self.css(to)))
            .await?;
        self.drag_between(start, end).await
    }

    pub(crate) async fn drag_offset(&self, selector: &str, x: f64, y: f64) -> Result<()> {
        let start = self
            .element_point(
                &[selector.to_owned()],
                &format!("element [{}]", self.css(selector)),
            )
            .await?;
        self.drag_between(start, (start.0 + x, start.1 + y)).await
    }

    /// Set the value of the element `selector` matches, without events, as Dusk's `value` does.
    pub(crate) async fn set_value(&self, selector: &str, value: &str) -> Result<()> {
        self.with_element::<Value>(
            &[selector.to_owned()],
            "dusk.setValue(element, args.value); return null;",
            json!({ "value": value }),
        )
        .await?
        .map(|_| ())
        .ok_or_else(|| self.missing(selector))
    }

    /// Focus the field one types `field` in, clearing it first when asked.
    async fn focus_field(&self, field: &str, clear: bool) -> Result<()> {
        #[derive(Deserialize)]
        struct Focused {
            #[serde(default)]
            hidden: bool,
        }

        let focused: Focused = self
            .with_element(
                &run::typing(field),
                "if (!dusk.displayed(element)) return { hidden: true };\n  if (args.clear) dusk.clear(element); else dusk.focus(element);\n  return {};",
                json!({ "clear": clear }),
            )
            .await?
            .ok_or_else(|| Error::failed(format!("Unable to locate field [{field}].")))?;
        if focused.hidden {
            return Err(Error::failed(format!(
                "Field [{field}] isn't visible, so it can't be typed in."
            )));
        }
        Ok(())
    }

    /// Type `value` in `field`, after clearing it when asked, a key at a time with `pause`
    /// between keys when given.
    pub(crate) async fn type_in(
        &self,
        field: &str,
        value: &str,
        clear: bool,
        pause: Option<Duration>,
    ) -> Result<()> {
        self.focus_field(field, clear).await?;
        match pause {
            None => self.keystrokes(&keys::typing(value)).await,
            Some(pause) => {
                for character in value.chars() {
                    self.keystrokes(&keys::typing(&character.to_string()))
                        .await?;
                    tokio::time::sleep(pause).await;
                }
                Ok(())
            }
        }
    }

    pub(crate) async fn clear(&self, field: &str) -> Result<()> {
        self.focus_field(field, true).await
    }

    /// Choose `values` in the select `field`, or any of its options when `values` is `None`.
    pub(crate) async fn select(&self, field: &str, values: Option<Vec<String>>) -> Result<()> {
        #[derive(Deserialize)]
        struct Selected {
            error: Option<String>,
        }

        let before = self.started();
        let selected: Selected = self
            .with_element(
                &run::selection(field),
                "if (element.tagName !== 'SELECT') return { error: 'not-a-select' };\n  const options = Array.from(element.querySelectorAll('option:not([disabled])'));\n  if (element.multiple) for (const option of element.options) option.selected = false;\n  let chosen = 0;\n  if (args.values === null) {\n    if (options.length) { options[Math.floor(Math.random() * options.length)].selected = true; chosen++; }\n  } else {\n    for (const option of options) {\n      if (args.values.includes(option.value)) { option.selected = true; chosen++; if (!element.multiple) break; }\n    }\n  }\n  if (chosen === 0) return { error: 'no-option' };\n  element.focus();\n  dusk.changed(element);\n  return {};",
                json!({ "values": values }),
            )
            .await?
            .ok_or_else(|| Error::failed(format!("Unable to locate select field [{field}].")))?;

        match selected.error.as_deref() {
            Some("not-a-select") => Err(Error::failed(format!("Field [{field}] isn't a select."))),
            Some(_) => Err(Error::failed(match values {
                Some(values) => format!(
                    "Select field [{field}] has no enabled option with the value [{}].",
                    values.join(", ")
                ),
                None => format!("Select field [{field}] has no enabled options."),
            })),
            None => self.settle(before).await,
        }
    }

    /// Click a checkbox or a radio button unless it is already as wanted.
    async fn toggle(&self, selectors: &[String], what: &str, checked: bool) -> Result<()> {
        #[derive(Deserialize)]
        struct State {
            selected: bool,
            point: Point,
        }

        let state: State = self
            .with_element(
                selectors,
                "return { selected: dusk.selected(element), point: dusk.point(element) };",
                json!({}),
            )
            .await?
            .ok_or_else(|| Error::failed(format!("Unable to locate {what}.")))?;
        if state.selected == checked {
            return Ok(());
        }
        let point = self.point(state.point, &capitalize(what)).await?;
        self.click_at(point, Button::Left, 1, 0).await
    }

    pub(crate) async fn radio(&self, field: &str, value: &str) -> Result<()> {
        self.toggle(
            &run::radio(field, value),
            &format!("radio button [{field}] with the value [{value}]"),
            true,
        )
        .await
    }

    pub(crate) async fn check(
        &self,
        field: &str,
        value: Option<&str>,
        checked: bool,
    ) -> Result<()> {
        self.toggle(
            &run::checkbox(field, value),
            &format!("checkbox [{field}]"),
            checked,
        )
        .await
    }

    /// Choose the file at `path` in the file input `field`.
    pub(crate) async fn attach(&self, field: &str, path: &str) -> Result<()> {
        let file = self.window.path(Path::new(path));
        if !file.is_file() {
            return Err(Error::failed(format!(
                "The file [{}] doesn't exist.",
                file.display()
            )));
        }
        let object = self
            .element_object(&run::attachment(field))
            .await?
            .ok_or_else(|| Error::failed(format!("Unable to locate file input [{field}].")))?;

        let before = self.started();
        let mut params = SetFileInputFilesParams::new(vec![file.display().to_string()]);
        params.object_id = Some(object);
        self.window.page.execute(params).await?;
        self.settle(before).await
    }

    /// Where the button Dusk's `press` finds for `button` is: by selector, name, value, or text.
    pub(crate) async fn button_point(&self, button: &str) -> Result<Option<Point>> {
        serde_json::from_value(
            self.call(
                "const element = dusk.first(args.candidates)\n    || dusk.all(args.submits).find((input) => input.value === args.text)\n    || dusk.all(args.buttons).find((button) => dusk.text(button) === args.text)\n    || dusk.all(args.buttons).find((button) => dusk.text(button).includes(args.text));\n  return element ? dusk.point(element) : null;",
                &self.button_args(button),
            )
            .await?,
        )
        .map_err(|error| Error::Chrome(error.to_string()))
    }

    /// What the page needs to find the button `button`.
    pub(crate) fn button_args(&self, button: &str) -> Value {
        json!({
            "candidates": self.candidates(&run::button(button)),
            "submits": self.css("input[type=submit]"),
            "buttons": self.css("button"),
            "text": button,
        })
    }

    pub(crate) async fn press(&self, button: &str) -> Result<()> {
        let point = self
            .button_point(button)
            .await?
            .ok_or_else(|| Error::failed(format!("Unable to locate button [{button}].")))?;
        let point = self.point(point, &format!("Button [{button}]")).await?;
        self.click_at(point, Button::Left, 1, 0).await
    }

    /// Whether the button `button` is enabled, or `None` when there is no such button.
    pub(crate) async fn button_enabled(&self, button: &str) -> Result<Option<bool>> {
        serde_json::from_value(
            self.call(
                "const element = dusk.first(args.candidates)\n    || dusk.all(args.submits).find((input) => input.value === args.text)\n    || dusk.all(args.buttons).find((button) => dusk.text(button) === args.text)\n    || dusk.all(args.buttons).find((button) => dusk.text(button).includes(args.text));\n  return element ? dusk.enabled(element) : null;",
                &self.button_args(button),
            )
            .await?,
        )
        .map_err(|error| Error::Chrome(error.to_string()))
    }

    pub(crate) async fn press_and_wait_for(&self, button: &str) -> Result<()> {
        self.press(button).await?;
        self.wait_until(
            format!("Waited %s seconds for button [{button}] to be enabled again."),
            move || Box::pin(async move { Ok(self.button_enabled(button).await? == Some(true)) }),
        )
        .await
    }

    /// Send `groups` of keys to the element `selector` matches.
    pub(crate) async fn keys(&self, selector: &str, groups: &[String]) -> Result<()> {
        self.with_element::<Value>(
            &[selector.to_owned()],
            "dusk.focus(element); return null;",
            json!({}),
        )
        .await?
        .ok_or_else(|| self.missing(selector))?;
        let strokes: Vec<Stroke> = groups
            .iter()
            .flat_map(|group| keys::strokes(group))
            .collect();
        self.keystrokes(&strokes).await
    }

    pub(crate) async fn keyboard(&self, actions: &[KeyboardAction]) -> Result<()> {
        for action in actions {
            match action {
                KeyboardAction::Press(name) => self.keystrokes(&[Stroke::Down(key(name)?)]).await?,
                KeyboardAction::Release(name) => self.keystrokes(&[Stroke::Up(key(name)?)]).await?,
                KeyboardAction::Type(text) => {
                    let strokes: Vec<Stroke> = keys::strokes(text);
                    self.keystrokes(&strokes).await?;
                }
                KeyboardAction::Pause(milliseconds) => {
                    tokio::time::sleep(Duration::from_millis(*milliseconds)).await;
                }
            }
        }
        Ok(())
    }

    /// Answer the open dialog.
    pub(crate) async fn answer_dialog(&self, accept: bool) -> Result<()> {
        if self.window.dialog().is_none() {
            return Err(Error::failed("No JavaScript dialog is open."));
        }
        let before = self.started();
        let mut params = HandleJavaScriptDialogParams::new(accept);
        params.prompt_text = self.window.settings().prompt_text.take().filter(|_| accept);
        self.window.page.execute(params).await?;
        self.window.dialog_closed();
        self.settle(before).await
    }

    pub(crate) fn type_in_dialog(&self, text: &str) -> Result<()> {
        let Some(dialog) = self.window.dialog() else {
            return Err(Error::failed("No JavaScript dialog is open."));
        };
        if dialog.kind != "prompt" {
            return Err(Error::failed(format!(
                "The open dialog is an {}, which takes no text.",
                dialog.kind
            )));
        }
        self.window.settings().prompt_text = Some(text.to_owned());
        Ok(())
    }

    /// Run a script of the test's as the body of a function, and wait for what it loads.
    pub(crate) async fn script(&self, script: &str) -> Result<Value> {
        let before = self.started();
        let value = self
            .evaluate_or_dialog(js::script(script))
            .await?
            .unwrap_or(Value::Null);
        self.settle(before).await?;
        Ok(value)
    }

    /// The URL of the top page, or the application's when the browser shows no page of it.
    async fn cookie_url(&self) -> Result<String> {
        let url = self.top_url().await?;
        if url.starts_with("http://") || url.starts_with("https://") {
            Ok(url)
        } else {
            Ok(self.window.server.base_url().to_string())
        }
    }

    /// The address of the page in the window, outside any iframe.
    pub(crate) async fn top_url(&self) -> Result<String> {
        self.ensure_no_dialog()?;
        let history = self
            .window
            .page
            .execute(
                chromiumoxide::cdp::browser_protocol::page::GetNavigationHistoryParams::default(),
            )
            .await?
            .result;
        let current = usize::try_from(history.current_index).ok();
        Ok(current
            .and_then(|current| history.entries.get(current))
            .map(|entry| entry.url.clone())
            .unwrap_or_default())
    }

    /// The cookies the browser sends to the page.
    pub(crate) async fn cookies(&self) -> Result<Vec<Cookie>> {
        let params = GetCookiesParams {
            urls: Some(vec![self.cookie_url().await?]),
        };
        Ok(self
            .window
            .page
            .execute(params)
            .await?
            .result
            .cookies
            .clone())
    }

    /// The cookie `name`'s value, decrypted when it is one the application encrypts.
    pub(crate) async fn cookie(&self, name: &str, decrypt: bool) -> Result<Option<String>> {
        let Some(cookie) = self
            .cookies()
            .await?
            .into_iter()
            .find(|cookie| cookie.name == name)
        else {
            return Ok(None);
        };
        if !decrypt {
            return Ok(Some(cookies::decode(name, &cookie.value)));
        }
        let encrypter = self.window.app.encrypter().map_err(|error| {
            Error::failed(format!(
                "Cookies can't be decrypted without the application's key: {error}."
            ))
        })?;
        Ok(cookies::decrypt(encrypter, name, &cookie.value))
    }

    pub(crate) async fn add_cookie(&self, name: &str, value: &str, encrypt: bool) -> Result<()> {
        let value = if encrypt {
            let encrypter = self.window.app.encrypter().map_err(|error| {
                Error::failed(format!(
                    "Cookies can't be encrypted without the application's key: {error}."
                ))
            })?;
            cookies::encrypt(encrypter, name, value)?
        } else {
            value.to_owned()
        };
        let mut cookie = CookieParam::new(name.to_owned(), value);
        cookie.url = Some(self.cookie_url().await?);
        cookie.path = Some("/".to_owned());
        self.window.page.set_cookie(cookie).await?;
        Ok(())
    }

    pub(crate) async fn delete_cookie(&self, name: &str) -> Result<()> {
        let mut params = DeleteCookiesParams::new(name.to_owned());
        params.url = Some(self.cookie_url().await?);
        self.window.page.execute(params).await?;
        Ok(())
    }

    /// Whether the element `selector` matches is displayed, or `None` when there is none.
    pub(crate) async fn displayed(&self, selector: &str) -> Result<Option<bool>> {
        self.with_element(
            &[selector.to_owned()],
            "return dusk.displayed(element);",
            json!({}),
        )
        .await
    }

    /// The text of the scope's element, or of the element `selector` matches.
    pub(crate) async fn text_of(&self, selector: &str) -> Result<Option<String>> {
        self.with_element(
            &[selector.to_owned()],
            "return dusk.text(element);",
            json!({}),
        )
        .await
    }

    pub(crate) async fn wait_for(&self, selector: &str) -> Result<()> {
        let css = self.css(selector);
        self.wait_until(
            format!("Waited %s seconds for selector [{css}]."),
            move || Box::pin(async move { Ok(self.displayed(selector).await? == Some(true)) }),
        )
        .await
    }

    pub(crate) async fn wait_until_present(&self, selector: &str) -> Result<()> {
        let css = self.css(selector);
        self.wait_until(
            format!("Waited %s seconds for presence of selector [{css}]."),
            move || Box::pin(async move { Ok(self.displayed(selector).await?.is_some()) }),
        )
        .await
    }

    pub(crate) async fn wait_until_missing(&self, selector: &str) -> Result<()> {
        let css = self.css(selector);
        self.wait_until(
            format!("Waited %s seconds for removal of selector [{css}]."),
            move || Box::pin(async move { Ok(self.displayed(selector).await? != Some(true)) }),
        )
        .await
    }

    pub(crate) async fn wait_for_text(&self, text: &str) -> Result<()> {
        self.wait_until(format!("Waited %s seconds for text [{text}]."), move || {
            Box::pin(async move {
                Ok(self
                    .text_of("")
                    .await?
                    .is_some_and(|seen| seen.contains(text)))
            })
        })
        .await
    }

    pub(crate) async fn wait_until_missing_text(&self, text: &str) -> Result<()> {
        self.wait_until(
            format!("Waited %s seconds for removal of text [{text}]."),
            move || {
                Box::pin(async move {
                    Ok(self
                        .text_of("")
                        .await?
                        .is_some_and(|seen| !seen.contains(text)))
                })
            },
        )
        .await
    }

    pub(crate) async fn wait_for_text_in(&self, selector: &str, text: &str) -> Result<()> {
        let css = self.css(selector);
        self.wait_until(
            format!("Waited %s seconds for text \"{text}\" in selector [{css}]."),
            move || {
                Box::pin(async move {
                    Ok(self
                        .text_of(selector)
                        .await?
                        .is_some_and(|seen| seen.contains(text)))
                })
            },
        )
        .await
    }

    /// Whether a visible link whose text contains `text` is in the scope.
    pub(crate) async fn see_link(&self, text: &str) -> Result<bool> {
        Ok(self
            .call(
                "return dusk.all(args.css).some((link) => dusk.displayed(link) && (link.textContent || '').includes(args.text));",
                &json!({ "css": self.css("a"), "text": text }),
            )
            .await?
            == Value::Bool(true))
    }

    pub(crate) async fn wait_for_link(&self, text: &str) -> Result<()> {
        self.wait_until(format!("Waited %s seconds for link [{text}]."), move || {
            Box::pin(async move { self.see_link(text).await })
        })
        .await
    }

    /// The path, or the whole URL without its query, of the top page, as Dusk's
    /// `waitForLocation` compares it.
    async fn location(&self, whole: bool) -> Result<String> {
        let url = url::Url::parse(&self.top_url().await?)
            .map_err(|error| Error::Chrome(error.to_string()))?;
        Ok(if whole {
            let mut url = url;
            url.set_query(None);
            url.set_fragment(None);
            url.to_string()
        } else {
            url.path().to_owned()
        })
    }

    pub(crate) async fn wait_for_location(&self, path: &str) -> Result<()> {
        let whole = path.starts_with("http://") || path.starts_with("https://");
        let expected = path.trim_end_matches('/');
        self.wait_until(
            format!("Waited %s seconds for location [{path}]."),
            move || {
                Box::pin(async move {
                    {
                        let location = self.location(whole).await?;
                        Ok(location == path
                            || (!expected.is_empty() && location.trim_end_matches('/') == expected))
                    }
                })
            },
        )
        .await
    }

    async fn enabled(&self, selector: &str) -> Result<Option<bool>> {
        self.with_element(
            &[selector.to_owned()],
            "return dusk.enabled(element);",
            json!({}),
        )
        .await
    }

    pub(crate) async fn wait_until_enabled(&self, selector: &str, enabled: bool) -> Result<()> {
        let css = self.css(selector);
        self.wait_until(
            format!(
                "Waited %s seconds for element [{css}] to be {}.",
                if enabled { "enabled" } else { "disabled" }
            ),
            move || Box::pin(async move { Ok(self.enabled(selector).await? == Some(enabled)) }),
        )
        .await
    }

    pub(crate) async fn wait_until_script(&self, script: &str) -> Result<()> {
        let script = script.trim();
        let mut body = if script.starts_with("return ") {
            script.to_owned()
        } else {
            format!("return {script}")
        };
        if !body.ends_with(';') {
            body.push(';');
        }
        let body = &body;
        self.wait_until(
            format!("Waited %s seconds for callback [{script}]."),
            move || {
                Box::pin(async move { Ok(run::truthy(&self.evaluate(js::script(body)).await?)) })
            },
        )
        .await
    }

    pub(crate) async fn wait_for_dialog(&self) -> Result<()> {
        self.wait_until("Waited %s seconds for dialog.".to_owned(), move || {
            Box::pin(async move { Ok(self.window.dialog().is_some()) })
        })
        .await
    }

    /// Wait for an event of type `kind` on `target`: `document`, `window`, or the element a
    /// selector matches, the scope's element by default.
    pub(crate) async fn wait_for_event(&self, kind: &str, target: Option<&str>) -> Result<()> {
        let target = target.unwrap_or("");
        let fired = self
            .call(
                "const target = args.target === 'document' ? document : args.target === 'window' ? window : dusk.first([args.candidate]);\n  if (!target) return null;\n  return await new Promise((resolve) => {\n    const timer = setTimeout(() => resolve(false), args.milliseconds);\n    target.addEventListener(args.kind, () => { clearTimeout(timer); resolve(true); }, { once: true });\n  });",
                &json!({
                    "target": target,
                    "candidate": { "raw": target, "css": self.css(target) },
                    "kind": kind,
                    "milliseconds": u64::try_from(self.wait.as_millis()).unwrap_or(u64::MAX),
                }),
            )
            .await?;
        match fired {
            Value::Bool(true) => Ok(()),
            Value::Null => Err(self.missing(target)),
            _ => Err(Error::failed(format!(
                "Waited {} seconds for event [{kind}].",
                self.seconds()
            ))),
        }
    }

    /// Mark the page, so [`wait_for_reload`](Self::wait_for_reload) can tell a new one.
    pub(crate) async fn mark_page(&self, token: &str) -> Result<()> {
        self.evaluate(format!(
            "window[{}] = {{}}; true",
            serde_json::to_string(token).unwrap_or_default()
        ))
        .await?;
        Ok(())
    }

    pub(crate) async fn wait_for_reload(&self, token: &str) -> Result<()> {
        let check = format!(
            "typeof window[{}] === 'undefined'",
            serde_json::to_string(token).unwrap_or_default()
        );
        let check = &check;
        self.wait_until("Waited %s seconds for page reload.".to_owned(), move || {
            Box::pin(async move { Ok(self.evaluate(check.clone()).await? == Value::Bool(true)) })
        })
        .await
    }
}

fn capitalize(text: &str) -> String {
    let mut characters = text.chars();
    characters
        .next()
        .map(|first| first.to_uppercase().chain(characters).collect())
        .unwrap_or_default()
}
