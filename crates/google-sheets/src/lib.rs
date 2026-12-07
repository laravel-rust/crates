#![doc = include_str!("../README.md")]

mod a1;
mod auth;
mod client;
mod config;
mod credentials;
mod drive;
mod error;
mod events;
mod fake;
mod jwt;
mod options;
mod provider;
mod raw;
mod responses;
mod rows;
mod sheet;
mod spreadsheet;
mod token;
mod user;

use laravel::auth::social::{self, PendingRedirect, Provider};
use laravel::http::Method;

pub use a1::a1;
pub use client::Sheets;
pub use config::{
    DRIVE_METADATA_READONLY_SCOPE, DRIVE_SCOPE, SPREADSHEETS_READONLY_SCOPE, SPREADSHEETS_SCOPE,
    SheetsConfig,
};
pub use error::{Error, ErrorItem, GoogleError};
pub use events::TokenRefreshed;
pub use fake::{FakeRequest, SheetsFake, fake};
pub use options::{
    DateTimeRenderOption, InsertDataOption, MajorDimension, UnknownOption, ValueInputOption,
    ValueRenderOption,
};
pub use provider::SheetsServiceProvider;
pub use raw::{ApiResponse, PendingRequest};
pub use responses::{
    AppendValuesResponse, BatchClearValuesResponse, BatchUpdateSpreadsheetResponse,
    BatchUpdateValuesResponse, ClearValuesResponse, DriveFile, GridProperties, SheetProperties,
    SpreadsheetProperties, UpdateValuesResponse, ValueRange,
};
pub use rows::{Row, collection};
pub use sheet::Sheet;
pub use spreadsheet::{BatchGet, BatchUpdateValues, PendingSpreadsheet, Spreadsheet};
pub use token::AccessToken;
pub use user::GoogleSheets;

/// The application's [`Sheets`] client.
///
/// # Errors
///
/// Fails with [`Error::ProviderNotRegistered`] when [`SheetsServiceProvider`] isn't
/// registered.
pub fn client() -> Result<Sheets, Error> {
    Sheets::current().ok_or(Error::ProviderNotRegistered)
}

/// A spreadsheet, by its ID: the part of its address after `/spreadsheets/d/`. The PHP
/// package's `Sheets::spreadsheet($id)`.
pub fn spreadsheet(id: impl Into<String>) -> Spreadsheet {
    Sheets::current_or_unregistered().spreadsheet(id)
}

/// The spreadsheet with this title in Google Drive. The PHP package's
/// `Sheets::spreadsheetByTitle($title)`.
///
/// # Errors
///
/// Fails as [`Sheets::spreadsheet_by_title`] does.
pub async fn spreadsheet_by_title(title: &str) -> Result<Spreadsheet, Error> {
    Sheets::current_or_unregistered()
        .spreadsheet_by_title(title)
        .await
}

/// Every spreadsheet the credentials can open in Google Drive. The PHP package's
/// `Sheets::spreadsheetList()`.
///
/// # Errors
///
/// Fails as [`Sheets::spreadsheet_list`] does.
pub async fn spreadsheet_list() -> Result<Vec<DriveFile>, Error> {
    Sheets::current_or_unregistered().spreadsheet_list().await
}

/// Create a spreadsheet with this title. Await it to get the new [`Spreadsheet`].
pub fn create_spreadsheet(title: impl Into<String>) -> PendingSpreadsheet {
    Sheets::current_or_unregistered().create_spreadsheet(title)
}

/// The application's client, calling Google as the user whose token this is. The PHP package's
/// `Sheets::setAccessToken($token)`. See [`Sheets::with_token`].
pub fn with_token(token: impl Into<AccessToken>) -> Sheets {
    Sheets::current_or_unregistered().with_token(token)
}

/// The application's client, with its service account acting as this user of your Google
/// Workspace domain. See [`Sheets::with_subject`].
pub fn with_subject(email: impl Into<String>) -> Sheets {
    Sheets::current_or_unregistered().with_subject(email)
}

/// The access token the application's calls use. The PHP package's `Sheets::getAccessToken()`.
///
/// # Errors
///
/// Fails as [`Sheets::access_token`] does.
pub async fn access_token() -> Result<Option<AccessToken>, Error> {
    Sheets::current_or_unregistered().access_token().await
}

/// A request to any endpoint of the Sheets API. See [`Sheets::request`].
pub fn request(method: Method, path: impl Into<String>) -> PendingRequest {
    Sheets::current_or_unregistered().request(method, path)
}

/// A request to any endpoint of the Drive API. See [`Sheets::drive_request`].
pub fn drive_request(method: Method, path: impl Into<String>) -> PendingRequest {
    Sheets::current_or_unregistered().drive_request(method, path)
}

/// Send the person to Google to sign in with Laravel Rust's social login, asking for the
/// configured scopes, with the configuration's `access_type` and `prompt`, so that Google issues
/// a refresh token. The PHP package's documentation does this with Socialite.
///
/// Laravel Rust's `/auth/google/callback` route, or your own, then gets the person's
/// [`social::Token`], which [`with_token`] takes.
pub fn authorize() -> PendingRedirect {
    let client = Sheets::current_or_unregistered();
    let defaults = SheetsConfig::default();
    let config = client.config().unwrap_or(&defaults);

    social::provider(Provider::GOOGLE)
        .scopes(config.scopes.clone())
        .with([
            ("access_type", config.access_type.clone()),
            ("prompt", config.prompt.clone()),
        ])
}
