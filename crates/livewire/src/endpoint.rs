//! The endpoint livewire.js sends updates to, `POST /livewire/update`.

use std::fmt;
use std::sync::Arc;

use laravel::http::{IntoResponse, Json, Request, Response};
use serde::Deserialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};

use crate::config::LivewireConfig;
use crate::errors::refused;
use crate::frame::Scope;
use crate::lifecycle::{self, Call, ComponentUpdate};
use crate::snapshot::Keys;

/// What livewire.js sends: `{"_token": .., "components": [..]}`.
#[derive(Debug, Deserialize)]
pub(crate) struct Payload {
    components: Vec<RawComponent>,
}

#[derive(Debug, Deserialize)]
struct RawComponent {
    snapshot: String,
    updates: Updates,
    calls: Vec<RawCall>,
}

#[derive(Debug, Deserialize)]
struct RawCall {
    method: String,
    params: Vec<Value>,
}

/// The property updates, in the order the browser sent them. PHP sends an empty map as `[]`.
#[derive(Debug, Default)]
struct Updates(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for Updates {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Ordered;

        impl<'de> Visitor<'de> for Ordered {
            type Value = Updates;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a map of property paths to values")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Updates, A::Error> {
                let mut updates = Vec::new();
                while let Some((path, value)) = map.next_entry::<String, Value>()? {
                    updates.push((path, value));
                }
                Ok(Updates(updates))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Updates, A::Error> {
                if seq.next_element::<de::IgnoredAny>()?.is_some() {
                    return Err(de::Error::custom("updates are a map"));
                }
                Ok(Updates::default())
            }
        }

        deserializer.deserialize_any(Ordered)
    }
}

impl Payload {
    /// Reads and checks a request body against the limits.
    pub(crate) fn parse(
        body: &[u8],
        config: &LivewireConfig,
    ) -> laravel::Result<Vec<ComponentUpdate>> {
        let payload: Self = serde_json::from_slice(body)
            .map_err(|error| refused(400, format!("the update is malformed: {error}")))?;
        if payload.components.is_empty() {
            return Err(refused(400, "the update has no components"));
        }
        if payload.components.len() > config.max_components {
            return Err(refused(413, "the update has too many components"));
        }
        // livewire.js sends each component once: copies of one snapshot would run its actions
        // again from the same state, so the whole request is refused before any of them runs...
        let mut ids = std::collections::HashSet::new();
        for component in &payload.components {
            let id = serde_json::from_str::<Value>(&component.snapshot)
                .ok()
                .and_then(|snapshot| snapshot["memo"]["id"].as_str().map(str::to_owned));
            if let Some(id) = id
                && !ids.insert(id)
            {
                return Err(refused(400, "the update carries the same component twice"));
            }
        }
        let mut components = Vec::with_capacity(payload.components.len());
        for component in payload.components {
            if component.updates.0.len() > config.max_updates {
                return Err(refused(413, "the update changes too many properties"));
            }
            if component.calls.len() > config.max_calls {
                return Err(refused(413, "the update makes too many calls"));
            }
            components.push(ComponentUpdate {
                snapshot: component.snapshot,
                updates: component.updates.0,
                calls: component
                    .calls
                    .into_iter()
                    .map(|call| Call {
                        method: call.method,
                        params: call.params,
                    })
                    .collect(),
            });
        }
        Ok(components)
    }
}

/// `POST /livewire/update`: updates each component the request carries and answers with their
/// new snapshots and effects.
///
/// # Errors
///
/// Fails with `400` for a malformed request, `413` for one over the limits, `419` for a snapshot
/// that was tampered with or comes from another release, `404` for an action, listener or
/// property the component doesn't have, and with whatever error a component returns.
pub async fn update(request: Request) -> laravel::Result<Response> {
    let config = LivewireConfig::current();
    let body = request
        .content()
        .ok_or_else(|| refused(400, "a Livewire update is a JSON body"))?;
    let components = Payload::parse(body, &config)?;
    let keys = Keys::current()?;

    let scope = Scope::new(true);
    let (parts, body) = request.into_http().into_parts();
    scope.set_parts(parts.clone());
    let request = Arc::new(Request::from_http(
        laravel::axum::http::Request::from_parts(parts, body),
    ));
    scope.set_request(Arc::clone(&request));
    let result = Arc::clone(&scope)
        .run(async {
            let mut responses = Vec::with_capacity(components.len());
            for component in components {
                responses.push(lifecycle::update(component, &scope, &keys).await?);
            }
            Ok::<_, laravel::Error>(responses)
        })
        .await;
    let responses = match result {
        Ok(responses) => responses,
        Err(error) => {
            // A persistent middleware of the page answered for the whole request...
            return match crate::persistent::take_refusal(&error) {
                Some(response) => Ok(response),
                None => Err(error),
            };
        }
    };

    // Flashed data shows in this render only, unless a component redirected...
    if !scope.redirected()
        && let Some(session) = scope.session()
    {
        for key in session.get::<Vec<String>>("_flash.new").unwrap_or_default() {
            session.forget(&key);
        }
    }

    Ok(Json(json!({ "components": responses, "assets": [] })).into_response())
}
