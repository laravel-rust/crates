//! Which column types a pair of key columns may join, and the values of a key as a loaded
//! relation's maps hold them.

use std::fmt;

use laravel::db::{Decode, IntoExpr, Value};

/// A type that a column of a composite key may have: every type a model's column has, such as
/// an integer, a `String`, an enum that derives `Enum`, a `Uuid`, or an `Option` of one.
///
/// The `on` methods of a [`CompositeRelation`](crate::CompositeRelation) require it of the
/// columns they read back from the database. The crate implements it for every type that a
/// model's column may have, so there's nothing to implement.
pub trait KeyColumn: Decode + IntoExpr + Clone + Send + Sync + 'static {
    /// The value as a query binds it.
    #[doc(hidden)]
    fn __value(&self) -> Value<'_>;
}

impl<T> KeyColumn for T
where
    T: Decode + IntoExpr + Clone + Send + Sync + 'static,
    for<'a> &'a T: Into<Value<'a>>,
{
    fn __value(&self) -> Value<'_> {
        self.into()
    }
}

/// A column type that may join a column of type `T`: the same type, or the same type with one
/// side an `Option`.
///
/// The `on` methods of a [`CompositeRelation`](crate::CompositeRelation) take typed columns,
/// such as `Task::team_id`, and require each pair's types to fit together. An `i64` column joins
/// an `i64` column, and so does an `Option<i64>` one. An `i64` doesn't join a `String`:
///
/// ```compile_fail,E0277
/// # use laravel::model::model;
/// # use laravel_composite_relations::CompositeHasMany;
/// # #[model] pub struct User { pub id: i64, pub team_id: i64, pub category: String }
/// # #[model] pub struct Task { pub id: i64, pub team_id: i64, pub category: i64 }
/// fn tasks() -> CompositeHasMany<User, Task> {
///     CompositeHasMany::new("tasks")
///         .on(Task::team_id, User::team_id)
///         .on(Task::category, User::category)
/// }
/// ```
///
/// A write through a relation copies a value of the other column into a column of this type,
/// such as a user's `team_id` into a new task's `team_id`. A NULL can't go into a column whose
/// type isn't an `Option`, and such a write fails with
/// [`Error::NullKey`](crate::Error::NullKey).
#[diagnostic::on_unimplemented(
    message = "a `{Self}` column can't join a `{T}` column",
    label = "expected a column of the same type as the column it joins",
    note = "a pair of key columns has one type, or that type and an `Option` of it, as `i64` and `Option<i64>`"
)]
pub trait Joinable<T>: Sized {
    /// Returns a value of the other column as a value of this column, or `None` when it's NULL
    /// and this column can't hold NULL.
    #[doc(hidden)]
    fn __from_other(value: &T) -> Option<Self>;
}

impl<T: Clone> Joinable<T> for T {
    fn __from_other(value: &T) -> Option<Self> {
        Some(value.clone())
    }
}

impl<T: Clone> Joinable<T> for Option<T> {
    fn __from_other(value: &T) -> Option<Self> {
        Some(Some(value.clone()))
    }
}

impl<T: Clone> Joinable<Option<T>> for T {
    fn __from_other(value: &Option<T>) -> Option<Self> {
        value.clone()
    }
}

/// One value of a composite key, in a form that compares and hashes alike on both sides of a
/// relation.
///
/// Integers of every width are one kind, so that a key read as an `i32` on one side and an `i64`
/// on the other would still match. Text keeps its case: like the ORM's own eager loading, the
/// matching happens in Rust, which tells `"A"` from `"a"` even where the database's collation
/// doesn't.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Part {
    Null,
    Boolean(bool),
    Integer(i128),
    /// The bits of a floating-point value.
    Float(u64),
    Text(String),
    Binary(Vec<u8>),
    /// A value of another kind, by its debug output, which is the same for equal values.
    Other(String),
}

impl Part {
    /// Returns the part for `value`.
    pub(crate) fn of(value: &Value<'_>) -> Self {
        fn or_null<T>(value: Option<T>, part: impl FnOnce(T) -> Part) -> Part {
            value.map_or(Part::Null, part)
        }

        match value {
            Value::Boolean(value) => or_null(*value, Self::Boolean),
            Value::SmallInteger(value) => or_null(*value, |value| Self::Integer(value.into())),
            Value::Integer(value) => or_null(*value, |value| Self::Integer(value.into())),
            Value::BigInteger(value) => or_null(*value, |value| Self::Integer(value.into())),
            Value::UnsignedInteger(value) => or_null(*value, |value| Self::Integer(value.into())),
            Value::Real(value) => or_null(*value, |value| Self::Float(f64::from(value).to_bits())),
            Value::Double(value) => or_null(*value, |value| Self::Float(value.to_bits())),
            Value::Text(value) => or_null(value.as_deref(), |value| Self::Text(value.to_owned())),
            Value::Binary(value) => or_null(value.as_deref(), |value| Self::Binary(value.to_vec())),
            Value::Date(value) => or_null(value.as_ref(), |value| Self::Text(value.to_string())),
            Value::Time(value) => or_null(value.as_ref(), |value| Self::Text(value.to_string())),
            Value::DateTime(value) => {
                or_null(value.as_ref(), |value| Self::Text(value.to_string()))
            }
            Value::Timestamp(value) => {
                or_null(value.as_ref(), |value| Self::Text(value.to_string()))
            }
            Value::Decimal(value) => or_null(value.as_ref(), |value| Self::Text(value.to_string())),
            Value::Uuid(value) => or_null(value.as_ref(), |value| Self::Text(value.to_string())),
            Value::Ulid(value) => or_null(value.as_ref(), |value| Self::Text(value.to_string())),
            Value::Json(None) | Value::Vector(None) => Self::Null,
            other => Self::Other(format!("{other:?}")),
        }
    }

    pub(crate) const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
}

impl fmt::Display for Part {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => formatter.write_str("NULL"),
            Self::Boolean(value) => write!(formatter, "{value}"),
            Self::Integer(value) => write!(formatter, "{value}"),
            Self::Float(bits) => write!(formatter, "{}", f64::from_bits(*bits)),
            Self::Text(value) => write!(formatter, "{value:?}"),
            Self::Binary(value) => write!(formatter, "{value:?}"),
            Self::Other(value) => formatter.write_str(value),
        }
    }
}

/// The values of a composite key, such as a user's `(team_id, category_id)`, by which a loaded
/// relation keeps the related models of each parent.
///
/// Parents with the same key share their related models. Its `Display` output lists the values
/// in the relation's column order, as `(1, 7)` or `("AC-100", 2)`, with `NULL` for a NULL.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CompositeKey(pub(crate) Vec<Part>);

impl CompositeKey {
    /// The number of columns in the key.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the key has no columns, which a relation's key never is.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether the value at `index`, counting the relation's columns from 0, is NULL.
    ///
    /// # Panics
    ///
    /// Panics when `index` is out of range.
    #[must_use]
    pub fn is_null(&self, index: usize) -> bool {
        self.0[index].is_null()
    }
}

impl fmt::Display for CompositeKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("(")?;
        for (index, part) in self.0.iter().enumerate() {
            if index > 0 {
                formatter.write_str(", ")?;
            }
            write!(formatter, "{part}")?;
        }
        formatter.write_str(")")
    }
}

impl fmt::Debug for CompositeKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "CompositeKey{self}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joins<A: Joinable<B>, B>() {}

    #[test]
    fn keys_join_their_own_type_and_options_of_it() {
        joins::<i64, i64>();
        joins::<Option<i64>, i64>();
        joins::<i64, Option<i64>>();
        joins::<Option<i64>, Option<i64>>();
        joins::<String, String>();
    }

    #[test]
    fn a_value_converts_unless_it_is_null_and_the_column_is_not_an_option() {
        assert_eq!(<i64 as Joinable<i64>>::__from_other(&7), Some(7));
        assert_eq!(
            <Option<i64> as Joinable<i64>>::__from_other(&7),
            Some(Some(7))
        );
        assert_eq!(
            <i64 as Joinable<Option<i64>>>::__from_other(&Some(7)),
            Some(7)
        );
        assert_eq!(<i64 as Joinable<Option<i64>>>::__from_other(&None), None);
        assert_eq!(
            <Option<i64> as Joinable<Option<i64>>>::__from_other(&None),
            Some(None)
        );
    }

    #[test]
    fn integers_of_every_width_are_one_kind_of_part() {
        assert_eq!(
            Part::of(&Value::Integer(Some(7))),
            Part::of(&Value::BigInteger(Some(7)))
        );
        assert_eq!(Part::of(&Value::UnsignedInteger(Some(7))), Part::Integer(7));
        assert_eq!(Part::of(&Value::BigInteger(None)), Part::Null);
        assert_eq!(Part::of(&Value::Text(None)), Part::Null);
        assert_ne!(
            Part::of(&Value::Text(Some("A".into()))),
            Part::of(&Value::Text(Some("a".into())))
        );
        assert_eq!(7_i64.__value(), Value::BigInteger(Some(7)));
        assert_eq!(Some(7_i64).__value(), Value::BigInteger(Some(7)));
    }

    #[test]
    fn a_key_displays_its_values_in_order() {
        let key = CompositeKey(vec![
            Part::of(&Value::Text(Some("AC-100".into()))),
            Part::of(&Value::BigInteger(Some(2))),
            Part::Null,
        ]);
        assert_eq!(key.to_string(), r#"("AC-100", 2, NULL)"#);
        assert_eq!(format!("{key:?}"), r#"CompositeKey("AC-100", 2, NULL)"#);
        assert_eq!(key.len(), 3);
        assert!(key.is_null(2));
        assert!(!key.is_null(0));
    }
}
