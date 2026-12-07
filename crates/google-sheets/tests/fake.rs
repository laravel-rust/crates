//! The fake inside a booted application: the README's test as the README writes it, and the
//! fake's spreadsheets, failures, answers and assertions.

use laravel::http::Method;
use laravel::testing::prelude::*;
use laravel_google_sheets_api::{
    self as sheets, AccessToken, Error, InsertDataOption, MajorDimension, Row,
    SheetsServiceProvider, ValueInputOption, ValueRenderOption, a1,
};
use serde_json::{Value, json};

// The README's handler, as the README writes it, but private, since a test crate's public items
// would need documentation.

#[laravel::input]
struct NewMemberInput {
    name: String,
    mail: String,
}

async fn store_member(request: Request) -> laravel::Result<Response> {
    let member: NewMemberInput = request.parse()?;
    let sheet = laravel_google_sheets_api::spreadsheet("members-spreadsheet").sheet("Members");

    let count = sheet.all().await?.len();
    sheet
        .append([json!({ "id": count, "name": member.name, "mail": member.mail })])
        .await?;

    Ok((StatusCode::CREATED, Json(json!({ "id": count }))).into_response())
}

fn create() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(SheetsServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.post("/members", store_member);
            });
        })
        .create()
}

// The README's test, as the README writes it.

#[laravel::test(app = create)]
async fn a_new_member_is_appended_to_the_sheet(app: Application) {
    let google = laravel_google_sheets_api::fake().with_sheet(
        "members-spreadsheet",
        "Members",
        json!([["id", "name", "mail"], ["1", "name1", "mail1"]]),
    );

    app.post("/api/members")
        .json(json!({ "name": "name2", "mail": "mail2" }))
        .await
        .assert_created();

    google.assert_appended(|range, rows| {
        range == "'Members'" && rows == [json!([2, "name2", "mail2"])]
    });
    assert_eq!(google.values("members-spreadsheet", "Members").len(), 3);
}

// Reading.

fn members_fake() -> laravel_google_sheets_api::SheetsFake {
    sheets::fake().with_sheet(
        "book",
        "Sheet 1",
        json!([
            ["id", "name", "mail"],
            ["1", "name1", "mail1"],
            ["2", "name2"]
        ]),
    )
}

#[laravel::test(app = create)]
async fn reads_are_answered_as_google_answers_them(_app: Application) {
    let google = members_fake();
    let sheet = sheets::spreadsheet("book").sheet("Sheet 1");

    assert_eq!(sheet.all().await.unwrap().len(), 3);
    assert_eq!(
        sheet.first().await.unwrap(),
        [json!("id"), json!("name"), json!("mail")]
    );

    let rows: Vec<Row> = sheet.get().await.unwrap();
    assert_eq!(rows[1]["mail"], "");

    let corner = sheet.clone().range("A1:B2").value_range().await.unwrap();
    assert_eq!(corner.range, "'Sheet 1'!A1:B2");
    assert_eq!(
        corner.values,
        [
            vec![json!("id"), json!("name")],
            vec![json!("1"), json!("name1")]
        ]
    );

    let columns = sheet
        .clone()
        .range("A:B")
        .major_dimension(MajorDimension::Columns)
        .all()
        .await
        .unwrap();
    assert_eq!(columns[0], [json!("id"), json!("1"), json!("2")]);

    google.assert_sent_count(5);
    google.assert_sent(|request| {
        request.range().as_deref() == Some("'Sheet 1'!A:B")
            && request.query_value("majorDimension") == Some("COLUMNS")
    });
}

#[laravel::test(app = create)]
async fn typed_values_are_formatted_unless_asked_otherwise(_app: Application) {
    let google = members_fake();
    let sheet = sheets::spreadsheet("book").sheet("Sheet 1");

    sheet
        .clone()
        .range("D1")
        .value_input_option(ValueInputOption::UserEntered)
        .update([["42"], ["TRUE"], ["=D1*2"]])
        .await
        .unwrap();

    let formatted = sheet.clone().range("D1:D3").all().await.unwrap();
    assert_eq!(
        formatted,
        [vec![json!("42")], vec![json!("TRUE")], vec![json!("=D1*2")]]
    );

    let unformatted = sheet
        .clone()
        .range("D1:D2")
        .value_render_option(ValueRenderOption::UnformattedValue)
        .all()
        .await
        .unwrap();
    assert_eq!(unformatted, [vec![json!(42)], vec![json!(true)]]);

    // Raw input keeps text as text.
    sheet.clone().range("E1").update([["42"]]).await.unwrap();
    assert_eq!(google.values("book", "Sheet 1")[0][4], json!("42"));
}

// Writing.

#[laravel::test(app = create)]
async fn writes_follow_googles_rules_for_ranges(_app: Application) {
    let google = members_fake();
    let sheet = sheets::spreadsheet("book").sheet("Sheet 1");

    // A cell is where the rows start.
    let written = sheet
        .clone()
        .range("A4")
        .update([["3", "name3", "mail3"]])
        .await
        .unwrap();
    assert_eq!(written.updated_range, "'Sheet 1'!A4:C4");
    assert_eq!(written.updated_cells, 3);

    // A larger range bounds them.
    let error = sheet
        .clone()
        .range("A5:B5")
        .update([["4", "name4", "mail4"]])
        .await
        .unwrap_err();
    assert_eq!(error.status(), Some(400));
    assert!(
        error.to_string().contains("tried writing to column [C]"),
        "{error}"
    );

    let appended = sheet
        .clone()
        .insert_data_option(InsertDataOption::InsertRows)
        .append([json!({ "mail": "mail5", "id": "5", "name": "name5" })])
        .await
        .unwrap();
    assert_eq!(appended.table_range.as_deref(), Some("'Sheet 1'!A1:C4"));
    assert_eq!(appended.updates.updated_range, "'Sheet 1'!A5:C5");

    let cleared = sheet.clone().range("A2:C").clear().await.unwrap();
    assert_eq!(cleared.cleared_range, "'Sheet 1'!A2:C1001");
    assert_eq!(
        google.values("book", "Sheet 1"),
        [vec![json!("id"), json!("name"), json!("mail")]]
    );

    google
        .assert_updated(|range, rows| range == "'Sheet 1'!A4" && rows[0][1] == "name3")
        .assert_appended(|_, rows| rows[0] == json!(["5", "name5", "mail5"]))
        .assert_cleared(|range| range == "'Sheet 1'!A2:C");
}

#[laravel::test(app = create)]
async fn several_ranges_are_read_written_and_cleared_at_once(_app: Application) {
    let google = members_fake().with_sheet("book", "Totals", json!([["total"], [2]]));
    let spreadsheet = sheets::spreadsheet("book");

    let updated = spreadsheet
        .batch_update_values()
        .range(a1("Sheet 1", "D1"), [["checked"]])
        .range(a1("Totals", "B1"), [["count"], ["2"]])
        .value_input_option(ValueInputOption::UserEntered)
        .await
        .unwrap();
    assert_eq!(updated.total_updated_cells, 3);
    assert_eq!(updated.total_updated_sheets, 2);

    let ranges = spreadsheet
        .batch_get([a1("Sheet 1", "D1"), a1("Totals", "A1:B2")])
        .value_render_option(ValueRenderOption::UnformattedValue)
        .await
        .unwrap();
    assert_eq!(ranges[0].values, [vec![json!("checked")]]);
    assert_eq!(
        ranges[1].values,
        [
            vec![json!("total"), json!("count")],
            vec![json!(2), json!(2)]
        ]
    );

    let cleared = spreadsheet.batch_clear([a1("Totals", "")]).await.unwrap();
    assert_eq!(cleared.cleared_ranges, ["Totals!A1:Z1000"]);
    assert!(google.values("book", "Totals").is_empty());
}

// Sheets and spreadsheets.

#[laravel::test(app = create)]
async fn sheets_are_added_renamed_listed_and_deleted(_app: Application) {
    let google = members_fake();
    let spreadsheet = sheets::spreadsheet("book");

    let added = spreadsheet.add_sheet("2026").await.unwrap();
    assert_eq!(added.title, "2026");
    assert_eq!(added.index, 1);

    let error = spreadsheet.add_sheet("2026").await.unwrap_err();
    assert!(error.to_string().contains("already exists"), "{error}");

    spreadsheet.rename_sheet("2026", "Archive").await.unwrap();
    let list = spreadsheet.sheet_list().await.unwrap();
    assert_eq!(
        list,
        [
            (0, "Sheet 1".to_owned()),
            (added.sheet_id, "Archive".to_owned())
        ]
    );
    assert_eq!(
        spreadsheet
            .sheet_by_id(added.sheet_id)
            .await
            .unwrap()
            .title(),
        "Archive"
    );
    assert_eq!(
        spreadsheet
            .sheet("Archive")
            .properties()
            .await
            .unwrap()
            .grid_properties
            .row_count,
        1000
    );

    spreadsheet.delete_sheet("Archive").await.unwrap();
    assert!(matches!(
        spreadsheet.delete_sheet("Archive").await,
        Err(Error::SheetNotFound { .. })
    ));
    // Google keeps at least one sheet.
    assert_eq!(
        spreadsheet
            .delete_sheet("Sheet 1")
            .await
            .unwrap_err()
            .status(),
        Some(400)
    );

    google
        .assert_sheet_added("2026")
        .assert_sheet_renamed("2026", "Archive")
        .assert_sheet_deleted("Archive");
    assert_eq!(google.sheet_titles("book"), ["Sheet 1"]);
}

#[laravel::test(app = create)]
async fn spreadsheets_are_created_listed_and_found_by_title(_app: Application) {
    let google = sheets::fake()
        .with_spreadsheet("budget-id", "Budget")
        .with_spreadsheet("plan-id", "Plan");

    let created = sheets::create_spreadsheet("Report")
        .sheet("Members")
        .sheet("Totals")
        .locale("en_GB")
        .await
        .unwrap();
    assert_eq!(google.sheet_titles(created.id()), ["Members", "Totals"]);
    let properties = created.properties().await.unwrap();
    assert_eq!(properties.title, "Report");
    assert_eq!(properties.locale, "en_GB");

    let titles: Vec<String> = sheets::spreadsheet_list()
        .await
        .unwrap()
        .into_iter()
        .map(|file| file.name)
        .collect();
    assert_eq!(titles, ["Budget", "Plan", "Report"]);

    assert_eq!(
        sheets::spreadsheet_by_title("Plan").await.unwrap().id(),
        "plan-id"
    );
    assert!(
        sheets::spreadsheet_by_title("Missing")
            .await
            .unwrap_err()
            .is_not_found()
    );
    google.assert_spreadsheet_created("Report");
}

// Failures and answers.

#[laravel::test(app = create)]
async fn failures_are_googles_errors_and_retries_get_past_passing_ones(_app: Application) {
    let google = members_fake().fail_next(404, "Requested entity was not found.");
    let sheet = sheets::spreadsheet("book").sheet("Sheet 1");

    let error = sheet.all().await.unwrap_err();
    assert!(error.is_not_found());
    assert_eq!(error.google().unwrap().status.as_deref(), Some("NOT_FOUND"));

    let google = google
        .fail_next(429, "Quota exceeded")
        .fail_next(503, "Unavailable");
    assert_eq!(sheet.all().await.unwrap().len(), 3);
    google.assert_sent_count(4);

    let _google = google.fail_always(403, "The caller does not have permission");
    let error = sheet.all().await.unwrap_err();
    assert!(error.is_permission_denied());
    assert_eq!(
        error.to_string(),
        "Google answered HTTP 403 PERMISSION_DENIED: The caller does not have permission"
    );
}

#[laravel::test(app = create)]
async fn a_rate_limit_that_lasts_fails_after_the_retries(_app: Application) {
    let google = members_fake().fail_always(429, "Quota exceeded");

    let error = sheets::spreadsheet("book")
        .sheet("Sheet 1")
        .all()
        .await
        .unwrap_err();

    assert!(error.is_rate_limited());
    assert_eq!(error.reason(), Some("RATE_LIMIT_EXCEEDED"));
    // The first attempt and the three retries.
    google.assert_sent_count(4);
}

#[laravel::test(app = create)]
async fn requests_the_fake_doesnt_know_get_the_answers_given(_app: Application) {
    let google = members_fake().with_response(
        Method::GET,
        "v4/spreadsheets/book/developerMetadata/7",
        200,
        json!({ "metadataId": 7, "metadataKey": "owner" }),
    );

    let metadata: Value = sheets::request(Method::GET, "v4/spreadsheets/book/developerMetadata/7")
        .json_response()
        .await
        .unwrap();
    assert_eq!(metadata["metadataKey"], "owner");

    let unknown = sheets::request(Method::GET, "v4/spreadsheets/book/developerMetadata/8")
        .await
        .unwrap_err();
    assert!(unknown.is_not_found());
    assert!(unknown.to_string().contains("with_response"), "{unknown}");

    google
        .assert_sent(|request| request.api == "sheets" && request.spreadsheet_id() == Some("book"));
}

#[laravel::test(app = create)]
async fn a_users_token_needs_no_google_under_the_fake(_app: Application) {
    let google = members_fake();

    let client = sheets::with_token(
        AccessToken::new("test-access-user").with_refresh_token("test-refresh-user"),
    );
    assert_eq!(
        client
            .spreadsheet("book")
            .sheet("Sheet 1")
            .all()
            .await
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        client.access_token().await.unwrap().unwrap().access_token(),
        "test-access-user"
    );

    google.assert_sent_count(1);
}

#[laravel::test(app = create)]
async fn nothing_is_sent_until_a_call_is_awaited(_app: Application) {
    let google = members_fake();

    let sheet = sheets::spreadsheet("book").sheet("Sheet 1").range("A1");
    let _pending = sheets::spreadsheet("book").batch_get(["A1"]);
    assert_eq!(sheet.a1(), "'Sheet 1'!A1");

    google.assert_nothing_sent();
}
