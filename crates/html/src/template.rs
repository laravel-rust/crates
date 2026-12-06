//! The `html()` function of templates.
//!
//! In a template every method returns finished markup, and what the element methods do in
//! Rust is done with keyword arguments: `html().text("name", placeholder="Name", required=true)`.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use laravel::view::Html;
use laravel::view::minijinja::value::{Kwargs, Object, Value, ValueKind};
use laravel::view::minijinja::{Error, ErrorKind, State};
use serde_json::Value as Json;

use crate::attributes::is_attribute_name;
use crate::elements::{
    Button, Fieldset, Form, Img, Input, Items, Label, Optgroup, OptionElement, Select,
};
use crate::source::{self, Source, sealed};
use crate::values::Sent;
use crate::{Builder, Child, Element};

/// The temporary value a render keeps the bound model in.
const MODEL: &str = "laravel_html::model";

/// The temporary value a render keeps the name of the form that is open in.
const FORM: &str = "laravel_html::form";

/// The temporary value a render keeps what it found out about the view's old input in.
const RETURNED: &str = "laravel_html::returned";

/// The key the framework keeps old input under that a view was given directly, with
/// `View::with_input`. A template can't read it, but it can see that it's there.
const ATTACHED_OLD_INPUT: &str = "laravel::old_input";

/// The session key the framework flashes a form's input under.
const FLASHED_OLD_INPUT: &str = "_old_input";

/// A function of your own on `html()`, added with
/// [`HtmlServiceProvider::with_macro`](crate::HtmlServiceProvider::with_macro).
pub(crate) type Macro =
    dyn for<'a> Fn(&Builder<TemplateScope<'a>>, &[Value]) -> laravel::Result<Html> + Send + Sync;

pub(crate) type Macros = BTreeMap<String, Arc<Macro>>;

/// What the builder reads while a template is being rendered: the old input and the session of
/// the view, the model the template bound with `html().model(..)`, and the name of the form
/// it opened.
///
/// You meet it when you write a function for templates yourself, as the type of the builder
/// that [`Builder::for_template`] and [`with_macro`](crate::HtmlServiceProvider::with_macro)
/// give you. It has nothing to call.
pub struct TemplateScope<'a> {
    state: &'a dyn Scope,
    model: Option<Arc<Json>>,
    form: Option<String>,
    came_back: bool,
}

/// What a scope needs from the template being rendered.
trait Scope {
    fn call(&self, function: &str, args: &[Value]) -> Result<Value, Error>;
}

impl Scope for State<'_, '_> {
    fn call(&self, function: &str, args: &[Value]) -> Result<Value, Error> {
        self.lookup(function)
            .ok_or_else(|| Error::from(ErrorKind::UnknownFunction))?
            .call(self, args)
    }
}

/// What the framework's `old(..)` is given as its default, to tell a field that wasn't sent
/// from one that was sent empty.
#[derive(Debug)]
struct NotSent;

impl Object for NotSent {}

/// What the view's old input has at a path, whichever form it came from.
fn old(scope: &dyn Scope, path: &str) -> Sent {
    // The framework's own `old(..)` reads both places old input can be in.
    let Ok(value) = scope.call("old", &[Value::from(path), Value::from_object(NotSent)]) else {
        return Sent::Nothing;
    };

    if value.downcast_object_ref::<NotSent>().is_some() {
        return Sent::Nothing;
    }

    match serde_json::to_value(&value) {
        Ok(value) if !value.is_null() => Sent::Value(value),
        _ => Sent::Empty,
    }
}

impl<'a> TemplateScope<'a> {
    fn new(state: &'a State<'_, '_>) -> Self {
        let model = state
            .get_temp(MODEL)
            .and_then(|model| model.downcast_object::<BoundModel>())
            .map(|model| Arc::clone(&model.0));
        let form = state
            .get_temp(FORM)
            .and_then(|form| form.as_str().map(str::to_owned));

        // The old input of a view is the same for every field, so it's looked at once.
        let returned = state.get_or_set_temp_object(RETURNED, || Returned::of(state));

        // It belongs to the form that names itself in it, or to the forms without a name.
        let came_back = returned.any && returned.sent_by == form;

        Self {
            state,
            model,
            form,
            came_back,
        }
    }
}

/// Whether the view has old input, and which form sent it.
#[derive(Debug)]
struct Returned {
    any: bool,
    sent_by: Option<String>,
}

impl Object for Returned {}

impl Returned {
    fn of(state: &State<'_, '_>) -> Self {
        // Old input comes with the view, or from the session after a redirect back.
        let any = state.lookup(ATTACHED_OLD_INPUT).is_some()
            || Scope::call(state, "session", &[Value::from(FLASHED_OLD_INPUT)])
                .is_ok_and(|input| input.len().is_some_and(|fields| fields > 0));

        let sent_by = match old(state, source::FORM) {
            Sent::Value(Json::String(name)) if any => Some(name),
            _ => None,
        };

        Self { any, sent_by }
    }
}

impl fmt::Debug for TemplateScope<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TemplateScope")
            .field("model", &self.model)
            .field("form", &self.form)
            .field("came_back", &self.came_back)
            .finish_non_exhaustive()
    }
}

impl sealed::Sealed for TemplateScope<'_> {}

impl Source for TemplateScope<'_> {
    fn came_back(&self) -> bool {
        self.came_back
    }

    fn sent(&self, path: &str) -> Sent {
        if self.came_back {
            old(self.state, path)
        } else {
            Sent::Nothing
        }
    }

    fn bound_model(&self) -> Option<&Json> {
        self.model.as_deref()
    }

    fn token(&self) -> laravel::Result<String> {
        self.state
            .call("csrf_token", &[])
            .ok()
            .and_then(|token| token.as_str().map(str::to_owned))
            .filter(|token| !token.is_empty())
            .ok_or_else(|| {
                laravel::Error::msg(
                    "a form's CSRF token needs a session: views of routes in the `web` group have one, and a `GET` form needs none",
                )
            })
    }

    fn form(&self) -> Option<&str> {
        self.form.as_deref()
    }
}

impl<'a> Builder<TemplateScope<'a>> {
    /// A builder for a function you add to templates yourself. It fills fields in from the
    /// view's old input and from the model the template bound with `html().model(..)`, and
    /// gives forms the session's CSRF token, as `html()` does in the template.
    ///
    /// ```
    /// use laravel::view::minijinja::{Environment, State, Value};
    /// use laravel_html::Builder;
    ///
    /// fn search_box(state: &State<'_, '_>, name: &str) -> Value {
    ///     let html = Builder::for_template(state);
    ///     let field = html.div(html.search(name).placeholder("Search")).class("search");
    ///
    ///     Value::from_safe_string(field.to_string())
    /// }
    ///
    /// fn configure(environment: &mut Environment<'static>) {
    ///     environment.add_function("search_box", search_box);
    /// }
    /// ```
    ///
    /// Register the function with `views.minijinja(configure)` inside `with_views`, as for
    /// any [function of your own](https://laravel.com/rust/docs/templates#custom-filters-and-functions).
    /// To add a method to `html()` itself, use
    /// [`HtmlServiceProvider::with_macro`](crate::HtmlServiceProvider::with_macro).
    #[must_use]
    pub fn for_template(state: &'a State<'_, '_>) -> Self {
        Self::with_source(TemplateScope::new(state))
    }
}

/// The model a template bound, kept for the rest of the render.
#[derive(Debug)]
struct BoundModel(Arc<Json>);

impl Object for BoundModel {}

/// The object behind `html()` in templates.
pub(crate) struct TemplateHtml {
    pub(crate) macros: Arc<Macros>,
}

impl fmt::Debug for TemplateHtml {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TemplateHtml")
            .field("macros", &self.macros.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl Object for TemplateHtml {
    /// `html()` is the builder itself, so that templates read like the Rust code.
    fn call(self: &Arc<Self>, _: &State<'_, '_>, args: &[Value]) -> Result<Value, Error> {
        if args.is_empty() {
            Ok(Value::from_dyn_object(Arc::clone(self)))
        } else {
            Err(Error::new(
                ErrorKind::TooManyArguments,
                "`html()` takes no arguments: call a method on it, as in `html().text(\"name\")`",
            ))
        }
    }

    fn call_method(
        self: &Arc<Self>,
        state: &State<'_, '_>,
        method: &str,
        args: &[Value],
    ) -> Result<Value, Error> {
        dispatch(&self.macros, state, method, args)
    }

    /// The builder writes nothing, so `{{ html().model(user) }}` leaves no trace.
    fn render(self: &Arc<Self>, _: &mut fmt::Formatter<'_>) -> fmt::Result {
        Ok(())
    }
}

/// One call of a method on `html()`: its arguments, and its keyword arguments in the order
/// they were written.
struct Call<'a> {
    method: &'a str,
    args: &'a [Value],
    options: Vec<(String, Value)>,
}

impl<'a> Call<'a> {
    fn new(method: &'a str, args: &'a [Value]) -> Result<Self, Error> {
        let (args, options) = match args.split_last() {
            Some((last, args)) if last.is_kwargs() => {
                let kwargs = Kwargs::try_from(last.clone())?;
                let options = kwargs
                    .args()
                    .map(|name| Ok((name.to_owned(), kwargs.get::<Value>(name)?)))
                    .collect::<Result<_, Error>>()?;

                (args, options)
            }
            _ => (args, Vec::new()),
        };

        Ok(Self {
            method,
            args,
            options,
        })
    }

    /// Refuse more arguments than the method has, so that a misplaced one isn't lost quietly.
    fn at_most(&self, arguments: usize) -> Result<(), Error> {
        if self.args.len() <= arguments {
            return Ok(());
        }

        Err(Error::new(
            ErrorKind::TooManyArguments,
            match arguments {
                0 => format!("`html().{}()` takes no arguments", self.method),
                1 => format!("`html().{}(..)` takes one argument", self.method),
                _ => format!(
                    "`html().{}(..)` takes at most {arguments} arguments: write attributes as keywords, as in `class=\"..\"`",
                    self.method
                ),
            },
        ))
    }

    /// An argument that was given and isn't `none`.
    fn arg(&self, index: usize) -> Option<&'a Value> {
        self.args.get(index).filter(|value| present(value))
    }

    /// An argument as text.
    fn text(&self, index: usize) -> Option<String> {
        self.arg(index).and_then(scalar)
    }

    /// An argument that the method can't do without.
    fn required(&self, index: usize, what: &str) -> Result<String, Error> {
        self.text(index).ok_or_else(|| {
            Error::new(
                ErrorKind::MissingArgument,
                format!("`html().{}(..)` needs {what}", self.method),
            )
        })
    }

    /// An argument as what an element holds.
    fn children(&self, index: usize) -> Result<Vec<Child>, Error> {
        self.args
            .get(index)
            .map_or_else(|| Ok(Vec::new()), children)
    }

    /// Take a keyword argument out, so that it isn't written as an attribute.
    fn option(&mut self, name: &str) -> Option<Value> {
        let index = self.options.iter().position(|(option, _)| option == name)?;
        let (_, value) = self.options.remove(index);

        present(&value).then_some(value)
    }

    /// An argument, or the keyword argument of the same meaning when the argument isn't given.
    fn arg_or_option(&mut self, index: usize, name: &str) -> Option<Value> {
        let option = self.option(name);

        self.arg(index).cloned().or(option)
    }
}

/// Whether a value was given: it isn't undefined and it isn't `none`.
fn present(value: &Value) -> bool {
    !value.is_undefined() && !value.is_none()
}

/// A text, a number or a boolean as the text of an attribute. `true` is `1` and `false` is
/// empty, as they are in a form.
fn scalar(value: &Value) -> Option<String> {
    match value.kind() {
        ValueKind::String => value.as_str().map(str::to_owned),
        ValueKind::Number => Some(value.to_string()),
        ValueKind::Bool => Some(String::from(if value.is_true() { "1" } else { "" })),
        _ => None,
    }
}

/// One value or a list of values as texts, as a select's selection is.
fn scalars(value: &Value) -> Result<Vec<String>, Error> {
    match value.kind() {
        ValueKind::Seq | ValueKind::Iterable => {
            Ok(value.try_iter()?.filter_map(|item| scalar(&item)).collect())
        }
        _ => Ok(scalar(value).into_iter().collect()),
    }
}

fn invalid(reason: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidOperation, reason.into())
}

fn failed(error: &laravel::Error) -> Error {
    invalid(error.to_string())
}

/// What an element holds, from a template's value: text is escaped, markup that the template
/// marked safe (as every `html()` method's result is) is written as it is, and a list holds
/// several of them.
fn children(value: &Value) -> Result<Vec<Child>, Error> {
    match value.kind() {
        ValueKind::Undefined | ValueKind::None => Ok(Vec::new()),
        ValueKind::String if value.is_safe() => Ok(vec![Child::Raw(
            value.as_str().unwrap_or_default().to_owned(),
        )]),
        ValueKind::String | ValueKind::Number | ValueKind::Bool => {
            Ok(vec![Child::Text(value.to_string())])
        }
        ValueKind::Seq | ValueKind::Iterable => {
            let mut all = Vec::new();

            for item in value.try_iter()? {
                all.extend(children(&item)?);
            }

            Ok(all)
        }
        kind => Err(invalid(format!(
            "an element holds text, markup or a list of them, not a {kind}"
        ))),
    }
}

/// Classes from text, a list, or a map of classes to whether they're on. Lists may hold maps,
/// as in `["btn", {"active": is_active}]`.
fn classes(value: &Value) -> Result<Vec<String>, Error> {
    let split = |text: &str| text.split_whitespace().map(str::to_owned).collect();

    match value.kind() {
        ValueKind::Undefined | ValueKind::None | ValueKind::Bool => Ok(Vec::new()),
        ValueKind::String => Ok(split(value.as_str().unwrap_or_default())),
        ValueKind::Number => Ok(vec![value.to_string()]),
        ValueKind::Map => {
            let mut all = Vec::new();

            for class in value.try_iter()? {
                if value.get_item(&class)?.is_true() {
                    all.extend::<Vec<String>>(split(&class.to_string()));
                }
            }

            Ok(all)
        }
        ValueKind::Seq | ValueKind::Iterable => {
            let mut all = Vec::new();

            for item in value.try_iter()? {
                all.extend(classes(&item)?);
            }

            Ok(all)
        }
        kind => Err(invalid(format!(
            "classes are text, a list or a map of classes to switches, not a {kind}"
        ))),
    }
}

/// The entries of a map, with their keys as text.
fn entries(map: &Value, what: &str) -> Result<Vec<(String, Value)>, Error> {
    if map.kind() != ValueKind::Map {
        return Err(invalid(format!(
            "`{what}` is a map of names to values, not a {}",
            map.kind()
        )));
    }

    map.try_iter()?
        .map(|key| {
            let value = map.get_item(&key)?;
            let key = key.as_str().map_or_else(|| key.to_string(), str::to_owned);

            Ok((key, value))
        })
        .collect()
}

/// Set one attribute the way templates mean it: text and numbers are values, `true` writes
/// the attribute, and `false` or `none` takes it away.
fn attribute(element: Element, name: &str, value: &Value) -> Result<Element, Error> {
    if name == "class" {
        return Ok(element.class(classes(value)?));
    }

    if !is_attribute_name(name) {
        return Err(invalid(format!(
            "`{name}` can't be the name of an attribute"
        )));
    }

    match value.kind() {
        ValueKind::Undefined | ValueKind::None => Ok(element.forget_attribute(name)),
        ValueKind::Bool if name == "autocomplete" => {
            Ok(element.attribute(name, if value.is_true() { "on" } else { "off" }))
        }
        ValueKind::Bool if !value.is_true() => Ok(element.forget_attribute(name)),
        // The three that are written with their own name as the value.
        ValueKind::Bool if matches!(name, "checked" | "disabled" | "selected") => {
            Ok(element.attribute(name, name))
        }
        ValueKind::Bool => Ok(element.flag(name)),
        ValueKind::String => Ok(element.attribute(name, value.as_str().unwrap_or_default())),
        ValueKind::Number => Ok(element.attribute(name, value)),
        ValueKind::Map if name == "style" => {
            let style: Vec<(String, Value)> = entries(value, "style")?;

            Ok(element.style(style))
        }
        kind => Err(invalid(format!(
            "the `{name}` attribute is text, a number, `true` or `false`, not a {kind}"
        ))),
    }
}

/// Write the keyword arguments that are left as attributes.
///
/// A keyword can't hold a dash, so `aria_label` stands for `aria-label`, and one that ends in
/// an underscore stands for the name without it, as `for_` does for `for`. `data` and `aria`
/// take a map of the attributes after the dash, and `attrs` takes a map of attributes whose
/// names are written as they are.
fn attributes(mut element: Element, options: Vec<(String, Value)>) -> Result<Element, Error> {
    for (option, value) in options {
        match option.as_str() {
            "attrs" | "attributes" => {
                if present(&value) {
                    for (name, value) in entries(&value, &option)? {
                        element = attribute(element, &name, &value)?;
                    }
                }
            }
            "data" | "aria" if value.kind() == ValueKind::Map => {
                for (name, value) in entries(&value, &option)? {
                    element = attribute(element, &format!("{option}-{name}"), &value)?;
                }
            }
            _ => {
                let name = option
                    .strip_suffix('_')
                    .unwrap_or(&option)
                    .replace('_', "-");

                element = attribute(element, &name, &value)?;
            }
        }
    }

    Ok(element)
}

/// The markup of an element, with the keyword arguments that are left as its attributes.
fn finish(element: impl Into<Element>, call: Call<'_>) -> Result<Value, Error> {
    let element = attributes(element.into(), call.options)?;

    Ok(Value::from_safe_string(element.to_string()))
}

fn safe(markup: impl fmt::Display) -> Value {
    Value::from_safe_string(markup.to_string())
}

/// `modelForm` and `model_form` are the same method.
fn snake_case(method: &str) -> String {
    let mut name = String::with_capacity(method.len() + 4);

    for character in method.chars() {
        if character.is_ascii_uppercase() {
            if !name.is_empty() {
                name.push('_');
            }

            name.push(character.to_ascii_lowercase());
        } else {
            name.push(character);
        }
    }

    name
}

pub(crate) fn macro_name(name: &str) -> String {
    snake_case(name)
}

/// The names of the fields that a list of maps gives its options' values and texts in.
struct OptionFields {
    value: String,
    text: String,
}

/// The options of a select: a map of values to texts, in which a map or a list is a group of
/// options, or a list of pairs, of texts, or of maps.
fn options(value: &Value, fields: &OptionFields) -> Result<Vec<Child>, Error> {
    let option = |value: &Value, text: &Value| -> Option<Child> {
        Some(
            OptionElement::new()
                .value(scalar(value)?)
                .text(scalar(text)?)
                .into(),
        )
    };

    match value.kind() {
        ValueKind::Undefined | ValueKind::None => Ok(Vec::new()),
        ValueKind::Map => {
            let mut all = Vec::new();

            for key in value.try_iter()? {
                let item = value.get_item(&key)?;

                if matches!(
                    item.kind(),
                    ValueKind::Map | ValueKind::Seq | ValueKind::Iterable
                ) {
                    all.push(
                        Optgroup::new()
                            .label(key.to_string())
                            .child(options(&item, fields)?)
                            .into(),
                    );
                } else {
                    all.extend(option(&key, &item));
                }
            }

            Ok(all)
        }
        ValueKind::Seq | ValueKind::Iterable => {
            let mut all = Vec::new();

            for item in value.try_iter()? {
                match item.kind() {
                    ValueKind::Seq | ValueKind::Iterable => {
                        let pair: Vec<Value> = item.try_iter()?.collect();

                        let [value, text] = pair.as_slice() else {
                            return Err(invalid(
                                "an option in a list is a pair of a value and a text, as in `[\"ae\", \"United Arab Emirates\"]`",
                            ));
                        };

                        all.extend(option(value, text));
                    }
                    ValueKind::Map => {
                        let field = |name: &str| item.get_item(&Value::from(name));
                        let label = field("label")?;
                        let grouped = field("options")?;

                        if present(&grouped) {
                            all.push(
                                Optgroup::new()
                                    .label(scalar(&label).unwrap_or_default())
                                    .child(options(&grouped, fields)?)
                                    .into(),
                            );
                            continue;
                        }

                        let value = field(&fields.value)?;
                        let text = [field(&fields.text)?, label]
                            .into_iter()
                            .find(present)
                            .unwrap_or_else(|| value.clone());

                        all.extend(option(&value, &text));
                    }
                    _ => all.extend(option(&item, &item)),
                }
            }

            Ok(all)
        }
        kind => Err(invalid(format!(
            "a select's options are a map of values to texts or a list, not a {kind}"
        ))),
    }
}

/// Bind a model for the rest of the render, or unbind it.
fn bind(state: &State<'_, '_>, model: Option<&Value>) {
    let model = model
        .and_then(|model| serde_json::to_value(model).ok())
        .filter(|model| !model.is_null());

    state.set_temp(
        MODEL,
        model.map_or_else(
            || Value::from(()),
            |model| Value::from_object(BoundModel(Arc::new(model))),
        ),
    );
}

/// A field, with the starting value from its argument or from `initial=`, and with `value=`
/// as the value that always wins.
fn field(mut input: Input, initial: Option<Value>, call: &mut Call<'_>) -> Input {
    if let Some(initial) = initial.as_ref().and_then(scalar) {
        input = input.initial(initial);
    }

    if let Some(value) = call.option("value").as_ref().and_then(scalar) {
        input = input.value(value);
    }

    input
}

/// Open a form for the rest of the render, or close it. Fields written while a named form is
/// open are that form's.
fn open(state: &State<'_, '_>, form: Option<&str>) {
    state.set_temp(FORM, form.map_or_else(|| Value::from(()), Value::from));
}

/// A form, from the method and the action at the given arguments. The form stays open, so
/// that the fields that follow know which form they're in.
fn build_form(state: &State<'_, '_>, call: &mut Call<'_>, first: usize) -> Result<Form, Error> {
    let name = call
        .option("form")
        .as_ref()
        .and_then(scalar)
        .filter(|name| !name.is_empty());

    open(state, name.as_deref());

    // A builder made now knows the name, and gives the form its `_form` field.
    let builder = Builder::for_template(state);
    let method = call.text(first).unwrap_or_else(|| String::from("POST"));
    let action = call.text(first + 1);

    let form = builder
        .form(&method, action.as_deref())
        .map_err(|error| failed(&error))?;

    Ok(match call.option("files") {
        Some(files) if files.is_true() => form.accepts_files(),
        _ => form,
    })
}

/// A tag given by a template, which must be one.
fn tag(call: &Call<'_>) -> Result<String, Error> {
    let tag = call.required(0, "a tag, as in `html().element(\"section\")`")?;

    if tag.is_empty() || Element::with_tag(&tag).tag() != tag {
        return Err(invalid(format!("`{tag}` can't be the name of an element")));
    }

    Ok(tag)
}

/// An element with its contents, unless it's one that can't have any.
fn holding(element: Element, children: Vec<Child>) -> Result<Element, Error> {
    if element.is_void_element() && !children.is_empty() {
        return Err(invalid(format!(
            "a `{}` element can't hold anything",
            element.tag()
        )));
    }

    Ok(element.child(children))
}

/// Run one method of `html()`.
fn dispatch(
    macros: &Macros,
    state: &State<'_, '_>,
    method: &str,
    args: &[Value],
) -> Result<Value, Error> {
    let method = snake_case(method);
    let mut call = Call::new(&method, args)?;
    let builder = Builder::for_template(state);
    let name = |call: &Call<'_>| call.text(0).unwrap_or_default();

    match method.as_str() {
        "a" => {
            call.at_most(2)?;

            let link = builder.a(name(&call), call.children(1)?);
            finish(link, call)
        }
        "mailto" | "tel" => {
            call.at_most(2)?;

            let to = call.required(
                0,
                if method == "tel" {
                    "a phone number"
                } else {
                    "an e-mail address"
                },
            )?;
            let link = if method == "tel" {
                builder.tel(to)
            } else {
                builder.mailto(to)
            };
            let link = match call.arg(1) {
                Some(contents) => link.set_children(children(contents)?),
                None => link,
            };

            finish(link, call)
        }
        "i" | "p" | "div" | "span" | "legend" => {
            call.at_most(1)?;

            let element = Element::with_tag(&method).child(call.children(0)?);
            finish(element, call)
        }
        "element" => {
            call.at_most(2)?;

            let element = holding(Element::with_tag(tag(&call)?), call.children(1)?)?;
            finish(element, call)
        }
        "open" => {
            call.at_most(2)?;

            let element = holding(Element::with_tag(tag(&call)?), call.children(1)?)?;
            let element = attributes(element, std::mem::take(&mut call.options))?;

            Ok(safe(element.open()))
        }
        "close" => {
            call.at_most(1)?;

            Ok(safe(Element::with_tag(tag(&call)?).close()))
        }
        "img" => {
            call.at_most(2)?;

            let image = Img::new()
                .attribute_if_some("src", call.text(0))
                .attribute_if_some("alt", call.text(1));
            finish(image, call)
        }
        "button" => {
            call.at_most(3)?;

            let button = Button::new()
                .attribute_if_some("type", call.text(1))
                .attribute_if_some("name", call.text(2))
                .child(call.children(0)?);
            finish(button, call)
        }
        "submit" | "reset" => {
            call.at_most(1)?;

            let button = Button::new().type_(&method).child(call.children(0)?);
            finish(button, call)
        }
        "label" => {
            call.at_most(2)?;

            let label = Label::new()
                .attribute_if_some("for", call.text(1))
                .child(call.children(0)?);
            finish(label, call)
        }
        "fieldset" => {
            call.at_most(2)?;

            let legend = match call.option("legend") {
                Some(legend) => children(&legend)?,
                None => call.children(0)?,
            };
            let fieldset = Fieldset::new().child(call.children(1)?);
            let fieldset = if legend.is_empty() {
                fieldset
            } else {
                fieldset.legend(legend)
            };

            finish(fieldset, call)
        }
        "input" => {
            call.at_most(3)?;

            let input = builder.input(
                &call.text(0).unwrap_or_default(),
                &call.text(1).unwrap_or_default(),
            );
            let initial = call.arg_or_option(2, "initial");
            let input = field(input, initial, &mut call);

            finish(input, call)
        }
        "text" | "email" | "search" | "hidden" => {
            call.at_most(2)?;

            let input = builder.input(&method, &name(&call));
            let initial = call.arg_or_option(1, "initial");
            let input = field(input, initial, &mut call);

            finish(input, call)
        }
        "password" => {
            call.at_most(1)?;

            let input = builder.password(&name(&call));
            let initial = call.option("initial");
            let input = field(input, initial, &mut call);

            finish(input, call)
        }
        "number" | "range" => {
            call.at_most(5)?;

            // The value goes first, where it also is when it comes from what was sent, so that
            // the field reads the same the first time and when its form comes back.
            let input = builder.input(&method, &name(&call));
            let initial = call.arg_or_option(1, "initial");
            let input = field(input, initial, &mut call)
                .attribute_if_some("min", call.text(2))
                .attribute_if_some("max", call.text(3))
                .attribute_if_some("step", call.text(4));

            finish(input, call)
        }
        "date" | "datetime" | "time" => {
            call.at_most(3)?;

            let format = call
                .arg_or_option(2, "format")
                .is_none_or(|format| format.is_true());
            let field_name = name(&call);
            let input = match method.as_str() {
                "date" if format => builder.date(&field_name),
                "datetime" if format => builder.datetime(&field_name),
                "time" if format => builder.time(&field_name),
                "datetime" => builder.input("datetime-local", &field_name),
                kind => builder.input(kind, &field_name),
            };
            let initial = call.arg_or_option(1, "initial");
            let input = field(input, initial, &mut call);

            finish(input, call)
        }
        "checkbox" => {
            call.at_most(3)?;

            let value = call
                .arg_or_option(2, "value")
                .as_ref()
                .and_then(scalar)
                .unwrap_or_else(|| String::from("1"));
            let input = builder.checkbox_with_value(&name(&call), value);
            let input = match call.arg_or_option(1, "initial") {
                Some(checked) => input.initially_checked(checked.is_true()),
                None => input,
            };

            finish(input, call)
        }
        "radio" => {
            call.at_most(3)?;

            let value = call.arg_or_option(2, "value").as_ref().and_then(scalar);
            let input = match value {
                Some(value) => builder.radio(&name(&call), value),
                None => builder.input("radio", &name(&call)),
            };
            // Only `true` says something here: the button a group starts with.
            let input = match call.arg_or_option(1, "initial") {
                Some(checked) if checked.is_true() => input.initially_checked(true),
                _ => input,
            };

            finish(input, call)
        }
        "file" => {
            call.at_most(1)?;

            let file = builder.file(&name(&call));
            finish(file, call)
        }
        "textarea" => {
            call.at_most(2)?;

            let mut textarea = builder.textarea(&name(&call));

            if let Some(initial) = call.arg_or_option(1, "initial").as_ref().and_then(scalar) {
                textarea = textarea.initial(initial);
            }

            if let Some(value) = call.option("value").as_ref().and_then(scalar) {
                textarea = textarea.value(value);
            }

            finish(textarea, call)
        }
        "select" | "multiselect" => {
            call.at_most(3)?;

            let text_of = |option: Option<Value>, default: &str| {
                option
                    .as_ref()
                    .and_then(scalar)
                    .unwrap_or_else(|| default.to_owned())
            };
            let fields = OptionFields {
                value: text_of(call.option("option_value"), "value"),
                text: text_of(call.option("option_text"), "text"),
            };
            let items = match call.arg(1) {
                Some(items) => options(items, &fields)?,
                None => Vec::new(),
            };

            let multiple = call
                .option("multiple")
                .is_some_and(|multiple| multiple.is_true());

            let mut select: Select = if multiple || method == "multiselect" {
                builder.multiselect(&name(&call), Items(items))
            } else {
                builder.select(&name(&call), Items(items))
            };

            if let Some(initial) = call.arg_or_option(2, "initial") {
                select = select.initial(scalars(&initial)?);
            }

            if let Some(value) = call.option("value") {
                select = select.value(scalars(&value)?);
            }

            if let Some(placeholder) = call.option("placeholder").as_ref().and_then(scalar) {
                select = select.placeholder(placeholder);
            }

            finish(select, call)
        }
        "option" => {
            call.at_most(3)?;

            let option = OptionElement::new()
                .child(call.children(0)?)
                .attribute_if_some("value", call.text(1))
                .selected_if(call.arg(2).is_some_and(Value::is_true));
            finish(option, call)
        }
        "optgroup" => {
            call.at_most(2)?;

            let fields = OptionFields {
                value: String::from("value"),
                text: String::from("text"),
            };
            let group = Optgroup::new()
                .attribute_if_some("label", call.text(0))
                .child(match call.arg(1) {
                    Some(items) => options(items, &fields)?,
                    None => Vec::new(),
                });
            finish(group, call)
        }
        "form" => {
            call.at_most(3)?;

            let form = build_form(state, &mut call, 0)?.child(call.children(2)?);

            // The whole form is written here, so it's closed again.
            open(state, None);

            finish(form, call)
        }
        "form_open" => {
            call.at_most(2)?;

            let form = build_form(state, &mut call, 0)?;
            let form = attributes(form.into(), std::mem::take(&mut call.options))?;

            Ok(safe(form.open()))
        }
        "model_form_open" | "model_form" => {
            call.at_most(3)?;

            bind(state, call.arg(0));

            let form = build_form(state, &mut call, 1)?;
            let form = attributes(form.into(), std::mem::take(&mut call.options))?;

            Ok(safe(form.open()))
        }
        "form_close" => {
            call.at_most(0)?;

            open(state, None);

            Ok(safe(Form::new().close()))
        }
        "close_model_form" | "model_form_close" => {
            call.at_most(0)?;

            open(state, None);
            bind(state, None);

            Ok(safe(Form::new().close()))
        }
        "model" => {
            call.at_most(1)?;

            bind(state, call.arg(0));

            Ok(safe(""))
        }
        "end_model" => {
            call.at_most(0)?;

            bind(state, None);

            Ok(safe(""))
        }
        "token" => {
            call.at_most(0)?;

            let token = builder.token().map_err(|error| failed(&error))?;
            finish(token, call)
        }
        "class" => {
            let mut all = Vec::new();

            for argument in call.args {
                all.extend(classes(argument)?);
            }

            Ok(safe(builder.class(all)))
        }
        "value" => {
            call.at_most(2)?;

            // What was sent comes first, then the fallback, then the model.
            let (value, decided) = builder.lookup(&name(&call));
            let value = value.map(|value| Value::from_serialize(&value));

            Ok(match call.arg(1) {
                Some(fallback) if !decided => fallback.clone(),
                _ => value.unwrap_or_else(|| Value::from(())),
            })
        }
        _ => match macros.get(&method) {
            Some(function) => function(&builder, args)
                .map(|markup| safe(markup.as_str()))
                .map_err(|error| failed(&error)),
            None => Err(Error::new(
                ErrorKind::UnknownMethod,
                format!("`html()` has no method `{method}`"),
            )),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn method_names_may_be_written_in_camel_case() {
        assert_eq!(snake_case("text"), "text");
        assert_eq!(snake_case("modelForm"), "model_form");
        assert_eq!(snake_case("closeModelForm"), "close_model_form");
        assert_eq!(snake_case("model_form_open"), "model_form_open");
        assert_eq!(snake_case("Text"), "text");
        assert_eq!(macro_name("yesNoRadio"), "yes_no_radio");
    }

    #[test]
    fn present_values_are_neither_undefined_nor_none() {
        assert!(present(&Value::from(false)));
        assert!(present(&Value::from("")));
        assert!(!present(&Value::from(())));
        assert!(!present(&Value::UNDEFINED));
    }

    #[test]
    fn scalars_become_the_text_of_an_attribute() {
        assert_eq!(scalar(&Value::from("a")).as_deref(), Some("a"));
        assert_eq!(scalar(&Value::from(3)).as_deref(), Some("3"));
        assert_eq!(scalar(&Value::from(true)).as_deref(), Some("1"));
        assert_eq!(scalar(&Value::from(false)).as_deref(), Some(""));
        assert_eq!(scalar(&Value::from(vec![1])), None);
        assert_eq!(scalars(&Value::from(vec!["a", "b"])).unwrap(), ["a", "b"]);
        assert_eq!(scalars(&Value::from(2)).unwrap(), ["2"]);
    }

    #[test]
    fn classes_come_from_text_lists_and_switches() {
        assert_eq!(classes(&Value::from("a  b")).unwrap(), ["a", "b"]);
        assert_eq!(
            classes(&Value::from(vec!["a", "b c"])).unwrap(),
            ["a", "b", "c"]
        );
        assert!(classes(&Value::from(())).unwrap().is_empty());
        assert!(classes(&Value::from(false)).unwrap().is_empty());

        let switches =
            Value::from_serialize(serde_json::json!({ "on": true, "off": false, "one": 1 }));
        let mut on = classes(&switches).unwrap();
        on.sort();

        assert_eq!(on, ["on", "one"]);
    }

    #[test]
    fn children_are_text_unless_marked_safe() {
        assert_eq!(
            children(&Value::from("<b>")).unwrap(),
            [Child::Text(String::from("<b>"))]
        );
        assert_eq!(
            children(&Value::from_safe_string(String::from("<b>"))).unwrap(),
            [Child::Raw(String::from("<b>"))]
        );
        assert_eq!(
            children(&Value::from(vec![Value::from(1), Value::from(())])).unwrap(),
            [Child::Text(String::from("1"))]
        );
        assert!(children(&Value::UNDEFINED).unwrap().is_empty());
        assert!(children(&Value::from_serialize(serde_json::json!({ "a": 1 }))).is_err());
    }
}
