//! `make:livewire`.

use std::path::PathBuf;

use laravel::Application;
use laravel::testing::prelude::*;
use laravel_livewire::LivewireServiceProvider;

/// An application in a directory of its own, with a crate root to declare modules in.
fn fresh(name: &str) -> (Application, PathBuf) {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("livewire-make-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("src")).unwrap();
    std::fs::write(base.join("src/lib.rs"), "pub mod models;\n").unwrap();
    let app = Application::configure()
        .for_testing(&base)
        .with_providers(|providers| {
            providers.add(LivewireServiceProvider::new());
        })
        .create();
    (app, base)
}

#[laravel::test]
async fn make_livewire_writes_a_component_its_view_and_its_test() {
    let (app, base) = fresh("component");

    app.command("make:livewire posts.create-post --test")
        .await
        .assert_successful()
        .assert_error_output_contains("Created src/livewire/posts/create_post.rs")
        .assert_error_output_contains("{{ livewire(\"posts.create-post\") }}");

    let source = std::fs::read_to_string(base.join("src/livewire/posts/create_post.rs")).unwrap();
    assert!(source.contains("#[derive(Default, Component)]\npub struct CreatePost {}"));
    assert!(source.contains("view(\"livewire.posts.create-post\", ())"));
    let view =
        std::fs::read_to_string(base.join("resources/views/livewire/posts/create-post.html"))
            .unwrap();
    assert!(view.starts_with("<div>"));
    let test = std::fs::read_to_string(base.join("tests/livewire_posts_create_post.rs")).unwrap();
    assert!(test.contains("use app::livewire::posts::create_post::CreatePost;"));

    // The modules are declared where rustfmt keeps them: `livewire` before `models`.
    assert_eq!(
        std::fs::read_to_string(base.join("src/lib.rs")).unwrap(),
        "pub mod livewire;\npub mod models;\n"
    );
    assert_eq!(
        std::fs::read_to_string(base.join("src/livewire/mod.rs")).unwrap(),
        "pub mod posts;\n"
    );
    assert_eq!(
        std::fs::read_to_string(base.join("src/livewire/posts/mod.rs")).unwrap(),
        "pub mod create_post;\n"
    );

    // A second component in the same directory joins the existing modules...
    app.command("make:livewire Posts/EditPost")
        .await
        .assert_successful();
    assert_eq!(
        std::fs::read_to_string(base.join("src/livewire/posts/mod.rs")).unwrap(),
        "pub mod create_post;\npub mod edit_post;\n"
    );
    assert_eq!(
        std::fs::read_to_string(base.join("src/livewire/mod.rs")).unwrap(),
        "pub mod posts;\n"
    );

    // ...and a component whose module sorts before the others is declared before them, so that
    // `cargo fmt --check` has nothing to say about what the command wrote.
    app.command("make:livewire counter")
        .await
        .assert_successful();
    app.command("make:livewire Posts/ArchivePost")
        .await
        .assert_successful();
    assert_eq!(
        std::fs::read_to_string(base.join("src/livewire/mod.rs")).unwrap(),
        "pub mod counter;\npub mod posts;\n"
    );
    assert_eq!(
        std::fs::read_to_string(base.join("src/livewire/posts/mod.rs")).unwrap(),
        "pub mod archive_post;\npub mod create_post;\npub mod edit_post;\n"
    );

    // Existing files stay unless --force says otherwise.
    app.command("make:livewire posts.create-post")
        .await
        .assert_failed();
    app.command("make:livewire posts.create-post --force")
        .await
        .assert_successful();

    app.command("make:livewire ../../etc/passwd")
        .await
        .assert_failed();
    app.command("make:livewire type").await.assert_failed();
    let _ = std::fs::remove_dir_all(&base);
}
