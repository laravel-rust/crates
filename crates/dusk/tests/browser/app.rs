//! The application the browser tests drive: pages with forms, sessions, a sign-in, scripts,
//! uploads, redirects, dialogs, cookies and frames.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::Application;
use laravel::auth::{Auth, Authenticatable, RememberToken};
use laravel::cookie::Cookie;
use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::hash::{Password, PasswordHash};
use laravel::http::{IntoResponse, Redirect, Request, Response, UploadedFile};
use laravel::model::{self, model};
use laravel::prelude::*;
use laravel::session::Session;
use laravel::time::Timestamp;
use laravel::view::Html;
use laravel_dusk::DuskServiceProvider;

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Escape text for HTML.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn page(title: &str, body: &str) -> Html {
    Html::raw(format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head><body>{body}</body></html>"
    ))
}

fn csrf(request: &Request) -> laravel::Result<String> {
    Ok(format!(
        "<input type=\"hidden\" name=\"_token\" value=\"{}\">",
        request.session()?.token()
    ))
}

pub async fn home() -> Html {
    page(
        "Dusk Test App",
        r#"<h1>Welcome</h1>
        <p dusk="greeting" class="greeting">Hello, visitor</p>
        <nav>
          <a href="/login">Sign in</a>
          <a href="/form">Profile form</a>
          <a href="/scripts">Scripts</a>
          <a href="/secret" style="display: none">Secret page</a>
        </nav>
        <ul class="items"><li>One</li><li>Two</li><li>Three</li></ul>
        <p class="empty"></p>
        <a dusk="docs" href="/docs" title="Read the docs" data-section="intro" aria-label="Documentation" class="link primary">Docs</a>"#,
    )
}

pub async fn login_page(request: Request) -> laravel::Result<Html> {
    let status = request
        .session()?
        .get::<String>("status")
        .unwrap_or_default();
    Ok(page(
        "Sign in",
        &format!(
            r#"<h1>Sign in</h1>
            <p class="status" dusk="status">{}</p>
            <form method="POST" action="/login">
              {}
              <label>Email <input type="email" name="email"></label>
              <label>Password <input type="password" name="password"></label>
              <label><input type="checkbox" name="remember" value="1"> Remember me</label>
              <button type="submit" dusk="login-button">Log in</button>
            </form>"#,
            escape(&status),
            csrf(&request)?
        ),
    ))
}

#[laravel::input]
#[validate(anyone)]
pub struct Login {
    #[validate(required, email)]
    email: String,
    #[validate(required)]
    password: Password,
    #[serde(default)]
    remember: bool,
}

pub async fn login(
    auth: Auth<User>,
    session: Session,
    form: Valid<Login>,
) -> laravel::Result<Redirect> {
    if auth
        .attempt(&form.email, &form.password)
        .remember(form.remember)
        .await
        .is_err()
    {
        session.flash("status", "These credentials do not match our records.");
        return Ok(Redirect::to("/login"));
    }

    Ok(Redirect::to("/dashboard"))
}

pub async fn dashboard(auth: Auth<User>, request: Request) -> laravel::Result<Html> {
    let body = match auth.user().await? {
        Some(user) => format!(
            r#"<h1>Dashboard</h1>
            <p dusk="hello">Hello, {}</p>
            <form method="POST" action="/logout">{}<button type="submit">Log out</button></form>"#,
            escape(&user.name),
            csrf(&request)?
        ),
        None => r#"<h1>Dashboard</h1><p dusk="hello">Hello, guest</p>"#.to_owned(),
    };
    Ok(page("Dashboard", &body))
}

pub async fn logout(auth: Auth<User>) -> laravel::Result<Redirect> {
    auth.logout().await?;
    Ok(Redirect::to("/"))
}

pub async fn form_page(request: Request) -> laravel::Result<Html> {
    Ok(page(
        "Profile",
        &format!(
            r#"<h1>Profile</h1>
            <form method="POST" action="/form" enctype="multipart/form-data">
              {}
              <input type="text" name="name" id="name" value="Old name">
              <input type="email" name="email" dusk="email-field">
              <textarea name="bio">Writes code.</textarea>
              <select name="country">
                <option value="">Choose one</option>
                <option value="ae">United Arab Emirates</option>
                <option value="pk">Pakistan</option>
                <option value="nl" disabled>Netherlands</option>
              </select>
              <select name="languages[]" multiple>
                <option value="rust" selected>Rust</option>
                <option value="php">PHP</option>
                <option value="go">Go</option>
              </select>
              <label><input type="checkbox" name="terms" value="1"> I agree</label>
              <label><input type="checkbox" name="newsletter" value="1" checked> Newsletter</label>
              <label><input type="checkbox" name="tags[]" value="laravel"> Laravel</label>
              <label><input type="checkbox" name="tags[]" value="rust"> Rust</label>
              <input type="checkbox" name="partial" dusk="partial">
              <label><input type="radio" name="plan" value="free" checked> Free</label>
              <label><input type="radio" name="plan" value="pro"> Pro</label>
              <input type="file" name="document">
              <input type="text" name="locked" value="Read only" disabled>
              <input type="submit" name="draft" value="Save draft">
              <button type="submit" dusk="save">Save profile</button>
            </form>
            <script>document.querySelector('[dusk=partial]').indeterminate = true;</script>"#,
            csrf(&request)?
        ),
    ))
}

#[laravel::input]
#[validate(anyone)]
pub struct Profile {
    name: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    bio: Option<String>,
    #[serde(default)]
    country: Option<String>,
    #[serde(default)]
    languages: Vec<String>,
    #[serde(default)]
    terms: bool,
    #[serde(default)]
    tags: Vec<String>,
    plan: String,
    document: Option<UploadedFile>,
    #[serde(default)]
    draft: Option<String>,
}

pub async fn save_profile(form: Valid<Profile>) -> laravel::Result<Html> {
    let document = match &form.document {
        Some(file) => format!(
            "{} ({} bytes)",
            file.client_name(),
            file.bytes().await?.len()
        ),
        None => "none".to_owned(),
    };
    let rows = [
        ("name", form.name.clone()),
        ("email", form.email.clone().unwrap_or_default()),
        ("bio", form.bio.clone().unwrap_or_default()),
        ("country", form.country.clone().unwrap_or_default()),
        ("languages", form.languages.join(",")),
        ("terms", form.terms.to_string()),
        ("tags", form.tags.join(",")),
        ("plan", form.plan.clone()),
        ("document", document),
        ("draft", form.draft.clone().unwrap_or_default()),
    ];
    let rows: String = rows
        .iter()
        .map(|(name, value)| format!("<dt>{name}</dt><dd dusk=\"{name}\">{}</dd>", escape(value)))
        .collect();

    Ok(page(
        "Profile saved",
        &format!("<h1>Profile saved</h1><dl>{rows}</dl>"),
    ))
}

pub async fn counter(session: Session) -> Html {
    let count = session.get::<u64>("count").unwrap_or(0) + 1;
    session.put("count", count);
    page("Counter", &format!("<p dusk=\"count\">Count: {count}</p>"))
}

pub async fn scripts() -> Html {
    page(
        "Scripts",
        r#"<h1>Scripts</h1>
        <button dusk="reveal" onclick="setTimeout(() => document.getElementById('later').hidden = false, 300)">Reveal</button>
        <p id="later" dusk="later" hidden>Shown later</p>
        <p dusk="doomed">This goes away</p>
        <button dusk="remove" onclick="setTimeout(() => document.querySelector('[dusk=doomed]').remove(), 300)">Remove</button>
        <button dusk="alert" onclick="alert('Saved!'); document.getElementById('answer').textContent = 'alerted'">Alert</button>
        <button dusk="confirm" onclick="document.getElementById('answer').textContent = confirm('Delete it?') ? 'confirmed' : 'cancelled'">Confirm</button>
        <button dusk="prompt" onclick="document.getElementById('answer').textContent = 'Hello, ' + prompt('Your name?', 'nobody')">Prompt</button>
        <p id="answer" dusk="answer"></p>
        <button dusk="navigate" onclick="setTimeout(() => location.href = '/landing?from=script', 200)">Navigate</button>
        <button dusk="reload" onclick="setTimeout(() => location.reload(), 200)">Reload</button>
        <button dusk="log-error" onclick="console.error('Something broke')">Log an error</button>
        <button dusk="throw" onclick="setTimeout(() => { throw new Error('Uncaught trouble') })">Throw</button>
        <input dusk="search" name="search" onkeydown="if (event.key === 'Enter') document.getElementById('searched').textContent = 'Searched: ' + this.value">
        <p id="searched" dusk="searched"></p>
        <div dusk="hover-target" onmouseenter="document.getElementById('tooltip').hidden = false">Hover me</div>
        <p id="tooltip" dusk="tooltip" hidden>Tooltip</p>
        <div dusk="double" ondblclick="this.textContent = 'Double clicked'">Double click me</div>
        <div dusk="context" oncontextmenu="event.preventDefault(); this.textContent = 'Right clicked'">Right click me</div>
        <button dusk="later-enabled" disabled onclick="this.textContent = 'Enabled and clicked'">Wait for me</button>
        <p id="shortcut" dusk="shortcut"></p>
        <div dusk="track" style="position: relative; width: 300px; height: 20px; background: #eee">
          <div dusk="handle" style="position: absolute; left: 0; width: 20px; height: 20px; background: #333"></div>
        </div>
        <p dusk="position">0</p>
        <div dusk="card" draggable="true" style="width: 80px; height: 30px; background: #ccc">Card</div>
        <div dusk="column" style="width: 200px; height: 60px; border: 1px solid #000">Column</div>
        <div style="position: relative; display: inline-block">
          <button dusk="covered">Under a cover</button>
          <div style="position: absolute; inset: 0; background: #fff" id="cover"></div>
        </div>
        <script>
          window.ready = false;
          setTimeout(() => {
            window.ready = true;
            document.querySelector('[dusk=later-enabled]').disabled = false;
            document.dispatchEvent(new Event('app:ready'));
          }, 300);
          document.addEventListener('keydown', (event) => {
            if (event.key === 'k' && event.ctrlKey) document.getElementById('shortcut').textContent = 'Shortcut pressed';
          });
          const handle = document.querySelector('[dusk=handle]');
          let dragging = false, start = 0, origin = 0;
          handle.addEventListener('mousedown', (event) => { dragging = true; start = event.clientX; origin = handle.offsetLeft; });
          document.addEventListener('mousemove', (event) => { if (dragging) handle.style.left = (origin + event.clientX - start) + 'px'; });
          document.addEventListener('mouseup', () => { if (dragging) { dragging = false; document.querySelector('[dusk=position]').textContent = handle.offsetLeft; } });
          const card = document.querySelector('[dusk=card]');
          const column = document.querySelector('[dusk=column]');
          card.addEventListener('dragstart', (event) => event.dataTransfer.setData('text/plain', 'card'));
          column.addEventListener('dragover', (event) => event.preventDefault());
          column.addEventListener('drop', (event) => { event.preventDefault(); column.textContent = 'Dropped ' + event.dataTransfer.getData('text/plain'); });
          console.log('Scripts loaded');
        </script>"#,
    )
}

pub async fn redirect() -> Redirect {
    Redirect::to("/landing?from=redirect&tags[]=a&tags[]=b#top")
}

pub async fn landing(request: Request) -> Html {
    page(
        "Landing",
        &format!(
            "<h1 id=\"top\">Landing</h1><p dusk=\"query\">{}</p>",
            escape(request.uri().query().unwrap_or_default())
        ),
    )
}

pub async fn set_cookies() -> Response {
    page("Cookies", "<h1>Cookies are set</h1>").with_cookie(Cookie::new("flavor", "oatmeal"))
}

pub async fn theme(request: Request) -> Html {
    let theme = request.cookie("theme").unwrap_or_else(|| "none".to_owned());
    page(
        "Theme",
        &format!("<p dusk=\"theme\">Theme: {}</p>", escape(&theme)),
    )
}

pub async fn frame_page() -> Html {
    page(
        "Frames",
        r#"<h1>Outer page</h1>
        <iframe dusk="inner" src="/frame/inner" style="width: 400px; height: 200px; border: 4px solid #000; margin-left: 50px"></iframe>"#,
    )
}

pub async fn frame_inner() -> Html {
    page(
        "Inner",
        r#"<p dusk="message">Inside the frame</p>
        <button dusk="inner-button" onclick="this.textContent = 'Clicked inside'">Click inside</button>"#,
    )
}

pub async fn notes(request: Request) -> laravel::Result<Html> {
    let bodies: Vec<String> = db::query!("select body from notes order by id")
        .select_as()
        .await?;
    let items: String = bodies
        .iter()
        .map(|body| format!("<li>{}</li>", escape(body)))
        .collect();
    Ok(page(
        "Notes",
        &format!(
            r#"<h1>Notes</h1><ul dusk="notes">{items}</ul>
            <form method="POST" action="/notes">{}<input name="body"><button>Add note</button></form>"#,
            csrf(&request)?
        ),
    ))
}

#[laravel::input]
#[validate(anyone)]
pub struct NewNote {
    #[validate(required)]
    body: String,
}

pub async fn add_note(form: Valid<NewNote>) -> laravel::Result<Redirect> {
    let body = form.body.clone();
    db::query!("insert into notes (body) values ({body})")
        .insert()
        .await?;
    Ok(Redirect::to("/notes"))
}

pub async fn user_page(Params(id): Params<i64>) -> Html {
    page("User", &format!("<p dusk=\"user\">User {id}</p>"))
}

/// A database file that no other test of this run uses, so tests don't wait for each other.
fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    format!(
        "sqlite://{}/dusk-{}-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

/// Where the tests' screenshots, console logs and sources go.
pub fn output(kind: &str) -> String {
    format!("{}/dusk/{kind}", env!("CARGO_TARGET_TMPDIR"))
}

/// A page that changes its own address with `history.replaceState` or `pushState` while it
/// loads: when its document's content has loaded, when the page has loaded, right after that,
/// or when a request that the page sends at the start, or once its content has loaded, is
/// answered, as Livewire's `wire:init` does.
pub async fn changing_address(Params((when, kind)): Params<(String, String)>) -> Html {
    let change =
        format!("history.{kind}State({{ dusk: 1 }}, '', location.pathname + '?changed=1')");
    let fetch = format!(
        "fetch('/answer', {{ method: 'POST' }}).then((response) => response.text()).then(() => {change})"
    );
    let script = match when.as_str() {
        "dom-content-loaded" => {
            format!("document.addEventListener('DOMContentLoaded', () => {change});")
        }
        "load" => format!("window.addEventListener('load', () => {change});"),
        "after-load" => {
            format!("window.addEventListener('load', () => setTimeout(() => {change}, 0));")
        }
        "fetched-at-start" => format!("{fetch};"),
        "fetched-after-dom-content-loaded" => {
            format!("document.addEventListener('DOMContentLoaded', () => {fetch});")
        }
        _ => String::new(),
    };
    page(
        "Changing address",
        &format!("<h1>Address changed {when}</h1><script>{script}</script>"),
    )
}

/// What the pages that change their address wait for.
pub async fn answer() -> &'static str {
    "answered"
}

/// A page that keeps itself busy in bursts for ten seconds, as a page on a loaded machine is,
/// so that it moves a moment after Chrome asks it to, such as to a part of itself.
pub async fn busy() -> Html {
    page(
        "Busy",
        r#"<h1 id="top">Busy</h1><div style="height: 3000px"></div>
<p id="items">Items</p><div style="height: 3000px"></div><p id="more">More</p>
<script>
const until = performance.now() + 10000;
const timer = setInterval(() => {
    const end = performance.now() + 50;
    while (performance.now() < end) {}
    if (end > until) clearInterval(timer);
}, 0);
</script>"#,
    )
}

/// An answer without a page, which leaves the browser where it was.
pub async fn no_content() -> Response {
    laravel::axum::http::StatusCode::NO_CONTENT.into_response()
}

/// A file to save, which leaves the browser where it was.
pub async fn download() -> Response {
    let mut response = "name,email\n".into_response();
    response.headers_mut().insert(
        "content-disposition",
        laravel::axum::http::HeaderValue::from_static("attachment; filename=\"people.csv\""),
    );
    response
}

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(migrations())
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_env(
            "DUSK_PORT",
            std::env::var("DUSK_PORT").unwrap_or_else(|_| "8880-8889".to_owned()),
        )
        .with_env("DUSK_SCREENSHOTS_PATH", output("screenshots"))
        .with_env("DUSK_CONSOLE_PATH", output("console"))
        .with_env("DUSK_SOURCE_PATH", output("source"))
        .with_providers(|providers| {
            providers.add(DuskServiceProvider);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/", home);
                route.get("/login", login_page);
                route.post("/login", login);
                route.get("/dashboard", dashboard);
                route.post("/logout", logout);
                route.get("/form", form_page);
                route.post("/form", save_profile);
                route.get("/counter", counter);
                route.get("/scripts", scripts);
                route.get("/redirect", redirect);
                route.get("/landing", landing);
                route.get("/cookies", set_cookies);
                route.get("/theme", theme);
                route.get("/frame", frame_page);
                route.get("/frame/inner", frame_inner);
                route.get("/notes", notes);
                route.post("/notes", add_note);
                route.get("/users/{user}", user_page);
                route.get("/newsletter", crate::readme::newsletter);
                route.get("/changing-address/{when}/{kind}", changing_address);
                route.post("/answer", answer);
                route.get("/busy", busy);
                route.get("/no-content", no_content);
                route.get("/download", download);
                route.post("/newsletter", crate::readme::subscribe);
            });
        })
        .refresh_database()
}

pub fn create() -> Application {
    configure().create()
}
