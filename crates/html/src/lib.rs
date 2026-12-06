#![doc = include_str!("../README.md")]

#[macro_use]
mod macros;

mod action;
mod attributes;
mod builder;
mod child;
mod datetime;
mod element;
mod elements;
mod escape;
mod provider;
mod source;
mod template;
mod values;

pub use self::action::IntoAction;
pub use self::attributes::{Attributes, IntoClasses, IntoStyle};
pub use self::builder::{Builder, HtmlBuilder, html};
pub use self::child::{Child, IntoChildren, raw};
pub use self::element::{Element, HtmlElement};
pub use self::elements::{
    A, Autocomplete, Button, Div, Fieldset, File, Form, I, Img, Input, IntoSelectItems, Label,
    Legend, Optgroup, OptionElement, P, Select, Span, Textarea,
};
pub use self::escape::escape;
pub use self::provider::HtmlServiceProvider;
pub use self::source::{Snapshot, Source};
pub use self::template::TemplateScope;
pub use self::values::IntoValues;
