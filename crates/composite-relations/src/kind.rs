//! The kinds of composite relations, which decide how many related models a parent has and
//! which writes the relation offers.
//!
//! The kinds are type parameters of [`CompositeRelation`](crate::CompositeRelation). Code names
//! them through the relation's aliases, [`CompositeHasMany`](crate::CompositeHasMany),
//! [`CompositeHasOne`](crate::CompositeHasOne) and
//! [`CompositeBelongsTo`](crate::CompositeBelongsTo), and rarely needs these types.

use std::fmt;

use laravel::model::Model;

use crate::key::CompositeKey;
use crate::loaded::{Loaded, LoadedOne};
#[doc(hidden)]
pub use crate::pair::ParentKeys;

mod sealed {
    pub trait Sealed {}

    impl Sealed for super::Many {}
    impl Sealed for super::One {}
    impl Sealed for super::Owner {}
}

/// How many related models a composite relation gives each parent, which decides what loading
/// it returns: [`Many`], [`One`], or [`Owner`].
///
/// This crate implements the trait for those three types only.
pub trait Kind: sealed::Sealed + Send + Sync + 'static {
    /// What loading the relation for a list of parents returns, such as [`Loaded`].
    type Loaded<P: Model, T>;

    /// What loading the relation for one parent returns: a `Vec` or an `Option`.
    type Single<T>;

    /// What `Debug` and errors call the relation, such as `CompositeHasMany`.
    #[doc(hidden)]
    const NAME: &'static str;

    /// Whether a parent has at most one related model.
    #[doc(hidden)]
    const ONE: bool;

    /// Puts the related models, each with its key, together by parent.
    #[doc(hidden)]
    fn collect<P: Model, T>(
        name: &'static str,
        rows: Vec<(CompositeKey, T)>,
        limit: Option<usize>,
        keys: ParentKeys<P>,
    ) -> Self::Loaded<P, T>;

    /// Returns one parent's related models, in the query's order.
    #[doc(hidden)]
    fn single<T>(items: Vec<T>) -> Self::Single<T>;
}

/// The kind of a [`CompositeHasMany`](crate::CompositeHasMany): any number of related models for
/// each parent.
#[derive(Clone, Copy, Debug, Default)]
pub struct Many;

/// The kind of a [`CompositeHasOne`](crate::CompositeHasOne): at most one related model for each
/// parent, the first in the relation's order.
#[derive(Clone, Copy, Debug, Default)]
pub struct One;

/// The kind of a [`CompositeBelongsTo`](crate::CompositeBelongsTo): the one model whose key the
/// parent's foreign key columns hold.
#[derive(Clone, Copy, Debug, Default)]
pub struct Owner;

/// Marks the kinds whose related rows hold the parent's key: [`Many`] and [`One`]. Their
/// relations create and save related rows; a [`CompositeBelongsTo`](crate::CompositeBelongsTo)
/// associates and dissociates instead.
pub trait Has: Kind {}

impl Has for Many {}

impl Has for One {}

impl Kind for Many {
    type Loaded<P: Model, T> = Loaded<P, T>;
    type Single<T> = Vec<T>;

    const NAME: &'static str = "CompositeHasMany";
    const ONE: bool = false;

    fn collect<P: Model, T>(
        name: &'static str,
        rows: Vec<(CompositeKey, T)>,
        limit: Option<usize>,
        keys: ParentKeys<P>,
    ) -> Loaded<P, T> {
        Loaded::new(name, rows, limit, keys)
    }

    fn single<T>(items: Vec<T>) -> Vec<T> {
        items
    }
}

impl Kind for One {
    type Loaded<P: Model, T> = LoadedOne<P, T>;
    type Single<T> = Option<T>;

    const NAME: &'static str = "CompositeHasOne";
    const ONE: bool = true;

    fn collect<P: Model, T>(
        name: &'static str,
        rows: Vec<(CompositeKey, T)>,
        _: Option<usize>,
        keys: ParentKeys<P>,
    ) -> LoadedOne<P, T> {
        LoadedOne::new(name, rows, keys)
    }

    fn single<T>(items: Vec<T>) -> Option<T> {
        items.into_iter().next()
    }
}

impl Kind for Owner {
    type Loaded<P: Model, T> = LoadedOne<P, T>;
    type Single<T> = Option<T>;

    const NAME: &'static str = "CompositeBelongsTo";
    const ONE: bool = true;

    fn collect<P: Model, T>(
        name: &'static str,
        rows: Vec<(CompositeKey, T)>,
        _: Option<usize>,
        keys: ParentKeys<P>,
    ) -> LoadedOne<P, T> {
        LoadedOne::new(name, rows, keys)
    }

    fn single<T>(items: Vec<T>) -> Option<T> {
        items.into_iter().next()
    }
}

/// Writes `Kind(Parent::name)`, as the relations' `Debug` output starts.
pub(crate) fn describe<K: Kind, P: Model>(
    formatter: &mut fmt::Formatter<'_>,
    name: &str,
) -> fmt::Result {
    write!(formatter, "{}({}::{name})", K::NAME, P::META.name)
}
