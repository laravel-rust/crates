//! The stubs generators write files from, and their `$PLACEHOLDERS$`.

use std::path::Path;

use crate::Error;

macro_rules! stubs {
    ($($name:literal),* $(,)?) => {
        /// Every stub, by its path under `stubs/`.
        pub(crate) const STUBS: &[(&str, &str)] = &[
            $(($name, include_str!(concat!("../../stubs/", $name)))),*
        ];
    };
}

stubs![
    "module/build.stub",
    "module/cargo.stub",
    "module/config.stub",
    "module/css.stub",
    "module/handlers-api.stub",
    "module/handlers.stub",
    "module/lang.stub",
    "module/lib-api.stub",
    "module/lib-plain.stub",
    "module/lib.stub",
    "module/routes-api.stub",
    "module/routes-web.stub",
    "module/seeders.stub",
    "module/test.stub",
    "module/view-index.stub",
    "module/view-layout.stub",
    "command.stub",
    "controller-api.stub",
    "controller-invokable.stub",
    "controller-plain.stub",
    "controller.stub",
    "event-queueable.stub",
    "event.stub",
    "factory.stub",
    "job.stub",
    "listener-queued.stub",
    "listener.stub",
    "mail-view.stub",
    "mail.stub",
    "middleware.stub",
    "migration-alter.stub",
    "migration-blank.stub",
    "migration-create.stub",
    "model.stub",
    "notification.stub",
    "policy.stub",
    "provider.stub",
    "request.stub",
    "resource-collection.stub",
    "resource.stub",
    "routes.stub",
    "rule-implicit.stub",
    "rule.stub",
    "seeder.stub",
    "test-feature.stub",
    "test-unit.stub",
    "view.stub",
];

/// The stub at `name`: the application's published copy in `published` when there is one, or the
/// crate's own.
pub(crate) fn stub(name: &str, published: &Path) -> Result<String, Error> {
    let copy = published.join(name);
    if copy.is_file() {
        return std::fs::read_to_string(&copy)
            .map_err(Error::io(format!("Couldn't read {}", copy.display())));
    }

    STUBS
        .iter()
        .find(|(stub, _)| *stub == name)
        .map(|(_, contents)| (*contents).to_owned())
        .ok_or_else(|| Error::Scaffold(format!("There's no stub named {name}.")))
}

/// Replace each `$NAME$` placeholder with its value.
pub(crate) fn render(template: &str, values: &[(&str, &str)]) -> String {
    let mut rendered = template.to_owned();
    for (name, value) in values {
        rendered = rendered.replace(&format!("${name}$"), value);
    }
    rendered
}

/// The placeholders a rendered stub still has, such as a custom stub's misspelled one.
pub(crate) fn leftover_placeholders(rendered: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = rendered;
    while let Some(start) = rest.find('$') {
        let after = &rest[start + 1..];
        match after.find('$') {
            Some(end)
                if end > 0
                    && after[..end]
                        .chars()
                        .all(|character| character.is_ascii_uppercase() || character == '_') =>
            {
                found.push(format!("${}$", &after[..end]));
                rest = &after[end + 1..];
            }
            _ => rest = after,
        }
    }
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_replaced() {
        assert_eq!(
            render(
                "struct $NAME$; // $MODULE$ $NAME$",
                &[("NAME", "Post"), ("MODULE", "Blog")]
            ),
            "struct Post; // Blog Post"
        );
    }

    #[test]
    fn leftover_placeholders_are_found() {
        assert_eq!(
            leftover_placeholders("a $NAME$ b $MODUL$ c $5 and $x$ $NAME$"),
            ["$MODUL$", "$NAME$"]
        );
    }

    #[test]
    fn every_stub_is_known_and_a_published_copy_wins() {
        let directory =
            std::env::temp_dir().join(format!("app-modules-stubs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);

        assert!(stub("model.stub", &directory).unwrap().contains("#[model]"));
        assert!(
            stub("module/lib.stub", &directory)
                .unwrap()
                .contains("module!")
        );
        assert!(stub("nope.stub", &directory).is_err());

        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("model.stub"), "// mine").unwrap();
        assert_eq!(stub("model.stub", &directory).unwrap(), "// mine");

        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn the_stub_list_matches_the_stubs_directory() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("stubs");
        let mut files = Vec::new();
        for directory in [root.clone(), root.join("module")] {
            for entry in std::fs::read_dir(&directory).unwrap() {
                let path = entry.unwrap().path();
                if path
                    .extension()
                    .is_some_and(|extension| extension == "stub")
                {
                    files.push(
                        path.strip_prefix(&root)
                            .unwrap()
                            .to_string_lossy()
                            .replace('\\', "/"),
                    );
                }
            }
        }
        files.sort();
        let mut listed: Vec<String> = STUBS.iter().map(|(name, _)| (*name).to_owned()).collect();
        listed.sort();

        assert_eq!(files, listed);
    }
}
