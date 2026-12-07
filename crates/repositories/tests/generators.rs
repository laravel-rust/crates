//! The `make:*` commands, run against an application directory of their own.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel_repositories::RepositoryServiceProvider;

/// A new application directory with an empty `src/lib.rs`.
fn directory() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "repositories-generators-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/lib.rs"), "pub mod models;\n").unwrap();
    fs::create_dir_all(root.join("src/models")).unwrap();
    fs::write(
        root.join("src/models/mod.rs"),
        "mod user;\npub use user::User;\n",
    )
    .unwrap();
    root
}

fn configure(root: &Path) -> ApplicationBuilder {
    Application::configure()
        .for_testing(root.to_str().unwrap())
        .with_providers(|providers| {
            providers.add(RepositoryServiceProvider);
        })
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn migration(root: &Path) -> String {
    let directory = root.join("database/migrations");
    let entry = fs::read_dir(&directory)
        .unwrap()
        .filter_map(Result::ok)
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .ends_with("_create_posts_table.rs")
        })
        .expect("a migration creates posts");
    fs::read_to_string(entry.path()).unwrap()
}

#[laravel::test]
async fn make_entity_writes_every_file_and_declares_its_modules() -> laravel::Result<()> {
    let root = directory();
    let app = configure(&root).create();
    app.boot().await?;

    app.command(
        "make:entity Post --fillable=title:string,body:text:nullable,votes:integer:default(0),slug:string:unique \
         --rules=title=>required|min:3,slug=>required|unique,body=>nullable|max:2000 \
         --presenter --validator --controller",
    )
    .await
    .assert_successful()
    .assert_error_output_contains("Entity created successfully.");

    let model = read(&root, "src/models/post.rs");
    assert!(model.contains("#[model]"), "{model}");
    assert!(model.contains("pub body: Option<String>,"), "{model}");
    assert!(
        model.contains("    #[default]\n    pub votes: i64,"),
        "{model}"
    );
    assert!(model.contains("pub created_at: Timestamp,"), "{model}");
    let models = read(&root, "src/models/mod.rs");
    assert!(
        models.contains("mod user;\nmod post;\npub use user::User;\npub use post::Post;\n"),
        "{models}"
    );

    let migration = migration(&root);
    assert!(
        migration.contains(r#".create("posts", |table| {"#),
        "{migration}"
    );
    assert!(
        migration.contains(r#"table.text("body").nullable();"#),
        "{migration}"
    );
    assert!(
        migration.contains(r#"table.integer("votes").default(0);"#),
        "{migration}"
    );
    assert!(
        migration.contains(r#"table.string("slug").unique();"#),
        "{migration}"
    );

    let repository = read(&root, "src/repositories/post_repository.rs");
    assert!(
        repository.contains(
            "pub trait PostRepository: Deref<Target = Repository<Post>> + Send + Sync {}"
        ),
        "{repository}"
    );
    let eloquent = read(&root, "src/repositories/post_repository_eloquent.rs");
    assert!(
        eloquent.contains(r#".searchable("id", Post::id, Operator::Equals)"#),
        "{eloquent}"
    );
    assert!(
        eloquent.contains(r#".searchable("title", Post::title, Operator::Like)"#),
        "{eloquent}"
    );
    assert!(
        eloquent.contains(r#".searchable("votes", Post::votes, Operator::Equals)"#),
        "{eloquent}"
    );
    assert!(eloquent.contains(".validator(PostValidator)"), "{eloquent}");
    assert!(
        eloquent.contains(".push_criteria(RequestCriteria::new())"),
        "{eloquent}"
    );
    assert!(
        eloquent.contains("use crate::validators::PostValidator;"),
        "{eloquent}"
    );
    assert!(eloquent.contains(".presenter(PostPresenter)"), "{eloquent}");
    assert!(
        eloquent.contains("use crate::presenters::PostPresenter;"),
        "{eloquent}"
    );

    let bindings = read(&root, "src/repositories/bindings.rs");
    assert!(
        bindings.contains(
            "#[laravel::container::singleton(as = dyn crate::repositories::PostRepository)]"
        ),
        "{bindings}"
    );
    assert!(bindings.contains(
        "async fn post_repository() -> laravel::Result<crate::repositories::PostRepositoryEloquent>"
    ));

    let repositories = read(&root, "src/repositories/mod.rs");
    for line in [
        "mod post_repository;",
        "pub use post_repository::PostRepository;",
        "mod post_repository_eloquent;",
        "pub use post_repository_eloquent::PostRepositoryEloquent;",
        "mod bindings;",
    ] {
        assert!(repositories.contains(line), "{line}: {repositories}");
    }

    let validator = read(&root, "src/validators/post_validator.rs");
    assert!(
        validator.contains(r#".field("title", [Rule::required(), Rule::min_length(3)])"#),
        "{validator}"
    );
    assert!(
        validator.contains(r#".field("slug", (Rule::required(), Rule::unique(Post::slug)))"#),
        "{validator}"
    );
    assert!(
        validator.contains("Rule::unique(Post::slug).ignore(*id)"),
        "{validator}"
    );
    assert!(validator.contains(r#".nullable("body")"#), "{validator}");
    assert!(validator.contains("Action::Update(id) =>"), "{validator}");
    assert!(
        validator.contains("use laravel::validation::{DatabaseRules, Rule, Rules};"),
        "{validator}"
    );

    let transformer = read(&root, "src/transformers/post_transformer.rs");
    assert!(
        transformer.contains(r#""title": post.title,"#),
        "{transformer}"
    );
    let presenter = read(&root, "src/presenters/post_presenter.rs");
    assert!(
        presenter.contains("impl FractalPresenter<Post> for PostPresenter"),
        "{presenter}"
    );
    assert!(
        presenter.contains("use crate::transformers::PostTransformer;"),
        "{presenter}"
    );

    let handlers = read(&root, "src/http/handlers/posts.rs");
    assert!(
        handlers.contains("pub struct PostCreateRequest {"),
        "{handlers}"
    );
    // A create may leave out a column with a default; an update sends every column...
    assert!(
        handlers.contains("serialize_with = \"laravel_repositories::sometimes::serialize\")]\n    pub votes: Sometimes<i64>,"),
        "{handlers}"
    );
    assert!(
        handlers.contains("    #[validate(required)]\n    pub votes: i64,"),
        "{handlers}"
    );
    assert!(
        handlers.contains("use laravel::validation::Sometimes;"),
        "{handlers}"
    );
    assert!(
        handlers.contains("    #[validate(required)]\n    pub title: String,"),
        "{handlers}"
    );
    assert!(
        handlers.contains("    pub body: Option<String>,"),
        "{handlers}"
    );
    assert!(handlers.contains("pub async fn destroy("), "{handlers}");
    assert!(read(&root, "src/http/handlers/mod.rs").contains("pub mod posts;"));
    assert!(read(&root, "src/http/mod.rs").contains("pub mod handlers;"));

    let lib = read(&root, "src/lib.rs");
    for module in [
        "models",
        "repositories",
        "validators",
        "transformers",
        "presenters",
        "http",
    ] {
        assert!(
            lib.contains(&format!("pub mod {module};")),
            "{module}: {lib}"
        );
    }

    // Running it again doesn't overwrite anything without --force...
    app.command("make:entity Post --presenter --validator --controller")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("already exists; pass --force to overwrite it");
    assert!(read(&root, "src/models/post.rs").contains("pub body: Option<String>,"));

    // ...and with it, the modules are declared once.
    app.command("make:entity Post --fillable=title:string --presenter=no --validator=no --controller=no --force")
        .await
        .assert_successful();
    let repositories = read(&root, "src/repositories/mod.rs");
    assert_eq!(
        repositories.matches("mod post_repository;").count(),
        1,
        "{repositories}"
    );
    assert_eq!(
        read(&root, "src/lib.rs")
            .matches("pub mod repositories;")
            .count(),
        1
    );
    let eloquent = read(&root, "src/repositories/post_repository_eloquent.rs");
    assert!(!eloquent.contains(".validator("), "{eloquent}");
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[laravel::test]
async fn the_other_generators_write_their_file() -> laravel::Result<()> {
    let root = directory();
    let app = configure(&root).create();
    app.boot().await?;

    app.command("make:criteria Published")
        .await
        .assert_successful();
    let criteria = read(&root, "src/criteria/published_criteria.rs");
    assert!(
        criteria.contains("impl<M: Model> Criterion<M> for PublishedCriteria"),
        "{criteria}"
    );
    app.command("make:criteria OwnedByCriteria")
        .await
        .assert_successful();
    assert!(root.join("src/criteria/owned_by_criteria.rs").exists());

    app.command("make:validator Comment")
        .await
        .assert_successful();
    let validator = read(&root, "src/validators/comment_validator.rs");
    assert!(
        validator.contains("Action::Create => Rules::new(),"),
        "{validator}"
    );
    assert!(
        validator.contains("use laravel::validation::Rules;"),
        "{validator}"
    );
    assert!(
        validator.contains("Action::Update(_) => Rules::new(),"),
        "{validator}"
    );

    app.command("make:presenter Comment")
        .await
        .assert_successful();
    let transformer = read(&root, "src/transformers/comment_transformer.rs");
    assert!(
        transformer.contains("serde_json::to_value(comment).unwrap_or_default()"),
        "{transformer}"
    );
    assert!(root.join("src/presenters/comment_presenter.rs").exists());

    app.command("make:repository Blog/Tag --skip-migration")
        .await
        .assert_successful();
    assert!(read(&root, "src/models/blog/tag.rs").contains("pub struct Tag {"));
    assert!(read(&root, "src/models/mod.rs").contains("pub mod blog;"));
    let eloquent = read(&root, "src/repositories/blog/tag_repository_eloquent.rs");
    assert!(
        eloquent.contains("use crate::models::blog::Tag;"),
        "{eloquent}"
    );
    assert!(
        eloquent.contains("use crate::repositories::blog::TagRepository;"),
        "{eloquent}"
    );
    assert!(!root.join("database/migrations").exists());

    app.command("make:bindings Blog/Tag")
        .await
        .assert_successful();
    let bindings = read(&root, "src/repositories/bindings.rs");
    assert!(
        bindings.contains("async fn blog_tag_repository()"),
        "{bindings}"
    );
    assert!(
        bindings.contains("dyn crate::repositories::blog::TagRepository"),
        "{bindings}"
    );
    app.command("make:bindings Blog/Tag")
        .await
        .assert_exit_code(1);

    app.command("make:rest-controller Tag")
        .await
        .assert_successful();
    let handlers = read(&root, "src/http/handlers/tags.rs");
    assert!(
        handlers.contains("pub struct TagCreateRequest {\n    // The fields a request may write, such as `pub title: String,`.\n}"),
        "{handlers}"
    );
    assert!(!handlers.contains("Sometimes"), "{handlers}");

    // Names and columns that can't be Rust are refused...
    app.command("make:repository ../Escape")
        .await
        .assert_exit_code(1);
    app.command(
        "make:entity Post --fillable=type:string --presenter=no --validator=no --controller=no",
    )
    .await
    .assert_exit_code(1)
    .assert_error_output_contains("can't name a field");
    assert!(!root.join("src/models/post.rs").exists());

    // A command that fails part of the way puts back what it wrote before the error...
    let migrations = root.join("database/migrations");
    fs::create_dir_all(&migrations).unwrap();
    fs::write(
        migrations.join("2026_01_01_000000_create_notes_table.rs"),
        "// mine\n",
    )
    .unwrap();
    let models = read(&root, "src/models/mod.rs");
    app.command("make:entity Note --fillable=body:text --presenter --validator --controller")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("_create_notes_table.rs` already exists")
        .assert_error_output_contains("put back as they were");
    for path in [
        "src/transformers/note_transformer.rs",
        "src/presenters/note_presenter.rs",
        "src/validators/note_validator.rs",
        "src/http/handlers/notes.rs",
    ] {
        assert!(!root.join(path).exists(), "{path}");
    }
    assert!(!read(&root, "src/validators/mod.rs").contains("note_validator"));
    assert!(!read(&root, "src/presenters/mod.rs").contains("note_presenter"));
    assert!(!read(&root, "src/http/handlers/mod.rs").contains("notes"));
    assert_eq!(read(&root, "src/models/mod.rs"), models);
    assert_eq!(
        read(
            &root,
            "database/migrations/2026_01_01_000000_create_notes_table.rs"
        ),
        "// mine\n"
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[laravel::test]
async fn stubs_can_be_published_and_customised() -> laravel::Result<()> {
    let root = directory();
    let app = configure(&root).create();
    app.boot().await?;
    app.command("repository:stubs").await.assert_successful();
    assert!(root.join("stubs/repositories/criteria.stub").exists());
    assert_eq!(
        fs::read_dir(root.join("stubs/repositories"))
            .unwrap()
            .count(),
        11
    );

    fs::write(
        root.join("stubs/repositories/criteria.stub"),
        "// A custom stub for $CLASS$.\npub struct $CLASS$;\n",
    )
    .unwrap();
    let app = configure(&root)
        .with_env("REPOSITORY_GENERATOR_STUBS_PATH", "stubs/repositories")
        .create();
    app.boot().await?;
    app.command("make:criteria Active")
        .await
        .assert_successful();
    assert_eq!(
        read(&root, "src/criteria/active_criteria.rs"),
        "// A custom stub for ActiveCriteria.\npub struct ActiveCriteria;\n"
    );

    // A base path outside src is refused...
    let app = configure(&root)
        .with_env("REPOSITORY_GENERATOR_BASE_PATH", "../elsewhere")
        .create();
    app.boot().await?;
    app.command("make:criteria Nope").await.assert_failed();
    let _ = fs::remove_dir_all(&root);
    Ok(())
}
