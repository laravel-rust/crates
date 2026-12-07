//! A spreadsheet: its sheets and properties, changes to its structure, several ranges at once,
//! and creating spreadsheets.

use std::fmt;
use std::future::{Future, IntoFuture};
use std::pin::Pin;

use laravel::http::Method;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::Error;
use crate::client::{Call, Sheets};
use crate::options::{DateTimeRenderOption, MajorDimension, ValueInputOption, ValueRenderOption};
use crate::responses::{
    BatchClearValuesResponse, BatchUpdateSpreadsheetResponse, BatchUpdateValuesResponse,
    SheetProperties, SpreadsheetProperties, ValueRange,
};
use crate::rows::rows_of_cells;
use crate::sheet::Sheet;

/// What a path segment keeps: letters, digits and `-._~`. Everything else is percent-encoded,
/// so that a range such as `'Q1 / Q2'!A1:B2` stays one segment.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// A value percent-encoded to be a segment of a path.
pub(crate) fn segment(text: &str) -> String {
    utf8_percent_encode(text, SEGMENT).to_string()
}

/// A spreadsheet, by its ID: the part of its address after `/spreadsheets/d/`.
///
/// Get one with [`spreadsheet`](crate::spreadsheet), [`spreadsheet_by_title`](crate::spreadsheet_by_title)
/// or [`create_spreadsheet`](crate::create_spreadsheet). It is cheap to clone, and sends nothing
/// until a method that talks to Google is awaited.
#[derive(Clone)]
pub struct Spreadsheet {
    pub(crate) client: Sheets,
    pub(crate) id: String,
}

impl fmt::Debug for Spreadsheet {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Spreadsheet")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl Spreadsheet {
    pub(crate) fn new(client: Sheets, id: impl Into<String>) -> Self {
        Self {
            client,
            id: id.into(),
        }
    }

    /// The spreadsheet's ID.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The spreadsheet's address in Google Sheets.
    #[must_use]
    pub fn url(&self) -> String {
        format!("https://docs.google.com/spreadsheets/d/{}/edit", self.id)
    }

    /// A sheet of the spreadsheet, by its title, as the PHP package's `sheet('Sheet 1')`.
    pub fn sheet(&self, title: impl Into<String>) -> Sheet {
        Sheet::new(self.clone(), title.into())
    }

    /// A sheet of the spreadsheet, by its ID, as the PHP package's `sheetById($id)`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::SheetNotFound`] when the spreadsheet has no such sheet, and as
    /// [`sheets`](Self::sheets) does.
    pub async fn sheet_by_id(&self, sheet_id: i64) -> Result<Sheet, Error> {
        let sheets = self.sheets().await?;
        let found = sheets
            .into_iter()
            .find(|sheet| sheet.sheet_id == sheet_id)
            .ok_or_else(|| Error::SheetNotFound {
                spreadsheet_id: self.id.clone(),
                sheet: format!("with the ID {sheet_id}"),
            })?;
        Ok(self.sheet(found.title))
    }

    /// The properties of every sheet, in their order.
    ///
    /// # Errors
    ///
    /// Fails with Google's error, such as `404` for a spreadsheet that doesn't exist or `403`
    /// for one the credentials can't open.
    pub async fn sheets(&self) -> Result<Vec<SheetProperties>, Error> {
        #[derive(serde::Deserialize, Default)]
        #[serde(default)]
        struct Sheets {
            sheets: Vec<Entry>,
        }
        #[derive(serde::Deserialize, Default)]
        #[serde(default)]
        struct Entry {
            properties: SheetProperties,
        }

        let call = Call::sheets(Method::GET, self.path("")).query("fields", "sheets.properties");
        let found: Sheets = self.send(&call).await?;
        Ok(found
            .sheets
            .into_iter()
            .map(|entry| entry.properties)
            .collect())
    }

    /// Each sheet's ID and title, in their order, as the PHP package's `sheetList()`.
    ///
    /// # Errors
    ///
    /// Fails as [`sheets`](Self::sheets) does.
    pub async fn sheet_list(&self) -> Result<Vec<(i64, String)>, Error> {
        Ok(self
            .sheets()
            .await?
            .into_iter()
            .map(|sheet| (sheet.sheet_id, sheet.title))
            .collect())
    }

    /// The spreadsheet's properties, such as its title and locale, as the PHP package's
    /// `spreadsheetProperties()`.
    ///
    /// # Errors
    ///
    /// Fails with Google's error.
    pub async fn properties(&self) -> Result<SpreadsheetProperties, Error> {
        #[derive(serde::Deserialize, Default)]
        #[serde(default)]
        struct Found {
            properties: SpreadsheetProperties,
        }

        let call = Call::sheets(Method::GET, self.path("")).query("fields", "properties");
        let found: Found = self.send(&call).await?;
        Ok(found.properties)
    }

    /// Add a sheet with this title, at the end, as the PHP package's `addSheet('Title')`, and
    /// get its properties, with the ID Google gave it.
    ///
    /// # Errors
    ///
    /// Fails with Google's error, such as `400` when a sheet already has the title.
    pub async fn add_sheet(&self, title: impl Into<String>) -> Result<SheetProperties, Error> {
        let response = self
            .batch_update(json!([{ "addSheet": { "properties": { "title": title.into() } } }]))
            .await?;
        let properties = response
            .replies
            .first()
            .map(|reply| reply["addSheet"]["properties"].clone())
            .unwrap_or(Value::Null);

        serde_json::from_value(properties).map_err(|error| {
            Error::UnreadableAnswer(format!("the new sheet's properties: {error}"))
        })
    }

    /// Delete the sheet with this title, as the PHP package's `deleteSheet('Title')`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::SheetNotFound`] when no sheet has the title, and with Google's error,
    /// such as `400` for the only sheet of a spreadsheet.
    pub async fn delete_sheet(&self, title: &str) -> Result<(), Error> {
        let sheet_id = self.sheet_id(title).await?;
        self.batch_update(json!([{ "deleteSheet": { "sheetId": sheet_id } }]))
            .await?;
        Ok(())
    }

    /// Give the sheet with the title `from` the title `to`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::SheetNotFound`] when no sheet has the title `from`, and with Google's
    /// error, such as `400` when another sheet has the title `to`.
    pub async fn rename_sheet(&self, from: &str, to: impl Into<String>) -> Result<(), Error> {
        let sheet_id = self.sheet_id(from).await?;
        self.batch_update(json!([{
            "updateSheetProperties": {
                "properties": { "sheetId": sheet_id, "title": to.into() },
                "fields": "title",
            }
        }]))
        .await?;
        Ok(())
    }

    /// Apply requests to the spreadsheet in one batch, such as `addSheet`, `deleteDimension`,
    /// `repeatCell` or `addConditionalFormatRule`, as Google's `spreadsheets.batchUpdate`
    /// documents them. Either all of them are applied or none is.
    ///
    /// ```no_run
    /// use serde_json::json;
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// let spreadsheet = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms");
    ///
    /// spreadsheet
    ///     .batch_update(json!([{
    ///         "updateSheetProperties": {
    ///             "properties": { "sheetId": 0, "gridProperties": { "frozenRowCount": 1 } },
    ///             "fields": "gridProperties.frozenRowCount",
    ///         }
    ///     }]))
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails with [`Error::InvalidValues`] when the requests aren't a list or a request, and
    /// with Google's error.
    pub async fn batch_update(
        &self,
        requests: impl Serialize,
    ) -> Result<BatchUpdateSpreadsheetResponse, Error> {
        let requests = match to_json(requests)? {
            Value::Array(requests) => requests,
            request @ Value::Object(_) => vec![request],
            _ => {
                return Err(Error::InvalidValues(
                    "batch_update takes a list of requests, such as [{\"addSheet\": {..}}]"
                        .to_owned(),
                ));
            }
        };

        let call = Call::sheets(Method::POST, format!("{}:batchUpdate", self.path("")))
            .json(json!({ "requests": requests }));
        self.send(&call).await
    }

    /// Read several ranges at once, such as `["Users!A1:C", "'Q1 totals'!B2"]`, as Google's
    /// `spreadsheets.values.batchGet`. Await it to get a [`ValueRange`] for each range, in their
    /// order.
    pub fn batch_get<S: Into<String>>(&self, ranges: impl IntoIterator<Item = S>) -> BatchGet {
        BatchGet {
            spreadsheet: self.clone(),
            ranges: ranges.into_iter().map(Into::into).collect(),
            major_dimension: None,
            value_render_option: None,
            date_time_render_option: None,
        }
    }

    /// Write several ranges at once, as Google's `spreadsheets.values.batchUpdate`. Add each range
    /// with [`range`](BatchUpdateValues::range), and await it.
    pub fn batch_update_values(&self) -> BatchUpdateValues {
        BatchUpdateValues {
            spreadsheet: self.clone(),
            data: Vec::new(),
            value_input_option: ValueInputOption::default(),
            include_values_in_response: false,
        }
    }

    /// Clear several ranges at once, keeping their formatting, as Google's
    /// `spreadsheets.values.batchClear`.
    ///
    /// # Errors
    ///
    /// Fails with Google's error.
    pub async fn batch_clear<S: Into<String>>(
        &self,
        ranges: impl IntoIterator<Item = S>,
    ) -> Result<BatchClearValuesResponse, Error> {
        let ranges: Vec<String> = ranges.into_iter().map(Into::into).collect();
        let call = Call::sheets(Method::POST, self.path("/values:batchClear"))
            .json(json!({ "ranges": ranges }));
        self.send(&call).await
    }

    /// The ID of the sheet with this title.
    async fn sheet_id(&self, title: &str) -> Result<i64, Error> {
        self.sheets()
            .await?
            .into_iter()
            .find(|sheet| sheet.title == title)
            .map(|sheet| sheet.sheet_id)
            .ok_or_else(|| Error::SheetNotFound {
                spreadsheet_id: self.id.clone(),
                sheet: format!("titled `{title}`"),
            })
    }

    /// The path of the spreadsheet's resource, with `rest` after it.
    pub(crate) fn path(&self, rest: &str) -> String {
        format!("v4/spreadsheets/{}{rest}", segment(&self.id))
    }

    /// Send a request and read Google's answer.
    pub(crate) async fn send<T: DeserializeOwned>(&self, call: &Call) -> Result<T, Error> {
        self.client.send(call).await?.json()
    }
}

impl Sheets {
    /// A spreadsheet, by its ID: the part of its address after `/spreadsheets/d/`, as the PHP
    /// package's `spreadsheet($id)`.
    pub fn spreadsheet(&self, id: impl Into<String>) -> Spreadsheet {
        Spreadsheet::new(self.clone(), id)
    }

    /// Create a spreadsheet with this title. Await it to get the new [`Spreadsheet`].
    pub fn create_spreadsheet(&self, title: impl Into<String>) -> PendingSpreadsheet {
        PendingSpreadsheet::new(self.clone(), title.into())
    }
}

/// Several ranges to read at once. Await it to read them.
#[must_use = "nothing is read until it is awaited"]
pub struct BatchGet {
    spreadsheet: Spreadsheet,
    ranges: Vec<String>,
    major_dimension: Option<MajorDimension>,
    value_render_option: Option<ValueRenderOption>,
    date_time_render_option: Option<DateTimeRenderOption>,
}

impl BatchGet {
    /// Read the values as rows or as columns.
    pub fn major_dimension(mut self, dimension: MajorDimension) -> Self {
        self.major_dimension = Some(dimension);
        self
    }

    /// How values are written: formatted, unformatted, or as formulas.
    pub fn value_render_option(mut self, option: ValueRenderOption) -> Self {
        self.value_render_option = Some(option);
        self
    }

    /// How dates and times are written, when values aren't formatted.
    pub fn date_time_render_option(mut self, option: DateTimeRenderOption) -> Self {
        self.date_time_render_option = Some(option);
        self
    }
}

impl fmt::Debug for BatchGet {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BatchGet")
            .field("spreadsheet", &self.spreadsheet.id)
            .field("ranges", &self.ranges)
            .finish_non_exhaustive()
    }
}

impl IntoFuture for BatchGet {
    type Output = Result<Vec<ValueRange>, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            #[derive(serde::Deserialize, Default)]
            #[serde(default, rename_all = "camelCase")]
            struct Found {
                value_ranges: Vec<ValueRange>,
            }

            let mut call = Call::sheets(Method::GET, self.spreadsheet.path("/values:batchGet"));
            for range in &self.ranges {
                call = call.query("ranges", range.clone());
            }
            let call = call
                .query_if(
                    "majorDimension",
                    self.major_dimension.map(|option| option.as_str()),
                )
                .query_if(
                    "valueRenderOption",
                    self.value_render_option.map(|option| option.as_str()),
                )
                .query_if(
                    "dateTimeRenderOption",
                    self.date_time_render_option.map(|option| option.as_str()),
                );

            let found: Found = self.spreadsheet.send(&call).await?;
            Ok(found.value_ranges)
        })
    }
}

/// Several ranges to write at once. Await it to write them.
#[must_use = "nothing is written until it is awaited"]
pub struct BatchUpdateValues {
    spreadsheet: Spreadsheet,
    data: Vec<(String, Result<Value, Error>)>,
    value_input_option: ValueInputOption,
    include_values_in_response: bool,
}

impl BatchUpdateValues {
    /// Write these rows of cells from the top left of this range, such as `Users!A2`.
    pub fn range(mut self, range: impl Into<String>, values: impl Serialize) -> Self {
        self.data.push((range.into(), to_json(values)));
        self
    }

    /// How the values are read: as they are (the default), or as if someone typed them.
    pub fn value_input_option(mut self, option: ValueInputOption) -> Self {
        self.value_input_option = option;
        self
    }

    /// Whether Google answers with the values after the write.
    pub fn include_values_in_response(mut self, include: bool) -> Self {
        self.include_values_in_response = include;
        self
    }
}

impl fmt::Debug for BatchUpdateValues {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BatchUpdateValues")
            .field("spreadsheet", &self.spreadsheet.id)
            .field(
                "ranges",
                &self.data.iter().map(|(range, _)| range).collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

impl IntoFuture for BatchUpdateValues {
    type Output = Result<BatchUpdateValuesResponse, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let mut data = Vec::with_capacity(self.data.len());
            for (range, values) in self.data {
                data.push(json!({ "range": range, "values": rows_of_cells(values?)? }));
            }

            let mut body = json!({
                "valueInputOption": self.value_input_option.as_str(),
                "data": data,
            });
            if self.include_values_in_response {
                body["includeValuesInResponse"] = json!(true);
            }

            let call =
                Call::sheets(Method::POST, self.spreadsheet.path("/values:batchUpdate")).json(body);
            self.spreadsheet.send(&call).await
        })
    }
}

/// A spreadsheet to create. Await it to create it.
#[must_use = "nothing is created until it is awaited"]
pub struct PendingSpreadsheet {
    client: Sheets,
    title: String,
    sheets: Vec<String>,
    locale: Option<String>,
    time_zone: Option<String>,
}

impl PendingSpreadsheet {
    pub(crate) fn new(client: Sheets, title: String) -> Self {
        Self {
            client,
            title,
            sheets: Vec::new(),
            locale: None,
            time_zone: None,
        }
    }

    /// Start with a sheet with this title. Without any, Google makes one, `Sheet1`.
    pub fn sheet(mut self, title: impl Into<String>) -> Self {
        self.sheets.push(title.into());
        self
    }

    /// The spreadsheet's locale, such as `en_GB`, which decides how values are formatted.
    pub fn locale(mut self, locale: impl Into<String>) -> Self {
        self.locale = Some(locale.into());
        self
    }

    /// The spreadsheet's time zone, such as `Europe/London`.
    pub fn time_zone(mut self, time_zone: impl Into<String>) -> Self {
        self.time_zone = Some(time_zone.into());
        self
    }
}

impl fmt::Debug for PendingSpreadsheet {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingSpreadsheet")
            .field("title", &self.title)
            .field("sheets", &self.sheets)
            .finish_non_exhaustive()
    }
}

impl IntoFuture for PendingSpreadsheet {
    type Output = Result<Spreadsheet, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let mut properties = json!({ "title": self.title });
            if let Some(locale) = &self.locale {
                properties["locale"] = json!(locale);
            }
            if let Some(time_zone) = &self.time_zone {
                properties["timeZone"] = json!(time_zone);
            }
            let mut body = json!({ "properties": properties });
            if !self.sheets.is_empty() {
                body["sheets"] = Value::Array(
                    self.sheets
                        .iter()
                        .map(|title| json!({ "properties": { "title": title } }))
                        .collect(),
                );
            }

            let call = Call::sheets(Method::POST, "v4/spreadsheets").json(body);
            let created: Value = self.client.send(&call).await?.json()?;
            let id = created["spreadsheetId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| {
                    Error::UnreadableAnswer("the new spreadsheet has no ID".to_owned())
                })?;

            Ok(Spreadsheet::new(self.client, id))
        })
    }
}

/// Values written as JSON.
pub(crate) fn to_json(values: impl Serialize) -> Result<Value, Error> {
    serde_json::to_value(values).map_err(|error| Error::InvalidValues(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_stays_one_segment_of_the_path() {
        assert_eq!(segment("'Sheet 1'!A1:B2"), "%27Sheet%201%27%21A1%3AB2");
        assert_eq!(segment("Q1/Q2"), "Q1%2FQ2");
        assert_eq!(
            segment("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms"),
            "1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms"
        );
        assert_eq!(segment("Données"), "Donn%C3%A9es");
    }

    #[test]
    fn a_spreadsheet_knows_its_address() {
        let spreadsheet = Spreadsheet::new(Sheets::current_or_unregistered(), "abc-123");
        assert_eq!(
            spreadsheet.url(),
            "https://docs.google.com/spreadsheets/d/abc-123/edit"
        );
        assert_eq!(
            spreadsheet.path("/values:batchGet"),
            "v4/spreadsheets/abc-123/values:batchGet"
        );
    }
}
