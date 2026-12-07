//! Rows keyed by a header row, as the PHP package's `Sheets::collection()` makes them, and rows
//! of keyed values put in the header row's order to append them.

use std::fmt;
use std::ops::Index;
use std::sync::Arc;

use serde::de::value::MapDeserializer;
use serde::de::{DeserializeOwned, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::Error;

/// A row of a sheet, keyed by the names in the header row, in the header row's order.
///
/// A row shorter than the header row gets empty strings for its missing cells, as Google leaves
/// empty cells at the end of a row out. Cells to the right of the header row are left out. When
/// two columns have the same name, the later one's cell is kept, in the first one's place.
///
/// ```
/// use laravel_google_sheets_api::collection;
///
/// let rows = collection(["id", "name", "mail"], [["1", "name1", "mail1"], ["2", "name2", ""]]);
///
/// assert_eq!(rows[0]["name"], "name1");
/// assert_eq!(rows[1].get("mail").unwrap(), "");
/// assert_eq!(serde_json::to_string(&rows[0]).unwrap(), r#"{"id":"1","name":"name1","mail":"mail1"}"#);
/// ```
#[derive(Clone, PartialEq)]
pub struct Row {
    columns: Arc<[String]>,
    cells: Vec<Value>,
}

/// What [`Row`]'s index gives for a column it doesn't have.
static NULL: Value = Value::Null;

impl Row {
    /// A row from the header row's names and its cells.
    pub(crate) fn new(columns: Arc<[String]>, cells: Vec<Value>) -> Self {
        Self { columns, cells }
    }

    /// The cell in the column with this name.
    #[must_use]
    pub fn get(&self, column: &str) -> Option<&Value> {
        self.columns
            .iter()
            .position(|name| name == column)
            .and_then(|index| self.cells.get(index))
    }

    /// The names of the columns, in order.
    #[must_use]
    pub fn columns(&self) -> &[String] {
        &self.columns
    }

    /// The cells, in the columns' order.
    #[must_use]
    pub fn values(&self) -> &[Value] {
        &self.cells
    }

    /// Each column's name with its cell, in order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.columns.iter().map(String::as_str).zip(&self.cells)
    }

    /// How many columns the row has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    /// Whether the row has no columns.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// The row as a JSON object.
    #[must_use]
    pub fn to_map(&self) -> Map<String, Value> {
        self.iter()
            .map(|(name, cell)| (name.to_owned(), cell.clone()))
            .collect()
    }

    /// The row read into a type of your own, field by column name.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::InvalidValues`] when a cell doesn't fit its field, such as text in a
    /// number's place.
    pub fn deserialize<T: DeserializeOwned>(&self) -> Result<T, Error> {
        deserialize_row(
            self.iter()
                .map(|(name, cell)| (name.to_owned(), cell.clone())),
        )
    }
}

impl Index<&str> for Row {
    type Output = Value;

    /// The cell in the column with this name, or `null` when there is no such column.
    fn index(&self, column: &str) -> &Value {
        self.get(column).unwrap_or(&NULL)
    }
}

impl fmt::Debug for Row {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_map().entries(self.iter()).finish()
    }
}

impl Serialize for Row {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.len()))?;
        for (name, cell) in self.iter() {
            map.serialize_entry(name, cell)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Row {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RowVisitor;

        impl<'de> Visitor<'de> for RowVisitor {
            type Value = Row;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a row of cells keyed by column")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Row, A::Error> {
                let mut columns = Vec::new();
                let mut cells = Vec::new();
                while let Some((name, cell)) = access.next_entry::<String, Value>()? {
                    columns.push(name);
                    cells.push(cell);
                }
                Ok(Row::new(columns.into(), cells))
            }
        }

        deserializer.deserialize_map(RowVisitor)
    }
}

/// Rows keyed by a header row's names, as the PHP package's `Sheets::collection($header, $rows)`
/// makes them. Each row is a [`Row`].
///
/// ```
/// use laravel_google_sheets_api::collection;
/// use serde_json::json;
///
/// // As `all()` gives them: the header row first.
/// let mut rows = vec![
///     vec![json!("id"), json!("name"), json!("mail")],
///     vec![json!("1"), json!("name1"), json!("mail1")],
///     vec![json!("2"), json!("name2")],
/// ];
/// let header = rows.remove(0);
///
/// let rows = collection(header, rows);
/// assert_eq!(rows[1]["mail"], "");
/// ```
pub fn collection<H, C, R, V>(header: H, rows: R) -> Vec<Row>
where
    H: IntoIterator<Item = C>,
    C: Into<Value>,
    R: IntoIterator,
    R::Item: IntoIterator<Item = V>,
    V: Into<Value>,
{
    let header: Vec<String> = header
        .into_iter()
        .map(|cell| cell_text(&cell.into()))
        .collect();
    let (columns, positions) = unique_columns(&header);

    rows.into_iter()
        .map(|row| {
            let row: Vec<Value> = row.into_iter().map(Into::into).collect();
            let mut cells = vec![Value::Null; columns.len()];
            for (index, position) in positions.iter().enumerate() {
                cells[*position] = row
                    .get(index)
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new()));
            }
            Row::new(Arc::clone(&columns), cells)
        })
        .collect()
}

/// The header's names without repeats, and the place of each of the header's columns among
/// them: a later column with a name already seen takes the earlier one's place.
fn unique_columns(header: &[String]) -> (Arc<[String]>, Vec<usize>) {
    let mut columns: Vec<String> = Vec::new();
    let positions = header
        .iter()
        .map(|name| match columns.iter().position(|seen| seen == name) {
            Some(position) => position,
            None => {
                columns.push(name.clone());
                columns.len() - 1
            }
        })
        .collect();
    (columns.into(), positions)
}

/// Rows keyed by the header row, read into `T`.
pub(crate) fn keyed<T: DeserializeOwned>(mut values: Vec<Vec<Value>>) -> Result<Vec<T>, Error> {
    if values.is_empty() {
        return Ok(Vec::new());
    }
    let header = values.remove(0);
    let rows = collection(header, values);

    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            row.deserialize().map_err(|error| match error {
                // The header is row 1 of the range, so the first row of data is row 2.
                Error::InvalidValues(message) => {
                    Error::InvalidValues(format!("row {} of the range: {message}", index + 2))
                }
                other => other,
            })
        })
        .collect()
}

/// A row's cells by name, read into `T` in the row's order.
fn deserialize_row<T: DeserializeOwned>(
    pairs: impl Iterator<Item = (String, Value)>,
) -> Result<T, Error> {
    let deserializer = MapDeserializer::<_, serde_json::Error>::new(pairs);
    T::deserialize(deserializer).map_err(|error| Error::InvalidValues(error.to_string()))
}

/// A header cell as a column's name.
pub(crate) fn cell_text(cell: &Value) -> String {
    match cell {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        Value::Bool(true) => "TRUE".to_owned(),
        Value::Bool(false) => "FALSE".to_owned(),
        other => other.to_string(),
    }
}

/// Rows to write: each a list of cells, as given.
///
/// # Errors
///
/// Fails when the values aren't a list of rows, or a row isn't a list of cells.
pub(crate) fn rows_of_cells(values: Value) -> Result<Vec<Value>, Error> {
    let Value::Array(rows) = values else {
        return Err(Error::InvalidValues(
            "they must be a list of rows, such as [[\"1\", \"name1\"]]".to_owned(),
        ));
    };
    if let Some(index) = rows.iter().position(|row| !row.is_array()) {
        return Err(Error::InvalidValues(format!(
            "row {} isn't a list of cells",
            index + 1
        )));
    }
    Ok(rows)
}

/// Whether some of the rows to append are keyed by column name, so that the header row is
/// needed to put their cells in order.
pub(crate) fn has_keyed_rows(values: &Value) -> bool {
    values
        .as_array()
        .is_some_and(|rows| rows.iter().any(Value::is_object))
}

/// Rows to append, with keyed rows written in the header row's order, as the PHP package's
/// `orderAppendables()` does: a column the row has no value for, or `null`, is empty.
///
/// # Errors
///
/// Fails when a row names a column the header row doesn't have, or a row is neither a list of
/// cells nor keyed by column.
pub(crate) fn ordered(values: Value, header: &[Value]) -> Result<Vec<Value>, Error> {
    let Value::Array(rows) = values else {
        return Err(Error::InvalidValues(
            "they must be a list of rows, such as [[\"1\", \"name1\"]] or [{\"id\": \"1\"}]"
                .to_owned(),
        ));
    };
    let names: Vec<String> = header.iter().map(cell_text).collect();

    rows.into_iter()
        .enumerate()
        .map(|(index, row)| match row {
            Value::Array(_) => Ok(row),
            Value::Object(fields) => {
                if names.iter().all(String::is_empty) {
                    return Err(Error::InvalidValues(
                        "the range has no header row to put keyed values in order".to_owned(),
                    ));
                }
                if let Some(unknown) = fields.keys().find(|key| !names.contains(key)) {
                    return Err(Error::InvalidValues(format!(
                        "the header row has no column `{unknown}`; its columns are {}",
                        names
                            .iter()
                            .filter(|name| !name.is_empty())
                            .map(|name| format!("`{name}`"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )));
                }
                Ok(Value::Array(
                    names
                        .iter()
                        .map(|name| match fields.get(name) {
                            None | Some(Value::Null) => Value::String(String::new()),
                            Some(value) => value.clone(),
                        })
                        .collect(),
                ))
            }
            _ => Err(Error::InvalidValues(format!(
                "row {} is neither a list of cells nor keyed by column",
                index + 1
            ))),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[derive(Debug, Deserialize, PartialEq)]
    struct Person {
        id: String,
        name: String,
        #[serde(default)]
        mail: Option<String>,
    }

    #[test]
    fn rows_are_keyed_as_the_php_collection_does() {
        let rows = collection(
            ["id", "name", "mail"],
            [vec!["1", "name1", "mail1"], vec!["2", "name2"]],
        );

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["name"], "name1");
        // A short row is padded with empty strings, as the PHP package pads it.
        assert_eq!(rows[1]["mail"], "");
        assert_eq!(rows[1]["missing"], Value::Null);
        assert_eq!(rows[0].columns(), ["id", "name", "mail"]);
    }

    #[test]
    fn cells_to_the_right_of_the_header_are_left_out_and_repeated_names_keep_the_later_cell() {
        let rows = collection(["id", "name", "id"], [["1", "Ann", "one", "extra"]]);

        assert_eq!(rows[0].columns(), ["id", "name"]);
        assert_eq!(rows[0]["id"], "one");
        assert_eq!(rows[0].len(), 2);
    }

    #[test]
    fn rows_read_into_your_own_type_in_header_order() {
        let people: Vec<Person> = keyed(vec![
            vec![json!("id"), json!("name"), json!("mail")],
            vec![json!("1"), json!("Ann"), json!("ann@example.com")],
            vec![json!("2"), json!("Bob")],
        ])
        .unwrap();

        assert_eq!(
            people[1],
            Person {
                id: "2".to_owned(),
                name: "Bob".to_owned(),
                mail: Some(String::new())
            }
        );

        let rows: Vec<Row> =
            keyed(vec![vec![json!("b"), json!("a")], vec![json!(1), json!(2)]]).unwrap();
        assert_eq!(serde_json::to_string(&rows[0]).unwrap(), r#"{"b":1,"a":2}"#);

        assert!(keyed::<Row>(Vec::new()).unwrap().is_empty());
    }

    #[test]
    fn a_cell_that_doesnt_fit_names_its_row() {
        #[derive(Debug, Deserialize)]
        struct Typed {
            #[allow(dead_code)]
            id: i64,
        }

        let error = keyed::<Typed>(vec![vec![json!("id")], vec![json!(1)], vec![json!("x")]])
            .unwrap_err()
            .to_string();
        assert!(error.contains("row 3"), "{error}");
    }

    #[test]
    fn keyed_rows_are_put_in_the_header_rows_order() {
        let header = [json!("id"), json!("name"), json!("mail")];
        let rows = ordered(
            json!([
                { "name": "name4", "mail": "mail4", "id": 4 },
                { "id": 5, "mail": null },
                ["6", "name6", "mail6"],
            ]),
            &header,
        )
        .unwrap();

        assert_eq!(
            rows,
            [
                json!([4, "name4", "mail4"]),
                json!([5, "", ""]),
                json!(["6", "name6", "mail6"])
            ]
        );
    }

    #[test]
    fn a_key_the_header_doesnt_have_is_refused() {
        let error = ordered(
            json!([{ "id": 1, "nmae": "typo" }]),
            &[json!("id"), json!("name")],
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("`nmae`"), "{error}");
        assert!(error.contains("`id`, `name`"), "{error}");

        assert!(ordered(json!([{ "id": 1 }]), &[]).is_err());
        assert!(ordered(json!(["not a row"]), &[json!("id")]).is_err());
    }

    #[test]
    fn rows_to_write_must_be_lists_of_cells() {
        assert!(rows_of_cells(json!([["a", 1]])).is_ok());
        assert!(rows_of_cells(json!(["a", 1])).is_err());
        assert!(rows_of_cells(json!({ "a": 1 })).is_err());
        assert!(has_keyed_rows(&json!([["a"], { "id": 1 }])));
        assert!(!has_keyed_rows(&json!([["a"]])));
    }
}
