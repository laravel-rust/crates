//! Spreadsheets in Google Drive: listing them, and finding one by its title.

use laravel::http::Method;
use serde::Deserialize;

use crate::Error;
use crate::client::{Api, Call, Sheets};
use crate::responses::DriveFile;
use crate::spreadsheet::Spreadsheet;

/// The MIME type Drive gives spreadsheets.
pub(crate) const SPREADSHEET_MIME_TYPE: &str = "application/vnd.google-apps.spreadsheet";

/// The most files Drive gives in one page.
const PAGE_SIZE: &str = "1000";

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FileList {
    files: Vec<DriveFile>,
    next_page_token: Option<String>,
}

impl Sheets {
    /// Every spreadsheet the credentials can open in Google Drive, as the PHP package's
    /// `spreadsheetList()`: its ID and its title, read page by page. Spreadsheets in the trash
    /// are left out.
    ///
    /// # Errors
    ///
    /// Fails with Google's error, such as `403` when the Drive API isn't enabled for the Google
    /// Cloud project, or the token's scopes don't include Drive.
    pub async fn spreadsheet_list(&self) -> Result<Vec<DriveFile>, Error> {
        let query = format!("mimeType = '{SPREADSHEET_MIME_TYPE}' and trashed = false");
        let mut files = Vec::new();
        let mut page_token: Option<String> = None;

        loop {
            let call = Call::new(Api::Drive, Method::GET, "files")
                .query("q", query.clone())
                .query("fields", "nextPageToken, files(id, name, modifiedTime)")
                .query("pageSize", PAGE_SIZE)
                .query_if("pageToken", page_token.take());
            let page: FileList = self.send(&call).await?.json()?;

            files.extend(page.files);
            match page.next_page_token.filter(|token| !token.is_empty()) {
                Some(token) => page_token = Some(token),
                None => return Ok(files),
            }
        }
    }

    /// The spreadsheet with this title in Google Drive, as the PHP package's
    /// `spreadsheetByTitle($title)`. When several have the title, the one changed last.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::SpreadsheetNotFound`] when no spreadsheet has the title, and as
    /// [`spreadsheet_list`](Self::spreadsheet_list) does.
    pub async fn spreadsheet_by_title(&self, title: &str) -> Result<Spreadsheet, Error> {
        let query = format!(
            "mimeType = '{SPREADSHEET_MIME_TYPE}' and name = '{}' and trashed = false",
            escape(title)
        );
        let call = Call::new(Api::Drive, Method::GET, "files")
            .query("q", query)
            .query("fields", "files(id, name, modifiedTime)")
            .query("orderBy", "modifiedTime desc")
            .query("pageSize", "1");
        let page: FileList = self.send(&call).await?.json()?;

        let file = page
            .files
            .into_iter()
            .next()
            .ok_or_else(|| Error::SpreadsheetNotFound {
                title: title.to_owned(),
            })?;
        Ok(self.spreadsheet(file.id))
    }
}

/// A value for a Drive query, inside single quotes: quotes and backslashes are escaped with a
/// backslash.
pub(crate) fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_values_are_escaped_as_drive_reads_them() {
        assert_eq!(escape("Budget"), "Budget");
        assert_eq!(escape("Bob's sheet"), "Bob\\'s sheet");
        assert_eq!(escape("a\\b"), "a\\\\b");
    }
}
