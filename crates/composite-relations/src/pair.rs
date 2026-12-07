//! The pairs of columns that join a parent to its related rows, and the keys they read.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use laravel::db::{AnyRow, Decode, IntoExpr, Value};
use laravel::model::{Assignments, Column, Model};
use serde::de::DeserializeOwned;

use crate::internals;
use crate::key::{CompositeKey, Joinable, KeyColumn, Part};
use crate::sql::Tuple;
use crate::write::KeyValue;

/// Reads a model's value for one column.
pub(crate) type Read<M> = for<'a> fn(&'a M) -> Value<'a>;

/// Sets one column among the values of a create or an update of `C`.
pub(crate) type Setter<C> = Arc<dyn Fn(&mut Assignments<C>) + Send + Sync>;

/// Returns the setter of a column of `C` with the value it copies from a model `S`.
pub(crate) type CopyFrom<S, C> = Arc<dyn Fn(&S) -> Setter<C> + Send + Sync>;

/// Reads one column of a row that a grouped count query returns, by its alias.
pub(crate) type ReadRow = Arc<dyn Fn(&AnyRow, &str) -> laravel::Result<Part> + Send + Sync>;

/// How a write through the relation sets a pair's column.
pub(crate) enum Write<P, N> {
    /// Has-one and has-many: the related model's column takes the parent's value.
    Related(CopyFrom<P, N>),
    /// Belongs-to: the parent's column takes the related model's value, or NULL to dissociate,
    /// which is `None` when the column's type isn't an `Option`.
    Parent {
        copy: CopyFrom<N, P>,
        clear: Option<Setter<P>>,
    },
}

impl<P, N> Clone for Write<P, N> {
    fn clone(&self) -> Self {
        match self {
            Self::Related(copy) => Self::Related(Arc::clone(copy)),
            Self::Parent { copy, clear } => Self::Parent {
                copy: Arc::clone(copy),
                clear: clear.clone(),
            },
        }
    }
}

/// One pair of columns: a column of the parent model `P` and the column of the related model `N`
/// that holds the same value.
pub(crate) struct Pair<P, N> {
    /// The column of the parent's table.
    pub(crate) parent: &'static str,
    /// The column of the related table.
    pub(crate) related: &'static str,
    pub(crate) parent_value: Read<P>,
    pub(crate) related_value: Read<N>,
    /// Reads the related column from a grouped count's row.
    pub(crate) read_related: ReadRow,
    /// Whether both columns can hold NULL, in which case NULL matches NULL.
    pub(crate) nullable: bool,
    pub(crate) write: Write<P, N>,
}

impl<P, N> Clone for Pair<P, N> {
    fn clone(&self) -> Self {
        Self {
            parent: self.parent,
            related: self.related,
            parent_value: self.parent_value,
            related_value: self.related_value,
            read_related: Arc::clone(&self.read_related),
            nullable: self.nullable,
            write: self.write.clone(),
        }
    }
}

impl<P: Model, N: Model> Pair<P, N> {
    /// The pair of a has-one or has-many relation: `foreign`, a column of the related model,
    /// holds `local`, a column of the parent.
    pub(crate) fn has<F, L>(
        relation: &'static str,
        foreign: Column<N, F>,
        local: Column<P, L>,
    ) -> Self
    where
        F: Joinable<L> + KeyColumn,
        L: Decode + Send + Sync + 'static,
    {
        let copy: CopyFrom<P, N> = Arc::new(move |parent: &P| {
            setter(
                relation,
                foreign,
                F::__from_other(internals::get(local, parent)),
            )
        });
        Self {
            parent: local.name(),
            related: foreign.name(),
            parent_value: reader::<P>(local.name()),
            related_value: reader::<N>(foreign.name()),
            read_related: row_reader::<F>(),
            nullable: F::NULLABLE && L::NULLABLE,
            write: Write::Related(copy),
        }
    }

    /// The pair of a belongs-to relation: `foreign`, a column of the parent, holds `owner`, a
    /// column of the related model.
    pub(crate) fn belongs_to<F, O>(
        relation: &'static str,
        foreign: Column<P, F>,
        owner: Column<N, O>,
    ) -> Self
    where
        F: Joinable<O> + KeyColumn + DeserializeOwned,
        O: KeyColumn,
    {
        let copy: CopyFrom<N, P> = Arc::new(move |related: &N| {
            setter(
                relation,
                foreign,
                F::__from_other(internals::get(owner, related)),
            )
        });
        Self {
            parent: foreign.name(),
            related: owner.name(),
            parent_value: reader::<P>(foreign.name()),
            related_value: reader::<N>(owner.name()),
            read_related: row_reader::<O>(),
            nullable: F::NULLABLE && O::NULLABLE,
            write: Write::Parent {
                copy,
                clear: null::<F>().map(|null| setter(relation, foreign, Some(null))),
            },
        }
    }
}

/// The setter of `column` to `value`, which fails the write with
/// [`Error::NullKey`](crate::Error::NullKey) when it's `None`.
fn setter<C, T>(relation: &'static str, column: Column<C, T>, value: Option<T>) -> Setter<C>
where
    C: Model,
    T: IntoExpr + Clone + Send + Sync + 'static,
{
    Arc::new(move |values: &mut Assignments<C>| {
        internals::set(
            values,
            column,
            KeyValue::new(value.clone(), relation, column.name()),
        );
    })
}

/// A NULL of the column type `T`, or `None` when the type can't hold one.
///
/// Column types decode NULL only when they're an `Option`, which deserializes from a JSON null.
fn null<T: Decode + DeserializeOwned>() -> Option<T> {
    if T::NULLABLE {
        serde_json::from_value(serde_json::Value::Null).ok()
    } else {
        None
    }
}

/// The reader of `M`'s column named `column`, from the columns `#[model]` describes.
///
/// # Panics
///
/// Panics when `M` has no such column, which a typed column of `M` always is.
fn reader<M: Model>(column: &str) -> Read<M> {
    M::META
        .columns
        .iter()
        .find(|field| field.name == column)
        .map(|field| field.value)
        .unwrap_or_else(|| panic!("`{}` has no column `{column}`", M::META.name))
}

/// The reader of a column of type `T` from a row, by its alias.
fn row_reader<T: KeyColumn>() -> ReadRow {
    Arc::new(|row: &AnyRow, alias: &str| {
        let value: T = row.try_get(alias)?;
        Ok(Part::of(&value.__value()))
    })
}

/// How a relation reads its parents' keys, which loaded relations and counts keep to find each
/// parent's related rows.
pub struct ParentKeys<P> {
    readers: Arc<[(Read<P>, bool)]>,
    nulls_match: bool,
}

impl<P> Clone for ParentKeys<P> {
    fn clone(&self) -> Self {
        Self {
            readers: Arc::clone(&self.readers),
            nulls_match: self.nulls_match,
        }
    }
}

impl<P> fmt::Debug for ParentKeys<P> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ParentKeys")
            .field("columns", &self.readers.len())
            .field("nulls_match", &self.nulls_match)
            .finish()
    }
}

impl<P> ParentKeys<P> {
    pub(crate) fn new<N>(pairs: &[Pair<P, N>], nulls_match: bool) -> Self {
        Self {
            readers: pairs
                .iter()
                .map(|pair| (pair.parent_value, pair.nullable))
                .collect(),
            nulls_match,
        }
    }

    /// The values of `parent`'s key and the key they make, or `None` when the key matches no
    /// row, so that the parent needs no query.
    ///
    /// As in the PHP package, NULL matches NULL in a pair of columns that both hold NULL, and a
    /// key whose values are all NULL matches nothing. A NULL in a pair where the related column
    /// can't hold NULL matches nothing either. When NULLs don't match, any NULL matches nothing.
    pub(crate) fn tuple<'p>(&self, parent: &'p P) -> Option<(Tuple<'p>, CompositeKey)> {
        let mut values = Vec::with_capacity(self.readers.len());
        let mut parts = Vec::with_capacity(self.readers.len());
        let mut nulls = 0;
        for (read, nullable) in self.readers.iter() {
            let value = read(parent);
            let part = Part::of(&value);
            if part.is_null() {
                if !(self.nulls_match && *nullable) {
                    return None;
                }
                nulls += 1;
            }
            values.push(value);
            parts.push(part);
        }
        if nulls == self.readers.len() {
            return None;
        }

        Some((
            Tuple {
                values,
                has_null: nulls > 0,
            },
            CompositeKey(parts),
        ))
    }

    /// The key of `parent`, or `None` when it matches no row.
    pub(crate) fn key(&self, parent: &P) -> Option<CompositeKey> {
        self.tuple(parent).map(|(_, key)| key)
    }

    /// The keys of `parents` that match rows, each once, in order.
    pub(crate) fn distinct<'p>(&self, parents: &'p [P]) -> Vec<Tuple<'p>> {
        let mut seen = HashSet::new();
        parents
            .iter()
            .filter_map(|parent| self.tuple(parent))
            .filter(|(_, key)| seen.insert(key.clone()))
            .map(|(tuple, _)| tuple)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Row {
        team: Option<i64>,
        category: Option<i64>,
    }

    fn team(row: &Row) -> Value<'_> {
        (&row.team).into()
    }

    fn category(row: &Row) -> Value<'_> {
        (&row.category).into()
    }

    fn keys(nullable: [bool; 2], nulls_match: bool) -> ParentKeys<Row> {
        ParentKeys {
            readers: vec![
                (team as Read<Row>, nullable[0]),
                (category as Read<Row>, nullable[1]),
            ]
            .into(),
            nulls_match,
        }
    }

    fn row(team: Option<i64>, category: Option<i64>) -> Row {
        Row { team, category }
    }

    #[test]
    fn a_key_without_nulls_matches() {
        let whole = row(Some(1), Some(2));
        let (tuple, key) = keys([true, true], true)
            .tuple(&whole)
            .expect("a whole key matches");
        assert!(!tuple.has_null);
        assert_eq!(key.to_string(), "(1, 2)");
    }

    #[test]
    fn a_partly_null_key_matches_null_where_both_columns_hold_null() {
        let partly = row(Some(1), None);
        let (tuple, key) = keys([true, true], true)
            .tuple(&partly)
            .expect("NULL matches NULL");
        assert!(tuple.has_null);
        assert_eq!(key.to_string(), "(1, NULL)");
    }

    #[test]
    fn a_key_of_nulls_matches_nothing() {
        assert!(keys([true, true], true).tuple(&row(None, None)).is_none());
    }

    #[test]
    fn a_null_matches_nothing_where_the_related_column_holds_no_null() {
        assert!(
            keys([true, false], true)
                .tuple(&row(Some(1), None))
                .is_none()
        );
    }

    #[test]
    fn without_null_matching_any_null_matches_nothing() {
        let keys = keys([true, true], false);
        assert!(keys.tuple(&row(Some(1), None)).is_none());
        assert!(keys.tuple(&row(Some(1), Some(2))).is_some());
    }

    #[test]
    fn distinct_keys_keep_their_first_order() {
        let rows = [
            row(Some(2), Some(1)),
            row(Some(1), Some(1)),
            row(Some(2), Some(1)),
            row(None, None),
        ];
        let tuples = keys([true, true], true).distinct(&rows);
        assert_eq!(tuples.len(), 2);
        assert_eq!(tuples[0].values[0], Value::BigInteger(Some(2)));
        assert_eq!(tuples[1].values[0], Value::BigInteger(Some(1)));
    }
}
