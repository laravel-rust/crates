//! Escaping text for HTML.

/// Escapes text so that it's safe as an element's contents and inside a quoted attribute.
///
/// `&`, `<`, `>`, `"` and `'` become entities. Text that already holds an entity is escaped
/// again, so what a visitor sees is what the text says.
///
/// ```
/// assert_eq!(
///     laravel_html::escape(r#"<a href="/">Tom & Jerry's</a>"#),
///     "&lt;a href=&quot;/&quot;&gt;Tom &amp; Jerry&#039;s&lt;/a&gt;"
/// );
/// ```
#[must_use]
pub fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    escape_into(text, &mut escaped);

    escaped
}

/// Escapes text onto the end of markup.
pub(crate) fn escape_into(text: &str, markup: &mut String) {
    let mut start = 0;

    for (index, byte) in text.bytes().enumerate() {
        let entity = match byte {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#039;",
            _ => continue,
        };

        markup.push_str(&text[start..index]);
        markup.push_str(entity);
        start = index + 1;
    }

    markup.push_str(&text[start..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_five_special_characters_become_entities() {
        assert_eq!(escape("a & b"), "a &amp; b");
        assert_eq!(escape("<p>"), "&lt;p&gt;");
        assert_eq!(escape(r#"say "hi""#), "say &quot;hi&quot;");
        assert_eq!(escape("it's"), "it&#039;s");
    }

    #[test]
    fn other_text_is_left_as_it_is() {
        assert_eq!(escape("Zoë / café — 東京"), "Zoë / café — 東京");
        assert_eq!(escape(""), "");
    }

    #[test]
    fn an_entity_in_the_text_is_escaped_again() {
        assert_eq!(escape("&amp;"), "&amp;amp;");
    }
}
