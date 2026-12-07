use std::fmt;

use laravel::model::Model;
use laravel::validation::Rules;
use serde::Serialize;

/// The write a [`Validator`] checks, the counterpart of the PHP package's
/// `ValidatorInterface::RULE_CREATE` and `RULE_UPDATE`.
pub enum Action<'a, M: Model> {
    /// A create: `create`, and `update_or_create`.
    Create,
    /// An update of the model with this key. Pass the key to `Rule::unique(..).ignore(..)` so the
    /// row being updated doesn't count as taken, as the PHP package's `setId` does for `unique`.
    Update(&'a M::Key),
}

impl<M: Model> Action<'_, M> {
    /// Whether this is a create.
    #[must_use]
    pub const fn is_create(&self) -> bool {
        matches!(self, Self::Create)
    }

    /// The key of the updated model, for an update.
    #[must_use]
    pub const fn key(&self) -> Option<&M::Key> {
        match self {
            Self::Create => None,
            Self::Update(key) => Some(key),
        }
    }
}

impl<M: Model> Clone for Action<'_, M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M: Model> Copy for Action<'_, M> {}

impl<M: Model> fmt::Debug for Action<'_, M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Create => formatter.write_str("Create"),
            Self::Update(key) => formatter.debug_tuple("Update").field(key).finish(),
        }
    }
}

/// The rules a repository's writes must pass, the counterpart of the PHP package's
/// `LaravelValidator`.
///
/// The rules are the framework's own [`Rules`], so a failed write answers like any failed
/// validation: a `422` with the errors for an API client, a redirect back with them for a form.
/// The repository checks the input of `create`, `update` and `update_or_create` as JSON, so
/// their input derives `Serialize`.
///
/// ```
/// use laravel::model::model;
/// use laravel::validation::{DatabaseRules, Rule, Rules};
/// use laravel_repositories::{Action, Validator};
///
/// #[model]
/// pub struct Post {
///     pub id: i64,
///     pub title: String,
///     pub slug: String,
/// }
///
/// pub struct PostValidator;
///
/// impl Validator<Post> for PostValidator {
///     fn rules(&self, action: Action<'_, Post>) -> Rules {
///         let slug = match action {
///             Action::Create => Rule::unique(Post::slug),
///             Action::Update(id) => Rule::unique(Post::slug).ignore(*id),
///         };
///
///         Rules::new()
///             .field("title", [Rule::required(), Rule::min_length(3)])
///             .field("slug", (Rule::required(), slug))
///     }
/// }
/// ```
///
/// A closure from an [`Action`] to [`Rules`] is a validator too, which
/// [`Repository::rules`](crate::Repository::rules) takes.
pub trait Validator<M: Model>: Send + Sync + 'static {
    /// The rules of `action`.
    fn rules(&self, action: Action<'_, M>) -> Rules;
}

impl<M, F> Validator<M> for F
where
    M: Model,
    F: for<'a> Fn(Action<'a, M>) -> Rules + Send + Sync + 'static,
{
    fn rules(&self, action: Action<'_, M>) -> Rules {
        self(action)
    }
}

/// Checks `input` against `validator`'s rules for `action`, as a repository does before a write,
/// the counterpart of the PHP package's `$validator->with($input)->passesOrFail($action)`.
///
/// ```no_run
/// # use laravel::model::model;
/// # use laravel::validation::{Rule, Rules};
/// # use laravel_repositories::{Action, Validator};
/// # #[model] pub struct Post { pub id: i64, pub title: String }
/// # struct PostValidator;
/// # impl Validator<Post> for PostValidator {
/// #     fn rules(&self, _: Action<'_, Post>) -> Rules { Rules::new().field("title", [Rule::required()]) }
/// # }
/// # async fn example() -> laravel::Result<()> {
/// let input = serde_json::json!({ "title": "" });
///
/// laravel_repositories::validate(&PostValidator, Action::Create, &input).await?;
/// # Ok(()) }
/// ```
///
/// # Errors
///
/// Returns the framework's validation error when the input fails the rules, which answers with a
/// `422`, or an error when the input doesn't serialize to a JSON object.
pub async fn validate<M: Model>(
    validator: &(impl Validator<M> + ?Sized),
    action: Action<'_, M>,
    input: &impl Serialize,
) -> laravel::Result<()> {
    let attributes = attributes(input)?;
    validator.rules(action).validate(&attributes).await?;
    Ok(())
}

/// The JSON object `input` serializes to, which validators check and `RepositoryEntityCreating`
/// carries.
pub(crate) fn attributes(
    input: &impl Serialize,
) -> laravel::Result<serde_json::Map<String, serde_json::Value>> {
    match serde_json::to_value(input)? {
        serde_json::Value::Object(map) => Ok(map),
        other => Err(laravel::Error::msg(format!(
            "a repository's input must serialize to a JSON object, not `{other}`"
        ))),
    }
}
