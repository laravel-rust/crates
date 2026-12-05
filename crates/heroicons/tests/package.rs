//! Heroicons rendered inside a booted application.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::foundation::ApplicationBuilder;
use laravel::prelude::*;
use laravel_heroicons::{HeroiconsServiceProvider, IconSet, IconsConfig, svg};

/// An empty application folder for one test, with a place for views.
fn base(test: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("resources/views")).unwrap();

    base
}

fn configure(base: &Path) -> ApplicationBuilder {
    Application::configure()
        .for_testing(base.to_str().unwrap())
        .with_providers(|providers| {
            providers.add(HeroiconsServiceProvider);
        })
}

fn render(base: &Path, template: &str) -> String {
    static VIEWS: AtomicUsize = AtomicUsize::new(0);

    let name = format!("inline-{}", VIEWS.fetch_add(1, Ordering::Relaxed));
    std::fs::write(
        base.join("resources/views").join(format!("{name}.html")),
        template,
    )
    .unwrap();

    view(name, ())
        .render()
        .expect("the template renders")
        .into_string()
}

/// The name of every icon file in the package, without `.svg`.
fn files() -> Vec<String> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/svg");
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .map(|name| {
            name.strip_suffix(".svg")
                .expect("only SVG files")
                .to_owned()
        })
        .collect();
    names.sort();

    names
}

#[laravel::test]
async fn every_icon_renders() {
    let base = base("every-icon");
    let app = configure(&base).create();
    app.boot().await.expect("the set is valid");

    let names = files();
    assert_eq!(names.len(), 1_288);

    app.scope(async || {
        for name in &names {
            let html = svg(&format!("heroicon-{name}"))
                .unwrap_or_else(|error| panic!("{name}: {error}"))
                .class("size-6")
                .to_html();

            let view_box = match &name[..2] {
                "o-" | "s-" => r#"viewBox="0 0 24 24""#,
                "m-" => r#"viewBox="0 0 20 20""#,
                "c-" => r#"viewBox="0 0 16 16""#,
                other => panic!("{name} has the unknown style `{other}`"),
            };

            assert!(
                html.starts_with(r#"<svg xmlns="http://www.w3.org/2000/svg""#),
                "{name}: {html}"
            );
            assert!(html.contains(view_box), "{name}: {html}");
            assert!(html.contains(r#" class="size-6">"#), "{name}: {html}");
            assert!(html.ends_with("</svg>"), "{name}: {html}");
        }
    })
    .await;
}

#[laravel::test]
async fn the_four_styles_have_their_own_letters() {
    let base = base("styles");
    let app = configure(&base).create();

    app.scope(async || {
        assert_eq!(
            render(&base, r#"{{ svg("heroicon-o-arrow-left", "w-6 h-6 text-gray-500") }}"#),
            r#"<svg xmlns="http://www.w3.org/2000/svg" fill="none" viewBox="0 0 24 24" stroke-width="1.5" stroke="currentColor" aria-hidden="true" data-slot="icon" class="w-6 h-6 text-gray-500">
  <path stroke-linecap="round" stroke-linejoin="round" d="M10.5 19.5 3 12m0 0 7.5-7.5M3 12h18"/>
</svg>"#
        );

        let solid = render(&base, r#"{{ svg("heroicon-s-arrow-left") }}"#);
        assert!(solid.contains(r#"viewBox="0 0 24 24" fill="currentColor""#), "{solid}");

        let mini = render(&base, r#"{{ svg("heroicon-m-arrow-left") }}"#);
        assert!(mini.contains(r#"viewBox="0 0 20 20" fill="currentColor""#), "{mini}");

        let micro = render(&base, r#"{{ svg("heroicon-c-arrow-left") }}"#);
        assert!(micro.contains(r#"viewBox="0 0 16 16" fill="currentColor""#), "{micro}");

        // As the PHP package's directive takes them: classes, then attributes.
        let styled = render(
            &base,
            r#"{{ svg("heroicon-o-arrow-left", "w-6 h-6", {"style": "color: #555"}) }}"#,
        );
        assert!(styled.contains(r#" class="w-6 h-6" style="color: #555">"#), "{styled}");

        // An icon that is announced to screen readers instead of hidden from them.
        let labelled = render(
            &base,
            r#"{{ svg("heroicon-o-arrow-left", aria_hidden=false, aria_label="Back", role="img") }}"#,
        );
        assert!(!labelled.contains("aria-hidden"), "{labelled}");
        assert!(labelled.contains(r#"aria-label="Back""#) && labelled.contains(r#"role="img""#), "{labelled}");
    })
    .await;
}

#[laravel::test]
async fn a_missing_icon_is_an_error_unless_there_is_a_fallback() {
    let base = base("missing");
    let app = configure(&base).create();

    app.scope(async || {
        assert_eq!(
            svg("heroicon-o-unicorn").unwrap_err().to_string(),
            "The icon `heroicon-o-unicorn` isn't in the `heroicons` icon set."
        );
        // Micro has no small arrows, which the larger styles kept from Heroicons 1.
        assert!(svg("heroicon-m-arrow-small-left").is_ok());
        assert!(svg("heroicon-c-arrow-small-left").is_err());
    })
    .await;

    let app = configure(&base)
        .with_config(|config, _| {
            config
                .section_mut::<IconsConfig>()
                .add(laravel_heroicons::set().fallback("o-question-mark-circle"));
        })
        .create();

    app.scope(async || {
        assert_eq!(
            svg("heroicon-o-unicorn").unwrap().name(),
            "heroicon-o-question-mark-circle"
        );
    })
    .await;
}

#[laravel::test]
async fn the_set_can_be_given_defaults_and_another_prefix() {
    let base = base("customized");
    let app = configure(&base)
        .with_config(|config, _| {
            config.section_mut::<IconsConfig>().add(
                laravel_heroicons::set()
                    .prefix("hero")
                    .class("size-6")
                    .attribute("focusable", "false"),
            );
        })
        .create();
    app.boot().await.expect("still one set with one prefix");

    app.scope(async || {
        let html = render(&base, r#"{{ svg("hero-s-check", "text-green-600") }}"#);

        assert!(
            html.starts_with(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" data-slot="icon" class="size-6 text-green-600" focusable="false">"#
            ),
            "{html}"
        );
        assert!(svg("heroicon-s-check").is_err());
        assert_eq!(laravel::config().section::<IconsConfig>().sets().len(), 1);
    })
    .await;
}

#[laravel::test]
async fn heroicons_sit_next_to_an_applications_own_icons() {
    let base = base("alongside");
    std::fs::create_dir_all(base.join("resources/svg")).unwrap();
    std::fs::write(
        base.join("resources/svg/logo.svg"),
        r#"<svg viewBox="0 0 10 10" data-icon="logo"><path d="M0 0h10v10H0z"/></svg>"#,
    )
    .unwrap();
    std::fs::create_dir_all(base.join("resources/brands")).unwrap();
    std::fs::write(
        base.join("resources/brands/github.svg"),
        r#"<svg viewBox="0 0 16 16" data-icon="github"><path d="M0 0h16v16H0z"/></svg>"#,
    )
    .unwrap();

    // Both providers, in the order that would go wrong if either replaced the other's sets.
    let app = Application::configure()
        .for_testing(base.to_str().unwrap())
        .with_providers(|providers| {
            providers.add(HeroiconsServiceProvider);
            providers.add(laravel_icons::IconsServiceProvider);
        })
        .with_config(|config, _| {
            config.section_mut::<IconsConfig>().add(IconSet::directory(
                "brands",
                "brand",
                "resources/brands",
            ));
        })
        .create();
    app.boot().await.expect("three sets, three prefixes");

    app.scope(async || {
        let html = render(
            &base,
            r#"{{ svg("icon-logo") }}{{ svg("logo") }}{{ svg("brand-github") }}{{ svg("heroicon-m-home") }}"#,
        );

        assert_eq!(html.matches(r#"data-icon="logo""#).count(), 2);
        assert!(html.contains(r#"data-icon="github""#));
        assert!(html.contains(r#"viewBox="0 0 20 20""#));

        let config = laravel::config();
        let sets: Vec<&str> = config
            .section::<IconsConfig>()
            .sets()
            .iter()
            .map(IconSet::name)
            .collect();
        assert_eq!(sets, ["default", "heroicons", "brands"]);
    })
    .await;
}

#[test]
fn the_package_says_which_heroicons_it_holds() {
    assert_eq!(laravel_heroicons::HEROICONS_VERSION, "2.2.0");
    assert_eq!(laravel_heroicons::PREFIX, "heroicon");
    assert_eq!(laravel_heroicons::set().name(), laravel_heroicons::SET);

    let names = files();
    let count = |style: &str| names.iter().filter(|name| name.starts_with(style)).count();

    assert_eq!(
        (count("o-"), count("s-"), count("m-"), count("c-")),
        (324, 324, 324, 316)
    );
}
