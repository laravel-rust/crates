//! Modules inside booted applications: what enabled and disabled modules register, their order,
//! their requirements and statuses, the `module:*` commands, the generators and the helpers.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use laravel::config::Section;
use laravel::console::{Console, clap};
use laravel::container::Registrar;
use laravel::db::{Transaction, seeder};
use laravel::event::{Event, listener};
use laravel::foundation::{ApplicationBuilder, ServiceProvider};
use laravel::testing::prelude::*;
use laravel::view::{View, data, view};
use laravel_app_modules::{MemoryActivator, Module, Modules, WithModules, lang, rollback};

laravel::db::migrations!(fn blog_migrations = "tests/fixtures/blog/migrations");
laravel::db::migrations!(fn shop_migrations = "tests/fixtures/shop/migrations");

/// A directory or database file that no other test of this run uses.
fn unique(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "app-modules-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ))
}

fn database_url() -> String {
    format!("sqlite://{}.sqlite?mode=rwc", unique("db").display())
}

// The Blog module's crate is this test crate, so its command, listener, seeder and config section
// below are discovered while Blog is enabled.

/// The Blog module's settings.
#[derive(Debug, Clone, laravel::config::Section)]
pub struct BlogConfig {
    /// The blog's title.
    #[env("BLOG_TITLE", default = "The Blog")]
    pub title: String,
}

/// Say hello from the blog.
#[laravel::console::command("blog:hello")]
pub async fn blog_hello(console: &mut Console) {
    console.line("Hello from the blog.");
}

/// A post was published.
#[derive(Debug, laravel::event::Event)]
pub struct PostPublished {
    /// Which test published it.
    pub id: String,
}

static PUBLISHED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Records each publication, while the Blog module is enabled.
#[listener]
pub async fn record_publication(event: Event<PostPublished>) -> laravel::Result<()> {
    PUBLISHED.lock().unwrap().push(event.id.clone());
    Ok(())
}

/// The Blog module's seeder.
#[seeder]
pub async fn blog() -> laravel::Result<()> {
    let title = "Seeded";
    laravel::db::query!("INSERT INTO posts (title) VALUES ({title})")
        .insert()
        .await?;
    Ok(())
}

/// Another seeder of the Blog module, which `module:seed Blog --class=extra` runs.
#[seeder]
pub async fn package_extra() -> laravel::Result<()> {
    let title = "Extra";
    laravel::db::query!("INSERT INTO posts (title) VALUES ({title})")
        .insert()
        .await?;
    Ok(())
}

async fn drop_posts(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema().drop("posts").await
}

async fn drop_comments(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema().drop("comments").await
}

/// `GET /blog`.
pub async fn blog_index(config: Section<BlogConfig>) -> View {
    view(
        "blog::index",
        data! { title => config.title.clone(), count => 3 },
    )
}

/// `GET /api/blog`.
pub async fn blog_api() -> String {
    lang::trans_with("blog::messages.welcome", [("name", "the API")])
}

/// `GET /blog/fr`, in French.
pub async fn blog_french() -> String {
    lang::set_locale("fr");
    lang::trans_with("blog::messages.welcome", [("name", "Blog")])
}

/// `GET /blog/texts/{locale}`: Laravel's own texts and the module's, in the language that Laravel
/// was told to use.
pub async fn blog_texts(Params(locale): Params<String>) -> View {
    laravel::lang::set_locale(locale);

    view("blog::texts", data! { name => "Ana", count => 3 })
}

/// `GET /shop`.
pub async fn shop_index() -> View {
    view("shop::index", data! {})
}

/// `GET /forum`.
pub async fn forum_index() -> &'static str {
    "The forum"
}

/// Show the shop's status.
#[derive(Debug, clap::Parser)]
#[command(name = "shop:status")]
pub struct ShopStatus {}

#[laravel::console::command]
impl ShopStatus {
    async fn handle(self, console: &mut Console) {
        console.line("The shop is open.");
    }
}

/// The Shop module's provider, which registers a command struct.
struct ShopProvider;

impl ServiceProvider for ShopProvider {
    fn register(&self, app: &mut Registrar) {
        app.commands().add::<ShopStatus>();
    }
}

/// Records the order modules' providers register in.
struct Recorder {
    name: &'static str,
    log: Arc<Mutex<Vec<&'static str>>>,
}

impl ServiceProvider for Recorder {
    fn register(&self, _app: &mut Registrar) {
        self.log.lock().unwrap().push(self.name);
    }
}

fn blog_module() -> Module {
    laravel_app_modules::module!("Blog")
        .description("Posts and comments")
        .prefix("/blog")
        .web(|route| {
            route.get("/", blog_index);
            route.get("/fr", blog_french);
            route.get("/texts/{locale}", blog_texts);
        })
        .api(|route| {
            route.get("/", blog_api);
        })
        .views(laravel::embed!("tests/fixtures/blog/views"))
        .translations(laravel::embed!("tests/fixtures/blog/lang"))
        .assets(laravel::embed!("tests/fixtures/blog/public"))
        .migrations(blog_migrations())
        .rollback(
            "2026_12_07_000001_create_posts_table",
            rollback!(drop_posts),
        )
        .rollback(
            "2026_12_07_000002_create_comments_table",
            rollback!(drop_comments),
        )
}

fn shop_module() -> Module {
    Module::new("Shop")
        .crate_name("shop_fixture")
        .priority(-10)
        .prefix("/shop")
        .web(|route| {
            route.get("/", shop_index);
        })
        .views("tests/fixtures/shop/views")
        .migrations(shop_migrations())
        .provider(ShopProvider)
}

fn forum_module() -> Module {
    Module::new("Forum")
        .priority(5)
        .requires(["Blog"])
        .web(|route| {
            route.get("/forum", forum_index);
        })
}

fn modules() -> Modules {
    Modules::new()
        .with(blog_module())
        .with(shop_module())
        .with(forum_module())
        .with(Module::new("Wiki"))
}

fn configure_with(modules: Modules) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_modules(modules)
}

fn configure(statuses: &[(&str, bool)]) -> ApplicationBuilder {
    configure_with(modules().activator(MemoryActivator::new(statuses.iter().copied())))
}

fn all_enabled() -> Application {
    configure(&[("Blog", true), ("Shop", true), ("Forum", true)]).create()
}

fn shop_disabled() -> Application {
    configure(&[("Blog", true), ("Shop", false), ("Forum", true)]).create()
}

fn blog_disabled() -> Application {
    configure(&[("Blog", false), ("Shop", true), ("Forum", false)]).create()
}

/// As `src/testing.rs` may do on top of `src/app.rs`: a second `with_modules` call, with other
/// statuses.
fn replaced() -> Application {
    configure(&[("Blog", true), ("Shop", true), ("Forum", true)])
        .with_modules(modules().activator(MemoryActivator::new([("Blog", true), ("Shop", false)])))
        .create()
}

#[laravel::test(app = all_enabled)]
async fn enabled_modules_serve_their_routes_views_translations_and_assets(app: Application) {
    app.get("/blog")
        .await
        .assert_ok()
        .assert_see("Welcome to The Blog")
        .assert_see("3 posts")
        .assert_see("href=\"/shop\"")
        .assert_see("/vendor/blog/css/blog.css?id=");

    app.get("/api/blog")
        .await
        .assert_ok()
        .assert_see("Welcome to the API");
    app.get("/blog/fr")
        .await
        .assert_ok()
        .assert_see("Bienvenue sur Blog");
    app.get("/vendor/blog/css/blog.css")
        .await
        .assert_ok()
        .assert_see("color: #222");
    app.get("/shop").await.assert_ok().assert_see("The shop");
    app.get("/forum").await.assert_ok().assert_see("The forum");
}

#[laravel::test(app = shop_disabled)]
async fn a_disabled_module_registers_nothing(app: Application) {
    app.get("/shop").await.assert_status(404);
    app.get("/blog")
        .await
        .assert_ok()
        .assert_dont_see("href=\"/shop\"");

    app.command("shop:status").await.assert_failed();
    app.command("migrate:status")
        .await
        .assert_successful()
        .assert_output_contains("2026_12_07_000001_create_posts_table")
        .assert_output_missing("create_products_table");

    app.scope(async || {
        assert!(laravel_app_modules::is_enabled("Blog"));
        assert!(!laravel_app_modules::is_enabled("Shop"));
    })
    .await;
}

#[laravel::test(app = blog_disabled)]
async fn a_disabled_module_s_discovered_items_are_gone(app: Application) {
    app.get("/blog").await.assert_status(404);
    app.get("/api/blog").await.assert_status(404);
    app.get("/vendor/blog/css/blog.css")
        .await
        .assert_status(404);
    app.command("blog:hello").await.assert_failed();
    app.command("db:seed blog").await.assert_failed();
    app.command("shop:status")
        .await
        .assert_successful()
        .assert_output_contains("The shop is open.");

    app.scope(async || {
        assert!(laravel::config().get::<BlogConfig>().is_none());

        PostPublished {
            id: "while-disabled".to_owned(),
        }
        .dispatch()
        .await
        .unwrap();
        assert!(
            !PUBLISHED
                .lock()
                .unwrap()
                .contains(&"while-disabled".to_owned())
        );
    })
    .await;
}

#[laravel::test(app = replaced)]
async fn a_later_with_modules_call_replaces_an_earlier_one(app: Application) {
    app.get("/blog")
        .await
        .assert_ok()
        .assert_see("Welcome to The Blog");
    app.get("/shop").await.assert_status(404);
    app.get("/forum").await.assert_status(404);
    app.command("shop:status").await.assert_failed();
    app.command("module:migrate Blog").await.assert_successful();
    app.command("module:seed Blog")
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Blog] seeded.");

    app.scope(async || {
        assert!(laravel_app_modules::is_enabled("Blog"));
        assert!(!laravel_app_modules::is_enabled("Shop"));
        assert!(!laravel_app_modules::is_enabled("Forum"));
    })
    .await;
}

#[laravel::test(app = all_enabled)]
async fn an_enabled_module_s_discovered_items_work(app: Application) {
    app.command("blog:hello")
        .await
        .assert_successful()
        .assert_output_contains("Hello from the blog.");

    app.scope(async || {
        assert_eq!(laravel::config().section::<BlogConfig>().title, "The Blog");

        PostPublished {
            id: "while-enabled".to_owned(),
        }
        .dispatch()
        .await
        .unwrap();
        assert!(
            PUBLISHED
                .lock()
                .unwrap()
                .contains(&"while-enabled".to_owned())
        );
    })
    .await;
}

#[laravel::test]
async fn modules_register_in_priority_order() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let recorded = |name, module: Module| {
        module.provider(Recorder {
            name,
            log: Arc::clone(&log),
        })
    };
    let modules = Modules::new()
        .with(recorded("Blog", blog_module()))
        .with(recorded("Shop", shop_module()))
        .with(recorded("Forum", forum_module()))
        .with(recorded("Wiki", Module::new("Wiki")))
        .activator(MemoryActivator::all_enabled());
    let app = configure_with(modules).create();

    assert_eq!(*log.lock().unwrap(), ["Shop", "Blog", "Wiki", "Forum"]);

    app.scope(async || {
        let names: Vec<String> = laravel_app_modules::enabled()
            .iter()
            .map(|module| module.name().to_owned())
            .collect();
        assert_eq!(names, ["Shop", "Blog", "Wiki", "Forum"]);
    })
    .await;
}

#[laravel::test]
async fn an_unmet_requirement_stops_the_application_at_boot() {
    let error = configure(&[("Blog", false), ("Forum", true)])
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();

    assert!(
        error.contains(
            "Module [Forum] requires [Blog], which is disabled. Enable it with `module:enable Blog`"
        ),
        "{error}"
    );
}

#[laravel::test]
async fn an_invalid_statuses_file_stops_the_application_at_boot() {
    let file = unique("statuses").with_extension("json");
    std::fs::write(&file, "{\"Blog\": tru").unwrap();

    let error = configure_with(modules())
        .with_env("MODULES_STATUSES_FILE", file.to_string_lossy())
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();

    assert!(error.contains("is not valid"), "{error}");
}

/// An application whose statuses are in a file of its own, with these contents.
fn with_statuses_file(contents: &str) -> (Application, PathBuf) {
    let file = unique("statuses").with_extension("json");
    std::fs::write(&file, contents).unwrap();
    let app = configure_with(modules())
        .with_env("MODULES_STATUSES_FILE", file.to_string_lossy())
        .create();
    (app, file)
}

#[laravel::test]
async fn statuses_are_kept_in_the_php_package_s_file_format() {
    let (app, file) =
        with_statuses_file("{\n    \"Blog\": true,\n    \"Shop\": true,\n    \"Forum\": true\n}");

    app.command("module:disable shop")
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Shop] disabled.")
        .assert_error_output_contains("Restart the application");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{\n    \"Blog\": true,\n    \"Shop\": false,\n    \"Forum\": true\n}"
    );

    app.command("module:enable Shop Wiki")
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Wiki] enabled.");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{\n    \"Blog\": true,\n    \"Shop\": true,\n    \"Forum\": true,\n    \"Wiki\": true\n}"
    );

    app.command("module:enable Blog")
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Blog] is enabled already.")
        .assert_error_output_missing("Restart the application");

    app.command("module:enable Nope Missing")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Modules [Nope, Missing] do not exist.");
}

#[laravel::test]
async fn statuses_that_would_break_a_requirement_are_refused() {
    let (app, file) = with_statuses_file("{\"Blog\": true, \"Forum\": true}");

    app.command("module:disable Blog")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Module [Forum] requires [Blog], so [Blog] wasn't disabled.");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{\"Blog\": true, \"Forum\": true}"
    );

    app.command("module:disable Blog Forum")
        .await
        .assert_successful();
    app.command("module:enable Forum")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Module [Forum] requires [Blog], which is disabled. Enable both with `module:enable Blog Forum`.");
    app.command("module:enable --all").await.assert_successful();

    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("\"Forum\": true")
    );
}

#[laravel::test(app = shop_disabled)]
async fn module_list_shows_statuses_priorities_and_paths(app: Application) {
    app.command("module:list")
        .await
        .assert_successful()
        .assert_output_contains("Shop")
        .assert_output_contains("Disabled")
        .assert_output_contains("-10")
        .assert_output_contains("Blog");

    let listed = app.command("module:list --only=disabled").await;
    listed
        .assert_successful()
        .assert_output_contains("Shop")
        .assert_output_contains("Wiki")
        .assert_output_missing("Blog");

    let json = app.command("module:list --json").await;
    json.assert_successful();
    let modules: serde_json::Value = serde_json::from_str(json.output().trim()).unwrap();
    let names: Vec<&str> = modules
        .as_array()
        .unwrap()
        .iter()
        .map(|module| module["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Shop", "Blog", "Wiki", "Forum"]);
    assert_eq!(modules[1]["description"], "Posts and comments");
    assert_eq!(modules[1]["enabled"], true);
    assert_eq!(modules[0]["enabled"], false);
    assert_eq!(modules[1]["path"], "");

    app.command("module:list --only=priority --direction=desc")
        .await
        .assert_successful()
        .assert_output_missing("Shop");
}

#[laravel::test(app = all_enabled)]
async fn module_migrate_runs_only_the_module_s_migrations(app: Application) {
    app.command("module:migrate Blog")
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Blog] migrated: 2 migrations.");

    app.scope(async || {
        let connection = laravel::db::default_connection().unwrap();
        assert!(connection.schema().has_table("posts").await.unwrap());
        assert!(connection.schema().has_table("comments").await.unwrap());
        assert!(!connection.schema().has_table("products").await.unwrap());
    })
    .await;

    app.command("module:migrate Blog")
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Blog] has nothing to migrate.");
    app.command("module:migrate-status Blog")
        .await
        .assert_successful()
        .assert_output_contains("2026_12_07_000002_create_comments_table")
        .assert_output_contains("ran");

    let status = app.command("module:migrate-status Blog Shop --json").await;
    status.assert_successful();
    let report: serde_json::Value = serde_json::from_str(status.output().trim()).unwrap();
    assert_eq!(report["migration_table"], true);
    assert_eq!(report["modules"][0]["migrations"][0]["ran"], true);
    assert_eq!(report["modules"][0]["migrations"][0]["batch"], 1);
    assert_eq!(report["modules"][1]["name"], "Shop");
    assert_eq!(report["modules"][1]["migrations"][0]["ran"], false);
}

#[laravel::test(app = all_enabled)]
async fn registered_rollbacks_undo_a_module_s_migrations(app: Application) {
    app.command("module:migrate Blog").await.assert_successful();
    app.command("module:migrate-rollback Blog")
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Blog] rolled back: 2 migrations.");

    app.scope(async || {
        let connection = laravel::db::default_connection().unwrap();
        assert!(!connection.schema().has_table("posts").await.unwrap());
        assert_eq!(laravel::db::table("migrations").count().await.unwrap(), 0);
    })
    .await;

    app.command("module:migrate-rollback Blog")
        .await
        .assert_successful()
        .assert_error_output_contains("Nothing to roll back in module [Blog].");

    app.command("module:migrate-refresh Blog --seed")
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Blog] seeded.");
    app.scope(async || {
        assert_eq!(laravel::db::table("posts").count().await.unwrap(), 1);
    })
    .await;

    app.command("module:migrate Shop").await.assert_successful();
    app.command("module:migrate-reset Shop")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains(
            "Module [Shop] has no rollback for `2026_12_07_000010_create_products_table`.",
        );
}

#[laravel::test(app = all_enabled)]
async fn module_seed_runs_the_module_s_seeders(app: Application) {
    app.command("module:migrate Blog").await.assert_successful();
    app.command("module:seed blog")
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Blog] seeded.");
    app.command("module:seed Blog --class=extra")
        .await
        .assert_successful();
    app.command("module:seed Shop")
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Shop] has no seeder named `shop`.");
    app.command("module:seed Blog --class=nope")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Module [Blog] has no seeder named `package_nope`.");

    app.scope(async || {
        let titles: Vec<String> = laravel::db::table("posts").pluck("title").await.unwrap();
        assert_eq!(titles, ["Seeded", "Extra"]);
    })
    .await;
}

#[laravel::test(app = shop_disabled)]
async fn database_commands_refuse_disabled_and_unknown_modules(app: Application) {
    app.command("module:migrate Shop")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Module [Shop] is disabled, so it registered nothing.");
    app.command("module:seed Nope")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Module [Nope] does not exist.");
    app.command("module:migrate")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("No module given. Pass a module name or --all.");
    app.command("module:migrate --all")
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Blog] migrated")
        .assert_error_output_missing("Module [Shop]");
}

#[laravel::test(app = all_enabled)]
async fn helpers_find_modules_their_paths_and_assets(app: Application) {
    app.scope(async || {
        let blog = laravel_app_modules::find("BLOG").unwrap();
        assert_eq!(blog.name(), "Blog");
        assert_eq!(blog.alias(), "blog");
        assert_eq!(blog.crate_name(), Some("package"));
        assert_eq!(blog.view("index"), "blog::index");
        assert!(
            blog.migrations()
                .contains(&"2026_12_07_000001_create_posts_table")
        );

        assert_eq!(
            laravel_app_modules::module_path("blog").unwrap(),
            Path::new(env!("CARGO_MANIFEST_DIR"))
        );
        assert!(laravel_app_modules::module_path("Shop").is_err());
        assert!(laravel_app_modules::module_path("Nope").is_err());

        let asset = laravel_app_modules::module_asset("Blog", "css/blog.css");
        assert!(
            asset.starts_with("http://localhost/vendor/blog/css/blog.css?id="),
            "{asset}"
        );

        assert_eq!(laravel_app_modules::all().len(), 4);
        let disabled: Vec<String> = laravel_app_modules::disabled()
            .iter()
            .map(|module| module.name().to_owned())
            .collect();
        assert_eq!(disabled, ["Wiki"]);
        assert!(laravel_app_modules::is_enabled("forum"));
        assert!(!laravel_app_modules::is_enabled("nope"));

        assert_eq!(lang::trans("blog::messages.welcome"), "Welcome to :name");
        assert_eq!(
            lang::trans_choice("blog::messages.posts", 0, []),
            "No posts yet"
        );
        assert_eq!(
            lang::trans_choice("blog::messages.posts", 1, []),
            "One post"
        );
        assert!(lang::has("blog::messages.posts"));
        assert!(!lang::has("shop::messages.posts"));
        assert_eq!(lang::locale(), "en");
    })
    .await;
}

/// An application with the Blog module, whose own `lang/es.json` translates texts the way
/// Laravel's translations are written: by their English wording, with plural forms by name.
fn translated() -> Application {
    let root = unique("translated");
    std::fs::create_dir_all(root.join("lang")).unwrap();
    std::fs::write(
        root.join("lang/es.json"),
        r#"{
    "Welcome back, :name!": "¡Hola de nuevo, :name!",
    ":count comments": { "one": ":count comentario", "other": ":count comentarios" },
    ":count comments by :Name": { "one": ":count comentario de :Name", "other": ":count comentarios de :Name" }
}"#,
    )
    .unwrap();

    Application::configure()
        .for_testing(&root)
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_modules(
            Modules::new()
                .with(blog_module())
                .activator(MemoryActivator::new([("Blog", true)])),
        )
        .create()
}

#[laravel::test(app = translated)]
async fn views_translate_laravel_s_texts_and_the_modules_in_laravel_s_locale(app: Application) {
    // Laravel's `__` and `trans_choice` do in a view what they do without the crate, and the
    // module's own keys fall back to English, which is all the Blog has besides French.
    app.get("/blog/texts/es")
        .await
        .assert_ok()
        .assert_see("<h1>¡Hola de nuevo, Ana!</h1>")
        .assert_see("<p>3 comentarios</p>")
        .assert_see("<p>1 comentario</p>")
        .assert_see("<p>1,204 comentarios de Ana</p>")
        .assert_see("<p>Welcome to Ana</p>")
        .assert_see("<p>3 posts</p>");

    // A text nobody translates is written as it is, and the module follows Laravel's locale.
    app.get("/blog/texts/fr")
        .await
        .assert_ok()
        .assert_see("<h1>Welcome back, Ana!</h1>")
        .assert_see("<p>3 comments</p>")
        .assert_see("<p>1 comment</p>")
        .assert_see("<p>1,204 comments by Ana</p>")
        .assert_see("<p>Bienvenue sur Ana</p>");

    app.get("/blog/texts/en")
        .await
        .assert_ok()
        .assert_see("<h1>Welcome back, Ana!</h1>")
        .assert_see("<p>Welcome to Ana</p>");
}

#[laravel::test(app = translated)]
async fn the_locale_is_laravel_s(app: Application) {
    app.scope(async || {
        assert_eq!(lang::locale(), "en");
        assert_eq!(
            lang::trans_with("Welcome back, :name!", [("name", "Ana")]),
            "Welcome back, Ana!"
        );
        assert!(!lang::has("Welcome back, :name!"));

        // Laravel's `set_locale` chooses the language of the modules' translations.
        laravel::lang::set_locale("fr");
        assert_eq!(lang::locale(), "fr");
        assert_eq!(
            lang::trans_with("blog::messages.welcome", [("name", "Ana")]),
            "Bienvenue sur Ana"
        );

        // The crate's `set_locale` chooses the language of Laravel's.
        lang::set_locale("es");
        assert_eq!(laravel::lang::locale(), "es");
        assert_eq!(
            laravel::lang::get!("Welcome back, :name!", name = "Ana"),
            "¡Hola de nuevo, Ana!"
        );

        // A text that no file of the modules translates comes from Laravel's translations, which
        // have nothing under a module's key.
        assert_eq!(
            lang::trans_with("Welcome back, :name!", [("name", "Ana")]),
            "¡Hola de nuevo, Ana!"
        );
        assert_eq!(lang::trans(":count comments"), ":count comentarios");
        assert!(lang::has("Welcome back, :name!"));
        assert!(!lang::has("Goodbye"));
        assert_eq!(
            lang::trans("blog::Welcome back, :name!"),
            "blog::Welcome back, :name!"
        );
        assert_eq!(lang::trans("blog::messages.welcome"), "Welcome to :name");
    })
    .await;
}

/// A new application's files, in a directory of its own, as `module:make` finds them.
fn new_application() -> PathBuf {
    let root = unique("app");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"example-app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\nname = \"app\"\n\n[dependencies]\nlaravel-rust = { version = \"0.2\", features = [\"database-sqlite\"] }\nlaravel-app-modules = \"0.1\"\nserde = \"1\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/lib.rs"),
        "//! The application.\n\npub mod app;\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/app.rs"),
        "pub fn configure() -> ApplicationBuilder {\n    Application::configure().with_modules(crate::modules::modules())\n}\n",
    )
    .unwrap();
    root
}

/// An application in `root`, with these modules compiled in.
fn application_in(root: &Path, modules: Modules) -> Application {
    Application::configure()
        .for_testing(root)
        .with_modules(modules)
        .create()
}

fn read(path: impl AsRef<Path>) -> String {
    std::fs::read_to_string(path.as_ref())
        .unwrap_or_else(|error| panic!("{}: {error}", path.as_ref().display()))
}

#[laravel::test]
async fn module_make_creates_a_crate_and_wires_it_into_the_application() {
    let root = new_application();
    let app = application_in(&root, Modules::new());

    app.command("module:make Blog")
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Blog] created successfully in modules/blog.");

    for file in [
        "Cargo.toml",
        "build.rs",
        "src/lib.rs",
        "src/config.rs",
        "src/provider.rs",
        "src/routes/mod.rs",
        "src/routes/web.rs",
        "src/routes/api.rs",
        "src/http/mod.rs",
        "src/http/handlers/mod.rs",
        "src/http/handlers/blog.rs",
        "database/migrations/.gitkeep",
        "database/seeders/mod.rs",
        "resources/views/index.html",
        "resources/views/layouts/master.html",
        "lang/en/messages.json",
        "public/css/blog.css",
        "tests/module.rs",
    ] {
        assert!(root.join("modules/blog").join(file).is_file(), "{file}");
    }

    let lib = read(root.join("modules/blog/src/lib.rs"));
    assert!(
        lib.contains("laravel_app_modules::module!(\"Blog\")"),
        "{lib}"
    );
    assert!(
        lib.contains(".provider(provider::BlogServiceProvider)"),
        "{lib}"
    );
    assert!(read(root.join("modules/blog/Cargo.toml")).contains("name = \"blog\""));
    assert!(
        read(root.join("modules/blog/src/config.rs"))
            .contains("#[env(\"BLOG_NAME\", default = \"Blog\")]")
    );

    let manifest = read(root.join("Cargo.toml"));
    assert!(
        manifest.contains("blog = { path = \"modules/blog\" }"),
        "{manifest}"
    );
    assert!(
        manifest.contains("[workspace]\nmembers = [\"modules/blog\"]"),
        "{manifest}"
    );
    assert!(
        manifest.contains("laravel-app-modules = \"0.1\""),
        "{manifest}"
    );
    assert!(read(root.join("src/modules.rs")).contains("laravel_app_modules::modules![blog]"));
    assert!(read(root.join("src/lib.rs")).contains("pub mod app;\npub mod modules;"));
    assert_eq!(
        read(root.join("modules_statuses.json")),
        "{\n    \"Blog\": true\n}"
    );

    app.command("module:make blog")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Module [Blog] already exists!");

    app.command("module:make BlogPost --api --disabled")
        .await
        .assert_successful();
    assert!(
        root.join("modules/blog-post/src/http/handlers/blog_post.rs")
            .is_file()
    );
    assert!(!root.join("modules/blog-post/resources").exists());
    assert!(read(root.join("modules/blog-post/src/lib.rs")).contains(".prefix(\"/blog-post\")"));
    assert!(read(root.join("src/modules.rs")).contains("modules![blog, blog_post]"));
    assert!(read(root.join("modules_statuses.json")).contains("\"BlogPost\": false"));

    app.command("module:make Notes --plain")
        .await
        .assert_successful();
    assert!(root.join("modules/notes/src/lib.rs").is_file());
    assert!(!root.join("modules/notes/build.rs").exists());

    app.command("module:make 9lives Serde App")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("The module name [9lives] is invalid.")
        .assert_error_output_contains("The module name [Serde] is taken")
        .assert_error_output_contains("The module name [App] is reserved");

    std::fs::write(root.join("modules/blog/src/config.rs"), "// changed").unwrap();
    app.command("module:make Blog --force")
        .await
        .assert_successful();
    assert!(read(root.join("modules/blog/src/config.rs")).contains("BlogConfig"));
    let manifest_after = read(root.join("Cargo.toml"));
    assert_eq!(
        manifest_after.matches("blog = { path").count(),
        1,
        "{manifest_after}"
    );
}

#[laravel::test]
async fn generators_write_files_inside_the_module() {
    let root = new_application();
    let app = application_in(&root, Modules::new());
    app.command("module:make Blog").await.assert_successful();
    let module = root.join("modules/blog");

    app.command("module:make-model Post Blog --all")
        .await
        .assert_successful()
        .assert_error_output_contains("Wrote modules/blog/src/models/post.rs");
    let model = read(module.join("src/models/post.rs"));
    assert!(model.contains("#[model]\npub struct Post {"), "{model}");
    assert!(
        model.contains("#[laravel::model::factory(Post)]\npub struct PostFactory;"),
        "{model}"
    );
    assert_eq!(
        read(module.join("src/models/mod.rs")),
        "//! The Blog module's models.\n\nmod post;\n\npub use post::Post;\npub use post::PostFactory;\n"
    );
    let migrations: Vec<String> = std::fs::read_dir(module.join("database/migrations"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with("_create_posts_table.rs"))
        .collect();
    assert_eq!(migrations.len(), 1);
    assert!(read(module.join("database/seeders/posts.rs")).contains("pub async fn blog_posts()"));
    let seeders = read(module.join("database/seeders/mod.rs"));
    assert!(
        seeders.contains("\nmod posts;\n") && seeders.contains("\npub use posts::blog_posts;\n"),
        "{seeders}"
    );
    assert!(read(module.join("src/http/handlers/posts.rs")).contains("pub async fn destroy("));
    assert!(
        read(module.join("src/http/handlers/mod.rs")).contains("pub mod blog;\npub mod posts;")
    );
    assert!(
        read(module.join("src/policies/post_policy.rs")).contains("#[policy]\nimpl PostPolicy {}")
    );
    assert!(
        read(module.join("src/http/requests/post_request.rs")).contains("pub struct PostRequest {")
    );
    assert!(
        read(module.join("src/http/resources/post_resource.rs"))
            .contains("pub struct PostResource {")
    );
    let lib = read(module.join("src/lib.rs"));
    assert!(
        lib.contains("pub mod models;") && lib.contains("pub mod policies;"),
        "{lib}"
    );

    app.command("module:make-model Post Blog")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("already exists.");

    for command in [
        "module:make-migration add_slug_to_posts_table Blog",
        "module:make-model Tag Blog",
        "module:make-factory Tag Blog",
        "module:make-seed tags Blog",
        "module:make-controller CommentController Blog --api",
        "module:make-request StoreComment Blog",
        "module:make-middleware EnsureBlogIsOpen Blog",
        "module:make-command SendDigest Blog",
        "module:make-job PublishPost Blog",
        "module:make-event PostPublished Blog --queueable",
        "module:make-listener NotifyAuthor Blog --event=PostPublished --queued",
        "module:make-mail WelcomeMessage Blog",
        "module:make-notification PostWasPublished Blog",
        "module:make-provider EventServiceProvider Blog",
        "module:make-resource CommentCollection Blog",
        "module:make-rule Slug Blog --implicit",
        "module:make-test PostTest Blog --feature",
        "module:make-test NamingTest Blog",
        "module:make-view posts.index Blog",
        "module:make-route admin Blog",
    ] {
        app.command(command).await.assert_successful();
    }

    let alter: Vec<String> = std::fs::read_dir(module.join("database/migrations"))
        .unwrap()
        .map(|entry| read(entry.unwrap().path()))
        .filter(|text| text.contains("alter(\"posts\""))
        .collect();
    assert_eq!(alter.len(), 1);
    assert!(read(module.join("src/models/tag.rs")).contains("pub struct TagFactory;"));
    assert!(read(module.join("database/seeders/tags.rs")).contains("pub async fn blog_tags()"));
    assert!(read(module.join("src/http/handlers/comment.rs")).contains("Json<Vec<Item>>"));
    assert!(
        read(module.join("src/http/middleware/ensure_blog_is_open.rs"))
            .contains("impl Middleware for EnsureBlogIsOpen {")
    );
    assert!(
        read(module.join("src/http/middleware/mod.rs"))
            .contains("pub use ensure_blog_is_open::EnsureBlogIsOpen;")
    );
    assert!(
        read(module.join("src/console/send_digest.rs"))
            .contains("#[command(\"blog:send-digest\")]")
    );
    assert!(read(module.join("src/lib.rs")).contains("\nmod console;"));
    assert!(read(module.join("src/jobs/publish_post.rs")).contains("#[derive(Queueable)]"));
    assert!(
        read(module.join("src/events/post_published.rs")).contains("#[derive(Event, Queueable)]")
    );
    let listener = read(module.join("src/listeners/notify_author.rs"));
    assert!(
        listener.contains("use crate::events::PostPublished;"),
        "{listener}"
    );
    assert!(listener.contains("#[listener(queued)]"), "{listener}");
    assert!(
        read(module.join("src/mail/welcome_message.rs"))
            .contains("view = \"blog::mail.welcome-message\"")
    );
    assert!(
        module
            .join("resources/views/mail/welcome-message.html")
            .is_file()
    );
    assert!(
        read(module.join("src/notifications/post_was_published.rs"))
            .contains("impl<N: ReceivesMail> ToMail<N>")
    );
    assert!(
        read(module.join("src/providers/event_service_provider.rs"))
            .contains("impl ServiceProvider for EventServiceProvider")
    );
    assert!(
        read(module.join("src/http/resources/comment_collection.rs")).contains("pub data: Vec<T>")
    );
    assert!(read(module.join("src/rules/slug.rs")).contains("fn implicit(&self) -> bool"));
    assert!(read(module.join("tests/post_test.rs")).contains("modules![blog];"));
    assert!(read(module.join("tests/naming_test.rs")).contains("blog::module().name()"));
    assert!(
        read(module.join("resources/views/posts/index.html"))
            .contains("{% extends \"blog::layouts.master\" %}")
    );
    assert!(read(module.join("src/routes/mod.rs")).contains("pub mod admin;"));

    app.command("module:make-listener Nothing Blog")
        .await
        .assert_failed();
    app.command("module:make-model ../Escape Blog")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("is invalid");
    app.command("module:make-model Post Nope")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Module [Nope] does not exist.");
}

#[laravel::test]
async fn generators_use_the_module_chosen_with_module_use() {
    let root = new_application();
    let app = application_in(&root, Modules::new());
    app.command("module:make Blog").await.assert_successful();

    app.command("module:make-event Published")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("No module given, and no module is set with module:use.");

    app.command("module:use blog")
        .await
        .assert_successful()
        .assert_error_output_contains("Generators use the Blog module now.");
    assert_eq!(read(root.join("storage/app/modules/modules.used")), "Blog");
    app.command("module:make-event Published")
        .await
        .assert_successful();
    assert!(root.join("modules/blog/src/events/published.rs").is_file());

    app.command("module:unuse")
        .await
        .assert_successful()
        .assert_error_output_contains("Generators no longer use the Blog module.");
    app.command("module:make-event Drafted")
        .await
        .assert_exit_code(1);
    app.command("module:use Nope")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("Module [Nope] does not exist.");
}

#[laravel::test]
async fn module_delete_removes_the_module_and_its_wiring() {
    let root = new_application();
    let maker = application_in(&root, Modules::new());
    maker
        .command("module:make Blog Shop")
        .await
        .assert_successful();

    // The application, rebuilt with both modules compiled in.
    let compiled = |name: &str, crate_name: &str| {
        Module::new(name)
            .crate_name(crate_name)
            .path(root.join("modules").join(crate_name))
    };
    let app = application_in(
        &root,
        Modules::new()
            .with(compiled("Blog", "blog"))
            .with(compiled("Shop", "shop")),
    );

    let requiring = application_in(
        &root,
        Modules::new()
            .with(compiled("Blog", "blog").requires(["Shop"]))
            .with(compiled("Shop", "shop")),
    );
    requiring
        .command("module:delete Shop --force")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains(
            "Module [Blog] requires [Shop], so [Shop] wasn't deleted. Delete both with `module:delete Blog Shop`",
        );
    assert!(root.join("modules/shop").exists());

    app.command("module:delete Blog")
        .expects_confirmation(
            "Delete the Blog module and every file in its directory?",
            false,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Blog] was kept.")
        .assert_error_output_missing("Build the application again");
    assert!(root.join("modules/blog").exists());

    app.command("module:delete Blog --force")
        .await
        .assert_successful()
        .assert_error_output_contains("Module [Blog] deleted.");

    assert!(!root.join("modules/blog").exists());
    assert!(root.join("modules/shop").exists());
    let manifest = read(root.join("Cargo.toml"));
    assert!(!manifest.contains("blog"), "{manifest}");
    assert!(
        manifest.contains("members = [\"modules/shop\"]"),
        "{manifest}"
    );
    assert!(read(root.join("src/modules.rs")).contains("modules![shop]"));
    assert_eq!(
        read(root.join("modules_statuses.json")),
        "{\n    \"Shop\": true\n}"
    );

    // The running binary still has Blog until the application is built again, but its directory
    // is gone, so the module can be made again.
    app.command("module:make Blog --plain")
        .await
        .assert_successful();
    assert!(root.join("modules/blog/Cargo.toml").is_file());

    let outside = application_in(
        &root,
        Modules::new().with(
            Module::new("Vendor")
                .crate_name("vendor")
                .path(env!("CARGO_MANIFEST_DIR")),
        ),
    );
    outside
        .command("module:delete Vendor --force")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("isn't in the modules directory");
    assert!(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("Cargo.toml")
            .is_file()
    );
}

#[laravel::test]
async fn published_stubs_replace_the_generators_own() {
    let root = new_application();
    let app = application_in(&root, Modules::new());
    app.command("module:make Blog").await.assert_successful();

    app.command("module:publish-stubs")
        .await
        .assert_successful()
        .assert_error_output_contains("Copied 47 stubs to stubs/modules.");
    assert!(root.join("stubs/modules/model.stub").is_file());
    assert!(root.join("stubs/modules/module/lib.stub").is_file());

    std::fs::write(
        root.join("stubs/modules/event.stub"),
        "//! $NAME$ of $MODULE$, by $AUTHOR$.\npub struct $NAME$;\n",
    )
    .unwrap();
    app.command("module:make-event Archived Blog")
        .await
        .assert_successful()
        .assert_error_output_contains(
            "The stub event.stub has the placeholder $AUTHOR$, which nothing replaces.",
        );
    assert_eq!(
        read(root.join("modules/blog/src/events/archived.rs")),
        "//! Archived of Blog, by $AUTHOR$.\npub struct Archived;\n"
    );

    app.command("module:publish-stubs")
        .await
        .assert_successful()
        .assert_error_output_contains("Kept 47 stubs");
}
