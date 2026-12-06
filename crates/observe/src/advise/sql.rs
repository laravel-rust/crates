//! The shape of a statement: the tables it reads, and the columns it filters, joins, sorts
//! and groups by.

use super::clause;
use super::token::{self, Token};

/// How deep statements inside statements are followed. Deeper ones are left unread.
const MAX_NESTING: u8 = 12;

/// The words that combine two selects into one result.
const SET_OPERATORS: [&str; 4] = ["union", "intersect", "except", "minus"];

/// Words that a statement never ends on.
const UNFINISHED: [&str; 38] = [
    "and", "as", "between", "by", "case", "collate", "cross", "else", "escape", "exists", "from",
    "group", "having", "in", "inner", "interval", "into", "is", "join", "left", "like", "limit",
    "not", "offset", "on", "or", "order", "outer", "right", "select", "set", "then", "union",
    "using", "when", "where", "with", "xor",
];

/// What a statement does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verb {
    /// It reads rows.
    Select,
    /// It adds rows. There is nothing to index for the insert itself.
    Insert,
    /// It changes the rows its WHERE finds.
    Update,
    /// It removes the rows its WHERE finds.
    Delete,
    /// A statement that is recognized but not read, such as `merge`.
    Other,
}

/// A table a statement reads or changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TableRef {
    /// The table's name, without quotes and without a schema.
    pub name: String,
    /// The name the statement gives it, when it gives one.
    pub alias: Option<String>,
}

/// A column as a statement names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ColumnRef {
    /// What stands before the dot: a table's name or its alias.
    pub qualifier: Option<String>,
    /// The column's name, without quotes.
    pub column: String,
}

/// What a comparison lets an index do with a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    /// The column equals a value: `=`, `in (...)`, `is null`. An index can jump to the rows.
    Equal,
    /// The column lies in a range: `<`, `<=`, `>`, `>=`, `between`. An index can read a run
    /// of rows.
    Range,
    /// The comparison cannot use an index on the column as it is written: `<>`, `not in`,
    /// `is not null`, `like`, or the column sits inside a function, a cast or arithmetic.
    Unusable,
}

/// One comparison of a column with a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ColumnUse {
    /// The column.
    pub column: ColumnRef,
    /// What the comparison lets an index do.
    pub kind: Use,
    /// Whether the comparison stands in a JOIN's ON instead of in the WHERE. There it narrows
    /// the table that is joined in, and says nothing about where the statement starts.
    pub joined: bool,
    /// Whether the column equals one of several values: `in (?, ...)`, `in (select ...)`,
    /// `= any(?)`. An index jumps to each of them, but the rows of one value then follow
    /// those of another, in no order of the column that comes next.
    pub several: bool,
}

/// What a statement asks of its tables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shape {
    /// What the statement does.
    pub verb: Verb,
    /// The tables it reads or changes, in the order they appear. The first is the main one.
    /// Subqueries in FROM and common table expressions are not tables: see `derived`.
    pub tables: Vec<TableRef>,
    /// The comparisons of a column with a value that every row has to pass: the ones joined
    /// by AND at the top level of the WHERE, and of each JOIN's ON.
    pub filters: Vec<ColumnUse>,
    /// The pairs of columns that have to be equal, from ON, USING and WHERE.
    pub joins: Vec<(ColumnRef, ColumnRef)>,
    /// The columns of ORDER BY, each with whether it sorts descending. Empty when the
    /// statement sorts by anything but plain columns.
    pub order: Vec<(ColumnRef, bool)>,
    /// The columns of GROUP BY. Empty when the statement groups by anything but plain columns.
    pub group: Vec<ColumnRef>,
    /// Whether the statement asks for a limited number of rows.
    pub limited: bool,
    /// Whether the statement has a WHERE at all.
    pub filtered: bool,
    /// Whether the statement has an ORDER BY at all, readable or not.
    pub sorted: bool,
    /// Whether the statement has a GROUP BY at all, readable or not.
    pub grouped: bool,
    /// Whether something was skipped or not understood, so that advice is less certain.
    pub partial: bool,
    /// The statements inside this one, each with its own shape: subqueries, the sides of a
    /// union, and the bodies of common table expressions.
    pub subqueries: Vec<Shape>,
    /// The names a column can be qualified with that are no tables: the aliases of
    /// subqueries and functions in FROM, and the names of common table expressions. One
    /// without a name is an empty entry, so that the count is right.
    pub derived: Vec<String>,
    /// What the tables whose rows may be missing are qualified with: the ones a left join
    /// joins in, and the ones that stand before a right join. `is null` on a column of
    /// such a table asks for exactly the rows it is missing for.
    pub optional: Vec<String>,
}

impl Shape {
    pub(super) fn new(verb: Verb) -> Self {
        Self {
            verb,
            tables: Vec::new(),
            filters: Vec::new(),
            joins: Vec::new(),
            order: Vec::new(),
            group: Vec::new(),
            limited: false,
            filtered: false,
            sorted: false,
            grouped: false,
            partial: false,
            subqueries: Vec::new(),
            derived: Vec::new(),
            optional: Vec::new(),
        }
    }
}

/// Read a statement as Laravel records it: with every value replaced by `?`.
///
/// Returns `None` when the text is no SELECT, INSERT, UPDATE or DELETE that can be read:
/// a `pragma`, a `begin`, a `create table`, or nothing at all.
pub(crate) fn shape(statement: &str) -> Option<Shape> {
    let (tokens, cut) = token::scan(statement);
    let mut shape = read_statement(&tokens, 0)?;

    // A statement that was cut off where the store's limit fell ends inside a name, inside
    // a parenthesis, or on a word that needs another: all of it less certain.
    let last = tokens
        .iter()
        .rev()
        .find(|token| **token != Token::Semicolon);
    let dangling = last.is_some_and(|token| match token {
        Token::Comma | Token::Dot | Token::Open => true,
        Token::Op(operator) => *operator != "*",
        token => token.is_any(&UNFINISHED),
    });
    if cut || dangling || !token::balanced(&tokens) {
        shape.partial = true;
    }

    Some(shape)
}

/// Read one statement from its tokens. `depth` counts the statements around it.
pub(super) fn read_statement(tokens: &[Token], depth: u8) -> Option<Shape> {
    if depth > MAX_NESTING {
        return None;
    }

    let start = tokens
        .iter()
        .position(|token| *token != Token::Semicolon)
        .unwrap_or(tokens.len());
    let tokens = &tokens[start..];

    // Of several statements only the first is read.
    let end = token::top_level(tokens).find(|index| tokens[*index] == Token::Semicolon);
    let (mut body, more) = match end {
        Some(end) => (
            &tokens[..end],
            tokens[end..].iter().any(|token| *token != Token::Semicolon),
        ),
        None => (tokens, false),
    };

    // `(select ...)` is `select ...`.
    while body.len() >= 2
        && body[0] == Token::Open
        && token::matching_close(body, 0) == Some(body.len() - 1)
    {
        body = &body[1..body.len() - 1];
    }

    let mut shape = if body.first()?.is("with") {
        read_with(body, depth)?
    } else {
        read_query(body, depth)?
    };
    if more {
        shape.partial = true;
    }

    Some(shape)
}

/// `with name as (...), other as (...) select ...`: the statement at the end, with the
/// statements in front of it as its subqueries.
fn read_with(tokens: &[Token], depth: u8) -> Option<Shape> {
    let mut names: Vec<String> = Vec::new();
    let mut bodies = Vec::new();
    let mut at = 1;

    if tokens.get(at)?.is("recursive") {
        at += 1;
    }

    loop {
        names.push(tokens.get(at)?.name()?.to_owned());
        at += 1;

        // The names of its columns.
        if tokens.get(at) == Some(&Token::Open) {
            at = token::matching_close(tokens, at)? + 1;
        }
        if !tokens.get(at)?.is("as") {
            return None;
        }
        at += 1;
        if tokens.get(at)?.is("not") {
            at += 1;
        }
        if tokens.get(at)?.is("materialized") {
            at += 1;
        }
        if tokens.get(at) != Some(&Token::Open) {
            return None;
        }

        let close = token::matching_close(tokens, at)?;
        bodies.extend(read_statement(&tokens[at + 1..close], depth + 1));
        at = close + 1;

        if tokens.get(at) == Some(&Token::Comma) {
            at += 1;
        } else {
            break;
        }
    }

    let mut shape = read_query(tokens.get(at..)?, depth)?;
    bodies.append(&mut shape.subqueries);
    shape.subqueries = bodies;
    shape.partial = true;
    hide(&mut shape, &names);

    Some(shape)
}

/// Inside a `with`, the names it defines stand for its statements, not for tables.
fn hide(shape: &mut Shape, names: &[String]) {
    let is_hidden = |table: &TableRef| {
        names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&table.name))
    };

    for table in shape.tables.iter().filter(|table| is_hidden(table)) {
        shape
            .derived
            .push(table.alias.clone().unwrap_or_else(|| table.name.clone()));
    }
    shape.tables.retain(|table| !is_hidden(table));

    for inner in &mut shape.subqueries {
        hide(inner, names);
    }
}

/// A statement without a `with` in front: one statement, or several joined by `union`.
fn read_query(tokens: &[Token], depth: u8) -> Option<Shape> {
    let first = tokens.first()?;

    // An insert reads the select it takes its rows from itself, unions included.
    if !first.is_any(&["insert", "replace"]) {
        let cuts: Vec<usize> = token::top_level(tokens)
            .filter(|index| tokens[*index].is_any(&SET_OPERATORS))
            .collect();

        if !cuts.is_empty() {
            return read_union(tokens, &cuts, depth);
        }
        // `(select ...) order by ... limit ...`: what follows the parentheses is left out.
        if *first == Token::Open {
            let mut shape = read_side(tokens, depth)?;
            shape.partial = true;
            return Some(shape);
        }
    }

    read_simple(tokens, depth)
}

/// Several selects joined by `union`, `intersect` or `except`. The result has no table of
/// its own: each side is a subquery.
fn read_union(tokens: &[Token], cuts: &[usize], depth: u8) -> Option<Shape> {
    let mut shape = Shape::new(Verb::Select);
    let mut start = 0;

    shape.partial = true;
    for end in cuts.iter().copied().chain([tokens.len()]) {
        let mut side = &tokens[start.min(end)..end];
        if side
            .first()
            .is_some_and(|token| token.is_any(&["all", "distinct"]))
        {
            side = &side[1..];
        }

        shape.subqueries.extend(read_side(side, depth));
        start = end + 1;
    }

    (!shape.subqueries.is_empty()).then_some(shape)
}

/// One side of a union. In parentheses, its sorting and its limit are its own. Without
/// them, what follows the last side sorts and limits the whole result, which no index of
/// one table can do.
fn read_side(side: &[Token], depth: u8) -> Option<Shape> {
    if side.first() == Some(&Token::Open) {
        let close = token::matching_close(side, 0)?;
        return read_statement(&side[1..close], depth + 1);
    }

    let mut shape = read_statement(side, depth + 1)?;
    shape.order.clear();
    shape.sorted = false;
    shape.limited = false;
    shape.partial = true;

    Some(shape)
}

/// One select, insert, update or delete.
fn read_simple(tokens: &[Token], depth: u8) -> Option<Shape> {
    let first = tokens.first()?;
    let verb = if first.is("select") {
        Verb::Select
    } else if first.is("update") {
        Verb::Update
    } else if first.is("delete") {
        Verb::Delete
    } else if first.is_any(&["insert", "replace"]) {
        Verb::Insert
    } else if first.is("merge") {
        Verb::Other
    } else {
        return None;
    };
    let mut shape = Shape::new(verb);

    match verb {
        Verb::Insert => clause::read_insert(tokens, depth, &mut shape)?,
        Verb::Other => shape.partial = true,
        Verb::Select | Verb::Update | Verb::Delete => {
            read_nested(tokens, depth, &mut shape);

            let tokens = token::collapse(tokens);
            match verb {
                Verb::Select => clause::read_select(&tokens, &mut shape),
                Verb::Update => clause::read_update(&tokens, &mut shape)?,
                _ => clause::read_delete(&tokens, &mut shape)?,
            }
        }
    }

    Some(shape)
}

/// Read every statement that sits in parentheses inside this one.
pub(super) fn read_nested(tokens: &[Token], depth: u8, shape: &mut Shape) {
    let mut at = 0;

    while at < tokens.len() {
        if tokens[at] == Token::Open && token::starts_statement(&tokens[at + 1..]) {
            let close = token::matching_close(tokens, at).unwrap_or(tokens.len());

            shape.partial = true;
            shape
                .subqueries
                .extend(read_statement(&tokens[at + 1..close], depth + 1));
            at = close + 1;
        } else {
            at += 1;
        }
    }
}
