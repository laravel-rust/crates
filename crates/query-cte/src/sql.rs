//! Reading SQL the way each database does: quoting, a scanner that steps over literals, quoted
//! names and comments, placeholder numbering, and the shapes of the statements the query builder
//! writes.

use laravel::db::Driver;

use crate::Error;

/// The quote character the query builder puts around names: `"` on PostgreSQL, a backtick on
/// MySQL, MariaDB and SQLite.
pub(crate) const fn quote_char(driver: Driver) -> char {
    match driver {
        Driver::Postgres => '"',
        Driver::MySql | Driver::MariaDb | Driver::Sqlite => '`',
    }
}

/// Quote one name as the query builder does, doubling the quote character inside it, so that a
/// name never becomes SQL.
pub(crate) fn quote(driver: Driver, name: &str) -> String {
    let quote = quote_char(driver);
    let mut quoted = String::with_capacity(name.len() + 2);
    quoted.push(quote);
    for character in name.chars() {
        if character == quote {
            quoted.push(quote);
        }
        quoted.push(character);
    }
    quoted.push(quote);
    quoted
}

/// Quote a name that may have a schema before it, such as `analytics.events`.
pub(crate) fn quote_path(driver: Driver, path: &str) -> String {
    path.split('.')
        .map(|part| quote(driver, part))
        .collect::<Vec<_>>()
        .join(".")
}

/// Quote a list of names, separated by commas.
pub(crate) fn quote_list(driver: Driver, names: &[String]) -> String {
    names
        .iter()
        .map(|name| quote(driver, name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a token of SQL is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Kind {
    /// A keyword or a name without quotes.
    Word,
    /// A quoted name.
    Quoted,
    /// A string literal, including PostgreSQL's dollar-quoted strings.
    Text,
    /// A placeholder for a bound value: `$1` on PostgreSQL, `?` elsewhere.
    Placeholder,
    /// `(`.
    Open,
    /// `)`.
    Close,
    /// A comment.
    Comment,
    /// Spaces and line breaks.
    Space,
    /// A number, an operator, or any other character.
    Symbol,
}

/// A token, with the depth of parentheses it is at. Both parentheses of a pair are at the depth
/// outside them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Token<'a> {
    pub(crate) kind: Kind,
    pub(crate) text: &'a str,
    pub(crate) start: usize,
    pub(crate) depth: usize,
}

impl Token<'_> {
    pub(crate) const fn end(&self) -> usize {
        self.start + self.text.len()
    }

    /// Whether the token is the keyword `word`, in any case.
    pub(crate) fn is(&self, word: &str) -> bool {
        self.kind == Kind::Word && self.text.eq_ignore_ascii_case(word)
    }

    /// Whether the token says anything, unlike a space or a comment.
    const fn significant(&self) -> bool {
        !matches!(self.kind, Kind::Space | Kind::Comment)
    }
}

fn is_word_start(character: char) -> bool {
    character.is_alphabetic() || character == '_'
}

fn is_word_part(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

/// Split `sql` into tokens the way `driver`'s database reads it.
pub(crate) fn tokens(driver: Driver, sql: &str) -> Result<Vec<Token<'_>>, Error> {
    let mysql = matches!(driver, Driver::MySql | Driver::MariaDb);
    let mut tokens = Vec::new();
    let mut depth = 0usize;
    let mut position = 0;
    let unterminated = |what: &str| {
        Error::invalid(format!(
            "The SQL `{sql}` has an unterminated {what}, so it can't be read."
        ))
    };

    while position < sql.len() {
        let rest = &sql[position..];
        let character = rest.chars().next().unwrap_or_default();
        let next = rest[character.len_utf8()..].chars().next();
        let (kind, length) = match character {
            c if c.is_whitespace() => (
                Kind::Space,
                rest.find(|c: char| !c.is_whitespace())
                    .unwrap_or(rest.len()),
            ),
            '-' if next == Some('-')
                && (!mysql || rest[2..].chars().next().is_none_or(char::is_whitespace)) =>
            {
                (Kind::Comment, rest.find('\n').unwrap_or(rest.len()))
            }
            '#' if mysql => (Kind::Comment, rest.find('\n').unwrap_or(rest.len())),
            '/' if next == Some('*') => {
                let length = block_comment(rest, driver == Driver::Postgres)
                    .ok_or_else(|| unterminated("comment"))?;
                (Kind::Comment, length)
            }
            '\'' => (
                Kind::Text,
                quoted(rest, '\'', mysql).ok_or_else(|| unterminated("string"))?,
            ),
            '"' if mysql => (
                Kind::Text,
                quoted(rest, '"', true).ok_or_else(|| unterminated("string"))?,
            ),
            '"' => (
                Kind::Quoted,
                quoted(rest, '"', false).ok_or_else(|| unterminated("quoted name"))?,
            ),
            '`' if driver != Driver::Postgres => (
                Kind::Quoted,
                quoted(rest, '`', false).ok_or_else(|| unterminated("quoted name"))?,
            ),
            '[' if driver == Driver::Sqlite => (
                Kind::Quoted,
                rest.find(']')
                    .map(|end| end + 1)
                    .ok_or_else(|| unterminated("quoted name"))?,
            ),
            '$' if driver == Driver::Postgres && next.is_some_and(|c| c.is_ascii_digit()) => (
                Kind::Placeholder,
                1 + rest[1..]
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(rest.len() - 1),
            ),
            '$' if driver == Driver::Postgres => match dollar_quoted(rest) {
                Some(Ok(length)) => (Kind::Text, length),
                Some(Err(())) => return Err(unterminated("dollar-quoted string")),
                None => (Kind::Symbol, 1),
            },
            '?' if driver != Driver::Postgres => (
                Kind::Placeholder,
                1 + rest[1..]
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(rest.len() - 1),
            ),
            '(' => (Kind::Open, 1),
            ')' => (Kind::Close, 1),
            c if is_word_start(c) => {
                let length = rest.find(|c: char| !is_word_part(c)).unwrap_or(rest.len());
                // PostgreSQL's escape strings, such as E'it\'s', read backslashes as escapes.
                if driver == Driver::Postgres
                    && length == 1
                    && matches!(c, 'E' | 'e')
                    && rest[1..].starts_with('\'')
                {
                    let string =
                        quoted(&rest[1..], '\'', true).ok_or_else(|| unterminated("string"))?;
                    (Kind::Text, 1 + string)
                } else {
                    (Kind::Word, length)
                }
            }
            c if c.is_ascii_digit() => (
                Kind::Symbol,
                rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
                    .unwrap_or(rest.len()),
            ),
            c => (Kind::Symbol, c.len_utf8()),
        };
        if kind == Kind::Close {
            depth = depth.checked_sub(1).ok_or_else(|| {
                Error::invalid(format!(
                    "The SQL `{sql}` closes a parenthesis it never opened."
                ))
            })?;
        }
        tokens.push(Token {
            kind,
            text: &sql[position..position + length],
            start: position,
            depth,
        });
        if kind == Kind::Open {
            depth += 1;
        }
        position += length;
    }
    if depth > 0 {
        return Err(unterminated("parenthesis"));
    }

    Ok(tokens)
}

/// The length of a string or a quoted name that starts with `quote`, where a doubled quote stands
/// for one, and, with `backslashes`, a backslash escapes the next character.
fn quoted(text: &str, quote: char, backslashes: bool) -> Option<usize> {
    let mut characters = text.char_indices().skip(1);
    while let Some((index, character)) = characters.next() {
        if backslashes && character == '\\' {
            characters.next();
        } else if character == quote {
            if text[index + 1..].starts_with(quote) {
                characters.next();
            } else {
                return Some(index + 1);
            }
        }
    }
    None
}

/// The length of a `/* .. */` comment. PostgreSQL's comments nest.
fn block_comment(text: &str, nested: bool) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = 0;
    while index + 1 < text.len() + 1 {
        let rest = &text[index..];
        if rest.starts_with("/*") {
            depth = if nested || depth == 0 {
                depth + 1
            } else {
                depth
            };
            index += 2;
        } else if rest.starts_with("*/") {
            depth -= 1;
            index += 2;
            if depth == 0 {
                return Some(index);
            }
        } else {
            index += rest.chars().next()?.len_utf8();
        }
    }
    None
}

/// The length of a PostgreSQL dollar-quoted string such as `$body$ .. $body$`, `None` when the
/// `$` doesn't start one, or `Err` when it's never closed.
fn dollar_quoted(text: &str) -> Option<Result<usize, ()>> {
    let tag_length = text[1..].find('$')? + 2;
    let tag = &text[..tag_length];
    let name = &tag[1..tag_length - 1];
    let valid = name.is_empty()
        || (name.starts_with(is_word_start)
            && name.chars().all(|c| c.is_alphanumeric() || c == '_'));
    if !valid {
        return None;
    }
    Some(
        text[tag_length..]
            .find(tag)
            .map(|end| tag_length + end + tag_length)
            .ok_or(()),
    )
}

/// How many placeholders for bound values `sql` has.
pub(crate) fn placeholders(driver: Driver, sql: &str) -> Result<usize, Error> {
    Ok(tokens(driver, sql)?
        .iter()
        .filter(|token| token.kind == Kind::Placeholder)
        .count())
}

/// Add `offset` to the number of each PostgreSQL placeholder, so that `$1` becomes `$4` after
/// three values that come before it.
pub(crate) fn renumber(sql: &str, offset: usize) -> Result<String, Error> {
    if offset == 0 {
        return Ok(sql.to_owned());
    }
    let mut renumbered = String::with_capacity(sql.len() + 8);
    for token in tokens(Driver::Postgres, sql)? {
        if token.kind == Kind::Placeholder {
            let number: usize = token.text[1..]
                .parse()
                .map_err(|_| Error::Unrecognized(sql.to_owned()))?;
            renumbered.push('$');
            renumbered.push_str(&(number + offset).to_string());
        } else {
            renumbered.push_str(token.text);
        }
    }
    Ok(renumbered)
}

/// The tokens of `sql` that say something, at the outermost depth.
fn outer<'a>(tokens: &'a [Token<'a>]) -> impl Iterator<Item = (usize, &'a Token<'a>)> {
    tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| token.depth == 0 && token.significant())
}

/// A union as SQLite's query builder writes it, `select * from (a) union all select * from (b)`,
/// as `a union all b`, which a recursive expression needs: SQLite reads the expression's own name
/// only in a select of the union itself, not in a subquery. `None` when `sql` isn't such a union
/// or a member has an order, a limit or an offset of its own, which needs the subquery.
pub(crate) fn unwrapped_union(sql: &str) -> Result<Option<String>, Error> {
    let tokens = tokens(Driver::Sqlite, sql)?;
    let significant: Vec<(usize, &Token<'_>)> = outer(&tokens).collect();
    let mut members: Vec<(usize, usize)> = Vec::new();
    let mut separators: Vec<&str> = Vec::new();
    let mut index = 0;
    loop {
        let starts_member = significant.len() >= index + 5
            && significant[index].1.is("select")
            && significant[index + 1].1.text == "*"
            && significant[index + 2].1.is("from")
            && significant[index + 3].1.kind == Kind::Open
            && significant[index + 4].1.kind == Kind::Close;
        if !starts_member {
            return Ok(None);
        }
        let (open, close) = (significant[index + 3].0, significant[index + 4].0);
        let own_clauses = tokens[open + 1..close].iter().any(|token| {
            token.depth == 1 && (token.is("order") || token.is("limit") || token.is("offset"))
        });
        if own_clauses {
            return Ok(None);
        }
        members.push((tokens[open].end(), tokens[close].start));
        index += 5;
        match significant.get(index) {
            None => break,
            Some((_, token)) if token.is("union") => {
                let all = significant
                    .get(index + 1)
                    .is_some_and(|(_, token)| token.is("all"));
                separators.push(if all { " union all " } else { " union " });
                index += if all { 2 } else { 1 };
            }
            Some(_) => return Ok(None),
        }
    }
    if members.len() < 2 {
        return Ok(None);
    }

    let mut unwrapped = String::with_capacity(sql.len());
    for (position, (start, end)) in members.iter().enumerate() {
        if position > 0 {
            unwrapped.push_str(separators[position - 1]);
        }
        unwrapped.push_str(&sql[*start..*end]);
    }
    Ok(Some(unwrapped))
}

/// The table a select reads, as the query builder wrote it, with its alias.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Target {
    /// The quoted name, with its schema when it has one.
    pub(crate) table: String,
    /// The quoted alias.
    pub(crate) alias: Option<String>,
    /// What comes after the table and its alias, such as ` where ..`.
    pub(crate) rest: String,
}

/// The table that `sql`, a select the query builder wrote, reads from. `None` when it reads from
/// a subquery, a union or raw SQL instead of a table.
pub(crate) fn target(driver: Driver, sql: &str) -> Result<Option<Target>, Error> {
    let tokens = tokens(driver, sql)?;
    let significant: Vec<(usize, &Token<'_>)> = outer(&tokens).collect();
    if !significant
        .first()
        .is_some_and(|(_, token)| token.is("select"))
    {
        return Ok(None);
    }
    let Some(from) = significant.iter().position(|(_, token)| token.is("from")) else {
        return Ok(None);
    };
    let mut index = from + 1;
    let Some((first, token)) = significant.get(index) else {
        return Ok(None);
    };
    if token.kind != Kind::Quoted {
        return Ok(None);
    }
    let mut last = *first;
    index += 1;
    // A schema before the table: `"analytics"."events"`.
    if significant
        .get(index)
        .is_some_and(|(_, token)| token.text == ".")
        && significant
            .get(index + 1)
            .is_some_and(|(_, token)| token.kind == Kind::Quoted)
    {
        last = significant[index + 1].0;
        index += 2;
    }
    let table = sql[tokens[*first].start..tokens[last].end()].to_owned();
    let mut end = tokens[last].end();
    let mut alias = None;
    if significant
        .get(index)
        .is_some_and(|(_, token)| token.is("as"))
        && let Some((position, token)) = significant.get(index + 1)
        && token.kind == Kind::Quoted
    {
        alias = Some(token.text.to_owned());
        end = tokens[*position].end();
    }

    Ok(Some(Target {
        table,
        alias,
        rest: sql[end..].to_owned(),
    }))
}

/// The first clause of `rest`, what follows a write's table, that an update or a delete can't
/// have: a join, `having`, an order, a limit or an offset. The query builder refuses the same
/// clauses in its own updates and deletes.
pub(crate) fn clause_a_write_refuses(
    driver: Driver,
    rest: &str,
) -> Result<Option<&'static str>, Error> {
    const JOINS: [&str; 7] = ["join", "inner", "left", "right", "cross", "full", "natural"];
    let tokens = tokens(driver, rest)?;
    let mut filtered = false;
    for (_, token) in outer(&tokens) {
        if token.is("where") {
            filtered = true;
            continue;
        }
        // The joins come before the filter, where `left(..)` may be a function.
        if !filtered && JOINS.iter().any(|word| token.is(word)) {
            return Ok(Some("a join"));
        }
        let clause = if token.is("having") {
            "`having`"
        } else if token.is("order") {
            "`order_by`"
        } else if token.is("limit") {
            "`limit`"
        } else if token.is("offset") {
            "`offset`"
        } else {
            continue;
        };
        return Ok(Some(clause));
    }
    Ok(None)
}

/// Whether `sql`, a select the query builder wrote, locks the rows it reads, which sends it to
/// the write connection.
pub(crate) fn locks_rows(driver: Driver, sql: &str) -> Result<bool, Error> {
    let tokens = tokens(driver, sql)?;
    let words: Vec<&Token<'_>> = outer(&tokens).map(|(_, token)| token).collect();
    Ok(words.windows(2).any(|pair| {
        (pair[0].is("for") && (pair[1].is("update") || pair[1].is("share")))
            || (pair[0].is("lock") && pair[1].is("in"))
    }))
}

/// `sql` without `prefix` and `suffix`, which the query builder writes around the part this crate
/// needs.
pub(crate) fn between<'a>(sql: &'a str, prefix: &str, suffix: &str) -> Result<&'a str, Error> {
    sql.strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(suffix))
        .ok_or_else(|| Error::Unrecognized(sql.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(driver: Driver, sql: &str) -> Vec<(Kind, &str)> {
        tokens(driver, sql)
            .unwrap()
            .into_iter()
            .filter(|token| token.kind != Kind::Space)
            .map(|token| (token.kind, token.text))
            .collect()
    }

    #[test]
    fn names_are_quoted_as_the_query_builder_quotes_them() {
        assert_eq!(quote(Driver::Postgres, "tree"), "\"tree\"");
        assert_eq!(quote(Driver::Postgres, "a\"b"), "\"a\"\"b\"");
        assert_eq!(quote(Driver::MySql, "a`b"), "`a``b`");
        assert_eq!(quote(Driver::Sqlite, "tree"), "`tree`");
        assert_eq!(quote_path(Driver::MariaDb, "app.users"), "`app`.`users`");
        assert_eq!(
            quote_list(Driver::Postgres, &["id".into(), "depth".into()]),
            "\"id\", \"depth\""
        );
    }

    #[test]
    fn the_scanner_steps_over_literals_names_and_comments() {
        assert_eq!(
            kinds(
                Driver::Postgres,
                "select '$1', \"$2\", $3 -- $4\n/* $5 /* $6 */ */ $$ $7 $$ $tag$x$tag$ a$8"
            ),
            [
                (Kind::Word, "select"),
                (Kind::Text, "'$1'"),
                (Kind::Symbol, ","),
                (Kind::Quoted, "\"$2\""),
                (Kind::Symbol, ","),
                (Kind::Placeholder, "$3"),
                (Kind::Comment, "-- $4"),
                (Kind::Comment, "/* $5 /* $6 */ */"),
                (Kind::Text, "$$ $7 $$"),
                (Kind::Text, "$tag$x$tag$"),
                (Kind::Word, "a$8"),
            ]
        );
        assert_eq!(
            kinds(Driver::Postgres, "E'it\\'s' 'it''s' ?"),
            [
                (Kind::Text, "E'it\\'s'"),
                (Kind::Text, "'it''s'"),
                (Kind::Symbol, "?")
            ]
        );
        assert_eq!(
            kinds(
                Driver::MySql,
                "select 'a\\'?', \"?\", `?`, ? # ?\n-- ?\n--?"
            ),
            [
                (Kind::Word, "select"),
                (Kind::Text, "'a\\'?'"),
                (Kind::Symbol, ","),
                (Kind::Text, "\"?\""),
                (Kind::Symbol, ","),
                (Kind::Quoted, "`?`"),
                (Kind::Symbol, ","),
                (Kind::Placeholder, "?"),
                (Kind::Comment, "# ?"),
                (Kind::Comment, "-- ?"),
                (Kind::Symbol, "-"),
                (Kind::Symbol, "-"),
                (Kind::Placeholder, "?"),
            ]
        );
        assert_eq!(
            kinds(Driver::Sqlite, "[a?] \"b?\" ?2"),
            [
                (Kind::Quoted, "[a?]"),
                (Kind::Quoted, "\"b?\""),
                (Kind::Placeholder, "?2")
            ]
        );
    }

    #[test]
    fn unterminated_sql_is_an_error() {
        for sql in [
            "select 'a",
            "select \"a",
            "select (1",
            "select 1)",
            "/* a",
            "$x$ a",
        ] {
            assert!(tokens(Driver::Postgres, sql).is_err(), "{sql}");
        }
    }

    #[test]
    fn placeholders_are_counted_and_renumbered() {
        assert_eq!(
            placeholders(Driver::Postgres, "a = $1 and b = '$2' and c = $2").unwrap(),
            2
        );
        assert_eq!(placeholders(Driver::MySql, "a = ? and b = '?'").unwrap(), 1);
        assert_eq!(
            renumber("a = $1 and b in ($2, $10) and c = '$1' and d$1 = 1", 3).unwrap(),
            "a = $4 and b in ($5, $13) and c = '$1' and d$1 = 1"
        );
        assert_eq!(renumber("a = $1", 0).unwrap(), "a = $1");
    }

    #[test]
    fn sqlite_unions_lose_the_subqueries_around_their_members() {
        assert_eq!(
            unwrapped_union("select * from (select 1) union all select * from (select n + 1 from `t` where (n < 3))")
                .unwrap()
                .as_deref(),
            Some("select 1 union all select n + 1 from `t` where (n < 3)")
        );
        assert_eq!(
            unwrapped_union("select * from (select 1) union select * from (select 2) union all select * from (select 3)")
                .unwrap()
                .as_deref(),
            Some("select 1 union select 2 union all select 3")
        );
        // A member with its own limit needs its subquery, and a derived table isn't a union.
        assert_eq!(
            unwrapped_union("select * from (select 1 limit 1) union all select * from (select 2)")
                .unwrap(),
            None
        );
        assert_eq!(
            unwrapped_union("select * from (select 1) as `x`").unwrap(),
            None
        );
        assert_eq!(
            unwrapped_union(
                "select * from (select 1) union all select * from (select 2) order by `n` asc"
            )
            .unwrap(),
            None
        );
        // A limit inside a member's own subquery is the member's business.
        assert_eq!(
            unwrapped_union("select * from (select * from (select 1 limit 1)) union all select * from (select 2)")
                .unwrap()
                .as_deref(),
            Some("select * from (select 1 limit 1) union all select 2")
        );
    }

    #[test]
    fn the_target_of_a_write_is_read_from_its_select() {
        let target = super::target(
            Driver::Postgres,
            "select * from \"posts\" as \"p\" where \"p\".\"id\" = $1",
        )
        .unwrap()
        .unwrap();
        assert_eq!(target.table, "\"posts\"");
        assert_eq!(target.alias.as_deref(), Some("\"p\""));
        assert_eq!(target.rest, " where \"p\".\"id\" = $1");

        let target = super::target(
            Driver::MySql,
            "select `id`, (select 1 from `x`) from `app`.`users`",
        )
        .unwrap()
        .unwrap();
        assert_eq!(target.table, "`app`.`users`");
        assert_eq!(target.alias, None);
        assert_eq!(target.rest, "");

        assert_eq!(
            super::target(Driver::Sqlite, "select * from (select 1) as `x`").unwrap(),
            None
        );
        assert_eq!(
            super::target(Driver::Sqlite, "select * from generate_series(1, 3)").unwrap(),
            None
        );
    }

    #[test]
    fn writes_refuse_the_clauses_the_query_builder_refuses() {
        let refused = |rest| clause_a_write_refuses(Driver::Postgres, rest).unwrap();
        assert_eq!(refused(""), None);
        assert_eq!(
            refused(" where \"a\" in (select \"a\" from \"b\" order by \"a\" limit 1)"),
            None
        );
        assert_eq!(
            refused(" inner join \"u\" on \"u\".\"id\" = \"posts\".\"user_id\""),
            Some("a join")
        );
        assert_eq!(
            refused(" where \"a\" = $1 order by \"id\" asc"),
            Some("`order_by`")
        );
        assert_eq!(refused(" where \"a\" = $1 limit 1"), Some("`limit`"));
        assert_eq!(
            refused(" where \"a\" = $1 group by \"a\" having count(*) > 1"),
            Some("`having`")
        );
    }

    #[test]
    fn row_locks_are_found() {
        assert!(
            locks_rows(
                Driver::Postgres,
                "select * from \"a\" for update skip locked"
            )
            .unwrap()
        );
        assert!(locks_rows(Driver::MySql, "select * from `a` lock in share mode").unwrap());
        assert!(
            !locks_rows(
                Driver::MySql,
                "select * from `a` where `x` in (select 1 for update)"
            )
            .unwrap()
        );
        assert!(!locks_rows(Driver::Postgres, "select 'for update' from \"a\"").unwrap());
    }
}
