//! What a WHERE or an ON says about each column, and the columns of ORDER BY and GROUP BY.

use super::expr::{as_column, columns_in, is_constant};
use super::from::Join;
use super::sql::{ColumnRef, ColumnUse, Shape, Use};
use super::token::{self, Token};

/// How deep conditions in parentheses are followed.
const MAX_NESTING: u8 = 16;

/// Where a condition stands.
#[derive(Debug, Clone, Copy)]
pub(super) enum Place<'a> {
    /// In the WHERE: every row of the result has passed it.
    Where,
    /// In the ON of a join of this kind, which joins in what `joined` names.
    On { kind: Join, joined: Option<&'a str> },
}

/// The kinds of comparison a condition is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Test {
    /// `=`, `<`, `<>` and the like, with what they let an index do.
    Compare(Use),
    /// `is`.
    Is,
    /// `in`, or `not in`.
    In { negated: bool },
    /// `between`, or `not between`.
    Between { negated: bool },
    /// `like`, a regular expression, or another test that reads the whole value.
    Pattern,
}

/// Read a condition into the shape: the comparisons that every row has to pass.
pub(super) fn read(tokens: &[Token], shape: &mut Shape, place: &Place<'_>, depth: u8) {
    if tokens.is_empty() {
        return;
    }
    if depth > MAX_NESTING {
        shape.partial = true;
        return;
    }

    let (parts, alternatives) = split_logic(tokens);
    // With an OR, no single comparison is one that every row has to pass.
    if alternatives {
        shape.partial = true;
        return;
    }

    for part in parts {
        let wrapped = part.len() >= 2
            && part[0] == Token::Open
            && token::matching_close(part, 0) == Some(part.len() - 1);

        if wrapped {
            read(&part[1..part.len() - 1], shape, place, depth + 1);
        } else {
            read_test(part, shape, place);
        }
    }
}

/// Cut a condition at each AND outside parentheses, and say whether it has an OR there.
/// The `and` of `between ? and ?` is no cut, and neither is one inside `case ... end`.
fn split_logic(tokens: &[Token]) -> (Vec<&[Token]>, bool) {
    let mut parts = Vec::new();
    let mut alternatives = false;
    let mut start = 0;
    let mut depth = 0_usize;
    let mut cases = 0_usize;
    let mut between = false;

    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Open => depth += 1,
            Token::Close => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            _ if token.is("case") => cases += 1,
            _ if token.is("end") => cases = cases.saturating_sub(1),
            _ if cases > 0 => {}
            _ if token.is("between") => between = true,
            _ if token.is("and") && between => between = false,
            _ if token.is("and") => {
                parts.push(&tokens[start..index]);
                start = index + 1;
            }
            _ if token.is_any(&["or", "xor"]) => alternatives = true,
            _ => {}
        }
    }
    parts.push(&tokens[start..]);

    (parts, alternatives)
}

/// Cut a list at each comma outside parentheses.
pub(super) fn split_commas(tokens: &[Token]) -> Vec<&[Token]> {
    let mut parts = Vec::new();
    let mut start = 0;

    if tokens.is_empty() {
        return parts;
    }
    for index in token::top_level(tokens) {
        if tokens[index] == Token::Comma {
            parts.push(&tokens[start..index]);
            start = index + 1;
        }
    }
    parts.push(&tokens[start..]);

    parts
}

/// Read one comparison.
fn read_test(part: &[Token], shape: &mut Shape, place: &Place<'_>) {
    let Some(first) = part.first() else { return };

    // The statement inside `exists (...)` is read on its own. What it says about this
    // statement's tables is not something an index of theirs is chosen by.
    if first.is("exists") {
        shape.partial = true;
        return;
    }
    if first.is("not") {
        if part.get(1).is_some_and(|token| token.is("exists")) {
            shape.partial = true;
        } else {
            // `not (a = ?)` and `not a = ?` exclude rows: no index jumps to "everything else".
            mark_unusable(&part[1..], shape, place);
        }
        return;
    }

    let found = token::top_level(part).find_map(|index| test_at(part, index));
    let Some((test, start, end)) = found else {
        // A column on its own, a function, or something else that is true or false.
        mark_unusable(part, shape, place);
        return;
    };
    let left = &part[..start];
    let right = &part[end..];

    match test {
        Test::Compare(kind) => read_comparison(left, right, kind, shape, place),
        Test::Is => read_is(left, right, shape, place),
        Test::In { negated } => read_in(left, right, negated, shape, place),
        Test::Between { negated } => read_between(left, right, negated, shape, place),
        Test::Pattern => {
            mark_unusable(left, shape, place);
            mark_unusable(right, shape, place);
        }
    }
}

/// The test that the token at `index` stands for, with where it starts and ends: a `not`
/// in front of it belongs to it.
fn test_at(part: &[Token], index: usize) -> Option<(Test, usize, usize)> {
    let token = &part[index];
    let negated = index > 0 && part[index - 1].is("not");
    let start = if negated { index - 1 } else { index };

    if let Token::Op(operator) = token {
        let test = match *operator {
            "=" | "==" | "<=>" => Test::Compare(Use::Equal),
            "<" | "<=" | ">" | ">=" => Test::Compare(Use::Range),
            "<>" | "!=" => Test::Compare(Use::Unusable),
            "~" | "~*" | "!~" | "!~*" | "~~" | "~~*" | "!~~" | "!~~*" | "@>" | "<@" | "&&" => {
                Test::Pattern
            }
            _ => return None,
        };
        return Some((test, index, index + 1));
    }

    if token.is("is") {
        Some((Test::Is, index, index + 1))
    } else if token.is("in") {
        Some((Test::In { negated }, start, index + 1))
    } else if token.is("between") {
        Some((Test::Between { negated }, start, index + 1))
    } else if token.is_any(&[
        "like", "ilike", "glob", "regexp", "rlike", "similar", "match", "sounds",
    ]) {
        Some((Test::Pattern, start, index + 1))
    } else {
        None
    }
}

/// `left = right`, `left < right` and the like.
fn read_comparison(
    left: &[Token],
    right: &[Token],
    kind: Use,
    shape: &mut Shape,
    place: &Place<'_>,
) {
    match (as_column(left), as_column(right)) {
        (Some(one), Some(other)) => {
            // Two columns that are equal join their tables. Compared any other way, neither
            // can be looked up by the other.
            if kind == Use::Equal {
                shape.joins.push((one, other));
            } else {
                put(one, Use::Unusable, shape, place);
                put(other, Use::Unusable, shape, place);
            }
        }
        (Some(column), None) if is_constant(right) => {
            put_value(column, collated(kind, right), is_list(right), shape, place);
        }
        (None, Some(column)) if is_constant(left) => {
            put_value(column, collated(kind, left), is_list(left), shape, place);
        }
        _ => {
            let left_constant = is_constant(left);
            let right_constant = is_constant(right);

            // `? = ?` says nothing about any column.
            if left_constant && right_constant {
                return;
            }
            // A column inside a function, a cast or arithmetic is understood: an index on
            // the column itself does not help. Columns on both sides are not.
            if !left_constant && !right_constant {
                shape.partial = true;
            }
            mark_unusable(left, shape, place);
            mark_unusable(right, shape, place);
        }
    }
}

/// `left is null`, `left is not null`, `left is not distinct from right`, and SQLite's
/// `left is right`, which is an equality that counts NULL as a value.
fn read_is(left: &[Token], right: &[Token], shape: &mut Shape, place: &Place<'_>) {
    let negated = right.first().is_some_and(|token| token.is("not"));
    let rest = if negated { &right[1..] } else { right };
    // `is distinct from` means "differs", so `is not distinct from` means "equals".
    let (other, equal) = match rest {
        [distinct, from, other @ ..] if distinct.is("distinct") && from.is("from") => {
            (other, negated)
        }
        other => (other, !negated),
    };
    let kind = if equal { Use::Equal } else { Use::Unusable };

    let Some(column) = as_column(left) else {
        if !is_constant(left) && !is_constant(other) {
            shape.partial = true;
        }
        mark_unusable(left, shape, place);
        mark_unusable(other, shape, place);
        return;
    };

    if let [word] = other
        && word.is("null")
        && equal
        && matches!(place, Place::Where)
        && !shape.optional.is_empty()
    {
        // After a left or right join, `is null` on a column of the table whose rows may be
        // missing asks for the rows that found no partner. That narrows nothing an index
        // on the column could jump to: the table is still looked up by its join column,
        // once for each row.
        let missing = column.qualifier.as_deref().map(|qualifier| {
            shape
                .optional
                .iter()
                .any(|optional| optional.eq_ignore_ascii_case(qualifier))
        });
        match missing {
            Some(true) => {}
            Some(false) => put(column, kind, shape, place),
            // A bare column could be that table's.
            None => shape.partial = true,
        }
    } else if let [word] = other
        && word.is_any(&["true", "false", "unknown"])
    {
        // A test of a boolean. An index on a column of two values is rarely worth having.
        put(column, Use::Unusable, shape, place);
    } else if is_constant(other) {
        put(column, collated(kind, other), shape, place);
    } else if let Some(second) = as_column(other) {
        if equal {
            shape.joins.push((column, second));
        } else {
            put(column, Use::Unusable, shape, place);
            put(second, Use::Unusable, shape, place);
        }
    } else {
        shape.partial = true;
        put(column, Use::Unusable, shape, place);
        mark_unusable(other, shape, place);
    }
}

/// `left in (?, ...)`, `left in (select ...)` and their `not in`.
fn read_in(left: &[Token], right: &[Token], negated: bool, shape: &mut Shape, place: &Place<'_>) {
    let Some(column) = as_column(left) else {
        // `(a, b) in (...)` can use an index on both columns. This reader does not go there.
        if left.first() == Some(&Token::Open) {
            shape.partial = true;
        }
        mark_unusable(left, shape, place);
        mark_unusable(right, shape, place);
        return;
    };
    let values = match right {
        [Token::Subquery | Token::Value] => true,
        [Token::Open, inside @ .., Token::Close] => {
            token::matching_close(right, 0) == Some(right.len() - 1) && is_constant(inside)
        }
        _ => false,
    };

    if values {
        let kind = if negated { Use::Unusable } else { Use::Equal };
        // `in (?)` is a list of one value.
        let one = matches!(right, [Token::Open, Token::Value, Token::Close]);

        put_value(column, collated(kind, right), !one, shape, place);
    } else {
        // A list that names columns, or something else again.
        shape.partial = true;
        put(column, Use::Unusable, shape, place);
        mark_unusable(right, shape, place);
    }
}

/// `left between low and high` and its `not between`.
fn read_between(
    left: &[Token],
    right: &[Token],
    negated: bool,
    shape: &mut Shape,
    place: &Place<'_>,
) {
    let and = token::top_level(right).find(|index| right[*index].is("and"));
    let Some(and) = and else {
        shape.partial = true;
        mark_unusable(left, shape, place);
        mark_unusable(right, shape, place);
        return;
    };
    let (low, high) = (&right[..and], &right[and + 1..]);

    match as_column(left) {
        Some(column) if is_constant(low) && is_constant(high) => {
            let kind = if negated { Use::Unusable } else { Use::Range };
            put(column, collated(kind, right), shape, place);
        }
        // `? between starts_at and ends_at`: the value is compared with each column.
        None if is_constant(left) && !negated => {
            for bound in [low, high] {
                if let Some(column) = as_column(bound) {
                    put(column, Use::Range, shape, place);
                } else if !is_constant(bound) {
                    shape.partial = true;
                    mark_unusable(bound, shape, place);
                }
            }
        }
        _ => {
            if !(is_constant(low) && is_constant(high)) || as_column(left).is_some() {
                shape.partial = true;
            }
            mark_unusable(left, shape, place);
            mark_unusable(low, shape, place);
            mark_unusable(high, shape, place);
        }
    }
}

/// What a comparison with `value` lets an index do. Under a collation that the statement
/// names, the rows are not in the order an ordinary index on the column keeps them.
fn collated(kind: Use, value: &[Token]) -> Use {
    if value.iter().any(|token| token.is("collate")) {
        Use::Unusable
    } else {
        kind
    }
}

/// Whether a value is a list that a column equals one of: `any(?)`, `some(...)`.
fn is_list(value: &[Token]) -> bool {
    matches!(value, [word, Token::Open, ..] if word.is_any(&["any", "some"]))
}

/// Note what a comparison does with a column, and whether it compares the column with
/// several values at once.
fn put_value(column: ColumnRef, kind: Use, several: bool, shape: &mut Shape, place: &Place<'_>) {
    let held = shape.filters.len();

    put(column, kind, shape, place);
    if several
        && kind == Use::Equal
        && let Some(filter) = shape.filters.get_mut(held)
    {
        filter.several = true;
    }
}

/// Note what a comparison does with a column, when it says something about the rows of the
/// result at the place it stands.
fn put(column: ColumnRef, kind: Use, shape: &mut Shape, place: &Place<'_>) {
    let joined = match place {
        Place::Where => false,
        Place::On {
            kind: Join::Inner, ..
        } => true,
        Place::On {
            kind: kind @ (Join::Left | Join::Right),
            joined,
        } => {
            // A left join keeps every row of the tables before it, whatever its ON says
            // about them: only what narrows the table being joined in counts. A right join
            // is the same the other way around.
            match (&column.qualifier, joined) {
                (Some(qualifier), Some(joined)) => {
                    let narrows_joined = qualifier.eq_ignore_ascii_case(joined);

                    if narrows_joined != (*kind == Join::Left) {
                        return;
                    }
                    true
                }
                // A bare column, or tables joined in as a group: which side the column
                // is on cannot be told.
                _ => {
                    shape.partial = true;
                    return;
                }
            }
        }
        Place::On {
            kind: Join::Full, ..
        } => {
            shape.partial = true;
            return;
        }
    };

    shape.filters.push(ColumnUse {
        column,
        kind,
        joined,
        several: false,
    });
}

/// Note every column in `tokens` as one that the condition uses in a way no index helps.
fn mark_unusable(tokens: &[Token], shape: &mut Shape, place: &Place<'_>) {
    for column in columns_in(tokens) {
        put(column, Use::Unusable, shape, place);
    }
}

/// Whether sorting or grouping by `column` is sorting by something a select computes, which
/// only has a column's name.
fn is_computed(column: &ColumnRef, aliases: &[String]) -> bool {
    column.qualifier.is_none()
        && aliases
            .iter()
            .any(|alias| alias.eq_ignore_ascii_case(&column.column))
}

/// Read the columns of an ORDER BY. Sorting by anything but plain columns can't be read off
/// an index, so then the shape keeps none of them.
pub(super) fn read_order(tokens: &[Token], aliases: &[String], shape: &mut Shape) {
    let mut order = Vec::new();

    for item in split_commas(tokens) {
        let (item, descending) = match item {
            [item @ .., direction] if direction.is("desc") => (item, true),
            [item @ .., direction] if direction.is("asc") => (item, false),
            item => (item, false),
        };

        match as_column(item) {
            Some(column) if !is_computed(&column, aliases) => order.push((column, descending)),
            // An expression, a position, `nulls last`, a collation.
            _ => {
                shape.partial = true;
                return;
            }
        }
    }

    shape.order = order;
}

/// Read the columns of a GROUP BY, the same way.
pub(super) fn read_group(tokens: &[Token], aliases: &[String], shape: &mut Shape) {
    let mut group = Vec::new();

    for item in split_commas(tokens) {
        match as_column(item) {
            Some(column) if !is_computed(&column, aliases) => group.push(column),
            _ => {
                shape.partial = true;
                return;
            }
        }
    }

    shape.group = group;
}
