//! What Google answers, as its API documents it.
//!
//! Google leaves out a field whose value is zero or empty, so every field has a default.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::options::MajorDimension;

/// The values of a range: Google's `ValueRange`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct ValueRange {
    /// The range the values cover, such as `Sheet1!A1:C3`. For a read, the whole range asked
    /// for, even when its last rows or columns are empty.
    pub range: String,
    /// Whether the values are rows or columns.
    pub major_dimension: MajorDimension,
    /// The values: rows of cells, or columns of cells. Empty rows and cells at the end are left
    /// out.
    pub values: Vec<Vec<Value>>,
}

/// What writing one range changed: Google's `UpdateValuesResponse`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct UpdateValuesResponse {
    /// The spreadsheet's ID.
    pub spreadsheet_id: String,
    /// The range that was written, such as `Sheet1!A4:C4`.
    pub updated_range: String,
    /// How many rows had a cell written.
    pub updated_rows: u64,
    /// How many columns had a cell written.
    pub updated_columns: u64,
    /// How many cells were written.
    pub updated_cells: u64,
    /// The values after the write, when they were asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_data: Option<ValueRange>,
}

/// What appending changed: Google's `AppendValuesResponse`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct AppendValuesResponse {
    /// The spreadsheet's ID.
    pub spreadsheet_id: String,
    /// The table the rows were appended to, before they were, such as `Sheet1!A1:C3`. `None`
    /// when the range held no table yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table_range: Option<String>,
    /// What was written.
    pub updates: UpdateValuesResponse,
}

/// What clearing a range did: Google's `ClearValuesResponse`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct ClearValuesResponse {
    /// The spreadsheet's ID.
    pub spreadsheet_id: String,
    /// The range that was cleared, cut to the sheet's size, such as `Sheet1!A1:Z1000`.
    pub cleared_range: String,
}

/// What writing several ranges changed: Google's `BatchUpdateValuesResponse`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct BatchUpdateValuesResponse {
    /// The spreadsheet's ID.
    pub spreadsheet_id: String,
    /// How many rows had a cell written.
    pub total_updated_rows: u64,
    /// How many columns had a cell written.
    pub total_updated_columns: u64,
    /// How many cells were written.
    pub total_updated_cells: u64,
    /// How many sheets had a cell written.
    pub total_updated_sheets: u64,
    /// What writing each range changed, in the order of the ranges.
    pub responses: Vec<UpdateValuesResponse>,
}

/// What clearing several ranges did: Google's `BatchClearValuesResponse`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct BatchClearValuesResponse {
    /// The spreadsheet's ID.
    pub spreadsheet_id: String,
    /// The ranges that were cleared.
    pub cleared_ranges: Vec<String>,
}

/// What a batch update of a spreadsheet did: Google's `BatchUpdateSpreadsheetResponse`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct BatchUpdateSpreadsheetResponse {
    /// The spreadsheet's ID.
    pub spreadsheet_id: String,
    /// One reply for each request, in their order, such as `{"addSheet": {"properties": {..}}}`.
    /// A request without a reply has an empty object.
    pub replies: Vec<Value>,
    /// The spreadsheet after the update, when it was asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_spreadsheet: Option<Value>,
}

/// A spreadsheet's properties: Google's `SpreadsheetProperties`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct SpreadsheetProperties {
    /// The spreadsheet's title.
    pub title: String,
    /// Its locale, such as `en_US`.
    pub locale: String,
    /// Its time zone, such as `America/New_York`.
    pub time_zone: String,
    /// When volatile functions are calculated again: `ON_CHANGE`, `MINUTE` or `HOUR`.
    pub auto_recalc: String,
    /// The other properties, such as `defaultFormat` and `spreadsheetTheme`.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// A sheet's properties: Google's `SheetProperties`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct SheetProperties {
    /// The sheet's ID, which stays when its title changes. The first sheet's is often `0`.
    pub sheet_id: i64,
    /// The sheet's title.
    pub title: String,
    /// Where the sheet is among the spreadsheet's sheets, from `0`.
    pub index: i64,
    /// `GRID`, `OBJECT` or `DATA_SOURCE`.
    pub sheet_type: String,
    /// The size of the grid, and its frozen rows and columns.
    pub grid_properties: GridProperties,
    /// Whether the sheet is hidden.
    pub hidden: bool,
    /// Whether the sheet is written right to left.
    pub right_to_left: bool,
    /// The other properties, such as `tabColorStyle`.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// The size of a sheet's grid: Google's `GridProperties`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct GridProperties {
    /// How many rows the sheet has, such as `1000`.
    pub row_count: u64,
    /// How many columns the sheet has, such as `26`.
    pub column_count: u64,
    /// How many rows at the top are frozen.
    pub frozen_row_count: u64,
    /// How many columns at the left are frozen.
    pub frozen_column_count: u64,
    /// The other properties, such as `hideGridlines`.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// A file in Google Drive, as listing spreadsheets gives it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct DriveFile {
    /// The file's ID, which is the spreadsheet's ID.
    pub id: String,
    /// The file's name, which is the spreadsheet's title.
    pub name: String,
    /// When the file last changed, such as `2026-12-07T10:15:00.000Z`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified_time: Option<String>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn fields_google_leaves_out_have_defaults() {
        let response: AppendValuesResponse = serde_json::from_value(json!({
            "spreadsheetId": "abc",
            "updates": { "spreadsheetId": "abc", "updatedRange": "Sheet1!A1:B1", "updatedRows": 1, "updatedColumns": 2, "updatedCells": 2 }
        }))
        .unwrap();

        assert_eq!(response.table_range, None);
        assert_eq!(response.updates.updated_cells, 2);

        let values: ValueRange =
            serde_json::from_value(json!({ "range": "Sheet1!A1:Z1000", "majorDimension": "ROWS" }))
                .unwrap();
        assert!(values.values.is_empty());
        assert_eq!(values.major_dimension, MajorDimension::Rows);
    }

    #[test]
    fn properties_keep_what_they_dont_name() {
        let properties: SheetProperties = serde_json::from_value(json!({
            "sheetId": 1_234_567,
            "title": "Users",
            "index": 1,
            "sheetType": "GRID",
            "gridProperties": { "rowCount": 1000, "columnCount": 26, "frozenRowCount": 1 },
            "tabColorStyle": { "rgbColor": { "red": 1 } }
        }))
        .unwrap();

        assert_eq!(properties.sheet_id, 1_234_567);
        assert_eq!(properties.grid_properties.frozen_row_count, 1);
        assert!(properties.other.contains_key("tabColorStyle"));
        assert_eq!(
            serde_json::to_value(&properties).unwrap()["tabColorStyle"]["rgbColor"]["red"],
            1
        );
    }
}
