//! SOQL queries, with every page of their results, and SOSL searches.

use std::fmt;
use std::future::{Future, IntoFuture};
use std::pin::Pin;

use laravel::stream::{Stream, StreamExt};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Error;
use crate::client::{Call, Salesforce};

/// One page of a query's results, as Salesforce answers it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct QueryResult {
    /// How many records the query matches, on every page together.
    #[serde(rename = "totalSize", default)]
    pub total_size: u64,
    /// Whether this is the last page.
    #[serde(default = "yes")]
    pub done: bool,
    /// The page's records. Each has an `attributes` object with its type and address.
    #[serde(default)]
    pub records: Vec<Value>,
    /// Where the next page is, until the last page.
    #[serde(
        rename = "nextRecordsUrl",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub next_records_url: Option<String>,
}

fn yes() -> bool {
    true
}

impl QueryResult {
    /// The page's records read into your own type. A field the type doesn't have, such as
    /// `attributes`, is left out.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::UnreadableAnswer`] when a record doesn't fit the type.
    pub fn records_as<T: DeserializeOwned>(&self) -> Result<Vec<T>, Error> {
        self.records.iter().map(decode).collect()
    }
}

/// A SOQL query, which [`query`](crate::query) and [`query_all`](crate::query_all) start.
///
/// Awaiting it gets the first page of results, as Forrest's `query` does. [`get`](Self::get)
/// gets the records of every page, following `nextRecordsUrl`, and [`pages`](Self::pages)
/// streams the pages one at a time.
#[must_use = "a query does nothing until it is awaited"]
pub struct PendingQuery {
    client: Option<Salesforce>,
    soql: String,
    include_deleted: bool,
    batch_size: Option<u32>,
}

impl fmt::Debug for PendingQuery {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingQuery")
            .field("soql", &self.soql)
            .field("include_deleted", &self.include_deleted)
            .field("batch_size", &self.batch_size)
            .finish_non_exhaustive()
    }
}

impl PendingQuery {
    pub(crate) fn new(client: Option<Salesforce>, soql: impl Into<String>) -> Self {
        Self {
            client,
            soql: soql.into(),
            include_deleted: false,
            batch_size: None,
        }
    }

    /// Include records that were deleted or merged, and archived activities, with the
    /// `queryAll` resource.
    pub fn include_deleted(mut self) -> Self {
        self.include_deleted = true;
        self
    }

    /// Ask for pages of this many records, from 200 to 2,000, with the `Sforce-Query-Options`
    /// header. Salesforce may make pages smaller, as it does for records with many fields.
    pub fn batch_size(mut self, size: u32) -> Self {
        self.batch_size = Some(size.clamp(200, 2000));
        self
    }

    /// The first page of results.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Api`] when Salesforce refuses the query, such as with
    /// `MALFORMED_QUERY` or `INVALID_FIELD`, and as [`Salesforce::token`] does when there is
    /// no token to send.
    pub async fn first_page(self) -> Result<QueryResult, Error> {
        let client = self.client.clone().ok_or(Error::ProviderNotRegistered)?;
        client.query_page(&self.first_call()).await
    }

    /// The records of every page, read into your own type, such as `serde_json::Value` or a
    /// struct with the fields the query selects.
    ///
    /// ```no_run
    /// use serde::Deserialize;
    ///
    /// #[derive(Deserialize)]
    /// #[serde(rename_all = "PascalCase")]
    /// struct Account {
    ///     id: String,
    ///     name: String,
    /// }
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// let accounts: Vec<Account> = laravel_salesforce::query("SELECT Id, Name FROM Account")
    ///     .get()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails as [`first_page`](Self::first_page) does, for any page, and with
    /// [`Error::UnreadableAnswer`] when a record doesn't fit the type.
    pub async fn get<T: DeserializeOwned>(self) -> Result<Vec<T>, Error> {
        let mut pages = Box::pin(self.pages());
        let mut records = Vec::new();

        while let Some(page) = pages.next().await {
            records.extend(page?.records_as::<T>()?);
        }

        Ok(records)
    }

    /// The first record, read into your own type, or `None` when the query matches nothing.
    /// Only the first page is fetched.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    pub async fn first<T: DeserializeOwned>(self) -> Result<Option<T>, Error> {
        let page = self.first_page().await?;
        page.records.first().map(decode).transpose()
    }

    /// How many records the query matches, as `SELECT COUNT() FROM Account` answers it.
    ///
    /// # Errors
    ///
    /// Fails as [`first_page`](Self::first_page) does.
    pub async fn count(self) -> Result<u64, Error> {
        Ok(self.first_page().await?.total_size)
    }

    /// Every page of results, one at a time, fetched as the stream is read.
    pub fn pages(self) -> impl Stream<Item = Result<QueryResult, Error>> + Send + 'static {
        let first = self.first_call();
        let client = self.client;
        let batch_size = self.batch_size;

        laravel::stream::try_stream! {
            let client = client.ok_or(Error::ProviderNotRegistered)?;
            let mut call = Some(first);

            while let Some(next) = call.take() {
                let page = client.query_page(&next).await?;
                call = page
                    .next_records_url
                    .clone()
                    .filter(|_| !page.done)
                    .map(|url| with_batch_size(Call::get(url), batch_size));

                yield page;
            }
        }
    }

    /// How Salesforce would run the query, with the `explain` parameter: the plans it weighed
    /// and their costs. The query isn't run.
    ///
    /// # Errors
    ///
    /// Fails as [`first_page`](Self::first_page) does.
    pub async fn explain(self) -> Result<Value, Error> {
        let client = self.client.ok_or(Error::ProviderNotRegistered)?;
        let call = Call::get("query").query("explain", self.soql);

        client.send(call).await?.json()
    }

    fn first_call(&self) -> Call {
        let resource = if self.include_deleted {
            "queryAll"
        } else {
            "query"
        };

        with_batch_size(
            Call::get(resource).query("q", self.soql.clone()),
            self.batch_size,
        )
    }
}

impl IntoFuture for PendingQuery {
    type Output = Result<QueryResult, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.first_page())
    }
}

fn with_batch_size(mut call: Call, size: Option<u32>) -> Call {
    if let Some(size) = size {
        call.headers.push((
            "Sforce-Query-Options".to_owned(),
            format!("batchSize={size}"),
        ));
    }
    call
}

fn decode<T: DeserializeOwned>(record: &Value) -> Result<T, Error> {
    T::deserialize(record).map_err(|error| {
        Error::UnreadableAnswer(format!(
            "a record doesn't fit the type it is read into ({error})"
        ))
    })
}

impl Salesforce {
    /// A SOQL query. Awaiting it gets the first page; see [`PendingQuery`] for every page.
    pub fn query(&self, soql: impl Into<String>) -> PendingQuery {
        PendingQuery::new(Some(self.clone()), soql)
    }

    /// A SOQL query that includes deleted and merged records, with the `queryAll` resource.
    pub fn query_all(&self, soql: impl Into<String>) -> PendingQuery {
        self.query(soql).include_deleted()
    }

    /// The page of results at `nextRecordsUrl`, as Forrest's `next` gets it.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Api`] when Salesforce no longer has the results, with
    /// `INVALID_QUERY_LOCATOR`.
    pub async fn next(&self, next_records_url: &str) -> Result<QueryResult, Error> {
        self.query_page(&Call::get(next_records_url)).await
    }

    /// A SOSL search. The records come from every object the search returns, each with its
    /// type in `attributes`.
    ///
    /// ```no_run
    /// # async fn example() -> laravel::Result<()> {
    /// let found = laravel_salesforce::search("FIND {Acme} IN NAME FIELDS RETURNING Account(Id, Name), Contact(Id, Name)").await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Api`] when Salesforce refuses the search, such as with
    /// `MALFORMED_SEARCH`.
    pub async fn search(&self, sosl: &str) -> Result<Vec<Value>, Error> {
        let answer: Value = self
            .send(Call::get("search").query("q", sosl))
            .await?
            .json()?;

        // Newer API versions list the records under `searchRecords`; older ones answered with
        // the list itself.
        match answer {
            Value::Array(records) => Ok(records),
            Value::Object(mut object) => match object.remove("searchRecords") {
                Some(Value::Array(records)) => Ok(records),
                None => Ok(Vec::new()),
                Some(_) => Err(Error::UnreadableAnswer(
                    "`searchRecords` isn't a list".to_owned(),
                )),
            },
            Value::Null => Ok(Vec::new()),
            _ => Err(Error::UnreadableAnswer(
                "a search answered with something that isn't a list of records".to_owned(),
            )),
        }
    }

    async fn query_page(&self, call: &Call) -> Result<QueryResult, Error> {
        let page: QueryResult = self.send(call.clone()).await?.json()?;
        Ok(page)
    }
}

/// Write a value as a SOQL or SOSL string literal, quoted and escaped, so that text from
/// people can go into a query without changing it.
///
/// ```
/// use laravel_salesforce::quote;
///
/// let name = "O'Reilly";
/// let soql = format!("SELECT Id FROM Contact WHERE LastName = {}", quote(name));
///
/// assert_eq!(soql, r"SELECT Id FROM Contact WHERE LastName = 'O\'Reilly'");
/// ```
#[must_use]
pub fn quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for character in value.chars() {
        match character {
            '\\' => quoted.push_str(r"\\"),
            '\'' => quoted.push_str(r"\'"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str(r"\n"),
            '\r' => quoted.push_str(r"\r"),
            '\t' => quoted.push_str(r"\t"),
            '\u{8}' => quoted.push_str(r"\b"),
            '\u{c}' => quoted.push_str(r"\f"),
            other => quoted.push(other),
        }
    }
    quoted.push('\'');
    quoted
}

/// Write a value for a `LIKE` pattern, as [`quote`] does, with `%` and `_` matching only
/// themselves. Add the wildcards you want around it.
///
/// ```
/// use laravel_salesforce::quote_like;
///
/// assert_eq!(format!("Name LIKE {}", quote_like("50%_off", "%", "%")), r"Name LIKE '%50\%\_off%'");
/// ```
#[must_use]
pub fn quote_like(value: &str, before: &str, after: &str) -> String {
    let escaped = quote(value);
    let inner = &escaped[1..escaped.len() - 1];
    let inner = inner.replace('%', r"\%").replace('_', r"\_");

    format!("'{before}{inner}{after}'")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_page_reads_as_salesforce_writes_it() {
        let page: QueryResult = serde_json::from_value(json!({
            "totalSize": 3214,
            "done": false,
            "nextRecordsUrl": "/services/data/v62.0/query/01gD0000002HU6KIAW-2000",
            "records": [
                { "attributes": { "type": "Account", "url": "/services/data/v62.0/sobjects/Account/001D000000IRFmaIAH" }, "Id": "001D000000IRFmaIAH", "Name": "Acme" }
            ]
        }))
        .unwrap();

        assert_eq!(page.total_size, 3214);
        assert!(!page.done);
        assert_eq!(
            page.next_records_url.as_deref(),
            Some("/services/data/v62.0/query/01gD0000002HU6KIAW-2000")
        );

        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Account {
            id: String,
            name: String,
        }
        let accounts: Vec<Account> = page.records_as().unwrap();
        assert_eq!(accounts[0].id, "001D000000IRFmaIAH");
        assert_eq!(accounts[0].name, "Acme");

        let count: QueryResult =
            serde_json::from_value(json!({ "totalSize": 12, "done": true, "records": [] }))
                .unwrap();
        assert_eq!(count.total_size, 12);
    }

    #[test]
    fn quoting_escapes_what_soql_escapes() {
        assert_eq!(quote("plain"), "'plain'");
        assert_eq!(quote(r"back\slash"), r"'back\\slash'");
        assert_eq!(quote("line\nbreak\ttab"), r"'line\nbreak\ttab'");
        assert_eq!(quote("say \"hi\""), r#"'say \"hi\"'"#);
        assert_eq!(quote("' OR Name != '"), r"'\' OR Name != \''");
        assert_eq!(quote_like("a_b%c", "", "%"), r"'a\_b\%c%'");
    }
}
