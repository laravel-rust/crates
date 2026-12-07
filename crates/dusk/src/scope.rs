//! Where in the page a step looks: the selectors it is within, the shortcuts of the
//! components it is in, and the iframes it is inside.

use std::sync::Arc;

/// An iframe a scope is inside, by its selector in the document around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Frame {
    /// The selector as the test wrote it.
    pub(crate) raw: String,
    /// The scope around the iframe, which the selector is formatted in.
    pub(crate) outer: Scope,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Inner {
    /// The selectors this scope is within, outermost first. Empty for the whole page.
    prefix: Vec<String>,
    /// Whether the prefix starts at the page's body rather than at the outer scope.
    elsewhere: Option<String>,
    /// The shortcuts of the components this scope is within, innermost first.
    elements: Vec<(String, String)>,
    /// The iframes this scope is inside, outermost first.
    frames: Vec<Frame>,
}

/// Where a step looks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Scope(Arc<Inner>);

impl Scope {
    /// This scope, within `selector`.
    pub(crate) fn within(&self, selector: &str) -> Self {
        let mut inner = (*self.0).clone();
        inner.prefix.push(selector.to_owned());
        Self(Arc::new(inner))
    }

    /// This scope, within a component's selector, with the component's shortcuts.
    pub(crate) fn component(&self, selector: &str, elements: Vec<(String, String)>) -> Self {
        let mut inner = (*self.0).clone();
        inner.prefix.push(selector.to_owned());
        let mut shortcuts = elements;
        shortcuts.extend(inner.elements);
        inner.elements = shortcuts;
        Self(Arc::new(inner))
    }

    /// A scope that starts again at the page's body, within `selector`.
    pub(crate) fn elsewhere(&self, selector: &str) -> Self {
        Self(Arc::new(Inner {
            prefix: Vec::new(),
            elsewhere: Some(selector.to_owned()),
            elements: Vec::new(),
            frames: self.0.frames.clone(),
        }))
    }

    /// A scope inside the iframe `selector` matches, at the iframe's body.
    pub(crate) fn frame(&self, selector: &str) -> Self {
        let mut frames = self.0.frames.clone();
        frames.push(Frame {
            raw: selector.to_owned(),
            outer: self.clone(),
        });
        Self(Arc::new(Inner {
            frames,
            ..Inner::default()
        }))
    }

    /// The iframes this scope is inside, outermost first.
    pub(crate) fn frames(&self) -> &[Frame] {
        &self.0.frames
    }

    /// The shortcuts that apply here: the components' first, then `page`'s.
    fn shortcuts<'a>(&'a self, page: &'a [(String, String)]) -> Vec<&'a (String, String)> {
        let mut shortcuts: Vec<&(String, String)> = Vec::new();
        for shortcut in self.0.elements.iter().chain(page) {
            if !shortcuts.iter().any(|known| known.0 == shortcut.0) {
                shortcuts.push(shortcut);
            }
        }
        // Longer shortcuts first, so `@email-confirmation` isn't taken for `@email`.
        shortcuts.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
        shortcuts
    }

    /// `selector` with the shortcuts applied, and `@name` turned into `[attribute="name"]`
    /// when no shortcut matched, as Dusk's element resolver does.
    fn expand(&self, selector: &str, page: &[(String, String)], attribute: &str) -> String {
        let mut expanded = selector.to_owned();
        for (name, replacement) in self.shortcuts(page) {
            if !name.is_empty() {
                expanded = expanded.replace(name.as_str(), replacement);
            }
        }
        if expanded.starts_with('@') && expanded == selector {
            expanded = dusk_selectors(&expanded, attribute);
        }
        expanded
    }

    /// The CSS selector of the scope's own element, such as `body .modal`.
    pub(crate) fn root(&self, page: &[(String, String)], attribute: &str) -> String {
        let mut root = match &self.0.elsewhere {
            Some(selector) => format!("body {selector}"),
            None => "body".to_owned(),
        };
        for level in &self.0.prefix {
            let level = self.expand(level, page, attribute);
            root = format!("{root} {level}").trim().to_owned();
        }
        root
    }

    /// `selector` as CSS for this scope: shortcuts applied, `@name` expanded, and the scope's
    /// selectors in front.
    pub(crate) fn format(
        &self,
        selector: &str,
        page: &[(String, String)],
        attribute: &str,
    ) -> String {
        let root = self.root(page, attribute);
        let selector = self.expand(selector, page, attribute);
        format!("{root} {selector}").trim().to_owned()
    }
}

/// Every `@name` in `selector` as `[attribute="name"]`.
fn dusk_selectors(selector: &str, attribute: &str) -> String {
    let mut expanded = String::with_capacity(selector.len() + 16);
    let mut characters = selector.chars().peekable();

    while let Some(character) = characters.next() {
        if character != '@' {
            expanded.push(character);
            continue;
        }
        let mut name = String::new();
        while let Some(&next) = characters.peek() {
            if next.is_whitespace() || next == ')' {
                break;
            }
            name.push(next);
            characters.next();
        }
        if name.is_empty() {
            expanded.push('@');
        } else {
            expanded.push_str(&format!("[{attribute}=\"{name}\"]"));
        }
    }

    expanded
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Vec<(String, String)> {
        vec![
            ("@email".to_owned(), "input[name=email]".to_owned()),
            (
                "@email-confirmation".to_owned(),
                "input[name=email_confirmation]".to_owned(),
            ),
        ]
    }

    #[test]
    fn dusk_selectors_find_the_dusk_attribute() {
        let scope = Scope::default();

        assert_eq!(
            scope.format("@login-button", &[], "dusk"),
            "body [dusk=\"login-button\"]"
        );
        assert_eq!(
            scope.format("@form @submit", &[], "data-dusk"),
            "body [data-dusk=\"form\"] [data-dusk=\"submit\"]"
        );
        assert_eq!(scope.format(".nav a", &[], "dusk"), "body .nav a");
        assert_eq!(scope.format("", &[], "dusk"), "body");
    }

    #[test]
    fn shortcuts_win_over_dusk_selectors_and_longer_ones_first() {
        let scope = Scope::default();

        assert_eq!(
            scope.format("@email", &page(), "dusk"),
            "body input[name=email]"
        );
        assert_eq!(
            scope.format("@email-confirmation", &page(), "dusk"),
            "body input[name=email_confirmation]"
        );
    }

    #[test]
    fn scopes_put_their_selectors_in_front() {
        let scope = Scope::default().within(".modal").within("@form");

        assert_eq!(
            scope.format("button", &[], "dusk"),
            "body .modal [dusk=\"form\"] button"
        );
        assert_eq!(scope.root(&[], "dusk"), "body .modal [dusk=\"form\"]");
        assert_eq!(
            scope.elsewhere(".flash").format("p", &[], "dusk"),
            "body .flash p"
        );
    }

    #[test]
    fn components_bring_their_shortcuts() {
        let scope = Scope::default().component(
            ".date-picker",
            vec![(
                "@date-field".to_owned(),
                "input.datepicker-input".to_owned(),
            )],
        );

        assert_eq!(
            scope.format("@date-field", &page(), "dusk"),
            "body .date-picker input.datepicker-input"
        );
        assert_eq!(
            scope.format("@email", &page(), "dusk"),
            "body .date-picker input[name=email]"
        );
    }

    #[test]
    fn frames_start_again_at_the_body() {
        let scope = Scope::default().within(".modal").frame("iframe");

        assert_eq!(scope.format("p", &[], "dusk"), "body p");
        assert_eq!(scope.frames().len(), 1);
        let frame = &scope.frames()[0];
        assert_eq!(
            frame.outer.format(&frame.raw, &[], "dusk"),
            "body .modal iframe"
        );
    }
}
