//! The few things done to rendered HTML: attributes on a component's root element, and the
//! markers that hold a child component's place until it is mounted.

/// Escapes text for an attribute value in double quotes, as PHP's `htmlspecialchars` with
/// `ENT_QUOTES` does.
pub(crate) fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len() + text.len() / 8);
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#039;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// The position just after the root element's tag name, and the tag name. Whitespace and HTML
/// comments before the root element are skipped.
fn root(html: &str) -> Option<(usize, &str)> {
    let mut rest = html;
    let mut offset = 0;
    loop {
        let trimmed = rest.trim_start();
        offset += rest.len() - trimmed.len();
        rest = trimmed;
        if let Some(comment) = rest.strip_prefix("<!--") {
            let end = comment.find("-->")? + 4 + 3;
            offset += end;
            rest = &rest[end..];
            continue;
        }
        break;
    }
    let tag = rest.strip_prefix('<')?;
    let length = tag
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
        .count();
    if length == 0 || !tag.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    Some((offset + 1 + length, &tag[..length]))
}

/// The tag name of the root element, such as `div`.
pub(crate) fn root_tag(html: &str) -> Option<&str> {
    root(html).map(|(_, tag)| tag)
}

/// Adds attributes to the root element, right after its tag name, as Livewire does.
///
/// # Errors
///
/// Fails when the HTML doesn't start with an element.
pub(crate) fn with_root_attributes(
    html: &str,
    attributes: &[(&str, &str)],
) -> Result<String, MissingRoot> {
    let (position, _) = root(html).ok_or(MissingRoot)?;
    let mut inserted = String::new();
    for (name, value) in attributes {
        inserted.push(' ');
        inserted.push_str(name);
        inserted.push_str("=\"");
        inserted.push_str(&escape(value));
        inserted.push('"');
    }
    let mut result = String::with_capacity(html.len() + inserted.len());
    result.push_str(&html[..position]);
    result.push_str(&inserted);
    result.push_str(&html[position..]);
    Ok(result)
}

/// A component's view rendered something other than one root element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MissingRoot;

/// The marker that holds the place of child number `index` of a render.
/// Whether a browser sent to `url` stays on the web: a path or a relative URL, or an `http` or
/// `https` URL. livewire.js assigns a redirect to `window.location.href`, which runs a
/// `javascript:` URL in the page, so a redirect may not have any other scheme.
///
/// The URL is read as browsers read it: without tabs and line breaks anywhere, and without the
/// control characters and spaces around it.
pub(crate) fn is_safe_redirect(url: &str) -> bool {
    let cleaned: String = url
        .chars()
        .filter(|character| !matches!(character, '\t' | '\n' | '\r'))
        .collect();
    let cleaned = cleaned.trim_matches(|character: char| character <= ' ');
    if cleaned.is_empty() {
        return false;
    }
    // A scheme is letters, digits, `+`, `-` and `.` after a letter, ending at the first `:`. A
    // relative URL has a `/`, `?` or `#` before any `:`.
    let Some(colon) = cleaned.find(':') else {
        return true;
    };
    let scheme = &cleaned[..colon];
    let is_scheme = scheme
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && scheme.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        });
    if !is_scheme {
        return true;
    }
    scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
}

pub(crate) fn marker(nonce: &str, index: usize) -> String {
    format!("<!--livewire:{nonce}:{index}-->")
}

/// Inserts `head` before `</head>` and `body` before `</body>`, as Livewire's automatic asset
/// injection does. Returns `None` when the page isn't a whole HTML document.
pub(crate) fn inject(html: &str, head: &str, body: &str) -> Option<String> {
    if !contains_ignoring_case(html, "</html>") {
        return None;
    }
    let mut result = html.to_owned();
    if !head.is_empty() {
        match find_ignoring_case(&result, "</head>") {
            Some(position) => result.insert_str(position, head),
            None => {
                // No head: the styles go first in the body or document...
                let position = find_ignoring_case(&result, "<body")
                    .and_then(|start| result[start..].find('>').map(|end| start + end + 1))
                    .unwrap_or(0);
                result.insert_str(position, head);
            }
        }
    }
    if !body.is_empty() {
        let position = rfind_ignoring_case(&result, "</body>")
            .or_else(|| rfind_ignoring_case(&result, "</html>"))
            .unwrap_or(result.len());
        result.insert_str(position, body);
    }
    Some(result)
}

fn contains_ignoring_case(haystack: &str, needle: &str) -> bool {
    find_ignoring_case(haystack, needle).is_some()
}

fn find_ignoring_case(haystack: &str, needle: &str) -> Option<usize> {
    haystack
        .as_bytes()
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

fn rfind_ignoring_case(haystack: &str, needle: &str) -> Option<usize> {
    haystack
        .as_bytes()
        .windows(needle.len())
        .rposition(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_go_on_the_root_element() {
        let html = "\n  <!-- a counter -->\n  <div class=\"counter\"><span>1</span></div>";
        assert_eq!(
            with_root_attributes(
                html,
                &[("wire:id", "abc"), ("wire:effects", "{\"a\":\"<b>&'\"}")]
            )
            .unwrap(),
            "\n  <!-- a counter -->\n  <div wire:id=\"abc\" wire:effects=\"{&quot;a&quot;:&quot;&lt;b&gt;&amp;&#039;&quot;}\" class=\"counter\"><span>1</span></div>"
        );
        assert_eq!(root_tag("<my-widget>x</my-widget>"), Some("my-widget"));
        assert_eq!(root_tag("<tr><td></td></tr>"), Some("tr"));
    }

    #[test]
    fn views_without_a_root_element_are_refused() {
        for html in [
            "",
            "just text",
            "<!-- only a comment -->",
            "<!-- unclosed",
            "<1abc>",
            "< div>",
        ] {
            assert_eq!(
                with_root_attributes(html, &[("wire:id", "a")]),
                Err(MissingRoot),
                "{html:?}"
            );
        }
    }

    #[test]
    fn assets_go_in_the_head_and_at_the_end_of_the_body() {
        let page =
            "<!DOCTYPE html><html><HEAD><title>x</title></HEAD><body><p>hi</p></BODY></html>";
        assert_eq!(
            inject(page, "<style></style>", "<script></script>").unwrap(),
            "<!DOCTYPE html><html><HEAD><title>x</title><style></style></HEAD><body><p>hi</p><script></script></BODY></html>"
        );
        assert_eq!(
            inject(
                "<div>fragment</div>",
                "<style></style>",
                "<script></script>"
            ),
            None
        );
    }

    #[test]
    fn redirects_stay_on_the_web() {
        for safe in [
            "/posts",
            "posts?page=2",
            "?page=2",
            "#top",
            "https://example.com/a",
            "HTTP://example.com",
            "//example.com/path",
            "/a:b",
            "./javascript:alert(1)",
        ] {
            assert!(is_safe_redirect(safe), "{safe}");
        }
        for unsafe_url in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            " javascript:alert(1)",
            "\u{1}javascript:alert(1)",
            "java\tscript:alert(1)",
            "java\nscript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "vbscript:msgbox(1)",
            "file:///etc/passwd",
            "",
            "   ",
        ] {
            assert!(!is_safe_redirect(unsafe_url), "{unsafe_url:?}");
        }
    }
}
