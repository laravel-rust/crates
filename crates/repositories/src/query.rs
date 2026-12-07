//! The current request's query string.

use laravel::pagination::Paginator;

/// The current request's query parameters, decoded, in order, or an empty list outside a request.
///
/// The framework has no public accessor for the request of the current context. A paginator
/// with `with_query_string` carries "the current request's query parameters" into its page
/// URLs, as its documentation says, so the parameters are read back from the URL of a page. The
/// paginator writes its own `page` parameter last, which replaces the request's `page`, and
/// which this function leaves out.
pub(crate) fn current() -> Vec<(String, String)> {
    if laravel::context::Context::current().is_none() {
        return Vec::new();
    }
    let url = Paginator::new(Vec::<()>::new(), 0, 1, 1)
        .with_query_string()
        .url(1);
    let Some((_, query)) = url.split_once('?') else {
        return Vec::new();
    };
    let mut pairs = parse(query);
    // The paginator's own `page=1` comes last...
    if pairs
        .last()
        .is_some_and(|(key, value)| key == "page" && value == "1")
    {
        pairs.pop();
    }
    pairs
}

/// Decodes a query string, as `serde_urlencoded` does: `+` is a space and `%XX` a byte. A pair
/// that isn't valid UTF-8 keeps its bytes as `U+FFFD`.
pub(crate) fn parse(query: &str) -> Vec<(String, String)> {
    serde_urlencoded::from_str::<Vec<(String, String)>>(query).unwrap_or_else(|_| {
        // `from_str` fails on invalid UTF-8; decode such pairs lossily instead of dropping them all...
        query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                (decode(key), decode(value))
            })
            .collect()
    })
}

fn decode(text: &str) -> String {
    let bytes = text.replace('+', " ").into_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let (Some(high), Some(low)) = (
                bytes
                    .get(index + 1)
                    .and_then(|byte| (*byte as char).to_digit(16)),
                bytes
                    .get(index + 2)
                    .and_then(|byte| (*byte as char).to_digit(16)),
            )
        {
            decoded.push(u8::try_from(high * 16 + low).unwrap_or(b'?'));
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Whether the query parameter `name`, the last one when it repeats, has a value that means yes,
/// as PHP's `$request->get($name)` is truthy: anything but empty, `0` and `false`.
pub(crate) fn truthy(pairs: &[(String, String)], name: &str) -> bool {
    pairs
        .iter()
        .rev()
        .find(|(key, _)| key == name)
        .is_some_and(|(_, value)| {
            let value = value.trim();
            !value.is_empty() && value != "0" && !value.eq_ignore_ascii_case("false")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_strings_decode() {
        assert_eq!(
            parse("search=John+Doe&searchFields=name%3Alike%3Bemail%3A%3D&a=%E2%9C%93"),
            [
                ("search".to_owned(), "John Doe".to_owned()),
                ("searchFields".to_owned(), "name:like;email:=".to_owned()),
                ("a".to_owned(), "✓".to_owned()),
            ]
        );
    }

    #[test]
    fn invalid_utf8_is_decoded_lossily() {
        let pairs = parse("search=%FF%FE&orderBy=id");
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[1], ("orderBy".to_owned(), "id".to_owned()));
        assert!(pairs[0].1.contains('\u{FFFD}'));
    }

    #[test]
    fn truthy_values_are_phps() {
        let pairs = parse("skipCache=true&off=0&no=false&empty=&yes=1");
        assert!(truthy(&pairs, "skipCache"));
        assert!(truthy(&pairs, "yes"));
        assert!(!truthy(&pairs, "off"));
        assert!(!truthy(&pairs, "no"));
        assert!(!truthy(&pairs, "empty"));
        assert!(!truthy(&pairs, "missing"));
    }
}
