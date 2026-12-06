//! The builder: elements that know about old input, the model and the session.

use laravel::http::Request;
use laravel::str::Str;
use laravel::view::Html;
use serde::Serialize;
use serde_json::Value;

use crate::datetime::Format;
use crate::elements::{
    A, Button, Div, Fieldset, File, Form, I, Img, Input, IntoSelectItems, Label, Legend,
    OptionElement, P, Select, Span, Textarea,
};
use crate::source::{FORM, Snapshot, Source};
use crate::values::Sent;
use crate::{Attributes, Element, IntoAction, IntoChildren, IntoClasses, values};

/// The builder a handler uses: a [`Builder`] with a copy of the request's old input and CSRF
/// token.
///
/// ```no_run
/// use laravel::prelude::*;
/// use laravel::view::View;
/// use laravel_html::HtmlBuilder;
///
/// pub async fn create(request: Request) -> laravel::Result<View> {
///     let html = HtmlBuilder::for_request(&request);
///
///     let form = html
///         .form("POST", "/posts")?
///         .child(html.text("title").required())
///         .child(html.submit("Publish"));
///
///     Ok(view("posts.create", data! {}).with_html("form", form.render()))
/// }
/// ```
pub type HtmlBuilder = Builder<Snapshot>;

/// A builder that knows nothing of a request yet. It makes any element, and you tell it about
/// old input, a model or a token yourself. In a handler, start from
/// [`HtmlBuilder::for_request`] instead, which reads them from the request.
///
/// ```
/// use laravel_html::html;
///
/// let greeting = html().span("Hello world!").class("fa fa-eye");
///
/// assert_eq!(greeting.to_string(), r#"<span class="fa fa-eye">Hello world!</span>"#);
/// ```
#[must_use]
pub fn html() -> HtmlBuilder {
    Builder::new()
}

/// Makes elements, and fills form fields in for you.
///
/// Any method that takes a field's name looks the field's value up, in this order:
///
/// 1. **What was sent.** When the form came back with errors, the field shows what the visitor
///    typed, and stays empty when the visitor emptied it.
/// 2. **The starting value** you give the element with `initial`.
/// 3. **The model** bound with [`model`](Self::model).
///
/// A checkbox, a radio button and a select that takes several send nothing when nothing is
/// chosen. Once their form has come back they are filled in from what was sent alone, so a
/// checkbox the visitor unchecked stays unchecked, whatever its starting value and the model
/// say.
///
/// The element methods `value` and `checked` skip all of this and always win.
///
/// ```
/// use laravel_html::html;
/// use serde_json::json;
///
/// let user = json!({ "name": "Sebastian", "newsletter": true });
///
/// // The first time the form is shown, the model fills it in.
/// let html = html().model(&user);
///
/// assert_eq!(
///     html.text("name").to_string(),
///     r#"<input type="text" name="name" id="name" value="Sebastian">"#
/// );
/// assert_eq!(
///     html.checkbox("newsletter").to_string(),
///     r#"<input type="checkbox" name="newsletter" id="newsletter" value="1" checked="checked">"#
/// );
///
/// // The form came back with errors: the visitor changed the name and unchecked the box.
/// let html = html.old_input(json!({ "name": "Seb" }));
///
/// assert_eq!(
///     html.text("name").to_string(),
///     r#"<input type="text" name="name" id="name" value="Seb">"#
/// );
/// assert_eq!(
///     html.checkbox("newsletter").to_string(),
///     r#"<input type="checkbox" name="newsletter" id="newsletter" value="1">"#
/// );
/// ```
///
/// A name with brackets is read as a path, so `address[city]` is filled in from the `city` of
/// the model's `address`.
///
/// On a page with several forms, [`for_form`](Self::for_form) keeps their input apart.
///
/// The type parameter is where the builder reads from. A handler's builder is a
/// [`HtmlBuilder`], and the template functions use a [`TemplateScope`](crate::TemplateScope).
/// Both have every method below.
#[derive(Debug, Clone, Default)]
pub struct Builder<S = Snapshot> {
    source: S,
}

/// What a field is filled in with, and whether the form that came back decided it.
struct Resolved {
    value: Option<Value>,
    decided: bool,
}

/// What it means for a field to be missing from a form that came back.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A browser always sends the field, so a missing one wasn't in the form that was sent.
    Field,
    /// A browser sends nothing when nothing is chosen, so a missing one is off.
    Switch,
}

impl Builder<Snapshot> {
    /// A builder that knows nothing of a request yet: no old input, no model, and a CSRF token
    /// only when it's used while a request of the `web` group is being handled.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A builder for a request: it fills fields in from the request's old input, and gives
    /// forms the session's CSRF token.
    ///
    /// Old input and the token live in the session, which only routes of the `web` group have.
    /// For any other request the builder has no old input, and [`form`](Self::form) fails for
    /// a method other than `GET`.
    #[must_use]
    pub fn for_request(request: &Request) -> Self {
        Self {
            source: Snapshot::of(request),
        }
    }

    /// Fills fields in from this model while the form hasn't come back with errors.
    ///
    /// A model is anything that serializes to a map: one of your models, a struct, a
    /// `HashMap`, or `json!({..})`. Its fields are read by the fields' names.
    #[must_use]
    pub fn model(mut self, model: &impl Serialize) -> Self {
        self.source = self.source.with_model(serde_json::to_value(model).ok());
        self
    }

    /// Stops filling fields in from a model.
    #[must_use]
    pub fn end_model(mut self) -> Self {
        self.source = self.source.with_model(None);
        self
    }

    /// Fills fields in from this input instead of the request's, as a map of the fields' names
    /// to their values. It's what tests and handlers that keep old input somewhere else use.
    #[must_use]
    pub fn old_input(mut self, input: impl Serialize) -> Self {
        self.source = self
            .source
            .with_old_input(serde_json::to_value(input).unwrap_or_default());
        self
    }

    /// Gives forms this CSRF token instead of the session's.
    #[must_use]
    pub fn csrf_token(mut self, token: impl Into<String>) -> Self {
        self.source = self.source.with_token(token.into());
        self
    }

    /// Makes the builder the builder of one form, on a page that has several.
    ///
    /// Old input doesn't say which form it came from, so by default a form that came back
    /// fills in every form on the page. A builder for a named form gives its
    /// [`form`](Self::form) a hidden `_form` field with the name, and fills its fields in only
    /// when it is that form that came back:
    ///
    /// ```
    /// use laravel_html::html;
    /// use serde_json::json;
    ///
    /// // The login form came back with errors.
    /// let html = html()
    ///     .csrf_token("abc")
    ///     .old_input(json!({ "_form": "login", "email": "taylor@example.com" }));
    ///
    /// let login = html.clone().for_form("login");
    /// let register = html.for_form("register");
    ///
    /// assert_eq!(
    ///     login.email("email").get_attribute("value").as_deref(),
    ///     Some("taylor@example.com")
    /// );
    /// assert_eq!(register.email("email").get_attribute("value"), None);
    /// assert!(login.form("POST", "/login")?.to_string().contains(
    ///     r#"<input type="hidden" name="_form" value="login">"#
    /// ));
    /// # Ok::<(), laravel::Error>(())
    /// ```
    ///
    /// `_form` is the field Laravel reads to keep the
    /// [errors of several forms](https://laravel.com/rust/docs/validation#pages-with-several-forms)
    /// apart, so `error("email", form="login")` shows the errors of the same form.
    #[must_use]
    pub fn for_form(mut self, name: impl Into<String>) -> Self {
        self.source = self.source.with_form(Some(name.into()));
        self
    }
}

impl<S: Source> Builder<S> {
    pub(crate) const fn with_source(source: S) -> Self {
        Self { source }
    }

    /// The value a field is filled in with: what was sent first, and the model otherwise.
    fn resolve(&self, name: &str, kind: Kind) -> Resolved {
        let undecided = |value| Resolved {
            value,
            decided: false,
        };
        let decided = |value| Resolved {
            value,
            decided: true,
        };

        if name.is_empty() {
            return undecided(None);
        }

        let path = values::path(name);

        match self.source.sent(&path) {
            Sent::Value(value) => decided(Some(value)),
            Sent::Empty => decided(None),
            Sent::Nothing if kind == Kind::Switch && self.source.came_back() => decided(None),
            Sent::Nothing => undecided(
                self.source
                    .bound_model()
                    .and_then(|model| values::get(model, &path))
                    .cloned(),
            ),
        }
    }

    /// The value a field would be filled in with: what was sent when the form came back, and
    /// the model's value otherwise. `None` when neither has the field, and when the visitor
    /// sent the field empty.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<Value> {
        self.resolve(name, Kind::Field).value
    }

    /// The value of a field, and whether the form that came back decided it.
    pub(crate) fn lookup(&self, name: &str) -> (Option<Value>, bool) {
        let resolved = self.resolve(name, Kind::Field);

        (resolved.value, resolved.decided)
    }

    /// A link. Without an address, as in `a("", "Top")`, the link has no `href`.
    pub fn a(&self, href: impl AsRef<str>, contents: impl IntoChildren) -> A {
        let href = href.as_ref();

        A::new()
            .attribute_if(!href.is_empty(), "href", href)
            .child(contents)
    }

    /// A link that writes an e-mail, with the address as its text.
    pub fn mailto(&self, email: impl AsRef<str>) -> A {
        let email = email.as_ref();

        self.a(format!("mailto:{email}"), email)
    }

    /// A link that calls a phone number, with the number as its text.
    pub fn tel(&self, number: impl AsRef<str>) -> A {
        let number = number.as_ref();

        self.a(format!("tel:{number}"), number)
    }

    /// An `<i>`.
    pub fn i(&self, contents: impl IntoChildren) -> I {
        I::new().child(contents)
    }

    /// A paragraph.
    pub fn p(&self, contents: impl IntoChildren) -> P {
        P::new().child(contents)
    }

    /// A `<div>`.
    pub fn div(&self, contents: impl IntoChildren) -> Div {
        Div::new().child(contents)
    }

    /// A `<span>`.
    pub fn span(&self, contents: impl IntoChildren) -> Span {
        Span::new().child(contents)
    }

    /// An element with any tag.
    pub fn element(&self, tag: impl AsRef<str>) -> Element {
        Element::with_tag(tag)
    }

    /// An image. An empty `alt` marks an image that is only decoration.
    pub fn img(&self, src: impl AsRef<str>, alt: impl AsRef<str>) -> Img {
        let src = src.as_ref();

        Img::new()
            .attribute_if(!src.is_empty(), "src", src)
            .alt(alt.as_ref())
    }

    /// A `class` attribute to write into a tag you type yourself, from the same classes
    /// [`class`](crate::Element::class) accepts.
    ///
    /// ```
    /// use laravel_html::html;
    ///
    /// let class = html().class([("card", true), ("card-active", false), ("wide", true)]);
    ///
    /// assert_eq!(class.as_str(), r#"class="card wide""#);
    /// ```
    pub fn class(&self, classes: impl IntoClasses) -> Html {
        Html::raw(Attributes::new().class(classes).to_string())
    }

    /// A button. Chain `type_`, `name` and `value` for the rest.
    pub fn button(&self, contents: impl IntoChildren) -> Button {
        Button::new().child(contents)
    }

    /// A button that sends its form.
    pub fn submit(&self, contents: impl IntoChildren) -> Button {
        Button::new().type_("submit").child(contents)
    }

    /// A button that puts its form back to how it was shown.
    pub fn reset(&self, contents: impl IntoChildren) -> Button {
        Button::new().type_("reset").child(contents)
    }

    /// A label. Chain [`for_`](Label::for_) with the name of the field it belongs to.
    pub fn label(&self, contents: impl IntoChildren) -> Label {
        Label::new().child(contents)
    }

    /// A caption for a [`Fieldset`].
    pub fn legend(&self, contents: impl IntoChildren) -> Legend {
        Legend::new().child(contents)
    }

    /// A group of fields. Chain [`legend`](Fieldset::legend) to give it a caption.
    pub fn fieldset(&self) -> Fieldset {
        Fieldset::new()
    }

    /// A form.
    ///
    /// The method may be `GET`, `POST`, `PUT`, `PATCH` or `DELETE`, in any case. A browser
    /// only sends `GET` and `POST`, so for the other three the form posts and carries the
    /// method in a hidden `_method` field, which the framework reads. Every form but a `GET`
    /// one also carries the session's CSRF token in a hidden `_token` field.
    ///
    /// ```
    /// use laravel_html::html;
    ///
    /// let html = html().csrf_token("abc");
    /// let form = html.form("PUT", "/profile")?.child(html.text("name"));
    ///
    /// assert_eq!(
    ///     form.to_string(),
    ///     concat!(
    ///         r#"<form method="POST" action="/profile">"#,
    ///         r#"<input type="hidden" name="_method" value="PUT">"#,
    ///         r#"<input type="hidden" name="_token" value="abc" autocomplete="off">"#,
    ///         r#"<input type="text" name="name" id="name">"#,
    ///         "</form>"
    ///     )
    /// );
    /// # Ok::<(), laravel::Error>(())
    /// ```
    ///
    /// Give `None` for the action to send the form to the address it's shown at. The action
    /// may be text you own, so what `format!` and
    /// [`route!`](https://laravel.com/rust/docs/urls#urls-for-routes) return goes in as it is:
    ///
    /// ```no_run
    /// use laravel::prelude::*;
    /// use laravel_html::{Form, HtmlBuilder};
    ///
    /// pub async fn destroy(Params(post): Params<u64>) -> String {
    ///     format!("Deleted post {post}")
    /// }
    ///
    /// pub fn delete_button(request: &Request, post: u64) -> laravel::Result<Form> {
    ///     let html = HtmlBuilder::for_request(request);
    ///
    ///     Ok(html
    ///         .form("DELETE", route!(destroy, post)?)?
    ///         .child(html.submit("Delete")))
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the form needs a CSRF token and there's no session to take it from, as on a
    /// route outside the `web` group. A `GET` form never fails.
    pub fn form(&self, method: &str, action: impl IntoAction) -> laravel::Result<Form> {
        let method = method.trim().to_ascii_uppercase();
        let mut form = Form::new();

        let hidden = |name: &str, value: &str| Input::new().type_("hidden").name(name).value(value);

        if matches!(method.as_str(), "DELETE" | "PATCH" | "PUT") {
            form = form.child(hidden("_method", &method));
        }

        if method != "GET" {
            form = form.child(self.token()?);
        }

        if let Some(name) = self.source.form() {
            form = form.child(hidden(FORM, name));
        }

        let form = form.method(if method == "GET" { "GET" } else { "POST" });

        Ok(match action.into_action() {
            Some(action) if !action.is_empty() => form.action(action),
            _ => form,
        })
    }

    /// The hidden field that carries the session's CSRF token. [`form`](Self::form) adds it
    /// for you.
    ///
    /// # Errors
    ///
    /// Fails when there's no session to take the token from, as on a route outside the `web`
    /// group.
    pub fn token(&self) -> laravel::Result<Input> {
        Ok(Input::new()
            .type_("hidden")
            .name("_token")
            .value(self.source.token()?)
            .autocomplete(false))
    }

    /// A field of any type, filled in from old input or the model. A password field is never
    /// filled in.
    ///
    /// The field gets its name as its `id`, for a label to point at.
    pub fn input(&self, type_: &str, name: &str) -> Input {
        let resolved = if type_.eq_ignore_ascii_case("password") {
            Resolved {
                value: None,
                decided: false,
            }
        } else {
            self.resolve(name, Kind::Field)
        };

        let mut input = Input::new()
            .attribute_if(!type_.is_empty(), "type", type_)
            .attribute_if(!name.is_empty(), "name", name)
            .attribute_if(!name.is_empty(), "id", name)
            .attribute_if_some("value", resolved.value.as_ref().and_then(values::text));

        input.decided = resolved.decided;
        input
    }

    /// A text field.
    pub fn text(&self, name: &str) -> Input {
        self.input("text", name)
    }

    /// A field for an e-mail address.
    pub fn email(&self, name: &str) -> Input {
        self.input("email", name)
    }

    /// A search field.
    pub fn search(&self, name: &str) -> Input {
        self.input("search", name)
    }

    /// A hidden field.
    pub fn hidden(&self, name: &str) -> Input {
        self.input("hidden", name)
    }

    /// A password field, which is never filled in.
    pub fn password(&self, name: &str) -> Input {
        self.input("password", name)
    }

    /// A number field. Chain [`min`](Input::min), [`max`](Input::max) and
    /// [`step`](Input::step) for its limits.
    pub fn number(&self, name: &str) -> Input {
        self.input("number", name)
    }

    /// A slider. Chain [`min`](Input::min), [`max`](Input::max) and [`step`](Input::step) for
    /// its limits.
    pub fn range(&self, name: &str) -> Input {
        self.input("range", name)
    }

    /// A date field. A value that is a date with a time, such as a model's timestamp, is
    /// written as the date alone, which is what the field reads.
    pub fn date(&self, name: &str) -> Input {
        self.formatted("date", name, Format::Date)
    }

    /// A field for a date and a time, of the type `datetime-local`. A timestamp is written
    /// without its offset, with the time as it's written.
    pub fn datetime(&self, name: &str) -> Input {
        self.formatted("datetime-local", name, Format::DateTime)
    }

    /// A time field. A value that is a date with a time is written as the time alone.
    pub fn time(&self, name: &str) -> Input {
        self.formatted("time", name, Format::Time)
    }

    fn formatted(&self, type_: &str, name: &str, format: Format) -> Input {
        let mut input = self.input(type_, name);
        input.format = Some(format);

        input.formatted()
    }

    /// A checkbox that sends `1` when it's checked.
    ///
    /// It is checked when the field has something other than `false`, zero, an empty text or
    /// `"0"`: in what was sent once the form has come back, and in the model before that.
    /// Chain [`initially_checked`](Input::initially_checked) to say how it starts, and
    /// [`checked`](Input::checked) to check it always.
    pub fn checkbox(&self, name: &str) -> Input {
        self.checkbox_with_value(name, "1")
    }

    /// A checkbox that sends the value you give when it's checked.
    ///
    /// For a group of checkboxes that send a list, end the name with `[]` and give each its
    /// own value. Each one is then checked when the field's list has its value:
    ///
    /// ```
    /// use laravel_html::html;
    /// use serde_json::json;
    ///
    /// let html = html().model(&json!({ "roles": ["editor", "admin"] }));
    ///
    /// assert!(html.checkbox_with_value("roles[]", "admin").has_attribute("checked"));
    /// assert!(!html.checkbox_with_value("roles[]", "owner").has_attribute("checked"));
    /// ```
    pub fn checkbox_with_value(&self, name: &str, value: impl ToString) -> Input {
        let value = value.to_string();

        let (checked, decided) = match name.strip_suffix("[]") {
            Some(list) if !list.is_empty() => {
                let resolved = self.resolve(list, Kind::Switch);
                let checked = resolved
                    .value
                    .as_ref()
                    .is_some_and(|chosen| values::texts(chosen).contains(&value));

                (checked, resolved.decided)
            }
            _ => {
                let resolved = self.resolve(name, Kind::Switch);

                (
                    resolved.value.as_ref().is_some_and(values::truthy),
                    resolved.decided,
                )
            }
        };

        let mut input = Input::new()
            .type_("checkbox")
            .attribute_if(!name.is_empty(), "name", name)
            .attribute_if(!name.is_empty(), "id", name)
            .value(value)
            .checked_if(checked);

        input.decided = decided;
        input
    }

    /// A radio button. It is checked when the field has its value: in what was sent once the
    /// form has come back, and in the model before that. Chain
    /// [`initially_checked`](Input::initially_checked) on the button a group starts with while
    /// neither has a choice, and [`checked`](Input::checked) to check one always.
    ///
    /// Each button of a group gets its own `id`, made of the name and the value, as in
    /// `color_red`.
    pub fn radio(&self, name: &str, value: impl ToString) -> Input {
        let value = value.to_string();
        let resolved = self.resolve(name, Kind::Switch);
        let checked = resolved
            .value
            .as_ref()
            .and_then(values::text)
            .is_some_and(|chosen| chosen == value);

        let mut input = Input::new()
            .type_("radio")
            .attribute_if(!name.is_empty(), "name", name)
            .attribute_if(
                !name.is_empty(),
                "id",
                format!("{name}_{}", value.ascii().slug()),
            )
            .value(value)
            .checked_if(checked);

        // A choice from anywhere settles the group, so the button it starts with gives way to
        // the model too.
        input.decided = resolved.decided || resolved.value.is_some();
        input
    }

    /// A field for choosing a file. Remember [`accepts_files`](Form::accepts_files) on the
    /// form.
    pub fn file(&self, name: &str) -> File {
        File::new()
            .attribute_if(!name.is_empty(), "name", name)
            .attribute_if(!name.is_empty(), "id", name)
    }

    /// A field for longer text, filled in from old input or the model.
    pub fn textarea(&self, name: &str) -> Textarea {
        let resolved = self.resolve(name, Kind::Field);

        let mut textarea = Textarea::new()
            .attribute_if(!name.is_empty(), "name", name)
            .attribute_if(!name.is_empty(), "id", name);

        if let Some(value) = resolved.value.as_ref().and_then(values::text) {
            textarea = textarea.value(value);
        }

        textarea.decided = resolved.decided;
        textarea
    }

    /// A list of choices, with the choice from old input or the model selected.
    ///
    /// The options are pairs of a value and the text to show. See
    /// [`IntoSelectItems`] for everything that's accepted.
    pub fn select(&self, name: &str, options: impl IntoSelectItems) -> Select {
        self.choices(name, options, Kind::Field)
    }

    /// A list of choices that takes several, with the choices from old input or the model
    /// selected. The name gets `[]` added to it, so that the form sends a list.
    pub fn multiselect(&self, name: &str, options: impl IntoSelectItems) -> Select {
        self.choices(name, options, Kind::Switch).multiple()
    }

    fn choices(&self, name: &str, options: impl IntoSelectItems, kind: Kind) -> Select {
        let resolved = self.resolve(name, kind);

        let mut select = Select::new()
            .attribute_if(!name.is_empty(), "name", name)
            .attribute_if(!name.is_empty(), "id", name)
            .options(options);

        if let Some(value) = &resolved.value {
            select = select.value(value);
        }

        select.decided = resolved.decided;
        select
    }

    /// One choice of a select. Give it to a select with `child`.
    pub fn option(&self, text: impl ToString, value: impl ToString) -> OptionElement {
        OptionElement::new().text(text).value(value)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn token() -> HtmlBuilder {
        html().csrf_token("abc")
    }

    #[test]
    fn a_handlers_builder_and_its_elements_can_cross_an_await() {
        fn movable<T: Send + Sync + Clone + 'static>() {}

        movable::<HtmlBuilder>();
        movable::<Element>();
        movable::<Form>();
        movable::<Input>();
        movable::<Select>();
        movable::<Textarea>();
        movable::<crate::HtmlServiceProvider>();
    }

    #[test]
    fn links_have_an_address_and_contents() {
        let html = html();

        assert_eq!(
            html.a("/home", "Home").to_string(),
            r#"<a href="/home">Home</a>"#
        );
        assert_eq!(html.a("", ()).to_string(), "<a></a>");
        assert_eq!(
            html.a("/", html.i(()).class("fa")).to_string(),
            r#"<a href="/"><i class="fa"></i></a>"#
        );
        assert_eq!(
            html.mailto("info@example.com").to_string(),
            r#"<a href="mailto:info@example.com">info@example.com</a>"#
        );
        assert_eq!(
            html.mailto("info@example.com").text("Mail us").to_string(),
            r#"<a href="mailto:info@example.com">Mail us</a>"#
        );
        assert_eq!(
            html.tel("+97140000000").to_string(),
            r#"<a href="tel:+97140000000">+97140000000</a>"#
        );
    }

    #[test]
    fn containers_take_their_contents() {
        let html = html();

        assert_eq!(html.div(()).to_string(), "<div></div>");
        assert_eq!(html.div("a").to_string(), "<div>a</div>");
        assert_eq!(html.span("a").to_string(), "<span>a</span>");
        assert_eq!(html.p("a").to_string(), "<p>a</p>");
        assert_eq!(html.i("a").to_string(), "<i>a</i>");
        assert_eq!(html.legend("a").to_string(), "<legend>a</legend>");
        assert_eq!(html.label("a").to_string(), "<label>a</label>");
        assert_eq!(
            html.label("E-mail").for_("email").to_string(),
            r#"<label for="email">E-mail</label>"#
        );
        assert_eq!(html.element("nav").to_string(), "<nav></nav>");
        assert_eq!(
            html.fieldset().legend("L").to_string(),
            "<fieldset><legend>L</legend></fieldset>"
        );
        assert_eq!(
            html.div((html.p("a"), html.p("b"))).to_string(),
            "<div><p>a</p><p>b</p></div>"
        );
    }

    #[test]
    fn buttons_have_their_types() {
        let html = html();

        assert_eq!(html.button("Go").to_string(), "<button>Go</button>");
        assert_eq!(
            html.button("Go").type_("button").name("go").to_string(),
            r#"<button type="button" name="go">Go</button>"#
        );
        assert_eq!(
            html.submit("Send").to_string(),
            r#"<button type="submit">Send</button>"#
        );
        assert_eq!(
            html.reset("Clear").to_string(),
            r#"<button type="reset">Clear</button>"#
        );
    }

    #[test]
    fn an_image_has_a_source_and_a_text() {
        let html = html();

        assert_eq!(
            html.img("/a.png", "A").to_string(),
            r#"<img src="/a.png" alt="A">"#
        );
        assert_eq!(
            html.img("/a.png", "").to_string(),
            r#"<img src="/a.png" alt>"#
        );
        assert_eq!(html.img("", "A").to_string(), r#"<img alt="A">"#);
    }

    #[test]
    fn the_class_helper_writes_a_class_attribute() {
        let html = html();

        assert_eq!(
            html.class([("foo", true), ("bar", false), ("baz", true)])
                .as_str(),
            r#"class="foo baz""#
        );
        assert_eq!(html.class("foo foo").as_str(), r#"class="foo""#);
        assert_eq!(html.class(None::<&str>).as_str(), "");
    }

    #[test]
    fn inputs_get_their_type_name_and_id() {
        let html = html();

        assert_eq!(html.input("", "").to_string(), "<input>");
        assert_eq!(html.input("text", "").to_string(), r#"<input type="text">"#);
        assert_eq!(
            html.input("text", "foo").to_string(),
            r#"<input type="text" name="foo" id="foo">"#
        );
        assert_eq!(
            html.text("a").to_string(),
            r#"<input type="text" name="a" id="a">"#
        );
        assert_eq!(
            html.email("a").to_string(),
            r#"<input type="email" name="a" id="a">"#
        );
        assert_eq!(
            html.search("a").to_string(),
            r#"<input type="search" name="a" id="a">"#
        );
        assert_eq!(
            html.hidden("a").to_string(),
            r#"<input type="hidden" name="a" id="a">"#
        );
        assert_eq!(
            html.password("a").to_string(),
            r#"<input type="password" name="a" id="a">"#
        );
        assert_eq!(
            html.number("a").min(0).max(100).step(10).to_string(),
            r#"<input type="number" name="a" id="a" min="0" max="100" step="10">"#
        );
        assert_eq!(
            html.range("a").initial(30).max(100).to_string(),
            r#"<input type="range" name="a" id="a" value="30" max="100">"#
        );
        assert_eq!(
            html.file("a").to_string(),
            r#"<input type="file" name="a" id="a">"#
        );
        assert_eq!(html.file("").to_string(), r#"<input type="file">"#);
    }

    #[test]
    fn a_field_is_filled_in_decided() {
        let html = html().old_input(json!({ "name": "Sebastian", "number": 0 }));

        assert_eq!(
            html.text("name").to_string(),
            r#"<input type="text" name="name" id="name" value="Sebastian">"#
        );
        assert_eq!(
            html.number("number").to_string(),
            r#"<input type="number" name="number" id="number" value="0">"#
        );
        assert_eq!(html.value("name"), Some(json!("Sebastian")));
        assert_eq!(html.value("missing"), None);
        assert_eq!(html.value(""), None);
    }

    #[test]
    fn a_field_is_filled_in_from_the_model() {
        let html = html().model(&json!({
            "name": "Sebastian",
            "email": "sebastian@example.com",
            "number": 0
        }));

        assert_eq!(
            html.text("name").to_string(),
            r#"<input type="text" name="name" id="name" value="Sebastian">"#
        );
        assert_eq!(
            html.email("email").to_string(),
            r#"<input type="email" name="email" id="email" value="sebastian@example.com">"#
        );
        assert_eq!(
            html.input("number", "number").to_string(),
            r#"<input type="number" name="number" id="number" value="0">"#
        );
    }

    #[test]
    fn a_struct_can_be_the_model() {
        #[derive(Serialize)]
        struct User {
            name: &'static str,
            age: u8,
            admin: bool,
        }

        let html = html().model(&User {
            name: "Taylor",
            age: 30,
            admin: true,
        });

        assert_eq!(html.value("name"), Some(json!("Taylor")));
        assert_eq!(
            html.number("age").get_attribute("value").as_deref(),
            Some("30")
        );
        assert!(html.checkbox("admin").has_attribute("checked"));
        assert_eq!(html.end_model().value("name"), None);
    }

    #[test]
    fn an_enum_in_the_model_is_read_as_it_serializes() {
        #[derive(Serialize)]
        #[serde(rename_all = "lowercase")]
        enum Status {
            Pending,
        }

        #[derive(Serialize)]
        enum Role {
            Admin,
        }

        #[derive(Serialize)]
        struct Account {
            status: Status,
            role: Role,
        }

        let html = html().model(&Account {
            status: Status::Pending,
            role: Role::Admin,
        });

        assert_eq!(
            html.text("role").get_attribute("value").as_deref(),
            Some("Admin")
        );
        assert!(
            html.select("status", [("unknown", "Unknown"), ("pending", "Pending")])
                .to_string()
                .contains(r#"<option value="pending" selected="selected">Pending</option>"#)
        );
        assert!(html.radio("role", "Admin").has_attribute("checked"));
    }

    #[test]
    fn a_starting_value_wins_over_the_model() {
        let html = html().model(&json!({ "name": "Sebastian", "terms": true }));

        assert_eq!(
            html.text("name").initial("Freek").to_string(),
            r#"<input type="text" name="name" id="name" value="Freek">"#
        );
        assert_eq!(
            html.text("name").initial(0).to_string(),
            r#"<input type="text" name="name" id="name" value="0">"#
        );
        assert_eq!(
            html.checkbox("terms").initially_checked(false).to_string(),
            r#"<input type="checkbox" name="terms" id="terms" value="1">"#
        );
    }

    #[test]
    fn old_input_wins_over_the_model_and_the_starting_value() {
        let html = html()
            .model(&json!({ "name": "Freek" }))
            .old_input(json!({ "name": "Sebastian" }));

        assert_eq!(
            html.text("name").to_string(),
            r#"<input type="text" name="name" id="name" value="Sebastian">"#
        );
        assert_eq!(
            html.text("name").initial("Alex").to_string(),
            r#"<input type="text" name="name" id="name" value="Sebastian">"#
        );
        assert_eq!(
            html.text("name").value("Alex").to_string(),
            r#"<input type="text" name="name" id="name" value="Alex">"#
        );
    }

    #[test]
    fn a_field_that_was_sent_empty_stays_empty() {
        // The visitor emptied the name, and the form came back.
        let html = html()
            .model(&json!({ "name": "Freek", "bio": "From the model" }))
            .old_input(json!({ "name": null, "bio": null, "email": "freek@example.com" }));

        assert_eq!(
            html.text("name").to_string(),
            r#"<input type="text" name="name" id="name">"#
        );
        assert_eq!(
            html.text("name").initial("Guest").to_string(),
            r#"<input type="text" name="name" id="name">"#
        );
        assert_eq!(
            html.textarea("bio").initial("Start").to_string(),
            r#"<textarea name="bio" id="bio"></textarea>"#
        );
        assert_eq!(html.value("name"), None);
        assert_eq!(html.lookup("name"), (None, true));
        assert_eq!(
            html.lookup("email"),
            (Some(json!("freek@example.com")), true)
        );
    }

    #[test]
    fn a_field_the_form_didnt_send_is_filled_in_as_before() {
        // A field that isn't in what was sent wasn't part of the form, or was disabled.
        let html = html()
            .model(&json!({ "name": "Freek", "city": "Antwerp" }))
            .old_input(json!({ "name": "Sebastian" }));

        assert_eq!(
            html.text("city").to_string(),
            r#"<input type="text" name="city" id="city" value="Antwerp">"#
        );
        assert_eq!(
            html.text("city").initial("Ghent").to_string(),
            r#"<input type="text" name="city" id="city" value="Ghent">"#
        );
        assert_eq!(html.lookup("city"), (Some(json!("Antwerp")), false));
        assert!(
            html.select("city", [("Antwerp", "Antwerp")])
                .to_string()
                .contains(r#"selected="selected""#)
        );
    }

    #[test]
    fn each_form_of_a_page_takes_only_its_own_input() {
        let page = html()
            .csrf_token("abc")
            .model(&json!({ "email": "model@example.com", "remember": true }));

        // The login form came back with errors, with "remember me" unchecked.
        let returned = page
            .clone()
            .old_input(json!({ "_form": "login", "email": "typed@example.com" }));

        let login = returned.clone().for_form("login");
        let register = returned.clone().for_form("register");

        assert_eq!(
            login.email("email").get_attribute("value").as_deref(),
            Some("typed@example.com")
        );
        assert!(!login.checkbox("remember").has_attribute("checked"));

        // The other form, and fields outside any named form, are as they were.
        for other in [&register, &returned] {
            assert_eq!(
                other.email("email").get_attribute("value").as_deref(),
                Some("model@example.com")
            );
            assert!(other.checkbox("remember").has_attribute("checked"));
            assert!(
                other
                    .checkbox("terms")
                    .initially_checked(true)
                    .has_attribute("checked")
            );
        }

        // Input that names no form belongs to the forms without a name.
        let unnamed = page.old_input(json!({ "email": "typed@example.com" }));

        assert_eq!(
            unnamed.email("email").get_attribute("value").as_deref(),
            Some("typed@example.com")
        );
        assert_eq!(
            unnamed
                .clone()
                .for_form("login")
                .email("email")
                .get_attribute("value")
                .as_deref(),
            Some("model@example.com")
        );

        // A named form says its name in a hidden field.
        assert_eq!(
            login.form("POST", "/login").unwrap().to_string(),
            concat!(
                r#"<form method="POST" action="/login">"#,
                r#"<input type="hidden" name="_token" value="abc" autocomplete="off">"#,
                r#"<input type="hidden" name="_form" value="login">"#,
                "</form>"
            )
        );
        assert_eq!(
            login.form("GET", "/search").unwrap().to_string(),
            r#"<form method="GET" action="/search"><input type="hidden" name="_form" value="login"></form>"#
        );
    }

    #[test]
    fn names_with_brackets_are_read_as_paths() {
        let model = json!({
            "name": { "first_name": "Sebastian" },
            "relation": { "contact": { "email": "sebastian@example.com" }, "order": { "number": 0 } },
            "options": { "option_1": "1" }
        });
        let html = html().model(&model);

        assert_eq!(
            html.text("name[first_name]").to_string(),
            r#"<input type="text" name="name[first_name]" id="name[first_name]" value="Sebastian">"#
        );
        assert_eq!(
            html.email("relation[contact][email]").to_string(),
            r#"<input type="email" name="relation[contact][email]" id="relation[contact][email]" value="sebastian@example.com">"#
        );
        assert_eq!(
            html.number("relation[order][number]")
                .get_attribute("value")
                .as_deref(),
            Some("0")
        );
        assert!(html.checkbox("options[option_1]").has_attribute("checked"));
        assert!(!html.checkbox("options[option_2]").has_attribute("checked"));

        let html = html
            .old_input(json!({ "name": { "1": { "a": "Old" } }, "options": { "option_2": "1" } }));

        assert_eq!(
            html.text("name[1][a]").get_attribute("value").as_deref(),
            Some("Old")
        );
        assert!(!html.checkbox("options[option_1]").has_attribute("checked"));
        assert!(html.checkbox("options[option_2]").has_attribute("checked"));
    }

    #[test]
    fn a_password_is_never_filled_in() {
        let html = html()
            .model(&json!({ "password": "abc", "secret": "abc" }))
            .old_input(json!({}));

        assert_eq!(
            html.password("password").to_string(),
            r#"<input type="password" name="password" id="password">"#
        );
        assert_eq!(
            html.input("password", "secret").to_string(),
            r#"<input type="password" name="secret" id="secret">"#
        );

        let html = html.old_input(json!({ "password": "typed" }));

        assert!(!html.password("password").has_attribute("value"));
        assert_eq!(
            html.password("password")
                .initial("given")
                .get_attribute("value")
                .as_deref(),
            Some("given")
        );
    }

    #[test]
    fn true_and_false_fill_a_field_in_as_one_and_nothing() {
        let html = html().model(&json!({ "yes": true, "no": false, "list": [1], "nothing": null }));

        assert_eq!(
            html.text("yes").get_attribute("value").as_deref(),
            Some("1")
        );
        assert_eq!(
            html.text("no").to_string(),
            r#"<input type="text" name="no" id="no" value>"#
        );
        assert!(!html.text("list").has_attribute("value"));
        assert!(!html.text("nothing").has_attribute("value"));
    }

    #[test]
    fn date_and_time_fields_write_what_they_read() {
        let html = html().model(&json!({
            "at": "2017-09-04T23:33:32",
            "created_at": "2026-10-05T14:30:00Z",
            "words": "notadate",
            "blank": ""
        }));

        assert_eq!(html.date("").to_string(), r#"<input type="date">"#);
        assert_eq!(
            html.date("at").to_string(),
            r#"<input type="date" name="at" id="at" value="2017-09-04">"#
        );
        assert_eq!(
            html.datetime("at").to_string(),
            r#"<input type="datetime-local" name="at" id="at" value="2017-09-04T23:33:32">"#
        );
        assert_eq!(
            html.time("at").to_string(),
            r#"<input type="time" name="at" id="at" value="23:33:32">"#
        );
        assert_eq!(
            html.datetime("created_at")
                .get_attribute("value")
                .as_deref(),
            Some("2026-10-05T14:30:00")
        );
        assert_eq!(
            html.date("words").get_attribute("value").as_deref(),
            Some("notadate")
        );
        assert_eq!(
            html.date("blank").to_string(),
            r#"<input type="date" name="blank" id="blank" value>"#
        );
        assert_eq!(
            html.date("d")
                .initial("2017-09-04T23:33:32")
                .get_attribute("value")
                .as_deref(),
            Some("2017-09-04")
        );
        assert_eq!(
            html.time("t")
                .initial("11:30")
                .get_attribute("value")
                .as_deref(),
            Some("11:30:00")
        );
        // A plain input of the same type writes the value as it is.
        assert_eq!(
            html.input("date", "at").get_attribute("value").as_deref(),
            Some("2017-09-04T23:33:32")
        );
    }

    #[test]
    fn a_checkbox_sends_one_unless_told_otherwise() {
        let html = html();

        assert_eq!(
            html.checkbox("").to_string(),
            r#"<input type="checkbox" value="1">"#
        );
        assert_eq!(
            html.checkbox("my_checkbox").to_string(),
            r#"<input type="checkbox" name="my_checkbox" id="my_checkbox" value="1">"#
        );
        assert_eq!(
            html.checkbox("my_checkbox")
                .initially_checked(true)
                .to_string(),
            r#"<input type="checkbox" name="my_checkbox" id="my_checkbox" value="1" checked="checked">"#
        );
        assert_eq!(
            html.checkbox_with_value("my_checkbox", "foo")
                .checked()
                .to_string(),
            r#"<input type="checkbox" name="my_checkbox" id="my_checkbox" value="foo" checked="checked">"#
        );
        assert_eq!(
            html.checkbox_with_value("my_checkbox", 0).to_string(),
            r#"<input type="checkbox" name="my_checkbox" id="my_checkbox" value="0">"#
        );
    }

    #[test]
    fn a_checkbox_is_checked_by_old_input_or_the_model() {
        let model = json!({ "on": true, "one": "1", "zero": "0", "off": false, "text": "yes" });
        let fresh = html().model(&model);

        for (name, checked) in [
            ("on", true),
            ("one", true),
            ("text", true),
            ("zero", false),
            ("off", false),
            ("missing", false),
        ] {
            assert_eq!(
                fresh.checkbox(name).has_attribute("checked"),
                checked,
                "{name}"
            );
        }

        // The form came back, and only `zero` and `off` were checked.
        let returned = fresh.old_input(json!({ "zero": "1", "off": "1", "_token": "t" }));

        for (name, checked) in [("on", false), ("one", false), ("zero", true), ("off", true)] {
            assert_eq!(
                returned.checkbox(name).has_attribute("checked"),
                checked,
                "{name}"
            );
        }

        // A box the visitor unchecked stays unchecked, however it's told to start.
        assert!(
            !returned
                .checkbox("on")
                .initially_checked(true)
                .has_attribute("checked")
        );
        // One the visitor checked stays checked.
        assert!(
            returned
                .checkbox("zero")
                .initially_checked(false)
                .has_attribute("checked")
        );
        // `checked` still always wins.
        assert!(returned.checkbox("on").checked().has_attribute("checked"));
    }

    #[test]
    fn a_checkbox_starts_the_way_it_is_told_to() {
        let html = html().model(&json!({ "on": true, "off": false }));

        assert!(
            html.checkbox("new")
                .initially_checked(true)
                .has_attribute("checked")
        );
        assert!(
            html.checkbox("off")
                .initially_checked(true)
                .has_attribute("checked")
        );
        assert!(
            !html
                .checkbox("on")
                .initially_checked(false)
                .has_attribute("checked")
        );
    }

    #[test]
    fn a_group_of_checkboxes_is_checked_from_a_list() {
        let fresh = html().model(&json!({ "roles": ["editor", 7] }));

        assert_eq!(
            fresh.checkbox_with_value("roles[]", "editor").to_string(),
            r#"<input type="checkbox" name="roles[]" id="roles[]" value="editor" checked="checked">"#
        );
        assert!(
            fresh
                .checkbox_with_value("roles[]", 7)
                .has_attribute("checked")
        );
        assert!(
            !fresh
                .checkbox_with_value("roles[]", "admin")
                .has_attribute("checked")
        );

        let returned = fresh.clone().old_input(json!({ "roles": ["admin"] }));

        assert!(
            returned
                .checkbox_with_value("roles[]", "admin")
                .has_attribute("checked")
        );
        assert!(
            !returned
                .checkbox_with_value("roles[]", "editor")
                .has_attribute("checked")
        );

        // The form came back with every box unchecked, so nothing was sent for the list.
        let emptied = fresh.old_input(json!({ "name": "Taylor" }));

        assert!(
            !emptied
                .checkbox_with_value("roles[]", "editor")
                .has_attribute("checked")
        );
    }

    #[test]
    fn a_radio_button_is_checked_when_its_value_is_the_fields() {
        let html = html().model(&json!({ "color": "green", "is_admin": "0", "level": 2 }));

        assert_eq!(
            html.div((
                html.radio("color", "red"),
                html.radio("color", "green"),
                html.radio("color", "blue"),
            ))
            .to_string(),
            concat!(
                "<div>",
                r#"<input type="radio" name="color" id="color_red" value="red">"#,
                r#"<input type="radio" name="color" id="color_green" value="green" checked="checked">"#,
                r#"<input type="radio" name="color" id="color_blue" value="blue">"#,
                "</div>"
            )
        );
        assert!(!html.radio("is_admin", "1").has_attribute("checked"));
        assert!(html.radio("is_admin", "0").has_attribute("checked"));
        assert!(html.radio("level", 2).has_attribute("checked"));
        assert_eq!(
            html.radio("size", "Extra Large!")
                .get_attribute("id")
                .as_deref(),
            Some("size_extra-large")
        );
        assert_eq!(
            html.radio("", "x").to_string(),
            r#"<input type="radio" value="x">"#
        );
        assert!(
            html.radio("color", "red")
                .checked()
                .has_attribute("checked")
        );

        // A group starts with the button that says so, until the model or the visitor choose.
        assert!(
            html.radio("size", "m")
                .initially_checked(true)
                .has_attribute("checked")
        );
        assert!(
            !html
                .radio("color", "red")
                .initially_checked(true)
                .has_attribute("checked")
        );
        assert!(
            html.radio("color", "green")
                .initially_checked(true)
                .has_attribute("checked")
        );

        let html = html.old_input(json!({ "color": "blue" }));

        assert!(html.radio("color", "blue").has_attribute("checked"));
        assert!(!html.radio("color", "green").has_attribute("checked"));
        assert!(
            !html
                .radio("color", "red")
                .initially_checked(true)
                .has_attribute("checked")
        );
        // Nothing was chosen in a group that the form has, so nothing is checked.
        assert!(
            !html
                .radio("size", "m")
                .initially_checked(true)
                .has_attribute("checked")
        );
    }

    #[test]
    fn a_textarea_is_filled_in_like_a_field() {
        let html = html().model(&json!({ "bio": "From <the> model" }));

        assert_eq!(
            html.textarea("bio").to_string(),
            r#"<textarea name="bio" id="bio">From &lt;the&gt; model</textarea>"#
        );
        assert_eq!(
            html.textarea("bio").initial("Start").to_string(),
            r#"<textarea name="bio" id="bio">Start</textarea>"#
        );
        assert_eq!(html.textarea("").to_string(), "<textarea></textarea>");

        let html = html.old_input(json!({ "bio": "Typed" }));

        assert_eq!(
            html.textarea("bio").initial("Start").to_string(),
            r#"<textarea name="bio" id="bio">Typed</textarea>"#
        );
        assert_eq!(
            html.textarea("bio").value("Always").to_string(),
            r#"<textarea name="bio" id="bio">Always</textarea>"#
        );
    }

    #[test]
    fn a_select_has_its_choice_selected() {
        let options = [("value1", "text1"), ("value2", "text2")];
        let html = html();

        assert_eq!(html.select("", ()).to_string(), "<select></select>");
        assert_eq!(
            html.select("select", options).to_string(),
            concat!(
                r#"<select name="select" id="select">"#,
                r#"<option value="value1">text1</option>"#,
                r#"<option value="value2">text2</option>"#,
                "</select>"
            )
        );
        assert_eq!(
            html.select("select", options).initial("value1").to_string(),
            concat!(
                r#"<select name="select" id="select">"#,
                r#"<option value="value1" selected="selected">text1</option>"#,
                r#"<option value="value2">text2</option>"#,
                "</select>"
            )
        );

        let html = html.model(&json!({ "select": "value2", "status": 1 }));

        assert!(
            html.select("select", options)
                .to_string()
                .contains(r#"<option value="value2" selected="selected">"#)
        );
        assert!(
            html.select("status", [(0, "Unknown"), (1, "Pending"), (2, "Complete")])
                .to_string()
                .contains(r#"<option value="1" selected="selected">Pending</option>"#)
        );

        let html = html.old_input(json!({ "select": "value1" }));
        let select = html.select("select", options).initial("value2").to_string();

        assert!(select.contains(r#"<option value="value1" selected="selected">"#));
        assert!(!select.contains(r#"<option value="value2" selected="selected">"#));
    }

    #[test]
    fn a_multiselect_has_its_choices_selected_and_sends_a_list() {
        let options = [
            ("value1", "text1"),
            ("value2", "text2"),
            ("value3", "text3"),
        ];

        assert_eq!(
            html()
                .multiselect("select", options)
                .initial(["value1", "value2"])
                .to_string(),
            concat!(
                r#"<select name="select[]" id="select" multiple>"#,
                r#"<option value="value1" selected="selected">text1</option>"#,
                r#"<option value="value2" selected="selected">text2</option>"#,
                r#"<option value="value3">text3</option>"#,
                "</select>"
            )
        );

        let html = html().model(&json!({ "select": ["value3", "value1"] }));

        assert_eq!(
            html.multiselect("select", options)
                .to_string()
                .matches("selected=")
                .count(),
            2
        );

        // The form came back with nothing chosen, which sends nothing for the field.
        let html = html.old_input(json!({ "name": "Taylor" }));

        assert_eq!(
            html.multiselect("select", options)
                .initial(["value1"])
                .to_string()
                .matches("selected=")
                .count(),
            0
        );
        // A select that takes one is always sent, so a missing one wasn't in the form.
        assert_eq!(
            html.select("select", options)
                .to_string()
                .matches("selected=")
                .count(),
            1
        );
    }

    #[test]
    fn an_option_has_a_text_and_a_value() {
        assert_eq!(
            html().option("One", 1).to_string(),
            r#"<option value="1">One</option>"#
        );
        assert_eq!(
            html().option("One", 1).selected().to_string(),
            r#"<option value="1" selected="selected">One</option>"#
        );
    }

    #[test]
    fn a_form_posts_and_carries_its_token() {
        let html = token();

        assert_eq!(
            html.form("POST", None).unwrap().to_string(),
            r#"<form method="POST"><input type="hidden" name="_token" value="abc" autocomplete="off"></form>"#
        );
        assert_eq!(
            html.form("post", "/submit").unwrap().to_string(),
            r#"<form method="POST" action="/submit"><input type="hidden" name="_token" value="abc" autocomplete="off"></form>"#
        );
        assert_eq!(
            html.form("POST", "/submit")
                .unwrap()
                .target("_blank")
                .to_string(),
            r#"<form method="POST" action="/submit" target="_blank"><input type="hidden" name="_token" value="abc" autocomplete="off"></form>"#
        );
        assert_eq!(
            html.form("POST", "").unwrap().open().as_str(),
            r#"<form method="POST"><input type="hidden" name="_token" value="abc" autocomplete="off">"#
        );
    }

    #[test]
    fn a_form_takes_its_action_borrowed_or_owned() {
        use std::borrow::Cow;

        let html = html();
        let owned = String::from("/posts/7");
        let with_action = r#"<form method="GET" action="/posts/7"></form>"#;
        let without = r#"<form method="GET"></form>"#;

        for form in [
            html.form("GET", "/posts/7"),
            html.form("GET", owned.as_str()),
            html.form("GET", &owned),
            html.form("GET", Some("/posts/7")),
            html.form("GET", Some(owned.as_str())),
            html.form("GET", Cow::Borrowed("/posts/7")),
            // What `format!` and `route!` return.
            html.form("GET", format!("/posts/{}", 7)),
            html.form("GET", owned.clone()),
        ] {
            assert_eq!(form.unwrap().to_string(), with_action);
        }

        for form in [
            html.form("GET", None),
            html.form("GET", None::<&str>),
            html.form("GET", ""),
            html.form("GET", String::new()),
            html.form("GET", Some("")),
        ] {
            assert_eq!(form.unwrap().to_string(), without);
        }
    }

    #[test]
    fn put_patch_and_delete_are_carried_in_a_hidden_field() {
        let html = token();

        for method in ["PUT", "PATCH", "DELETE", "delete"] {
            let upper = method.to_uppercase();

            assert_eq!(
                html.form(method, "/submit").unwrap().to_string(),
                format!(
                    concat!(
                        r#"<form method="POST" action="/submit">"#,
                        r#"<input type="hidden" name="_method" value="{}">"#,
                        r#"<input type="hidden" name="_token" value="abc" autocomplete="off">"#,
                        "</form>"
                    ),
                    upper
                )
            );
        }
    }

    #[test]
    fn a_get_form_needs_no_token() {
        assert_eq!(
            html().form("GET", "/search").unwrap().to_string(),
            r#"<form method="GET" action="/search"></form>"#
        );
        assert_eq!(
            html().form("get", None).unwrap().name("search").to_string(),
            r#"<form method="GET" name="search"></form>"#
        );
    }

    #[test]
    fn a_form_without_a_session_says_what_it_needs() {
        let error = html().form("POST", "/submit").unwrap_err();

        assert!(error.to_string().contains("needs a session"), "{error}");
        assert!(html().token().is_err());
    }

    #[test]
    fn the_token_field_holds_the_token() {
        assert_eq!(
            token().token().unwrap().to_string(),
            r#"<input type="hidden" name="_token" value="abc" autocomplete="off">"#
        );
    }
}
