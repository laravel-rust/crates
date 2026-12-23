//! PostgreSQL's lexical rules, for the SQL this crate writes and the fragments it is given.

use crate::Error;

/// `query`'s SQL and values, as the query builder writes them, for a statement of this crate.
///
/// Since Laravel Rust 0.5, `similar_to`, `cosine_distance` and `db::vector` take a text in place
/// of an embedding. The query builder embeds it when it runs the query itself, and until then
/// keeps it apart from the values, where only the `Debug` output of the SQL shows it. A statement
/// of this crate is run as a raw query, which embeds nothing, so PostgreSQL would be given an
/// empty vector. Such a query is refused instead.
pub(crate) fn compile<M>(
    what: &str,
    query: &laravel::db::Builder<M>,
) -> laravel::Result<laravel::db::Sql> {
    let compiled = query.to_sql()?;
    if format!("{compiled:?}").contains("pending_vectors: [PendingVector {") {
        return Err(Error::invalid(format!(
            "A text that Laravel would embed, passed to `similar_to`, `cosine_distance` or `db::vector`, can't be \
             used with `{what}`. Pass its embedding instead."
        ))
        .into());
    }

    Ok(compiled)
}

/// One quoted identifier, with any `"` inside doubled.
pub(crate) fn quote(name: &str) -> String {
    let mut quoted = String::with_capacity(name.len() + 2);
    quoted.push('"');
    for character in name.chars() {
        if character == '"' {
            quoted.push('"');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

/// A name that may be qualified by its schema, such as `analytics.events`, quoted part by part.
pub(crate) fn quote_path(name: &str) -> String {
    name.split('.').map(quote).collect::<Vec<_>>().join(".")
}

/// Several names, each quoted and qualified as [`quote_path`] does, separated by commas.
pub(crate) fn quote_paths(names: &[String]) -> String {
    names
        .iter()
        .map(|name| quote_path(name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A list of plain column names, quoted and separated by commas.
pub(crate) fn quote_list(names: &[String]) -> String {
    names
        .iter()
        .map(|name| quote(name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A text literal that reads the same whatever the server's escaping settings: an `E'..'`
/// string with backslashes and quotes doubled, as Laravel Rust writes PostgreSQL text.
pub(crate) fn text(value: &str) -> Result<String, Error> {
    if value.contains('\0') {
        return Err(Error::invalid(format!(
            "PostgreSQL text can't contain a NUL character, as `{}` does.",
            value.escape_debug()
        )));
    }
    Ok(format!(
        "E'{}'",
        value.replace('\\', "\\\\").replace('\'', "''")
    ))
}

/// A name written into SQL as it is, such as a text search configuration, an index method or a
/// storage parameter: ASCII letters, digits and `_`, and `.` between parts where `dotted`.
pub(crate) fn name<'a>(what: &str, value: &'a str, dotted: bool) -> Result<&'a str, Error> {
    let part = |part: &str| {
        !part.is_empty()
            && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !part.starts_with(|c: char| c.is_ascii_digit())
    };
    let valid = if dotted {
        value.split('.').all(part)
    } else {
        part(value)
    };
    if valid {
        Ok(value)
    } else {
        Err(Error::invalid(format!(
            "The {what} `{value}` may contain only letters, digits and `_`{}.",
            if dotted {
                ", with `.` between parts"
            } else {
                ""
            }
        )))
    }
}

/// Check SQL that the application wrote itself, such as a column type, an index expression or a
/// trigger's events, before it becomes part of a statement: it must be one piece of a statement,
/// without `;`, comments, unbalanced parentheses or unterminated quotes.
pub(crate) fn fragment<'a>(what: &str, sql: &'a str) -> Result<&'a str, Error> {
    let refuse = |why: &str| Err(Error::invalid(format!("The {what} `{sql}` {why}.")));
    if sql.trim().is_empty() {
        return refuse("is empty");
    }
    let segments = match scan(sql) {
        Ok(segments) => segments,
        Err(Unterminated(kind)) => return refuse(&format!("has an unterminated {kind}")),
    };
    let mut depth = 0_i64;
    for segment in segments {
        match segment.kind {
            Kind::Comment => return refuse("contains a comment"),
            Kind::Code => {
                for character in sql[segment.start..segment.end].chars() {
                    match character {
                        ';' => return refuse("contains `;`"),
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth < 0 {
                                return refuse("closes a parenthesis it didn't open");
                            }
                        }
                        _ => {}
                    }
                }
            }
            Kind::Text | Kind::Identifier | Kind::Dollar => {}
        }
    }
    if depth == 0 {
        Ok(sql)
    } else {
        refuse("leaves a parenthesis open")
    }
}

/// Replace the quoted names in `sql` that `replace` maps, such as the `"VALUE"` that `col("VALUE")`
/// writes, with what it maps them to, leaving text and comments alone.
pub(crate) fn replace_names<'r>(
    sql: &str,
    replace: impl Fn(&str) -> Option<&'r str>,
) -> Result<String, Error> {
    let segments = scan(sql).map_err(|Unterminated(kind)| {
        Error::Unrecognized(format!("{sql} (an unterminated {kind})"))
    })?;
    let mut replaced = String::with_capacity(sql.len());
    for segment in segments {
        let text = &sql[segment.start..segment.end];
        match (segment.kind, replace(text)) {
            (Kind::Identifier, Some(name)) => replaced.push_str(name),
            _ => replaced.push_str(text),
        }
    }
    Ok(replaced)
}

/// A body between dollar quotes, with a tag that the body doesn't contain.
pub(crate) fn dollar_quote(body: &str) -> String {
    let mut tag = String::from("$body$");
    let mut counter = 0;
    while body.contains(&tag) {
        counter += 1;
        tag = format!("$body{counter}$");
    }
    format!("{tag}{body}{tag}")
}

/// Add `offset` to the number of every `$n` placeholder in `sql`, leaving text, quoted names,
/// dollar-quoted bodies and comments alone.
pub(crate) fn renumber(sql: &str, offset: usize) -> Result<String, Error> {
    if offset == 0 {
        return Ok(sql.to_owned());
    }
    let mut renumbered = String::with_capacity(sql.len() + 8);
    let mut copied = 0;
    for (start, end, number) in placeholders(sql)? {
        renumbered.push_str(&sql[copied..start]);
        renumbered.push('$');
        renumbered.push_str(&(number + offset).to_string());
        copied = end;
    }
    renumbered.push_str(&sql[copied..]);
    Ok(renumbered)
}

/// The `$n` placeholders in `sql`, as their byte range and number, in order.
pub(crate) fn placeholders(sql: &str) -> Result<Vec<(usize, usize, usize)>, Error> {
    let segments = scan(sql).map_err(|Unterminated(kind)| {
        Error::Unrecognized(format!("{sql} (an unterminated {kind})"))
    })?;
    let bytes = sql.as_bytes();
    let mut found = Vec::new();
    for segment in segments.iter().filter(|segment| segment.kind == Kind::Code) {
        let mut index = segment.start;
        while index < segment.end {
            let starts_placeholder = bytes[index] == b'$'
                && index + 1 < segment.end
                && bytes[index + 1].is_ascii_digit()
                && (index == 0 || !is_identifier_byte(bytes[index - 1]));
            if starts_placeholder {
                let digits_end = (index + 1..segment.end)
                    .find(|&position| !bytes[position].is_ascii_digit())
                    .unwrap_or(segment.end);
                let number = sql[index + 1..digits_end]
                    .parse()
                    .map_err(|_| Error::Unrecognized(sql.to_owned()))?;
                found.push((index, digits_end, number));
                index = digits_end;
            } else {
                index += 1;
            }
        }
    }
    Ok(found)
}

/// What a stretch of SQL is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// SQL outside quotes and comments.
    Code,
    /// A string literal, plain, `E'..'` or another prefixed form.
    Text,
    /// A quoted identifier.
    Identifier,
    /// A dollar-quoted body.
    Dollar,
    /// A `--` or `/* */` comment.
    Comment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Segment {
    kind: Kind,
    start: usize,
    end: usize,
}

/// A quote or comment that runs to the end of the SQL.
#[derive(Debug)]
struct Unterminated(&'static str);

/// Letters, digits, `_` and `$` continue an identifier, as do the bytes of non-ASCII letters.
const fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

/// Split `sql` into code, literals, quoted names, dollar-quoted bodies and comments, by
/// PostgreSQL's lexical rules. Every special character is ASCII, so the scan works on bytes and
/// only cuts the text at ASCII characters.
fn scan(sql: &str) -> Result<Vec<Segment>, Unterminated> {
    fn push(segments: &mut Vec<Segment>, kind: Kind, start: usize, end: usize) {
        if end > start {
            segments.push(Segment { kind, start, end });
        }
    }

    let bytes = sql.as_bytes();
    let mut segments = Vec::new();
    let mut code_start = 0;
    let mut index = 0;
    while index < bytes.len() {
        let next = bytes.get(index + 1).copied();
        let after_identifier = index > 0 && is_identifier_byte(bytes[index - 1]);
        let (kind, start, end) = match bytes[index] {
            b'\'' => {
                // `E'..'` reads backslash escapes. The letter belongs to the literal only when it
                // doesn't end a longer word.
                let escape = index > code_start
                    && matches!(bytes[index - 1], b'E' | b'e')
                    && (index == 1 || !is_identifier_byte(bytes[index - 2]));
                let end = quoted_end(bytes, index, b'\'', escape).ok_or(Unterminated("string"))?;
                (Kind::Text, if escape { index - 1 } else { index }, end)
            }
            b'"' => {
                let end =
                    quoted_end(bytes, index, b'"', false).ok_or(Unterminated("quoted name"))?;
                (Kind::Identifier, index, end)
            }
            b'-' if next == Some(b'-') => {
                let end = bytes[index..]
                    .iter()
                    .position(|&byte| byte == b'\n')
                    .map_or(bytes.len(), |offset| index + offset + 1);
                (Kind::Comment, index, end)
            }
            b'/' if next == Some(b'*') => {
                let end = block_comment_end(bytes, index).ok_or(Unterminated("comment"))?;
                (Kind::Comment, index, end)
            }
            b'$' if !after_identifier => {
                let Some(tag_end) = dollar_tag(bytes, index) else {
                    index += 1;
                    continue;
                };
                let tag = &bytes[index..tag_end];
                let body_end = bytes[tag_end..]
                    .windows(tag.len())
                    .position(|window| window == tag)
                    .ok_or(Unterminated("dollar-quoted string"))?;
                (Kind::Dollar, index, tag_end + body_end + tag.len())
            }
            _ => {
                index += 1;
                continue;
            }
        };
        push(&mut segments, Kind::Code, code_start, start);
        push(&mut segments, kind, start, end);
        index = end;
        code_start = end;
    }
    push(&mut segments, Kind::Code, code_start, bytes.len());
    Ok(segments)
}

/// The end of a literal or quoted name that starts at `start`, past its closing quote. A doubled
/// quote is part of it, and so is a backslash escape in an `E'..'` string.
fn quoted_end(bytes: &[u8], start: usize, quote: u8, escapes: bool) -> Option<usize> {
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if escapes => index += 2,
            byte if byte == quote => {
                if bytes.get(index + 1) == Some(&quote) {
                    index += 2;
                } else {
                    return Some(index + 1);
                }
            }
            _ => index += 1,
        }
    }
    None
}

/// The end of a block comment, which may nest.
fn block_comment_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut depth = 0;
    let mut index = start;
    while index + 1 < bytes.len() {
        match (bytes[index], bytes[index + 1]) {
            (b'/', b'*') => {
                depth += 1;
                index += 2;
            }
            (b'*', b'/') => {
                depth -= 1;
                index += 2;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => index += 1,
        }
    }
    None
}

/// The end of a dollar-quote tag such as `$$` or `$body$` that starts at `start`, or `None` when
/// the `$` starts no tag, as in the placeholder `$1`.
fn dollar_tag(bytes: &[u8], start: usize) -> Option<usize> {
    let mut index = start + 1;
    match bytes.get(index) {
        Some(b'$') => return Some(index + 1),
        Some(byte) if byte.is_ascii_alphabetic() || *byte == b'_' || *byte >= 0x80 => {}
        _ => return None,
    }
    while let Some(&byte) = bytes.get(index) {
        match byte {
            b'$' => return Some(index + 1),
            byte if byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80 => index += 1,
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_quoted_with_quotes_doubled() {
        assert_eq!(quote("users"), "\"users\"");
        assert_eq!(quote("we\"ird"), "\"we\"\"ird\"");
        assert_eq!(quote_path("analytics.events"), "\"analytics\".\"events\"");
        assert_eq!(
            quote_paths(&["a".into(), "s.b".into()]),
            "\"a\", \"s\".\"b\""
        );
    }

    #[test]
    fn text_doubles_quotes_and_backslashes() {
        assert_eq!(text("it's").unwrap(), "E'it''s'");
        assert_eq!(text(r"a\b").unwrap(), r"E'a\\b'");
        assert!(text("nul\0").is_err());
    }

    #[test]
    fn names_take_letters_digits_and_underscores() {
        assert!(name("language", "english", false).is_ok());
        assert!(name("language", "pg_catalog.english", true).is_ok());
        assert!(name("language", "pg_catalog.english", false).is_err());
        assert!(name("language", "english'", false).is_err());
        assert!(name("language", "", false).is_err());
        assert!(name("language", "1st", false).is_err());
    }

    #[test]
    fn fragments_are_one_piece_of_a_statement() {
        assert!(fragment("type", "numeric(9, 2)").is_ok());
        assert!(fragment("check", "value <> ';' and note <> '--'").is_ok());
        assert!(fragment("expression", "lower(\"e;mail\")").is_ok());
        assert!(fragment("body", "$x$ a; b $x$").is_ok());

        for bad in [
            "int; drop table users",
            "int -- not null",
            "int /* x */",
            "(lower(email)",
            "lower(email))",
            "a) or (b",
            "'open",
            "\"open",
            "",
            "   ",
        ] {
            assert!(fragment("type", bad).is_err(), "{bad} passed");
        }
    }

    #[test]
    fn placeholders_outside_quotes_are_renumbered() {
        let sql = r#"select "$1", '$2', E'it\'s $3', $$ $4 $$, $tag$ $5 $tag$, a$6, $7 -- $8
            /* $9 /* $10 */ */ from t where x = $1 and y = $12"#;
        let renumbered = renumber(sql, 3).unwrap();
        assert!(renumbered.ends_with("x = $4 and y = $15"));
        assert!(
            renumbered
                .contains("\"$1\", '$2', E'it\\'s $3', $$ $4 $$, $tag$ $5 $tag$, a$6, $10 -- $8")
        );
        assert!(renumbered.contains("/* $9 /* $10 */ */"));
        assert_eq!(renumber("select $1", 0).unwrap(), "select $1");
    }

    #[test]
    fn dollar_quotes_pick_a_tag_the_body_lacks() {
        assert_eq!(dollar_quote("select 1"), "$body$select 1$body$");
        assert_eq!(dollar_quote("a $body$ b"), "$body1$a $body$ b$body1$");
    }
}
