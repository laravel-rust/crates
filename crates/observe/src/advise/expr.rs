//! What a run of tokens is: a column, an expression made of values only, or something
//! with columns in it.

use super::sql::ColumnRef;
use super::token::{self, Token};

/// Bare words that stand for a value, so they are never the name of a column.
const VALUE_WORDS: [&str; 12] = [
    "null",
    "true",
    "false",
    "unknown",
    "default",
    "current_timestamp",
    "current_date",
    "current_time",
    "localtime",
    "localtimestamp",
    "current_user",
    "session_user",
];

/// Bare words that can stand inside an expression made of values only.
const VALUE_SYNTAX: [&str; 9] = [
    "as", "collate", "interval", "any", "some", "all", "at", "distinct", "array",
];

/// The units of an interval, as in `interval ? day`.
const UNITS: [&str; 16] = [
    "microsecond",
    "second",
    "seconds",
    "minute",
    "minutes",
    "hour",
    "hours",
    "day",
    "days",
    "week",
    "weeks",
    "month",
    "months",
    "quarter",
    "year",
    "years",
];

/// Bare words inside an expression that are part of SQL, not the name of a column.
const NOT_A_COLUMN: [&str; 63] = [
    "against",
    "all",
    "and",
    "any",
    "array",
    "as",
    "asc",
    "at",
    "between",
    "binary",
    "boolean",
    "by",
    "case",
    "cast",
    "collate",
    "desc",
    "distinct",
    "div",
    "else",
    "end",
    "escape",
    "exists",
    "expansion",
    "filter",
    "first",
    "from",
    "glob",
    "ilike",
    "in",
    "interval",
    "is",
    "language",
    "last",
    "like",
    "match",
    "mod",
    "mode",
    "natural",
    "not",
    "nulls",
    "on",
    "or",
    "order",
    "over",
    "partition",
    "regexp",
    "rlike",
    "row",
    "separator",
    "similar",
    "some",
    "sounds",
    "symmetric",
    "then",
    "time",
    "to",
    "using",
    "when",
    "where",
    "with",
    "within",
    "xor",
    "zone",
];

fn is_listed(word: &str, list: &[&str]) -> bool {
    list.iter().any(|listed| word.eq_ignore_ascii_case(listed))
}

/// The column that `tokens` name, when they name a column and nothing else: `a`, `t.a`,
/// `schema.t.a`, or one of those in parentheses.
pub(super) fn as_column(tokens: &[Token]) -> Option<ColumnRef> {
    let mut tokens = tokens;
    while tokens.len() >= 3
        && tokens[0] == Token::Open
        && token::matching_close(tokens, 0) == Some(tokens.len() - 1)
    {
        tokens = &tokens[1..tokens.len() - 1];
    }

    let (qualifier, column) = match tokens {
        [Token::Word(word)] if is_listed(word, &VALUE_WORDS) => return None,
        [column] => (None, column.name()?),
        [qualifier, Token::Dot, column] | [_, Token::Dot, qualifier, Token::Dot, column] => {
            (Some(qualifier.name()?), column.name()?)
        }
        _ => return None,
    };

    Some(ColumnRef {
        qualifier: qualifier.map(str::to_owned),
        column: column.to_owned(),
    })
}

/// Whether `tokens` are an expression made of values only: placeholders, constants,
/// arithmetic on them, casts of them and functions of them. No column takes part.
pub(super) fn is_constant(tokens: &[Token]) -> bool {
    // Whether the token before was part of a type's name, as in `?::double precision`.
    let mut in_type = false;
    let mut after_interval = false;
    // How many lists of values in brackets are open, as in `array[?, ?]`.
    let mut lists = 0_usize;

    if tokens.is_empty() {
        return false;
    }

    for (index, token) in tokens.iter().enumerate() {
        let previous = index.checked_sub(1).map(|before| &tokens[before]);
        let next = tokens.get(index + 1);
        let mut typed = false;

        let fits = match token {
            Token::Value
            | Token::Subquery
            | Token::Ellipsis
            | Token::Comma
            | Token::Open
            | Token::Close
            | Token::Op(_) => true,
            // The brackets of an array type, as in `?::int[]`, or of a list of values.
            Token::Other('[') if in_type => {
                typed = true;
                true
            }
            Token::Other('[') => {
                lists += 1;
                previous.is_some_and(|before| before.is("array"))
            }
            Token::Other(']') if in_type => {
                typed = true;
                true
            }
            Token::Other(']') => {
                let open = lists > 0;
                lists = lists.saturating_sub(1);
                open
            }
            Token::Word(word) => {
                let starts_type = previous
                    .is_some_and(|before| before.is_op("::") || before.is_any(&["as", "collate"]));

                if word.eq_ignore_ascii_case("interval") {
                    after_interval = true;
                }
                if starts_type || in_type {
                    typed = true;
                    true
                } else {
                    next == Some(&Token::Open)
                        || is_listed(word, &VALUE_WORDS)
                        || is_listed(word, &VALUE_SYNTAX)
                        || (after_interval
                            && previous == Some(&Token::Value)
                            && is_listed(word, &UNITS))
                        || (word.eq_ignore_ascii_case("time")
                            && previous.is_some_and(|before| before.is("at")))
                        || (word.eq_ignore_ascii_case("zone")
                            && previous.is_some_and(|before| before.is("time")))
                }
            }
            // The quoted name of a collation, as in `? collate "C"`.
            Token::Name(_) => previous.is_some_and(|before| before.is("collate")),
            Token::Dot | Token::Semicolon | Token::Other(_) => false,
        };

        if !fits {
            return false;
        }
        in_type = typed;
    }

    true
}

/// Every column that `tokens` name, wherever in an expression it stands.
pub(super) fn columns_in(tokens: &[Token]) -> Vec<ColumnRef> {
    let mut found = Vec::new();
    let mut at = 0;

    while let Some(token) = tokens.get(at) {
        let Some(first) = token.name() else {
            at += 1;
            continue;
        };

        let mut names = vec![first];
        let mut end = at + 1;
        while tokens.get(end) == Some(&Token::Dot)
            && let Some(next) = tokens.get(end + 1).and_then(Token::name)
        {
            names.push(next);
            end += 2;
        }

        let previous = at.checked_sub(1).map(|before| &tokens[before]);
        let is_function = tokens.get(end) == Some(&Token::Open);
        // `t.*` names no column.
        let is_star = tokens.get(end) == Some(&Token::Dot);
        let is_type =
            previous.is_some_and(|before| before.is_op("::") || before.is_any(&["as", "collate"]));
        let is_keyword = matches!(token, Token::Word(_))
            && names.len() == 1
            && (is_listed(first, &NOT_A_COLUMN)
                || is_listed(first, &VALUE_WORDS)
                || is_listed(first, &UNITS));

        if !(is_function || is_star || is_type || is_keyword) {
            found.push(ColumnRef {
                qualifier: (names.len() > 1).then(|| names[names.len() - 2].to_owned()),
                column: names[names.len() - 1].to_owned(),
            });
        }
        at = if is_star { end + 1 } else { end };
    }

    found
}
