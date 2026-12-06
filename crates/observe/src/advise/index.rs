//! Which index would serve a statement.
//!
//! The advice follows what a database does with a B-tree index. It can jump to the rows
//! where the first columns of the index equal given values, and from there either read on
//! in the order of the next columns or read one range of the next column. So the index a
//! statement wants on a table is: the columns it compares by equality, then the columns
//! it sorts by or the column it takes a range of. After a column that equals one of
//! several values, as in `in (?, ...)`, the rows come in no order, so there only a range
//! follows.
//!
//! Which table a statement with joins reads first is the database's choice. The advice
//! assumes it starts where the WHERE narrows the rows, and reaches every other table
//! through the columns it is joined on, which makes those columns the ones to look that
//! table up by. A table whose rows may be missing, such as the one a left join joins in,
//! is where it starts only when the WHERE narrows that table.
//!
//! What this cannot know: how many rows a table has, how many different values a column
//! has, and what kind an existing index is. An index on a column of two values rarely
//! helps, and a full-text index on a column is taken for an ordinary one.

use super::reading::{Reading, same};
use super::sql::{Shape, Verb};

/// An index that exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KnownIndex {
    /// The index's name.
    pub name: String,
    /// Its columns, in order.
    pub columns: Vec<String>,
    /// Whether no two rows may have the same values in it.
    pub unique: bool,
    /// Whether it is the table's primary key.
    pub primary: bool,
}

/// What is known about a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KnownTable {
    /// The table's name.
    pub name: String,
    /// The names of its columns.
    pub columns: Vec<String>,
    /// Its indexes, the primary key included.
    pub indexes: Vec<KnownIndex>,
}

/// What a statement does with a column of an index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// It compares the column with a value by equality.
    Filter,
    /// It looks the table up by the column, from a table it is joined with or from the
    /// statement around a subquery.
    Join,
    /// It takes a range of the column.
    Range,
    /// It sorts by the column.
    Sort,
    /// It groups by the column.
    Group,
}

/// An index that does not exist and would serve the statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Suggestion {
    /// The table.
    pub table: String,
    /// The columns, in the order the index should have them.
    pub columns: Vec<String>,
    /// What the statement does with each column.
    pub roles: Vec<Role>,
    /// An existing index that the statement can already use, but only for the first
    /// column or columns of this one. When this one starts with all of its columns, it
    /// replaces it.
    pub extends: Option<String>,
    /// Whether the statement was read in full. When it was not, the suggestion rests on the
    /// part that was.
    pub certain: bool,
}

/// What there is to say about one table of a statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// An index that exists starts with the columns the statement needs.
    Served {
        /// The table.
        table: String,
        /// The index that serves the statement.
        index: String,
    },
    /// An index that would serve the statement.
    Suggest(Suggestion),
    /// There is no index to suggest.
    Nothing {
        /// The table.
        table: String,
        /// Why not.
        why: Why,
    },
}

impl Verdict {
    /// The table the verdict is about.
    pub(crate) fn table(&self) -> &str {
        match self {
            Self::Served { table, .. } | Self::Nothing { table, .. } => table,
            Self::Suggest(suggestion) => &suggestion.table,
        }
    }
}

/// Why there is no index to suggest for a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    /// The statement does not narrow the table's rows: it reads them all.
    NoFilter,
    /// The statement narrows the rows only in ways an index cannot follow: `<>`, `like`,
    /// a function on the column.
    OnlyUnusable,
    /// The statement names columns that the table does not have, or that could not be
    /// given to one of its tables.
    UnknownColumns,
    /// The statement narrows the rows in a way this reader does not follow, such as with
    /// an OR or a subquery.
    NotUnderstood,
}

/// Say, for each table of a statement that is among `tables`, whether an index serves the
/// statement, which index would, or why there is none to suggest.
///
/// The verdicts come in the statement's order, the tables of its subqueries after its own.
/// An insert gets none for the table it writes to.
pub(crate) fn advise(shape: &Shape, tables: &[KnownTable]) -> Vec<Verdict> {
    let mut found = Vec::new();
    collect(shape, tables, false, &mut found);

    // The same index suggested twice is one suggestion, as certain as the more certain
    // of the two.
    let mut verdicts: Vec<Verdict> = Vec::new();
    for verdict in found {
        let twin = verdicts.iter_mut().find_map(|held| match (held, &verdict) {
            (Verdict::Suggest(held), Verdict::Suggest(new))
                if same(&held.table, &new.table)
                    && held.columns.len() == new.columns.len()
                    && held
                        .columns
                        .iter()
                        .zip(&new.columns)
                        .all(|(one, other)| same(one, other)) =>
            {
                Some(held)
            }
            _ => None,
        });

        match (twin, verdict) {
            (Some(held), Verdict::Suggest(new)) => {
                held.certain |= new.certain;
                held.extends = held.extends.take().or(new.extends);
            }
            (_, verdict) => verdicts.push(verdict),
        }
    }

    // A statement can read a table more than once. That there is nothing to suggest is
    // worth saying about a table only when it is all there is to say about it, and once.
    let spoken: Vec<String> = verdicts
        .iter()
        .filter(|verdict| !matches!(verdict, Verdict::Nothing { .. }))
        .map(|verdict| verdict.table().to_owned())
        .collect();
    let mut silent: Vec<String> = Vec::new();
    verdicts.retain(|verdict| {
        let Verdict::Nothing { table, .. } = verdict else {
            return true;
        };
        let said = |tables: &[String]| tables.iter().any(|other| same(other, table));

        if said(&spoken) || said(&silent) {
            return false;
        }
        silent.push(table.clone());
        true
    });

    verdicts
}

fn collect(shape: &Shape, tables: &[KnownTable], nested: bool, verdicts: &mut Vec<Verdict>) {
    if matches!(shape.verb, Verb::Select | Verb::Update | Verb::Delete) {
        for verdict in Reading::new(shape, tables, nested).verdicts() {
            // A table read twice the same way gets one verdict.
            if !verdicts.contains(&verdict) {
                verdicts.push(verdict);
            }
        }
    }

    for inner in &shape.subqueries {
        collect(inner, tables, true, verdicts);
    }
}
