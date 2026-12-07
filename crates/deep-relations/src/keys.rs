//! Which column types a step may join.

/// A column type that may join a column of type `T`: the same type, or the same type with one
/// side an `Option`.
///
/// The step methods of [`DeepRelation`](crate::DeepRelation) take typed columns, such as
/// `User::country_id`, and require their types to fit together. An `i64` foreign key joins an
/// `i64` key, and so does an `Option<i64>` one. An `i64` doesn't join a `String`:
///
/// ```compile_fail
/// # use laravel::model::model;
/// # use laravel_deep_relations::HasManyDeep;
/// # #[model] pub struct Country { pub id: i64, pub code: String }
/// # #[model] pub struct User { pub id: i64, pub country_id: i64 }
/// fn users() -> HasManyDeep<Country, User> {
///     HasManyDeep::new("users").has_many_on(User::country_id, Country::code)
/// }
/// ```
#[diagnostic::on_unimplemented(
    message = "a `{Self}` column can't join a `{T}` column",
    label = "expected a column of the same type as the key it joins",
    note = "a step joins a column to one of the same type, or to an `Option` of it, as `i64` and `Option<i64>`"
)]
pub trait Joinable<T> {}

impl<T> Joinable<T> for T {}

impl<T> Joinable<Option<T>> for T {}

impl<T> Joinable<T> for Option<T> {}

#[cfg(test)]
mod tests {
    use super::Joinable;

    fn joins<A: Joinable<B>, B>() {}

    #[test]
    fn keys_join_their_own_type_and_options_of_it() {
        joins::<i64, i64>();
        joins::<Option<i64>, i64>();
        joins::<i64, Option<i64>>();
        joins::<Option<i64>, Option<i64>>();
        joins::<String, String>();
    }
}
