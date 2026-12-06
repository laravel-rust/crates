//! The elements that have a type of their own.

mod input;
mod select;
mod textarea;

use std::borrow::Cow;

pub use self::input::Input;
pub(crate) use self::select::Items;
pub use self::select::{IntoSelectItems, Optgroup, OptionElement, Select};
pub use self::textarea::Textarea;
use crate::IntoChildren;

/// What `autocomplete` is set to: `on`, `off`, or a token such as `email`.
///
/// You don't make one yourself. The `autocomplete` methods take `true`, `false` or text and
/// turn it into this.
///
/// ```
/// use laravel_html::Input;
///
/// assert_eq!(Input::new().autocomplete(true).to_string(), r#"<input autocomplete="on">"#);
/// assert_eq!(Input::new().autocomplete(false).to_string(), r#"<input autocomplete="off">"#);
/// assert_eq!(
///     Input::new().autocomplete("new-password").to_string(),
///     r#"<input autocomplete="new-password">"#
/// );
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Autocomplete(Cow<'static, str>);

impl Autocomplete {
    /// The attribute's value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<bool> for Autocomplete {
    fn from(on: bool) -> Self {
        Self(Cow::Borrowed(if on { "on" } else { "off" }))
    }
}

impl From<&str> for Autocomplete {
    fn from(token: &str) -> Self {
        Self(Cow::Owned(token.to_owned()))
    }
}

impl From<String> for Autocomplete {
    fn from(token: String) -> Self {
        Self(Cow::Owned(token))
    }
}

element_type! {
    /// A link, `<a>`.
    ///
    /// ```
    /// use laravel_html::A;
    ///
    /// let link = A::new().href("/docs").target("_blank").text("Read the docs");
    ///
    /// assert_eq!(link.to_string(), r#"<a href="/docs" target="_blank">Read the docs</a>"#);
    /// ```
    ///
    /// For a link to one of your routes, give `href` what
    /// [`route!`](https://laravel.com/rust/docs/urls#urls-for-routes) returns.
    A => "a"
}
base_methods!(A);
content_methods!(A);
element_traits!(A);
target_methods!(A);

impl A {
    /// Sets the address the link goes to.
    pub fn href(self, href: impl ToString) -> Self {
        self.attribute("href", href)
    }
}

element_type! {
    /// A `<button>`.
    ///
    /// ```
    /// use laravel_html::Button;
    ///
    /// let button = Button::new().type_("submit").name("action").value("save").text("Save");
    ///
    /// assert_eq!(
    ///     button.to_string(),
    ///     r#"<button type="submit" name="action" value="save">Save</button>"#
    /// );
    /// ```
    Button => "button"
}
base_methods!(Button);
content_methods!(Button);
element_traits!(Button);
disabled_methods!(Button);
value_methods!(Button);
name_methods!(Button);
type_methods!(Button);

element_type! {
    /// A `<div>`.
    ///
    /// ```
    /// use laravel_html::{Div, P};
    ///
    /// let card = Div::new().class("card").child(P::new().text("Hello"));
    ///
    /// assert_eq!(card.to_string(), r#"<div class="card"><p>Hello</p></div>"#);
    /// ```
    Div => "div"
}
base_methods!(Div);
content_methods!(Div);
element_traits!(Div);

element_type! {
    /// A `<fieldset>`, which groups fields under a caption.
    ///
    /// ```
    /// use laravel_html::{Fieldset, Input};
    ///
    /// let address = Fieldset::new()
    ///     .child(Input::new().name("city"))
    ///     .legend("Address");
    ///
    /// assert_eq!(
    ///     address.to_string(),
    ///     r#"<fieldset><legend>Address</legend><input name="city"></fieldset>"#
    /// );
    /// ```
    Fieldset => "fieldset"
}
base_methods!(Fieldset);
content_methods!(Fieldset);
element_traits!(Fieldset);
disabled_methods!(Fieldset);

impl Fieldset {
    /// Puts a `<legend>` before everything the fieldset holds.
    pub fn legend(self, contents: impl IntoChildren) -> Self {
        self.prepend_child(Legend::new().child(contents))
    }
}

element_type! {
    /// A field for choosing files, `<input type="file">`.
    ///
    /// ```
    /// use laravel_html::File;
    ///
    /// let photos = File::new().name("photos[]").accept_image().multiple().required();
    ///
    /// assert_eq!(
    ///     photos.to_string(),
    ///     r#"<input type="file" name="photos[]" accept="image/*" multiple required>"#
    /// );
    /// ```
    ///
    /// A browser sends files only from a form whose `enctype` is `multipart/form-data`, which
    /// [`Form::accepts_files`] sets.
    File => "input" ["type" = "file"]
}
base_methods!(File);
element_traits!(File);
autofocus_methods!(File);
disabled_methods!(File);
name_methods!(File);
required_methods!(File);

impl File {
    /// The value of `accept` for sound files.
    pub const ACCEPT_AUDIO: &'static str = "audio/*";
    /// The value of `accept` for videos.
    pub const ACCEPT_VIDEO: &'static str = "video/*";
    /// The value of `accept` for images.
    pub const ACCEPT_IMAGE: &'static str = "image/*";

    /// The kinds of file the field offers, as a media type such as `application/pdf` or a list
    /// of extensions such as `.csv,.xlsx`.
    pub fn accept(self, accept: impl ToString) -> Self {
        self.attribute("accept", accept)
    }

    /// Offers sound files.
    pub fn accept_audio(self) -> Self {
        self.accept(Self::ACCEPT_AUDIO)
    }

    /// Offers videos.
    pub fn accept_video(self) -> Self {
        self.accept(Self::ACCEPT_VIDEO)
    }

    /// Offers images.
    pub fn accept_image(self) -> Self {
        self.accept(Self::ACCEPT_IMAGE)
    }

    /// Lets the visitor choose several files.
    pub fn multiple(self) -> Self {
        self.flag("multiple")
    }
}

element_type! {
    /// A `<form>`.
    ///
    /// ```
    /// use laravel_html::{Button, Form, Input};
    ///
    /// let form = Form::new()
    ///     .method("GET")
    ///     .action("/search")
    ///     .child(Input::new().type_("search").name("q"))
    ///     .child(Button::new().text("Search"));
    ///
    /// assert_eq!(
    ///     form.to_string(),
    ///     r#"<form method="GET" action="/search"><input type="search" name="q"><button>Search</button></form>"#
    /// );
    /// ```
    ///
    /// A form made this way has only what you put in it. The builder's
    /// [`form`](crate::Builder::form) also adds the CSRF token, and the hidden `_method` field
    /// that `PUT`, `PATCH` and `DELETE` need.
    Form => "form"
}
base_methods!(Form);
content_methods!(Form);
element_traits!(Form);
autocomplete_methods!(Form);
name_methods!(Form);
target_methods!(Form);

impl Form {
    /// Sets the address the form is sent to.
    pub fn action(self, action: impl ToString) -> Self {
        self.attribute("action", action)
    }

    /// Sets the `method` attribute, which a browser reads as `GET` or `POST`.
    pub fn method(self, method: impl ToString) -> Self {
        self.attribute("method", method)
    }

    /// Turns off the browser's own checks of the fields.
    pub fn novalidate(self) -> Self {
        self.flag("novalidate")
    }

    /// Turns the browser's own checks off when the condition holds, and on when it doesn't.
    pub fn novalidate_if(self, condition: bool) -> Self {
        if condition {
            self.novalidate()
        } else {
            self.forget_attribute("novalidate")
        }
    }

    /// Lets the form send files, by setting `enctype` to `multipart/form-data`.
    pub fn accepts_files(self) -> Self {
        self.attribute("enctype", "multipart/form-data")
    }
}

element_type! {
    /// An `<i>`, which icon fonts use.
    ///
    /// ```
    /// use laravel_html::I;
    ///
    /// assert_eq!(I::new().class("fa fa-eye").to_string(), r#"<i class="fa fa-eye"></i>"#);
    /// ```
    I => "i"
}
base_methods!(I);
content_methods!(I);
element_traits!(I);

element_type! {
    /// An image, `<img>`.
    ///
    /// ```
    /// use laravel_html::Img;
    ///
    /// let logo = Img::new().src("/logo.svg").alt("Acme").loading("lazy");
    ///
    /// assert_eq!(logo.to_string(), r#"<img src="/logo.svg" alt="Acme" loading="lazy">"#);
    /// ```
    Img => "img"
}
base_methods!(Img);
element_traits!(Img);

impl Img {
    /// The text that stands in for the image. Give an empty text to an image that is only
    /// decoration.
    pub fn alt(self, alt: impl ToString) -> Self {
        self.attribute("alt", alt)
    }

    /// The address of the image.
    pub fn src(self, src: impl ToString) -> Self {
        self.attribute("src", src)
    }

    /// The image in several sizes, for the browser to choose from.
    pub fn srcset(self, srcset: impl ToString) -> Self {
        self.attribute("srcset", srcset)
    }

    /// When the browser loads the image: `lazy` or `eager`.
    pub fn loading(self, loading: impl ToString) -> Self {
        self.attribute("loading", loading)
    }

    /// How the image is requested from another site: `anonymous` or `use-credentials`.
    pub fn crossorigin(self, crossorigin: impl ToString) -> Self {
        self.attribute("crossorigin", crossorigin)
    }
}

element_type! {
    /// A `<label>`.
    ///
    /// ```
    /// use laravel_html::Label;
    ///
    /// let label = Label::new().for_("email").text("E-mail");
    ///
    /// assert_eq!(label.to_string(), r#"<label for="email">E-mail</label>"#);
    /// ```
    Label => "label"
}
base_methods!(Label);
content_methods!(Label);
element_traits!(Label);

impl Label {
    /// The `id` of the field the label belongs to. The builder gives each field its name as
    /// its `id`.
    pub fn for_(self, id: impl ToString) -> Self {
        self.attribute("for", id)
    }
}

element_type! {
    /// A `<legend>`, the caption of a [`Fieldset`].
    ///
    /// ```
    /// use laravel_html::Legend;
    ///
    /// assert_eq!(Legend::new().text("Address").to_string(), "<legend>Address</legend>");
    /// ```
    Legend => "legend"
}
base_methods!(Legend);
content_methods!(Legend);
element_traits!(Legend);

element_type! {
    /// A paragraph, `<p>`.
    ///
    /// ```
    /// use laravel_html::P;
    ///
    /// assert_eq!(P::new().text("1 < 2").to_string(), "<p>1 &lt; 2</p>");
    /// ```
    P => "p"
}
base_methods!(P);
content_methods!(P);
element_traits!(P);

element_type! {
    /// A `<span>`.
    ///
    /// ```
    /// use laravel_html::Span;
    ///
    /// let badge = Span::new().text("New").class("badge");
    ///
    /// assert_eq!(badge.to_string(), r#"<span class="badge">New</span>"#);
    /// ```
    Span => "span"
}
base_methods!(Span);
content_methods!(Span);
element_traits!(Span);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Element;

    #[test]
    fn a_link_has_an_address_and_a_target() {
        assert_eq!(A::new().to_string(), "<a></a>");
        assert_eq!(
            A::new().href("/a?b=1&c=2").text("Go").to_string(),
            r#"<a href="/a?b=1&amp;c=2">Go</a>"#
        );
        assert_eq!(
            A::new().target("_blank").to_string(),
            r#"<a target="_blank"></a>"#
        );
        assert_eq!(A::default(), A::new());
    }

    #[test]
    fn a_button_can_be_disabled_and_enabled_again() {
        assert_eq!(
            Button::new().disabled().to_string(),
            r#"<button disabled="disabled"></button>"#
        );
        assert_eq!(
            Button::new().disabled().disabled_if(false).to_string(),
            "<button></button>"
        );
        assert_eq!(
            Button::new().disabled_if(true).to_string(),
            r#"<button disabled="disabled"></button>"#
        );
    }

    #[test]
    fn a_fieldset_puts_its_legend_first() {
        let fieldset = Fieldset::new().child("fields").legend("Legend & more");

        assert_eq!(
            fieldset.to_string(),
            "<fieldset><legend>Legend &amp; more</legend>fields</fieldset>"
        );
        assert_eq!(
            Fieldset::new().disabled().to_string(),
            r#"<fieldset disabled="disabled"></fieldset>"#
        );
    }

    #[test]
    fn a_file_field_is_an_input_of_type_file() {
        assert_eq!(File::new().to_string(), r#"<input type="file">"#);
        assert_eq!(
            File::new().accept("application/pdf").to_string(),
            r#"<input type="file" accept="application/pdf">"#
        );
        assert_eq!(
            File::new().accept_audio().to_string(),
            r#"<input type="file" accept="audio/*">"#
        );
        assert_eq!(
            File::new().accept_video().to_string(),
            r#"<input type="file" accept="video/*">"#
        );
        assert_eq!(
            File::new().accept_image().to_string(),
            r#"<input type="file" accept="image/*">"#
        );
        assert_eq!(
            File::new().multiple().to_string(),
            r#"<input type="file" multiple>"#
        );
        assert_eq!(
            File::new()
                .name("cv")
                .autofocus()
                .required()
                .disabled()
                .to_string(),
            r#"<input type="file" name="cv" autofocus required disabled="disabled">"#
        );
        assert_eq!(
            File::new()
                .autofocus()
                .autofocus_if(false)
                .required()
                .required_if(false)
                .to_string(),
            r#"<input type="file">"#
        );
        assert!(File::new().is_void_element());
    }

    #[test]
    fn a_form_has_its_own_attributes() {
        let form = Form::new()
            .action("/upload")
            .method("POST")
            .accepts_files()
            .novalidate()
            .autocomplete(false)
            .name("upload")
            .target("_blank");

        assert_eq!(
            form.to_string(),
            r#"<form action="/upload" method="POST" enctype="multipart/form-data" novalidate autocomplete="off" name="upload" target="_blank"></form>"#
        );
        assert_eq!(
            Form::new().novalidate().novalidate_if(false).to_string(),
            "<form></form>"
        );
        assert_eq!(
            Form::new().novalidate_if(true).to_string(),
            "<form novalidate></form>"
        );
        assert_eq!(Form::new().open().as_str(), "<form>");
        assert_eq!(Form::new().close().as_str(), "</form>");
    }

    #[test]
    fn an_image_holds_nothing() {
        let image = Img::new()
            .src("/a.png")
            .alt("")
            .srcset("/a.png 1x, /a@2x.png 2x")
            .loading("lazy")
            .crossorigin("anonymous");

        assert_eq!(
            image.to_string(),
            r#"<img src="/a.png" alt srcset="/a.png 1x, /a@2x.png 2x" loading="lazy" crossorigin="anonymous">"#
        );
        assert!(image.is_void_element());
        assert_eq!(image.close().as_str(), "");
    }

    #[test]
    fn the_plain_elements_render_their_tags() {
        assert_eq!(Div::new().to_string(), "<div></div>");
        assert_eq!(I::new().to_string(), "<i></i>");
        assert_eq!(P::new().to_string(), "<p></p>");
        assert_eq!(Span::new().to_string(), "<span></span>");
        assert_eq!(Legend::new().to_string(), "<legend></legend>");
        assert_eq!(
            Label::new().for_("x").to_string(),
            r#"<label for="x"></label>"#
        );
        assert_eq!(Div::new().tag(), "div");
    }

    #[test]
    fn a_typed_element_becomes_a_generic_one() {
        let element: Element = Div::new().class("a").text("b").into();

        assert_eq!(element, Element::with_tag("div").class("a").text("b"));
    }

    #[test]
    fn autocomplete_is_on_off_or_a_token() {
        assert_eq!(Autocomplete::from(true).as_str(), "on");
        assert_eq!(Autocomplete::from(false).as_str(), "off");
        assert_eq!(Autocomplete::from("email").as_str(), "email");
        assert_eq!(Autocomplete::from(String::from("tel")).as_str(), "tel");
    }
}
