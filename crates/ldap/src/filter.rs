//! Search filters: built in Rust, escaped when they are written out, and parsed back.

use std::fmt;
use std::ops::{BitAnd, BitOr, Not};

use crate::error::Error;

/// An LDAP search filter, such as `(&(objectClass=person)(mail=*@example.com))`.
///
/// Build one from [`attr`], and combine filters with `&` for *and*, `|` for *or* and `!` for
/// *not*. Values are escaped when the filter is written out, so a value can hold anything,
/// including `*`, `(` and `)`:
///
/// ```
/// use laravel_ldap::attr;
///
/// let filter = attr("department").eq("R&D (north)") & !attr("mail").exists();
///
/// assert_eq!(filter.to_string(), r"(&(department=R&D \28north\29)(!(mail=*)))");
/// ```
///
/// A filter written by hand can be parsed with [`Filter::parse`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter(pub(crate) Node);

/// The parts of a filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Node {
    And(Vec<Node>),
    Or(Vec<Node>),
    Not(Box<Node>),
    Equal(String, Vec<u8>),
    Substrings {
        attribute: String,
        initial: Option<Vec<u8>>,
        any: Vec<Vec<u8>>,
        last: Option<Vec<u8>>,
    },
    GreaterOrEqual(String, Vec<u8>),
    LessOrEqual(String, Vec<u8>),
    Present(String),
    Approximate(String, Vec<u8>),
    Extensible {
        attribute: Option<String>,
        rule: Option<String>,
        dn: bool,
        value: Vec<u8>,
    },
}

/// Start a filter on an attribute: `attr("mail").ends_with("@example.com")`.
#[must_use]
pub fn attr(name: impl Into<String>) -> Attr {
    Attr(name.into())
}

/// A filter that matches when any of the filters matches. With no filters, it matches nothing.
///
/// ```
/// use laravel_ldap::{any, attr};
///
/// let departments = ["Sales", "Support"];
/// let filter = any(departments.iter().map(|name| attr("department").eq(*name)));
///
/// assert_eq!(filter.to_string(), "(|(department=Sales)(department=Support))");
/// ```
#[must_use]
pub fn any(filters: impl IntoIterator<Item = Filter>) -> Filter {
    filters
        .into_iter()
        .reduce(|any, filter| any | filter)
        .unwrap_or_else(Filter::nothing)
}

/// A filter that matches when all of the filters match. With no filters, it matches every
/// entry.
#[must_use]
pub fn all(filters: impl IntoIterator<Item = Filter>) -> Filter {
    filters
        .into_iter()
        .reduce(|all, filter| all & filter)
        .unwrap_or_else(Filter::everything)
}

/// Escape a value for an LDAP filter, as RFC 4515 asks: `*`, `(`, `)`, `\` and NUL become `\2a`,
/// `\28`, `\29`, `\5c` and `\00`.
///
/// The filters this crate builds escape their values already. Use this for a filter you write
/// out yourself.
///
/// ```
/// assert_eq!(laravel_ldap::escape("*)(uid=*"), r"\2a\29\28uid=\2a");
/// ```
#[must_use]
pub fn escape(value: &str) -> String {
    escape_bytes(value.as_bytes())
}

fn escape_bytes(value: &[u8]) -> String {
    let text = std::str::from_utf8(value).ok();
    let mut escaped = String::with_capacity(value.len() + 8);

    match text {
        Some(text) => {
            for character in text.chars() {
                match character {
                    '*' => escaped.push_str("\\2a"),
                    '(' => escaped.push_str("\\28"),
                    ')' => escaped.push_str("\\29"),
                    '\\' => escaped.push_str("\\5c"),
                    '\0' => escaped.push_str("\\00"),
                    _ => escaped.push(character),
                }
            }
        }
        // Binary values, such as an Active Directory objectGUID, are written byte by byte.
        None => {
            for byte in value {
                escaped.push_str(&format!("\\{byte:02x}"));
            }
        }
    }

    escaped
}

/// Whether `name` is an attribute description an LDAP filter can hold: a name such as `cn` or
/// `msDS-UserAccountControlComputed`, or a numeric OID, with options such as `;binary`.
pub(crate) fn is_attribute(name: &str) -> bool {
    let mut parts = name.split(';');
    let base = parts.next().unwrap_or_default();

    let named = base.starts_with(|character: char| character.is_ascii_alphabetic())
        && base
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-');
    let numeric = !base.is_empty()
        && base
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));

    (named || numeric)
        && parts.all(|option| {
            !option.is_empty()
                && option
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '-')
        })
}

/// An attribute that a filter is being built on. Made by [`attr`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr(String);

impl Attr {
    /// The attribute has this value: `(cn=John Doe)`.
    #[must_use]
    pub fn eq(self, value: impl AsRef<[u8]>) -> Filter {
        Filter(Node::Equal(self.0, value.as_ref().to_vec()))
    }

    /// The attribute doesn't have this value: `(!(cn=John Doe))`.
    #[must_use]
    pub fn ne(self, value: impl AsRef<[u8]>) -> Filter {
        !self.eq(value)
    }

    /// The attribute has a value: `(mail=*)`.
    #[must_use]
    pub fn exists(self) -> Filter {
        Filter(Node::Present(self.0))
    }

    /// The attribute has no value: `(!(mail=*))`.
    #[must_use]
    pub fn missing(self) -> Filter {
        !self.exists()
    }

    /// A value starts with this text: `(cn=John*)`.
    #[must_use]
    pub fn starts_with(self, value: impl AsRef<[u8]>) -> Filter {
        Filter(Node::Substrings {
            attribute: self.0,
            initial: Some(value.as_ref().to_vec()),
            any: Vec::new(),
            last: None,
        })
    }

    /// A value ends with this text: `(mail=*@example.com)`.
    #[must_use]
    pub fn ends_with(self, value: impl AsRef<[u8]>) -> Filter {
        Filter(Node::Substrings {
            attribute: self.0,
            initial: None,
            any: Vec::new(),
            last: Some(value.as_ref().to_vec()),
        })
    }

    /// A value contains this text: `(cn=*Doe*)`.
    #[must_use]
    pub fn contains(self, value: impl AsRef<[u8]>) -> Filter {
        Filter(Node::Substrings {
            attribute: self.0,
            initial: None,
            any: vec![value.as_ref().to_vec()],
            last: None,
        })
    }

    /// A value is greater than or equal to this one, in the attribute's ordering:
    /// `(uidNumber>=1000)`. LDAP has no plain *greater than*.
    #[must_use]
    pub fn ge(self, value: impl AsRef<[u8]>) -> Filter {
        Filter(Node::GreaterOrEqual(self.0, value.as_ref().to_vec()))
    }

    /// A value is less than or equal to this one: `(uidNumber<=1999)`.
    #[must_use]
    pub fn le(self, value: impl AsRef<[u8]>) -> Filter {
        Filter(Node::LessOrEqual(self.0, value.as_ref().to_vec()))
    }

    /// A value lies between the two, both included: `(&(uidNumber>=1000)(uidNumber<=1999))`.
    #[must_use]
    pub fn between(self, from: impl AsRef<[u8]>, to: impl AsRef<[u8]>) -> Filter {
        self.clone().ge(from) & self.le(to)
    }

    /// A value is approximately this one, by the server's idea of *approximately*:
    /// `(cn~=Jon)`.
    #[must_use]
    pub fn approx(self, value: impl AsRef<[u8]>) -> Filter {
        Filter(Node::Approximate(self.0, value.as_ref().to_vec()))
    }

    /// The attribute has one of these values: `(|(uid=a)(uid=b))`. An empty list matches
    /// nothing.
    #[must_use]
    pub fn is_in<V: AsRef<[u8]>>(self, values: impl IntoIterator<Item = V>) -> Filter {
        any(values.into_iter().map(|value| self.clone().eq(value)))
    }

    /// The attribute has none of these values. An empty list matches everything.
    #[must_use]
    pub fn is_not_in<V: AsRef<[u8]>>(self, values: impl IntoIterator<Item = V>) -> Filter {
        let values: Vec<V> = values.into_iter().collect();
        if values.is_empty() {
            return Filter::everything();
        }

        !self.is_in(values)
    }

    /// An extensible match with a matching rule: `(userAccountControl:1.2.840.113556.1.4.803:=2)`
    /// matches Active Directory accounts that are disabled.
    #[must_use]
    pub fn matches(self, rule: impl Into<String>, value: impl AsRef<[u8]>) -> Filter {
        Filter(Node::Extensible {
            attribute: Some(self.0),
            rule: Some(rule.into()),
            dn: false,
            value: value.as_ref().to_vec(),
        })
    }
}

impl Filter {
    /// A filter that matches every entry: `(objectClass=*)`.
    #[must_use]
    pub fn everything() -> Self {
        Self(Node::Present("objectClass".to_owned()))
    }

    /// A filter that matches no entry: `(!(objectClass=*))`.
    #[must_use]
    pub fn nothing() -> Self {
        !Self::everything()
    }

    /// Parse a filter written as text, such as `(&(objectClass=person)(cn=J*))`. The outer
    /// parentheses may be left off a filter of one condition.
    ///
    /// ```
    /// use laravel_ldap::{Filter, attr};
    ///
    /// let filter = Filter::parse("(&(objectClass=person)(cn=J*))")?;
    ///
    /// assert_eq!(filter, attr("objectClass").eq("person") & attr("cn").starts_with("J"));
    /// # Ok::<(), laravel_ldap::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Fails with [`Error::InvalidFilter`] when the text isn't a filter.
    pub fn parse(text: &str) -> Result<Self, Error> {
        Parser::new(text).parse().map(Self)
    }

    /// The attribute names that the filter is written in.
    pub(crate) fn attributes(&self) -> Vec<&str> {
        let mut names = Vec::new();
        self.0.attributes(&mut names);
        names
    }

    /// Check that every attribute name can be written into a filter.
    pub(crate) fn validate(&self) -> Result<(), Error> {
        match self
            .attributes()
            .into_iter()
            .find(|name| !is_attribute(name))
        {
            Some(name) => Err(Error::InvalidFilter {
                filter: self.to_string(),
                reason: format!("`{name}` isn't an attribute name"),
            }),
            None => Ok(()),
        }
    }
}

impl Node {
    fn attributes<'a>(&'a self, names: &mut Vec<&'a str>) {
        match self {
            Self::And(nodes) | Self::Or(nodes) => {
                for node in nodes {
                    node.attributes(names);
                }
            }
            Self::Not(node) => node.attributes(names),
            Self::Equal(attribute, _)
            | Self::GreaterOrEqual(attribute, _)
            | Self::LessOrEqual(attribute, _)
            | Self::Approximate(attribute, _)
            | Self::Present(attribute)
            | Self::Substrings { attribute, .. } => names.push(attribute),
            Self::Extensible { attribute, .. } => {
                if let Some(attribute) = attribute {
                    names.push(attribute);
                }
            }
        }
    }
}

impl BitAnd for Filter {
    type Output = Self;

    fn bitand(self, other: Self) -> Self {
        let mut nodes = match self.0 {
            Node::And(nodes) => nodes,
            node => vec![node],
        };
        match other.0 {
            Node::And(more) => nodes.extend(more),
            node => nodes.push(node),
        }

        Self(Node::And(nodes))
    }
}

impl BitOr for Filter {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        let mut nodes = match self.0 {
            Node::Or(nodes) => nodes,
            node => vec![node],
        };
        match other.0 {
            Node::Or(more) => nodes.extend(more),
            node => nodes.push(node),
        }

        Self(Node::Or(nodes))
    }
}

impl Not for Filter {
    type Output = Self;

    fn not(self) -> Self {
        match self.0 {
            Node::Not(node) => Self(*node),
            node => Self(Node::Not(Box::new(node))),
        }
    }
}

impl fmt::Display for Filter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl fmt::Display for Node {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::And(nodes) => {
                formatter.write_str("(&")?;
                for node in nodes {
                    node.fmt(formatter)?;
                }
                formatter.write_str(")")
            }
            Self::Or(nodes) => {
                formatter.write_str("(|")?;
                for node in nodes {
                    node.fmt(formatter)?;
                }
                formatter.write_str(")")
            }
            Self::Not(node) => write!(formatter, "(!{node})"),
            Self::Equal(attribute, value) => {
                write!(formatter, "({attribute}={})", escape_bytes(value))
            }
            Self::GreaterOrEqual(attribute, value) => {
                write!(formatter, "({attribute}>={})", escape_bytes(value))
            }
            Self::LessOrEqual(attribute, value) => {
                write!(formatter, "({attribute}<={})", escape_bytes(value))
            }
            Self::Approximate(attribute, value) => {
                write!(formatter, "({attribute}~={})", escape_bytes(value))
            }
            Self::Present(attribute) => write!(formatter, "({attribute}=*)"),
            Self::Substrings {
                attribute,
                initial,
                any,
                last,
            } => {
                write!(formatter, "({attribute}=")?;
                if let Some(initial) = initial {
                    formatter.write_str(&escape_bytes(initial))?;
                }
                formatter.write_str("*")?;
                for part in any {
                    write!(formatter, "{}*", escape_bytes(part))?;
                }
                if let Some(last) = last {
                    formatter.write_str(&escape_bytes(last))?;
                }
                formatter.write_str(")")
            }
            Self::Extensible {
                attribute,
                rule,
                dn,
                value,
            } => {
                formatter.write_str("(")?;
                if let Some(attribute) = attribute {
                    formatter.write_str(attribute)?;
                }
                if *dn {
                    formatter.write_str(":dn")?;
                }
                if let Some(rule) = rule {
                    write!(formatter, ":{rule}")?;
                }
                write!(formatter, ":={})", escape_bytes(value))
            }
        }
    }
}

/// A parser for RFC 4515 filters.
struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            position: 0,
        }
    }

    fn parse(mut self) -> Result<Node, Error> {
        let trimmed_start = self.text.len() - self.text.trim_start().len();
        self.position = trimmed_start;

        let node = if self.peek() == Some(b'(') {
            self.filter()?
        } else {
            self.item(self.text.trim_end().len())?
        };

        self.skip_spaces();
        if self.position != self.bytes.len() {
            return Err(self.error("there is more after the end of the filter"));
        }

        Ok(node)
    }

    fn error(&self, reason: &str) -> Error {
        Error::InvalidFilter {
            filter: self.text.to_owned(),
            reason: format!("{reason} (at character {})", self.position + 1),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn skip_spaces(&mut self) {
        while self.peek() == Some(b' ') {
            self.position += 1;
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), Error> {
        if self.peek() == Some(byte) {
            self.position += 1;
            Ok(())
        } else {
            Err(self.error(&format!("expected `{}`", byte as char)))
        }
    }

    fn filter(&mut self) -> Result<Node, Error> {
        self.skip_spaces();
        self.expect(b'(')?;
        self.skip_spaces();

        let node = match self.peek() {
            Some(b'&') => {
                self.position += 1;
                Node::And(self.list()?)
            }
            Some(b'|') => {
                self.position += 1;
                Node::Or(self.list()?)
            }
            Some(b'!') => {
                self.position += 1;
                Node::Not(Box::new(self.filter()?))
            }
            Some(_) => {
                let end = self.closing_parenthesis()?;
                self.item(end)?
            }
            None => return Err(self.error("the filter ends early")),
        };

        self.skip_spaces();
        self.expect(b')')?;

        Ok(node)
    }

    fn list(&mut self) -> Result<Vec<Node>, Error> {
        let mut nodes = Vec::new();
        loop {
            self.skip_spaces();
            if self.peek() != Some(b'(') {
                break;
            }
            nodes.push(self.filter()?);
        }

        if nodes.is_empty() {
            return Err(self.error("`&` and `|` need at least one filter"));
        }

        Ok(nodes)
    }

    /// Where the item that starts here ends: the next `)`. Values can't hold a bare `)`, so
    /// the first one closes the item.
    fn closing_parenthesis(&self) -> Result<usize, Error> {
        self.bytes[self.position..]
            .iter()
            .position(|byte| *byte == b')')
            .map(|offset| self.position + offset)
            .ok_or_else(|| self.error("a `(` is never closed"))
    }

    /// A simple, presence, substring or extensible item between here and `end`.
    fn item(&mut self, end: usize) -> Result<Node, Error> {
        let item = &self.text[self.position..end];
        let start = self.position;
        self.position = end;

        let Some(equals) = item.find('=') else {
            self.position = start;
            return Err(self.error("a condition needs `=`"));
        };
        let (left, value) = (&item[..equals], &item[equals + 1..]);

        if let Some(attribute) = left.strip_suffix(':') {
            return self.extensible(attribute, value, start);
        }

        let (attribute, kind) = match left.as_bytes().last() {
            Some(b'>') => (&left[..left.len() - 1], Some(b'>')),
            Some(b'<') => (&left[..left.len() - 1], Some(b'<')),
            Some(b'~') => (&left[..left.len() - 1], Some(b'~')),
            _ => (left, None),
        };
        let attribute = attribute.trim();
        if !is_attribute(attribute) {
            self.position = start;
            return Err(self.error(&format!("`{attribute}` isn't an attribute name")));
        }
        let attribute = attribute.to_owned();

        let decode = |parser: &Self, text: &str| {
            unescape(text).ok_or_else(|| parser.error("a `\\` isn't followed by two hex digits"))
        };

        Ok(match kind {
            Some(b'>') => Node::GreaterOrEqual(attribute, decode(self, value)?),
            Some(b'<') => Node::LessOrEqual(attribute, decode(self, value)?),
            Some(_) => Node::Approximate(attribute, decode(self, value)?),
            None if value == "*" => Node::Present(attribute),
            None if value.contains('*') => {
                let parts: Vec<&str> = value.split('*').collect();
                let last_index = parts.len() - 1;
                let mut initial = None;
                let mut any = Vec::new();
                let mut last = None;
                for (index, part) in parts.into_iter().enumerate() {
                    if part.is_empty() {
                        if index != 0 && index != last_index {
                            return Err(self.error("`**` isn't allowed in a value"));
                        }
                        continue;
                    }
                    let part = decode(self, part)?;
                    if index == 0 {
                        initial = Some(part);
                    } else if index == last_index {
                        last = Some(part);
                    } else {
                        any.push(part);
                    }
                }
                Node::Substrings {
                    attribute,
                    initial,
                    any,
                    last,
                }
            }
            None => Node::Equal(attribute, decode(self, value)?),
        })
    }

    fn extensible(&mut self, left: &str, value: &str, start: usize) -> Result<Node, Error> {
        let mut parts = left.split(':');
        let attribute = parts.next().unwrap_or_default().trim();
        let mut dn = false;
        let mut rule = None;
        for part in parts {
            if part.eq_ignore_ascii_case("dn") {
                dn = true;
            } else if !part.is_empty() && rule.is_none() {
                rule = Some(part.to_owned());
            } else {
                self.position = start;
                return Err(self.error("an extensible match is written `attribute:rule:=value`"));
            }
        }
        if attribute.is_empty() && rule.is_none() {
            self.position = start;
            return Err(self.error("an extensible match needs an attribute or a rule"));
        }
        if !attribute.is_empty() && !is_attribute(attribute) {
            self.position = start;
            return Err(self.error(&format!("`{attribute}` isn't an attribute name")));
        }

        Ok(Node::Extensible {
            attribute: (!attribute.is_empty()).then(|| attribute.to_owned()),
            rule,
            dn,
            value: unescape(value)
                .ok_or_else(|| self.error("a `\\` isn't followed by two hex digits"))?,
        })
    }
}

/// A value with its `\xx` escapes undone, or `None` for a broken escape.
fn unescape(value: &str) -> Option<Vec<u8>> {
    let bytes = value.as_bytes();
    let mut unescaped = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'\\' {
            let pair = std::str::from_utf8(bytes.get(index + 1..index + 3)?).ok()?;
            unescaped.push(u8::from_str_radix(pair, 16).ok()?);
            index += 3;
        } else {
            unescaped.push(bytes[index]);
            index += 1;
        }
    }

    Some(unescaped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_escaped() {
        assert_eq!(
            attr("cn").eq("a*b(c)d\\e").to_string(),
            r"(cn=a\2ab\28c\29d\5ce)"
        );
        assert_eq!(attr("cn").eq("Zoë").to_string(), "(cn=Zoë)");
        assert_eq!(attr("cn").eq("a\0b").to_string(), r"(cn=a\00b)");
    }

    #[test]
    fn binary_values_are_written_byte_by_byte() {
        let guid = [0x51_u8, 0x8b, 0xff, 0x00, 0x28];

        assert_eq!(
            attr("objectGUID").eq(guid).to_string(),
            r"(objectGUID=\51\8b\ff\00\28)"
        );
    }

    #[test]
    fn injection_through_a_value_is_not_possible() {
        let filter = attr("uid").eq("*)(uid=*))(|(uid=*");

        assert_eq!(
            filter.to_string(),
            r"(uid=\2a\29\28uid=\2a\29\29\28|\28uid=\2a)"
        );
        assert_eq!(Filter::parse(&filter.to_string()).unwrap(), filter);
    }

    #[test]
    fn every_kind_of_condition_is_written() {
        assert_eq!(attr("mail").exists().to_string(), "(mail=*)");
        assert_eq!(attr("mail").missing().to_string(), "(!(mail=*))");
        assert_eq!(attr("cn").starts_with("Jo").to_string(), "(cn=Jo*)");
        assert_eq!(attr("cn").ends_with("oe").to_string(), "(cn=*oe)");
        assert_eq!(attr("cn").contains("hn D").to_string(), "(cn=*hn D*)");
        assert_eq!(attr("cn").ne("x").to_string(), "(!(cn=x))");
        assert_eq!(attr("n").ge("5").to_string(), "(n>=5)");
        assert_eq!(attr("n").le("9").to_string(), "(n<=9)");
        assert_eq!(attr("n").between("5", "9").to_string(), "(&(n>=5)(n<=9))");
        assert_eq!(attr("cn").approx("Jon").to_string(), "(cn~=Jon)");
        assert_eq!(
            attr("uid").is_in(["a", "b"]).to_string(),
            "(|(uid=a)(uid=b))"
        );
        assert_eq!(attr("uid").is_in(["a"]).to_string(), "(uid=a)");
        assert_eq!(
            attr("uid").is_in(Vec::<String>::new()).to_string(),
            "(!(objectClass=*))"
        );
        assert_eq!(
            attr("uid").is_not_in(["a", "b"]).to_string(),
            "(!(|(uid=a)(uid=b)))"
        );
        assert_eq!(
            attr("userAccountControl")
                .matches("1.2.840.113556.1.4.803", "2")
                .to_string(),
            "(userAccountControl:1.2.840.113556.1.4.803:=2)"
        );
    }

    #[test]
    fn groups_of_the_same_kind_are_flattened() {
        let filter = attr("a").eq("1") & attr("b").eq("2") & attr("c").eq("3");
        assert_eq!(filter.to_string(), "(&(a=1)(b=2)(c=3))");

        let filter = (attr("a").eq("1") | attr("b").eq("2")) & attr("c").eq("3");
        assert_eq!(filter.to_string(), "(&(|(a=1)(b=2))(c=3))");

        assert_eq!((!!attr("a").eq("1")).to_string(), "(a=1)");
    }

    #[test]
    fn any_and_all_of_nothing() {
        assert_eq!(any([]).to_string(), "(!(objectClass=*))");
        assert_eq!(all([]).to_string(), "(objectClass=*)");
    }

    #[test]
    fn filters_parse_back_into_the_same_filter() {
        let filters = [
            "(&(objectClass=person)(|(cn=J*n)(sn=*oe*))(!(mail=*)))",
            "(uidNumber>=1000)",
            "(uidNumber<=1999)",
            "(cn~=Jon)",
            "(cn=*a*b*c)",
            "(cn=a*)",
            r"(cn=caf\c3\a9)",
            "(member:1.2.840.113556.1.4.1941:=cn=Admins,dc=example,dc=com)",
            "(cn:dn:2.5.13.5:=John)",
            "(:dn:2.5.13.5:=John)",
        ];

        for text in filters {
            let filter = Filter::parse(text).unwrap();
            let again = Filter::parse(&filter.to_string()).unwrap();
            assert_eq!(filter, again, "{text}");
        }

        assert_eq!(
            Filter::parse(r"(cn=caf\c3\a9)").unwrap(),
            attr("cn").eq("café")
        );
        assert_eq!(Filter::parse("cn=John").unwrap(), attr("cn").eq("John"));
        assert_eq!(
            Filter::parse(" ( & (a=1) (b=2) ) ").unwrap(),
            attr("a").eq("1") & attr("b").eq("2")
        );
    }

    #[test]
    fn broken_filters_are_refused() {
        for text in [
            "",
            "(cn=John",
            "(cn=John))",
            "(&)",
            "(cn)",
            "(c(n=x)",
            r"(cn=\zz)",
            "(cn=a**b)",
            "(=x)",
            "(::=x)",
        ] {
            assert!(Filter::parse(text).is_err(), "{text:?} should not parse");
        }
    }

    #[test]
    fn attribute_names_are_checked() {
        assert!(is_attribute("cn"));
        assert!(is_attribute("msDS-UserAccountControlComputed"));
        assert!(is_attribute("userCertificate;binary"));
        assert!(is_attribute("2.5.4.3"));
        assert!(!is_attribute(""));
        assert!(!is_attribute("cn)(uid=*"));
        assert!(!is_attribute("1cn"));
        assert!(!is_attribute("cn;"));

        assert!(attr("cn").eq("x").validate().is_ok());
        assert!(attr("cn=x)(uid").eq("x").validate().is_err());
    }
}
