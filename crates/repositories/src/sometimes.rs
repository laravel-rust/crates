//! Serializing [`Sometimes`] fields, so that an input for a partial update can derive `Serialize`
//! for a repository's validator.
//!
//! The framework's `Sometimes` doesn't implement `Serialize`. Mark each `Sometimes` field of an
//! input that derives it, and a field the request left out is left out of the JSON too:
//!
//! ```
//! use laravel::validation::Sometimes;
//! use serde::Serialize;
//!
//! #[laravel::input]
//! #[derive(Serialize)]
//! pub struct EditPost {
//!     #[serde(skip_serializing_if = "Sometimes::is_missing", serialize_with = "laravel_repositories::sometimes::serialize")]
//!     pub title: Sometimes<String>,
//! }
//!
//! let edit = EditPost { title: Sometimes::Missing };
//! assert_eq!(serde_json::to_value(&edit).unwrap(), serde_json::json!({}));
//!
//! let edit = EditPost { title: Sometimes::Present("New title".to_owned()) };
//! assert_eq!(serde_json::to_value(&edit).unwrap(), serde_json::json!({ "title": "New title" }));
//! ```

use laravel::validation::Sometimes;
use serde::{Serialize, Serializer};

/// Serializes a sent field as its value, and a missing one as `null`. Pair it with
/// `skip_serializing_if = "Sometimes::is_missing"` to leave missing fields out.
///
/// # Errors
///
/// Returns the error of serializing the value.
pub fn serialize<T: Serialize, S: Serializer>(
    value: &Sometimes<T>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Sometimes::Present(value) => value.serialize(serializer),
        Sometimes::Missing => serializer.serialize_none(),
    }
}
