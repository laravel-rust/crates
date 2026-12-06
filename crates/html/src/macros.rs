//! The methods that the elements share.
//!
//! Every element is its own type, so that an `<a>` has `href` and an `<input>` has
//! `placeholder`. The methods they have in common are written once here and given to each.

/// A typed element around the generic one.
macro_rules! element_type {
    (
        $(#[$meta:meta])*
        $name:ident => $tag:literal $([$($attribute:literal = $value:literal),+ $(,)?])?
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq)]
        #[must_use = "an element does nothing until it's rendered or put inside another element"]
        pub struct $name {
            pub(crate) element: $crate::Element,
        }

        impl $name {
            #[doc = concat!("Creates a `<", $tag, ">` with no attributes and nothing inside.")]
            pub fn new() -> Self {
                #[allow(unused_mut, reason = "only some elements start with attributes")]
                let mut element = $crate::Element::with_tag($tag);
                $($(element.attributes.set($attribute, String::from($value));)+)?

                Self { element }
            }

            pub(crate) fn map(
                mut self,
                change: impl FnOnce($crate::Element) -> $crate::Element,
            ) -> Self {
                self.element = change(self.element);
                self
            }

            pub(crate) const fn inner(&self) -> &$crate::Element {
                &self.element
            }

            pub(crate) fn finished(&self) -> std::borrow::Cow<'_, $crate::Element> {
                std::borrow::Cow::Borrowed(&self.element)
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl From<$name> for $crate::Element {
            fn from(element: $name) -> Self {
                element.element
            }
        }
    };
}

/// What every element converts into, and the traits it has.
macro_rules! element_traits {
    ($name:ident) => {
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.render().as_str())
            }
        }

        impl From<$name> for $crate::Child {
            fn from(element: $name) -> Self {
                $crate::Child::Element(element.into())
            }
        }

        impl $crate::IntoChildren for $name {
            fn into_children(self) -> Vec<$crate::Child> {
                vec![self.into()]
            }
        }

        impl From<$name> for laravel::view::Html {
            fn from(element: $name) -> Self {
                element.render()
            }
        }

        impl laravel::http::IntoResponse for $name {
            fn into_response(self) -> laravel::http::Response {
                self.render().into_response()
            }
        }

        impl $crate::HtmlElement for $name {
            fn render(&self) -> laravel::view::Html {
                $name::render(self)
            }

            fn open(&self) -> laravel::view::Html {
                $name::open(self)
            }

            fn close(&self) -> laravel::view::Html {
                $name::close(self)
            }
        }
    };
}

/// The methods every element has.
macro_rules! base_methods {
    ($name:ident) => {
        impl $name {
            /// Sets an attribute, replacing the value it had. The value is escaped when the
            /// element is rendered.
            ///
            /// Setting `class` adds classes instead, and an empty value writes the attribute's
            /// name alone. A name that can't be an attribute's name (one with a space, a
            /// quote, `<`, `>`, `/` or `=` in it) is left out.
            pub fn attribute(self, name: &str, value: impl ToString) -> Self {
                let value = value.to_string();

                self.map(|mut element| {
                    element.attributes.set(name, value);
                    element
                })
            }

            /// Sets an attribute that has no value, such as `hidden` or `itemscope`.
            pub fn flag(self, name: &str) -> Self {
                self.attribute(name, "")
            }

            /// Sets several attributes, from pairs of a name and a value.
            pub fn attributes<N: AsRef<str>, V: ToString>(
                self,
                attributes: impl IntoIterator<Item = (N, V)>,
            ) -> Self {
                let attributes: Vec<(String, String)> = attributes
                    .into_iter()
                    .map(|(name, value)| (name.as_ref().to_owned(), value.to_string()))
                    .collect();

                self.map(|mut element| {
                    for (name, value) in attributes {
                        element.attributes.set(&name, value);
                    }

                    element
                })
            }

            /// Removes an attribute. Removing `class` removes every class.
            pub fn forget_attribute(self, name: &str) -> Self {
                self.map(|mut element| {
                    element.attributes.remove(name);
                    element
                })
            }

            /// The value of an attribute, or `None` when it isn't set. `class` gives the
            /// classes joined by spaces.
            #[must_use]
            pub fn get_attribute(&self, name: &str) -> Option<String> {
                self.inner().attributes.get(name)
            }

            /// Whether an attribute is set.
            #[must_use]
            pub fn has_attribute(&self, name: &str) -> bool {
                self.inner().attributes.has(name)
            }

            /// Adds classes: one name, several names in one text, a list of names, or names
            /// with a switch, as in `class([("active", is_active)])`. A class that is already
            /// there isn't added twice.
            pub fn class(self, classes: impl $crate::IntoClasses) -> Self {
                let classes = classes.into_classes();

                self.map(|mut element| {
                    element.attributes.add_classes(classes);
                    element
                })
            }

            /// Adds classes. The same as [`class`](Self::class).
            pub fn add_class(self, classes: impl $crate::IntoClasses) -> Self {
                self.class(classes)
            }

            /// Sets the `id`, replacing the one it had.
            pub fn id(self, id: impl ToString) -> Self {
                self.attribute("id", id)
            }

            /// Sets the `style` attribute, from text or from pairs of a property and its
            /// value, as in `style([("color", "red"), ("margin", "0")])`.
            pub fn style(self, style: impl $crate::IntoStyle) -> Self {
                self.attribute("style", style.into_style())
            }

            /// Sets a `data-` attribute: `data("id", 7)` writes `data-id="7"`.
            pub fn data(self, name: &str, value: impl ToString) -> Self {
                self.attribute(&format!("data-{name}"), value)
            }

            /// Sets an `aria-` attribute: `aria("label", "Close")` writes `aria-label="Close"`.
            pub fn aria(self, name: &str, value: impl ToString) -> Self {
                self.attribute(&format!("aria-{name}"), value)
            }

            /// Sets an attribute when the condition holds.
            pub fn attribute_if(self, condition: bool, name: &str, value: impl ToString) -> Self {
                if condition {
                    self.attribute(name, value)
                } else {
                    self
                }
            }

            /// Sets an attribute unless the condition holds.
            pub fn attribute_unless(
                self,
                condition: bool,
                name: &str,
                value: impl ToString,
            ) -> Self {
                self.attribute_if(!condition, name, value)
            }

            /// Sets an attribute when there is a value for it.
            pub fn attribute_if_some(self, name: &str, value: Option<impl ToString>) -> Self {
                match value {
                    Some(value) => self.attribute(name, value),
                    None => self,
                }
            }

            /// Adds classes when the condition holds.
            pub fn class_if(self, condition: bool, classes: impl $crate::IntoClasses) -> Self {
                if condition { self.class(classes) } else { self }
            }

            /// Adds classes unless the condition holds.
            pub fn class_unless(self, condition: bool, classes: impl $crate::IntoClasses) -> Self {
                self.class_if(!condition, classes)
            }

            /// Changes the element when the condition holds: `when(is_admin, |element|
            /// element.class("admin"))`. Any other method can be made conditional this way.
            pub fn when(self, condition: bool, then: impl FnOnce(Self) -> Self) -> Self {
                if condition { then(self) } else { self }
            }

            /// Changes the element unless the condition holds.
            pub fn unless(self, condition: bool, then: impl FnOnce(Self) -> Self) -> Self {
                self.when(!condition, then)
            }

            /// Changes the element when there is a value, and hands the value to the closure:
            /// `when_some(user.avatar, |element, avatar| element.data("avatar", avatar))`.
            pub fn when_some<T>(
                self,
                value: Option<T>,
                then: impl FnOnce(Self, T) -> Self,
            ) -> Self {
                match value {
                    Some(value) => then(self, value),
                    None => self,
                }
            }

            /// The element's tag, such as `div`.
            #[must_use]
            pub fn tag(&self) -> &str {
                &self.inner().tag
            }

            /// Whether the element can't hold anything and has no end tag, as `<input>` and
            /// `<img>`.
            #[must_use]
            pub fn is_void_element(&self) -> bool {
                self.inner().is_void()
            }

            /// The start tag, followed by what the element holds. Together with
            /// [`close`](Self::close), it lets a template write its own markup inside the
            /// element, which is how a form is usually written.
            pub fn open(&self) -> laravel::view::Html {
                let mut markup = String::new();
                self.finished().write_open(&mut markup);

                laravel::view::Html::raw(markup)
            }

            /// The end tag, or nothing for an element that has none.
            pub fn close(&self) -> laravel::view::Html {
                let mut markup = String::new();
                self.finished().write_close(&mut markup);

                laravel::view::Html::raw(markup)
            }

            /// The whole element as markup, which a response sends as it is and a view takes
            /// with `with_html`. Formatting the element with `{}` writes the same markup.
            pub fn render(&self) -> laravel::view::Html {
                let mut markup = String::new();
                self.finished().write(&mut markup);

                laravel::view::Html::raw(markup)
            }
        }
    };
}

/// The methods of the elements that hold something.
macro_rules! content_methods {
    ($name:ident) => {
        impl $name {
            /// Adds to what the element holds: text (which is escaped), an element, markup
            /// from `raw(..)`, or several of them as a tuple, an array or a `Vec`.
            pub fn child(self, child: impl $crate::IntoChildren) -> Self {
                let children = child.into_children();

                self.map(|mut element| {
                    element.children.extend(children);
                    element
                })
            }

            /// Adds to what the element holds. The same as [`child`](Self::child).
            pub fn children(self, children: impl $crate::IntoChildren) -> Self {
                self.child(children)
            }

            /// Adds to what the element holds. The same as [`child`](Self::child).
            pub fn add_child(self, child: impl $crate::IntoChildren) -> Self {
                self.child(child)
            }

            /// Adds to what the element holds. The same as [`child`](Self::child).
            pub fn add_children(self, children: impl $crate::IntoChildren) -> Self {
                self.child(children)
            }

            /// Adds one child for each item of a list, made by the closure:
            /// `children_with(&posts, |post| html().p(&post.title))`.
            pub fn children_with<T, C: $crate::IntoChildren>(
                self,
                items: impl IntoIterator<Item = T>,
                mut child: impl FnMut(T) -> C,
            ) -> Self {
                let children: Vec<$crate::Child> = items
                    .into_iter()
                    .flat_map(|item| child(item).into_children())
                    .collect();

                self.child(children)
            }

            /// Adds to what the element holds when the condition holds.
            pub fn child_if(self, condition: bool, child: impl $crate::IntoChildren) -> Self {
                if condition { self.child(child) } else { self }
            }

            /// Replaces what the element holds.
            pub fn set_children(self, children: impl $crate::IntoChildren) -> Self {
                let children = children.into_children();

                self.map(|mut element| {
                    element.children = children;
                    element
                })
            }

            /// Adds before what the element already holds.
            pub fn prepend_child(self, child: impl $crate::IntoChildren) -> Self {
                let mut children = child.into_children();

                self.map(|mut element| {
                    children.append(&mut element.children);
                    element.children = children;
                    element
                })
            }

            /// Adds before what the element already holds. The same as
            /// [`prepend_child`](Self::prepend_child).
            pub fn prepend_children(self, children: impl $crate::IntoChildren) -> Self {
                self.prepend_child(children)
            }

            /// Replaces what the element holds with text, which is escaped.
            pub fn text(self, text: impl ToString) -> Self {
                self.set_children($crate::Child::Text(text.to_string()))
            }

            /// Replaces what the element holds with markup, which is written as it is. Use it
            /// only for markup you trust.
            pub fn html(self, markup: impl Into<String>) -> Self {
                self.set_children($crate::Child::Raw(markup.into()))
            }
        }
    };
}

macro_rules! autofocus_methods {
    ($name:ident) => {
        impl $name {
            /// Gives the element the focus when the page loads.
            pub fn autofocus(self) -> Self {
                self.flag("autofocus")
            }

            /// Sets `autofocus` when the condition holds, and removes it when it doesn't.
            pub fn autofocus_if(self, condition: bool) -> Self {
                if condition {
                    self.autofocus()
                } else {
                    self.forget_attribute("autofocus")
                }
            }
        }
    };
}

macro_rules! autocomplete_methods {
    ($name:ident) => {
        impl $name {
            /// Sets `autocomplete`: `true` is `on`, `false` is `off`, and text is the token
            /// you give, such as `"email"` or `"new-password"`.
            pub fn autocomplete(self, autocomplete: impl Into<$crate::Autocomplete>) -> Self {
                let value = autocomplete.into();

                self.attribute("autocomplete", value.as_str())
            }
        }
    };
}

macro_rules! disabled_methods {
    ($name:ident) => {
        impl $name {
            /// Disables the element.
            pub fn disabled(self) -> Self {
                self.attribute("disabled", "disabled")
            }

            /// Disables the element when the condition holds, and enables it when it doesn't.
            pub fn disabled_if(self, condition: bool) -> Self {
                if condition {
                    self.disabled()
                } else {
                    self.forget_attribute("disabled")
                }
            }
        }
    };
}

macro_rules! length_methods {
    ($name:ident) => {
        impl $name {
            /// The fewest characters the field accepts.
            pub fn minlength(self, minlength: usize) -> Self {
                self.attribute("minlength", minlength)
            }

            /// The most characters the field accepts.
            pub fn maxlength(self, maxlength: usize) -> Self {
                self.attribute("maxlength", maxlength)
            }
        }
    };
}

macro_rules! name_methods {
    ($name:ident) => {
        impl $name {
            /// Sets the `name`.
            pub fn name(self, name: impl ToString) -> Self {
                self.attribute("name", name)
            }
        }
    };
}

macro_rules! placeholder_methods {
    ($name:ident) => {
        impl $name {
            /// The hint shown while the field is empty.
            pub fn placeholder(self, placeholder: impl ToString) -> Self {
                self.attribute("placeholder", placeholder)
            }
        }
    };
}

macro_rules! readonly_methods {
    ($name:ident) => {
        impl $name {
            /// Makes the field read-only.
            pub fn readonly(self) -> Self {
                self.flag("readonly")
            }

            /// Makes the field read-only when the condition holds, and editable when it
            /// doesn't.
            pub fn readonly_if(self, condition: bool) -> Self {
                if condition {
                    self.readonly()
                } else {
                    self.forget_attribute("readonly")
                }
            }
        }
    };
}

macro_rules! required_methods {
    ($name:ident) => {
        impl $name {
            /// Makes the field required.
            pub fn required(self) -> Self {
                self.flag("required")
            }

            /// Makes the field required when the condition holds, and optional when it
            /// doesn't.
            pub fn required_if(self, condition: bool) -> Self {
                if condition {
                    self.required()
                } else {
                    self.forget_attribute("required")
                }
            }
        }
    };
}

macro_rules! target_methods {
    ($name:ident) => {
        impl $name {
            /// Sets the `target`, such as `_blank`.
            pub fn target(self, target: impl ToString) -> Self {
                self.attribute("target", target)
            }
        }
    };
}

macro_rules! type_methods {
    ($name:ident) => {
        impl $name {
            /// Sets the `type`.
            pub fn type_(self, type_: impl ToString) -> Self {
                self.attribute("type", type_)
            }
        }
    };
}

macro_rules! value_methods {
    ($name:ident) => {
        impl $name {
            /// Sets the `value`, whatever old input or the model say.
            pub fn value(self, value: impl ToString) -> Self {
                self.attribute("value", value)
            }
        }
    };
}
