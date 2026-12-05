//! Icons rendered inside a booted application, from templates and from Rust.
//!
//! Each test gets its own copy of `tests/app`, an application folder with icons in
//! `resources/svg` and `resources/brands`, so a test can change files without disturbing
//! the others.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::foundation::ApplicationBuilder;
use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel::view::Html;
use laravel_icons::{Error, IconSet, IconsConfig, IconsServiceProvider, svg};

const CAMERA: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor">
  <path d="M3 9a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v9H3z"/>
  <circle cx="12" cy="13" r="3"/>
</svg>"#;

/// A fresh copy of the fixture application for one test.
fn base(test: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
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

fn configure(base: &Path) -> ApplicationBuilder {
    Application::configure()
        .for_testing(base.to_str().unwrap())
        .with_providers(|providers| {
            providers.add(IconsServiceProvider);
        })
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

/// The opening `<svg ...>` tag of rendered HTML.
fn tag(html: &str) -> &str {
    &html[..=html.find('>').expect("a tag")]
}

#[laravel::test]
async fn icons_in_resources_svg_render_in_templates() {
    let base = base("default-set");
    let app = configure(&base).create();

    app.scope(async || {
        assert_eq!(render(&base, r#"{{ svg("icon-camera") }}"#), CAMERA);

        // The application's own icons also answer without the prefix.
        assert_eq!(render(&base, r#"{{ svg("camera") }}"#), CAMERA);
        assert!(render(&base, r#"{{ svg("solid.camera") }}"#).contains(r#"class="solid""#));

        let html = render(&base, r#"<a>{{ svg("icon-camera", "w-6 h-6") }} Photos</a>"#);
        assert!(html.starts_with(
            r#"<a><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" class="w-6 h-6">"#
        ));
        assert!(html.ends_with("</svg> Photos</a>"));
        assert!(html.contains(r#"<circle cx="12" cy="13" r="3"/>"#), "the markup isn't escaped");
    })
    .await;
}

#[laravel::test]
async fn the_function_takes_classes_and_attributes_in_several_forms() {
    let base = base("forms");
    let app = configure(&base).create();

    app.scope(async || {
        let start = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor""#;

        // Classes, then attributes, in order, as the PHP `@svg` directive takes them.
        assert_eq!(
            tag(&render(&base, r#"{{ svg("icon-camera", "w-6 h-6", {"id": "settings-icon"}) }}"#)),
            format!(r#"{start} class="w-6 h-6" id="settings-icon">"#)
        );

        // Attributes alone.
        assert_eq!(
            tag(&render(&base, r#"{{ svg("icon-camera", {"data-foo": true, "id": "a"}) }}"#)),
            format!(r#"{start} data-foo id="a">"#)
        );

        // Keywords, where an underscore stands for a dash.
        let html = render(
            &base,
            r#"{{ svg("icon-camera", class="w-6", width=20, aria_hidden=true, stroke_width=1.5, id="cam") }}"#,
        );
        let html = tag(&html);
        assert!(html.starts_with(&format!(r#"{start} class="w-6""#)), "{html}");
        for attribute in [r#" width="20""#, " aria-hidden", r#" stroke-width="1.5""#, r#" id="cam""#] {
            assert!(html.contains(attribute), "{attribute} in {html}");
        }
        assert!(!html.contains("aria-hidden="), "{html}");

        // A map of attributes, whose names are taken as written.
        let html = render(
            &base,
            r#"{{ svg("icon-camera", attrs={"x-on:click": "open = true", "data-id": 7, "hidden": false, "title": none}) }}"#,
        );
        let html = tag(&html);
        assert!(html.contains(r#" x-on:click="open = true""#), "{html}");
        assert!(html.contains(r#" data-id="7""#), "{html}");
        assert!(!html.contains("hidden") && !html.contains("title"), "{html}");

        // A list of classes, and classes from more than one place.
        assert_eq!(
            tag(&render(&base, r#"{{ svg("icon-camera", ["a", "b", none], class="c") }}"#)),
            format!(r#"{start} class="a b c">"#)
        );
        assert_eq!(
            tag(&render(&base, r#"{{ svg("icon-camera", "a", attrs={"class": "b"}) }}"#)),
            format!(r#"{start} class="a b">"#)
        );

        // Values are escaped.
        assert_eq!(
            tag(&render(&base, r#"{{ svg("icon-camera", aria_label='Tom & "Jerry"') }}"#)),
            format!(r#"{start} aria-label="Tom &amp; &quot;Jerry&quot;">"#)
        );
    })
    .await;
}

#[laravel::test]
async fn an_icon_in_a_subfolder_is_named_with_a_dot() {
    let base = base("subfolder");
    let app = configure(&base).create();

    app.scope(async || {
        // The XML declaration and the comment in the file are left out.
        assert_eq!(
            render(&base, r#"{{ svg("icon-solid.camera") }}"#),
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor" class="solid" width="24" height="24"><path d="M3 7h18v12H3z"/></svg>"#
        );

        // Attributes the file has are replaced, or left out.
        assert_eq!(
            render(&base, r#"{{ svg("icon-solid.camera", "w-4", width=16, height=none) }}"#),
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor" class="solid w-4" width="16"><path d="M3 7h18v12H3z"/></svg>"#
        );
    })
    .await;
}

#[laravel::test]
async fn default_classes_and_attributes_apply_in_order() {
    let base = base("defaults");
    let app = configure(&base)
        .with_env("ICONS_CLASS", "icon")
        .with_config(|config, _| {
            let icons = config.section_mut::<IconsConfig>();

            icons.attributes.insert("aria-hidden".into(), "true".into());
            icons.attributes.insert("width".into(), "50".into());
            icons.add(
                IconSet::directory("brands", "brand", "resources/brands")
                    .class("brand")
                    .attribute("width", "16"),
            );
        })
        .create();

    app.scope(async || {
        // Classes: every icon's, the file's own, then the ones passed.
        assert_eq!(
            tag(&render(&base, r#"{{ svg("icon-solid.camera", "w-6") }}"#)),
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor" class="icon solid w-6" width="50" height="24" aria-hidden="true">"#
        );

        // Classes: every icon's, then the set's. The set's attributes override every icon's.
        assert_eq!(
            tag(&render(&base, r#"{{ svg("brand-github") }}"#)),
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" data-icon="github" class="icon brand" aria-hidden="true" width="16">"#
        );

        // What is passed overrides both.
        assert_eq!(
            tag(&render(&base, r#"{{ svg("brand-github", width=32, aria_hidden=false) }}"#)),
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" data-icon="github" class="icon brand" width="32">"#
        );
    })
    .await;
}

#[laravel::test]
async fn a_missing_icon_falls_back_to_its_sets_icon_then_to_the_one_for_all() {
    let base = base("fallbacks");
    let app = configure(&base)
        .with_env("ICONS_FALLBACK", "icon-cake")
        .with_config(|config, _| {
            config
                .section_mut::<IconsConfig>()
                .add(IconSet::directory("brands", "brand", "resources/brands").fallback("unknown"));
        })
        .create();

    app.scope(async || {
        assert!(render(&base, r#"{{ svg("brand-github") }}"#).contains(r#"data-icon="github""#));
        assert!(
            render(&base, r#"{{ svg("brand-nope") }}"#).contains(r#"data-icon="unknown-brand""#)
        );
        assert!(
            render(&base, r#"{{ svg("icon-nope", "w-6") }}"#)
                .contains(r#"data-icon="cake" class="w-6""#)
        );
        assert!(render(&base, r#"{{ svg("nothing-like-it") }}"#).contains(r#"data-icon="cake""#));
        assert!(render(&base, r#"{{ svg("cake") }}"#).contains(r#"data-icon="cake""#));

        assert_eq!(svg("brand-nope").unwrap().name(), "brand-unknown");
    })
    .await;
}

#[laravel::test]
async fn errors_say_what_is_wrong() {
    let base = base("errors");
    let app = configure(&base)
        .with_config(|config, _| {
            config.section_mut::<IconsConfig>().add(IconSet::directory(
                "brands",
                "brand",
                "resources/brands",
            ));
        })
        .create();

    app.scope(async || {
        assert_eq!(
            svg("icon-nope").unwrap_err().to_string(),
            "The icon `icon-nope` isn't in the `default` icon set."
        );
        assert_eq!(
            svg("heroicn-o-home").unwrap_err().to_string(),
            "The icon `heroicn-o-home` isn't in the `default` icon set."
        );
        assert_eq!(
            svg("brand-gitlab").unwrap_err().to_string(),
            "The icon `brand-gitlab` isn't in the `brands` icon set."
        );
        assert_eq!(
            svg("icon-broken").unwrap_err().to_string(),
            "The icon `icon-broken` can't be rendered: its file doesn't start with an `<svg>` element."
        );

        for name in ["icon-../../.env", "icon-/etc/passwd", "icon-a b", "", "icon-solid..camera"] {
            assert!(matches!(svg(name), Err(Error::InvalidName(_))), "{name:?}");
        }

        // In a template the same errors fail the view.
        let error = render_error(&base, r#"{{ svg("icon-nope") }}"#);
        assert!(error.contains("The icon `icon-nope` isn't in the `default` icon set."), "{error}");

        let error = render_error(&base, r#"{{ svg("icon-camera", attrs={"on load": "x"}) }}"#);
        assert!(error.contains("`on load` isn't a valid attribute name."), "{error}");

        let error = render_error(&base, r#"{{ svg("icon-camera", width=[1, 2]) }}"#);
        assert!(error.contains("The `width` attribute of an icon is text, a number, `true` or `false`"), "{error}");

        let error = render_error(&base, r#"{{ svg("icon-camera", 5) }}"#);
        assert!(error.contains("An icon's class is text or a list of texts"), "{error}");

        let error = render_error(&base, r#"{{ svg("icon-camera", attrs="id") }}"#);
        assert!(error.contains("An icon's attributes are a map of names to values"), "{error}");
    })
    .await;
}

#[laravel::test]
async fn a_set_can_be_embedded_in_the_binary() {
    let base = base("embedded");
    let app = configure(&base)
        .with_config(|config, _| {
            config.section_mut::<IconsConfig>().add(
                IconSet::embedded(
                    "extras",
                    "x",
                    laravel::embed!("tests/app/resources/embedded"),
                )
                .class("extra"),
            );
        })
        .create();

    app.scope(async || {
        assert_eq!(
            render(&base, r#"{{ svg("x-star", "w-5") }}"#),
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" data-icon="star" class="extra w-5"><path d="M10 1l3 6 6 1-4 5 1 6-6-3-6 3 1-6-4-5 6-1z"/></svg>"#
        );
        assert!(render(&base, r#"{{ svg("x-flags.ae") }}"#).contains(r#"data-icon="flag-ae""#));
        assert_eq!(
            svg("x-moon").unwrap_err().to_string(),
            "The icon `x-moon` isn't in the `extras` icon set."
        );
    })
    .await;
}

#[laravel::test]
async fn the_environment_moves_and_renames_the_default_set() {
    let base = base("env");
    let app = configure(&base)
        .with_env("ICONS_PATH", "resources/brands")
        .with_env("ICONS_PREFIX", "logo")
        .create();

    app.boot().await.expect("the folder exists");

    app.scope(async || {
        assert!(render(&base, r#"{{ svg("logo-github") }}"#).contains(r#"data-icon="github""#));
        assert!(render(&base, r#"{{ svg("github") }}"#).contains(r#"data-icon="github""#));
        assert_eq!(
            svg("icon-camera").unwrap_err().to_string(),
            "The icon `icon-camera` isn't in the `default` icon set."
        );
    })
    .await;
}

#[laravel::test]
async fn a_wrong_setup_stops_the_application_from_booting() {
    let base = base("boot");

    let error = configure(&base)
        .with_env("ICONS_PATH", "resources/nope")
        .create()
        .boot()
        .await
        .expect_err("the folder doesn't exist")
        .to_string();
    assert!(
        error
            .ends_with("The `default` icon set reads from `resources/nope`, which isn't a folder."),
        "{error}"
    );

    let error = configure(&base)
        .with_config(|config, _| {
            config.section_mut::<IconsConfig>().add(IconSet::directory(
                "brands",
                "icon",
                "resources/brands",
            ));
        })
        .create()
        .boot()
        .await
        .expect_err("two sets share a prefix")
        .to_string();
    assert!(
        error.ends_with("The icon sets `default` and `brands` both use the prefix `icon`."),
        "{error}"
    );

    configure(&base)
        .create()
        .boot()
        .await
        .expect("the fixture application is set up right");
}

#[laravel::test]
async fn an_application_without_icons_says_so() {
    let base = base("no-sets");
    std::fs::remove_dir_all(base.join("resources/svg")).unwrap();

    let app = configure(&base).create();
    app.boot().await.expect("no icons is not a wrong setup");

    app.scope(async || {
        assert_eq!(
            svg("icon-camera").unwrap_err().to_string(),
            "There are no icon sets. Put your icons in `resources/svg`, or add a set in `with_config`."
        );
    })
    .await;

    // Sets, but none of the application's own: a name has to start with a set's prefix.
    let app = configure(&base)
        .with_config(|config, _| {
            config
                .section_mut::<IconsConfig>()
                .add(IconSet::directory("brands", "brand", "resources/brands"))
                .add(IconSet::directory("more", "logo", "resources/brands"));
        })
        .create();

    app.scope(async || {
        assert!(svg("brand-github").is_ok());
        assert_eq!(
            svg("camera").unwrap_err().to_string(),
            "No icon set matches `camera`. An icon's name starts with its set's prefix: `brand-`, `logo-`."
        );
    })
    .await;

    let without_provider = Application::configure()
        .for_testing(base.to_str().unwrap())
        .create();

    without_provider
        .scope(async || {
            assert_eq!(
                svg("icon-camera").unwrap_err().to_string(),
                "Icons aren't set up. Register `IconsServiceProvider` in your application's providers."
            );
        })
        .await;
}

#[laravel::test]
async fn files_are_read_once_unless_the_application_is_in_debug_mode() {
    let cake = r#"<svg data-icon="cake" data-version="2"><path/></svg>"#;

    let base = base("cache");
    let app = configure(&base).with_env("APP_DEBUG", "false").create();

    app.scope(async || {
        assert!(
            svg("icon-cake")
                .unwrap()
                .to_html()
                .contains(r#"data-icon="cake">"#)
        );

        std::fs::write(base.join("resources/svg/cake.svg"), cake).unwrap();

        assert!(
            svg("icon-cake")
                .unwrap()
                .to_html()
                .contains(r#"data-icon="cake">"#),
            "the file was read again"
        );
    })
    .await;

    let base = self::base("no-cache");
    let app = configure(&base).with_env("APP_DEBUG", "true").create();

    app.scope(async || {
        assert!(
            svg("icon-cake")
                .unwrap()
                .to_html()
                .contains(r#"data-icon="cake">"#)
        );

        std::fs::write(base.join("resources/svg/cake.svg"), cake).unwrap();

        assert_eq!(svg("icon-cake").unwrap().to_html(), cake);
    })
    .await;
}

#[laravel::test]
async fn icons_can_be_built_in_rust_and_passed_to_a_view() {
    let base = base("rust");
    let app = configure(&base).create();

    app.scope(async || {
        let icon = svg("icon-solid.camera")
            .unwrap()
            .class("w-6 h-6")
            .id("camera")
            .attr("width", 16)
            .attrs([("height", "16"), ("aria-label", "Camera")])
            .flag("data-active")
            .without("xmlns");

        assert_eq!(icon.name(), "icon-solid.camera");
        assert_eq!(
            icon.to_html(),
            r#"<svg viewBox="0 0 24 24" fill="currentColor" class="solid w-6 h-6" width="16" height="16" id="camera" aria-label="Camera" data-active><path d="M3 7h18v12H3z"/></svg>"#
        );
        assert_eq!(icon.to_string(), icon.to_html());
        assert_eq!(String::from(icon.clone()), icon.to_html());

        std::fs::write(base.join("resources/views/passed.html"), "<p>{{ icon }}</p>").unwrap();
        let html = view("passed", ())
            .with_html("icon", Html::from(icon.clone()))
            .render()
            .unwrap()
            .into_string();

        assert_eq!(html, format!("<p>{}</p>", icon.to_html()));
    })
    .await;
}

#[laravel::test]
async fn a_page_with_icons_is_served() {
    let base = base("page");
    let app = configure(&base)
        .with_config(|config, _| {
            config.section_mut::<IconsConfig>().add(IconSet::directory(
                "brands",
                "brand",
                "resources/brands",
            ));
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/page", async || {
                    view("page", data! { icon => "brand-github", label => "GitHub" })
                });
            });
        })
        .create();

    app.get("/page")
        .await
        .assert_ok()
        .assert_see_html(r#"stroke="currentColor" class="w-6 h-6">"#)
        .assert_see_html(r#"data-icon="github" class="w-4 h-4" aria-label="GitHub">"#);
}

#[laravel::test]
async fn the_readme_template_examples_render() {
    let base = base("readme");
    let app = configure(&base)
        .with_config(|config, _| {
            config.section_mut::<IconsConfig>().add(IconSet::directory(
                "brands",
                "brand",
                "resources/brands",
            ));
        })
        .create();

    app.scope(async || {
        // Usage: a name from a variable, in a loop.
        let html = render_with(
            &base,
            r#"{% for link in links %}<a href="{{ link.url }}">{{ svg(link.icon, "w-5 h-5") }} {{ link.label }}</a>{% endfor %}"#,
            data! { links => vec![
                serde_json::json!({ "url": "/photos", "icon": "camera", "label": "Photos" }),
                serde_json::json!({ "url": "/code", "icon": "brand-github", "label": "Code" }),
            ] },
        )
        .unwrap();
        assert_eq!(html.matches(r#"class="w-5 h-5""#).count(), 2);
        assert!(html.contains("</svg> Photos</a>") && html.contains(r#"data-icon="github""#));

        // Classes: a list with a condition in it.
        for (failed, class) in [(true, r#"class="w-6 h-6 text-red-600""#), (false, r#"class="w-6 h-6""#)] {
            let html = render_with(
                &base,
                r#"{{ svg("camera", ["w-6 h-6", "text-red-600" if failed else none]) }}"#,
                data! { failed },
            )
            .unwrap();
            assert!(tag(&html).ends_with(&format!("{class}>")), "{html}");
        }

        // Attributes: keywords, a map as `attrs`, and a map as the third argument.
        let html = render(
            &base,
            r#"{{ svg("camera", class="w-6 h-6", id="settings-icon", width=20, aria_label="Camera") }}"#,
        );
        for attribute in [r#" class="w-6 h-6""#, r#" id="settings-icon""#, r#" width="20""#, r#" aria-label="Camera""#] {
            assert!(tag(&html).contains(attribute), "{attribute} in {html}");
        }

        let html = render_with(
            &base,
            r#"{{ svg("camera", attrs={"x-on:click": "open = true", "data-id": photo.id}) }}"#,
            data! { photo => serde_json::json!({ "id": 42 }) },
        )
        .unwrap();
        assert!(tag(&html).ends_with(r#" x-on:click="open = true" data-id="42">"#), "{html}");

        // Subfolders and other sets.
        assert!(render(&base, r#"{{ svg("solid.camera") }}"#).contains(r#"class="solid""#));
        assert!(render(&base, r#"{{ svg("brand-github") }}"#).contains(r#"data-icon="github""#));
    })
    .await;
}

#[laravel::test]
async fn registering_the_provider_twice_does_no_harm() {
    let base = base("twice");
    let app = Application::configure()
        .for_testing(base.to_str().unwrap())
        .with_providers(|providers| {
            providers.add(IconsServiceProvider);
            providers.add(IconsServiceProvider);
        })
        .create();

    app.boot()
        .await
        .expect("one default set, not two with one prefix");

    app.scope(async || {
        assert_eq!(laravel::config().section::<IconsConfig>().sets().len(), 1);
        assert_eq!(render(&base, r#"{{ svg("icon-camera") }}"#), CAMERA);
    })
    .await;
}
