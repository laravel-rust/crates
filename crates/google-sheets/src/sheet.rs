//! A sheet, or a range of it: reading, writing, appending and clearing values.

use std::fmt;

use laravel::http::Method;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::Error;
use crate::a1::a1;
use crate::client::Call;
use crate::options::{
    DateTimeRenderOption, InsertDataOption, MajorDimension, ValueInputOption, ValueRenderOption,
};
use crate::responses::{
    AppendValuesResponse, ClearValuesResponse, SheetProperties, UpdateValuesResponse, ValueRange,
};
use crate::rows::{has_keyed_rows, keyed, ordered, rows_of_cells};
use crate::spreadsheet::{Spreadsheet, segment, to_json};

/// A sheet of a spreadsheet, by its title, or a range of it in A1 notation, with the options
/// that reading and writing it use.
///
/// Get one with [`Spreadsheet::sheet`]. Each method that changes an option gives the sheet
/// back, so they chain as the PHP package's methods do:
///
/// ```no_run
/// use laravel_google_sheets_api::{MajorDimension, ValueRenderOption};
///
/// # async fn example() -> laravel::Result<()> {
/// let values = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms")
///     .sheet("Sheet 1")
///     .range("A1:B2")
///     .major_dimension(MajorDimension::Columns)
///     .value_render_option(ValueRenderOption::UnformattedValue)
///     .all()
///     .await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Sheet {
    spreadsheet: Spreadsheet,
    title: String,
    range: Option<String>,
    major_dimension: Option<MajorDimension>,
    value_render_option: Option<ValueRenderOption>,
    date_time_render_option: Option<DateTimeRenderOption>,
    value_input_option: ValueInputOption,
    insert_data_option: InsertDataOption,
    include_values_in_response: bool,
}

impl fmt::Debug for Sheet {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Sheet")
            .field("spreadsheet", &self.spreadsheet.id())
            .field("range", &self.a1())
            .finish_non_exhaustive()
    }
}

impl Sheet {
    pub(crate) fn new(spreadsheet: Spreadsheet, title: String) -> Self {
        Self {
            spreadsheet,
            title,
            range: None,
            major_dimension: None,
            value_render_option: None,
            date_time_render_option: None,
            value_input_option: ValueInputOption::default(),
            insert_data_option: InsertDataOption::default(),
            include_values_in_response: false,
        }
    }

    /// The spreadsheet the sheet is in.
    #[must_use]
    pub fn spreadsheet(&self) -> &Spreadsheet {
        &self.spreadsheet
    }

    /// The sheet's title.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Only this range of the sheet, in A1 notation, such as `A1:B2`, `A:C`, `2:5` or `A4`. A
    /// range that names a sheet, such as `Totals!A1`, is used as it is. An empty range is the
    /// whole sheet again.
    #[must_use]
    pub fn range(mut self, range: impl Into<String>) -> Self {
        let range = range.into();
        self.range = (!range.trim().is_empty()).then_some(range);
        self
    }

    /// Read and write the values as rows (Google's default) or as columns.
    #[must_use]
    pub fn major_dimension(mut self, dimension: MajorDimension) -> Self {
        self.major_dimension = Some(dimension);
        self
    }

    /// How values that are read are written: formatted (Google's default), unformatted, or as
    /// formulas.
    #[must_use]
    pub fn value_render_option(mut self, option: ValueRenderOption) -> Self {
        self.value_render_option = Some(option);
        self
    }

    /// How dates and times that are read are written, when values aren't formatted.
    #[must_use]
    pub fn date_time_render_option(mut self, option: DateTimeRenderOption) -> Self {
        self.date_time_render_option = Some(option);
        self
    }

    /// How written values are read: as they are (`RAW`, the default, as in the PHP package), or
    /// as if someone typed them (`USER_ENTERED`).
    #[must_use]
    pub fn value_input_option(mut self, option: ValueInputOption) -> Self {
        self.value_input_option = option;
        self
    }

    /// Where appended rows go: over the rows after the table (`OVERWRITE`, the default, as in
    /// the PHP package), or into new rows (`INSERT_ROWS`).
    #[must_use]
    pub fn insert_data_option(mut self, option: InsertDataOption) -> Self {
        self.insert_data_option = option;
        self
    }

    /// Whether Google answers a write with the values after it, in
    /// [`UpdateValuesResponse::updated_data`].
    #[must_use]
    pub fn include_values_in_response(mut self, include: bool) -> Self {
        self.include_values_in_response = include;
        self
    }

    /// The range in A1 notation that reading and writing use, as the PHP package's `ranges()`:
    /// the sheet's title in quotes, with the range after a `!`.
    #[must_use]
    pub fn a1(&self) -> String {
        a1(&self.title, self.range.as_deref().unwrap_or_default())
    }

    // Reading.

    /// The range's values, as rows of cells, as the PHP package's `all()`. Empty rows and cells
    /// at the end are left out, as Google leaves them out; an empty range gives no rows.
    ///
    /// # Errors
    ///
    /// Fails with Google's error, such as `400` for a range it can't read or a sheet that
    /// doesn't exist.
    pub async fn all(&self) -> Result<Vec<Vec<Value>>, Error> {
        Ok(self.value_range().await?.values)
    }

    /// The first row, as the PHP package's `first()`. Empty when the range is.
    ///
    /// # Errors
    ///
    /// Fails as [`all`](Self::all) does.
    pub async fn first(&self) -> Result<Vec<Value>, Error> {
        Ok(self.all().await?.into_iter().next().unwrap_or_default())
    }

    /// The rows after the first, keyed by the names in the first, read into [`Row`](crate::Row),
    /// `serde_json::Value` or a type of your own. This is the PHP package's `get()` followed by
    /// `Sheets::collection($rows->pull(0), $rows)`.
    ///
    /// ```no_run
    /// use laravel_google_sheets_api::Row;
    /// use serde::Deserialize;
    ///
    /// #[derive(Deserialize)]
    /// struct Member {
    ///     id: String,
    ///     name: String,
    ///     mail: String,
    /// }
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// let sheet = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms").sheet("Sheet 1");
    ///
    /// let rows: Vec<Row> = sheet.get().await?;
    /// let members: Vec<Member> = sheet.get().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// A row shorter than the first gets empty strings for its missing cells, as in the PHP
    /// package. With the default formatted values every cell is a string.
    ///
    /// # Errors
    ///
    /// Fails as [`all`](Self::all) does, and with [`Error::InvalidValues`] when a row doesn't
    /// fit the type.
    pub async fn get<T: DeserializeOwned>(&self) -> Result<Vec<T>, Error> {
        keyed(self.all().await?)
    }

    /// The range's values with the range Google read, as Google's `ValueRange`.
    ///
    /// # Errors
    ///
    /// Fails as [`all`](Self::all) does.
    pub async fn value_range(&self) -> Result<ValueRange, Error> {
        let call = Call::sheets(Method::GET, self.values_path(""))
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
        self.spreadsheet.send(&call).await
    }

    /// The sheet's properties, such as its ID, its index and its size, as the PHP package's
    /// `sheetProperties()`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::SheetNotFound`] when the spreadsheet has no sheet with the title, and
    /// with Google's error.
    pub async fn properties(&self) -> Result<SheetProperties, Error> {
        self.spreadsheet
            .sheets()
            .await?
            .into_iter()
            .find(|sheet| sheet.title == self.title)
            .ok_or_else(|| Error::SheetNotFound {
                spreadsheet_id: self.spreadsheet.id().to_owned(),
                sheet: format!("titled `{}`", self.title),
            })
    }

    // Writing.

    /// Write rows of cells from the top left of the range, as the PHP package's `update()`, with
    /// the value input option, `RAW` unless [`value_input_option`](Self::value_input_option)
    /// says otherwise.
    ///
    /// ```no_run
    /// # async fn example() -> laravel::Result<()> {
    /// let sheet = laravel_google_sheets_api::spreadsheet("1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms").sheet("Sheet 1");
    ///
    /// sheet.range("A4").update([["3", "name3", "mail3"]]).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// A `null` cell is left as it is; an empty string empties it.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::InvalidValues`] when the values aren't rows of cells, and with
    /// Google's error, such as `400` when they don't fit the range.
    pub async fn update(&self, values: impl Serialize) -> Result<UpdateValuesResponse, Error> {
        let rows = rows_of_cells(to_json(values)?)?;
        let call = Call::sheets(Method::PUT, self.values_path(""))
            .query("valueInputOption", self.value_input_option.as_str())
            .query_if(
                "includeValuesInResponse",
                self.include_values_in_response.then_some("true"),
            )
            .json(self.body(rows));
        self.spreadsheet.send(&call).await
    }

    /// Add rows after the table in the range, as the PHP package's `append()`. Without a range
    /// the whole sheet is the range, so the rows go after its last row with data.
    ///
    /// The rows are lists of cells, or values keyed by the names in the range's first row, such
    /// as `[{"name": "name4", "mail": "mail4", "id": 4}]` or your own `Serialize` type, which are
    /// written in the first row's order. A name the first row doesn't have is refused; a column
    /// without a value, or with `null`, is left empty.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::InvalidValues`] when the values aren't rows, or name a column the
    /// first row doesn't have, and with Google's error.
    pub async fn append(&self, values: impl Serialize) -> Result<AppendValuesResponse, Error> {
        let values = to_json(values)?;
        let rows = if has_keyed_rows(&values) {
            let header = self.first().await?;
            ordered(values, &header)?
        } else {
            rows_of_cells(values)?
        };

        let call = Call::sheets(Method::POST, self.values_path(":append"))
            .query("valueInputOption", self.value_input_option.as_str())
            .query("insertDataOption", self.insert_data_option.as_str())
            .query_if(
                "includeValuesInResponse",
                self.include_values_in_response.then_some("true"),
            )
            .json(self.body(rows));
        self.spreadsheet.send(&call).await
    }

    /// Empty the range's cells, keeping their formatting, as the PHP package's `clear()`.
    ///
    /// # Errors
    ///
    /// Fails with Google's error.
    pub async fn clear(&self) -> Result<ClearValuesResponse, Error> {
        let call = Call::sheets(Method::POST, self.values_path(":clear")).json(json!({}));
        self.spreadsheet.send(&call).await
    }

    /// The path of the range's values, with `rest` after it.
    fn values_path(&self, rest: &str) -> String {
        self.spreadsheet
            .path(&format!("/values/{}{rest}", segment(&self.a1())))
    }

    /// The `ValueRange` a write sends.
    fn body(&self, rows: Vec<Value>) -> Value {
        let mut body = json!({ "range": self.a1(), "values": rows });
        if let Some(dimension) = self.major_dimension {
            body["majorDimension"] = json!(dimension.as_str());
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::Sheets;

    fn sheet(title: &str) -> Sheet {
        Spreadsheet::new(Sheets::current_or_unregistered(), "abc").sheet(title)
    }

    #[test]
    fn the_range_is_the_php_packages_ranges() {
        assert_eq!(sheet("Sheet 1").a1(), "'Sheet 1'");
        assert_eq!(sheet("Sheet 1").range("A4").a1(), "'Sheet 1'!A4");
        assert_eq!(sheet("Sheet 1").range("Totals!B2").a1(), "Totals!B2");
        assert_eq!(sheet("Sheet 1").range("A4").range("").a1(), "'Sheet 1'");
    }

    #[test]
    fn a_range_is_encoded_into_the_path() {
        assert_eq!(
            sheet("Sheet 1").range("A1:B2").values_path(":append"),
            "v4/spreadsheets/abc/values/%27Sheet%201%27%21A1%3AB2:append"
        );
    }

    #[test]
    fn a_write_sends_the_range_and_the_dimension() {
        let columns = sheet("Data").major_dimension(MajorDimension::Columns);
        assert_eq!(
            columns.body(vec![json!(["a", "b"])]),
            json!({ "range": "'Data'", "values": [["a", "b"]], "majorDimension": "COLUMNS" })
        );
        assert_eq!(
            sheet("Data").body(Vec::new()),
            json!({ "range": "'Data'", "values": [] })
        );
    }
}
