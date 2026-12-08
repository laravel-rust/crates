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

/// Elements that have no closing tag.
const VOID_ELEMENTS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Elements whose content is text, where a `<` starts no tag.
const TEXT_ELEMENTS: [&str; 4] = ["script", "style", "textarea", "title"];

/// How many elements stand at the top of `html`, `<script>` elements aside, as Livewire counts
/// them to warn about a view with more than one root element. Comments, a doctype and text don't
/// count. A closing tag closes the innermost open element of its name, and one that closes none
/// is passed over, as browsers do.
pub(crate) fn root_elements(html: &str) -> usize {
    let mut open: Vec<String> = Vec::new();
    let mut count = 0;
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        rest = &rest[start..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            rest = rest.find('>').map_or("", |end| &rest[end + 1..]);
            continue;
        }
        let closing = rest.starts_with("</");
        let name: String = rest[if closing { 2 } else { 1 }..]
            .chars()
            .take_while(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | ':')
            })
            .collect::<String>()
            .to_ascii_lowercase();
        if !name.starts_with(|character: char| character.is_ascii_alphabetic()) {
            rest = &rest[1..];
            continue;
        }
        let Some(end) = tag_end(rest) else {
            break;
        };
        let self_closing = rest[..end - 1].ends_with('/');
        rest = &rest[end..];
        if closing {
            if let Some(index) = open.iter().rposition(|element| *element == name) {
                open.truncate(index);
            }
            continue;
        }
        if open.is_empty() && name != "script" {
            count += 1;
        }
        if self_closing || VOID_ELEMENTS.contains(&name.as_str()) {
            continue;
        }
        if TEXT_ELEMENTS.contains(&name.as_str()) {
            let closing_tag = format!("</{name}");
            let lowercase = rest.to_ascii_lowercase();
            rest = lowercase.find(&closing_tag).map_or("", |end| &rest[end..]);
        }
        open.push(name);
    }
    count
}

/// The position just after the `>` that ends the tag at the start of `html`, past quoted
/// attribute values, which may hold a `>`.
fn tag_end(html: &str) -> Option<usize> {
    let mut quote = None;
    for (index, character) in html.char_indices() {
        match (quote, character) {
            (None, '"' | '\'') => quote = Some(character),
            (Some(open), _) if open == character => quote = None,
            (None, '>') => return Some(index + 1),
            _ => {}
        }
    }
    None
}

pub(crate) fn marker(nonce: &str, index: usize) -> String {
    format!("<!--livewire:{nonce}:{index}-->")
}

/// Inserts `head` and `body` as Livewire's automatic asset injection does. On a page with a
/// `</head>` and a `</body>`, the styles go right before the first `</head>` and the script right
/// before the last `</body>`. On a page without both, the styles go right after the `<html ..>`
/// tag and the script right before `</html>`, so nothing ever comes before a doctype. Tags are
/// found whatever their case and the whitespace inside them, as in `</body\n  >`. Returns `None`
/// when the page isn't a whole HTML document.
pub(crate) fn inject(html: &str, head: &str, body: &str) -> Option<String> {
    let html_end = closing_tag(html, "html", Pick::Last)?;
    let (head_at, body_at) = match (
        closing_tag(html, "head", Pick::First),
        closing_tag(html, "body", Pick::Last),
    ) {
        (Some(head_at), Some(body_at)) if head_at <= body_at => (head_at, body_at),
        _ => (
            opening_tag_end(html, "html")
                .filter(|start| *start <= html_end)
                .unwrap_or(html_end),
            html_end,
        ),
    };
    let mut result = String::with_capacity(html.len() + head.len() + body.len());
    result.push_str(&html[..head_at]);
    result.push_str(head);
    result.push_str(&html[head_at..body_at]);
    result.push_str(body);
    result.push_str(&html[body_at..]);
    Some(result)
}

/// Which of the matching tags of a page.
#[derive(Debug, Clone, Copy)]
enum Pick {
    First,
    Last,
}

fn skip_whitespace(text: &str) -> &str {
    text.trim_start_matches(|character: char| character.is_ascii_whitespace())
}

/// Where a closing tag such as `</body>` starts: `<`, `/` and the name in any case, with
/// whitespace around the `/` and before the `>`, as Livewire's `<\s*\/\s*body\s*>` finds it.
fn closing_tag(html: &str, name: &str, pick: Pick) -> Option<usize> {
    let closes = |start: usize| {
        let Some(rest) = skip_whitespace(&html[start + 1..]).strip_prefix('/') else {
            return false;
        };
        let rest = skip_whitespace(rest);
        rest.get(..name.len())
            .is_some_and(|tag| tag.eq_ignore_ascii_case(name))
            && skip_whitespace(&rest[name.len()..]).starts_with('>')
    };
    let mut starts = html.match_indices('<').map(|(start, _)| start);
    match pick {
        Pick::First => starts.find(|start| closes(*start)),
        Pick::Last => starts.rfind(|start| closes(*start)),
    }
}

/// The position right after the first opening tag of `name`, such as `<html lang="en">`, past
/// quoted attribute values, which may hold a `>`.
fn opening_tag_end(html: &str, name: &str) -> Option<usize> {
    html.match_indices('<').find_map(|(start, _)| {
        let rest = skip_whitespace(&html[start + 1..]);
        let tag = html.len() - rest.len();
        let is_name = rest
            .get(..name.len())
            .is_some_and(|text| text.eq_ignore_ascii_case(name));
        let ends_name = rest[name.len().min(rest.len())..]
            .chars()
            .next()
            .is_some_and(|next| next == '>' || next == '/' || next.is_ascii_whitespace());
        if !is_name || !ends_name {
            return None;
        }
        // Past quoted attribute values, which may hold a `>`...
        tag_end(&html[tag..]).map(|end| tag + end)
    })
}

/// The most characters of a download's name.
const MAX_FILE_NAME: usize = 150;

/// The name a browser may save a download under: the last part of a path, without control
/// characters, line breaks and the characters that file systems, shells and HTML give a
/// meaning, at most 150 characters, and never empty or made of dots alone. A name that Windows
/// reads as a device, such as `CON` or `nul.txt`, gets an underscore in front.
pub(crate) fn file_name(name: &str) -> String {
    fn trimmed(name: &str) -> &str {
        name.trim_matches(|character: char| character == '.' || character.is_whitespace())
    }

    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = last
        .chars()
        .filter(|character| {
            !character.is_control()
                && !matches!(
                    character,
                    '"' | '\'' | '<' | '>' | ':' | '|' | '?' | '*' | '&' | ';' | '`' | '$'
                        // Marks that hide or reverse what follows...
                        | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}' | '\u{feff}'
                        // The line and the paragraph separator, which end a line where a
                        // name is printed, as in a script or a log...
                        | '\u{2028}' | '\u{2029}'
                )
        })
        .take(MAX_FILE_NAME)
        .collect();
    let mut safe = trimmed(&cleaned).to_owned();
    if is_windows_device(&safe) {
        safe.insert(0, '_');
        // The underscore may be one character too many...
        if safe.chars().count() > MAX_FILE_NAME {
            let cut: String = safe.chars().take(MAX_FILE_NAME).collect();
            safe = trimmed(&cut).to_owned();
        }
    }
    if safe.is_empty() {
        "download".to_owned()
    } else {
        safe
    }
}

/// Whether Windows opens a device for `name` and not a file: `CON`, `PRN`, `AUX`, `NUL`, and
/// `COM` or `LPT` with one digit, in any case, alone or in front of an extension, as in
/// `nul.tar.gz`.
fn is_windows_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|port| {
            stem.strip_prefix(port).is_some_and(|number| {
                let mut digits = number.chars();
                // Windows counts the superscript digits of Latin-1 too...
                matches!(
                    (digits.next(), digits.next()),
                    (Some('0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None)
                )
            })
        })
}

/// `value` when it is a media type, as `type/subtype` with an optional `charset`, in lowercase;
/// `application/octet-stream` otherwise.
pub(crate) fn media_type(value: &str) -> String {
    fn token(text: &str) -> bool {
        !text.is_empty()
            && text.len() <= 64
            && text.chars().all(|character| {
                character.is_ascii_alphanumeric() || "!#$&^_.+-".contains(character)
            })
    }
    let value = value.trim().to_ascii_lowercase();
    let (essence, parameter) = match value.split_once(';') {
        Some((essence, parameter)) => (essence.trim(), Some(parameter.trim())),
        None => (value.as_str(), None),
    };
    let well_formed = essence
        .split_once('/')
        .is_some_and(|(kind, subtype)| token(kind) && token(subtype))
        && parameter.is_none_or(|parameter| {
            parameter.strip_prefix("charset=").is_some_and(|charset| {
                token(charset) && !charset.contains(['!', '#', '$', '&', '^'])
            })
        });
    if well_formed {
        match parameter {
            Some(parameter) => format!("{essence}; {parameter}"),
            None => essence.to_owned(),
        }
    } else {
        "application/octet-stream".to_owned()
    }
}

/// `bytes` in base64, with padding, as the browser's `atob` reads it.
pub(crate) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for position in 0..4 {
            if position <= chunk.len() {
                let index = (group >> (18 - 6 * position)) & 0x3f;
                encoded.push(char::from(ALPHABET[index as usize]));
            } else {
                encoded.push('=');
            }
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_elements_are_counted_as_livewire_counts_them() {
        for (html, count) in [
            ("<div>One</div>", 1),
            ("  <!-- a comment -->\n<div>One</div>\n", 1),
            ("<div>First</div>\n\n<div>Second</div>", 2),
            ("<div>First</div>\n<script>let a = '<div>';</script>", 1),
            ("<div><p>a<p>b</div><div></div>", 2),
            ("<div title=\"a > b\"><br><img src=x></div>", 1),
            ("<div><svg><path d=\"M0\"/></svg></div>", 1),
            ("<div></span></div>", 1),
            ("<div><textarea><div></textarea></div>", 1),
            ("<div><!--[if BLOCK]><![endif]--></div>", 1),
            ("<div>a < b, 1 <2</div>", 1),
            ("text only", 0),
            ("<input><input>", 2),
        ] {
            assert_eq!(root_elements(html), count, "{html}");
        }
    }

    #[test]
    fn a_file_name_has_no_line_separator_and_names_no_windows_device() {
        assert_eq!(file_name("line\u{2028}para\u{2029}.txt"), "linepara.txt");
        assert_eq!(file_name("\u{2028}\u{2029}"), "download");
        for (given, sent) in [
            ("CON", "_CON"),
            ("con", "_con"),
            ("Prn.txt", "_Prn.txt"),
            ("aux.tar.gz", "_aux.tar.gz"),
            ("NUL", "_NUL"),
            ("nul .txt", "_nul .txt"),
            ("  nul.  ", "_nul"),
            ("COM1", "_COM1"),
            ("com9.log", "_com9.log"),
            ("LPT1", "_LPT1"),
            ("lpt9.prn", "_lpt9.prn"),
            ("COM0", "_COM0"),
            ("COM\u{b9}", "_COM\u{b9}"),
            ("lpt\u{b3}.txt", "_lpt\u{b3}.txt"),
            // What is left once the characters without a place in a name are gone...
            ("CON:", "_CON"),
            ("<NUL>", "_NUL"),
            ("C:\\temp\\AUX", "_AUX"),
            ("a/b/con.csv", "_con.csv"),
            // These are files to Windows...
            ("CONSOLE", "CONSOLE"),
            ("con1", "con1"),
            ("COM10", "COM10"),
            ("COM", "COM"),
            ("LPT.txt", "LPT.txt"),
            ("null", "null"),
            ("my.con", "my.con"),
            ("_CON", "_CON"),
            ("icon.png", "icon.png"),
        ] {
            assert_eq!(file_name(given), sent, "{given:?}");
        }
        // The underscore doesn't make a name longer than a name may be.
        let long = format!("con.{}", "x".repeat(500));
        let sent = file_name(&long);
        assert_eq!(sent.chars().count(), 150);
        assert!(sent.starts_with("_con.x"));
        let dotted = format!("nul.{}", ".".repeat(500));
        assert_eq!(file_name(&dotted), "_nul");
    }

    #[test]
    fn downloads_get_a_plain_file_name_and_a_media_type() {
        assert_eq!(file_name("orders.csv"), "orders.csv");
        assert_eq!(file_name("../../etc/passwd"), "passwd");
        assert_eq!(file_name("C:\\Users\\me\\report.pdf"), "report.pdf");
        assert_eq!(file_name("a\u{0}b\r\n.txt"), "ab.txt");
        assert_eq!(
            file_name("\"><img src=x onerror=1>.html"),
            "img src=x onerror=1.html"
        );
        assert_eq!(file_name("invoice\u{202e}fdp.exe"), "invoicefdp.exe");
        assert_eq!(file_name(".."), "download");
        assert_eq!(file_name(""), "download");
        assert_eq!(file_name("  .hidden.  "), "hidden");
        assert_eq!(file_name(&"x".repeat(500)).len(), 150);

        assert_eq!(media_type("text/csv"), "text/csv");
        assert_eq!(
            media_type("Text/CSV; Charset=UTF-8"),
            "text/csv; charset=utf-8"
        );
        assert_eq!(
            media_type("application/vnd.ms-excel"),
            "application/vnd.ms-excel"
        );
        for bad in [
            "",
            "csv",
            "text/",
            "text/html\r\nX: y",
            "a/b; q=1",
            "a/b;charset=x y",
            "te xt/csv",
        ] {
            assert_eq!(media_type(bad), "application/octet-stream", "{bad:?}");
        }
    }

    #[test]
    fn base64_is_the_standard_one() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), encoded);
        }
        assert_eq!(base64(&[0xfb, 0xff, 0xfe]), "+//+");
    }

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

    /// Livewire's own cases (SupportAutoInjectedAssets' unit tests), with a doctype that has to stay
    /// first.
    #[test]
    fn assets_go_where_livewire_puts_them() {
        let assets = |page: &str| inject(page, "<style></style>", "<script></script>").unwrap();
        assert_eq!(
            assets("<!doctype html>\n<html>\n    <yolo />\n</html>"),
            "<!doctype html>\n<html><style></style>\n    <yolo />\n<script></script></html>"
        );
        assert_eq!(
            assets("<html lang=\"en\"><p>hi</p></html>"),
            "<html lang=\"en\"><style></style><p>hi</p><script></script></html>"
        );
        assert_eq!(
            assets("<html\n>\n<head\n>\n</head>\n<body>\n</body\n    >\n</html>"),
            "<html\n>\n<head\n>\n<style></style></head>\n<body>\n<script></script></body\n    >\n</html>"
        );
        assert_eq!(
            assets(
                "<HTML\n>\n<Head\n></Head>\n<bOdY>\n<header class=\"\"></header>\n</bOdY\n>\n</HTML>"
            ),
            "<HTML\n>\n<Head\n><style></style></Head>\n<bOdY>\n<header class=\"\"></header>\n<script></script></bOdY\n>\n</HTML>"
        );
        // A head without a closing tag: as Livewire does, after `<html>`.
        assert_eq!(
            assets("<html><head><title>x</title><body>hi</body></html>"),
            "<html><style></style><head><title>x</title><body>hi</body><script></script></html>"
        );
        // `</ html >` closes the document too; `<htmlx>` isn't `<html>`.
        assert_eq!(
            assets("<htmlx><html>hi</ html >"),
            "<htmlx><html><style></style>hi<script></script></ html >"
        );
    }

    #[test]
    fn the_html_tag_ends_past_its_quoted_attributes() {
        let assets = |page: &str| inject(page, "<style></style>", "<script></script>").unwrap();
        // A page without a `</head>` and a `</body>`: the styles go after the whole `<html ..>`
        // tag, not inside a `>` that an attribute's value holds.
        assert_eq!(
            assets("<html data-x=\"a>b\"><p>hi</p></html>"),
            "<html data-x=\"a>b\"><style></style><p>hi</p><script></script></html>"
        );
        assert_eq!(
            assets(
                "<!doctype html>\n<html lang='en' data-cmp='1>0' class=\"x\">\n<p>hi</p>\n</html>"
            ),
            "<!doctype html>\n<html lang='en' data-cmp='1>0' class=\"x\"><style></style>\n<p>hi</p>\n<script></script></html>"
        );
        assert_eq!(opening_tag_end("<html data-x=\"a>b\">", "html"), Some(19));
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
