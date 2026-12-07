//! The README's examples use the models the README defines.
//!
//! Each example that uses `Order` defines it again in hidden lines, so that it compiles as a
//! doctest. These tests keep those hidden models the same as the one "Defining models" shows,
//! and the test of "Testing your application" the same as `tests/fake.rs` runs.

const README: &str = include_str!("../README.md");

/// The names of the fields of a struct definition whose fields are all `pub name: Type`.
///
/// Types such as `BTreeMap<String, String>` hold commas and attributes hold `::`, so a field is
/// a `pub ` followed by a name and a single `:`.
fn fields(definition: &str) -> Vec<String> {
    let body = &definition[definition.find('{').expect("a struct with fields") + 1..];
    let body = &body[..body.find('}').expect("the struct ends")];
    body.split("pub ")
        .skip(1)
        .filter_map(|rest| {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            let after = rest[name.len()..].trim_start();
            (!name.is_empty() && after.starts_with(':') && !after.starts_with("::")).then_some(name)
        })
        .collect()
}

/// The first `rust` block after a heading.
fn block_after(heading: &str) -> &'static str {
    let section = README
        .split(heading)
        .nth(1)
        .expect("the heading is in the README");
    let start = section.find("```rust").expect("a rust block") + "```rust".len();
    let block = &section[start..];
    &block[block.find('\n').unwrap() + 1..block.find("\n```").unwrap()]
}

#[test]
fn every_hidden_order_is_the_order_the_readme_defines() {
    let defining = block_after("### Defining models");
    let visible = fields(&defining[defining.find("pub struct Order").unwrap()..]);
    assert_eq!(
        visible,
        [
            "customer_id",
            "order_id",
            "status",
            "total",
            "note",
            "tags",
            "shipping",
            "version",
            "created_at",
            "updated_at"
        ]
    );

    let hidden: Vec<&str> = README
        .lines()
        .filter(|line| line.starts_with("# ") && line.contains("pub struct Order"))
        .collect();
    assert!(hidden.len() >= 15, "{} examples define Order", hidden.len());
    for line in &hidden {
        assert_eq!(fields(line), visible, "{line}");
    }

    let impls: Vec<&str> = README
        .lines()
        .filter(|line| line.starts_with("# impl laravel_dynamodb::Model for Order"))
        .collect();
    assert_eq!(impls.len(), hidden.len());
    assert!(impls.iter().all(|line| *line == impls[0]));
    for part in [
        "\"orders\"",
        "\"status_index\"",
        "\"customer_total_index\"",
        "TIMESTAMPS: bool = true",
    ] {
        assert!(impls[0].contains(part), "{part}");
        assert!(defining.contains(part.trim_matches('"')), "{part}");
    }
}

#[test]
fn the_test_of_the_readme_builds_the_article_the_readme_defines() {
    let models = README.split("### Defining models").nth(1).unwrap();
    let article = &models[models.find("pub struct Article").unwrap()..];
    let visible = fields(article);

    let testing = README.split("## Testing your application").nth(1).unwrap();
    let literal = &testing[testing.find("let article = Article {").unwrap()..];
    let literal = &literal[..literal.find("};").unwrap() + 1];
    let built: Vec<String> = literal
        .lines()
        .skip(1)
        .filter_map(|line| line.trim().split(':').next().map(str::to_owned))
        .filter(|name| !name.is_empty() && name != "}")
        .collect();

    assert_eq!(built, visible);
    assert!(testing.contains("use laravel_dynamodb::{AttributeValue, Model};"));
    assert!(testing.contains("use app::models::Article;"));
}

#[test]
fn the_readme_test_is_the_one_tests_fake_runs() {
    let fake = include_str!("fake.rs");
    let testing = README.split("## Testing your application").nth(1).unwrap();
    let start = testing
        .find("#[laravel::test]\nasync fn viewing_an_article_counts_the_view")
        .unwrap();
    let body = &testing[testing[start..].find("async fn").unwrap() + start..];
    let body = &body[..body.find("\n}\n").unwrap() + 2];

    assert!(
        fake.contains(body),
        "tests/fake.rs no longer runs the README's test"
    );
}
