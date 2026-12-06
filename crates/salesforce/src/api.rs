//! The org's resources: limits, API versions, the resource list, and who signed in.

use std::collections::BTreeMap;

use laravel::http::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::Error;
use crate::client::{Call, Salesforce};
use crate::raw::ApiResponse;
use crate::token::ApiVersion;

/// One of the org's limits, such as `DailyApiRequests`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Limit {
    /// How much the org may use.
    #[serde(rename = "Max")]
    pub max: i64,
    /// How much is left.
    #[serde(rename = "Remaining")]
    pub remaining: i64,
    /// What else Salesforce says about the limit, such as the use of each connected app.
    #[serde(flatten)]
    pub details: Map<String, Value>,
}

impl Limit {
    /// How much has been used.
    #[must_use]
    pub fn used(&self) -> i64 {
        self.max - self.remaining
    }
}

impl Salesforce {
    /// The org's limits, by name, such as `DailyApiRequests`, with how much of each is left.
    ///
    /// ```no_run
    /// # async fn example() -> laravel::Result<()> {
    /// let limits = laravel_salesforce::limits().await?;
    /// let calls = &limits["DailyApiRequests"];
    ///
    /// println!("{} of {} API calls left today", calls.remaining, calls.max);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Api`] when the user lacks the "View Setup and Configuration"
    /// permission.
    pub async fn limits(&self) -> Result<BTreeMap<String, Limit>, Error> {
        self.send(Call::get("limits")).await?.json()
    }

    /// The API versions the instance offers, oldest first.
    ///
    /// # Errors
    ///
    /// Fails as [`Salesforce::token`] does when there is no token to send.
    pub async fn versions(&self) -> Result<Vec<ApiVersion>, Error> {
        self.send(Call::get("/services/data")).await?.json()
    }

    /// The resources of the API version, by name, such as `sobjects`, `query` or `limits`,
    /// with their paths.
    ///
    /// # Errors
    ///
    /// Fails as [`Salesforce::token`] does when there is no token to send.
    pub async fn resources(&self) -> Result<BTreeMap<String, String>, Error> {
        self.send(Call::get("")).await?.json()
    }

    /// `GET` one of the version's resources by its name, such as `theme`, `appMenu` or
    /// `tabs`, as Forrest's dynamic methods do. `rest` goes after the resource's path. For
    /// another method, send a [`request`](Salesforce::request) to the path
    /// [`resources`](Salesforce::resources) lists.
    ///
    /// ```no_run
    /// # async fn example() -> laravel::Result<()> {
    /// let theme: serde_json::Value = laravel_salesforce::resource("theme", "").await?.json()?;
    /// let layouts = laravel_salesforce::resource("sobjects", "Account/describe/approvalLayouts").await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Api`] when the org has no resource by that name, or refuses the
    /// request.
    pub async fn resource(&self, name: &str, rest: &str) -> Result<ApiResponse, Error> {
        let resources = self.resources().await?;
        let path = resources.get(name).ok_or_else(|| Error::Api {
            status: 404,
            errors: vec![crate::ApiError::new(
                "NOT_FOUND",
                format!("The API version has no `{name}` resource."),
            )],
            body: String::new(),
        })?;

        let rest = rest.trim_matches('/');
        let path = if rest.is_empty() {
            path.clone()
        } else {
            format!("{}/{rest}", path.trim_end_matches('/'))
        };

        self.send(Call::new(Method::GET, path)).await
    }

    /// Who signed in: the user, the org, and their settings, from the identity URL.
    ///
    /// # Errors
    ///
    /// Fails as [`Salesforce::token`] does when there is no token, and with
    /// [`Error::UnreadableAnswer`] when the token came without an identity URL.
    pub async fn identity(&self) -> Result<Value, Error> {
        let token = self.token().await?;
        let url = token.identity_url().map(str::to_owned).ok_or_else(|| {
            Error::UnreadableAnswer("the token came without an identity URL".to_owned())
        })?;

        self.send(Call::get(url)).await?.json()
    }
}
