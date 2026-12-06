//! The clauses of one statement: where each starts, and what each says.

use super::condition::{self, Place};
use super::expr;
use super::from;
use super::sql::{Shape, TableRef, Verb, read_nested, read_statement};
use super::token::{self, Token};

/// The parts of a statement, in the order SQL writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clause {
    /// What follows the verb: a select's columns, an update's table.
    Head,
    Into,
    Set,
    From,
    Using,
    Where,
    Group,
    Having,
    Window,
    Order,
    Limit,
    Offset,
    Fetch,
    Lock,
    Returning,
}

impl Clause {
    /// Where the clause comes in a statement. A clause never starts before one of a lower
    /// rank has ended, which is what keeps the `from` of `is distinct from` out of it.
    const fn rank(self) -> u8 {
        match self {
            Self::Head => 0,
            Self::Into => 1,
            Self::Set => 2,
            Self::From => 3,
            Self::Using => 4,
            Self::Where => 5,
            Self::Group => 6,
            Self::Having => 7,
            Self::Window => 8,
            Self::Order => 9,
            Self::Limit | Self::Offset | Self::Fetch => 10,
            Self::Lock => 11,
            Self::Returning => 12,
        }
    }
}

/// Cut a statement into its clauses, each with the tokens that follow its keyword.
fn clauses(tokens: &[Token], verb: Verb) -> Vec<(Clause, &[Token])> {
    let mut found = Vec::new();
    let mut current = Clause::Head;
    let mut start = 1;

    for index in token::top_level(tokens) {
        if index < start {
            continue;
        }
        if let Some((clause, length)) = clause_at(tokens, index, current, verb) {
            found.push((current, &tokens[start..index]));
            current = clause;
            start = index + length;
        }
    }
    found.push((current, &tokens[start.min(tokens.len())..]));

    found
}

/// The clause that starts with the word at `index`, and how many words its keyword has.
fn clause_at(
    tokens: &[Token],
    index: usize,
    current: Clause,
    verb: Verb,
) -> Option<(Clause, usize)> {
    let token = &tokens[index];
    let next = tokens.get(index + 1);
    let next_is = |keywords: &[&str]| next.is_some_and(|next| next.is_any(keywords));
    let next_is_value = matches!(next, Some(Token::Value | Token::Open | Token::Subquery));
    let rank = current.rank();
    let before = |clause: Clause| rank < clause.rank();
    let select = verb == Verb::Select;
    let paging = rank <= Clause::Limit.rank();
    // MySQL's `force index for order by (...)` is part of the table it follows.
    let hint = index >= 1 && tokens[index - 1].is("for");

    if token.is("from") {
        let after_distinct = index >= 2
            && tokens[index - 1].is("distinct")
            && tokens[index - 2].is_any(&["is", "not"]);
        let allowed = match verb {
            Verb::Select => before(Clause::From),
            Verb::Delete => current == Clause::Head,
            Verb::Update => current == Clause::Set,
            Verb::Insert | Verb::Other => false,
        };
        (allowed && !after_distinct).then_some((Clause::From, 1))
    } else if token.is("into") {
        (select && current == Clause::Head).then_some((Clause::Into, 1))
    } else if token.is("set") {
        (verb == Verb::Update && current == Clause::Head).then_some((Clause::Set, 1))
    } else if token.is("using") {
        (verb == Verb::Delete && current == Clause::From).then_some((Clause::Using, 1))
    } else if token.is("where") {
        before(Clause::Where).then_some((Clause::Where, 1))
    } else if token.is("group") {
        (select && !hint && next_is(&["by"]) && before(Clause::Group)).then_some((Clause::Group, 2))
    } else if token.is("having") {
        (select && before(Clause::Having)).then_some((Clause::Having, 1))
    } else if token.is("window") {
        let named = next.is_some_and(|next| next.name().is_some())
            && tokens.get(index + 2).is_some_and(|after| after.is("as"));
        (select && named && before(Clause::Window)).then_some((Clause::Window, 1))
    } else if token.is("order") {
        (!hint && next_is(&["by"]) && before(Clause::Order)).then_some((Clause::Order, 2))
    } else if token.is("limit") {
        let counted = next_is_value || next.is_some_and(|next| next.is_op("-") || next.is("all"));
        (counted && paging && current != Clause::Limit).then_some((Clause::Limit, 1))
    } else if token.is("offset") {
        (next_is_value && paging && current != Clause::Offset).then_some((Clause::Offset, 1))
    } else if token.is("fetch") {
        (next_is(&["first", "next"]) && paging).then_some((Clause::Fetch, 1))
    } else if token.is("for") {
        let locks = next_is(&["update", "share", "no", "key"]);
        (select && locks && before(Clause::Lock)).then_some((Clause::Lock, 1))
    } else if token.is("lock") {
        (select && next_is(&["in"]) && before(Clause::Lock)).then_some((Clause::Lock, 1))
    } else if token.is("returning") {
        (!select && before(Clause::Returning)).then_some((Clause::Returning, 1))
    } else {
        None
    }
}

pub(super) fn read_select(tokens: &[Token], shape: &mut Shape) {
    let mut aliases = Vec::new();

    for (clause, part) in clauses(tokens, Verb::Select) {
        match clause {
            Clause::Head => aliases = read_selection(part, shape),
            // A window can't be read off an index of one table, and `into` is beyond this
            // reader.
            Clause::Into | Clause::Window => shape.partial = true,
            Clause::From => from::read(part, shape, 0),
            Clause::Where => {
                shape.filtered = true;
                condition::read(part, shape, &Place::Where, 0);
            }
            Clause::Group => {
                shape.grouped = true;
                condition::read_group(part, &aliases, shape);
            }
            Clause::Order => {
                shape.sorted = true;
                condition::read_order(part, &aliases, shape);
            }
            // `limit all` and SQLite's `limit -1` ask for every row.
            Clause::Limit => {
                shape.limited = !part
                    .first()
                    .is_some_and(|token| token.is("all") || token.is_op("-"));
            }
            Clause::Fetch => shape.limited = true,
            Clause::Having
            | Clause::Offset
            | Clause::Lock
            | Clause::Set
            | Clause::Using
            | Clause::Returning => {}
        }
    }
}

/// Read what a select returns. Only two things matter here: whether it counts rows off
/// with a window function, and which of its names stand for something computed. Sorting
/// by such a name is not sorting by a column, even when a column has the same name.
fn read_selection(tokens: &[Token], shape: &mut Shape) -> Vec<String> {
    let mut tokens = tokens;
    let mut aliases = Vec::new();

    if tokens
        .first()
        .is_some_and(|token| token.is_any(&["distinct", "all"]))
    {
        tokens = &tokens[1..];
    }
    // SQL Server's limit.
    if tokens.first().is_some_and(|token| token.is("top")) {
        shape.limited = true;
        tokens = &tokens[1..];
    }

    let windowed = token::top_level(tokens).any(|index| {
        tokens[index].is("over")
            && matches!(
                tokens.get(index + 1),
                Some(Token::Open | Token::Word(_) | Token::Name(_))
            )
    });
    if windowed {
        shape.partial = true;
    }

    for item in condition::split_commas(tokens) {
        let (expression, alias) = match item {
            [expression @ .., word, alias] if word.is("as") => (expression, alias.name()),
            // A name right after an expression names it too: `count(*) total`.
            [.., before, alias] if !matches!(before, Token::Dot | Token::Op(_) | Token::Open) => {
                (&item[..item.len() - 1], alias.name())
            }
            _ => continue,
        };
        let Some(alias) = alias else { continue };
        let same_column = expr::as_column(expression)
            .is_some_and(|column| column.column.eq_ignore_ascii_case(alias));

        if !same_column {
            aliases.push(alias.to_owned());
        }
    }

    aliases
}

pub(super) fn read_update(tokens: &[Token], shape: &mut Shape) -> Option<()> {
    let mut sets = false;

    for (clause, part) in clauses(tokens, Verb::Update) {
        match clause {
            Clause::Head => {
                let mut part = part;
                // `update or ignore`, `update low_priority ignore`.
                loop {
                    match part {
                        [word, _, rest @ ..] if word.is("or") => part = rest,
                        [word, rest @ ..] if word.is_any(&["low_priority", "ignore"]) => {
                            part = rest;
                        }
                        _ => break,
                    }
                }
                from::read(part, shape, 0);
            }
            Clause::Set => sets = true,
            Clause::From => from::read(part, shape, 0),
            Clause::Where => {
                shape.filtered = true;
                condition::read(part, shape, &Place::Where, 0);
            }
            _ => {}
        }
    }

    sets.then_some(())
}

pub(super) fn read_delete(tokens: &[Token], shape: &mut Shape) -> Option<()> {
    let mut reads = false;

    for (clause, part) in clauses(tokens, Verb::Delete) {
        match clause {
            Clause::From => {
                reads = true;
                from::read(part, shape, 0);
            }
            Clause::Using => from::read(part, shape, 0),
            Clause::Where => {
                shape.filtered = true;
                condition::read(part, shape, &Place::Where, 0);
            }
            // The head names the tables to delete from once more (MySQL): nothing new.
            _ => {}
        }
    }

    reads.then_some(())
}

/// An insert has nothing to index. What it selects its rows from has.
pub(super) fn read_insert(tokens: &[Token], depth: u8, shape: &mut Shape) -> Option<()> {
    let mut at = 1;

    // `insert ignore into`, `insert or replace into`, `insert low_priority into`.
    while let Some(token) = tokens.get(at) {
        if token.is("or") {
            at += 2;
        } else if token.is_any(&["ignore", "low_priority", "delayed", "high_priority"]) {
            at += 1;
        } else {
            if token.is("into") {
                at += 1;
            }
            break;
        }
    }

    let name = from::table_name(tokens, &mut at)?;
    shape.tables.push(TableRef { name, alias: None });

    let rest = tokens.get(at..)?;
    let select = token::top_level(rest).find(|index| rest[*index].is_any(&["select", "with"]));
    let (head, source) = match select {
        Some(index) => (&rest[..index], Some(&rest[index..])),
        None => (rest, None),
    };

    read_nested(head, depth, shape);
    if let Some(source) = source {
        // What follows the select belongs to the insert again.
        let end = token::top_level(source)
            .find(|index| {
                source[*index].is("returning")
                    || (source[*index].is("on")
                        && source
                            .get(index + 1)
                            .is_some_and(|next| next.is_any(&["conflict", "duplicate"])))
            })
            .unwrap_or(source.len());

        shape.partial = true;
        shape
            .subqueries
            .extend(read_statement(&source[..end], depth + 1));
    }

    Some(())
}
