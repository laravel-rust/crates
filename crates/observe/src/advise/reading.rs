//! One statement read against what is known about its tables: which columns it asks of
//! each, in which order it reads them, and the verdict for each.

use std::collections::VecDeque;

use super::index::{KnownIndex, KnownTable, Role, Suggestion, Verdict, Why};
use super::sql::{ColumnRef, Shape, Use, Verb};

/// The most columns a suggested index has. A wider one costs more on every write than it
/// saves on one read.
pub(super) const MAX_COLUMNS: usize = 4;

pub(super) fn same(one: &str, other: &str) -> bool {
    one.eq_ignore_ascii_case(other)
}

/// The column's name as the table spells it.
fn spelled<'k>(table: &'k KnownTable, column: &str) -> Option<&'k str> {
    table
        .columns
        .iter()
        .map(String::as_str)
        .find(|known| same(known, column))
}

fn holds(columns: &[(String, Role)], name: &str) -> bool {
    columns.iter().any(|(held, _)| same(held, name))
}

fn add(columns: &mut Vec<String>, name: String) {
    if !columns.iter().any(|held| same(held, &name)) {
        columns.push(name);
    }
}

/// What a statement asks of one of its tables.
#[derive(Debug, Default)]
struct Asked {
    /// The columns it compares with a value by equality, in the statement's order.
    equal: Vec<String>,
    /// The ones among them that it compares with several values at once.
    listed: Vec<String>,
    /// The columns the table is looked up by: from a table read before it, or from the
    /// statement around a subquery.
    lookup: Vec<String>,
    /// The columns the table is joined on with a subquery in FROM.
    derived: Vec<String>,
    /// The columns it takes a range of.
    range: Vec<String>,
    /// Whether the WHERE narrows the table by equality, which makes it the place to start.
    starts_equal: bool,
    /// Whether the WHERE narrows the table by a range.
    starts_range: bool,
    /// Whether a comparison uses one of its columns in a way no index follows.
    unusable: bool,
    /// Whether the statement names a column the table does not have.
    missing: bool,
}

/// Where a column that a statement names belongs.
#[derive(Debug)]
enum Placed {
    /// To this table of the statement, under this name.
    Column(usize, String),
    /// To this table by its qualifier, which has no such column.
    Missing(usize),
    /// To a subquery in FROM.
    Derived,
    /// To the statement around this one.
    Outer,
    /// Nowhere that can be told.
    Unknown,
}

/// Two columns of two tables that have to be equal.
type Edge = (usize, String, usize, String);

/// One statement, read against what is known about its tables.
pub(super) struct Reading<'a> {
    shape: &'a Shape,
    /// What is known about each table of the statement.
    known: Vec<Option<&'a KnownTable>>,
    /// Whether the statement stands inside another one, whose columns it can name.
    nested: bool,
    asked: Vec<Asked>,
    /// Whether a column could not be given to a table, so that the advice is less certain.
    unplaced: bool,
}

impl<'a> Reading<'a> {
    pub(super) fn new(shape: &'a Shape, tables: &'a [KnownTable], nested: bool) -> Self {
        let known = shape
            .tables
            .iter()
            .map(|table| tables.iter().find(|known| same(&known.name, &table.name)))
            .collect();
        let asked = shape.tables.iter().map(|_| Asked::default()).collect();

        Self {
            shape,
            known,
            nested,
            asked,
            unplaced: false,
        }
    }

    /// Find the table a column belongs to.
    fn place(&self, column: &ColumnRef) -> Placed {
        let tables = &self.shape.tables;
        let index = match &column.qualifier {
            Some(qualifier) => {
                // An alias hides the table's own name.
                let by_alias = tables.iter().position(|table| {
                    table
                        .alias
                        .as_deref()
                        .is_some_and(|alias| same(alias, qualifier))
                });
                let by_name = || {
                    tables
                        .iter()
                        .position(|table| table.alias.is_none() && same(&table.name, qualifier))
                };

                match by_alias.or_else(by_name) {
                    Some(index) => index,
                    None if self
                        .shape
                        .derived
                        .iter()
                        .any(|derived| same(derived, qualifier)) =>
                    {
                        return Placed::Derived;
                    }
                    None if self.nested => return Placed::Outer,
                    None => return Placed::Unknown,
                }
            }
            None if tables.len() == 1 && self.shape.derived.is_empty() => 0,
            None => {
                // With several tables, the column belongs to the one that has it.
                let mut holders = (0..tables.len()).filter(|index| {
                    self.known[*index].is_some_and(|known| spelled(known, &column.column).is_some())
                });

                match (holders.next(), holders.next()) {
                    (Some(only), None) => only,
                    _ => return Placed::Unknown,
                }
            }
        };

        match self.known[index] {
            Some(known) => match spelled(known, &column.column) {
                Some(name) => Placed::Column(index, name.to_owned()),
                // In a subquery, a bare name its table does not have is a column of the
                // statement around it.
                None if self.nested && column.qualifier.is_none() => Placed::Outer,
                None => Placed::Missing(index),
            },
            // Nothing is known about the table: the statement's word is all there is.
            None => Placed::Column(index, column.column.clone()),
        }
    }

    /// Note what the comparisons with values ask of each table.
    fn read_filters(&mut self) {
        let shape = self.shape;

        for filter in &shape.filters {
            match self.place(&filter.column) {
                Placed::Column(index, name) => {
                    let asked = &mut self.asked[index];

                    match filter.kind {
                        Use::Equal => {
                            if filter.several {
                                add(&mut asked.listed, name.clone());
                            }
                            add(&mut asked.equal, name);
                            asked.starts_equal |= !filter.joined;
                        }
                        Use::Range => {
                            add(&mut asked.range, name);
                            asked.starts_range |= !filter.joined;
                        }
                        Use::Unusable => asked.unusable = true,
                    }
                }
                Placed::Missing(index) => {
                    self.asked[index].missing = true;
                    self.unplaced = true;
                }
                Placed::Derived | Placed::Outer => {}
                Placed::Unknown => self.unplaced = true,
            }
        }
    }

    /// Note what the comparisons of two columns ask, and return the ones that join two
    /// tables of the statement.
    fn read_joins(&mut self) -> Vec<Edge> {
        let shape = self.shape;
        let mut edges = Vec::new();

        for (one, other) in &shape.joins {
            match (self.place(one), self.place(other)) {
                (Placed::Column(a, x), Placed::Column(b, y)) => {
                    if a == b {
                        // Two columns of one table: nothing an index on either looks up.
                        self.asked[a].unusable = true;
                    } else {
                        edges.push((a, x, b, y));
                    }
                }
                // A column that equals one of the statement around a subquery is looked up
                // once for each row of that statement.
                (Placed::Column(index, name), Placed::Outer)
                | (Placed::Outer, Placed::Column(index, name)) => {
                    add(&mut self.asked[index].lookup, name);
                    self.asked[index].starts_equal = true;
                }
                (Placed::Column(index, name), Placed::Derived)
                | (Placed::Derived, Placed::Column(index, name)) => {
                    add(&mut self.asked[index].derived, name);
                }
                (Placed::Missing(index), _) | (_, Placed::Missing(index)) => {
                    self.asked[index].missing = true;
                    self.unplaced = true;
                }
                (Placed::Unknown, _) | (_, Placed::Unknown) => self.unplaced = true,
                (Placed::Derived | Placed::Outer, Placed::Derived | Placed::Outer) => {}
            }
        }

        edges
    }

    /// Work out in which order the tables are read, and note for each table read after
    /// another the columns it is looked up by. Returns which tables the reading starts with.
    fn read_order(&mut self, edges: &[Edge]) -> Vec<bool> {
        let count = self.asked.len();
        let mut rank = vec![usize::MAX; count];
        let mut starts = vec![false; count];
        let mut reached = 0;
        // A table whose rows may be missing is looked up from the other side of its join,
        // unless the WHERE narrows it.
        let optional: Vec<bool> = self
            .shape
            .tables
            .iter()
            .map(|table| {
                let qualifier = table.alias.as_deref().unwrap_or(&table.name);

                self.shape
                    .optional
                    .iter()
                    .any(|missing| same(missing, qualifier))
            })
            .collect();

        // Each round takes the tables that are joined, one after another, to a starting
        // table. Tables that no join connects to it get a round of their own.
        loop {
            let waiting = |index: &usize| rank[*index] == usize::MAX;
            let first = |fits: &dyn Fn(usize) -> bool| {
                (0..count).filter(waiting).find(|index| fits(*index))
            };
            let start = first(&|index| self.asked[index].starts_equal)
                .or_else(|| first(&|index| self.asked[index].starts_range))
                .or_else(|| first(&|index| !optional[index]))
                .or_else(|| first(&|_| true));
            let Some(start) = start else { break };

            starts[start] = true;
            rank[start] = reached;
            reached += 1;

            let mut queue = VecDeque::from([start]);
            while let Some(from) = queue.pop_front() {
                for (a, _, b, _) in edges {
                    for (near, far) in [(*a, *b), (*b, *a)] {
                        if near == from && rank[far] == usize::MAX {
                            rank[far] = reached;
                            reached += 1;
                            queue.push_back(far);
                        }
                    }
                }
            }
        }

        for (a, x, b, y) in edges {
            if rank[*a] < rank[*b] {
                add(&mut self.asked[*b].lookup, y.clone());
            } else {
                add(&mut self.asked[*a].lookup, x.clone());
            }
        }

        // A table that nothing in the WHERE narrows and that is joined with a subquery in
        // FROM is looked up by the columns of that join, once for each row of the subquery.
        for (index, asked) in self.asked.iter_mut().enumerate() {
            if !asked.starts_equal && !asked.starts_range && !asked.derived.is_empty() {
                for name in std::mem::take(&mut asked.derived) {
                    add(&mut asked.lookup, name);
                }
                starts[index] = false;
            }
        }

        starts
    }

    pub(super) fn verdicts(mut self) -> Vec<Verdict> {
        self.read_filters();
        let edges = self.read_joins();
        let starts = self.read_order(&edges);

        (0..self.asked.len())
            .filter_map(|index| self.verdict(index, starts[index]))
            .collect()
    }

    /// The columns the statement sorts or groups by, when an index of this table could
    /// hand the rows over in that order, and whether a limit could then stop the reading
    /// early. Columns in `equal` are left out, since a column of one value sorts nothing.
    fn sorting(
        &self,
        index: usize,
        equal: &[(String, Role)],
    ) -> Option<(Vec<(String, Role)>, bool)> {
        let shape = self.shape;
        // Every column has to be this table's.
        let own = |columns: &mut dyn Iterator<Item = &ColumnRef>| -> Option<Vec<String>> {
            columns
                .map(|column| match self.place(column) {
                    Placed::Column(owner, name) if owner == index => Some(name),
                    _ => None,
                })
                .collect()
        };
        let order = || {
            let (_, descending) = shape.order.first()?;
            // Columns that sort in different directions can't be read off one index.
            if shape.order.iter().any(|(_, other)| other != descending) {
                return None;
            }
            own(&mut shape.order.iter().map(|(column, _)| column))
        };
        let group = || {
            if shape.group.is_empty() {
                return None;
            }
            own(&mut shape.group.iter())
        };

        let (columns, sorted, early) = match (shape.sorted, shape.grouped) {
            (false, false) => return None,
            // Sorted rows.
            (true, false) => (order()?, usize::MAX, true),
            // Groups in no asked order: an index hands them over one after another.
            (false, true) => (group()?, 0, true),
            // Sorted groups. When the sorting follows the grouping, one index does both.
            // When it is by something else, such as a count, every group has to be read
            // before the first can be handed over.
            (true, true) => {
                let group = group()?;
                match order() {
                    Some(order)
                        if order.len() <= group.len()
                            && order
                                .iter()
                                .zip(&group)
                                .all(|(one, other)| same(one, other)) =>
                    {
                        let sorted = order.len();
                        (group, sorted, true)
                    }
                    _ => (group, 0, false),
                }
            }
        };

        let mut sorting: Vec<(String, Role)> = Vec::new();
        for (position, name) in columns.into_iter().enumerate() {
            let role = if position < sorted {
                Role::Sort
            } else {
                Role::Group
            };
            if !holds(equal, &name) && !holds(&sorting, &name) {
                sorting.push((name, role));
            }
        }

        Some((sorting, early))
    }

    /// What follows the equality columns in the index the statement wants on this table:
    /// the columns it sorts by, or the column it takes a range of.
    fn tail(&self, index: usize, starts: bool, equal: &[(String, Role)]) -> Vec<(String, Role)> {
        let range = self.asked[index]
            .range
            .iter()
            .find(|name| !holds(equal, name))
            .cloned();

        // After a column that equals one of several values, the rows of one value follow
        // those of another: the column that comes next sorts nothing.
        let listed = equal.iter().any(|(name, _)| {
            self.asked[index]
                .listed
                .iter()
                .any(|listed| same(listed, name))
        });

        // Only the table the reading starts with can hand its rows over sorted. Sorting is
        // worth an index when only the first rows are asked for, because then the reading
        // can stop early, or when it comes after equality columns and no range competes
        // for the place. A statement that sorts every row of a table reads them all
        // anyway.
        if starts
            && !listed
            && self.shape.verb == Verb::Select
            && let Some((sorting, early)) = self.sorting(index, equal)
            && !sorting.is_empty()
            && ((self.shape.limited && early) || (range.is_none() && !equal.is_empty()))
        {
            return sorting;
        }

        range
            .map(|name| vec![(name, Role::Range)])
            .unwrap_or_default()
    }

    fn why(&self, asked: &Asked) -> Why {
        if asked.missing {
            Why::UnknownColumns
        } else if asked.unusable {
            Why::OnlyUnusable
        } else if self.unplaced {
            Why::UnknownColumns
        } else if self.shape.partial && self.shape.filtered {
            Why::NotUnderstood
        } else {
            Why::NoFilter
        }
    }

    /// The verdict for one table of the statement, when something is known about it.
    fn verdict(&self, index: usize, starts: bool) -> Option<Verdict> {
        let known = self.known[index]?;
        let asked = &self.asked[index];
        let table = known.name.clone();

        // The columns the table is looked up by come first: an index that starts with them
        // serves every statement that reaches the table the same way.
        let mut wanted: Vec<(String, Role)> = Vec::new();
        for (names, role) in [(&asked.lookup, Role::Join), (&asked.equal, Role::Filter)] {
            for name in names {
                if !holds(&wanted, name) {
                    wanted.push((name.clone(), role));
                }
            }
        }

        // An index that allows one row for each combination of its columns finds that row
        // when all of them are given, whatever else the statement asks.
        let exact = known.indexes.iter().find(|index| {
            (index.unique || index.primary)
                && !index.columns.is_empty()
                && index.columns.iter().all(|column| holds(&wanted, column))
        });
        if let Some(exact) = exact {
            return Some(Verdict::Served {
                table,
                index: exact.name.clone(),
            });
        }

        wanted.truncate(MAX_COLUMNS);
        let equal = wanted.len();
        for column in self.tail(index, starts, &wanted) {
            if wanted.len() < MAX_COLUMNS {
                wanted.push(column);
            }
        }

        if wanted.is_empty() {
            return Some(Verdict::Nothing {
                table,
                why: self.why(asked),
            });
        }

        // The existing index that covers the most of what is wanted. Among equals, one
        // that is used in full comes first: the suggestion can replace it.
        let mut best: Option<(&KnownIndex, usize)> = None;
        for existing in &known.indexes {
            let used = used(existing, &wanted, equal);
            let better = match best {
                Some((held, most)) => {
                    used > most
                        || (used == most
                            && existing.columns.len() == used
                            && held.columns.len() != most)
                }
                None => used > 0,
            };

            if better {
                best = Some((existing, used));
            }
        }

        if let Some((existing, used)) = best {
            if used == wanted.len() {
                return Some(Verdict::Served {
                    table,
                    index: existing.name.clone(),
                });
            }

            // Put the equality columns in the order the existing index has them, so that
            // the new index can do everything the existing one does.
            let (equals, tail) = wanted.split_at(equal);
            let mut ordered: Vec<(String, Role)> = existing
                .columns
                .iter()
                .take(used.min(equal))
                .filter_map(|column| equals.iter().find(|(name, _)| same(name, column)))
                .cloned()
                .collect();
            for column in equals {
                if !holds(&ordered, &column.0) {
                    ordered.push(column.clone());
                }
            }
            ordered.extend(tail.iter().cloned());
            wanted = ordered;
        }

        let (columns, roles) = wanted.into_iter().unzip();

        Some(Verdict::Suggest(Suggestion {
            table,
            columns,
            roles,
            extends: best.map(|(existing, _)| existing.name.clone()),
            certain: !self.shape.partial && !self.unplaced,
        }))
    }
}

/// How many of the wanted columns an existing index covers from its first column on: the
/// equality columns in any order, and after all of them the rest in the wanted order.
fn used(index: &KnownIndex, wanted: &[(String, Role)], equal: usize) -> usize {
    let (equals, tail) = wanted.split_at(equal);
    let mut used = 0;

    for column in &index.columns {
        // A column twice in one index does not happen, but would count twice here.
        let again = index.columns[..used]
            .iter()
            .any(|before| same(before, column));
        if used < equal && holds(equals, column) && !again {
            used += 1;
        } else {
            break;
        }
    }
    if used < equal {
        return used;
    }

    for (column, (name, _)) in index.columns[used..].iter().zip(tail) {
        if same(column, name) {
            used += 1;
        } else {
            break;
        }
    }

    used
}
