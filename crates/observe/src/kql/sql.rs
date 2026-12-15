//! A plan as a condition the database answers.
//!
//! Every test on a column becomes a condition that is true or false, never unknown, so
//! that `not` means the same to the database as it does to a row matched in memory: a row
//! without a user is among the rows whose user isn't 42.
//!
//! A test on one of a row's own fields (a log line's `fields.order`) can't be answered by
//! every database, so the condition only narrows the rows down, and says it isn't exact.

use laravel::db::{self, Condition, Driver, col};
use laravel::time::Timestamp;

use super::Piece;
use super::plan::{Node, Pattern, Place, Plan, Range, Test};
use super::schema::{Field, FieldType, Schema, Stored};

/// How the database at hand reads a `like` pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    /// Nothing escapes `%` and `_` unless the statement names a character for it.
    Sqlite,
    /// A backslash escapes them: PostgreSQL, MySQL and MariaDB.
    Backslash,
}

impl Dialect {
    /// The dialect of the application's database.
    pub(crate) fn current() -> Self {
        match db::default_connection().map(|connection| connection.driver()) {
            Ok(Driver::Sqlite) => Self::Sqlite,
            _ => Self::Backslash,
        }
    }
}

/// How much of a column a pattern has to match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Whole,
    /// Some part of it.
    Inside,
    /// All of it after its first word.
    AfterMethod,
}

/// A plan as a condition.
#[derive(Debug)]
pub(crate) struct Sql {
    pub(crate) condition: Condition,
    /// Whether the condition finds exactly the rows the plan matches. When it doesn't, it
    /// finds those and others, and each row it finds has to be matched against the plan.
    pub(crate) exact: bool,
}

fn always() -> Condition {
    db::all(Vec::<Condition>::new())
}

fn never() -> Condition {
    db::any(Vec::<Condition>::new())
}

/// A whole number for a bound that keeps the same rows: columns hold whole numbers.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the value is clamped to what a column can hold first"
)]
fn whole(value: f64) -> i64 {
    // Far beyond any duration, count or moment a column holds, and well inside an i64.
    const FAR: f64 = 9.0e18;

    value.clamp(-FAR, FAR) as i64
}

/// A `like` pattern for one of the plan's patterns: `%` for each wildcard, and `escape`
/// before itself and before the two characters a `like` reads as wildcards. Without an
/// escape character, the text goes in as it is.
fn like_pattern(pattern: &Pattern, open: bool, escape: Option<char>) -> String {
    let around = open.then_some(&Piece::Any);
    let mut like = String::new();
    let mut after_wildcard = false;

    for piece in around.into_iter().chain(&pattern.pieces).chain(around) {
        match piece {
            // Two wildcards in a row say nothing more than one.
            Piece::Any if after_wildcard => {}
            Piece::Any => {
                like.push('%');
                after_wildcard = true;
            }
            Piece::Text(text) => {
                for character in text.chars() {
                    if let Some(escape) = escape
                        && (character == escape || matches!(character, '%' | '_'))
                    {
                        like.push(escape);
                    }

                    like.push(character);
                }

                after_wildcard = false;
            }
        }
    }

    like
}

/// Whether a pattern's text holds a character that a `like` would read as a wildcard.
fn has_like_wildcards(pattern: &Pattern) -> bool {
    pattern.pieces.iter().any(|piece| match piece {
        Piece::Text(text) => text.contains(['%', '_']),
        Piece::Any => false,
    })
}

/// `column like pattern escape '!'` on SQLite, where nothing escapes `%` and `_` unless
/// the statement names a character for it. The statement has to be written out for each
/// column: the pattern is bound, and a column's name can't be.
fn sqlite_like(column: &str, pattern: &str) -> Option<Condition> {
    let raw = match column {
        "kind" => db::raw!("kind like {pattern} escape '!'"),
        "name" => db::raw!("name like {pattern} escape '!'"),
        "method" => db::raw!("method like {pattern} escape '!'"),
        "path" => db::raw!("path like {pattern} escape '!'"),
        "user_key" => db::raw!("user_key like {pattern} escape '!'"),
        "error" => db::raw!("error like {pattern} escape '!'"),
        "trace_id" => db::raw!("trace_id like {pattern} escape '!'"),
        "uid" => db::raw!("uid like {pattern} escape '!'"),
        "parent_uid" => db::raw!("parent_uid like {pattern} escape '!'"),
        "instance" => db::raw!("instance like {pattern} escape '!'"),
        "release" => db::raw!("release like {pattern} escape '!'"),
        "message" => db::raw!("message like {pattern} escape '!'"),
        "target" => db::raw!("target like {pattern} escape '!'"),
        "fields" => db::raw!("fields like {pattern} escape '!'"),
        "entry_uid" => db::raw!("entry_uid like {pattern} escape '!'"),
        _ => return None,
    };

    Some(raw.into())
}

/// The columns [`sqlite_like`] knows, for the test that every searchable one is among them.
#[cfg(test)]
pub(crate) const SQLITE_LIKE_COLUMNS: [&str; 15] = [
    "kind",
    "name",
    "method",
    "path",
    "user_key",
    "error",
    "trace_id",
    "uid",
    "parent_uid",
    "instance",
    "release",
    "message",
    "target",
    "fields",
    "entry_uid",
];

struct Compiler<'a> {
    schema: &'a Schema,
    dialect: Dialect,
    exact: bool,
}

impl Compiler<'_> {
    /// The condition for a part of the plan, or for its opposite.
    fn node(&mut self, node: &Node, wanted: bool) -> Condition {
        match node {
            // The opposite of "any" is "none": every part's opposite.
            Node::Or(parts) if wanted => db::any(self.parts(parts, true)),
            Node::Or(parts) => db::all(self.parts(parts, false)),
            Node::And(parts) if wanted => db::all(self.parts(parts, true)),
            Node::And(parts) => db::any(self.parts(parts, false)),
            Node::Not(inner) => self.node(inner, !wanted),
            Node::Test(Place::Field(field), test) => {
                let condition = self.test(field, test);

                if wanted { condition } else { !condition }
            }
            Node::Test(place @ (Place::Key(_) | Place::Keys(_)), _) => {
                self.exact = false;

                // The rows that may match are known; the rows that may not match aren't.
                if wanted { self.own(place) } else { always() }
            }
        }
    }

    fn parts(&mut self, parts: &[Node], wanted: bool) -> Vec<Condition> {
        parts.iter().map(|part| self.node(part, wanted)).collect()
    }

    /// The rows that have the own field a test is about: the only ones that can pass it.
    fn own(&self, place: &Place) -> Condition {
        let Some(dynamic) = self.schema.dynamic.as_ref() else {
            return never();
        };

        match place {
            // The fields are kept as JSON, which names a key as `"key":`. A key with a dot in
            // it may also be a path into an object, whose last step is then named that way.
            Place::Key(key) => {
                let named = |key: &str| {
                    let quoted = serde_json::to_string(key).unwrap_or_default();
                    col(dynamic.column).contains(format!("{quoted}:"))
                };
                let last = key.rsplit('.').next().filter(|last| *last != key.as_str());

                col(dynamic.column).is_not_null() & db::any([Some(named(key)), last.map(named)])
            }
            _ => col(dynamic.column).is_not_null(),
        }
    }

    /// One test on one column, as a condition that is never unknown.
    fn test(&mut self, field: &Field, test: &Test) -> Condition {
        // Where a process runs is no column of the row. A plan is settled before it gets
        // here; one that was not finds nothing, which is safer than finding everything.
        if field.placed {
            return never();
        }

        let column = || col(field.column);
        let textual = matches!(field.kind, FieldType::Text | FieldType::Keyword);
        let present = |condition: Condition| {
            if field.nullable {
                column().is_not_null() & condition
            } else {
                condition
            }
        };

        match test {
            Test::Exists if textual => present(column().ne("")),
            Test::Exists if field.nullable => column().is_not_null(),
            Test::Exists => always(),
            Test::Whole(pattern) => {
                // A value that is always kept in one case is compared as it is kept, which
                // an index can answer.
                if let (Some(text), true) = (pattern.plain(), field.stored != Stored::AnyCase) {
                    let text = if field.stored == Stored::Upper {
                        text.to_uppercase()
                    } else {
                        text.to_owned()
                    };

                    return present(column().eq(text));
                }

                let whole = self.like(field, pattern, Reach::Whole);

                // A request's name is kept after its method, `GET /orders`, and is found
                // by the route alone as well.
                if field.after_method {
                    let after = self.like(field, pattern, Reach::AfterMethod);
                    return present(whole | (col("method").is_not_null() & after));
                }

                present(whole)
            }
            Test::Contains(pattern) => present(self.like(field, pattern, Reach::Inside)),
            Test::Between(range) => present(Self::between(field, range)),
            Test::Is(flag) => present(column().eq(*flag)),
            Test::Among(names) => present(column().is_in(names.clone())),
            // Only a row's own fields are tested loosely, and those aren't columns.
            Test::Loose(_) => {
                self.exact = false;
                always()
            }
        }
    }

    /// A column like a pattern, as far as `reach` says.
    fn like(&mut self, field: &Field, pattern: &Pattern, reach: Reach) -> Condition {
        let open = reach == Reach::Inside;
        // One word and a space come before the pattern: the method.
        let placed = |like: String| {
            if reach == Reach::AfterMethod {
                format!("% {like}")
            } else {
                like
            }
        };

        match self.dialect {
            Dialect::Backslash => {
                col(field.column).like(placed(like_pattern(pattern, open, Some('\\'))))
            }
            // Without `%` or `_` in the text there is nothing to escape, and a backslash is
            // a character like any other.
            Dialect::Sqlite if !has_like_wildcards(pattern) => {
                col(field.column).like(placed(like_pattern(pattern, open, None)))
            }
            Dialect::Sqlite => sqlite_like(
                field.column,
                &placed(like_pattern(pattern, open, Some('!'))),
            )
            .unwrap_or_else(|| {
                // A column this module doesn't know by name: `%` and `_` in the text match
                // as wildcards, and the rows found are matched again one by one.
                self.exact = false;
                col(field.column).like(placed(like_pattern(pattern, open, None)))
            }),
        }
    }

    fn between(field: &Field, range: &Range) -> Condition {
        let mut conditions: Vec<Condition> = Vec::new();
        let moment = |millisecond: i64| {
            Timestamp::from_millisecond(millisecond).unwrap_or(Timestamp::UNIX_EPOCH)
        };

        if let Some(low) = range.low {
            // Columns hold whole numbers: at least 1.5 is at least 2, more than 1.5 is more than 1.
            let (value, inclusive) = if low.inclusive {
                (whole(low.value.ceil()), true)
            } else {
                (whole(low.value.floor()), false)
            };

            conditions.push(match (field.kind == FieldType::Time, inclusive) {
                (true, true) => col(field.column).ge(moment(value)),
                (true, false) => col(field.column).gt(moment(value)),
                (false, true) => col(field.column).ge(value),
                (false, false) => col(field.column).gt(value),
            });
        }

        if let Some(high) = range.high {
            let (value, inclusive) = if high.inclusive {
                (whole(high.value.floor()), true)
            } else {
                (whole(high.value.ceil()), false)
            };

            conditions.push(match (field.kind == FieldType::Time, inclusive) {
                (true, true) => col(field.column).le(moment(value)),
                (true, false) => col(field.column).lt(moment(value)),
                (false, true) => col(field.column).le(value),
                (false, false) => col(field.column).lt(value),
            });
        }

        db::all(conditions)
    }
}

impl Plan {
    /// The plan as a condition on the table its list is read from.
    pub(crate) fn to_sql(&self, dialect: Dialect) -> Sql {
        let mut compiler = Compiler {
            schema: self.schema,
            dialect,
            exact: true,
        };
        let condition = compiler.node(&self.root, true);

        Sql {
            condition,
            exact: compiler.exact,
        }
    }
}
