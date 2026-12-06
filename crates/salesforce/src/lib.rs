#![doc = include_str!("../README.md")]

mod api;
mod client;
mod composite;
mod config;
mod error;
mod fake;
mod jwt;
mod middleware;
mod provider;
mod query;
mod raw;
mod refusal;
mod sobject;
mod storage;
mod token;
mod web;

use laravel::http::{Method, Redirect, Request};
use serde_json::Value;

pub use api::Limit;
pub use client::Salesforce;
pub use composite::{
    Batch, BatchResponse, BatchResult, Composite, CompositeResponse, SUBREQUEST_LIMIT, SubResponse,
    Subrequest,
};
pub use config::{AuthMethod, SalesforceConfig, TokenStorage, UnknownAuthMethod, UnknownStorage};
pub use error::{ApiError, Error};
pub use fake::{FakeRequest, SalesforceFake, fake};
pub use middleware::share_session;
pub use provider::SalesforceServiceProvider;
pub use query::{PendingQuery, QueryResult, quote, quote_like};
pub use raw::{ApiResponse, PendingRequest};
pub use sobject::{FindRecord, SObject, SaveResult, Upserted};
pub use token::{ApiVersion, Token};
pub use web::{Authorized, PendingAuthorization, routes};

/// The application's client, or the error that says to register the provider.
fn current() -> Result<Salesforce, Error> {
    Salesforce::require()
}

/// The application's [`Salesforce`] client.
///
/// # Errors
///
/// Fails with [`Error::ProviderNotRegistered`] when
/// [`SalesforceServiceProvider`] isn't registered.
pub fn client() -> Result<Salesforce, Error> {
    current()
}

// Signing in.

/// Send the person to Salesforce to sign in with the web server flow. Forrest's
/// `Forrest::authenticate()` for `WebServer`.
///
/// # Errors
///
/// Fails as [`PendingAuthorization::url`] does.
pub fn redirect() -> Result<Redirect, Error> {
    authorize().redirect()
}

/// A sign-in through Salesforce with the web server flow, with options such as another login
/// server or more scopes.
pub fn authorize() -> PendingAuthorization {
    PendingAuthorization::new(Salesforce::current())
}

/// Finish a web server sign-in on your own callback route. Forrest's `Forrest::callback()`.
///
/// # Errors
///
/// Fails as [`Salesforce::callback`] does.
pub async fn callback(request: &Request) -> Result<Authorized, Error> {
    current()?.callback(request).await
}

/// Sign in now with a flow that signs in by itself, and keep the token. Forrest's
/// `Forrest::authenticate()` for the other flows.
///
/// # Errors
///
/// Fails as [`Salesforce::authenticate`] does.
pub async fn authenticate() -> Result<Token, Error> {
    current()?.authenticate().await
}

/// Sign in with the username-password flow as this user. Forrest's `authenticateUser`.
///
/// # Errors
///
/// Fails as [`Salesforce::authenticate_user`] does.
pub async fn authenticate_user(username: &str, password: &str) -> Result<Token, Error> {
    current()?.authenticate_user(username, password).await
}

/// Renew the access token now. Forrest's `Forrest::refresh()`.
///
/// # Errors
///
/// Fails as [`Salesforce::refresh`] does.
pub async fn refresh() -> Result<Token, Error> {
    current()?.refresh().await
}

/// Revoke the token at Salesforce and forget it. Forrest's `Forrest::revoke()`.
///
/// # Errors
///
/// Fails as [`Salesforce::revoke`] does.
pub async fn revoke() -> Result<(), Error> {
    current()?.revoke().await
}

/// Forget the stored token without telling Salesforce.
///
/// # Errors
///
/// Fails as [`Salesforce::forget`] does.
pub async fn forget() -> Result<(), Error> {
    current()?.forget().await
}

/// The token, signing in first when the flow can. Forrest's `Forrest::getToken()`.
///
/// # Errors
///
/// Fails as [`Salesforce::token`] does.
pub async fn token() -> Result<Token, Error> {
    current()?.token().await
}

/// Whether a token is stored. Forrest's `Forrest::hasToken()`.
///
/// # Errors
///
/// Fails as [`Salesforce::has_token`] does.
pub async fn has_token() -> Result<bool, Error> {
    current()?.has_token().await
}

/// The instance URL, such as `https://example.my.salesforce.com`. Forrest's
/// `Forrest::getInstanceURL()`.
///
/// # Errors
///
/// Fails as [`Salesforce::token`] does.
pub async fn instance_url() -> Result<String, Error> {
    current()?.instance_url().await
}

/// The address of the API version's resources. Forrest's `Forrest::getBaseUrl()`.
///
/// # Errors
///
/// Fails as [`Salesforce::token`] does.
pub async fn base_url() -> Result<String, Error> {
    current()?.base_url().await
}

// Queries and searches.

/// A SOQL query. Awaiting it gets the first page; [`PendingQuery::get`] gets every page.
pub fn query(soql: impl Into<String>) -> PendingQuery {
    PendingQuery::new(Salesforce::current(), soql)
}

/// A SOQL query that includes deleted and merged records.
pub fn query_all(soql: impl Into<String>) -> PendingQuery {
    query(soql).include_deleted()
}

/// The page of results at `nextRecordsUrl`. Forrest's `Forrest::next($url)`.
///
/// # Errors
///
/// Fails as [`Salesforce::next`] does.
pub async fn next(next_records_url: &str) -> Result<QueryResult, Error> {
    current()?.next(next_records_url).await
}

/// A SOSL search.
///
/// # Errors
///
/// Fails as [`Salesforce::search`] does.
pub async fn search(sosl: &str) -> Result<Vec<Value>, Error> {
    current()?.search(sosl).await
}

// Records.

/// The records of one sObject type, such as `Account`.
pub fn sobject(name: impl Into<String>) -> SObject {
    SObject::new(Salesforce::current(), name)
}

/// Every field of an sObject, from its `describe` resource. Forrest's
/// `Forrest::describe('Account')`.
///
/// # Errors
///
/// Fails as [`SObject::describe`] does.
pub async fn describe(object: &str) -> Result<Value, Error> {
    sobject(object).describe().await
}

/// Every sObject of the org. Forrest's `Forrest::describe()`.
///
/// # Errors
///
/// Fails as [`Salesforce::describe_global`] does.
pub async fn describe_global() -> Result<Value, Error> {
    current()?.describe_global().await
}

/// A composite request.
pub fn composite() -> Composite {
    Composite::new(Salesforce::current())
}

/// A batch request.
pub fn batch() -> Batch {
    Batch::new(Salesforce::current())
}

// The org.

/// The org's limits. Forrest's `Forrest::limits()`.
///
/// # Errors
///
/// Fails as [`Salesforce::limits`] does.
pub async fn limits() -> Result<std::collections::BTreeMap<String, Limit>, Error> {
    current()?.limits().await
}

/// The API versions the instance offers. Forrest's `Forrest::versions()`.
///
/// # Errors
///
/// Fails as [`Salesforce::versions`] does.
pub async fn versions() -> Result<Vec<ApiVersion>, Error> {
    current()?.versions().await
}

/// The resources of the API version. Forrest's `Forrest::resources()`.
///
/// # Errors
///
/// Fails as [`Salesforce::resources`] does.
pub async fn resources() -> Result<std::collections::BTreeMap<String, String>, Error> {
    current()?.resources().await
}

/// `GET` a resource by its name, as Forrest's dynamic methods such as `Forrest::theme()` do.
///
/// # Errors
///
/// Fails as [`Salesforce::resource`] does.
pub async fn resource(name: &str, rest: &str) -> Result<ApiResponse, Error> {
    current()?.resource(name, rest).await
}

/// Who signed in. Forrest's `Forrest::identity()`.
///
/// # Errors
///
/// Fails as [`Salesforce::identity`] does.
pub async fn identity() -> Result<Value, Error> {
    current()?.identity().await
}

// Any other request.

/// A request with any method to any resource.
pub fn request(method: Method, path: impl Into<String>) -> PendingRequest {
    PendingRequest::new(Salesforce::current(), method, path)
}

/// A `GET` request to any resource. Forrest's `Forrest::get($path)`.
pub fn get(path: impl Into<String>) -> PendingRequest {
    request(Method::GET, path)
}

/// A `POST` request to any resource.
pub fn post(path: impl Into<String>) -> PendingRequest {
    request(Method::POST, path)
}

/// A `PUT` request to any resource.
pub fn put(path: impl Into<String>) -> PendingRequest {
    request(Method::PUT, path)
}

/// A `PATCH` request to any resource.
pub fn patch(path: impl Into<String>) -> PendingRequest {
    request(Method::PATCH, path)
}

/// A `DELETE` request to any resource.
pub fn delete(path: impl Into<String>) -> PendingRequest {
    request(Method::DELETE, path)
}

/// A `HEAD` request to any resource.
pub fn head(path: impl Into<String>) -> PendingRequest {
    request(Method::HEAD, path)
}

/// A `GET` request to one of your org's Apex REST endpoints. Forrest's
/// `Forrest::custom('/myEndpoint')`.
pub fn custom(path: &str) -> PendingRequest {
    get(format!(
        "/services/apexrest/{}",
        path.trim_start_matches('/')
    ))
}
