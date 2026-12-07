//! The fake's spreadsheets, answering the Sheets and Drive requests this crate sends as Google's
//! documentation describes them.

use laravel::http::Method;
use serde_json::{Map, Value, json};

use crate::a1::{self, Cells, column_letters};
use crate::drive::SPREADSHEET_MIME_TYPE;
use crate::error::GoogleError;

/// How many rows and columns a new sheet has, as in Google Sheets.
const DEFAULT_ROWS: usize = 1000;
const DEFAULT_COLUMNS: usize = 26;

/// A cell: a value, or a formula, which the fake doesn't calculate.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Cell {
    Value(Value),
    Formula(String),
}

impl Cell {
    fn is_empty(&self) -> bool {
        match self {
            Self::Value(Value::Null) => true,
            Self::Value(Value::String(text)) => text.is_empty(),
            _ => false,
        }
    }

    /// The cell as a value, as `UNFORMATTED_VALUE` gives it.
    pub(crate) fn raw(&self) -> Value {
        match self {
            Self::Value(value) => value.clone(),
            Self::Formula(formula) => Value::String(formula.clone()),
        }
    }

    fn render(&self, render: &str) -> Value {
        match (self, render) {
            (Self::Formula(formula), _) => Value::String(formula.clone()),
            (Self::Value(value), "FORMATTED_VALUE") => Value::String(formatted(value)),
            (Self::Value(value), _) => value.clone(),
        }
    }
}

/// A value as a cell shows it.
fn formatted(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(true) => "TRUE".to_owned(),
        Value::Bool(false) => "FALSE".to_owned(),
        Value::Number(number) => match number.as_f64() {
            Some(float) if float.fract() == 0.0 && float.abs() < 1e15 => {
                format!("{}", float as i64)
            }
            Some(float) => float.to_string(),
            None => number.to_string(),
        },
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A value read as if someone typed it: numbers, booleans and formulas are recognized, and a
/// leading apostrophe keeps text as text.
fn user_entered(value: Value) -> Cell {
    let Value::String(text) = value else {
        return Cell::Value(value);
    };
    if text.starts_with('=') {
        return Cell::Formula(text);
    }
    if let Some(literal) = text.strip_prefix('\'') {
        return Cell::Value(Value::String(literal.to_owned()));
    }
    let trimmed = text.trim();
    if let Ok(integer) = trimmed.parse::<i64>() {
        return Cell::Value(json!(integer));
    }
    if trimmed.chars().any(|character| character.is_ascii_digit())
        && let Ok(float) = trimmed.parse::<f64>()
        && float.is_finite()
    {
        return Cell::Value(json!(float));
    }
    match trimmed.to_ascii_uppercase().as_str() {
        "TRUE" => Cell::Value(Value::Bool(true)),
        "FALSE" => Cell::Value(Value::Bool(false)),
        _ => Cell::Value(Value::String(text)),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Sheet {
    pub(crate) id: i64,
    pub(crate) title: String,
    pub(crate) rows: usize,
    pub(crate) columns: usize,
    pub(crate) hidden: bool,
    pub(crate) frozen_rows: u64,
    pub(crate) grid: Vec<Vec<Cell>>,
}

impl Sheet {
    pub(crate) fn new(id: i64, title: String) -> Self {
        Self {
            id,
            title,
            rows: DEFAULT_ROWS,
            columns: DEFAULT_COLUMNS,
            hidden: false,
            frozen_rows: 0,
            grid: Vec::new(),
        }
    }

    fn cell(&self, row: usize, column: usize) -> Option<&Cell> {
        self.grid.get(row)?.get(column)
    }

    fn set(&mut self, row: usize, column: usize, cell: Cell) {
        if self.grid.len() <= row {
            self.grid.resize(row + 1, Vec::new());
        }
        let line = &mut self.grid[row];
        if line.len() <= column {
            line.resize(column + 1, Cell::Value(Value::Null));
        }
        line[column] = cell;
        self.rows = self.rows.max(row + 1);
        self.columns = self.columns.max(column + 1);
    }

    fn has_data(&self, row: usize, left: usize, right: usize) -> bool {
        (left..=right).any(|column| self.cell(row, column).is_some_and(|cell| !cell.is_empty()))
    }

    /// The values as the fake keeps them, without the empty cells at the end.
    pub(crate) fn values(&self) -> Vec<Vec<Value>> {
        let mut rows: Vec<Vec<Value>> = self
            .grid
            .iter()
            .map(|line| {
                let mut row: Vec<Value> = line.iter().map(Cell::raw).collect();
                while row.last().is_some_and(|cell| cell.is_null() || cell == "") {
                    row.pop();
                }
                row
            })
            .collect();
        while rows.last().is_some_and(Vec::is_empty) {
            rows.pop();
        }
        rows
    }

    fn properties(&self, index: usize) -> Value {
        let mut grid = json!({ "rowCount": self.rows, "columnCount": self.columns });
        if self.frozen_rows > 0 {
            grid["frozenRowCount"] = json!(self.frozen_rows);
        }
        let mut properties = json!({
            "sheetId": self.id,
            "title": self.title,
            "index": index,
            "sheetType": "GRID",
            "gridProperties": grid,
        });
        if self.hidden {
            properties["hidden"] = json!(true);
        }
        properties
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Book {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) locale: String,
    pub(crate) time_zone: String,
    pub(crate) sheets: Vec<Sheet>,
    pub(crate) modified: u64,
}

impl Book {
    fn resource(&self, only: Option<&[String]>) -> Value {
        let sheets: Vec<Value> = self
            .sheets
            .iter()
            .enumerate()
            .filter(|(_, sheet)| only.is_none_or(|titles| titles.contains(&sheet.title)))
            .map(|(index, sheet)| json!({ "properties": sheet.properties(index) }))
            .collect();

        json!({
            "spreadsheetId": self.id,
            "properties": {
                "title": self.title,
                "locale": self.locale,
                "autoRecalc": "ON_CHANGE",
                "timeZone": self.time_zone,
            },
            "sheets": sheets,
            "spreadsheetUrl": format!("https://docs.google.com/spreadsheets/d/{}/edit", self.id),
        })
    }
}

/// A range resolved against a spreadsheet: the sheet, and zero-based bounds, both included.
struct Target {
    sheet: usize,
    top: usize,
    left: usize,
    /// `None` when the range runs to the sheet's last row.
    bottom: Option<usize>,
    /// `None` when the range runs to the sheet's last column.
    right: Option<usize>,
}

/// What a change did, for the fake's assertions.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Change {
    Updated { range: String, values: Vec<Value> },
    Appended { range: String, values: Vec<Value> },
    Cleared { range: String },
    SheetAdded { title: String },
    SheetDeleted { title: String },
    SheetRenamed { from: String, to: String },
    SpreadsheetCreated { title: String },
}

#[derive(Debug, Default)]
pub(crate) struct Engine {
    pub(crate) books: Vec<Book>,
    pub(crate) changes: Vec<Change>,
    clock: u64,
    next_sheet_id: i64,
    next_book: u64,
}

/// An error the fake answers with, as Google would.
pub(crate) type Failure = Box<GoogleError>;

fn invalid(message: impl Into<String>) -> Failure {
    Box::new(GoogleError::new(400, "INVALID_ARGUMENT", message))
}

fn not_found() -> Failure {
    Box::new(GoogleError::new(
        404,
        "NOT_FOUND",
        "Requested entity was not found.",
    ))
}

/// The answer to a request the fake doesn't know, which says how to give it one.
fn unsupported(method: &Method, path: &str) -> Failure {
    Box::new(GoogleError::new(
        404,
        "NOT_FOUND",
        format!(
            "The fake has no answer for {method} v4/spreadsheets/{}; give it one with `with_response`",
            path.split('/').map(decode).collect::<Vec<_>>().join("/")
        ),
    ))
}

impl Engine {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn new_sheet_id(&mut self) -> i64 {
        self.next_sheet_id += 1;
        // Google gives new sheets large IDs at random; these are large and in order.
        1_000_000_000 + self.next_sheet_id * 7_919
    }

    pub(crate) fn book_mut(&mut self, id: &str) -> Option<&mut Book> {
        self.books.iter_mut().find(|book| book.id == id)
    }

    /// A spreadsheet the test set up, made when it doesn't exist yet.
    pub(crate) fn ensure_book(&mut self, id: &str, title: Option<&str>) -> &mut Book {
        let modified = self.tick();
        if let Some(index) = self.books.iter().position(|book| book.id == id) {
            let book = &mut self.books[index];
            if let Some(title) = title {
                title.clone_into(&mut book.title);
            }
            return book;
        }
        self.books.push(Book {
            id: id.to_owned(),
            title: title.unwrap_or(id).to_owned(),
            locale: "en_US".to_owned(),
            time_zone: "Etc/GMT".to_owned(),
            sheets: Vec::new(),
            modified,
        });
        self.books.last_mut().expect("just pushed")
    }

    /// A sheet the test set up, with these values, replacing what it held.
    pub(crate) fn put_sheet(&mut self, book: &str, title: &str, values: Vec<Vec<Value>>) {
        let id = if self
            .books
            .iter()
            .any(|existing| existing.id == book && !existing.sheets.is_empty())
        {
            self.new_sheet_id()
        } else {
            0
        };
        let book = self.ensure_book(book, None);
        let index = match book.sheets.iter().position(|sheet| sheet.title == title) {
            Some(index) => index,
            None => {
                book.sheets.push(Sheet::new(id, title.to_owned()));
                book.sheets.len() - 1
            }
        };
        let sheet = &mut book.sheets[index];
        sheet.grid.clear();
        for (row, cells) in values.into_iter().enumerate() {
            for (column, value) in cells.into_iter().enumerate() {
                sheet.set(row, column, Cell::Value(value));
            }
        }
    }

    /// Every spreadsheet has at least one sheet, as in Google Sheets.
    pub(crate) fn settle(&mut self) {
        for book in &mut self.books {
            if book.sheets.is_empty() {
                book.sheets.push(Sheet::new(0, "Sheet1".to_owned()));
            }
        }
    }

    /// Answer a Sheets request, by its method, its path after `v4/spreadsheets`, its query and
    /// its body.
    pub(crate) fn sheets(
        &mut self,
        method: &Method,
        path: &str,
        query: &[(String, String)],
        body: &Value,
    ) -> Result<Value, Failure> {
        let param = |name: &str| {
            query
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let params = |name: &str| -> Vec<String> {
            query
                .iter()
                .filter(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
                .collect()
        };

        let path = path.trim_start_matches('/');
        if path.is_empty() {
            return match *method {
                Method::POST => self.create(body),
                _ => Err(unsupported(method, path)),
            };
        }

        let (id, rest) = path.split_once('/').unwrap_or((path, ""));
        let (id, action) = id.split_once(':').unwrap_or((id, ""));
        let book = self
            .books
            .iter()
            .position(|book| book.id == id)
            .ok_or_else(not_found)?;

        match (method.as_str(), rest, action) {
            ("GET", "", "") => {
                let ranges = params("ranges");
                let only = if ranges.is_empty() {
                    None
                } else {
                    let mut titles = Vec::new();
                    for range in &ranges {
                        let target = self.target(book, range)?;
                        titles.push(self.books[book].sheets[target.sheet].title.clone());
                    }
                    Some(titles)
                };
                Ok(self.books[book].resource(only.as_deref()))
            }
            ("POST", "", "batchUpdate") => self.batch_update(book, body),
            ("GET", "values:batchGet", "") => {
                let mut ranges = Vec::new();
                for range in params("ranges") {
                    ranges.push(self.read(
                        book,
                        &range,
                        param("majorDimension"),
                        param("valueRenderOption"),
                    )?);
                }
                Ok(json!({ "spreadsheetId": id, "valueRanges": ranges }))
            }
            ("POST", "values:batchUpdate", "") => {
                let input = body["valueInputOption"].as_str();
                let input = required_input(input)?;
                let data = body["data"].as_array().cloned().unwrap_or_default();
                let mut responses = Vec::new();
                let (mut rows, mut columns, mut cells) = (0, 0, 0);
                let mut sheets = Vec::new();
                for (index, entry) in data.iter().enumerate() {
                    let range = entry["range"].as_str().ok_or_else(|| {
                        invalid(format!("Invalid data[{index}]: No range specified."))
                    })?;
                    let values = entry["values"].as_array().cloned().unwrap_or_default();
                    let response =
                        self.write(book, range, values, entry["majorDimension"].as_str(), input)?;
                    rows += response["updatedRows"].as_u64().unwrap_or(0);
                    columns += response["updatedColumns"].as_u64().unwrap_or(0);
                    cells += response["updatedCells"].as_u64().unwrap_or(0);
                    let sheet = self.target(book, range)?.sheet;
                    if !sheets.contains(&sheet) {
                        sheets.push(sheet);
                    }
                    responses.push(response);
                }
                Ok(json!({
                    "spreadsheetId": id,
                    "totalUpdatedRows": rows,
                    "totalUpdatedColumns": columns,
                    "totalUpdatedCells": cells,
                    "totalUpdatedSheets": sheets.len(),
                    "responses": responses,
                }))
            }
            ("POST", "values:batchClear", "") => {
                let mut cleared = Vec::new();
                for range in body["ranges"].as_array().cloned().unwrap_or_default() {
                    let range = range.as_str().unwrap_or_default().to_owned();
                    cleared.push(self.clear(book, &range)?);
                }
                Ok(json!({ "spreadsheetId": id, "clearedRanges": cleared }))
            }
            (verb, rest, "") if rest.starts_with("values/") => {
                let encoded = &rest["values/".len()..];
                let (range, action) = encoded.split_once(':').unwrap_or((encoded, ""));
                let range = decode(range);
                match (verb, action) {
                    ("GET", "") => self.read(
                        book,
                        &range,
                        param("majorDimension"),
                        param("valueRenderOption"),
                    ),
                    ("PUT", "") => {
                        let input = required_input(param("valueInputOption"))?;
                        check_body_range(body, &range)?;
                        let values = body["values"].as_array().cloned().unwrap_or_default();
                        let mut response = self.write(
                            book,
                            &range,
                            values,
                            body["majorDimension"].as_str(),
                            input,
                        )?;
                        if param("includeValuesInResponse") == Some("true") {
                            let updated = response["updatedRange"]
                                .as_str()
                                .unwrap_or_default()
                                .to_owned();
                            response["updatedData"] = self.read(
                                book,
                                &updated,
                                None,
                                param("responseValueRenderOption"),
                            )?;
                        }
                        Ok(response)
                    }
                    ("POST", "append") => {
                        let input = required_input(param("valueInputOption"))?;
                        check_body_range(body, &range)?;
                        let values = body["values"].as_array().cloned().unwrap_or_default();
                        let insert = param("insertDataOption").unwrap_or("OVERWRITE");
                        self.append(
                            book,
                            &range,
                            values,
                            body["majorDimension"].as_str(),
                            input,
                            insert,
                        )
                    }
                    ("POST", "clear") => {
                        let cleared = self.clear(book, &range)?;
                        Ok(json!({ "spreadsheetId": id, "clearedRange": cleared }))
                    }
                    _ => Err(unsupported(method, path)),
                }
            }
            _ => Err(unsupported(method, path)),
        }
    }

    fn create(&mut self, body: &Value) -> Result<Value, Failure> {
        self.next_book += 1;
        let id = format!("fake-spreadsheet-{:04}-{}", self.next_book, "x".repeat(20));
        let title = body["properties"]["title"]
            .as_str()
            .unwrap_or("Untitled spreadsheet")
            .to_owned();
        let modified = self.tick();

        let mut book = Book {
            id: id.clone(),
            title: title.clone(),
            locale: body["properties"]["locale"]
                .as_str()
                .unwrap_or("en_US")
                .to_owned(),
            time_zone: body["properties"]["timeZone"]
                .as_str()
                .unwrap_or("Etc/GMT")
                .to_owned(),
            sheets: Vec::new(),
            modified,
        };
        for (index, sheet) in body["sheets"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let title = sheet["properties"]["title"]
                .as_str()
                .map_or_else(|| format!("Sheet{}", index + 1), str::to_owned);
            if book.sheets.iter().any(|existing| existing.title == title) {
                return Err(invalid(format!(
                    "Invalid requests[0].addSheet: A sheet with the name \"{title}\" already exists. Please enter another name."
                )));
            }
            let id = if index == 0 { 0 } else { self.new_sheet_id() };
            book.sheets.push(Sheet::new(id, title));
        }
        if book.sheets.is_empty() {
            book.sheets.push(Sheet::new(0, "Sheet1".to_owned()));
        }

        let resource = book.resource(None);
        self.books.push(book);
        self.changes.push(Change::SpreadsheetCreated { title });
        Ok(resource)
    }

    fn batch_update(&mut self, book: usize, body: &Value) -> Result<Value, Failure> {
        let requests = body["requests"].as_array().cloned().unwrap_or_default();
        // All or nothing: the requests change a copy, which replaces the spreadsheet at the end.
        let mut copy = self.books[book].clone();
        let mut replies = Vec::new();
        let mut changes = Vec::new();

        for (index, request) in requests.iter().enumerate() {
            let Some((kind, request)) = request.as_object().and_then(|object| object.iter().next())
            else {
                return Err(invalid(format!(
                    "Invalid requests[{index}]: No request set."
                )));
            };
            let reply = match kind.as_str() {
                "addSheet" => {
                    let properties = &request["properties"];
                    let title = properties["title"]
                        .as_str()
                        .map_or_else(|| format!("Sheet{}", copy.sheets.len() + 1), str::to_owned);
                    if copy.sheets.iter().any(|sheet| sheet.title == title) {
                        return Err(invalid(format!(
                            "Invalid requests[{index}].addSheet: A sheet with the name \"{title}\" already exists. Please enter another name."
                        )));
                    }
                    let id = match properties["sheetId"].as_i64() {
                        Some(id) if copy.sheets.iter().any(|sheet| sheet.id == id) => {
                            return Err(invalid(format!(
                                "Invalid requests[{index}].addSheet: Sheet with id {id} already exists."
                            )));
                        }
                        Some(id) => id,
                        None => self.new_sheet_id(),
                    };
                    let mut sheet = Sheet::new(id, title.clone());
                    if let Some(rows) = properties["gridProperties"]["rowCount"].as_u64() {
                        sheet.rows = usize::try_from(rows).unwrap_or(DEFAULT_ROWS);
                    }
                    if let Some(columns) = properties["gridProperties"]["columnCount"].as_u64() {
                        sheet.columns = usize::try_from(columns).unwrap_or(DEFAULT_COLUMNS);
                    }
                    let at = properties["index"]
                        .as_u64()
                        .and_then(|index| usize::try_from(index).ok())
                        .map_or(copy.sheets.len(), |index| index.min(copy.sheets.len()));
                    copy.sheets.insert(at, sheet);
                    changes.push(Change::SheetAdded { title });
                    json!({ "addSheet": { "properties": copy.sheets[at].properties(at) } })
                }
                "deleteSheet" => {
                    let id = request["sheetId"].as_i64().unwrap_or(-1);
                    let position = copy
                        .sheets
                        .iter()
                        .position(|sheet| sheet.id == id)
                        .ok_or_else(|| {
                            invalid(format!(
                                "Invalid requests[{index}].deleteSheet: No grid with id: {id}"
                            ))
                        })?;
                    if copy.sheets.len() == 1 {
                        return Err(invalid(format!(
                            "Invalid requests[{index}].deleteSheet: You can't remove all the sheets in a document."
                        )));
                    }
                    let removed = copy.sheets.remove(position);
                    changes.push(Change::SheetDeleted {
                        title: removed.title,
                    });
                    json!({})
                }
                "updateSheetProperties" => {
                    let properties = &request["properties"];
                    let fields = request["fields"].as_str().unwrap_or_default();
                    if fields.is_empty() {
                        return Err(invalid(format!(
                            "Invalid requests[{index}].updateSheetProperties: You must specify which fields to update."
                        )));
                    }
                    let id = properties["sheetId"].as_i64().unwrap_or(0);
                    let titles: Vec<String> = copy
                        .sheets
                        .iter()
                        .map(|sheet| sheet.title.clone())
                        .collect();
                    let sheet = copy
                        .sheets
                        .iter_mut()
                        .find(|sheet| sheet.id == id)
                        .ok_or_else(|| {
                            invalid(format!("Invalid requests[{index}].updateSheetProperties: No grid with id: {id}"))
                        })?;
                    let all = fields == "*";
                    for field in fields.split(',').map(str::trim) {
                        match field {
                            "title" | "*" => {
                                if let Some(title) = properties["title"].as_str() {
                                    if title != sheet.title
                                        && titles.iter().any(|existing| existing == title)
                                    {
                                        return Err(invalid(format!(
                                            "Invalid requests[{index}].updateSheetProperties: A sheet with the name \"{title}\" already exists. Please enter another name."
                                        )));
                                    }
                                    changes.push(Change::SheetRenamed {
                                        from: sheet.title.clone(),
                                        to: title.to_owned(),
                                    });
                                    title.clone_into(&mut sheet.title);
                                }
                                if !all {
                                    continue;
                                }
                                sheet.hidden =
                                    properties["hidden"].as_bool().unwrap_or(sheet.hidden);
                            }
                            "hidden" => {
                                sheet.hidden = properties["hidden"].as_bool().unwrap_or(false);
                            }
                            "gridProperties.frozenRowCount" => {
                                sheet.frozen_rows = properties["gridProperties"]["frozenRowCount"]
                                    .as_u64()
                                    .unwrap_or(0);
                            }
                            "gridProperties.rowCount" => {
                                if let Some(rows) =
                                    properties["gridProperties"]["rowCount"].as_u64()
                                {
                                    sheet.rows = usize::try_from(rows).unwrap_or(sheet.rows);
                                }
                            }
                            "gridProperties.columnCount" => {
                                if let Some(columns) =
                                    properties["gridProperties"]["columnCount"].as_u64()
                                {
                                    sheet.columns =
                                        usize::try_from(columns).unwrap_or(sheet.columns);
                                }
                            }
                            // Other fields, such as the tab's color, aren't kept by the fake.
                            _ => {}
                        }
                    }
                    json!({})
                }
                "updateSpreadsheetProperties" => {
                    let properties = &request["properties"];
                    if let Some(title) = properties["title"].as_str() {
                        title.clone_into(&mut copy.title);
                    }
                    if let Some(locale) = properties["locale"].as_str() {
                        locale.clone_into(&mut copy.locale);
                    }
                    if let Some(time_zone) = properties["timeZone"].as_str() {
                        time_zone.clone_into(&mut copy.time_zone);
                    }
                    json!({})
                }
                "duplicateSheet" => {
                    let source = request["sourceSheetId"].as_i64().unwrap_or(-1);
                    let original = copy
                        .sheets
                        .iter()
                        .find(|sheet| sheet.id == source)
                        .cloned()
                        .ok_or_else(|| {
                            invalid(format!("Invalid requests[{index}].duplicateSheet: No grid with id: {source}"))
                        })?;
                    let title = request["newSheetName"]
                        .as_str()
                        .map_or_else(|| format!("Copy of {}", original.title), str::to_owned);
                    if copy.sheets.iter().any(|sheet| sheet.title == title) {
                        return Err(invalid(format!(
                            "Invalid requests[{index}].duplicateSheet: A sheet with the name \"{title}\" already exists. Please enter another name."
                        )));
                    }
                    let mut sheet = original;
                    sheet.id = self.new_sheet_id();
                    sheet.title.clone_from(&title);
                    let at = request["insertSheetIndex"]
                        .as_u64()
                        .and_then(|index| usize::try_from(index).ok())
                        .map_or(copy.sheets.len(), |index| index.min(copy.sheets.len()));
                    copy.sheets.insert(at, sheet);
                    changes.push(Change::SheetAdded { title });
                    json!({ "duplicateSheet": { "properties": copy.sheets[at].properties(at) } })
                }
                other => {
                    return Err(invalid(format!(
                        "Invalid requests[{index}]: the fake doesn't apply `{other}` requests; give the call an answer with `with_response`"
                    )));
                }
            };
            replies.push(reply);
        }

        copy.modified = self.tick();
        let id = copy.id.clone();
        self.books[book] = copy;
        self.changes.extend(changes);
        Ok(json!({ "spreadsheetId": id, "replies": replies }))
    }

    /// Resolve a range against a spreadsheet, as Google does: a range without a sheet is on the
    /// first sheet, and a title on its own is the whole sheet.
    fn target(&self, book: usize, range: &str) -> Result<Target, Failure> {
        let unable = || invalid(format!("Unable to parse range: {range}"));
        let parsed = a1::parse(range).map_err(|_| unable())?;
        let sheets = &self.books[book].sheets;
        let sheet = match &parsed.sheet {
            Some(title) => sheets
                .iter()
                .position(|sheet| &sheet.title == title)
                .ok_or_else(unable)?,
            None => 0,
        };
        let cells = parsed.cells.unwrap_or(Cells {
            top: None,
            left: None,
            bottom: None,
            right: None,
        });

        let target = Target {
            sheet,
            top: cells.top.unwrap_or(0),
            left: cells.left.unwrap_or(0),
            bottom: cells.bottom,
            right: cells.right,
        };
        let grid = &sheets[sheet];
        if target.top >= grid.rows || target.left >= grid.columns {
            return Err(invalid(format!(
                "Range ({}) exceeds grid limits. Max rows: {}, max columns: {}",
                a1::display(
                    &grid.title,
                    target.top,
                    target.left,
                    target.top,
                    target.left
                ),
                grid.rows,
                grid.columns
            )));
        }
        Ok(target)
    }

    /// The bottom and right of a target, cut to the sheet's size.
    fn bounds(&self, book: usize, target: &Target) -> (usize, usize) {
        let sheet = &self.books[book].sheets[target.sheet];
        (
            target.bottom.unwrap_or(sheet.rows - 1).min(sheet.rows - 1),
            target
                .right
                .unwrap_or(sheet.columns - 1)
                .min(sheet.columns - 1),
        )
    }

    fn read(
        &self,
        book: usize,
        range: &str,
        dimension: Option<&str>,
        render: Option<&str>,
    ) -> Result<Value, Failure> {
        let target = self.target(book, range)?;
        let (bottom, right) = self.bounds(book, &target);
        let sheet = &self.books[book].sheets[target.sheet];
        let render = render.unwrap_or("FORMATTED_VALUE");
        let columns = dimension == Some("COLUMNS");

        let cell = |row: usize, column: usize| {
            sheet
                .cell(row, column)
                .filter(|cell| !cell.is_empty())
                .map_or(Value::Null, |cell| cell.render(render))
        };
        let lines: Vec<Vec<Value>> = if columns {
            (target.left..=right)
                .map(|column| (target.top..=bottom).map(|row| cell(row, column)).collect())
                .collect()
        } else {
            (target.top..=bottom)
                .map(|row| {
                    (target.left..=right)
                        .map(|column| cell(row, column))
                        .collect()
                })
                .collect()
        };
        let mut lines: Vec<Vec<Value>> = lines
            .into_iter()
            .map(|mut line| {
                while line.last().is_some_and(Value::is_null) {
                    line.pop();
                }
                line.into_iter()
                    .map(|cell| {
                        if cell.is_null() {
                            Value::String(String::new())
                        } else {
                            cell
                        }
                    })
                    .collect()
            })
            .collect();
        while lines.last().is_some_and(Vec::is_empty) {
            lines.pop();
        }

        let mut answer = json!({
            "range": a1::display(&sheet.title, target.top, target.left, bottom, right),
            "majorDimension": if columns { "COLUMNS" } else { "ROWS" },
        });
        if !lines.is_empty() {
            answer["values"] = json!(lines);
        }
        Ok(answer)
    }

    fn write(
        &mut self,
        book: usize,
        range: &str,
        values: Vec<Value>,
        dimension: Option<&str>,
        input: &str,
    ) -> Result<Value, Failure> {
        let target = self.target(book, range)?;
        let rows = lines(values, dimension, range)?;
        let height = rows.len();
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        let title = self.books[book].sheets[target.sheet].title.clone();

        // A single cell is where the values start; a larger range bounds them.
        let single = target.bottom == Some(target.top) && target.right == Some(target.left);
        let (bottom, right) = if single {
            (None, None)
        } else {
            (target.bottom, target.right)
        };
        if let Some(bottom) = bottom
            && height > 0
            && target.top + height - 1 > bottom
        {
            return Err(invalid(format!(
                "Requested writing within range [{range}], but tried writing to row [{}]",
                bottom + 2
            )));
        }
        if let Some(right) = right
            && width > 0
            && target.left + width - 1 > right
        {
            return Err(invalid(format!(
                "Requested writing within range [{range}], but tried writing to column [{}]",
                column_letters(right + 1)
            )));
        }

        let mut updated_rows = 0;
        let mut updated_columns = vec![false; width];
        let mut updated_cells = 0;
        let sheet = &mut self.books[book].sheets[target.sheet];
        for (row_offset, row) in rows.iter().enumerate() {
            let mut wrote = false;
            for (column_offset, value) in row.iter().enumerate() {
                if value.is_null() {
                    continue;
                }
                let cell = if input == "USER_ENTERED" {
                    user_entered(value.clone())
                } else {
                    Cell::Value(value.clone())
                };
                sheet.set(target.top + row_offset, target.left + column_offset, cell);
                updated_cells += 1;
                updated_columns[column_offset] = true;
                wrote = true;
            }
            if wrote {
                updated_rows += 1;
            }
        }
        self.books[book].modified = self.tick();

        let updated_range = if height == 0 || width == 0 {
            a1::display(&title, target.top, target.left, target.top, target.left)
        } else {
            a1::display(
                &title,
                target.top,
                target.left,
                target.top + height - 1,
                target.left + width - 1,
            )
        };
        self.changes.push(Change::Updated {
            range: range.to_owned(),
            values: rows.iter().map(|row| json!(row)).collect(),
        });

        let mut answer = json!({
            "spreadsheetId": self.books[book].id,
            "updatedRange": updated_range,
        });
        if updated_cells > 0 {
            answer["updatedRows"] = json!(updated_rows);
            answer["updatedColumns"] =
                json!(updated_columns.iter().filter(|wrote| **wrote).count());
            answer["updatedCells"] = json!(updated_cells);
        }
        Ok(answer)
    }

    fn append(
        &mut self,
        book: usize,
        range: &str,
        values: Vec<Value>,
        dimension: Option<&str>,
        input: &str,
        insert: &str,
    ) -> Result<Value, Failure> {
        if !matches!(insert, "OVERWRITE" | "INSERT_ROWS") {
            return Err(invalid(format!(
                "Invalid value at 'insert_data_option' ({insert})"
            )));
        }
        let target = self.target(book, range)?;
        let (bottom, right) = self.bounds(book, &target);
        let rows = lines(values, dimension, range)?;
        let height = rows.len();
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        let sheet = &self.books[book].sheets[target.sheet];
        let title = sheet.title.clone();

        // The table: the rows of the range with data, from the first to the last.
        let data_rows: Vec<usize> = (target.top..=bottom)
            .filter(|row| sheet.has_data(*row, target.left, right))
            .collect();
        let table = match (data_rows.first(), data_rows.last()) {
            (Some(first), Some(last)) => {
                let columns_with_data: Vec<usize> = (target.left..=right)
                    .filter(|column| {
                        (*first..=*last).any(|row| {
                            sheet
                                .cell(row, *column)
                                .is_some_and(|cell| !cell.is_empty())
                        })
                    })
                    .collect();
                let left = columns_with_data.first().copied().unwrap_or(target.left);
                let table_right = columns_with_data.last().copied().unwrap_or(target.left);
                Some((*first, left, *last, table_right))
            }
            _ => None,
        };
        let (start_row, start_column) = match table {
            Some((_, left, last, _)) => (last + 1, left),
            None => (target.top, target.left),
        };

        let sheet = &mut self.books[book].sheets[target.sheet];
        if insert == "INSERT_ROWS" && height > 0 {
            let at = start_row.min(sheet.grid.len());
            for _ in 0..height {
                sheet.grid.insert(at, Vec::new());
            }
            sheet.rows += height;
        }

        let mut updated_cells = 0;
        let mut updated_rows = 0;
        let mut updated_columns = vec![false; width];
        for (row_offset, row) in rows.iter().enumerate() {
            let mut wrote = false;
            for (column_offset, value) in row.iter().enumerate() {
                if value.is_null() {
                    continue;
                }
                let cell = if input == "USER_ENTERED" {
                    user_entered(value.clone())
                } else {
                    Cell::Value(value.clone())
                };
                sheet.set(start_row + row_offset, start_column + column_offset, cell);
                updated_cells += 1;
                updated_columns[column_offset] = true;
                wrote = true;
            }
            if wrote {
                updated_rows += 1;
            }
        }
        self.books[book].modified = self.tick();

        let updated_range = a1::display(
            &title,
            start_row,
            start_column,
            start_row + height.max(1) - 1,
            start_column + width.max(1) - 1,
        );
        self.changes.push(Change::Appended {
            range: range.to_owned(),
            values: rows.iter().map(|row| json!(row)).collect(),
        });

        let mut updates = json!({
            "spreadsheetId": self.books[book].id,
            "updatedRange": updated_range,
        });
        if updated_cells > 0 {
            updates["updatedRows"] = json!(updated_rows);
            updates["updatedColumns"] =
                json!(updated_columns.iter().filter(|wrote| **wrote).count());
            updates["updatedCells"] = json!(updated_cells);
        }
        let mut answer = json!({ "spreadsheetId": self.books[book].id, "updates": updates });
        if let Some((top, left, last, table_right)) = table {
            answer["tableRange"] = json!(a1::display(&title, top, left, last, table_right));
        }
        Ok(answer)
    }

    fn clear(&mut self, book: usize, range: &str) -> Result<String, Failure> {
        let target = self.target(book, range)?;
        let (bottom, right) = self.bounds(book, &target);
        let sheet = &mut self.books[book].sheets[target.sheet];
        for row in target.top..=bottom.min(sheet.grid.len().saturating_sub(1)) {
            if let Some(line) = sheet.grid.get_mut(row) {
                for column in target.left..=right {
                    if let Some(cell) = line.get_mut(column) {
                        *cell = Cell::Value(Value::Null);
                    }
                }
            }
        }
        let cleared = a1::display(&sheet.title, target.top, target.left, bottom, right);
        self.books[book].modified = self.tick();
        self.changes.push(Change::Cleared {
            range: range.to_owned(),
        });
        Ok(cleared)
    }

    /// Answer Drive's `files.list`, for the queries about spreadsheets this crate sends: terms
    /// on `mimeType`, `name` and `trashed`, joined by `and`.
    pub(crate) fn list_files(&self, query: &[(String, String)]) -> Result<Value, Failure> {
        let param = |name: &str| {
            query
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let invalid_query = || {
            let mut error = GoogleError::new(400, "", "Invalid Value");
            error.errors = vec![crate::error::ErrorItem {
                domain: "global".to_owned(),
                reason: "invalid".to_owned(),
                message: "Invalid Value".to_owned(),
                location: Some("q".to_owned()),
                location_type: Some("parameter".to_owned()),
            }];
            error.reason = Some("invalid".to_owned());
            Box::new(error)
        };

        let terms = match param("q") {
            Some(query) => parse_query(query).ok_or_else(invalid_query)?,
            None => Vec::new(),
        };
        let mut books: Vec<&Book> = self
            .books
            .iter()
            .filter(|book| {
                terms.iter().all(|(field, operator, value)| {
                    let actual = match field.as_str() {
                        "mimeType" => Value::String(SPREADSHEET_MIME_TYPE.to_owned()),
                        "name" => Value::String(book.title.clone()),
                        "trashed" => Value::Bool(false),
                        _ => return false,
                    };
                    match operator.as_str() {
                        "=" => &actual == value,
                        "!=" => &actual != value,
                        "contains" => actual
                            .as_str()
                            .zip(value.as_str())
                            .is_some_and(|(actual, part)| actual.contains(part)),
                        _ => false,
                    }
                })
            })
            .collect();

        match param("orderBy") {
            Some("modifiedTime desc") => books.sort_by_key(|book| std::cmp::Reverse(book.modified)),
            Some("modifiedTime") => books.sort_by_key(|book| book.modified),
            Some("name") => books.sort_by(|a, b| a.title.cmp(&b.title)),
            _ => {}
        }

        let size: usize = param("pageSize")
            .and_then(|size| size.parse().ok())
            .unwrap_or(100)
            .clamp(1, 1000);
        let start: usize = param("pageToken")
            .and_then(|token| token.strip_prefix("fake-page-"))
            .and_then(|offset| offset.parse().ok())
            .unwrap_or(0);

        let files: Vec<Value> = books
            .iter()
            .skip(start)
            .take(size)
            .map(|book| {
                json!({
                    "id": book.id,
                    "name": book.title,
                    "mimeType": SPREADSHEET_MIME_TYPE,
                    "modifiedTime": modified_time(book.modified),
                })
            })
            .collect();
        let mut answer = json!({ "kind": "drive#fileList", "files": files });
        if start + size < books.len() {
            answer["nextPageToken"] = json!(format!("fake-page-{}", start + size));
        }
        Ok(answer)
    }
}

/// When a fake spreadsheet last changed, from its tick.
fn modified_time(tick: u64) -> String {
    let seconds = 1_767_225_600 + i64::try_from(tick).unwrap_or(0);
    laravel::time::Timestamp::from_second(seconds)
        .map(|time| time.strftime("%Y-%m-%dT%H:%M:%S.000Z").to_string())
        .unwrap_or_default()
}

/// The terms of a Drive query: `field operator value`, joined by `and`.
fn parse_query(query: &str) -> Option<Vec<(String, String, Value)>> {
    let mut terms = Vec::new();
    let mut rest = query.trim();
    while !rest.is_empty() {
        let (field, after) = rest.split_once(char::is_whitespace)?;
        let after = after.trim_start();
        let (operator, after) = after.split_once(char::is_whitespace)?;
        let after = after.trim_start();
        let (value, after) = if let Some(quoted) = after.strip_prefix('\'') {
            let mut value = String::new();
            let mut characters = quoted.char_indices();
            let mut end = None;
            while let Some((index, character)) = characters.next() {
                match character {
                    '\\' => value.push(characters.next()?.1),
                    '\'' => {
                        end = Some(index);
                        break;
                    }
                    _ => value.push(character),
                }
            }
            (Value::String(value), &quoted[end? + 1..])
        } else {
            let (word, after) = after.split_once(char::is_whitespace).unwrap_or((after, ""));
            let value = match word {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                _ => return None,
            };
            (value, after)
        };
        terms.push((field.to_owned(), operator.to_owned(), value));

        let after = after.trim_start();
        rest = match after.strip_prefix("and") {
            Some(next) if next.starts_with(char::is_whitespace) => next.trim_start(),
            Some(_) => return None,
            None if after.is_empty() => "",
            None => return None,
        };
    }
    Some(terms)
}

/// The rows of a write, from rows or columns.
fn lines(
    values: Vec<Value>,
    dimension: Option<&str>,
    range: &str,
) -> Result<Vec<Vec<Value>>, Failure> {
    let mut lines = Vec::with_capacity(values.len());
    for (index, line) in values.into_iter().enumerate() {
        let Value::Array(cells) = line else {
            return Err(invalid(format!(
                "Invalid values[{index}]: not a list of cells ({range})"
            )));
        };
        for (column, cell) in cells.iter().enumerate() {
            if cell.is_array() || cell.is_object() {
                return Err(invalid(format!(
                    "Invalid values[{index}][{column}]: {}",
                    if cell.is_array() {
                        "list_value"
                    } else {
                        "struct_value"
                    }
                )));
            }
        }
        lines.push(cells);
    }
    if dimension != Some("COLUMNS") {
        return Ok(lines);
    }

    let height = lines.iter().map(Vec::len).max().unwrap_or(0);
    Ok((0..height)
        .map(|row| {
            lines
                .iter()
                .map(|column| column.get(row).cloned().unwrap_or(Value::Null))
                .collect()
        })
        .collect())
}

fn required_input(input: Option<&str>) -> Result<&str, Failure> {
    match input {
        Some(input @ ("RAW" | "USER_ENTERED")) => Ok(input),
        Some("INPUT_VALUE_OPTION_UNSPECIFIED") | None => {
            Err(invalid("'valueInputOption' is required but not specified"))
        }
        Some(other) => Err(invalid(format!(
            "Invalid value at 'value_input_option' ({other})"
        ))),
    }
}

/// The range in a write's body must be the request's, as Google requires.
fn check_body_range(body: &Value, range: &str) -> Result<(), Failure> {
    match body["range"].as_str() {
        Some(given) if given != range => Err(invalid(format!(
            "Requested writing within range [{range}], but the request's body names the range [{given}]"
        ))),
        _ => Ok(()),
    }
}

/// A percent-encoded segment, decoded.
pub(crate) fn decode(segment: &str) -> String {
    percent_encoding::percent_decode_str(segment)
        .decode_utf8_lossy()
        .into_owned()
}

/// Google's error body: the Sheets API's, with a status name, or Drive's, with a list of
/// errors.
pub(crate) fn error_body(error: &GoogleError) -> Value {
    let mut body = Map::new();
    body.insert("code".to_owned(), json!(error.code));
    body.insert("message".to_owned(), json!(error.message));
    if let Some(status) = &error.status {
        body.insert("status".to_owned(), json!(status));
    }
    if !error.errors.is_empty() {
        body.insert("errors".to_owned(), json!(error.errors));
    }
    if !error.details.is_empty() {
        body.insert("details".to_owned(), json!(error.details));
    } else if let Some(reason) = error.reason.as_deref().filter(|_| error.errors.is_empty()) {
        body.insert(
            "details".to_owned(),
            json!([{
                "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                "reason": reason,
                "domain": "googleapis.com",
            }]),
        );
    }
    json!({ "error": body })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> Engine {
        let mut engine = Engine::default();
        engine.put_sheet(
            "book",
            "Sheet 1",
            vec![
                vec![json!("id"), json!("name"), json!("mail")],
                vec![json!("1"), json!("name1"), json!("mail1")],
                vec![json!("2"), json!("name2"), json!("mail2")],
            ],
        );
        engine.settle();
        engine
    }

    /// The path of a range's values, encoded as the client encodes it.
    fn values(range: &str, action: &str) -> String {
        format!("book/values/{}{action}", crate::spreadsheet::segment(range))
    }

    fn get(engine: &mut Engine, range: &str, query: &[(&str, &str)]) -> Value {
        let query: Vec<(String, String)> = query
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        engine
            .sheets(&Method::GET, &values(range, ""), &query, &Value::Null)
            .unwrap()
    }

    #[test]
    fn reading_gives_the_rows_google_gives() {
        let mut engine = engine();

        let whole = get(&mut engine, "'Sheet 1'", &[]);
        assert_eq!(whole["range"], "'Sheet 1'!A1:Z1000");
        assert_eq!(whole["values"].as_array().unwrap().len(), 3);

        let part = get(
            &mut engine,
            "'Sheet 1'!A1:B2",
            &[("majorDimension", "COLUMNS")],
        );
        assert_eq!(part["values"], json!([["id", "1"], ["name", "name1"]]));
        assert_eq!(part["majorDimension"], "COLUMNS");

        // An empty range has no values.
        let empty = get(&mut engine, "'Sheet 1'!E5:F6", &[]);
        assert!(empty.get("values").is_none());
    }

    #[test]
    fn writes_check_the_range_and_parse_typed_values() {
        let mut engine = engine();
        let query = vec![("valueInputOption".to_owned(), "USER_ENTERED".to_owned())];
        let answer = engine
            .sheets(
                &Method::PUT,
                &values("'Sheet 1'!A4", ""),
                &query,
                &json!({ "values": [["3", "TRUE", "=A1"]] }),
            )
            .unwrap();
        assert_eq!(answer["updatedRange"], "'Sheet 1'!A4:C4");
        assert_eq!(answer["updatedCells"], 3);

        let row = get(
            &mut engine,
            "'Sheet 1'!A4:C4",
            &[("valueRenderOption", "UNFORMATTED_VALUE")],
        );
        assert_eq!(row["values"], json!([[3, true, "=A1"]]));
        let formatted = get(&mut engine, "'Sheet 1'!A4:B4", &[]);
        assert_eq!(formatted["values"], json!([["3", "TRUE"]]));

        let too_big = engine.sheets(
            &Method::PUT,
            &values("'Sheet 1'!A1:B1", ""),
            &query,
            &json!({ "values": [["a", "b", "c"]] }),
        );
        assert!(
            too_big
                .unwrap_err()
                .message
                .contains("tried writing to column [C]")
        );

        let missing_option = engine.sheets(
            &Method::PUT,
            &values("'Sheet 1'!A1", ""),
            &[],
            &json!({ "values": [["a"]] }),
        );
        assert!(
            missing_option
                .unwrap_err()
                .message
                .contains("valueInputOption")
        );
    }

    #[test]
    fn appending_finds_the_table_and_writes_after_it() {
        let mut engine = engine();
        let query = vec![
            ("valueInputOption".to_owned(), "RAW".to_owned()),
            ("insertDataOption".to_owned(), "INSERT_ROWS".to_owned()),
        ];
        let answer = engine
            .sheets(
                &Method::POST,
                &values("'Sheet 1'", ":append"),
                &query,
                &json!({ "values": [["3", "name3", "mail3"]] }),
            )
            .unwrap();

        assert_eq!(answer["tableRange"], "'Sheet 1'!A1:C3");
        assert_eq!(answer["updates"]["updatedRange"], "'Sheet 1'!A4:C4");
        assert_eq!(engine.books[0].sheets[0].values().len(), 4);
        assert_eq!(engine.books[0].sheets[0].rows, 1001);
    }

    #[test]
    fn a_batch_update_is_all_or_nothing() {
        let mut engine = engine();
        let failed = engine.sheets(
            &Method::POST,
            "book:batchUpdate",
            &[],
            &json!({ "requests": [
                { "addSheet": { "properties": { "title": "New" } } },
                { "addSheet": { "properties": { "title": "Sheet 1" } } },
            ] }),
        );
        assert!(failed.unwrap_err().message.contains("already exists"));
        assert_eq!(engine.books[0].sheets.len(), 1);

        let added = engine
            .sheets(
                &Method::POST,
                "book:batchUpdate",
                &[],
                &json!({ "requests": [{ "addSheet": { "properties": { "title": "New" } } }] }),
            )
            .unwrap();
        assert_eq!(
            added["replies"][0]["addSheet"]["properties"]["title"],
            "New"
        );
        assert_eq!(engine.books[0].sheets.len(), 2);
    }

    #[test]
    fn drive_queries_are_read_as_drive_reads_them() {
        assert_eq!(
            parse_query(
                "mimeType = 'application/vnd.google-apps.spreadsheet' and name = 'Bob\\'s' and trashed = false"
            ),
            Some(vec![
                (
                    "mimeType".to_owned(),
                    "=".to_owned(),
                    json!(SPREADSHEET_MIME_TYPE)
                ),
                ("name".to_owned(), "=".to_owned(), json!("Bob's")),
                ("trashed".to_owned(), "=".to_owned(), json!(false)),
            ])
        );
        assert_eq!(parse_query("name = 'open"), None);
        assert_eq!(parse_query("name = 'a' or name = 'b'"), None);

        let engine = engine();
        let files = engine
            .list_files(&[("q".to_owned(), "name = 'book'".to_owned())])
            .unwrap();
        assert_eq!(files["files"][0]["id"], "book");
        assert!(
            engine
                .list_files(&[("q".to_owned(), "nonsense".to_owned())])
                .is_err()
        );
    }

    #[test]
    fn typed_input_is_read_as_google_reads_it() {
        assert_eq!(user_entered(json!("42")), Cell::Value(json!(42)));
        assert_eq!(user_entered(json!("1.5")), Cell::Value(json!(1.5)));
        assert_eq!(user_entered(json!("true")), Cell::Value(json!(true)));
        assert_eq!(user_entered(json!("'42")), Cell::Value(json!("42")));
        assert_eq!(
            user_entered(json!("=SUM(A1:A2)")),
            Cell::Formula("=SUM(A1:A2)".to_owned())
        );
        assert_eq!(user_entered(json!("name")), Cell::Value(json!("name")));
        assert_eq!(formatted(&json!(3.0)), "3");
        assert_eq!(formatted(&json!(2.5)), "2.5");
    }
}
