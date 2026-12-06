//! The builder inside a booted application: `html()` in templates, forms that come back with
//! errors, the CSRF token, and the builder in handlers.
//!
//! Tests that write templates of their own get a copy of `tests/app`, so that they don't
//! disturb each other.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::foundation::ApplicationBuilder;
use laravel::http::{IntoResponse, Request, Response};
use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel::view::View;
use laravel::view::minijinja::{State, Value};
use laravel_html::{Builder, Form, HtmlBuilder, HtmlServiceProvider, html};
use serde::Serialize;
use serde_json::json;

const TOKEN: &str = r#"<input type="hidden" name="_token" value=""#;

#[derive(Serialize)]
struct Address {
    city: &'static str,
}

#[derive(Serialize)]
struct User {
    name: &'static str,
    email: &'static str,
    password: &'static str,
    bio: &'static str,
    country: &'static str,
    languages: Vec<&'static str>,
    newsletter: bool,
    terms: bool,
    plan: &'static str,
    roles: Vec<&'static str>,
    address: Address,
    birthday: &'static str,
}

fn user() -> User {
    User {
        name: "Sebastian",
        email: "sebastian@example.com",
        password: "secret",
        bio: "Writes <code>",
        country: "be",
        languages: vec!["nl", "en"],
        newsletter: true,
        terms: true,
        plan: "pro",
        roles: vec!["editor"],
        address: Address { city: "Antwerp" },
        birthday: "1990-04-12T08:00:00Z",
    }
}

fn countries() -> Vec<(&'static str, &'static str)> {
    vec![("ae", "United Arab Emirates"), ("be", "Belgium")]
}

fn languages() -> serde_json::Value {
    json!([["en", "English"], ["nl", "Dutch"], ["ar", "Arabic"]])
}

#[laravel::input]
#[validate(anyone)]
struct UpdateProfile {
    #[validate(required, max_length(10))]
    name: String,
    #[validate(required, email)]
    email: String,
}

async fn profile() -> View {
    view(
        "profile",
        data! { user => user(), countries => countries(), languages => languages() },
    )
}

async fn update(Valid(form): Valid<UpdateProfile>) -> String {
    format!("saved {} {}", form.name, form.email)
}

/// A page with two forms that have a field of the same name.
async fn account() -> View {
    view("account", data! { user => user() })
}

#[laravel::input]
#[validate(anyone)]
struct Login {
    #[validate(required, email)]
    email: String,
}

async fn login(Valid(form): Valid<Login>) -> String {
    format!("logged in {}", form.email)
}

#[laravel::input]
#[validate(anyone)]
struct StartPost {
    #[validate(required, max_length(5))]
    title: String,
}

async fn starts(Valid(form): Valid<StartPost>) -> String {
    format!("stored {}", form.title)
}

/// A form built in Rust and handed to a view as markup.
async fn built(request: Request) -> laravel::Result<View> {
    let html = HtmlBuilder::for_request(&request).model(&user());

    let form = html
        .form("PATCH", "/built")?
        .class("stack")
        .child(html.label("Name").for_("name"))
        .child(html.text("name").required())
        .child(html.checkbox("newsletter"))
        .child(html.select("country", countries()).placeholder("Choose"))
        .child(html.textarea("bio"))
        .child(html.submit("Save"));

    Ok(view("built", data! {}).with_html("form", form.render()))
}

/// An element sent as the response.
async fn element(request: Request) -> Response {
    let html = HtmlBuilder::for_request(&request);

    html.div(html.text("name").initial("Guest"))
        .id("fragment")
        .into_response()
}

/// A builder that was never told about the request still finds the session's token.
async fn context() -> laravel::Result<Form> {
    let html = html();

    Ok(html.form("POST", "/context")?.child(html.text("name")))
}

/// A view that is given the request's input itself, without a redirect back.
async fn attached(request: Request) -> View {
    view("fragment", data! { user => user() }).with_input(&request)
}

/// A handler that shows the form again itself, with the input it was sent.
async fn again(request: Request) -> laravel::Result<Response> {
    let input: serde_json::Value = request.parse()?;
    let html = HtmlBuilder::for_request(&request)
        .model(&user())
        .old_input(input);

    Ok(html
        .div((html.text("name"), html.checkbox("newsletter")))
        .into_response())
}

/// A form whose address is what `route!` returns, as it is.
async fn remover(request: Request) -> laravel::Result<Form> {
    let html = HtmlBuilder::for_request(&request);

    Ok(html
        .form("DELETE", route!(remove, 7)?)?
        .child(html.submit("Remove")))
}

async fn remove(Params(post): Params<u64>) -> String {
    format!("removed post {post}")
}

async fn stateless_get(request: Request) -> laravel::Result<Form> {
    let html = HtmlBuilder::for_request(&request);

    Ok(html.form("GET", "/api/search")?.child(html.search("q")))
}

async fn stateless_post(request: Request) -> laravel::Result<Form> {
    HtmlBuilder::for_request(&request).form("POST", "/api/things")
}

fn search_box(state: &State<'_, '_>, name: &str) -> Value {
    let html = Builder::for_template(state);
    let field = html
        .div(html.search(name).placeholder("Search"))
        .class("search");

    Value::from_safe_string(field.to_string())
}

fn configure_in(directory: &str) -> ApplicationBuilder {
    let html = HtmlServiceProvider::new()
        .with_macro("yes_no", |html, args| {
            let name = args.first().and_then(Value::as_str).unwrap_or_default();

            Ok(html
                .div((
                    html.label((html.radio(name, 1), " Yes")),
                    html.label((html.radio(name, 0), " No")),
                ))
                .class("yes-no")
                .render())
        })
        .with_macro("failing", |_, _| {
            Err(laravel::Error::msg("the macro failed"))
        })
        // A macro can't take the place of a method `html()` comes with.
        .with_macro("text", |html, _| Ok(html.p("not a field").render()));

    Application::configure()
        .for_testing(directory)
        .with_providers(move |providers| {
            providers.add(html.clone());
        })
        .with_views(|views, _| {
            views.minijinja(|environment| {
                environment.add_function("search_box", search_box);
            });
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/profile", profile);
                route.put("/profile", update);
                route.view("/search", "search");
                route.view("/intro", "intro");
                route.get("/account", account);
                route.post("/login", login);
                route.view("/starts", "starts");
                route.post("/starts", starts);
                route.get("/built", built);
                route.patch("/built", update);
                route.get("/element", element);
                route.get("/context", context);
                route.post("/attached", attached);
                route.post("/again", again);
                route.get("/remover", remover);
                route.delete("/posts/{post}", remove);
            });
            // Routes of the `api` group are under `/api`, and have no session.
            routing.api(|route| {
                route.get("/search-form", stateless_get);
                route.get("/post-form", stateless_post);
            });
        })
}

fn create() -> Application {
    configure_in(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app")).create()
}

/// A fresh copy of the fixture application for one test.
fn base(test: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("html-{test}"));
    let _ = std::fs::remove_dir_all(&base);

    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/app"),
        &base,
    );

    base
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();

    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());

        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Render a template written in the test, with data.
fn render_with(
    base: &Path,
    template: &str,
    data: impl laravel::view::IntoViewData,
) -> laravel::Result<String> {
    static VIEWS: AtomicUsize = AtomicUsize::new(0);

    let name = format!("inline-{}", VIEWS.fetch_add(1, Ordering::Relaxed));
    std::fs::write(
        base.join("resources/views").join(format!("{name}.html")),
        template,
    )?;

    Ok(view(name, data).render()?.into_string())
}

fn render(base: &Path, template: &str) -> String {
    render_with(base, template, ()).expect("the template renders")
}

fn render_error(base: &Path, template: &str) -> String {
    let error = render_with(base, template, ()).expect_err("the template fails");

    format!("{error:#}")
}

/// What follows a marker in a page, up to the next double quote.
fn after<'a>(page: &'a str, marker: &str) -> &'a str {
    let start = page.find(marker).expect("the marker is in the page") + marker.len();
    let end = page[start..].find('"').expect("a closing quote") + start;

    &page[start..end]
}

/// The tag in a page that starts with the given text.
fn tag<'a>(page: &'a str, start: &str) -> &'a str {
    let from = page
        .find(start)
        .unwrap_or_else(|| panic!("`{start}` isn't in the page:\n{page}"));
    let to = page[from..].find('>').expect("the tag ends") + from;

    &page[from..=to]
}

#[laravel::test]
async fn elements_are_written_from_templates() {
    let base = base("elements");
    let app = configure_in(base.to_str().unwrap()).create();

    app.scope(async || {
        for (template, expected) in [
            (r#"{{ html().span("Hello world!", class="fa fa-eye") }}"#, r#"<span class="fa fa-eye">Hello world!</span>"#),
            (r#"{{ html().div() }}"#, "<div></div>"),
            (r#"{{ html().p("1 < 2") }}"#, "<p>1 &lt; 2</p>"),
            (r#"{{ html().i(class="icon") }}"#, r#"<i class="icon"></i>"#),
            (r#"{{ html().legend("Details") }}"#, "<legend>Details</legend>"),
            (r#"{{ html().a("/home", "Home") }}"#, r#"<a href="/home">Home</a>"#),
            (r#"{{ html().a("/a?b=1&c=2", "Go", target="_blank") }}"#, r#"<a href="/a?b=1&amp;c=2" target="_blank">Go</a>"#),
            (r#"{{ html().a() }}"#, "<a></a>"),
            (r#"{{ html().mailto("info@example.com") }}"#, r#"<a href="mailto:info@example.com">info@example.com</a>"#),
            (r#"{{ html().mailto("info@example.com", "Mail us") }}"#, r#"<a href="mailto:info@example.com">Mail us</a>"#),
            (r#"{{ html().tel("+97140000000") }}"#, r#"<a href="tel:+97140000000">+97140000000</a>"#),
            (r#"{{ html().tel("+97140000000", "Call us") }}"#, r#"<a href="tel:+97140000000">Call us</a>"#),
            (r#"{{ html().element("section", "Body", id="intro") }}"#, r#"<section id="intro">Body</section>"#),
            (r#"{{ html().element("hr") }}"#, "<hr>"),
            (r#"{{ html().img("/logo.svg", "Acme", loading="lazy") }}"#, r#"<img src="/logo.svg" alt="Acme" loading="lazy">"#),
            (r#"{{ html().img("/dot.png", "") }}"#, r#"<img src="/dot.png" alt>"#),
            (r#"{{ html().button("Go") }}"#, "<button>Go</button>"),
            (r#"{{ html().button("Go", "button", "go", disabled=true) }}"#, r#"<button type="button" name="go" disabled="disabled">Go</button>"#),
            (r#"{{ html().submit("Save", class="btn") }}"#, r#"<button class="btn" type="submit">Save</button>"#),
            (r#"{{ html().reset("Clear") }}"#, r#"<button type="reset">Clear</button>"#),
            (r#"{{ html().label("E-mail", "email") }}"#, r#"<label for="email">E-mail</label>"#),
            (r#"{{ html().label("E-mail", for_="email") }}"#, r#"<label for="email">E-mail</label>"#),
            (r#"{{ html().fieldset("Address", html().text("city")) }}"#, r#"<fieldset><legend>Address</legend><input type="text" name="city" id="city"></fieldset>"#),
            (r#"{{ html().fieldset(legend="Address", disabled=true) }}"#, r#"<fieldset disabled="disabled"><legend>Address</legend></fieldset>"#),
            (r#"{{ html().fieldset() }}"#, "<fieldset></fieldset>"),
            (r#"{{ html().option("One", 1) }}"#, r#"<option value="1">One</option>"#),
            (r#"{{ html().option("One", 1, true) }}"#, r#"<option value="1" selected="selected">One</option>"#),
            (r#"{{ html().optgroup("Cats", {"leopard": "Leopard"}) }}"#, r#"<optgroup label="Cats"><option value="leopard">Leopard</option></optgroup>"#),
            (r#"{{ html().open("div", class="card") }}Body{{ html().close("div") }}"#, r#"<div class="card">Body</div>"#),
            (r#"{{ html().open("ul", html().element("li", "One")) }}{{ html().close("ul") }}"#, "<ul><li>One</li></ul>"),
            (r#"{{ html().close("br") }}"#, ""),
            (r#"<div {{ html().class({"foo": true, "bar": false}) }}>"#, r#"<div class="foo">"#),
            (r#"<div {{ html().class(["foo", {"bar": true, "baz": false}], "qux") }}>"#, r#"<div class="foo bar qux">"#),
            (r#"<div {{ html().class("foo foo") }}>"#, r#"<div class="foo">"#),
            (r#"<div {{ html().class(none) }}>"#, "<div >"),
            (r#"[{{ html() }}]"#, "[]"),
        ] {
            assert_eq!(render(&base, template), expected, "{template}");
        }
    })
    .await;
}

#[laravel::test]
async fn text_is_escaped_and_markup_is_kept() {
    let base = base("escaping");
    let app = configure_in(base.to_str().unwrap()).create();

    app.scope(async || {
        // What a visitor typed is text.
        assert_eq!(
            render_with(
                &base,
                r#"{{ html().div(comment, title=comment) }}"#,
                data! { comment => r#"<script>alert("x")</script>"# }
            )
            .unwrap(),
            r#"<div title="&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;">&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;</div>"#
        );

        // What `html()` wrote is markup, and so is what the template marks as safe.
        assert_eq!(
            render(&base, r#"{{ html().div(html().span("a")) }}"#),
            "<div><span>a</span></div>"
        );
        assert_eq!(
            render(&base, r#"{{ html().div([html().p("a"), "b & c", html().p("d"), 5, none]) }}"#),
            "<div><p>a</p>b &amp; c<p>d</p>5</div>"
        );
        assert_eq!(
            render(&base, r#"{{ html().p("<b>bold</b>"|safe) }}"#),
            "<p><b>bold</b></p>"
        );
        assert_eq!(
            render(&base, r#"{{ html().a("/", html().img("/logo.svg", "Home")) }}"#),
            r#"<a href="/"><img src="/logo.svg" alt="Home"></a>"#
        );

        // A value in a field can't close the field.
        assert_eq!(
            render(&base, r#"{{ html().text("q", "\"><script>") }}"#),
            r#"<input type="text" name="q" id="q" value="&quot;&gt;&lt;script&gt;">"#
        );
        assert_eq!(
            render(&base, r#"{{ html().textarea("t", "</textarea><b>") }}"#),
            r#"<textarea name="t" id="t">&lt;/textarea&gt;&lt;b&gt;</textarea>"#
        );
    })
    .await;
}

#[laravel::test]
async fn keywords_are_attributes() {
    let base = base("attributes");
    let app = configure_in(base.to_str().unwrap()).create();

    app.scope(async || {
        for (template, expected) in [
            // An underscore stands for a dash, and one at the end is dropped.
            (r#"{{ html().div(aria_label="Close", data_id=7, accept_charset="utf-8") }}"#, r#"<div aria-label="Close" data-id="7" accept-charset="utf-8"></div>"#),
            (r#"{{ html().div(class_="a", type_="x") }}"#, r#"<div class="a" type="x"></div>"#),
            // `data` and `aria` take maps, and `attrs` takes names as they are.
            (r#"{{ html().div(data={"id": 7, "role": "card"}, aria={"hidden": "true"}) }}"#, r#"<div data-id="7" data-role="card" aria-hidden="true"></div>"#),
            (r#"{{ html().div(attrs={"x-on:click": "open = true", "@keyup.enter": "go()", "hidden": true, "title": none}) }}"#, r#"<div x-on:click="open = true" @keyup.enter="go()" hidden></div>"#),
            (r#"{{ html().element("object", data="/movie.swf") }}"#, r#"<object data="/movie.swf"></object>"#),
            // Classes and styles.
            (r#"{{ html().div(class="a b") }}"#, r#"<div class="a b"></div>"#),
            (r#"{{ html().div(class=["a", {"b": true, "c": false}]) }}"#, r#"<div class="a b"></div>"#),
            (r#"{{ html().div(style="color: red") }}"#, r#"<div style="color: red"></div>"#),
            (r#"{{ html().div(style={"color": "red", "margin": 0}) }}"#, r#"<div style="color: red; margin: 0"></div>"#),
            // `true` writes the attribute, and `false` and `none` take it away.
            (r#"{{ html().text("a", required=true, readonly=true, autofocus=true, disabled=true) }}"#, r#"<input type="text" name="a" id="a" required readonly autofocus disabled="disabled">"#),
            (r#"{{ html().text("a", required=false, disabled=none, id=false) }}"#, r#"<input type="text" name="a">"#),
            (r#"{{ html().text("a", id="custom", name="b") }}"#, r#"<input type="text" name="b" id="custom">"#),
            (r#"{{ html().text("a", autocomplete=false) }}"#, r#"<input type="text" name="a" id="a" autocomplete="off">"#),
            (r#"{{ html().text("a", autocomplete=true) }}"#, r#"<input type="text" name="a" id="a" autocomplete="on">"#),
            (r#"{{ html().text("a", autocomplete="given-name", maxlength=40, placeholder="Name") }}"#, r#"<input type="text" name="a" id="a" autocomplete="given-name" maxlength="40" placeholder="Name">"#),
            (r#"{{ html().checkbox("a", checked=true) }}"#, r#"<input type="checkbox" name="a" id="a" value="1" checked="checked">"#),
            (r#"{{ html().option("One", 1, selected=true, disabled=true) }}"#, r#"<option value="1" selected="selected" disabled="disabled">One</option>"#),
            (r#"{{ html().file("cv", accept="application/pdf", multiple=true, required=true) }}"#, r#"<input type="file" name="cv" id="cv" accept="application/pdf" multiple required>"#),
        ] {
            assert_eq!(render(&base, template), expected, "{template}");
        }
    })
    .await;
}

#[laravel::test]
async fn fields_are_written_from_templates() {
    let base = base("fields");
    let app = configure_in(base.to_str().unwrap()).create();

    app.scope(async || {
        for (template, expected) in [
            (r#"{{ html().input() }}"#, "<input>"),
            (r#"{{ html().input("text") }}"#, r#"<input type="text">"#),
            (
                r#"{{ html().input("text", "foo") }}"#,
                r#"<input type="text" name="foo" id="foo">"#,
            ),
            (
                r#"{{ html().input("text", "foo", "bar") }}"#,
                r#"<input type="text" name="foo" id="foo" value="bar">"#,
            ),
            (
                r#"{{ html().input("text", none, "bar") }}"#,
                r#"<input type="text" value="bar">"#,
            ),
            (
                r#"{{ html().text("name") }}"#,
                r#"<input type="text" name="name" id="name">"#,
            ),
            (
                r#"{{ html().text("name", "Alex") }}"#,
                r#"<input type="text" name="name" id="name" value="Alex">"#,
            ),
            (
                r#"{{ html().text("name", initial="Alex") }}"#,
                r#"<input type="text" name="name" id="name" value="Alex">"#,
            ),
            (
                r#"{{ html().text("name", value="Alex") }}"#,
                r#"<input type="text" name="name" id="name" value="Alex">"#,
            ),
            (
                r#"{{ html().text("name", 0) }}"#,
                r#"<input type="text" name="name" id="name" value="0">"#,
            ),
            (
                r#"{{ html().email("email") }}"#,
                r#"<input type="email" name="email" id="email">"#,
            ),
            (
                r#"{{ html().search("q", "") }}"#,
                r#"<input type="search" name="q" id="q" value>"#,
            ),
            (
                r#"{{ html().hidden("id", 7) }}"#,
                r#"<input type="hidden" name="id" id="id" value="7">"#,
            ),
            (
                r#"{{ html().password("password") }}"#,
                r#"<input type="password" name="password" id="password">"#,
            ),
            (
                r#"{{ html().number("n", 0, 0, 100) }}"#,
                r#"<input type="number" name="n" id="n" value="0" min="0" max="100">"#,
            ),
            (
                r#"{{ html().number("n", 30, none, 100, 10) }}"#,
                r#"<input type="number" name="n" id="n" value="30" max="100" step="10">"#,
            ),
            (
                r#"{{ html().number("n", none, 0, 10, 1) }}"#,
                r#"<input type="number" name="n" id="n" min="0" max="10" step="1">"#,
            ),
            (
                r#"{{ html().range("n", 5, 0, 11, 1, value=7) }}"#,
                r#"<input type="range" name="n" id="n" value="7" min="0" max="11" step="1">"#,
            ),
            (
                r#"{{ html().range("n", 5, min=1, max=9) }}"#,
                r#"<input type="range" name="n" id="n" value="5" min="1" max="9">"#,
            ),
            (
                r#"{{ html().date("d", "2017-09-04T23:33:32") }}"#,
                r#"<input type="date" name="d" id="d" value="2017-09-04">"#,
            ),
            (
                r#"{{ html().date("d", "2017-09-04T23:33:32", false) }}"#,
                r#"<input type="date" name="d" id="d" value="2017-09-04T23:33:32">"#,
            ),
            (
                r#"{{ html().date("d", "notadate") }}"#,
                r#"<input type="date" name="d" id="d" value="notadate">"#,
            ),
            (
                r#"{{ html().datetime("d", "2020-01-20 15:00:12") }}"#,
                r#"<input type="datetime-local" name="d" id="d" value="2020-01-20T15:00:12">"#,
            ),
            (
                r#"{{ html().datetime("d", "2020-01-20 15:00:12", format=false) }}"#,
                r#"<input type="datetime-local" name="d" id="d" value="2020-01-20 15:00:12">"#,
            ),
            (
                r#"{{ html().time("t", "11:30") }}"#,
                r#"<input type="time" name="t" id="t" value="11:30:00">"#,
            ),
            (r#"{{ html().time() }}"#, r#"<input type="time">"#),
            (
                r#"{{ html().checkbox() }}"#,
                r#"<input type="checkbox" value="1">"#,
            ),
            (
                r#"{{ html().checkbox("c") }}"#,
                r#"<input type="checkbox" name="c" id="c" value="1">"#,
            ),
            (
                r#"{{ html().checkbox("c", true) }}"#,
                r#"<input type="checkbox" name="c" id="c" value="1" checked="checked">"#,
            ),
            (
                r#"{{ html().checkbox("c", true, "foo") }}"#,
                r#"<input type="checkbox" name="c" id="c" value="foo" checked="checked">"#,
            ),
            (
                r#"{{ html().checkbox("c", true, 0) }}"#,
                r#"<input type="checkbox" name="c" id="c" value="0" checked="checked">"#,
            ),
            (r#"{{ html().radio() }}"#, r#"<input type="radio">"#),
            (
                r#"{{ html().radio("r") }}"#,
                r#"<input type="radio" name="r" id="r">"#,
            ),
            (
                r#"{{ html().radio("r", true) }}"#,
                r#"<input type="radio" name="r" id="r" checked="checked">"#,
            ),
            (
                r#"{{ html().radio("r", true, 1) }}"#,
                r#"<input type="radio" name="r" id="r_1" value="1" checked="checked">"#,
            ),
            (
                r#"{{ html().radio("r", false, "Extra Large") }}"#,
                r#"<input type="radio" name="r" id="r_extra-large" value="Extra Large">"#,
            ),
            (
                r#"{{ html().file("cv") }}"#,
                r#"<input type="file" name="cv" id="cv">"#,
            ),
            (
                r#"{{ html().textarea("bio") }}"#,
                r#"<textarea name="bio" id="bio"></textarea>"#,
            ),
            (
                r#"{{ html().textarea("bio", "Hello", rows=3) }}"#,
                r#"<textarea name="bio" id="bio" rows="3">Hello</textarea>"#,
            ),
            (
                r#"{{ html().textarea("bio", value="Always") }}"#,
                r#"<textarea name="bio" id="bio">Always</textarea>"#,
            ),
        ] {
            assert_eq!(render(&base, template), expected, "{template}");
        }
    })
    .await;
}

#[laravel::test]
async fn selects_take_their_options_in_several_forms() {
    let base = base("selects");
    let app = configure_in(base.to_str().unwrap()).create();

    app.scope(async || {
        let options = r#"<option value="value1">text1</option><option value="value2">text2</option>"#;

        // A map of values to texts keeps the order it was written in.
        assert_eq!(
            render(&base, r#"{{ html().select("select", {"value1": "text1", "value2": "text2"}) }}"#),
            format!(r#"<select name="select" id="select">{options}</select>"#)
        );
        assert_eq!(
            render(&base, r#"{{ html().select("s", {"z": "Last letter first", "a": "A"}) }}"#),
            r#"<select name="s" id="s"><option value="z">Last letter first</option><option value="a">A</option></select>"#
        );
        // A list of pairs.
        assert_eq!(
            render(&base, r#"{{ html().select("select", [["value1", "text1"], ["value2", "text2"]]) }}"#),
            format!(r#"<select name="select" id="select">{options}</select>"#)
        );
        // A list of texts that are their own values.
        assert_eq!(
            render(&base, r#"{{ html().select("size", ["S", "M"]) }}"#),
            r#"<select name="size" id="size"><option value="S">S</option><option value="M">M</option></select>"#
        );
        // A map inside the map is a group.
        assert_eq!(
            render(&base, r#"{{ html().select("pet", {"Cats": {"leopard": "Leopard"}, "Dogs": [["spaniel", "Spaniel"]], "none": "None"}) }}"#),
            concat!(
                r#"<select name="pet" id="pet">"#,
                r#"<optgroup label="Cats"><option value="leopard">Leopard</option></optgroup>"#,
                r#"<optgroup label="Dogs"><option value="spaniel">Spaniel</option></optgroup>"#,
                r#"<option value="none">None</option>"#,
                "</select>"
            )
        );
        // A list of maps, as a list of models is.
        assert_eq!(
            render_with(
                &base,
                r#"{{ html().select("author_id", authors, 2, option_value="id", option_text="name") }}"#,
                data! { authors => json!([{ "id": 1, "name": "Taylor" }, { "id": 2, "name": "Jess" }]) }
            )
            .unwrap(),
            r#"<select name="author_id" id="author_id"><option value="1">Taylor</option><option value="2" selected="selected">Jess</option></select>"#
        );
        assert_eq!(
            render(&base, r#"{{ html().select("s", [{"value": "a", "text": "A"}, {"value": "b", "label": "B"}, {"label": "More", "options": [["c", "C"]]}]) }}"#),
            r#"<select name="s" id="s"><option value="a">A</option><option value="b">B</option><optgroup label="More"><option value="c">C</option></optgroup></select>"#
        );
        // No options, and no name.
        assert_eq!(render(&base, r#"{{ html().select() }}"#), "<select></select>");
        assert_eq!(
            render(&base, r#"{{ html().select("s", required=true) }}"#),
            r#"<select name="s" id="s" required></select>"#
        );

        // The starting value, a placeholder, and several values.
        assert_eq!(
            render(&base, r#"{{ html().select("select", {"value1": "text1", "value2": "text2"}, "value1") }}"#),
            r#"<select name="select" id="select"><option value="value1" selected="selected">text1</option><option value="value2">text2</option></select>"#
        );
        assert_eq!(
            render(&base, r#"{{ html().select("s", {"a": "A"}, placeholder="Choose") }}"#),
            r#"<select name="s" id="s"><option value selected="selected">Choose</option><option value="a">A</option></select>"#
        );
        assert_eq!(
            render(&base, r#"{{ html().select("s", {"a": "A"}, value="a", placeholder="Choose", class="wide") }}"#),
            r#"<select class="wide" name="s" id="s"><option value>Choose</option><option value="a" selected="selected">A</option></select>"#
        );
        assert_eq!(
            render(&base, r#"{{ html().multiselect("select", {"value1": "text1", "value2": "text2", "value3": "text3"}, ["value1", "value2"]) }}"#),
            concat!(
                r#"<select name="select[]" id="select" multiple>"#,
                r#"<option value="value1" selected="selected">text1</option>"#,
                r#"<option value="value2" selected="selected">text2</option>"#,
                r#"<option value="value3">text3</option>"#,
                "</select>"
            )
        );
        assert_eq!(
            render(&base, r#"{{ html().select("tags", ["a", "b"], initial=["b"], multiple=true) }}"#),
            r#"<select name="tags[]" id="tags" multiple><option value="a">a</option><option value="b" selected="selected">b</option></select>"#
        );
    })
    .await;
}

#[laravel::test]
async fn a_model_fills_the_fields_in() {
    let base = base("model");
    let app = configure_in(base.to_str().unwrap()).create();

    app.scope(async || {
        let template = concat!(
            r#"{{ html().model(user) }}"#,
            r#"{{ html().text("name") }}|"#,
            r#"{{ html().text("name", "Freek") }}|"#,
            r#"{{ html().text("name", value="Alex") }}|"#,
            r#"{{ html().password("password") }}|"#,
            r#"{{ html().text("address[city]") }}|"#,
            r#"{{ html().checkbox("newsletter") }}|"#,
            r#"{{ html().checkbox("terms", false) }}|"#,
            r#"{{ html().radio("plan", false, "free") }}|"#,
            r#"{{ html().radio("plan", false, "pro") }}|"#,
            r#"{{ html().checkbox("roles[]", value="editor") }}|"#,
            r#"{{ html().checkbox("roles[]", value="admin") }}|"#,
            r#"{{ html().date("birthday") }}|"#,
            r#"{{ html().time("birthday") }}|"#,
            r#"{{ html().value("name") }}|{{ html().value("missing", "fallback") }}|{{ html().value("missing") is none }}|"#,
            r#"{{ html().end_model() }}"#,
            r#"{{ html().text("name") }}"#,
        );

        let rendered = render_with(&base, template, data! { user => user() }).unwrap();
        let fields: Vec<&str> = rendered.split('|').collect();

        assert_eq!(
            fields,
            [
                r#"<input type="text" name="name" id="name" value="Sebastian">"#,
                r#"<input type="text" name="name" id="name" value="Freek">"#,
                r#"<input type="text" name="name" id="name" value="Alex">"#,
                r#"<input type="password" name="password" id="password">"#,
                r#"<input type="text" name="address[city]" id="address[city]" value="Antwerp">"#,
                r#"<input type="checkbox" name="newsletter" id="newsletter" value="1" checked="checked">"#,
                r#"<input type="checkbox" name="terms" id="terms" value="1">"#,
                r#"<input type="radio" name="plan" id="plan_free" value="free">"#,
                r#"<input type="radio" name="plan" id="plan_pro" value="pro" checked="checked">"#,
                r#"<input type="checkbox" name="roles[]" id="roles[]" value="editor" checked="checked">"#,
                r#"<input type="checkbox" name="roles[]" id="roles[]" value="admin">"#,
                r#"<input type="date" name="birthday" id="birthday" value="1990-04-12">"#,
                r#"<input type="time" name="birthday" id="birthday" value="08:00:00">"#,
                "Sebastian",
                "fallback",
                "true",
                r#"<input type="text" name="name" id="name">"#,
            ]
        );

        // The model carries over into the views a template includes.
        std::fs::write(
            base.join("resources/views/partial.html"),
            r#"{{ html().text("email") }}"#,
        )
        .unwrap();

        assert_eq!(
            render_with(
                &base,
                r#"{{ html().model(user) }}{% include "partial" %}"#,
                data! { user => user() }
            )
            .unwrap(),
            r#"<input type="text" name="email" id="email" value="sebastian@example.com">"#
        );

        // A model form opens the form and binds the model, and closing it unbinds.
        let rendered = render_with(
            &base,
            concat!(
                r#"{{ html().model_form_open(user, "GET", "/users", class="stack") }}"#,
                r#"{{ html().text("name") }}"#,
                r#"{{ html().close_model_form() }}"#,
                r#"{{ html().text("name") }}"#,
            ),
            data! { user => user() },
        )
        .unwrap();

        assert_eq!(
            rendered,
            concat!(
                r#"<form class="stack" method="GET" action="/users">"#,
                r#"<input type="text" name="name" id="name" value="Sebastian">"#,
                "</form>",
                r#"<input type="text" name="name" id="name">"#,
            )
        );

        // Selects, from a map and from a list.
        assert_eq!(
            render_with(
                &base,
                r#"{{ html().model(user) }}{{ html().select("country", countries) }}{{ html().multiselect("languages", languages) }}"#,
                data! { user => user(), countries => countries(), languages => languages() }
            )
            .unwrap(),
            concat!(
                r#"<select name="country" id="country">"#,
                r#"<option value="ae">United Arab Emirates</option>"#,
                r#"<option value="be" selected="selected">Belgium</option>"#,
                "</select>",
                r#"<select name="languages[]" id="languages" multiple>"#,
                r#"<option value="en" selected="selected">English</option>"#,
                r#"<option value="nl" selected="selected">Dutch</option>"#,
                r#"<option value="ar">Arabic</option>"#,
                "</select>"
            )
        );
    })
    .await;
}

#[laravel::test]
async fn method_names_may_be_written_as_in_php() {
    let base = base("camel-case");
    let app = configure_in(base.to_str().unwrap()).create();

    app.scope(async || {
        assert_eq!(
            render_with(
                &base,
                r#"{{ html().modelFormOpen(user, "GET", "/u") }}{{ html().text("name") }}{{ html().closeModelForm() }}{{ html().endModel() }}"#,
                data! { user => user() }
            )
            .unwrap(),
            r#"<form method="GET" action="/u"><input type="text" name="name" id="name" value="Sebastian"></form>"#
        );
    })
    .await;
}

#[laravel::test]
async fn mistakes_in_a_template_say_what_is_wrong() {
    let base = base("mistakes");
    let app = configure_in(base.to_str().unwrap()).create();

    app.scope(async || {
        for (template, message) in [
            (r#"{{ html().nope() }}"#, "`html()` has no method `nope`"),
            (r#"{{ html("x") }}"#, "`html()` takes no arguments"),
            (r#"{{ html().text("a", "b", "c") }}"#, "`html().text(..)` takes at most 2 arguments"),
            (r#"{{ html().token("a") }}"#, "`html().token()` takes no arguments"),
            (r#"{{ html().file("a", "b") }}"#, "`html().file(..)` takes one argument"),
            (r#"{{ html().div(attrs={"a b": 1}) }}"#, "`a b` can't be the name of an attribute"),
            (r#"{{ html().div(attrs="x") }}"#, "`attrs` is a map of names to values"),
            (r#"{{ html().div(title=["a"]) }}"#, "the `title` attribute is text, a number, `true` or `false`"),
            (r#"{{ html().div({"a": 1}) }}"#, "an element holds text, markup or a list of them"),
            (r#"{{ html().element("a b") }}"#, "`a b` can't be the name of an element"),
            (r#"{{ html().element() }}"#, "`html().element(..)` needs a tag"),
            (r#"{{ html().element("br", "text") }}"#, "a `br` element can't hold anything"),
            (r#"{{ html().open("img", "text") }}"#, "a `img` element can't hold anything"),
            (r#"{{ html().mailto() }}"#, "`html().mailto(..)` needs an e-mail address"),
            (r#"{{ html().select("s", "text") }}"#, "a select's options are a map of values to texts or a list"),
            (r#"{{ html().select("s", [["a", "b", "c"]]) }}"#, "an option in a list is a pair of a value and a text"),
            (r#"{{ html().failing() }}"#, "the macro failed"),
            // Outside a request there's no session, so there's no token for a form.
            (r#"{{ html().form_open("POST", "/x") }}"#, "a form's CSRF token needs a session"),
            (r#"{{ html().token() }}"#, "a form's CSRF token needs a session"),
        ] {
            let error = render_error(&base, template);

            assert!(error.contains(message), "{template}: {error}");
        }

        // A form that only reads needs no session.
        assert_eq!(
            render(&base, r#"{{ html().form("GET", "/search", html().search("q"), name="search") }}"#),
            r#"<form method="GET" action="/search" name="search"><input type="search" name="q" id="q"></form>"#
        );
        assert_eq!(
            render(&base, r#"{{ html().form_open("get") }}{{ html().form_close() }}"#),
            r#"<form method="GET"></form>"#
        );
    })
    .await;
}

#[laravel::test]
async fn methods_of_your_own_can_be_added() {
    let base = base("macros");
    let app = configure_in(base.to_str().unwrap()).create();

    app.scope(async || {
        let yes_no = concat!(
            r#"<div class="yes-no">"#,
            r#"<label><input type="radio" name="newsletter" id="newsletter_1" value="1" checked="checked"> Yes</label>"#,
            r#"<label><input type="radio" name="newsletter" id="newsletter_0" value="0"> No</label>"#,
            "</div>"
        );

        // The macro's builder knows the model the template bound.
        for call in ["yes_no", "yesNo"] {
            assert_eq!(
                render_with(
                    &base,
                    &format!(r#"{{{{ html().model(user) }}}}{{{{ html().{call}("newsletter") }}}}"#),
                    data! { user => json!({ "newsletter": 1 }) }
                )
                .unwrap(),
                yes_no,
                "{call}"
            );
        }

        // The built-in method is called, not a macro with its name.
        assert_eq!(
            render(&base, r#"{{ html().text("a") }}"#),
            r#"<input type="text" name="a" id="a">"#
        );

        // A function of your own, with a builder of its own.
        assert_eq!(
            render_with(
                &base,
                r#"{{ html().model(filters) }}{{ search_box("q") }}"#,
                data! { filters => json!({ "q": "rust" }) }
            )
            .unwrap(),
            r#"<div class="search"><input type="search" name="q" id="q" value="rust" placeholder="Search"></div>"#
        );
    })
    .await;
}

#[laravel::test]
async fn html_works_inside_macros_layouts_and_with_missing_values() {
    let base = base("macros-and-layouts");
    let app = configure_in(base.to_str().unwrap()).create();

    app.scope(async || {
        // `for` is a word of the template language, and still a keyword argument.
        assert_eq!(
            render(&base, r#"{{ html().label("E-mail", for="email") }}"#),
            r#"<label for="email">E-mail</label>"#
        );

        // A value the view wasn't given counts as not given.
        assert_eq!(
            render(&base, r#"{{ html().text("name", missing, placeholder=missing) }}"#),
            r#"<input type="text" name="name" id="name">"#
        );
        assert_eq!(
            render(&base, r#"{{ html().div(missing, class=missing) }}"#),
            "<div></div>"
        );

        // A component made with a macro sees the bound model.
        let component = concat!(
            r#"{% macro field(name, label) %}"#,
            r#"{{ html().div([html().label(label, name), html().text(name)], class="field") }}"#,
            r#"{% endmacro %}"#,
            r#"{{ html().model(user) }}{{ field("name", "Name") }}"#,
        );

        assert_eq!(
            render_with(&base, component, data! { user => user() }).unwrap(),
            r#"<div class="field"><label for="name">Name</label><input type="text" name="name" id="name" value="Sebastian"></div>"#
        );

        // So does a block of a page that extends a layout.
        std::fs::write(
            base.join("resources/views/layout.html"),
            r#"<body>{% block content %}{% endblock %}</body>"#,
        )
        .unwrap();

        assert_eq!(
            render_with(
                &base,
                r#"{% extends "layout" %}{% block content %}{{ html().model(user) }}{{ html().email("email") }}{% endblock %}"#,
                data! { user => user() }
            )
            .unwrap(),
            r#"<body><input type="email" name="email" id="email" value="sebastian@example.com"></body>"#
        );

        // The result of a method can be kept and used later.
        assert_eq!(
            render(
                &base,
                r#"{% set icon = html().i(class="fa fa-eye") %}{{ html().button([icon, " Show"]) }}{{ html().a("/", icon) }}"#
            ),
            r#"<button><i class="fa fa-eye"></i> Show</button><a href="/"><i class="fa fa-eye"></i></a>"#
        );

        // A loop builds a list.
        assert_eq!(
            render_with(
                &base,
                r#"{{ html().open("ul") }}{% for item in items %}{{ html().element("li", item) }}{% endfor %}{{ html().close("ul") }}"#,
                data! { items => vec!["a", "b & c"] }
            )
            .unwrap(),
            "<ul><li>a</li><li>b &amp; c</li></ul>"
        );
    })
    .await;
}

/// The examples of the README, with the output it shows for them.
#[laravel::test]
async fn the_examples_of_the_readme_write_what_it_says() {
    let base = base("readme");
    let app = configure_in(base.to_str().unwrap()).create();

    app.scope(async || {
        let elements = concat!(
            r#"{{ html().span("Hello world!", class="fa fa-eye") }}"#,
            "\n",
            r#"{{ html().a("/docs", "Read the docs", target="_blank") }}"#,
            "\n",
            r#"{{ html().img("/logo.svg", "Acme", loading="lazy") }}"#,
            "\n",
            r#"{{ html().element("section", "Any tag works", id="intro") }}"#,
        );

        assert_eq!(
            render(&base, elements),
            concat!(
                r#"<span class="fa fa-eye">Hello world!</span>"#,
                "\n",
                r#"<a href="/docs" target="_blank">Read the docs</a>"#,
                "\n",
                r#"<img src="/logo.svg" alt="Acme" loading="lazy">"#,
                "\n",
                r#"<section id="intro">Any tag works</section>"#,
            )
        );

        assert_eq!(
            render_with(
                &base,
                concat!(
                    r#"{{ html().open("div", class=["card", {"card-active": active}]) }}"#,
                    "<h2>{{ title }}</h2>",
                    r#"{{ html().close("div") }}"#,
                ),
                data! { active => true, title => "Inbox" }
            )
            .unwrap(),
            r#"<div class="card card-active"><h2>Inbox</h2></div>"#
        );
        assert_eq!(
            render_with(
                &base,
                r#"<body {{ html().class(["app", {"dark": dark_mode, "wide": false}]) }}>"#,
                data! { dark_mode => true }
            )
            .unwrap(),
            r#"<body class="app dark">"#
        );
        assert_eq!(
            render_with(
                &base,
                r#"{{ html().p(comment.body) }}"#,
                data! { comment => json!({ "body": "<script>alert(1)</script>" }) }
            )
            .unwrap(),
            "<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>"
        );
        assert_eq!(
            render(
                &base,
                r#"{{ html().div([
    html().label("Name", "name"),
    html().text("name"),
], class="field") }}"#
            ),
            r#"<div class="field"><label for="name">Name</label><input type="text" name="name" id="name"></div>"#
        );
        assert_eq!(
            render_with(
                &base,
                r#"{{ html().div(post.body_html|safe, class="prose") }}"#,
                data! { post => json!({ "body_html": "<p>Hi</p>" }) }
            )
            .unwrap(),
            r#"<div class="prose"><p>Hi</p></div>"#
        );
        assert_eq!(
            render(&base, r#"{{ html().text("name", placeholder="Your name", maxlength=40) }}"#),
            r#"<input type="text" name="name" id="name" placeholder="Your name" maxlength="40">"#
        );

        // The rules for attributes.
        assert_eq!(
            render_with(
                &base,
                concat!(
                    r#"{{ html().text("a", disabled=user.locked) }}"#,
                    r#"{{ html().button("Go", class=["btn", size]) }}"#,
                    r#"{{ html().button("Go", class=["btn", {"btn-primary": primary, "disabled": not ready}]) }}"#,
                    r#"{{ html().div(title="shown" if ready) }}"#,
                    r#"{{ html().div(title="shown" if primary) }}"#,
                    r#"{{ html().div(title=primary and "shown") }}"#,
                ),
                data! { user => json!({ "locked": true }), size => "btn-lg", primary => true, ready => false }
            )
            .unwrap(),
            concat!(
                r#"<input type="text" name="a" id="a" disabled="disabled">"#,
                r#"<button class="btn btn-lg">Go</button>"#,
                r#"<button class="btn btn-primary disabled">Go</button>"#,
                "<div></div>",
                r#"<div title="shown"></div>"#,
                r#"<div title="shown"></div>"#,
            )
        );

        assert_eq!(
            render(
                &base,
                concat!(
                    r#"{{ html().label("Birthday", "birthday") }}"#,
                    "\n",
                    r#"{{ html().date("birthday", min="1900-01-01") }}"#,
                )
            ),
            concat!(
                r#"<label for="birthday">Birthday</label>"#,
                "\n",
                r#"<input type="date" name="birthday" id="birthday" min="1900-01-01">"#,
            )
        );
        assert_eq!(
            render(
                &base,
                r#"{{ html().date("d", "2026-10-05T14:30:00Z") }}{{ html().datetime("d", "2026-10-05T14:30:00Z") }}{{ html().time("d", "2026-10-05T14:30:00Z") }}"#
            ),
            concat!(
                r#"<input type="date" name="d" id="d" value="2026-10-05">"#,
                r#"<input type="datetime-local" name="d" id="d" value="2026-10-05T14:30:00">"#,
                r#"<input type="time" name="d" id="d" value="14:30:00">"#,
            )
        );
        assert_eq!(
            render(&base, r#"<output>{{ html().value("quantity", 1) }}</output>"#),
            "<output>1</output>"
        );

        assert_eq!(
            render(
                &base,
                concat!(
                    r#"{{ html().checkbox("newsletter") }}"#,
                    "\n",
                    r#"{{ html().checkbox("terms", false) }}"#,
                    "\n",
                    r#"{{ html().checkbox("format", true, "html") }}"#,
                )
            ),
            concat!(
                r#"<input type="checkbox" name="newsletter" id="newsletter" value="1">"#,
                "\n",
                r#"<input type="checkbox" name="terms" id="terms" value="1">"#,
                "\n",
                r#"<input type="checkbox" name="format" id="format" value="html" checked="checked">"#,
            )
        );
        assert_eq!(
            render_with(
                &base,
                r#"{{ html().model(user) }}{% for role in ["editor", "admin"] %}{{ html().checkbox("roles[]", value=role, id="role_" ~ role) }}{% endfor %}"#,
                data! { user => json!({ "roles": ["admin"] }) }
            )
            .unwrap(),
            concat!(
                r#"<input type="checkbox" name="roles[]" id="role_editor" value="editor">"#,
                r#"<input type="checkbox" name="roles[]" id="role_admin" value="admin" checked="checked">"#,
            )
        );
        assert_eq!(
            render_with(
                &base,
                concat!(
                    r#"{{ html().model(user) }}"#,
                    r#"{{ html().radio("plan", true, "free") }}"#,
                    "\n",
                    r#"{{ html().radio("plan", false, "pro") }}"#,
                ),
                data! { user => json!({ "plan": "pro" }) }
            )
            .unwrap(),
            concat!(
                r#"<input type="radio" name="plan" id="plan_free" value="free">"#,
                "\n",
                r#"<input type="radio" name="plan" id="plan_pro" value="pro" checked="checked">"#,
            )
        );
        // Without a model, the group starts with the button that says so.
        assert_eq!(
            render(
                &base,
                r#"{{ html().radio("plan", true, "free") }}{{ html().radio("plan", false, "pro") }}"#
            ),
            concat!(
                r#"<input type="radio" name="plan" id="plan_free" value="free" checked="checked">"#,
                r#"<input type="radio" name="plan" id="plan_pro" value="pro">"#,
            )
        );
        assert_eq!(
            render(&base, r#"{{ html().select("size", {"s": "Small", "m": "Medium", "l": "Large"}, "m") }}"#),
            r#"<select name="size" id="size"><option value="s">Small</option><option value="m" selected="selected">Medium</option><option value="l">Large</option></select>"#
        );
        assert_eq!(
            render(&base, r#"{{ html().select("pet", {"Cats": {"leopard": "Leopard"}, "Dogs": {"spaniel": "Spaniel"}}) }}"#),
            concat!(
                r#"<select name="pet" id="pet">"#,
                r#"<optgroup label="Cats"><option value="leopard">Leopard</option></optgroup>"#,
                r#"<optgroup label="Dogs"><option value="spaniel">Spaniel</option></optgroup>"#,
                "</select>"
            )
        );

        // The component made with a template's macro.
        assert_eq!(
            render(
                &base,
                r#"{% macro field(name, label) %}
    {{ html().div([html().label(label, name), html().text(name)], class="field") }}
{% endmacro %}

{{ field("name", "Name") }}"#
            )
            .trim(),
            r#"<div class="field"><label for="name">Name</label><input type="text" name="name" id="name"></div>"#
        );
    })
    .await;
}

#[laravel::test(app = create)]
async fn the_form_the_readme_opens_with_is_written_as_shown(app: Application) {
    let page = app.get("/intro").await;
    page.assert_ok();

    let html = page.text();
    let token = after(&html, TOKEN).to_owned();

    assert_eq!(
        html.replace(&token, "..."),
        r#"<form method="POST" action="/profile"><input type="hidden" name="_method" value="PUT"><input type="hidden" name="_token" value="..." autocomplete="off">
    <label for="email">E-mail</label>
    <input type="email" name="email" id="email" placeholder="you@example.com" required>
    <button type="submit">Save</button>
</form>"#
    );
}

#[laravel::test(app = create)]
async fn a_form_in_a_page_is_filled_in_from_the_model(app: Application) {
    let page = app.get("/profile").await;
    page.assert_ok();

    let html = page.text();
    let token = after(&html, TOKEN);

    assert_eq!(token.len(), 40, "the session's token: {token}");
    assert!(html.contains(&format!(
        concat!(
            r#"<form class="stack" method="POST" action="/profile">"#,
            r#"<input type="hidden" name="_method" value="PUT">"#,
            r#"<input type="hidden" name="_token" value="{}" autocomplete="off">"#
        ),
        token
    )));

    for field in [
        r#"<label for="name">Name</label>"#,
        r#"<input type="text" name="name" id="name" value="Sebastian" required>"#,
        r#"<input type="email" name="email" id="email" value="sebastian@example.com" placeholder="you@example.com">"#,
        r#"<input type="password" name="password" id="password">"#,
        r#"<textarea name="bio" id="bio" rows="3">Writes &lt;code&gt;</textarea>"#,
        r#"<option value>Choose a country</option><option value="ae">United Arab Emirates</option><option value="be" selected="selected">Belgium</option>"#,
        r#"<select name="languages[]" id="languages" multiple><option value="en" selected="selected">English</option><option value="nl" selected="selected">Dutch</option><option value="ar">Arabic</option></select>"#,
        r#"<input type="checkbox" name="newsletter" id="newsletter" value="1" checked="checked">"#,
        r#"<input type="checkbox" name="terms" id="terms" value="1">"#,
        r#"<input type="radio" name="plan" id="plan_free" value="free">"#,
        r#"<input type="radio" name="plan" id="plan_pro" value="pro" checked="checked">"#,
        r#"<input type="checkbox" name="roles[]" id="role_editor" value="editor" checked="checked">"#,
        r#"<input type="checkbox" name="roles[]" id="role_admin" value="admin">"#,
        r#"<input type="text" name="address[city]" id="address[city]" value="Antwerp">"#,
        r#"<input type="date" name="birthday" id="birthday" value="1990-04-12">"#,
        r#"<input type="hidden" name="source" id="source" value="web">"#,
        r#"<button class="btn" type="submit">Save</button>"#,
        "</form>",
        // After `end_model()` the model is gone.
        r#"<p id="after"><input type="text" name="name" id="name"></p>"#,
    ] {
        assert!(html.contains(field), "{field}\n\n{html}");
    }

    assert!(!html.contains("to fix"));
}

#[laravel::test(app = create)]
async fn a_form_that_comes_back_shows_what_the_visitor_typed(app: Application) {
    // The name is too long, so the form is sent back. The visitor also unchecked the
    // newsletter, checked the terms, and changed every other field.
    let page = app
        .post("/profile")
        .from("/profile")
        .form([
            ("_method", "PUT"),
            ("name", "A name that is too long"),
            ("email", "freek@example.com"),
            ("password", "typed-secret"),
            ("bio", "Typed <b>bio</b>"),
            ("country", "ae"),
            ("languages[]", "ar"),
            ("terms", "1"),
            ("plan", "free"),
            ("roles[]", "admin"),
            ("address[city]", "Dubai"),
            ("birthday", "2001-02-03"),
            ("source", "changed"),
        ])
        .follow_redirects()
        .await;

    page.assert_ok();

    let html = page.text();

    for field in [
        r#"<p class="errors">1 to fix</p>"#,
        r#"<input type="text" name="name" id="name" value="A name that is too long" required>"#,
        r#"<input type="email" name="email" id="email" value="freek@example.com" placeholder="you@example.com">"#,
        // A password is never sent back.
        r#"<input type="password" name="password" id="password">"#,
        r#"<textarea name="bio" id="bio" rows="3">Typed &lt;b&gt;bio&lt;/b&gt;</textarea>"#,
        r#"<option value>Choose a country</option><option value="ae" selected="selected">United Arab Emirates</option><option value="be">Belgium</option>"#,
        r#"<option value="en">English</option><option value="nl">Dutch</option><option value="ar" selected="selected">Arabic</option>"#,
        // Unchecked by the visitor, though the model has it on.
        r#"<input type="checkbox" name="newsletter" id="newsletter" value="1">"#,
        // Checked by the visitor, though the template starts it unchecked.
        r#"<input type="checkbox" name="terms" id="terms" value="1" checked="checked">"#,
        r#"<input type="radio" name="plan" id="plan_free" value="free" checked="checked">"#,
        r#"<input type="radio" name="plan" id="plan_pro" value="pro">"#,
        r#"<input type="checkbox" name="roles[]" id="role_editor" value="editor">"#,
        r#"<input type="checkbox" name="roles[]" id="role_admin" value="admin" checked="checked">"#,
        r#"<input type="text" name="address[city]" id="address[city]" value="Dubai">"#,
        r#"<input type="date" name="birthday" id="birthday" value="2001-02-03">"#,
        // Old input wins over the starting value of the hidden field.
        r#"<input type="hidden" name="source" id="source" value="changed">"#,
        // Old input is still there after `end_model()`.
        r#"<p id="after"><input type="text" name="name" id="name" value="A name that is too long"></p>"#,
    ] {
        assert!(html.contains(field), "{field}\n\n{html}");
    }

    assert!(!html.contains("typed-secret"));
    assert!(!html.contains("Sebastian"));
}

#[laravel::test(app = create)]
async fn starting_values_give_way_to_what_was_sent(app: Application) {
    // The first time, every field starts the way the template says.
    let html = app.get("/starts").await.text();

    for field in [
        r#"<input type="text" name="title" id="title" value="Untitled">"#,
        r#"<textarea name="body" id="body">Write here</textarea>"#,
        r#"<input type="checkbox" name="publish" id="publish" value="1" checked="checked">"#,
        r#"<input type="radio" name="visibility" id="visibility_public" value="public" checked="checked">"#,
        r#"<input type="radio" name="visibility" id="visibility_private" value="private">"#,
        r#"<option value="rust" selected="selected">rust</option><option value="php">php</option>"#,
        r#"<option value>Choose</option><option value="news">news</option><option value="guides" selected="selected">guides</option>"#,
        r#"<input type="number" name="copies" id="copies" value="1" min="0" max="10" step="1">"#,
        "<output>fallback</output>",
    ] {
        assert!(html.contains(field), "{field}\n\n{html}");
    }

    // The visitor emptied the body, unchecked the box, chose the other button, unselected
    // every tag and chose the placeholder. The title is too long, so the form comes back.
    let page = app
        .post("/starts")
        .from("/starts")
        .form([
            ("title", "Too long a title"),
            ("body", ""),
            ("visibility", "private"),
            ("category", ""),
            ("copies", "3"),
        ])
        .follow_redirects()
        .await;

    page.assert_ok();

    let html = page.text();

    for field in [
        r#"<input type="text" name="title" id="title" value="Too long a title">"#,
        r#"<textarea name="body" id="body"></textarea>"#,
        r#"<input type="checkbox" name="publish" id="publish" value="1">"#,
        r#"<input type="radio" name="visibility" id="visibility_public" value="public">"#,
        r#"<input type="radio" name="visibility" id="visibility_private" value="private" checked="checked">"#,
        r#"<option value="rust">rust</option><option value="php">php</option>"#,
        r#"<option value selected="selected">Choose</option><option value="news">news</option><option value="guides">guides</option>"#,
        // The number reads as it did the first time, with what was sent as its value.
        r#"<input type="number" name="copies" id="copies" value="3" min="0" max="10" step="1">"#,
        "<output>Too long a title</output>",
    ] {
        assert!(html.contains(field), "{field}\n\n{html}");
    }

    // A title that was sent empty leaves the helper with nothing, not with its fallback.
    let page = app
        .post("/starts")
        .from("/starts")
        .form([("title", ""), ("body", "Body")])
        .follow_redirects()
        .await;
    let html = page.text();

    assert!(
        html.contains(r#"<input type="text" name="title" id="title">"#),
        "{html}"
    );
    assert!(html.contains("<output></output>"), "{html}");
}

#[laravel::test(app = create)]
async fn a_form_takes_what_route_returns_as_its_address(app: Application) {
    let page = app.get("/remover").await;
    page.assert_ok();

    let html = page.text();
    let action = after(&html, r#"<form method="POST" action=""#);

    assert!(action.ends_with("/posts/7"), "{action}");
    assert!(
        html.contains(r#"<input type="hidden" name="_method" value="DELETE">"#),
        "{html}"
    );

    // The form posts, and its hidden field makes the request the `DELETE` the route takes.
    app.post("/posts/7")
        .form([("_method", "DELETE")])
        .await
        .assert_ok()
        .assert_see("removed post 7");
}

#[laravel::test(app = create)]
async fn each_form_of_a_page_is_filled_in_from_its_own_input(app: Application) {
    let fresh = app.get("/account").await.text();

    for field in [
        // A named form says its name in a hidden field.
        r#"<form method="POST" action="/login"><input type="hidden" name="_token" value=""#,
        r#"autocomplete="off"><input type="hidden" name="_form" value="login">"#,
        r#"<input type="hidden" name="_form" value="register">"#,
        // The login form has no model, and the register form has one.
        r#"<input type="email" name="email" id="email">"#,
        r#"<input type="checkbox" name="remember" id="remember" value="1" checked="checked">"#,
        r#"<input type="email" name="email" id="email" value="sebastian@example.com">"#,
        r#"<input type="checkbox" name="newsletter" id="newsletter" value="1" checked="checked">"#,
        r#"<input type="checkbox" name="terms" id="terms" value="1" checked="checked">"#,
        r#"<input type="radio" name="plan" id="plan_pro" value="pro" checked="checked">"#,
        r#"<aside><input type="email" name="email" id="email" value="outside@example.com"></aside>"#,
    ] {
        assert!(fresh.contains(field), "{field}\n\n{fresh}");
    }

    // The login form comes back with a wrong address and "remember me" unchecked.
    let page = app
        .post("/login")
        .from("/account")
        .form([("_form", "login"), ("email", "not-an-address")])
        .follow_redirects()
        .await;

    page.assert_ok();

    let html = page.text();
    let (login, rest) = html.split_once("</form>").unwrap();
    let (register, outside) = rest.split_once("</form>").unwrap();

    // The login form shows what was sent, and its error.
    assert!(login.contains(r#"<p class="error">"#), "{login}");
    assert!(
        login.contains(r#"<input type="email" name="email" id="email" value="not-an-address">"#),
        "{login}"
    );
    assert!(
        login.contains(r#"<input type="checkbox" name="remember" id="remember" value="1">"#),
        "{login}"
    );

    // The register form is as it was, though it has a field of the same name.
    for field in [
        r#"<input type="email" name="email" id="email" value="sebastian@example.com">"#,
        r#"<input type="checkbox" name="newsletter" id="newsletter" value="1" checked="checked">"#,
        r#"<input type="checkbox" name="terms" id="terms" value="1" checked="checked">"#,
        r#"<input type="radio" name="plan" id="plan_free" value="free">"#,
        r#"<input type="radio" name="plan" id="plan_pro" value="pro" checked="checked">"#,
    ] {
        assert!(register.contains(field), "{field}\n\n{register}");
    }

    // So is a field outside both forms.
    assert!(
        outside.contains(
            r#"<input type="email" name="email" id="email" value="outside@example.com">"#
        ),
        "{outside}"
    );
}

#[laravel::test(app = create)]
async fn the_token_in_the_form_is_the_one_the_framework_checks(app: Application) {
    let page = app.get("/profile").await;
    let html = page.text();
    let token = after(&html, TOKEN);

    let send = |token: &str| {
        app.post("/profile")
            .with_cookies_from(&page)
            // The test client's requests count as coming from the page itself, which needs
            // no token. A request from another site needs the one in the form.
            .header("Sec-Fetch-Site", "cross-site")
            .form([
                ("_method", "PUT"),
                ("_token", token),
                ("name", "Taylor"),
                ("email", "taylor@example.com"),
            ])
    };

    send(token)
        .await
        .assert_ok()
        .assert_see("saved Taylor taylor@example.com");

    send("not-the-token").await.assert_status(419);
}

#[laravel::test(app = create)]
async fn a_get_form_has_no_token(app: Application) {
    let page = app.get("/search?q=rust").await;

    page.assert_ok();
    assert_eq!(
        page.text().trim(),
        r#"<form method="GET" action="/search"><input type="search" name="q" id="q"></form>"#
    );
}

#[laravel::test(app = create)]
async fn a_form_built_in_a_handler_is_filled_in_too(app: Application) {
    let page = app.get("/built").await;
    page.assert_ok();

    let html = page.text();
    let token = after(&html, TOKEN);

    assert_eq!(
        html.trim(),
        format!(
            concat!(
                "<main>",
                r#"<form class="stack" method="POST" action="/built">"#,
                r#"<input type="hidden" name="_method" value="PATCH">"#,
                r#"<input type="hidden" name="_token" value="{}" autocomplete="off">"#,
                r#"<label for="name">Name</label>"#,
                r#"<input type="text" name="name" id="name" value="Sebastian" required>"#,
                r#"<input type="checkbox" name="newsletter" id="newsletter" value="1" checked="checked">"#,
                r#"<select name="country" id="country">"#,
                r#"<option value>Choose</option>"#,
                r#"<option value="ae">United Arab Emirates</option>"#,
                r#"<option value="be" selected="selected">Belgium</option>"#,
                "</select>",
                r#"<textarea name="bio" id="bio">Writes &lt;code&gt;</textarea>"#,
                r#"<button type="submit">Save</button>"#,
                "</form>",
                "</main>"
            ),
            token
        )
    );

    // The form comes back with what was typed.
    let page = app
        .post("/built")
        .from("/built")
        .form([
            ("_method", "PATCH"),
            ("name", "A name that is too long"),
            ("email", "nope"),
            ("country", "ae"),
            ("bio", "Typed"),
        ])
        .follow_redirects()
        .await;

    page.assert_ok();

    let html = page.text();

    for field in [
        r#"<input type="text" name="name" id="name" value="A name that is too long" required>"#,
        r#"<input type="checkbox" name="newsletter" id="newsletter" value="1">"#,
        r#"<option value>Choose</option><option value="ae" selected="selected">United Arab Emirates</option><option value="be">Belgium</option>"#,
        r#"<textarea name="bio" id="bio">Typed</textarea>"#,
    ] {
        assert!(html.contains(field), "{field}\n\n{html}");
    }
}

#[laravel::test(app = create)]
async fn an_element_can_be_the_response(app: Application) {
    let page = app.get("/element").await;

    page.assert_ok();
    assert_eq!(
        page.header("content-type"),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(
        page.text(),
        r#"<div id="fragment"><input type="text" name="name" id="name" value="Guest"></div>"#
    );

    // Old input flashed to the session replaces the starting value.
    let page = app
        .get("/element")
        .with_session(json!({ "_old_input": { "name": "Typed" } }))
        .await;

    assert_eq!(
        page.text(),
        r#"<div id="fragment"><input type="text" name="name" id="name" value="Typed"></div>"#
    );
}

#[laravel::test(app = create)]
async fn a_plain_builder_finds_the_token_of_the_request_it_runs_in(app: Application) {
    let page = app.get("/context").await;
    page.assert_ok();

    let html = page.text();
    let token = after(&html, TOKEN);

    assert_eq!(token.len(), 40);
    assert_eq!(
        html,
        format!(
            r#"<form method="POST" action="/context"><input type="hidden" name="_token" value="{token}" autocomplete="off"><input type="text" name="name" id="name"></form>"#
        )
    );
}

#[laravel::test(app = create)]
async fn input_given_to_the_view_itself_fills_the_fields_in(app: Application) {
    // The visitor typed a name and left the newsletter unchecked, and the handler renders
    // the form again without a redirect.
    let page = app.post("/attached").form([("name", "Typed")]).await;

    page.assert_ok();

    let html = page.text();
    let fields: Vec<&str> = html.trim().split('|').collect();

    assert_eq!(
        fields,
        [
            r#"<input type="text" name="name" id="name" value="Typed">"#,
            // The model has the newsletter on, and the form that was sent has it off.
            r#"<input type="checkbox" name="newsletter" id="newsletter" value="1">"#,
            // The form didn't have this field, so it's filled in as before.
            r#"<input type="text" name="email" id="email" value="sebastian@example.com">"#,
        ]
    );

    // A field that was sent empty stays empty.
    let page = app
        .post("/attached")
        .form([("name", ""), ("email", ""), ("newsletter", "1")])
        .await;
    let html = page.text();
    let fields: Vec<&str> = html.trim().split('|').collect();

    assert_eq!(
        fields,
        [
            r#"<input type="text" name="name" id="name">"#,
            r#"<input type="checkbox" name="newsletter" id="newsletter" value="1" checked="checked">"#,
            r#"<input type="text" name="email" id="email">"#,
        ]
    );
}

#[laravel::test(app = create)]
async fn a_handler_can_give_the_builder_the_input_it_was_sent(app: Application) {
    let page = app.post("/again").form([("name", "Typed")]).await;

    page.assert_ok();
    assert_eq!(
        page.text(),
        concat!(
            "<div>",
            r#"<input type="text" name="name" id="name" value="Typed">"#,
            r#"<input type="checkbox" name="newsletter" id="newsletter" value="1">"#,
            "</div>"
        )
    );
}

#[laravel::test(app = create)]
async fn without_a_session_only_a_get_form_can_be_made(app: Application) {
    let page = app.get("/api/search-form").await;

    page.assert_ok();
    assert_eq!(
        page.text(),
        r#"<form method="GET" action="/api/search"><input type="search" name="q" id="q"></form>"#
    );

    app.get("/api/post-form").await.assert_status(500);
}

#[laravel::test(app = create)]
async fn the_tags_of_a_page_are_what_a_browser_expects(app: Application) {
    let html = app.get("/profile").await.text();

    // One form, opened and closed once, with its fields inside it.
    assert_eq!(html.matches("<form").count(), 1);
    assert_eq!(html.matches("</form>").count(), 1);
    assert!(html.find("<form").unwrap() < html.find(r#"name="name""#).unwrap());
    assert!(html.find(r#"type="submit""#).unwrap() < html.find("</form>").unwrap());
    assert_eq!(
        tag(&html, "<form"),
        r#"<form class="stack" method="POST" action="/profile">"#
    );
}
