//! Reading a query as Kibana's own grammar does.
//!
//! - `or` and `and` join parts, and need a space on each side; `and` comes first.
//! - `not` comes before a part.
//! - Parentheses group parts, and group values after a field: `status: (500 or 502)`.
//! - `field: value` matches a field, `field < value` (and `<=`, `>`, `>=`) compares it.
//! - A value alone searches the list's usual fields.
//! - Quotes make a phrase; without them, `*` stands for any characters, and words are kept
//!   together up to the next `or`, `and` or special character.
//! - A backslash keeps a special character, a space or a keyword as it is.
//!
//! Two things are read more freely than Kibana reads them, because of what this dashboard's
//! values look like. Braces are ordinary characters, so a route is written as it is:
//! `name: /products/{slug}`. And a colon inside the first word of a value belongs to the
//! value, as two colons do anywhere, so that `target: app::jobs`, `location: src/jobs.rs:32`,
//! `url: https://example.com/*` and `started: 10:30` need neither quotes nor backslashes.

use super::{At, KqlError, Literal, Name, Op, Piece, Query, Values};

/// Characters that end an unquoted value unless a backslash comes before them.
const SPECIAL: [char; 7] = ['\\', '(', ')', ':', '<', '>', '"'];

/// Read `text`. Nothing but spaces is no query: `Ok(None)`.
pub(crate) fn parse(text: &str) -> Result<Option<Query>, KqlError> {
    let mut parser = Parser::new(text);
    parser.skip_space();

    if parser.done() {
        return Ok(None);
    }

    let query = parser.or_query()?;
    parser.skip_space();

    if !parser.done() {
        return Err(parser.leftover());
    }

    Ok(Some(query))
}

struct Parser {
    chars: Vec<char>,
    /// Where each character starts, in UTF-16 code units, and, last, where the text ends.
    offsets: Vec<usize>,
    at: usize,
}

/// One of the three keywords.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keyword {
    Or,
    And,
    Not,
}

impl Keyword {
    const fn word(self) -> &'static str {
        match self {
            Self::Or => "or",
            Self::And => "and",
            Self::Not => "not",
        }
    }
}

impl Parser {
    fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let mut offsets = Vec::with_capacity(chars.len() + 1);
        let mut offset = 0;

        for character in &chars {
            offsets.push(offset);
            offset += character.len_utf16();
        }

        offsets.push(offset);

        Self {
            chars,
            offsets,
            at: 0,
        }
    }

    fn done(&self) -> bool {
        self.at >= self.chars.len()
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn peek_at(&self, index: usize) -> Option<char> {
        self.chars.get(index).copied()
    }

    /// From character `start` to character `end`, in UTF-16 code units.
    fn span(&self, start: usize, end: usize) -> At {
        At {
            start: self.offsets[start.min(self.chars.len())],
            end: self.offsets[end.min(self.chars.len())],
        }
    }

    fn here(&self) -> At {
        self.span(self.at, (self.at + 1).min(self.chars.len()))
    }

    fn skip_space(&mut self) -> usize {
        let start = self.at;

        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }

        self.at - start
    }

    /// The keyword that starts at character `index`, if one does: the word, in any case,
    /// with a space, a parenthesis or the end of the text after it.
    fn keyword_at(&self, index: usize) -> Option<(Keyword, usize)> {
        for keyword in [Keyword::Or, Keyword::And, Keyword::Not] {
            let word = keyword.word();
            let end = index + word.len();

            if end > self.chars.len() {
                continue;
            }

            let matches = self.chars[index..end]
                .iter()
                .zip(word.chars())
                .all(|(character, letter)| character.to_ascii_lowercase() == letter);

            if matches
                && self
                    .peek_at(end)
                    .is_none_or(|next| next.is_whitespace() || next == '(' || next == ')')
            {
                return Some((keyword, end));
            }
        }

        None
    }

    /// Take `or` or `and` with the spaces around it, when that is what comes next. One at
    /// the end of the query, or before a closing parenthesis, joins nothing to what is before
    /// it.
    fn joining(&mut self, keyword: Keyword) -> Result<bool, KqlError> {
        let start = self.at;

        if self.skip_space() == 0 {
            self.at = start;
            return Ok(false);
        }

        match self.keyword_at(self.at) {
            Some((found, end)) if found == keyword => {
                let at = self.span(self.at, end);
                self.at = end;
                self.skip_space();

                if self.done() || self.peek() == Some(')') {
                    return Err(KqlError::new(
                        format!("`{}` needs something after it.", keyword.word()),
                        at,
                    ));
                }

                Ok(true)
            }
            _ => {
                self.at = start;
                Ok(false)
            }
        }
    }

    /// Take `not` and the spaces after it, when that is what comes next.
    fn negation(&mut self) -> Result<Option<At>, KqlError> {
        match self.keyword_at(self.at) {
            Some((Keyword::Not, end)) => {
                let at = self.span(self.at, end);
                self.at = end;
                self.skip_space();

                if self.done() || self.peek() == Some(')') {
                    return Err(KqlError::new("`not` needs something after it.", at));
                }

                Ok(Some(at))
            }
            _ => Ok(None),
        }
    }

    fn or_query(&mut self) -> Result<Query, KqlError> {
        let mut parts = vec![self.and_query()?];

        while self.joining(Keyword::Or)? {
            parts.push(self.and_query()?);
        }

        Ok(if parts.len() == 1 {
            parts.remove(0)
        } else {
            Query::Or(parts)
        })
    }

    fn and_query(&mut self) -> Result<Query, KqlError> {
        let mut parts = vec![self.not_query()?];

        while self.joining(Keyword::And)? {
            parts.push(self.not_query()?);
        }

        Ok(if parts.len() == 1 {
            parts.remove(0)
        } else {
            Query::And(parts)
        })
    }

    fn not_query(&mut self) -> Result<Query, KqlError> {
        self.skip_space();

        if let Some(at) = self.negation()? {
            return Ok(Query::Not(Box::new(self.not_query()?), at));
        }

        self.sub_query()
    }

    fn sub_query(&mut self) -> Result<Query, KqlError> {
        if self.peek() == Some('(') {
            let open = self.here();
            self.at += 1;
            self.skip_space();

            if self.peek() == Some(')') {
                return Err(KqlError::new(
                    "These parentheses are empty.",
                    open.join(self.here()),
                ));
            }

            if self.done() {
                return Err(KqlError::new("This `(` is never closed.", open));
            }

            let query = self.or_query()?;
            self.skip_space();

            if self.peek() != Some(')') {
                return Err(if self.done() {
                    KqlError::new("This `(` is never closed.", open)
                } else {
                    self.leftover()
                });
            }

            self.at += 1;
            return Ok(query);
        }

        self.expression()
    }

    fn expression(&mut self) -> Result<Query, KqlError> {
        let first = self.literal(false)?;
        let after = self.at;
        self.skip_space();

        let op = match (self.peek(), self.peek_at(self.at + 1)) {
            (Some(':'), _) => None,
            (Some('<'), Some('=')) => Some((Op::Le, 2)),
            (Some('>'), Some('=')) => Some((Op::Ge, 2)),
            (Some('<'), _) => Some((Op::Lt, 1)),
            (Some('>'), _) => Some((Op::Gt, 1)),
            _ => {
                // A value on its own.
                self.at = after;
                return Ok(Query::Match {
                    field: None,
                    values: Values::One(first),
                });
            }
        };

        let field = Self::field_name(first)?;
        let operator_at = self.here();

        match op {
            None => {
                self.at += 1;
                self.skip_space();

                if self.peek() == Some('{')
                    && self.peek_at(self.at + 1).is_none_or(char::is_whitespace)
                {
                    return Err(KqlError::new(
                        "Nested queries with `{ }` aren't supported here. Join the parts with `and` instead.",
                        self.here(),
                    ));
                }

                if let Some((Keyword::Not, end)) = self.keyword_at(self.at) {
                    return Err(KqlError::new(
                        format!(
                            "To leave out a value, write `not {0}: value`. To search for the word itself, put it in quotes, like `{0}: \"not found\"`.",
                            field.text
                        ),
                        self.span(self.at, end),
                    ));
                }

                if self.done() || self.peek() == Some(')') || self.at_joining_keyword() {
                    return Err(KqlError::new(
                        format!(
                            "`{0}:` needs a value after it, like `{0}: something`, or `{0}: *` for any value.",
                            field.text
                        ),
                        field.at.join(operator_at),
                    ));
                }

                let values = self.list_of_values()?;
                Ok(Query::Match {
                    field: Some(field),
                    values,
                })
            }
            Some((op, width)) => {
                self.at += width;
                let operator_at = self.span(self.at - width, self.at);
                self.skip_space();

                if self.done()
                    || self
                        .peek()
                        .is_some_and(|next| matches!(next, '(' | ')' | '<' | '>'))
                    || self.at_joining_keyword()
                {
                    return Err(KqlError::new(
                        format!(
                            "`{}` needs a value after it, like `{} {} 100`.",
                            op.symbol(),
                            field.text,
                            op.symbol()
                        ),
                        operator_at,
                    ));
                }

                let value = self.value()?;
                Ok(Query::Range { field, op, value })
            }
        }
    }

    /// Whether `or`, `and` or `not` comes next, as a keyword.
    fn at_joining_keyword(&self) -> bool {
        self.keyword_at(self.at).is_some()
    }

    /// The literal before `:` or a comparison, as a field's name.
    fn field_name(literal: Literal) -> Result<Name, KqlError> {
        let text = literal.text();

        if text.is_empty() {
            return Err(KqlError::new("A field's name is missing here.", literal.at));
        }

        // Words before a field: `GET /orders status: 500`.
        if !literal.quoted
            && let Some(split) = text.rfind(char::is_whitespace)
        {
            let field = &text[split + 1..];
            let before = text[..split].trim_end();

            return Err(KqlError::new(
                format!(
                    "Put `and` or `or` between `{before}` and the field `{field}`, like `{before} and {field}: …`."
                ),
                literal.at,
            ));
        }

        Ok(Name {
            wildcard: literal.has_wildcard() && !literal.quoted,
            text,
            at: literal.at,
        })
    }

    fn list_of_values(&mut self) -> Result<Values, KqlError> {
        if self.peek() == Some('(') {
            let open = self.here();
            self.at += 1;
            self.skip_space();

            if self.peek() == Some(')') {
                return Err(KqlError::new(
                    "These parentheses are empty.",
                    open.join(self.here()),
                ));
            }

            if self.done() {
                return Err(KqlError::new("This `(` is never closed.", open));
            }

            let values = self.or_values()?;
            self.skip_space();

            if self.peek() != Some(')') {
                return Err(if self.done() {
                    KqlError::new("This `(` is never closed.", open)
                } else {
                    self.leftover()
                });
            }

            self.at += 1;
            return Ok(values);
        }

        Ok(Values::One(self.value()?))
    }

    /// One value after a field. When a field's name follows it without `and` or `or`
    /// between them, that is what is said, since it is the slip made most often.
    fn value(&mut self) -> Result<Literal, KqlError> {
        let literal = self.literal(true)?;
        let after = self.at;
        self.skip_space();
        let next = self.peek();
        self.at = after;

        if !literal.quoted
            && matches!(next, Some(':' | '<' | '>'))
            && let text = literal.text()
            && let Some(split) = text.rfind(char::is_whitespace)
        {
            let field = &text[split + 1..];
            let before = text[..split].trim_end();

            return Err(KqlError::new(
                format!(
                    "Put `and` or `or` between `{before}` and the field `{field}`, like `{before} and {field}: …`."
                ),
                literal.at,
            ));
        }

        Ok(literal)
    }

    fn or_values(&mut self) -> Result<Values, KqlError> {
        let mut parts = vec![self.and_values()?];

        while self.joining(Keyword::Or)? {
            parts.push(self.and_values()?);
        }

        Ok(if parts.len() == 1 {
            parts.remove(0)
        } else {
            Values::Or(parts)
        })
    }

    fn and_values(&mut self) -> Result<Values, KqlError> {
        let mut parts = vec![self.not_values()?];

        while self.joining(Keyword::And)? {
            parts.push(self.not_values()?);
        }

        Ok(if parts.len() == 1 {
            parts.remove(0)
        } else {
            Values::And(parts)
        })
    }

    fn not_values(&mut self) -> Result<Values, KqlError> {
        self.skip_space();

        if self.negation()?.is_some() {
            return Ok(Values::Not(Box::new(self.not_values()?)));
        }

        self.list_of_values()
    }

    /// A quoted phrase, or an unquoted value. After a field (`value`), a colon inside the
    /// first word is part of the word.
    fn literal(&mut self, value: bool) -> Result<Literal, KqlError> {
        if self.peek() == Some('"') {
            return self.quoted();
        }

        let start = self.at;
        let mut pieces: Vec<Piece> = Vec::new();
        let mut text = String::new();
        // Where the value's text ends, before any spaces after it.
        let mut end = self.at;
        let mut words = 1;

        let flush = |text: &mut String, pieces: &mut Vec<Piece>| {
            if !text.is_empty() {
                pieces.push(Piece::Text(std::mem::take(text)));
            }
        };

        while let Some(character) = self.peek() {
            if character.is_whitespace() {
                // Spaces belong to the value only when more of it comes after them.
                let mut next = self.at;
                while self.peek_at(next).is_some_and(char::is_whitespace) {
                    next += 1;
                }

                let continues = self
                    .peek_at(next)
                    .is_some_and(|after| !SPECIAL.contains(&after) || after == '\\')
                    && self.keyword_at(next).is_none();

                if !continues {
                    break;
                }

                text.extend(&self.chars[self.at..next]);
                self.at = next;
                words += 1;
                continue;
            }

            // Two colons never part a field from its value: `app::jobs` is one word. One
            // colon does, unless it is inside the first word of a value.
            if character == ':' {
                let double = self.peek_at(self.at + 1) == Some(':');

                if double || (value && words == 1) {
                    let width = if double { 2 } else { 1 };
                    text.extend(&self.chars[self.at..self.at + width]);
                    self.at += width;
                    end = self.at;
                    continue;
                }
            }

            if character == '\\' {
                let escape = self.here();
                self.at += 1;
                let Some(escaped) = self.peek() else {
                    return Err(KqlError::new(
                        "A backslash at the end of the query keeps nothing. Remove it, or write `\\\\` for a backslash.",
                        escape,
                    ));
                };

                match escaped {
                    't' => text.push('\t'),
                    'n' => text.push('\n'),
                    'r' => text.push('\r'),
                    'u' if self.hex4(self.at + 1).is_some() => {
                        if let Some(decoded) = self.hex4(self.at + 1) {
                            text.push(decoded);
                        }
                        self.at += 4;
                    }
                    other => text.push(other),
                }

                self.at += 1;
                end = self.at;
                continue;
            }

            if character == '*' {
                flush(&mut text, &mut pieces);
                pieces.push(Piece::Any);
                self.at += 1;
                end = self.at;
                continue;
            }

            if SPECIAL.contains(&character) {
                break;
            }

            // A keyword can't start a value: `not` alone, `or` alone.
            if self.at == start && self.keyword_at(self.at).is_some() {
                break;
            }

            text.push(character);
            self.at += 1;
            end = self.at;
        }

        flush(&mut text, &mut pieces);
        self.at = end;

        if pieces.is_empty() {
            return Err(match self.peek() {
                Some(')') => KqlError::new("This `)` closes nothing.", self.here()),
                Some(':') => {
                    KqlError::new("A field's name is missing before this `:`.", self.here())
                }
                Some('<' | '>') => KqlError::new(
                    "A field's name is missing before this comparison.",
                    self.here(),
                ),
                Some(_) if self.keyword_at(self.at).is_some() => {
                    let (keyword, finish) =
                        self.keyword_at(self.at).unwrap_or((Keyword::Or, self.at));
                    KqlError::new(
                        format!("`{}` needs something before it.", keyword.word()),
                        self.span(self.at, finish),
                    )
                }
                _ => KqlError::new("Something is missing here.", self.here()),
            });
        }

        Ok(Literal {
            pieces,
            quoted: false,
            at: self.span(start, end),
        })
    }

    /// The character of four hexadecimal digits from character `index` on, as in `\u00e9`.
    fn hex4(&self, index: usize) -> Option<char> {
        let digits: String = self.chars.get(index..index + 4)?.iter().collect();

        if digits.len() != 4 {
            return None;
        }

        u32::from_str_radix(&digits, 16)
            .ok()
            .and_then(char::from_u32)
    }

    fn quoted(&mut self) -> Result<Literal, KqlError> {
        let start = self.at;
        self.at += 1;
        let mut text = String::new();

        loop {
            let Some(character) = self.peek() else {
                return Err(KqlError::new(
                    "This quote is never closed. Add a `\"` at the end of the phrase.",
                    self.span(start, start + 1),
                ));
            };

            match character {
                '"' => {
                    self.at += 1;
                    break;
                }
                '\\' => match self.peek_at(self.at + 1) {
                    Some(escaped @ ('"' | '\\')) => {
                        text.push(escaped);
                        self.at += 2;
                    }
                    Some('t') => {
                        text.push('\t');
                        self.at += 2;
                    }
                    Some('n') => {
                        text.push('\n');
                        self.at += 2;
                    }
                    Some('r') => {
                        text.push('\r');
                        self.at += 2;
                    }
                    Some('u') if self.hex4(self.at + 2).is_some() => {
                        if let Some(decoded) = self.hex4(self.at + 2) {
                            text.push(decoded);
                        }
                        self.at += 6;
                    }
                    _ => {
                        text.push('\\');
                        self.at += 1;
                    }
                },
                other => {
                    text.push(other);
                    self.at += 1;
                }
            }
        }

        Ok(Literal {
            pieces: if text.is_empty() {
                Vec::new()
            } else {
                vec![Piece::Text(text)]
            },
            quoted: true,
            at: self.span(start, self.at),
        })
    }

    /// What is left after a whole query: it doesn't belong to it.
    fn leftover(&self) -> KqlError {
        match self.peek() {
            Some(')') => KqlError::new("This `)` closes nothing.", self.here()),
            Some(':') => KqlError::new(
                "This `:` comes after a value, not a field. Put the field's name before it.",
                self.here(),
            ),
            _ => {
                if let Some((Keyword::Not, end)) = self.keyword_at(self.at) {
                    return KqlError::new(
                        "Write `and not` or `or not` here: `not` alone doesn't join two parts.",
                        self.span(self.at, end),
                    );
                }

                KqlError::new(
                    "This doesn't follow from what comes before it. Join the parts with `and` or `or`, or put quotes around a phrase.",
                    self.span(self.at, self.chars.len()),
                )
            }
        }
    }
}
