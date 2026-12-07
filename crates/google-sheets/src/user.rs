//! The PHP package's `GoogleSheets` trait, for a user model that keeps a Google token.

use crate::client::Sheets;
use crate::token::AccessToken;

/// A type, such as your `User` model, that keeps a Google token, so that `user.sheets()` calls
/// Google as that user. The PHP package's `GoogleSheets` trait.
///
/// ```
/// use laravel_google_sheets_api::{AccessToken, GoogleSheets};
///
/// struct User {
///     google_token: AccessToken,
/// }
///
/// impl GoogleSheets for User {
///     fn sheets_access_token(&self) -> AccessToken {
///         self.google_token.clone()
///     }
/// }
/// ```
///
/// Then, in a handler, `user.sheets().spreadsheet_list().await?` lists the user's spreadsheets.
pub trait GoogleSheets {
    /// The user's token.
    fn sheets_access_token(&self) -> AccessToken;

    /// The application's client, calling Google as this user.
    fn sheets(&self) -> Sheets {
        crate::with_token(self.sheets_access_token())
    }
}
