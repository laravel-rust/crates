//! Distinguished names: escaping values, taking them apart, and comparing them.

use crate::error::Error;

/// Escape a value for use in a distinguished name, as RFC 4514 asks.
///
/// Use it whenever a value that comes from outside your code becomes part of a DN:
///
/// ```
/// let dn = format!("cn={},ou=People,dc=example,dc=com", laravel_ldap::escape_dn("Doe, John"));
///
/// assert_eq!(dn, r"cn=Doe\, John,ou=People,dc=example,dc=com");
/// ```
#[must_use]
pub fn escape_dn(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 4);
    let last = value.chars().count().saturating_sub(1);

    for (index, character) in value.chars().enumerate() {
        match character {
            '"' | '+' | ',' | ';' | '<' | '>' | '\\' | '=' => {
                escaped.push('\\');
                escaped.push(character);
            }
            '#' | ' ' if index == 0 => {
                escaped.push('\\');
                escaped.push(character);
            }
            ' ' if index == last => escaped.push_str("\\ "),
            '\0' => escaped.push_str("\\00"),
            _ => escaped.push(character),
        }
    }

    escaped
}

/// Replace `{base}` with the connection's base DN.
pub(crate) fn with_base(dn: &str, base: &str) -> String {
    dn.replace("{base}", base)
}

/// Where the separators are: the byte offsets of the unescaped `separator` characters.
fn separators(dn: &str, separator: u8) -> Vec<usize> {
    let bytes = dn.as_bytes();
    let mut found = Vec::new();
    let mut index = 0;

    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            byte if byte == separator => {
                found.push(index);
                index += 1;
            }
            _ => index += 1,
        }
    }

    found
}

/// The relative distinguished names, from the entry itself up to the root.
pub(crate) fn rdns(dn: &str) -> Vec<&str> {
    if dn.trim().is_empty() {
        return Vec::new();
    }

    let mut parts = Vec::new();
    let mut start = 0;
    for separator in separators(dn, b',') {
        parts.push(dn[start..separator].trim());
        start = separator + 1;
    }
    parts.push(dn[start..].trim());

    parts
}

/// The first RDN, such as `cn=John Doe` of `cn=John Doe,ou=People,dc=example,dc=com`.
pub(crate) fn rdn(dn: &str) -> &str {
    separators(dn, b',')
        .first()
        .map_or(dn.trim(), |separator| dn[..*separator].trim())
}

/// Everything after the first RDN, or `None` for a DN of one RDN.
pub(crate) fn parent(dn: &str) -> Option<&str> {
    separators(dn, b',')
        .first()
        .map(|separator| dn[separator + 1..].trim())
        .filter(|parent| !parent.is_empty())
}

/// The attribute and the unescaped value of an RDN's first part, as `cn` and `John Doe` of
/// `cn=John Doe`.
pub(crate) fn rdn_parts(rdn: &str) -> Option<(&str, String)> {
    let first = separators(rdn, b'+')
        .first()
        .map_or(rdn, |separator| &rdn[..*separator]);
    let (attribute, value) = first.split_once('=')?;
    let attribute = attribute.trim();

    (!attribute.is_empty()).then(|| (attribute, unescape(value.trim())))
}

/// A value with its escapes undone: `\,` becomes `,` and `\2C` becomes `,` too.
pub(crate) fn unescape(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut unescaped = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'\\' && index + 1 < bytes.len() {
            let pair = bytes.get(index + 1..index + 3);
            if let Some(byte) = pair.and_then(hex_pair) {
                unescaped.push(byte);
                index += 3;
            } else {
                unescaped.push(bytes[index + 1]);
                index += 2;
            }
        } else {
            unescaped.push(bytes[index]);
            index += 1;
        }
    }

    String::from_utf8_lossy(&unescaped).into_owned()
}

fn hex_pair(pair: &[u8]) -> Option<u8> {
    let text = std::str::from_utf8(pair).ok()?;
    if text.len() == 2 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        u8::from_str_radix(text, 16).ok()
    } else {
        None
    }
}

/// A form of the DN for comparing: attribute names and values in lower case, escapes undone
/// and redone the same way, and no spaces around the separators. Two DNs that name the same
/// entry have the same normal form.
pub(crate) fn normalize(dn: &str) -> String {
    rdns(dn)
        .iter()
        .map(|rdn| {
            let mut parts: Vec<String> = separators(rdn, b'+')
                .into_iter()
                .chain(std::iter::once(rdn.len()))
                .scan(0, |start, end| {
                    let part = &rdn[*start..end];
                    *start = end + 1;
                    Some(part)
                })
                .map(|part| match part.split_once('=') {
                    Some((attribute, value)) => format!(
                        "{}={}",
                        attribute.trim().to_lowercase(),
                        escape_dn(&unescape(value.trim()).to_lowercase())
                    ),
                    None => part.trim().to_lowercase(),
                })
                .collect();
            parts.sort();
            parts.join("+")
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Whether two DNs name the same entry.
pub(crate) fn same(left: &str, right: &str) -> bool {
    normalize(left) == normalize(right)
}

/// Whether `dn` is below `ancestor` in the tree, at any depth. An entry isn't below itself.
pub(crate) fn is_below(dn: &str, ancestor: &str) -> bool {
    let dn = normalize(dn);
    let ancestor = normalize(ancestor);

    if ancestor.is_empty() {
        return !dn.is_empty();
    }

    dn.len() > ancestor.len() && dn.ends_with(&format!(",{ancestor}"))
}

/// Check that a DN can be sent: every RDN has an attribute and a value.
pub(crate) fn validate(dn: &str) -> Result<(), Error> {
    let invalid = |reason: &str| Error::InvalidDn {
        dn: dn.to_owned(),
        reason: reason.to_owned(),
    };

    if dn.trim().is_empty() {
        return Err(invalid("it is empty"));
    }
    if dn.contains("{base}") {
        return Err(invalid("`{base}` wasn't replaced"));
    }
    for rdn in rdns(dn) {
        let Some((attribute, _)) = rdn_parts(rdn) else {
            return Err(invalid(
                "every part needs an attribute and a value, as in `cn=Name`",
            ));
        };
        if !crate::filter::is_attribute(attribute) {
            return Err(invalid(&format!("`{attribute}` isn't an attribute name")));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_escaped_as_rfc_4514_asks() {
        assert_eq!(escape_dn("Doe, John"), r"Doe\, John");
        assert_eq!(escape_dn("#1 fan "), r"\#1 fan\ ");
        assert_eq!(escape_dn(" lead"), r"\ lead");
        assert_eq!(escape_dn(r#"a+b;c<d>e"f\g=h"#), r#"a\+b\;c\<d\>e\"f\\g\=h"#);
        assert_eq!(escape_dn("Zoë"), "Zoë");
    }

    #[test]
    fn a_dn_comes_apart_at_unescaped_commas() {
        let dn = r"cn=Doe\, John,ou=People, dc=example,dc=com";

        assert_eq!(
            rdns(dn),
            [r"cn=Doe\, John", "ou=People", "dc=example", "dc=com"]
        );
        assert_eq!(rdn(dn), r"cn=Doe\, John");
        assert_eq!(parent(dn), Some("ou=People, dc=example,dc=com"));
        assert_eq!(parent("dc=com"), None);
        assert_eq!(rdn_parts(rdn(dn)), Some(("cn", "Doe, John".to_owned())));
        assert_eq!(
            rdn_parts(r"cn=Caf\C3\A9+uid=x"),
            Some(("cn", "Café".to_owned()))
        );
    }

    #[test]
    fn the_same_entry_compares_equal_however_it_is_written() {
        assert!(same(
            r"CN=Doe\2C John, OU=People,DC=Example,DC=com",
            r"cn=doe\, john,ou=people,dc=example,dc=com"
        ));
        assert!(!same("cn=a,dc=example,dc=com", "cn=b,dc=example,dc=com"));
        assert!(same("cn=a+uid=b,dc=com", "uid=B+cn=A,dc=com"));
    }

    #[test]
    fn descendants_are_found_at_any_depth() {
        assert!(is_below(
            "uid=x,ou=People,dc=example,dc=com",
            "dc=example,dc=com"
        ));
        assert!(is_below(
            "uid=x,ou=People,dc=example,dc=com",
            "OU=people,dc=example,dc=com"
        ));
        assert!(!is_below("dc=example,dc=com", "dc=example,dc=com"));
        assert!(!is_below(
            "uid=x,ou=Staff,dc=example,dc=com",
            "ou=People,dc=example,dc=com"
        ));
        assert!(!is_below(
            "uid=x,dc=otherexample,dc=com",
            "dc=example,dc=com"
        ));
    }

    #[test]
    fn the_base_is_put_in() {
        assert_eq!(
            with_base("ou=People,{base}", "dc=example,dc=com"),
            "ou=People,dc=example,dc=com"
        );
    }

    #[test]
    fn broken_dns_are_refused() {
        assert!(validate("uid=x,dc=example,dc=com").is_ok());
        assert!(validate("").is_err());
        assert!(validate("ou=People,{base}").is_err());
        assert!(validate("just text").is_err());
        assert!(validate("c(n=x,dc=com").is_err());
    }
}
