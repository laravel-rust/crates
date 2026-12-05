use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Who a notification goes to.
///
/// A notifiable returns one from [`Receives<OneSignal>`](laravel::notification::Receives).
/// For most applications that is the user's own ID, which the OneSignal SDK was given as
/// the external ID when the user signed in:
///
/// ```
/// use laravel_onesignal_channel::Target;
///
/// let user_id = 42;
/// let target = Target::external_id(user_id);
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// Users, by the external IDs your application gave them.
    ExternalIds(Vec<String>),

    /// Users, by another alias you defined in OneSignal.
    Aliases {
        /// The alias's label, such as `onesignal_id`.
        label: String,
        /// The users' IDs under that alias.
        ids: Vec<String>,
    },

    /// Devices, by subscription ID. Older OneSignal SDKs call these player IDs.
    Subscriptions(Vec<String>),

    /// Everyone in these segments, such as `Subscribed Users`.
    Segments(Vec<String>),

    /// Everyone who matches these filters, in OneSignal's own filter format.
    Filters(Vec<Value>),
}

impl Target {
    /// One user, by the external ID your application gave them.
    #[must_use]
    pub fn external_id(id: impl ToString) -> Self {
        Self::ExternalIds(vec![id.to_string()])
    }

    /// Several users, by their external IDs.
    #[must_use]
    pub fn external_ids<I>(ids: I) -> Self
    where
        I: IntoIterator,
        I::Item: ToString,
    {
        Self::ExternalIds(strings(ids))
    }

    /// Users by another alias, such as `Target::alias("onesignal_id", [id])`.
    #[must_use]
    pub fn alias<I>(label: impl Into<String>, ids: I) -> Self
    where
        I: IntoIterator,
        I::Item: ToString,
    {
        Self::Aliases {
            label: label.into(),
            ids: strings(ids),
        }
    }

    /// One device, by its subscription ID.
    #[must_use]
    pub fn subscription(id: impl ToString) -> Self {
        Self::Subscriptions(vec![id.to_string()])
    }

    /// Several devices, by their subscription IDs.
    #[must_use]
    pub fn subscriptions<I>(ids: I) -> Self
    where
        I: IntoIterator,
        I::Item: ToString,
    {
        Self::Subscriptions(strings(ids))
    }

    /// Everyone in a segment.
    #[must_use]
    pub fn segment(name: impl Into<String>) -> Self {
        Self::Segments(vec![name.into()])
    }

    /// Everyone in any of several segments.
    #[must_use]
    pub fn segments<I>(names: I) -> Self
    where
        I: IntoIterator,
        I::Item: ToString,
    {
        Self::Segments(strings(names))
    }

    /// Everyone whose tag `key` equals `value`.
    #[must_use]
    pub fn tag(key: impl Into<String>, value: impl ToString) -> Self {
        Self::Filters(vec![json!({
            "field": "tag",
            "key": key.into(),
            "relation": "=",
            "value": value.to_string(),
        })])
    }

    /// Everyone who matches filters written in
    /// [OneSignal's filter format](https://documentation.onesignal.com/reference/create-message).
    #[must_use]
    pub fn filters(filters: impl IntoIterator<Item = Value>) -> Self {
        Self::Filters(filters.into_iter().collect())
    }

    /// Whether the target names nobody.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::ExternalIds(ids) | Self::Subscriptions(ids) | Self::Segments(ids) => {
                ids.is_empty()
            }
            Self::Aliases { label, ids } => label.is_empty() || ids.is_empty(),
            Self::Filters(filters) => filters.is_empty(),
        }
    }

    /// Write the target into a request to OneSignal.
    pub(crate) fn apply(&self, payload: &mut Map<String, Value>) {
        match self {
            Self::ExternalIds(ids) => {
                payload.insert("include_aliases".into(), json!({ "external_id": ids }));
                // OneSignal asks for the channel whenever users are named by an alias.
                payload.insert("target_channel".into(), json!("push"));
            }
            Self::Aliases { label, ids } => {
                payload.insert("include_aliases".into(), json!({ label.as_str(): ids }));
                payload.insert("target_channel".into(), json!("push"));
            }
            Self::Subscriptions(ids) => {
                payload.insert("include_subscription_ids".into(), json!(ids));
            }
            Self::Segments(names) => {
                payload.insert("included_segments".into(), json!(names));
            }
            Self::Filters(filters) => {
                payload.insert("filters".into(), json!(filters));
            }
        }
    }
}

fn strings<I>(values: I) -> Vec<String>
where
    I: IntoIterator,
    I::Item: ToString,
{
    values.into_iter().map(|value| value.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(target: &Target) -> Value {
        let mut payload = Map::new();
        target.apply(&mut payload);

        Value::Object(payload)
    }

    #[test]
    fn users_are_named_by_alias_with_the_push_channel() {
        assert_eq!(
            applied(&Target::external_id(42)),
            json!({ "include_aliases": { "external_id": ["42"] }, "target_channel": "push" })
        );
        assert_eq!(
            applied(&Target::external_ids(["a", "b"])),
            json!({ "include_aliases": { "external_id": ["a", "b"] }, "target_channel": "push" })
        );
        assert_eq!(
            applied(&Target::alias("onesignal_id", ["x"])),
            json!({ "include_aliases": { "onesignal_id": ["x"] }, "target_channel": "push" })
        );
    }

    #[test]
    fn devices_segments_and_filters_have_their_own_fields() {
        assert_eq!(
            applied(&Target::subscription(
                "1dd608f2-c6a1-11e3-851d-000c2940e62c"
            )),
            json!({ "include_subscription_ids": ["1dd608f2-c6a1-11e3-851d-000c2940e62c"] })
        );
        assert_eq!(
            applied(&Target::subscriptions(vec!["a".to_owned(), "b".to_owned()])),
            json!({ "include_subscription_ids": ["a", "b"] })
        );
        assert_eq!(
            applied(&Target::segment("Subscribed Users")),
            json!({ "included_segments": ["Subscribed Users"] })
        );
        assert_eq!(
            applied(&Target::segments(["Active", "Engaged"])),
            json!({ "included_segments": ["Active", "Engaged"] })
        );
        assert_eq!(
            applied(&Target::tag("plan", "pro")),
            json!({ "filters": [{ "field": "tag", "key": "plan", "relation": "=", "value": "pro" }] })
        );
        assert_eq!(
            applied(&Target::filters([
                json!({ "field": "tag", "key": "level", "relation": ">", "value": "10" }),
                json!({ "operator": "OR" }),
                json!({ "field": "amount_spent", "relation": ">", "value": "0" }),
            ])),
            json!({ "filters": [
                { "field": "tag", "key": "level", "relation": ">", "value": "10" },
                { "operator": "OR" },
                { "field": "amount_spent", "relation": ">", "value": "0" },
            ] })
        );
    }

    #[test]
    fn a_target_without_anyone_is_empty() {
        assert!(Target::external_ids(Vec::<String>::new()).is_empty());
        assert!(Target::subscriptions(Vec::<String>::new()).is_empty());
        assert!(Target::segments(Vec::<String>::new()).is_empty());
        assert!(Target::filters([]).is_empty());
        assert!(Target::alias("", ["a"]).is_empty());
        assert!(Target::alias("onesignal_id", Vec::<String>::new()).is_empty());

        assert!(!Target::external_id("a").is_empty());
        assert!(!Target::tag("plan", "pro").is_empty());
    }

    #[test]
    fn a_target_survives_a_queue() {
        for target in [
            Target::external_id(7),
            Target::alias("onesignal_id", ["x"]),
            Target::subscription("s"),
            Target::segment("Subscribed Users"),
            Target::tag("plan", "pro"),
        ] {
            let stored = serde_json::to_string(&target).unwrap();

            assert_eq!(serde_json::from_str::<Target>(&stored).unwrap(), target);
        }

        assert_eq!(
            serde_json::to_value(Target::external_id(7)).unwrap(),
            json!({ "external_ids": ["7"] })
        );
    }
}
