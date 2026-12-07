//! The fake org, as an application's own tests use it: records, queries, writes, composite and
//! batch requests, custom answers, and signing in through the web server flow.

use laravel::foundation::ApplicationBuilder;
use laravel::http::client;
use laravel::http::{IntoResponse, Json, Method, Request, Response, StatusCode};
use laravel::testing::prelude::*;
use laravel_salesforce::{Error, SalesforceServiceProvider};
use serde_json::{Value, json};

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(SalesforceServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/accounts", accounts);
            });
            routing.api(|route| {
                route.post("/leads", store_lead);
            });
        })
}

fn create() -> Application {
    configure().create()
}

/// Tokens in the cache, so that the `api` route below can call Salesforce.
fn cached() -> Application {
    configure().with_env("SF_STORAGE", "cache").create()
}

/// `GET /accounts`: every account, by name.
pub async fn accounts() -> laravel::Result<Json<Value>> {
    let accounts: Vec<Value> =
        laravel_salesforce::query("SELECT Id, Name FROM Account ORDER BY Name")
            .get()
            .await?;

    Ok(Json(json!(accounts)))
}

/// The form that creates a lead.
#[laravel::input]
#[derive(Debug)]
pub struct NewLead {
    company: String,
    name: String,
}

/// `POST /api/leads`: a new lead in Salesforce, as the README's handler stores it.
pub async fn store_lead(request: Request) -> laravel::Result<Response> {
    let lead: NewLead = request.parse()?;
    let id = laravel_salesforce::sobject("Lead")
        .create(json!({ "Company": lead.company, "LastName": lead.name }))
        .await?;

    Ok((StatusCode::CREATED, Json(json!({ "id": id }))).into_response())
}

#[laravel::test(app = create)]
async fn records_live_in_the_fake_org(_app: Application) -> laravel::Result<()> {
    let salesforce = laravel_salesforce::fake()
        .with_record(
            "Account",
            json!({ "Name": "Initech", "External_Id__c": "INI-1", "NumberOfEmployees": 120 }),
        )
        .with_record(
            "Account",
            json!({ "Id": "001EXISTING000AAA", "Name": "Acme", "NumberOfEmployees": 50 }),
        );
    let accounts = laravel_salesforce::sobject("Account");

    let id = accounts
        .create(json!({ "Name": "Dunder Mifflin", "NumberOfEmployees": 200 }))
        .await?;
    assert!(id.starts_with("001"), "{id}");
    accounts
        .update(&id, json!({ "Phone": "555-555-5555" }))
        .await?;

    let found = accounts.find(&id).fields(["Name", "Phone"]).await?.unwrap();
    assert_eq!(found["Name"], "Dunder Mifflin");
    assert_eq!(found["Phone"], "555-555-5555");
    assert_eq!(accounts.find("001MISSING0000AAA").await?, None);

    let updated = accounts
        .upsert("External_Id__c", "INI-1", json!({ "Name": "Initech Inc." }))
        .await?;
    assert!(!updated.created);
    let created = accounts
        .upsert(
            "External_Id__c",
            "NEW-1",
            json!({ "Name": "Vance Refrigeration" }),
        )
        .await?;
    assert!(created.created);
    assert_eq!(
        accounts.find_by("External_Id__c", "NEW-1").await?.unwrap()["Name"],
        "Vance Refrigeration"
    );

    let big: Vec<Value> = laravel_salesforce::query(
        "SELECT Name FROM Account WHERE NumberOfEmployees >= 100 ORDER BY Name",
    )
    .get()
    .await?;
    assert_eq!(
        big,
        [
            json!({ "attributes": big[0]["attributes"], "Name": "Dunder Mifflin" }),
            json!({ "attributes": big[1]["attributes"], "Name": "Initech Inc." })
        ]
    );
    assert_eq!(
        laravel_salesforce::query("SELECT COUNT() FROM Account")
            .count()
            .await?,
        4
    );

    accounts.delete("001EXISTING000AAA").await?;
    assert!(
        accounts
            .delete("001EXISTING000AAA")
            .await
            .unwrap_err()
            .is_not_found()
    );

    salesforce
        .assert_created("Account", |account| {
            account["Name"] == "Dunder Mifflin" && account["Id"] == id.as_str()
        })
        .assert_updated("Account", |account| account["Phone"] == "555-555-5555")
        .assert_upserted("Account", |account| account["External_Id__c"] == "NEW-1")
        .assert_deleted("Account", "001EXISTING000AAA")
        .assert_queried(|soql| soql.contains("NumberOfEmployees >= 100"));
    assert_eq!(salesforce.records("Account").len(), 3);

    Ok(())
}

#[laravel::test(app = create)]
async fn queries_and_searches_can_be_given_their_answers(_app: Application) -> laravel::Result<()> {
    let _salesforce = laravel_salesforce::fake()
        .with_query(
            "SELECT Id, Name FROM Account WHERE Name LIKE *",
            [json!({ "Id": "001A", "Name": "Acme" })],
        )
        .with_search(
            "FIND {Acme}*",
            [json!({ "attributes": { "type": "Contact" }, "Id": "003A" })],
        );

    let matched = laravel_salesforce::query("select id, name  from Account where name like '%cme'")
        .first::<Value>()
        .await?;
    assert_eq!(matched.unwrap()["Name"], "Acme");

    let found = laravel_salesforce::search("FIND {Acme} RETURNING Contact(Id)").await?;
    assert_eq!(found[0]["Id"], "003A");
    assert!(
        laravel_salesforce::search("FIND {Nobody}")
            .await?
            .is_empty()
    );

    // A query the fake can't run asks for its answer.
    let error = laravel_salesforce::query("SELECT Id FROM Account WHERE Name = 'a' OR Name = 'b'")
        .await
        .unwrap_err();
    assert!(error.has_code("MALFORMED_QUERY"));
    assert!(error.to_string().contains("with_query"), "{error}");

    Ok(())
}

#[laravel::test(app = create)]
async fn composite_batch_and_collection_requests_run_in_the_fake_org(
    _app: Application,
) -> laravel::Result<()> {
    let salesforce = laravel_salesforce::fake();

    let response = laravel_salesforce::composite()
        .post("NewAccount", "sobjects/Account", json!({ "Name": "Acme" }))
        .post(
            "NewContact",
            "sobjects/Contact",
            json!({ "LastName": "Scott", "AccountId": "@{NewAccount.id}" }),
        )
        .get(
            "Saved",
            "sobjects/Contact/@{NewContact.id}?fields=LastName,AccountId",
        )
        .await?;
    assert!(response.is_successful());
    let account_id = response.get("NewAccount").unwrap().body["id"].clone();
    assert_eq!(response.get("Saved").unwrap().body["AccountId"], account_id);

    // With all or none, a failure rolls everything back.
    let rolled_back = laravel_salesforce::composite()
        .all_or_none(true)
        .post("Good", "sobjects/Account", json!({ "Name": "Initech" }))
        .patch(
            "Bad",
            "sobjects/Account/001MISSING0000AAA",
            json!({ "Name": "?" }),
        )
        .await?;
    assert!(!rolled_back.is_successful());
    assert_eq!(
        rolled_back.get("Good").unwrap().errors()[0].error_code,
        "PROCESSING_HALTED"
    );
    assert_eq!(salesforce.records("Account").len(), 1);

    let batch = laravel_salesforce::batch()
        .halt_on_error(true)
        .patch(
            format!("sobjects/Account/{}", account_id.as_str().unwrap()),
            json!({ "Name": "Acme Inc." }),
        )
        .delete("sobjects/Account/001MISSING0000AAA")
        .get("limits")
        .await?;
    assert!(batch.has_errors);
    assert_eq!(batch.results[0].status, 204);
    assert_eq!(batch.results[1].status, 404);
    assert_eq!(
        batch.results[2].errors()[0].error_code,
        "BATCH_PROCESSING_HALTED"
    );

    let contacts = laravel_salesforce::sobject("Contact");
    let saved = contacts
        .create_many(
            [
                json!({ "LastName": "Halpert" }),
                json!({ "LastName": "Beesly" }),
            ],
            true,
        )
        .await?;
    assert!(saved.iter().all(|result| result.success));
    let upserted = contacts
        .upsert_many(
            "Email",
            [json!({ "Email": "jim@example.com", "Title": "Sales" })],
            false,
        )
        .await?;
    assert_eq!(upserted[0].created, Some(true));
    let ids: Vec<String> = saved
        .iter()
        .filter_map(|result| result.id.clone())
        .collect();
    let deleted = contacts.delete_many(&ids, false).await?;
    assert!(deleted.iter().all(|result| result.success));
    let again = contacts.delete_many(&ids[..1], false).await?;
    assert_eq!(again[0].errors[0].error_code, "ENTITY_IS_DELETED");

    // With all or none, one failure rolls the others back, as Salesforce reports it.
    let survivor = contacts.create(json!({ "LastName": "Malone" })).await?;
    let refused = contacts
        .update_many(
            [
                json!({ "Id": "003MISSING0000AAA", "Title": "?" }),
                json!({ "Id": survivor, "Title": "Accountant" }),
            ],
            true,
        )
        .await?;
    assert_eq!(refused[0].errors[0].error_code, "NOT_FOUND");
    assert_eq!(
        refused[1].errors[0].error_code,
        "ALL_OR_NONE_OPERATION_ROLLED_BACK"
    );
    assert!(contacts.find(&survivor).await?.unwrap()["Title"].is_null());

    salesforce
        .assert_updated("Account", |account| account["Name"] == "Acme Inc.")
        .assert_created("Contact", |contact| contact["LastName"] == "Beesly")
        .assert_sent(|request| request.method == Method::POST && request.path == "composite/batch");

    Ok(())
}

#[laravel::test(app = create)]
async fn any_request_can_be_given_an_answer(_app: Application) -> laravel::Result<()> {
    let salesforce = laravel_salesforce::fake()
        .with_response(
            Method::POST,
            "/services/apexrest/orders",
            201,
            json!({ "number": "A-1" }),
        )
        .with_response(
            Method::POST,
            "sobjects/Lead",
            400,
            json!([{ "errorCode": "DUPLICATES_DETECTED", "message": "Use one of these records?" }]),
        );

    let order: Value = laravel_salesforce::custom("orders")
        .method(Method::POST)
        .json(json!({ "sku": "X1" }))
        .await?
        .json()?;
    assert_eq!(order["number"], "A-1");

    let duplicate = laravel_salesforce::sobject("Lead")
        .create(json!({ "LastName": "Scott" }))
        .await
        .unwrap_err();
    assert!(duplicate.has_code("DUPLICATES_DETECTED"));

    // A resource the fake doesn't know answers 404.
    let unknown = laravel_salesforce::get("/services/apexrest/unknown")
        .await
        .unwrap_err();
    assert!(unknown.is_not_found());

    salesforce.assert_sent(|request| {
        request.path == "/services/apexrest/orders" && request.body == json!({ "sku": "X1" })
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn the_web_server_flow_signs_in_without_salesforce(app: Application) {
    let salesforce = laravel_salesforce::fake()
        .not_connected()
        .with_record("Account", json!({ "Name": "Acme" }));

    app.get("/accounts").await.assert_unauthorized();

    let start = app.get("/salesforce/authenticate?redirect=/accounts").await;
    start.assert_redirect_contains("login.salesforce.fake");
    salesforce.assert_redirected();

    let accounts = app
        .get("/salesforce/callback?code=fake&state=fake-state")
        .with_cookies_from(&start)
        .follow_redirects()
        .await;
    accounts.assert_ok();
    assert_eq!(accounts.json()[0]["Name"], "Acme");
    assert!(salesforce.is_connected());

    // A cancelled sign-in is still a 403.
    app.get("/salesforce/callback?error=access_denied")
        .await
        .assert_forbidden();
}

#[laravel::test(app = cached)]
async fn nothing_reaches_salesforce_while_it_is_faked(app: Application) {
    let http = client::fake().prevent_stray_requests();
    let salesforce = laravel_salesforce::fake();

    app.post("/api/leads")
        .json(json!({ "company": "Dunder Mifflin", "name": "Scott" }))
        .await
        .assert_created();
    assert!(laravel_salesforce::limits().await.is_ok());
    assert_eq!(
        laravel_salesforce::identity().await.unwrap()["username"],
        "fake@example.com"
    );
    assert!(laravel_salesforce::versions().await.unwrap().len() == 1);

    salesforce
        .assert_created("Lead", |lead| {
            lead["Company"] == "Dunder Mifflin" && lead["LastName"] == "Scott"
        })
        .assert_sent_count(4);
    http.assert_nothing_sent();

    drop(salesforce);
    // Without the fake, the application would sign in for real: here, nothing is configured.
    assert!(matches!(
        laravel_salesforce::limits().await,
        Err(Error::NotConnected)
    ));
}

// The test in the README's "Testing your application", as written there.

mod readme {
    use laravel::testing::prelude::*;
    use serde_json::json;

    /// The default session storage: under the fake, an API route needs nothing more.
    fn create() -> Application {
        super::create()
    }

    #[laravel::test(app = create)]
    async fn a_new_lead_reaches_salesforce(app: Application) {
        let salesforce = laravel_salesforce::fake();

        app.post("/api/leads")
            .json(json!({ "company": "Dunder Mifflin", "name": "Scott" }))
            .await
            .assert_created();

        salesforce.assert_created("Lead", |lead| {
            lead["Company"] == "Dunder Mifflin" && lead["LastName"] == "Scott"
        });
    }
}
