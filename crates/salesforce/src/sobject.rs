//! Records of one sObject type: create, read, update, upsert by external ID, delete, describe.

use std::fmt;
use std::future::{Future, IntoFuture};
use std::pin::Pin;

use laravel::http::Method;
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::Error;
use crate::client::{Call, Salesforce};
use crate::error::ApiError;

/// The characters a path segment can't hold as they are.
const SEGMENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

/// How many records an sObject Collections request takes.
pub(crate) const COLLECTION_LIMIT: usize = 200;

/// A value as one segment of a path.
pub(crate) fn segment(value: &str) -> String {
    utf8_percent_encode(value, SEGMENT).to_string()
}

/// What an upsert did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Upserted {
    /// The record's ID.
    pub id: String,
    /// Whether the record was created, rather than updated.
    pub created: bool,
}

/// The result of one record of an sObject Collections request: its ID when it was saved, or the
/// errors that kept it from being saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SaveResult {
    /// The record's ID.
    #[serde(default)]
    pub id: Option<String>,
    /// Whether the record was saved.
    #[serde(default)]
    pub success: bool,
    /// For an upsert, whether the record was created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<bool>,
    /// Why the record wasn't saved.
    #[serde(default)]
    pub errors: Vec<ApiError>,
}

/// The records of one sObject type, such as `Account` or `Invoice__c`, which
/// [`sobject`](crate::sobject) starts.
///
/// ```no_run
/// use serde_json::json;
///
/// # async fn example() -> laravel::Result<()> {
/// let accounts = laravel_salesforce::sobject("Account");
///
/// let id = accounts.create(json!({ "Name": "Dunder Mifflin" })).await?;
/// accounts.update(&id, json!({ "Phone": "555-555-5555" })).await?;
/// let account = accounts.find(&id).fields(["Name", "Phone"]).await?;
/// accounts.delete(&id).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct SObject {
    client: Option<Salesforce>,
    name: String,
}

impl fmt::Debug for SObject {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SObject")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl SObject {
    pub(crate) fn new(client: Option<Salesforce>, name: impl Into<String>) -> Self {
        Self {
            client,
            name: name.into(),
        }
    }

    /// The sObject's API name, such as `Account`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    fn client(&self) -> Result<&Salesforce, Error> {
        self.client.as_ref().ok_or(Error::ProviderNotRegistered)
    }

    fn path(&self, rest: &[&str]) -> String {
        let mut path = format!("sobjects/{}", segment(&self.name));
        for part in rest {
            path.push('/');
            path.push_str(&segment(part));
        }
        path
    }

    /// Create a record, and return its ID.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Api`] when Salesforce refuses the record, such as with
    /// `REQUIRED_FIELD_MISSING`, `INVALID_FIELD` or `DUPLICATE_VALUE`.
    pub async fn create(&self, fields: impl Serialize) -> Result<String, Error> {
        self.create_with(fields, std::iter::empty::<(&str, &str)>())
            .await
    }

    /// Create a record, sending these headers too, such as `Sforce-Auto-Assign`, and return its
    /// ID.
    ///
    /// # Errors
    ///
    /// Fails as [`create`](Self::create) does.
    pub async fn create_with<K, V>(
        &self,
        fields: impl Serialize,
        headers: impl IntoIterator<Item = (K, V)>,
    ) -> Result<String, Error>
    where
        K: Into<String>,
        V: Into<String>,
    {
        let mut call = Call::new(Method::POST, self.path(&[])).json(to_json(fields)?);
        call.headers.extend(
            headers
                .into_iter()
                .map(|(name, value)| (name.into(), value.into())),
        );

        let answer: Value = self.client()?.send(call).await?.json()?;

        answer["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| Error::UnreadableAnswer("a created record has no ID".to_owned()))
    }

    /// Update fields of a record.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Api`] when there is no such record (`404`), or Salesforce refuses
    /// the fields.
    pub async fn update(&self, id: &str, fields: impl Serialize) -> Result<(), Error> {
        let call = Call::new(Method::PATCH, self.path(&[id])).json(to_json(fields)?);
        self.client()?.send(call).await?;

        Ok(())
    }

    /// Update the record whose external ID field holds `value`, or create one when none does.
    ///
    /// ```no_run
    /// use serde_json::json;
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// let upserted = laravel_salesforce::sobject("Account")
    ///     .upsert("External_Id__c", "XYZ1234", json!({ "Name": "Dunder Mifflin" }))
    ///     .await?;
    ///
    /// if upserted.created {
    ///     // A new account...
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails with [`Error::MultipleMatches`] when more than one record holds the value, and
    /// with [`Error::Api`] when the field isn't an external ID field, or Salesforce refuses the
    /// fields.
    pub async fn upsert(
        &self,
        field: &str,
        value: &str,
        fields: impl Serialize,
    ) -> Result<Upserted, Error> {
        let client = self.client()?;
        let call = Call::new(Method::PATCH, self.path(&[field, value])).json(to_json(fields)?);
        let response = client.send(call).await?;

        match response.status() {
            // More than one record holds the value: Salesforce lists their addresses.
            300 => {
                let matches: Vec<String> = response.json().unwrap_or_default();
                Err(Error::MultipleMatches { matches })
            }
            // Older API versions answer an update with no content, so the ID is looked up.
            204 => {
                let id = self
                    .find_by(field, value)
                    .fields(["Id"])
                    .await?
                    .and_then(|record| record["Id"].as_str().map(str::to_owned))
                    .unwrap_or_default();
                Ok(Upserted { id, created: false })
            }
            status => {
                let answer: Value = response.json()?;
                let id = answer["id"].as_str().unwrap_or_default().to_owned();
                let created = answer["created"].as_bool().unwrap_or(status == 201);

                Ok(Upserted { id, created })
            }
        }
    }

    /// Delete a record.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Api`] when there is no such record, or it is deleted already
    /// (`ENTITY_IS_DELETED`).
    pub async fn delete(&self, id: &str) -> Result<(), Error> {
        self.client()?
            .send(Call::new(Method::DELETE, self.path(&[id])))
            .await?;

        Ok(())
    }

    /// The record with this ID, or `None` when Salesforce has no record at that address.
    /// Awaiting it gets every field; [`FindRecord::fields`] names the ones to get.
    pub fn find(&self, id: &str) -> FindRecord {
        FindRecord {
            client: self.client.clone(),
            path: self.path(&[id]),
            fields: Vec::new(),
        }
    }

    /// The record whose external ID field holds `value`, or `None` when none does.
    pub fn find_by(&self, field: &str, value: &str) -> FindRecord {
        FindRecord {
            client: self.client.clone(),
            path: self.path(&[field, value]),
            fields: Vec::new(),
        }
    }

    /// Every field of the sObject, its relationships and its record types, from the
    /// `describe` resource.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Api`] when there is no such sObject (`NOT_FOUND`).
    pub async fn describe(&self) -> Result<Value, Error> {
        self.client()?
            .send(Call::get(self.path(&["describe"])))
            .await?
            .json()
    }

    /// The sObject's basic information and its recently viewed records.
    ///
    /// # Errors
    ///
    /// Fails as [`describe`](Self::describe) does.
    pub async fn metadata(&self) -> Result<Value, Error> {
        self.client()?.send(Call::get(self.path(&[]))).await?.json()
    }

    /// Create up to 200 records in one request, with sObject Collections. With `all_or_none`,
    /// nothing is saved unless everything is.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::TooManySubrequests`] for more than 200 records, and with
    /// [`Error::Api`] when Salesforce refuses the request. A record Salesforce refuses is a
    /// [`SaveResult`] with its errors.
    pub async fn create_many<T: Serialize>(
        &self,
        records: impl IntoIterator<Item = T>,
        all_or_none: bool,
    ) -> Result<Vec<SaveResult>, Error> {
        let records = self.typed(records)?;
        let body = json!({ "allOrNone": all_or_none, "records": records });

        self.collection(Call::new(Method::POST, "composite/sobjects").json(body))
            .await
    }

    /// Update up to 200 records in one request. Each record names its `Id`.
    ///
    /// # Errors
    ///
    /// Fails as [`create_many`](Self::create_many) does.
    pub async fn update_many<T: Serialize>(
        &self,
        records: impl IntoIterator<Item = T>,
        all_or_none: bool,
    ) -> Result<Vec<SaveResult>, Error> {
        let records = self.typed(records)?;
        let body = json!({ "allOrNone": all_or_none, "records": records });

        self.collection(Call::new(Method::PATCH, "composite/sobjects").json(body))
            .await
    }

    /// Upsert up to 200 records in one request by an external ID field, which each record
    /// holds.
    ///
    /// # Errors
    ///
    /// Fails as [`create_many`](Self::create_many) does.
    pub async fn upsert_many<T: Serialize>(
        &self,
        field: &str,
        records: impl IntoIterator<Item = T>,
        all_or_none: bool,
    ) -> Result<Vec<SaveResult>, Error> {
        let records = self.typed(records)?;
        let body = json!({ "allOrNone": all_or_none, "records": records });
        let path = format!(
            "composite/sobjects/{}/{}",
            segment(&self.name),
            segment(field)
        );

        self.collection(Call::new(Method::PATCH, path).json(body))
            .await
    }

    /// Delete up to 200 records in one request.
    ///
    /// # Errors
    ///
    /// Fails as [`create_many`](Self::create_many) does.
    pub async fn delete_many<S: AsRef<str>>(
        &self,
        ids: impl IntoIterator<Item = S>,
        all_or_none: bool,
    ) -> Result<Vec<SaveResult>, Error> {
        let ids: Vec<String> = ids.into_iter().map(|id| id.as_ref().to_owned()).collect();
        check_collection(ids.len())?;

        let call = Call::new(Method::DELETE, "composite/sobjects")
            .query("ids", ids.join(","))
            .query("allOrNone", all_or_none.to_string());

        self.collection(call).await
    }

    /// The records, each with `attributes.type` set to this sObject.
    fn typed<T: Serialize>(
        &self,
        records: impl IntoIterator<Item = T>,
    ) -> Result<Vec<Value>, Error> {
        let records = records
            .into_iter()
            .map(|record| {
                let mut record = match to_json(record)? {
                    Value::Object(record) => record,
                    _ => {
                        return Err(Error::InvalidConfig(
                            "each record of a collection must be a JSON object".to_owned(),
                        ));
                    }
                };
                let attributes = record
                    .entry("attributes")
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Value::Object(attributes) = attributes {
                    attributes
                        .entry("type")
                        .or_insert_with(|| Value::String(self.name.clone()));
                }

                Ok(Value::Object(record))
            })
            .collect::<Result<Vec<_>, Error>>()?;

        check_collection(records.len())?;
        Ok(records)
    }

    async fn collection(&self, call: Call) -> Result<Vec<SaveResult>, Error> {
        self.client()?.send(call).await?.json()
    }
}

fn check_collection(count: usize) -> Result<(), Error> {
    if count > COLLECTION_LIMIT {
        return Err(Error::TooManySubrequests {
            kind: "collection",
            limit: COLLECTION_LIMIT,
            count,
        });
    }
    Ok(())
}

/// A record looked up by its ID or an external ID, which [`SObject::find`] starts. Awaiting it
/// gets the record, or `None` when Salesforce answers `404 Not Found`.
#[must_use = "a lookup does nothing until it is awaited"]
pub struct FindRecord {
    client: Option<Salesforce>,
    path: String,
    fields: Vec<String>,
}

impl fmt::Debug for FindRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FindRecord")
            .field("path", &self.path)
            .field("fields", &self.fields)
            .finish_non_exhaustive()
    }
}

impl FindRecord {
    /// Get only these fields.
    pub fn fields<S: Into<String>>(mut self, fields: impl IntoIterator<Item = S>) -> Self {
        self.fields.extend(fields.into_iter().map(Into::into));
        self
    }

    /// Get the record.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::Api`] when Salesforce refuses the request for another reason than
    /// not finding the record, such as `INVALID_FIELD` for a field that doesn't exist.
    pub async fn get(self) -> Result<Option<Value>, Error> {
        let client = self.client.ok_or(Error::ProviderNotRegistered)?;
        let mut call = Call::get(self.path);
        if !self.fields.is_empty() {
            call = call.query("fields", self.fields.join(","));
        }

        match client.send(call).await {
            Ok(response) => Ok(Some(response.json()?)),
            Err(error) if error.is_not_found() => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl IntoFuture for FindRecord {
    type Output = Result<Option<Value>, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.get())
    }
}

impl Salesforce {
    /// The records of one sObject type, such as `Account`.
    pub fn sobject(&self, name: impl Into<String>) -> SObject {
        SObject::new(Some(self.clone()), name)
    }

    /// Every sObject of the org, with the org's encoding and largest batch size, from the
    /// `sobjects` resource.
    ///
    /// # Errors
    ///
    /// Fails as [`Salesforce::token`] does when there is no token to send.
    pub async fn describe_global(&self) -> Result<Value, Error> {
        self.send(Call::get("sobjects")).await?.json()
    }
}

pub(crate) fn to_json(value: impl Serialize) -> Result<Value, Error> {
    serde_json::to_value(value).map_err(|error| {
        Error::InvalidConfig(format!("a value can't be written as JSON ({error})"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_in_paths_are_encoded() {
        assert_eq!(segment("XYZ1234"), "XYZ1234");
        assert_eq!(segment("a/b c?d#e%"), "a%2Fb%20c%3Fd%23e%25");
        assert_eq!(segment("Café"), "Caf%C3%A9");

        let accounts = SObject::new(None, "Account");
        assert_eq!(
            accounts.path(&["External_Id__c", "ORD/1"]),
            "sobjects/Account/External_Id__c/ORD%2F1"
        );
    }

    #[test]
    fn collection_records_get_their_type() {
        let contacts = SObject::new(None, "Contact");
        let records = contacts
            .typed([
                json!({ "LastName": "Scott" }),
                json!({ "attributes": { "type": "Lead" }, "LastName": "Halpert" }),
            ])
            .unwrap();

        assert_eq!(records[0]["attributes"]["type"], "Contact");
        assert_eq!(records[1]["attributes"]["type"], "Lead");

        let too_many = contacts.typed((0..201).map(|n| json!({ "LastName": n })));
        assert!(matches!(
            too_many,
            Err(Error::TooManySubrequests {
                limit: 200,
                count: 201,
                ..
            })
        ));
    }
}
