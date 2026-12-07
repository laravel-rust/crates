//! Pages and components: what a test knows about a part of the application, in one place.

use crate::steps::Steps;

/// Selector shortcuts, such as `("@email", "input[name=email]")`.
pub type Elements = &'static [(&'static str, &'static str)];

/// A page of the application: where it is, how to tell the browser is on it, and shortcuts for
/// its selectors.
///
/// ```
/// use laravel_dusk::{Elements, Page, Steps};
///
/// pub struct Login;
///
/// impl Page for Login {
///     fn url(&self) -> String {
///         "/login".to_owned()
///     }
///
///     fn assert<'a>(&self, browser: Steps<'a>) -> Steps<'a> {
///         browser.assert_path_is(self.url())
///     }
///
///     fn elements(&self) -> Elements {
///         &[("@email", "input[name=email]"), ("@password", "input[name=password]")]
///     }
/// }
///
/// impl Login {
///     /// Sign in with the form on this page.
///     pub fn sign_in<'a>(browser: Steps<'a>, email: &str, password: &str) -> Steps<'a> {
///         browser.type_("@email", email).type_("@password", password).press("Log in")
///     }
/// }
/// ```
pub trait Page {
    /// The page's URL: a path on the application, or a whole URL.
    fn url(&self) -> String;

    /// The steps that check the browser is on this page. They run when a test visits the page
    /// with [`visit_page`](Steps::visit_page) or says it is on it with [`on`](Steps::on).
    fn assert<'a>(&self, browser: Steps<'a>) -> Steps<'a> {
        browser
    }

    /// Shortcuts for this page's selectors, used until the browser is on another page.
    fn elements(&self) -> Elements {
        &[]
    }
}

/// A part that several pages share, such as a date picker: its selector, how to tell it is
/// there, and shortcuts for the selectors inside it.
///
/// ```
/// use laravel_dusk::{Component, Elements, Steps};
///
/// pub struct DatePicker;
///
/// impl Component for DatePicker {
///     fn selector(&self) -> String {
///         ".date-picker".to_owned()
///     }
///
///     fn assert<'a>(&self, browser: Steps<'a>) -> Steps<'a> {
///         browser.assert_visible(self.selector())
///     }
///
///     fn elements(&self) -> Elements {
///         &[("@date-field", "input.datepicker-input"), ("@month-list", "div > div.datepicker-months")]
///     }
/// }
///
/// impl DatePicker {
///     /// Pick a month in the picker.
///     pub fn select_month<'a>(browser: Steps<'a>, month: &str) -> Steps<'a> {
///         browser.click("@date-field").within("@month-list", |list| list.click_link(month))
///     }
/// }
/// ```
pub trait Component {
    /// The selector of the component's element. Steps within the component look inside it.
    fn selector(&self) -> String;

    /// The steps that check the component is there. They run before the steps within it, from
    /// the scope around the component.
    fn assert<'a>(&self, browser: Steps<'a>) -> Steps<'a> {
        browser
    }

    /// Shortcuts for the selectors inside the component.
    fn elements(&self) -> Elements {
        &[]
    }
}
