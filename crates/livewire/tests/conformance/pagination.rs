//! `src/Features/SupportPagination/UnitTest.php`.
//!
//! PHP's `WithPagination` reads `?page=` by itself; here the component's `paginators` property is
//! `#[url]`, and a query is given its page with `.page(self.paginators.current("page"))`. A
//! component's `paginationView()` is the `view` of `livewire_links`.

use laravel::Application;
use laravel::pagination::{Paginator, SimplePaginator};
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Livewire, Paginators};

use crate::{Post, create};

fn empty() -> View {
    view("livewire.conformance.pagination.empty", data! {})
}

#[derive(Debug, Default, Component)]
pub struct ComponentWithPaginationStub {
    #[url]
    pub paginators: Paginators,
}

#[component(name = "conformance.pagination.with-pagination", pagination)]
impl ComponentWithPaginationStub {
    fn render(&self) -> View {
        empty()
    }
}

#[laravel::test(app = create)]
async fn test_can_navigate_to_previous_page(app: Application) {
    let mut component = Livewire::test::<ComponentWithPaginationStub>(&app).await;
    component.set("paginators.page", 2).await.assert_ok();
    component
        .call("previousPage", ())
        .await
        .assert_set("paginators.page", 1);
}

#[laravel::test(app = create)]
async fn test_can_navigate_to_next_page(app: Application) {
    Livewire::test::<ComponentWithPaginationStub>(&app)
        .await
        .call("nextPage", ())
        .await
        .assert_set("paginators.page", 2);
}

#[laravel::test(app = create)]
async fn test_can_navigate_to_specific_page(app: Application) {
    Livewire::test::<ComponentWithPaginationStub>(&app)
        .await
        .call("gotoPage", 5)
        .await
        .assert_set("paginators.page", 5);
}

#[laravel::test(app = create)]
async fn test_previous_page_cannot_be_less_than_one(app: Application) {
    Livewire::test::<ComponentWithPaginationStub>(&app)
        .await
        .call("previousPage", ())
        .await
        .assert_set("paginators.page", 1);
}

#[derive(Debug, Default, Component)]
pub struct NextPageOnMount {
    #[url]
    pub paginators: Paginators,
}

#[component(name = "conformance.pagination.next-page-on-mount", pagination)]
impl NextPageOnMount {
    fn mount(&mut self) {
        self.paginators.next_page("page");
    }

    fn render(&self) -> View {
        empty()
    }
}

#[laravel::test(app = create)]
async fn test_next_page_uses_current_page_when_not_yet_initialized(app: Application) {
    Livewire::test::<NextPageOnMount>(&app)
        .with_query("page", 3)
        .await
        .assert_set("paginators.page", 4);
}

#[derive(Debug, Default, Component)]
pub struct PreviousPageOnMount {
    #[url]
    pub paginators: Paginators,
}

#[component(name = "conformance.pagination.previous-page-on-mount", pagination)]
impl PreviousPageOnMount {
    fn mount(&mut self) {
        self.paginators.previous_page("page");
    }

    fn render(&self) -> View {
        empty()
    }
}

#[laravel::test(app = create)]
async fn test_previous_page_uses_current_page_when_not_yet_initialized(app: Application) {
    Livewire::test::<PreviousPageOnMount>(&app)
        .with_query("page", 3)
        .await
        .assert_set("paginators.page", 2);
}

#[laravel::test(app = create)]
#[ignore = "LW-7: a page of 2.5 turns to page 1"]
async fn test_double_page_value_should_be_casted_to_int(app: Application) {
    Livewire::test::<ComponentWithPaginationStub>(&app)
        .await
        .call("gotoPage", 2.5)
        .await
        .assert_ok()
        .assert_set("paginators.page", 2);
}

#[derive(Debug, Default, Component)]
pub struct CustomLinksTheme {
    #[url]
    pub paginators: Paginators,
}

#[component(name = "conformance.pagination.custom-links-theme", pagination)]
impl CustomLinksTheme {
    #[computed]
    async fn posts(&self) -> laravel::Result<Paginator<Post>> {
        Post::query()
            .order_by(Post::id)
            .paginate(15)
            .page(self.paginators.current("page"))
            .await
    }

    fn render(&self) -> View {
        view("livewire.conformance.pagination.custom-links", data! {})
    }
}

#[laravel::test(app = create)]
async fn test_can_set_a_custom_links_theme_in_component(app: Application) {
    Livewire::test::<CustomLinksTheme>(&app)
        .await
        .assert_see("Custom pagination theme");
}

#[derive(Debug, Default, Component)]
pub struct CustomSimpleLinksTheme {
    #[url]
    pub paginators: Paginators,
}

#[component(name = "conformance.pagination.custom-simple-links-theme", pagination)]
impl CustomSimpleLinksTheme {
    #[computed]
    async fn posts(&self) -> laravel::Result<SimplePaginator<Post>> {
        Post::query()
            .order_by(Post::id)
            .simple_paginate(15)
            .page(self.paginators.current("page"))
            .await
    }

    fn render(&self) -> View {
        view(
            "livewire.conformance.pagination.custom-simple-links",
            data! {},
        )
    }
}

#[laravel::test(app = create)]
async fn test_can_set_a_custom_simple_links_theme_in_component(app: Application) {
    Livewire::test::<CustomSimpleLinksTheme>(&app)
        .await
        .assert_see("Custom simple pagination theme");
}

#[derive(Debug, Default, Component)]
pub struct ComponentExposingResolvedPageStub {
    #[url]
    pub paginators: Paginators,
}

#[component(name = "conformance.pagination.exposing-resolved-page", pagination)]
impl ComponentExposingResolvedPageStub {
    /// The paginator's page is the one the component gives it, `getPage()` in PHP.
    #[computed]
    async fn posts(&self) -> laravel::Result<Paginator<Post>> {
        Post::query()
            .order_by(Post::id)
            .paginate(15)
            .page(self.paginators.current("page"))
            .await
    }

    fn render(&self) -> View {
        view("livewire.conformance.pagination.resolved", data! {})
    }
}

#[laravel::test(app = create)]
async fn test_invalid_page_query_string_falls_back_to_first_page(app: Application) {
    for value in ["12123123123213123123213", "not-a-number", "0", "-3"] {
        Livewire::test::<ComponentExposingResolvedPageStub>(&app)
            .with_query("page", value)
            .await
            .assert_ok()
            .assert_see("resolved:1")
            .assert_set("paginators.page", 1);
    }
}

#[laravel::test(app = create)]
async fn test_valid_page_query_string_resolves_to_int(app: Application) {
    Livewire::test::<ComponentExposingResolvedPageStub>(&app)
        .with_query("page", "3")
        .await
        .assert_ok()
        .assert_see("resolved:3")
        .assert_set("paginators.page", 3);
}

#[laravel::test(app = create)]
async fn test_calling_pagination_get_page_before_paginate_method_resolve_the_correct_page_number_in_first_visit_or_after_reload(
    app: Application,
) {
    let mut component = Livewire::test::<ComponentExposingResolvedPageStub>(&app)
        .with_query("page", 5)
        .await;
    component
        .assert_see("resolved:5")
        .assert_set("paginators.page", 5);
    component
        .call("gotoPage", 3)
        .await
        .assert_see("resolved:3")
        .assert_set("paginators.page", 3);
}
