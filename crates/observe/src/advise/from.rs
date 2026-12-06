//! The tables a statement reads: its FROM with every join.

use super::condition::{self, Place};
use super::sql::{ColumnRef, Shape, TableRef};
use super::token::{self, Token};

/// How deep joins in parentheses are followed.
const MAX_NESTING: u8 = 8;

/// How a table is attached to the ones before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Join {
    /// Every row needs a partner: `join`, `inner join`, `cross join`, and a comma.
    Inner,
    /// The rows of the tables before it all stay: `left join`.
    Left,
    /// The rows of the joined table all stay, and the tables before it are looked up from
    /// it: `right join`.
    Right,
    /// The rows of both sides all stay: `full join`.
    Full,
}

/// The words that can follow a table's name without being its alias.
const NOT_AN_ALIAS: [&str; 32] = [
    "as",
    "cross",
    "fetch",
    "for",
    "force",
    "full",
    "group",
    "having",
    "ignore",
    "inner",
    "join",
    "lateral",
    "left",
    "limit",
    "lock",
    "natural",
    "offset",
    "on",
    "only",
    "order",
    "outer",
    "partition",
    "returning",
    "right",
    "set",
    "straight_join",
    "tablesample",
    "union",
    "use",
    "using",
    "where",
    "with",
];

/// Read a list of tables with their joins into the shape.
pub(super) fn read(tokens: &[Token], shape: &mut Shape, depth: u8) {
    if depth > MAX_NESTING {
        shape.partial = true;
        return;
    }

    let mut at = 0;
    let mut kind = Join::Inner;
    let mut joined = false;
    // What the tables read so far can be qualified with.
    let mut before: Vec<String> = Vec::new();
    // Where this list's tables start in the shape.
    let first = (shape.tables.len(), shape.derived.len());

    loop {
        let mark = (shape.tables.len(), shape.derived.len());
        let source = read_source(tokens, &mut at, shape, depth);

        if joined {
            if tokens.get(at).is_some_and(|token| token.is("on")) {
                let end = next_separator(tokens, at + 1).unwrap_or(tokens.len());
                let place = Place::On {
                    kind,
                    joined: source.as_deref(),
                };

                condition::read(&tokens[at + 1..end], shape, &place, 0);
                at = end;
            } else if tokens.get(at).is_some_and(|token| token.is("using"))
                && tokens.get(at + 1) == Some(&Token::Open)
            {
                let close = token::matching_close(tokens, at + 1).unwrap_or(tokens.len());

                read_using(&tokens[at + 2..close], &before, source.as_deref(), shape);
                at = close + 1;
            }
        }
        if joined {
            // The tables that the join leaves a row of out when it finds no partner.
            let end = (shape.tables.len(), shape.derived.len());
            match kind {
                Join::Inner => {}
                Join::Left => note_optional(shape, mark, end),
                Join::Right => note_optional(shape, first, mark),
                Join::Full => note_optional(shape, first, end),
            }
        }
        before.extend(source);

        // What attaches the next table.
        loop {
            let Some(token) = tokens.get(at) else { return };

            if *token == Token::Comma {
                kind = Join::Inner;
                at += 1;
                break;
            }
            if let Some((found, natural, length)) = join_at(tokens, at) {
                // Which columns a natural join compares is not written down, and a full
                // join has no side to start from.
                if natural || found == Join::Full {
                    shape.partial = true;
                }
                kind = found;
                at += length;
                break;
            }

            // Something this reader does not know. Carry on at the next table, if there is one.
            shape.partial = true;
            match next_separator(tokens, at + 1) {
                Some(next) => at = next,
                None => return,
            }
        }
        joined = true;
    }
}

/// Note that a row of each table and subquery the shape holds from `from` up to `to` may be
/// missing. Both are counts of the shape's tables and of its subqueries in FROM.
fn note_optional(shape: &mut Shape, from: (usize, usize), to: (usize, usize)) {
    let tables = shape.tables[from.0.min(to.0)..to.0]
        .iter()
        .map(|table| table.alias.as_ref().unwrap_or(&table.name));
    let derived = shape.derived[from.1.min(to.1)..to.1]
        .iter()
        .filter(|name| !name.is_empty());
    let mut found: Vec<String> = tables.chain(derived).cloned().collect();

    found.retain(|name| {
        !shape
            .optional
            .iter()
            .any(|held| held.eq_ignore_ascii_case(name))
    });
    shape.optional.append(&mut found);
}

/// The join keyword that starts at `at`: its kind, whether it is natural, and how many
/// words it has.
fn join_at(tokens: &[Token], at: usize) -> Option<(Join, bool, usize)> {
    let word = |offset: usize, keyword: &str| {
        tokens
            .get(at + offset)
            .is_some_and(|token| token.is(keyword))
    };

    if word(0, "straight_join") {
        return Some((Join::Inner, false, 1));
    }

    let natural = word(0, "natural");
    let mut length = usize::from(natural);
    let kind = if word(length, "inner") || word(length, "cross") {
        length += 1;
        Join::Inner
    } else if word(length, "left") {
        length += 1;
        Join::Left
    } else if word(length, "right") {
        length += 1;
        Join::Right
    } else if word(length, "full") {
        length += 1;
        Join::Full
    } else {
        Join::Inner
    };
    if kind != Join::Inner && word(length, "outer") {
        length += 1;
    }

    word(length, "join").then_some((kind, natural, length + 1))
}

/// The next comma or join keyword at or after `from`, outside parentheses: where the table
/// that is being read, or its condition, ends.
fn next_separator(tokens: &[Token], from: usize) -> Option<usize> {
    let mut depth = 0_usize;

    for (index, token) in tokens.iter().enumerate().skip(from) {
        match token {
            Token::Open => depth += 1,
            Token::Close => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            Token::Comma => return Some(index),
            _ if join_at(tokens, index).is_some() => return Some(index),
            _ => {}
        }
    }

    None
}

/// `using (a, b)`: each column has the same name on both sides.
fn read_using(names: &[Token], before: &[String], joined: Option<&str>, shape: &mut Shape) {
    for item in condition::split_commas(names) {
        let [token] = item else {
            shape.partial = true;
            continue;
        };
        let Some(column) = token.name() else {
            shape.partial = true;
            continue;
        };
        // The column is in the joined table and in one of the tables before it. With one
        // table before, it is that one. With several, the nearest is the best that can be
        // said, and the advice says it is less certain.
        if before.len() != 1 {
            shape.partial = true;
        }

        shape.joins.push((
            ColumnRef {
                qualifier: before.last().cloned(),
                column: column.to_owned(),
            },
            ColumnRef {
                qualifier: joined.map(str::to_owned),
                column: column.to_owned(),
            },
        ));
    }
}

/// Read one table, subquery or function at `at`, with its alias. Returns what its columns
/// can be qualified with.
fn read_source(tokens: &[Token], at: &mut usize, shape: &mut Shape, depth: u8) -> Option<String> {
    while let Some(token) = tokens.get(*at)
        && token.is_any(&["only", "lateral"])
    {
        // A lateral subquery reads the tables before it, row by row.
        if token.is("lateral") {
            shape.partial = true;
        }
        *at += 1;
    }

    let qualifier = match tokens.get(*at)? {
        Token::Subquery => {
            *at += 1;
            let alias = read_alias(tokens, at);
            shape.derived.push(alias.clone().unwrap_or_default());
            alias
        }
        Token::Open => {
            let close = token::matching_close(tokens, *at).unwrap_or(tokens.len());
            let inside = &tokens[*at + 1..close];
            *at = (close + 1).min(tokens.len());

            if inside.first().is_some_and(|token| token.is("values")) {
                // A list of rows that is read like a table.
                let alias = read_alias(tokens, at);
                shape.derived.push(alias.clone().unwrap_or_default());
                alias
            } else {
                // Tables joined inside parentheses.
                read(inside, shape, depth + 1);
                if let Some(alias) = read_alias(tokens, at) {
                    // A name for the whole group hides the names inside it.
                    shape.partial = true;
                    shape.derived.push(alias);
                }
                None
            }
        }
        Token::Word(word)
            if NOT_AN_ALIAS
                .iter()
                .any(|stop| word.eq_ignore_ascii_case(stop)) =>
        {
            return None;
        }
        Token::Word(_) | Token::Name(_) => {
            let name = table_name(tokens, at)?;

            if tokens.get(*at) == Some(&Token::Open) {
                // A function that returns rows, such as `json_each(...)`.
                let close = token::matching_close(tokens, *at).unwrap_or(tokens.len());
                *at = (close + 1).min(tokens.len());

                let alias = read_alias(tokens, at).unwrap_or(name);
                shape.partial = true;
                shape.derived.push(alias.clone());
                Some(alias)
            } else {
                let alias = read_alias(tokens, at);
                let qualifier = alias.clone().unwrap_or_else(|| name.clone());
                shape.tables.push(TableRef { name, alias });
                Some(qualifier)
            }
        }
        _ => return None,
    };

    skip_modifiers(tokens, at, shape);

    qualifier
}

/// Read a name with its schema, `"public"."users"`, and return the name without the schema.
pub(super) fn table_name(tokens: &[Token], at: &mut usize) -> Option<String> {
    let mut name = tokens.get(*at)?.name()?.to_owned();
    *at += 1;

    while tokens.get(*at) == Some(&Token::Dot)
        && let Some(next) = tokens.get(*at + 1).and_then(Token::name)
    {
        name = next.to_owned();
        *at += 2;
    }

    Some(name)
}

/// Read the alias at `at`, with or without `as`.
fn read_alias(tokens: &[Token], at: &mut usize) -> Option<String> {
    if tokens.get(*at)?.is("as") {
        let alias = tokens.get(*at + 1)?.name()?.to_owned();
        *at += 2;
        return Some(alias);
    }

    match tokens.get(*at)? {
        Token::Name(alias) => {
            *at += 1;
            Some(alias.clone())
        }
        Token::Word(alias)
            if !NOT_AN_ALIAS
                .iter()
                .any(|stop| alias.eq_ignore_ascii_case(stop)) =>
        {
            *at += 1;
            Some(alias.clone())
        }
        _ => None,
    }
}

/// Skip what can follow a table and its alias without naming another table.
fn skip_modifiers(tokens: &[Token], at: &mut usize, shape: &mut Shape) {
    let skip_group = |at: &mut usize| {
        if tokens.get(*at) == Some(&Token::Open) {
            *at = token::matching_close(tokens, *at).map_or(tokens.len(), |close| close + 1);
        }
    };

    while let Some(token) = tokens.get(*at) {
        let next = tokens.get(*at + 1);

        if *token == Token::Open {
            // The names an alias gives to the columns: `as t (a, b)`.
            skip_group(at);
        } else if token.is_any(&["use", "force", "ignore"])
            && next.is_some_and(|next| next.is_any(&["index", "key"]))
        {
            // MySQL's index hints. Whoever wrote one has decided which index to use.
            shape.partial = true;
            *at += 2;
            while tokens
                .get(*at)
                .is_some_and(|word| word.is_any(&["for", "join", "order", "group", "by"]))
            {
                *at += 1;
            }
            skip_group(at);
        } else if token.is_any(&["partition", "with"]) && next == Some(&Token::Open) {
            // MySQL's partitions and SQL Server's table hints.
            shape.partial = true;
            *at += 1;
            skip_group(at);
        } else if token.is("tablesample") {
            shape.partial = true;
            *at += 1;
            if tokens.get(*at).is_some_and(|word| word.name().is_some()) {
                *at += 1;
            }
            skip_group(at);
        } else {
            return;
        }
    }
}
