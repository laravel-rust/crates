//! An index's settings: what it has, what the model's marks and the application's code want,
//! and how `search:index`, `algolia:sync` and `search:delete-index` bring one to the other.
//!
//! Each time the engine sends an index its settings, it leaves a marker in the index's
//! `userData`: a fingerprint of what it sent, the names of those settings, and the replicas it
//! made. Comparing the index with the marker tells settings changed in Algolia's dashboard apart
//! from settings changed in the code, as Scout Extended's `scout:sync` does.

use laravel::http::Method;
use laravel::search::Index;
use serde_json::{Map, Value as Json, json};

use crate::Error;
use crate::api::{Api, Call, Route, segment};
use crate::plan::{Plan, differences, entry_name, hash, same, unknown_attributes};

/// The key of the engine's marker in an index's `userData`.
const MARKER: &str = "laravel";

/// What the engine sent an index the last time, from the marker in its `userData`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Marker {
    pub(crate) hash: String,
    pub(crate) keys: Vec<String>,
    pub(crate) replicas: Vec<String>,
}

impl Marker {
    fn of(settings: &Map<String, Json>) -> Option<Self> {
        let user_data = user_data(settings.get("userData"));
        let marker = user_data.get(MARKER)?;
        let strings = |name: &str| -> Vec<String> {
            marker[name]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_str)
                .map(str::to_owned)
                .collect()
        };

        Some(Self {
            hash: marker["hash"].as_str()?.to_owned(),
            keys: strings("keys"),
            replicas: strings("replicas"),
        })
    }
}

/// How an index's settings compare with the code's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    /// The index doesn't exist.
    Missing,
    /// The index has the code's settings.
    InSync,
    /// The code changed since the engine last sent the settings, and the index didn't.
    CodeChanged,
    /// Someone changed the index's settings since the engine last sent them, and the code
    /// didn't change.
    DashboardChanged,
    /// Both changed.
    BothChanged,
    /// The engine never sent this index settings, and it has others.
    Unsynced,
}

/// An index's settings next to the ones its model wants.
#[derive(Debug, Clone)]
pub(crate) struct Inspection {
    pub(crate) index: String,
    pub(crate) plan: Plan,
    /// The index's settings, or `None` when it doesn't exist.
    pub(crate) current: Option<Map<String, Json>>,
    pub(crate) marker: Option<Marker>,
    /// The index's own settings as they should be: the plan's, every replica, and `null` for
    /// the settings the engine sent last time and no longer wants.
    pub(crate) wanted: Map<String, Json>,
    /// The replicas the engine made and no longer wants.
    pub(crate) removed: Vec<String>,
    /// The names of the wanted settings the index holds otherwise.
    pub(crate) differences: Vec<String>,
}

impl Inspection {
    pub(crate) fn status(&self) -> Status {
        let Some(current) = &self.current else {
            return Status::Missing;
        };
        if self.differences.is_empty() && self.removed.is_empty() {
            return Status::InSync;
        }
        let Some(marker) = &self.marker else {
            return Status::Unsynced;
        };
        let code_changed = marker.hash != self.plan.hash();
        let dashboard_changed = sent_values(current, marker) != marker.hash;

        match (code_changed, dashboard_changed) {
            (_, false) => Status::CodeChanged,
            (false, true) => Status::DashboardChanged,
            (true, true) => Status::BothChanged,
        }
    }

    /// The settings that sending the code's replaces although someone set them outside the code.
    /// When the index changed since the engine last sent its settings, that's every setting that
    /// differs, including one put back to Algolia's default. When the engine never sent it any,
    /// it's those the index had set. When only the code changed, it's none.
    pub(crate) fn replaced(&self) -> Vec<String> {
        match self.status() {
            Status::DashboardChanged | Status::BothChanged => self.differences.clone(),
            Status::Unsynced => self.overwritten(),
            Status::Missing | Status::InSync | Status::CodeChanged => Vec::new(),
        }
    }

    /// The settings that differ and that the index had set, rather than left at Algolia's
    /// defaults.
    fn overwritten(&self) -> Vec<String> {
        let current = self.current.clone().unwrap_or_default();
        self.differences
            .iter()
            .filter(|name| !same(name, &Json::Null, current.get(name.as_str())))
            .cloned()
            .collect()
    }

    /// The index's value of the setting `name`, `null` when it has none.
    pub(crate) fn current_value(&self, name: &str) -> Json {
        self.current
            .as_ref()
            .and_then(|current| current.get(name).cloned())
            .unwrap_or_default()
    }

    /// Whether the index needs its settings or its marker sent.
    fn needs_sending(&self) -> bool {
        let fresh = Marker {
            hash: self.plan.hash(),
            keys: self.plan.settings.keys().cloned().collect(),
            replicas: self.plan.replica_entries(),
        };
        self.current.is_none()
            || !self.differences.is_empty()
            || self.marker.as_ref() != Some(&fresh)
    }
}

/// The fingerprint of the values an index now has for the settings the engine last sent, to
/// compare with the marker's.
fn sent_values(current: &Map<String, Json>, marker: &Marker) -> String {
    let mut settings = Map::new();
    for key in &marker.keys {
        if let Some(value) = current.get(key) {
            settings.insert(key.clone(), value.clone());
        }
    }
    let replicas = entries(current.get("replicas"));
    let still_there: Vec<String> = marker
        .replicas
        .iter()
        .filter(|entry| replicas.contains(entry))
        .cloned()
        .collect();

    hash(&settings, &still_there)
}

/// The settings of the index `name`, or `None` when it doesn't exist.
pub(crate) async fn settings(api: &Api, name: &str) -> Result<Option<Map<String, Json>>, Error> {
    let call = Call::new(
        Method::GET,
        format!("/1/indexes/{}/settings", segment(name)),
        Route::Admin,
        format!("read the settings of index `{name}`"),
    );

    Ok(api
        .send(call)
        .await?
        .found()
        .map(|settings| match settings {
            Json::Object(settings) => settings,
            _ => Map::new(),
        }))
}

/// Compare the index of `index` with the settings its model wants.
pub(crate) async fn inspect(api: &Api, index: &Index) -> Result<Inspection, Error> {
    let plan = Plan::of(index, api.config.settings_for(index), api.config.replicas);
    let current = settings(api, &index.name).await?;

    Ok(compare(&index.name, plan, current))
}

/// The inspection of the index `name`, whose settings are `current`, against `plan`.
pub(crate) fn compare(name: &str, plan: Plan, current: Option<Map<String, Json>>) -> Inspection {
    let empty = Map::new();
    let existing = current.as_ref().unwrap_or(&empty);
    let marker = Marker::of(existing);
    let owned = marker
        .as_ref()
        .map(|marker| marker.replicas.clone())
        .unwrap_or_default();

    let ours = plan.replica_entries();
    let mut replicas = ours.clone();
    // Replicas someone else made stay, and so do the ones the code lists...
    for entry in entries(existing.get("replicas"))
        .into_iter()
        .chain(plan.other_replicas.iter().cloned())
    {
        if !owned.contains(&entry) && !replicas.contains(&entry) {
            replicas.push(entry);
        }
    }
    let removed: Vec<String> = owned
        .iter()
        .filter(|entry| !ours.contains(entry))
        .cloned()
        .collect();

    let mut wanted = plan.settings.clone();
    wanted.insert("replicas".into(), json!(replicas));
    // ...and a setting the engine sent last time and no longer wants goes back to its default.
    if let Some(marker) = &marker {
        for key in &marker.keys {
            wanted.entry(key.clone()).or_insert(Json::Null);
        }
    }
    let differences = differences(&wanted, existing);

    Inspection {
        index: name.to_owned(),
        plan,
        current,
        marker,
        wanted,
        removed,
        differences,
    }
}

/// What sending an index its settings changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Sent {
    /// The index's settings were sent.
    pub(crate) index: bool,
    /// The replicas whose settings were sent.
    pub(crate) replicas: Vec<String>,
    /// The replicas that were deleted.
    pub(crate) removed: Vec<String>,
}

/// Create the index of `index` when it's missing, and send it and its replicas the settings
/// they need, as `search:index` does. Settings someone changed outside the code are replaced,
/// with a warning in the log that names them, and so are settings that name attributes the
/// records don't have.
pub(crate) async fn sync_index(api: &Api, index: &Index) -> Result<Sent, Error> {
    let inspection = inspect(api, index).await?;
    let replaced = inspection.replaced();
    if !replaced.is_empty() {
        let settings = replaced.join(", ");
        match inspection.status() {
            Status::Unsynced => tracing::warn!(
                index = %index.name,
                %settings,
                "The Algolia index had settings that your code never sent, and search:index replaced them with your \
                 code's; run algolia:sync to compare them first"
            ),
            Status::BothChanged => tracing::warn!(
                index = %index.name,
                %settings,
                "Settings of the Algolia index were changed outside your code and in your code since they were last \
                 sent, and search:index replaced them with your code's; run algolia:sync to compare them first"
            ),
            _ => tracing::warn!(
                index = %index.name,
                %settings,
                "Settings of the Algolia index were changed outside your code since they were last sent, and \
                 search:index replaced them with your code's; run algolia:sync to compare them first"
            ),
        }
    }
    let unknown = unknown_attributes(index, &inspection.plan.settings);
    if !unknown.is_empty() {
        tracing::warn!(
            index = %index.name,
            attributes = %unknown.join(", "),
            "The settings of the Algolia index name attributes that its records don't have, so Algolia can't use \
             them; a record holds only the fields marked with #[search(..)], such as #[search(filterable)] on a \
             number"
        );
    }

    send(api, &inspection).await
}

/// Send the index and its replicas what `inspection` found they need.
pub(crate) async fn send(api: &Api, inspection: &Inspection) -> Result<Sent, Error> {
    let name = inspection.index.as_str();
    let plan = &inspection.plan;
    let mut sent = Sent::default();

    // Replicas the engine no longer wants are unlinked first, which turns them into indexes of
    // their own, and then deleted.
    if let Some(current) = &inspection.current
        && !inspection.removed.is_empty()
    {
        let remaining: Vec<String> = entries(current.get("replicas"))
            .into_iter()
            .filter(|entry| !inspection.removed.contains(entry))
            .collect();
        put(
            api,
            name,
            json!({ "replicas": remaining }),
            "unlink replicas from",
        )
        .await?;
        for entry in &inspection.removed {
            delete(api, entry_name(entry)).await?;
            sent.removed.push(entry_name(entry).to_owned());
        }
    }

    if inspection.needs_sending() {
        let mut body = inspection.wanted.clone();
        let mut user_data = user_data(
            inspection
                .current
                .as_ref()
                .and_then(|current| current.get("userData")),
        );
        if let Some(Json::Object(code)) = &plan.user_data {
            user_data.extend(code.clone());
        }
        user_data.insert(
            MARKER.into(),
            json!({
                "hash": plan.hash(),
                "keys": plan.settings.keys().collect::<Vec<_>>(),
                "replicas": plan.replica_entries(),
            }),
        );
        body.insert("userData".into(), Json::Object(user_data));
        put(api, name, Json::Object(body), "update the settings of").await?;
        sent.index = true;
    }

    // A standard replica keeps a copy of the settings, which goes back to the defaults like the
    // index's. A virtual replica shares the index's.
    let stale: Vec<String> = inspection
        .wanted
        .iter()
        .filter(|(name, value)| value.is_null() && !plan.settings.contains_key(name.as_str()))
        .map(|(name, _)| name.clone())
        .collect();
    let standard = !plan
        .replicas
        .iter()
        .any(|replica| replica.entry.starts_with("virtual("));
    for replica in &plan.replicas {
        let mut wanted = replica.settings.clone();
        if standard {
            for name in &stale {
                wanted.insert(name.clone(), Json::Null);
            }
        }
        let current = settings(api, &replica.name).await?.unwrap_or_default();
        if !differences(&wanted, &current).is_empty() {
            put(
                api,
                &replica.name,
                Json::Object(wanted),
                "update the settings of replica",
            )
            .await?;
            sent.replicas.push(replica.name.clone());
        }
    }

    Ok(sent)
}

/// Delete the index `name` and the replicas the engine made for it, returning whether it
/// existed. A replica is unlinked from its index first, as Algolia requires.
pub(crate) async fn delete_index(api: &Api, name: &str) -> Result<bool, Error> {
    let Some(current) = settings(api, name).await? else {
        return Ok(false);
    };

    if let Some(primary) = current.get("primary").and_then(Json::as_str)
        && let Some(primary_settings) = settings(api, primary).await?
    {
        let remaining: Vec<String> = entries(primary_settings.get("replicas"))
            .into_iter()
            .filter(|entry| entry_name(entry) != name)
            .collect();
        put(
            api,
            primary,
            json!({ "replicas": remaining }),
            "unlink a replica from",
        )
        .await?;
    }

    let replicas = entries(current.get("replicas"));
    if !replicas.is_empty() {
        put(
            api,
            name,
            json!({ "replicas": [] }),
            "unlink the replicas of",
        )
        .await?;
        let owned = Marker::of(&current)
            .map(|marker| marker.replicas)
            .unwrap_or_default();
        for entry in replicas.iter().filter(|entry| owned.contains(entry)) {
            delete(api, entry_name(entry)).await?;
        }
    }
    delete(api, name).await?;

    Ok(true)
}

/// Send the index `name` the settings `body` and wait until Algolia has applied them.
async fn put(api: &Api, name: &str, body: Json, what: &str) -> Result<(), Error> {
    let action = format!("{what} index `{name}`");
    let call = Call::new(
        Method::PUT,
        format!("/1/indexes/{}/settings", segment(name)),
        Route::Admin,
        action.clone(),
    )
    .json(body);
    if let Some(task) = api.send(call).await?.found() {
        api.wait(name, &task["taskID"], &action).await?;
    }

    Ok(())
}

/// Delete the index `name` and wait until Algolia has.
async fn delete(api: &Api, name: &str) -> Result<(), Error> {
    let action = format!("delete index `{name}`");
    let call = Call::new(
        Method::DELETE,
        format!("/1/indexes/{}", segment(name)),
        Route::Admin,
        action.clone(),
    );
    if let Some(task) = api.send(call).await?.found() {
        api.wait(name, &task["taskID"], &action).await?;
    }

    Ok(())
}

/// The entries of a `replicas` setting.
fn entries(replicas: Option<&Json>) -> Vec<String> {
    replicas
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(str::to_owned)
        .collect()
}

/// An index's `userData` as an object. Scout Extended keeps it as a JSON string, which is read
/// too, and anything else is left behind.
fn user_data(value: Option<&Json>) -> Map<String, Json> {
    match value {
        Some(Json::Object(object)) => object.clone(),
        Some(Json::String(text)) => match serde_json::from_str(text) {
            Ok(Json::Object(object)) => object,
            _ => Map::new(),
        },
        _ => Map::new(),
    }
}

#[cfg(test)]
mod tests {
    use laravel::search::{Field, Kind, Text};

    use super::*;
    use crate::{IndexSettings, Replicas};

    static FIELDS: [Field; 3] = [
        Field {
            name: "title",
            kind: Kind::Text,
            optional: false,
            text: Some(Text::Contains),
            weight: 1,
            filter: false,
            sort: false,
        },
        Field {
            name: "category",
            kind: Kind::Text,
            optional: false,
            text: None,
            weight: 1,
            filter: true,
            sort: false,
        },
        Field {
            name: "views",
            kind: Kind::Integer,
            optional: false,
            text: None,
            weight: 1,
            filter: false,
            sort: true,
        },
    ];

    fn posts() -> Index {
        Index {
            name: "posts".into(),
            model: "Post",
            key: "id",
            key_kind: Kind::Integer,
            fields: &FIELDS,
            dimensions: None,
        }
    }

    fn plan(code: Option<&IndexSettings>) -> Plan {
        Plan::of(&posts(), code, Replicas::Standard)
    }

    fn object(value: Json) -> Map<String, Json> {
        value.as_object().unwrap().clone()
    }

    /// The settings an index has right after the engine sent it `plan`.
    fn sent(plan: &Plan) -> Map<String, Json> {
        let mut settings = plan.settings.clone();
        settings.insert("replicas".into(), json!(plan.replica_entries()));
        settings.insert(
            "userData".into(),
            json!({ MARKER: {
                "hash": plan.hash(),
                "keys": plan.settings.keys().collect::<Vec<_>>(),
                "replicas": plan.replica_entries(),
            }}),
        );
        settings.insert("hitsPerPage".into(), json!(20));
        settings
    }

    #[test]
    fn a_missing_index_is_missing() {
        let inspection = compare("posts", plan(None), None);

        assert_eq!(inspection.status(), Status::Missing);
        assert!(inspection.needs_sending());
        assert_eq!(
            inspection.differences,
            ["searchableAttributes", "attributesForFaceting", "replicas"]
        );
    }

    #[test]
    fn an_index_as_last_sent_is_in_sync() {
        let plan = plan(None);
        let inspection = compare("posts", plan.clone(), Some(sent(&plan)));

        assert_eq!(inspection.status(), Status::InSync);
        assert!(!inspection.needs_sending());
    }

    #[test]
    fn a_change_in_the_code_is_told_from_one_in_the_dashboard() {
        let before = plan(None);
        let after = plan(Some(&IndexSettings::new().custom_ranking(["desc(likes)"])));

        let code = compare("posts", after.clone(), Some(sent(&before)));
        assert_eq!(code.status(), Status::CodeChanged);
        assert_eq!(code.differences, ["customRanking"]);

        let mut edited = sent(&before);
        edited.insert("searchableAttributes".into(), json!(["category", "title"]));
        let dashboard = compare("posts", before.clone(), Some(edited.clone()));
        assert_eq!(dashboard.status(), Status::DashboardChanged);
        assert_eq!(dashboard.differences, ["searchableAttributes"]);
        assert_eq!(dashboard.replaced(), ["searchableAttributes"]);
        assert_eq!(
            dashboard.current_value("searchableAttributes"),
            json!(["category", "title"])
        );
        // Sending the code's settings only replaces settings someone else changed.
        assert!(code.replaced().is_empty());

        let both = compare("posts", after, Some(edited));
        assert_eq!(both.status(), Status::BothChanged);
        assert_eq!(both.replaced(), ["searchableAttributes", "customRanking"]);
    }

    #[test]
    fn a_setting_put_back_to_its_default_in_the_dashboard_is_replaced_too() {
        let code = IndexSettings::new()
            .set("typoTolerance", "min")
            .custom_ranking(["desc(views)"]);
        let plan = plan(Some(&code));
        let mut edited = sent(&plan);
        edited.remove("typoTolerance");
        edited.insert("customRanking".into(), json!(["asc(views)"]));

        let inspection = compare("posts", plan, Some(edited));

        assert_eq!(inspection.status(), Status::DashboardChanged);
        assert_eq!(inspection.replaced(), ["typoTolerance", "customRanking"]);
        assert_eq!(inspection.current_value("typoTolerance"), Json::Null);
    }

    #[test]
    fn an_index_the_engine_never_set_up_is_unsynced() {
        let current = object(json!({ "searchableAttributes": ["body"], "hitsPerPage": 20 }));
        let inspection = compare("posts", plan(None), Some(current));

        assert_eq!(inspection.status(), Status::Unsynced);
        // Only what the index had set is replaced; the rest were Algolia's defaults.
        assert_eq!(inspection.replaced(), ["searchableAttributes"]);
    }

    #[test]
    fn replicas_of_others_stay_and_old_ones_of_ours_go() {
        let before = plan(None);
        let mut current = sent(&before);
        current.insert(
            "replicas".into(),
            json!(["posts_views_asc", "posts_views_desc", "posts_editors_pick"]),
        );
        // The field is no longer sortable.
        let now = Plan::of(
            &Index {
                fields: &FIELDS[..2],
                ..posts()
            },
            None,
            Replicas::Standard,
        );

        let inspection = compare("posts", now, Some(current));

        assert_eq!(inspection.removed, ["posts_views_asc", "posts_views_desc"]);
        assert_eq!(inspection.wanted["replicas"], json!(["posts_editors_pick"]));
    }

    #[test]
    fn a_setting_the_code_dropped_goes_back_to_its_default() {
        let before = plan(Some(&IndexSettings::new().set("typoTolerance", "min")));
        let inspection = compare("posts", plan(None), Some(sent(&before)));

        assert_eq!(inspection.wanted["typoTolerance"], Json::Null);
        assert_eq!(inspection.differences, ["typoTolerance"]);
        assert_eq!(inspection.status(), Status::CodeChanged);
    }

    #[test]
    fn scout_extendeds_user_data_is_read_and_kept() {
        let current = object(json!({ "userData": "{\"settingsHash\":\"abc\"}" }));

        assert_eq!(
            user_data(current.get("userData")),
            object(json!({ "settingsHash": "abc" }))
        );
        assert_eq!(Marker::of(&current), None);
        assert!(user_data(Some(&json!(42))).is_empty());
    }
}
