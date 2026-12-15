//! Kibana Query Language: how every list of the dashboard is searched.
//!
//! A query is read once into a [`Query`], then checked against the fields of the list it
//! searches (a [`Schema`]) into a [`Plan`]. A plan can be turned into a database condition,
//! for the lists read from a table, or matched against rows the dashboard has added up itself.
//! The two give the same answer for the same rows.

mod parse;
mod plan;
pub(crate) mod schema;
mod sql;
#[cfg(test)]
mod tests;
mod values;

pub(crate) use parse::parse;
pub(crate) use plan::{Datum, Plan, Record};
pub(crate) use schema::Schema;
pub(crate) use sql::Dialect;

use serde_json::{Value, json};

/// Where something is in the query, in UTF-16 code units, as a browser counts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct At {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

impl At {
    const fn join(self, other: Self) -> Self {
        Self {
            start: if self.start < other.start {
                self.start
            } else {
                other.start
            },
            end: if self.end > other.end {
                self.end
            } else {
                other.end
            },
        }
    }
}

/// What is wrong with a query, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KqlError {
    pub(crate) message: String,
    pub(crate) at: At,
}

impl KqlError {
    pub(crate) fn new(message: impl Into<String>, at: At) -> Self {
        Self {
            message: message.into(),
            at,
        }
    }

    /// The error as the dashboard shows it: the sentence, and what to underline.
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "message": self.message,
            "error": { "start": self.at.start, "end": self.at.end },
        })
    }
}

/// A query, as it was written.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Query {
    Or(Vec<Query>),
    And(Vec<Query>),
    Not(Box<Query>, At),
    /// `field: values`, or values alone, which search the list's usual fields.
    Match {
        field: Option<Name>,
        values: Values,
    },
    /// `field < value`, and the other comparisons.
    Range {
        field: Name,
        op: Op,
        value: Literal,
    },
}

/// What a field is matched against: one value, or several joined by `or`, `and` and `not`
/// inside parentheses.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Values {
    One(Literal),
    Or(Vec<Values>),
    And(Vec<Values>),
    Not(Box<Values>),
}

/// A field's name as written. It may hold `*`, which stands for any characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Name {
    pub(crate) text: String,
    pub(crate) wildcard: bool,
    pub(crate) at: At,
}

/// A value as written: quoted, or not, with `*` standing for any characters when it isn't.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Literal {
    pub(crate) pieces: Vec<Piece>,
    pub(crate) quoted: bool,
    pub(crate) at: At,
}

/// Part of a value: text, or a wildcard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Piece {
    Text(String),
    Any,
}

impl Literal {
    /// The value's text, with `*` for each wildcard.
    pub(crate) fn text(&self) -> String {
        self.pieces
            .iter()
            .map(|piece| match piece {
                Piece::Text(text) => text.as_str(),
                Piece::Any => "*",
            })
            .collect()
    }

    pub(crate) fn has_wildcard(&self) -> bool {
        self.pieces.iter().any(|piece| matches!(piece, Piece::Any))
    }

    /// `*` alone: any value at all.
    pub(crate) fn is_any(&self) -> bool {
        !self.quoted && self.pieces.iter().all(|piece| matches!(piece, Piece::Any))
    }
}

/// A comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Lt,
    Le,
    Gt,
    Ge,
}

impl Op {
    pub(crate) const fn symbol(self) -> &'static str {
        match self {
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        }
    }
}

/// What a query is read against besides its own text: the moment it runs, and the
/// reader's time zone, for dates written without one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Context {
    /// Milliseconds since the epoch.
    pub(crate) now: i64,
    /// Minutes east of UTC.
    pub(crate) offset_minutes: i32,
}

/// The longest query that is read, in characters. A longer one is refused: cut short, it
/// would be another search, and nobody would have asked for it.
pub(crate) const LIMIT: usize = 2_000;

/// Read and check a query for a list. No query, or one of spaces only, is no plan: every
/// row matches.
pub(crate) fn compile(
    text: Option<&str>,
    schema: &'static Schema,
    context: Context,
) -> Result<Option<Plan>, KqlError> {
    let Some(text) = text else {
        return Ok(None);
    };
    let text: String = text
        .chars()
        .filter(|character| *character != '\0')
        .collect();
    let length = text.chars().count();

    if length > LIMIT {
        let units = |characters: usize| -> usize {
            text.chars().take(characters).map(char::len_utf16).sum()
        };

        // It points at what is over the limit.
        return Err(KqlError::new(
            format!("A search can be {LIMIT} characters long at most. This one is {length}."),
            At {
                start: units(LIMIT),
                end: units(length),
            },
        ));
    }

    match parse(&text)? {
        Some(query) => Plan::new(&query, schema, context).map(Some),
        None => Ok(None),
    }
}
