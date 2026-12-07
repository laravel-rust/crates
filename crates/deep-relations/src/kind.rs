//! How many related models a deep relation gives each parent.

use std::fmt;

use laravel::model::Model;

use crate::loaded::{Loaded, LoadedOne};

mod sealed {
    pub trait Sealed {}

    impl Sealed for super::Many {}
    impl Sealed for super::One {}
    impl Sealed for super::Ancestor {}
}

/// How many related models a deep relation gives each parent, which decides what loading it
/// returns: [`Many`], [`One`], or [`Ancestor`].
///
/// This crate implements the trait for those three types only.
pub trait Kind: sealed::Sealed + Send + Sync + 'static {
    /// What loading the relation for a list of parents returns, such as [`Loaded`].
    type Loaded<P: Model, T>;

    /// What loading the relation for one parent returns: a `Vec` or an `Option`.
    type Single<T>;

    /// What the error messages call the relation, such as `HasManyDeep`.
    #[doc(hidden)]
    const NAME: &'static str;

    /// Puts the rows the query returned, each with its parent's key, together by parent.
    #[doc(hidden)]
    fn collect<P: Model, T>(
        name: &'static str,
        rows: Vec<(P::Key, T)>,
        limit: Option<usize>,
    ) -> Self::Loaded<P, T>;

    /// Takes the related models of `parent` out of `loaded`.
    #[doc(hidden)]
    fn single<P: Model, T>(loaded: Self::Loaded<P, T>, parent: &P) -> Self::Single<T>;
}

/// The kind of a [`HasManyDeep`](crate::HasManyDeep): any number of related models for each
/// parent.
#[derive(Clone, Copy, Debug, Default)]
pub struct Many;

/// The kind of a [`HasOneDeep`](crate::HasOneDeep): at most one related model for each parent,
/// the first that the relation's ordering puts first.
#[derive(Clone, Copy, Debug, Default)]
pub struct One;

/// The kind of a [`BelongsToThrough`](crate::BelongsToThrough): the one model a parent belongs
/// to through other models it belongs to.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ancestor;

/// Marks the kinds whose path may take every step: [`Many`] and [`One`].
///
/// A [`BelongsToThrough`](crate::BelongsToThrough) only takes `belongs_to` and `morph_to` steps,
/// so that the related model is the one the parent belongs to.
pub trait AnyStep: Kind {}

impl AnyStep for Many {}

impl AnyStep for One {}

impl Kind for Many {
    type Loaded<P: Model, T> = Loaded<P, T>;
    type Single<T> = Vec<T>;

    const NAME: &'static str = "HasManyDeep";

    fn collect<P: Model, T>(
        name: &'static str,
        rows: Vec<(P::Key, T)>,
        limit: Option<usize>,
    ) -> Loaded<P, T> {
        Loaded::new(name, rows, limit)
    }

    fn single<P: Model, T>(mut loaded: Loaded<P, T>, parent: &P) -> Vec<T> {
        loaded.remove(parent)
    }
}

impl Kind for One {
    type Loaded<P: Model, T> = LoadedOne<P, T>;
    type Single<T> = Option<T>;

    const NAME: &'static str = "HasOneDeep";

    fn collect<P: Model, T>(
        name: &'static str,
        rows: Vec<(P::Key, T)>,
        _: Option<usize>,
    ) -> LoadedOne<P, T> {
        LoadedOne::new(name, rows)
    }

    fn single<P: Model, T>(mut loaded: LoadedOne<P, T>, parent: &P) -> Option<T> {
        loaded.remove(parent)
    }
}

impl Kind for Ancestor {
    type Loaded<P: Model, T> = LoadedOne<P, T>;
    type Single<T> = Option<T>;

    const NAME: &'static str = "BelongsToThrough";

    fn collect<P: Model, T>(
        name: &'static str,
        rows: Vec<(P::Key, T)>,
        _: Option<usize>,
    ) -> LoadedOne<P, T> {
        LoadedOne::new(name, rows)
    }

    fn single<P: Model, T>(mut loaded: LoadedOne<P, T>, parent: &P) -> Option<T> {
        loaded.remove(parent)
    }
}

/// Writes `Kind(Parent::name)`, as the relations' `Debug` output starts.
pub(crate) fn describe<H: Kind, P: Model>(
    formatter: &mut fmt::Formatter<'_>,
    name: &str,
) -> fmt::Result {
    write!(formatter, "{}({}::{name})", H::NAME, P::META.name)
}
