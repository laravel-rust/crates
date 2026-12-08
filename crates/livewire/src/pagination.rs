//! Pages of a component's lists: [`Paginators`], and the links that turn them.

use std::collections::BTreeMap;
use std::fmt;

use laravel::view::minijinja::value::Kwargs;
use laravel::view::minijinja::{Error, ErrorKind, Value as TemplateValue};
use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::component::Args;
use crate::errors::refused;
use crate::frame::{Frame, Scope};

/// The name of the paginator a component has when it names none.
const DEFAULT: &str = "page";

/// The most paginators one component keeps.
const MAX_PAGINATORS: usize = 16;

/// The last page a paginator may be on, as in the framework's own paginators.
const MAX_PAGE: u64 = u32::MAX as u64;

/// The pages a component's lists are on, by paginator name: Livewire's `WithPagination`.
///
/// Keep one as the public property `paginators`, and turn `pagination` on for the component:
/// the browser may then call `gotoPage`, `nextPage`, `previousPage`, `setPage` and `resetPage`,
/// as the links of `livewire_links()` do. With `#[url]`, each page is in the query string under
/// its paginator's name, and the back button returns to the page before.
///
/// ```no_run
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub title: String }
/// use laravel::pagination::Paginator;
/// use laravel_livewire::Paginators;
/// use laravel_livewire::prelude::*;
///
/// #[derive(Default, Component)]
/// pub struct ShowPosts {
///     #[url]
///     pub paginators: Paginators,
/// }
///
/// #[component(pagination)]
/// impl ShowPosts {
///     #[computed]
///     async fn posts(&self) -> laravel::Result<Paginator<Post>> {
///         Post::query()
///             .order_by(Post::id)
///             .paginate(10)
///             .page(self.paginators.current("page"))
///             .await
///     }
/// }
/// ```
///
/// A component starts with one paginator, `page`, on page 1. [`named`](Self::named) starts with
/// others, and [`page`](Self::page) adds one the first time it is asked for: on the page that
/// the address names for it while the component mounts, and on page 1 after. The browser can turn
/// the pages of the paginators a component has, and can't add or drop any. Neither can anything
/// else that sets the property from outside, such as a query string, a parameter or `fill`:
/// they give pages to the names the component has. That is so for a property that is a
/// `Paginators` itself, and `pagination` compiles with no other: inside a `Box` or a struct of
/// your own, a `Paginators` is data like any other, which the page changes as it likes.
///
/// With `#[url]`, a paginator's name is its name in the query string, so `as` and `except` say
/// nothing here, and each turn of a page is an entry of the browser's history unless the
/// attribute says `history = false`. livewire.js learns the names when the component mounts, so
/// a paginator that an action adds later isn't in the query string.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Paginators(BTreeMap<String, u64>);

impl Default for Paginators {
    fn default() -> Self {
        Self::named([DEFAULT])
    }
}

/// Whether `name` can name a paginator: 1 to 64 letters, digits, `_` and `-`.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        })
}

impl Paginators {
    /// One paginator, `page`, on page 1.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The paginators `names`, each on page 1, for a component with more than one list. Names
    /// that aren't 1 to 64 letters, digits, `_` and `-` are left out, and so are those past the
    /// sixteenth.
    #[must_use]
    pub fn named<I: IntoIterator<Item = S>, S: AsRef<str>>(names: I) -> Self {
        Self(
            names
                .into_iter()
                .filter(|name| is_name(name.as_ref()))
                .take(MAX_PAGINATORS)
                .map(|name| (name.as_ref().to_owned(), 1))
                .collect(),
        )
    }

    /// The paginators' names.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// The page the paginator `name` is on, or 1 for a paginator the component doesn't have.
    #[must_use]
    pub fn current(&self, name: &str) -> u64 {
        self.0.get(name).copied().unwrap_or(1)
    }

    /// The page the paginator `name` is on. A paginator the component doesn't have yet is
    /// added. While the component mounts, in `boot`, `mount` or `booted`, it starts on the page
    /// that the page's query string names for it, as `?comments=3` does, or on page 1. The
    /// component's `authorize` hook runs after those, and sees that page with
    /// [`current`](Self::current). Anywhere else, such as while the component renders, in an
    /// action or in a later request, the hook has already run, so a new paginator starts on
    /// page 1 whatever the address says: ask in `mount` for the paginators that a link may name.
    ///
    /// A page that the browser turns, with `gotoPage`, `setPage` or `nextPage`, isn't seen by
    /// `authorize` either, which runs before the call: a limit on the pages a user may see
    /// belongs where the query runs.
    pub fn page(&mut self, name: &str) -> u64 {
        if let Some(page) = self.0.get(name) {
            return *page;
        }
        // The address, only while `authorize` is still to see what the component made of it...
        let asked = Frame::current()
            .filter(|frame| frame.state().reads_address)
            .and_then(|_| Scope::current())
            .and_then(|scope| scope.query().get(name).and_then(page_number))
            .unwrap_or(1);
        if is_name(name) && self.0.len() < MAX_PAGINATORS {
            self.0.insert(name.to_owned(), asked);
            asked
        } else {
            1
        }
    }

    /// Puts the paginator `name` on `page`, and adds it when the component doesn't have it.
    /// Page 0 is page 1.
    pub fn set_page(&mut self, name: &str, page: u64) {
        if self.0.contains_key(name) || (is_name(name) && self.0.len() < MAX_PAGINATORS) {
            self.0.insert(name.to_owned(), page.clamp(1, MAX_PAGE));
        }
    }

    /// Turns to the next page.
    pub fn next_page(&mut self, name: &str) {
        self.set_page(name, self.current(name).saturating_add(1));
    }

    /// Turns to the page before, or stays on page 1.
    pub fn previous_page(&mut self, name: &str) {
        self.set_page(name, self.current(name).saturating_sub(1));
    }

    /// Goes back to page 1, as a list does when its search or its filters change.
    pub fn reset_page(&mut self, name: &str) {
        self.set_page(name, 1);
    }

    /// Puts every paginator back on page 1.
    pub fn reset(&mut self) {
        for page in self.0.values_mut() {
            *page = 1;
        }
    }
}

/// A page number as a query string or the browser sends it: a whole number of at least 1, as a
/// number or as text.
fn page_number(value: &Value) -> Option<u64> {
    let page = match value {
        Value::Number(number) => number.as_u64()?,
        Value::String(text) => text.trim().parse::<u64>().ok()?,
        _ => return None,
    };
    (1..=MAX_PAGE).contains(&page).then_some(page)
}

impl<'de> Deserialize<'de> for Paginators {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Pages;

        impl<'de> Visitor<'de> for Pages {
            type Value = Paginators;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a map of paginator names and page numbers")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut pages = BTreeMap::new();
                while let Some(name) = map.next_key::<String>()? {
                    let page = page_number(&map.next_value::<Value>()?)
                        .ok_or_else(|| de::Error::custom("a page is a whole number from 1"))?;
                    if !is_name(&name) || pages.len() >= MAX_PAGINATORS {
                        return Err(de::Error::custom("that isn't a paginator"));
                    }
                    pages.insert(name, page);
                }
                Ok(Paginators(pages))
            }
        }

        deserializer.deserialize_map(Pages)
    }
}

/// What `#[component(pagination)]` turns the pages of: a [`Paginators`] itself, and nothing
/// that holds one. As a property of its own, the page can change its pages and not its names;
/// inside a `Box` or another type it is data like any other, which the page changes freely.
#[diagnostic::on_unimplemented(
    message = "`#[component(pagination)]` turns the pages of a `Paginators`, and `paginators` is a `{Self}`",
    label = "the property `paginators` has to be a `Paginators` itself",
    note = "inside another type, such as a `Box`, the page could add paginators of its own to it"
)]
pub trait IsPaginators: sealed::Sealed {
    /// The paginators.
    #[doc(hidden)]
    fn __paginators(&mut self) -> &mut Paginators;
}

impl IsPaginators for Paginators {
    fn __paginators(&mut self) -> &mut Paginators {
        self
    }
}

mod sealed {
    pub trait Sealed {}

    impl Sealed for super::Paginators {}
}

/// What `#[component(pagination)]` runs for `gotoPage`, `setPage`, `nextPage`, `previousPage`
/// and `resetPage`: the browser turns the pages of the paginators the component has.
///
/// It takes the property by its own type, so that a reference to a `Box<Paginators>` doesn't
/// pass for one to the `Paginators` inside.
///
/// # Errors
///
/// Fails with a `404` for a paginator the component doesn't have, and with a `400` for a page
/// that isn't a number.
pub fn paginate<P: IsPaginators>(
    paginators: &mut P,
    method: &str,
    args: &Args<'_>,
) -> laravel::Result<()> {
    let paginators = paginators.__paginators();
    let turns_to = matches!(method, "gotoPage" | "setPage");
    let name = match args.get(usize::from(turns_to), "pageName") {
        None | Some(Value::Null) => DEFAULT.to_owned(),
        Some(Value::String(name)) => name.clone(),
        Some(_) => return Err(refused(400, "a paginator's name is text")),
    };
    if !paginators.0.contains_key(&name) {
        return Err(refused(404, "the component has no paginator of that name"));
    }
    match method {
        "gotoPage" | "setPage" => {
            // As in PHP, which takes `(int) $page`: a number below 1 is page 1, and a fraction
            // is the whole number before it, as is numeric text...
            let page = match args.get(0, "page") {
                Some(Value::Number(number)) => match number.as_u64() {
                    Some(page) => page.max(1),
                    None => whole_page(number.as_f64())
                        .ok_or_else(|| refused(400, "a page is a number"))?,
                },
                Some(Value::String(text)) => match text.trim().parse::<i128>() {
                    Ok(page) => u64::try_from(page.max(1)).unwrap_or(MAX_PAGE),
                    Err(_) => whole_page(text.trim().parse::<f64>().ok())
                        .ok_or_else(|| refused(400, "a page is a number"))?,
                },
                _ => return Err(refused(400, "a page is a whole number")),
            };
            paginators.set_page(&name, page);
        }
        "nextPage" => paginators.next_page(&name),
        "previousPage" => paginators.previous_page(&name),
        _ => paginators.reset_page(&name),
    }
    Ok(())
}

/// The page of a number that isn't a whole one, as PHP's `(int)` reads it: the whole number
/// before it, at least 1, at most `MAX_PAGE`. `None` for what isn't a number.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is finite, at least 1 and at most MAX_PAGE when it is cast"
)]
fn whole_page(number: Option<f64>) -> Option<u64> {
    let number = number.filter(|number| number.is_finite())?;
    Some(number.trunc().clamp(1.0, MAX_PAGE as f64) as u64)
}

/// `livewire_links(paginator, page_name="page", view="livewire::pagination")`: the links of a
/// paginator, which turn the page with `wire:click`.
#[expect(
    clippy::needless_pass_by_value,
    reason = "MiniJinja passes arguments by value"
)]
pub(crate) fn links(paginator: TemplateValue, options: Kwargs) -> Result<TemplateValue, Error> {
    let page_name: Option<String> = options.get("page_name")?;
    let view: Option<String> = options.get("view")?;
    options.assert_all_used()?;
    let page_name = page_name.unwrap_or_else(|| DEFAULT.to_owned());
    if !is_name(&page_name) {
        return Err(Error::new(
            ErrorKind::InvalidOperation,
            "a paginator's name is 1 to 64 letters, digits, `_` and `-`",
        ));
    }
    let mut paginator = serde_json::to_value(&paginator).map_err(|error| {
        Error::new(
            ErrorKind::InvalidOperation,
            format!("`livewire_links()` takes a paginator: {error}"),
        )
    })?;
    whole_pages(&mut paginator);
    // A paginator that only knows whether another page follows has no numbered links...
    let default_view = if paginator.get("links").is_some() {
        "livewire::pagination"
    } else {
        "livewire::simple-pagination"
    };
    let mut data = serde_json::Map::new();
    data.insert("paginator".to_owned(), paginator);
    data.insert("page_name".to_owned(), Value::String(page_name));
    let html = laravel::view::view(view.unwrap_or_else(|| default_view.to_owned()), data)
        .render()
        .map_err(|error| Error::new(ErrorKind::InvalidOperation, error.to_string()))?;
    Ok(TemplateValue::from_safe_string(html.into_string()))
}

/// Leaves the links of `paginator` no page that isn't a whole number from 1: a view prints a
/// link's page into `wire:click`, which the browser runs as code. The framework's paginators
/// have numbers there; whatever else a view is given has none, and its link turns no page.
fn whole_pages(paginator: &mut Value) {
    let Some(links) = paginator.get_mut("links").and_then(Value::as_array_mut) else {
        return;
    };
    for link in links {
        if let Some(page) = link.get_mut("page") {
            *page = page_number(page).map_or(Value::Null, Value::from);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_page_that_isnt_whole_is_the_whole_number_before_it() {
        assert_eq!(whole_page(Some(2.5)), Some(2));
        assert_eq!(whole_page(Some(2.999)), Some(2));
        assert_eq!(whole_page(Some(0.5)), Some(1));
        assert_eq!(whole_page(Some(-3.7)), Some(1));
        assert_eq!(whole_page(Some(1e30)), Some(MAX_PAGE));
        assert_eq!(whole_page(Some(f64::NAN)), None);
        assert_eq!(whole_page(None), None);

        let mut paginators = Paginators::new();
        for (sent, page) in [
            (json!(2.5), 2),
            (json!("2.5"), 2),
            (json!("7"), 7),
            (json!(-2), 1),
            (json!(0), 1),
        ] {
            let sent = [sent];
            paginate(&mut paginators, "gotoPage", &Args::Positional(&sent)).unwrap();
            assert_eq!(paginators.current("page"), page, "{sent:?}");
        }
        let sent = [json!("two")];
        let error = paginate(&mut paginators, "gotoPage", &Args::Positional(&sent)).unwrap_err();
        assert_eq!(error.status(), 400);
    }

    #[test]
    fn pages_turn_and_stay_within_bounds() {
        let mut paginators = Paginators::new();
        assert_eq!(paginators.current("page"), 1);
        paginators.previous_page("page");
        assert_eq!(paginators.current("page"), 1);
        paginators.next_page("page");
        paginators.next_page("page");
        assert_eq!(paginators.current("page"), 3);
        paginators.set_page("page", u64::MAX);
        assert_eq!(paginators.current("page"), MAX_PAGE);
        paginators.set_page("comments", 4);
        paginators.reset_page("page");
        assert_eq!(
            serde_json::to_value(&paginators).unwrap(),
            json!({ "comments": 4, "page": 1 })
        );
        paginators.reset();
        assert_eq!(paginators.current("comments"), 1);
        // Outside a request, a new paginator starts on page 1.
        assert_eq!(paginators.page("orders"), 1);
        assert_eq!(
            paginators.names().collect::<Vec<_>>(),
            ["comments", "orders", "page"]
        );
    }

    #[test]
    fn what_the_browser_sends_back_is_checked() {
        let read = |value: Value| serde_json::from_value::<Paginators>(value);
        assert_eq!(read(json!({ "page": "3" })).unwrap().current("page"), 3);
        for bad in [
            json!({ "page": 0 }),
            json!({ "page": -1 }),
            json!({ "page": 1.5 }),
            json!({ "page": "x" }),
            json!({ "page": 4_294_967_296_u64 }),
            json!({ "pa ge": 1 }),
            json!({ "": 1 }),
            json!({ "<script>": 1 }),
            json!([1]),
        ] {
            assert!(read(bad.clone()).is_err(), "{bad}");
        }
        let many: serde_json::Map<String, Value> = (0..=MAX_PAGINATORS)
            .map(|index| (format!("p{index}"), json!(1)))
            .collect();
        assert!(read(Value::Object(many)).is_err());
        // Neither names nor numbers past the limits get in from Rust.
        let mut paginators = Paginators::named(["page", "no good", ""]);
        assert_eq!(paginators.names().collect::<Vec<_>>(), ["page"]);
        paginators.set_page("no good", 2);
        assert_eq!(paginators.current("no good"), 1);
    }

    #[test]
    fn links_keep_only_whole_page_numbers() {
        let mut paginator = json!({
            "last_page": 3,
            "links": [
                { "page": null },
                { "page": 2 },
                { "page": "3" },
                { "page": "alert(document.domain)" },
                { "page": "1); alert('x'); (" },
                { "page": 2.5 },
                { "page": -1 },
                { "page": 0 },
                { "page": [1] },
                { "page": { "valueOf": 1 } },
                { "label": "no page at all" },
            ],
        });
        whole_pages(&mut paginator);
        let pages: Vec<Value> = paginator["links"]
            .as_array()
            .unwrap()
            .iter()
            .map(|link| link.get("page").cloned().unwrap_or(Value::Null))
            .collect();
        let none = Value::Null;
        assert_eq!(
            pages,
            [
                none.clone(),
                json!(2),
                json!(3),
                none.clone(),
                none.clone(),
                none.clone(),
                none.clone(),
                none.clone(),
                none.clone(),
                none.clone(),
                none
            ]
        );
        // What has no list of links stays as it is.
        let mut simple = json!({ "next_page_url": "/orders?page=2", "links": "none" });
        whole_pages(&mut simple);
        assert_eq!(
            simple,
            json!({ "next_page_url": "/orders?page=2", "links": "none" })
        );
    }

    #[test]
    fn the_browser_turns_only_the_pages_a_component_has() {
        let mut paginators = Paginators::new();
        let call = |paginators: &mut Paginators, method: &str, params: Value| {
            let params = params.as_array().cloned().unwrap_or_default();
            paginate(paginators, method, &Args::Positional(&params))
                .map_err(|error| error.status().as_u16())
        };
        call(&mut paginators, "gotoPage", json!([5])).unwrap();
        assert_eq!(paginators.current("page"), 5);
        call(&mut paginators, "nextPage", json!(["page"])).unwrap();
        call(&mut paginators, "previousPage", json!([])).unwrap();
        call(&mut paginators, "setPage", json!(["-3", "page"])).unwrap();
        assert_eq!(paginators.current("page"), 1);
        call(&mut paginators, "setPage", json!([7, "page"])).unwrap();
        call(&mut paginators, "resetPage", json!([])).unwrap();
        assert_eq!(paginators.current("page"), 1);
        assert_eq!(
            call(&mut paginators, "gotoPage", json!([2, "other"])),
            Err(404)
        );
        assert_eq!(
            call(&mut paginators, "nextPage", json!([{ "a": 1 }])),
            Err(400)
        );
        assert_eq!(call(&mut paginators, "gotoPage", json!(["two"])), Err(400));
        assert_eq!(call(&mut paginators, "gotoPage", json!([])), Err(400));
        assert_eq!(paginators.names().count(), 1);
    }
}
