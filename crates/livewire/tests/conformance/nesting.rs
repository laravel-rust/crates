//! `src/Features/SupportNestingComponents/UnitTest.php`.

use laravel::Application;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Livewire, Testable};
use serde_json::{Value, json};

use crate::{base, component, create, snapshot_attributes, update};

fn app() -> Application {
    base()
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.view(
                    "/conformance/nesting/two-parents",
                    "livewire.conformance.nesting.two-parents",
                );
            });
        })
        .create()
}

#[derive(Debug, Default, Component)]
pub struct ChildComponentForNestingStub {
    pub name: String,
}

#[component(name = "conformance.nesting.child")]
impl ChildComponentForNestingStub {
    fn mount(&mut self, name: String) {
        self.name = name;
    }
}

#[derive(Debug, Default, Component)]
pub struct ParentComponentForNestingChildStub {}

#[component(name = "conformance.nesting.parent")]
impl ParentComponentForNestingChildStub {
    #[action]
    fn skip(&self) {
        self.skip_render();
    }

    fn render(&self) -> View {
        view("livewire.conformance.nesting.parent", data! {})
    }
}

#[laravel::test(app = create)]
async fn test_parent_renders_child(app: Application) {
    let component = Livewire::test::<ParentComponentForNestingChildStub>(&app).await;
    assert!(component.html().contains("Child: foo"));
}

/// The HTML of the last update, where a child the parent had is a stub.
fn rendered<C: Component>(component: &Testable<C>) -> String {
    component.effects()["html"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[laravel::test(app = create)]
async fn test_parent_renders_stub_element_in_place_of_child_on_subsequent_renders(
    app: Application,
) {
    let mut component = Livewire::test::<ParentComponentForNestingChildStub>(&app).await;
    assert!(component.html().contains("Child: foo"));
    component.refresh().await.assert_ok();
    assert!(!rendered(&component).contains("Child: foo"));
}

#[laravel::test(app = create)]
async fn test_stub_element_root_element_matches_original_child_component_root_element(
    app: Application,
) {
    let mut component = Livewire::test::<ParentComponentForNestingChildStub>(&app).await;
    assert!(component.html().contains("<span"));
    component.refresh().await.assert_ok();
    assert!(
        rendered(&component).contains("<span"),
        "{}",
        rendered(&component)
    );
}

#[derive(Debug, Default, Component)]
pub struct ParentComponentForNestingChildrenStub {
    pub children: Vec<String>,
}

#[component(name = "conformance.nesting.parent-children")]
impl ParentComponentForNestingChildrenStub {
    fn mount(&mut self, children: Option<Vec<String>>) {
        self.children = children.unwrap_or_else(|| vec!["foo".to_owned()]);
    }

    #[action]
    fn set_children(&mut self, children: Vec<String>) {
        self.children = children;
    }

    fn render(&self) -> View {
        view("livewire.conformance.nesting.parent-children", data! {})
    }
}

#[laravel::test(app = create)]
async fn test_parent_tracks_subsequent_renders_of_children_inside_a_loop(app: Application) {
    let mut component = Livewire::test::<ParentComponentForNestingChildrenStub>(&app).await;
    assert!(component.html().contains("Child: foo"));

    component
        .call("set_children", json!([["foo", "bar"]]))
        .await
        .assert_ok();
    assert!(!rendered(&component).contains("Child: foo"));
    assert!(rendered(&component).contains("Child: bar"));

    component
        .call("set_children", json!([["foo", "bar"]]))
        .await
        .assert_ok();
    assert!(!rendered(&component).contains("Child: foo"));
    assert!(!rendered(&component).contains("Child: bar"));
}

fn memo_children<C: Component>(component: &Testable<C>) -> Value {
    let snapshot: Value = serde_json::from_str(component.snapshot().unwrap()).unwrap();
    snapshot["memo"]["children"].clone()
}

#[laravel::test(app = create)]
async fn test_parent_keeps_rendered_children_even_when_skipped_rendering(app: Application) {
    let mut component = Livewire::test::<ParentComponentForNestingChildStub>(&app).await;
    let children = memo_children(&component);
    assert_eq!(children.as_object().map(serde_json::Map::len), Some(1));
    component.call("skip", ()).await.assert_ok();
    assert_eq!(memo_children(&component), children);
}

/// A parent with children `foo` and `bar`: its snapshot, and its children's snapshots by name.
struct Parent {
    snapshot: Value,
    children: Vec<(String, Value)>,
}

/// A page with two such parents, in one session: the page, for its cookies, and the parents.
async fn two_parents(app: &Application) -> (TestResponse, Vec<Parent>) {
    let page = app.get("/conformance/nesting/two-parents").await;
    page.assert_ok();
    let snapshots: Vec<Value> = snapshot_attributes(&page.text())
        .into_iter()
        .map(|raw| serde_json::from_str::<Value>(&raw).unwrap())
        .collect();
    let parents = snapshots
        .iter()
        .filter(|snapshot| snapshot["memo"]["name"] == "conformance.nesting.parent-children")
        .map(|parent| Parent {
            snapshot: parent.clone(),
            children: snapshots
                .iter()
                .filter(|child| child["memo"]["parent"][0] == parent["memo"]["id"])
                .map(|child| {
                    (
                        child["data"]["name"].as_str().unwrap().to_owned(),
                        child.clone(),
                    )
                })
                .collect(),
        })
        .collect::<Vec<_>>();
    assert_eq!(parents.len(), 2);
    assert!(parents.iter().all(|parent| parent.children.len() == 2));
    (page, parents)
}

fn child<'a>(children: &'a [(String, Value)], name: &str) -> &'a Value {
    &children.iter().find(|(child, _)| child == name).unwrap().1
}

#[laravel::test(app = app)]
async fn test_child_can_be_updated_alongside_the_parent_that_renders_it(app: Application) {
    let (page, parents) = two_parents(&app).await;
    let parent = &parents[0];
    let response = update(
        &app,
        &page,
        vec![
            component(&parent.snapshot.to_string(), json!({}), json!([])),
            component(
                &child(&parent.children, "foo").to_string(),
                json!({}),
                json!([]),
            ),
        ],
    )
    .await;
    response.assert_ok();
}

/// livewire.js rewrites `memo.children`, so a page may point a parent's key at another child,
/// or another parent at a child: the child that comes along doesn't match, a `419`.
#[laravel::test(app = app)]
async fn test_child_updated_alongside_a_parent_must_match_its_parent_and_key(app: Application) {
    let (page, parents) = two_parents(&app).await;
    let foo = child(&parents[0].children, "foo");
    let foo_id = foo["memo"]["id"].clone();

    let mut tampered = parents[0].snapshot.clone();
    tampered["memo"]["children"]["bar"][1] = foo_id.clone();
    let response = update(
        &app,
        &page,
        vec![
            component(&tampered.to_string(), json!({}), json!([])),
            component(&foo.to_string(), json!({}), json!([])),
        ],
    )
    .await;
    response.assert_status(419);

    // The other parent, of the same page and session, never rendered this `foo`...
    let mut other = parents[1].snapshot.clone();
    other["memo"]["children"]["foo"][1] = foo_id;
    let response = update(
        &app,
        &page,
        vec![
            component(&other.to_string(), json!({}), json!([])),
            component(&foo.to_string(), json!({}), json!([])),
        ],
    )
    .await;
    response.assert_status(419);
}
