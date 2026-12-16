//! Composite relations in a booted application, on SQLite, PostgreSQL, MySQL and MariaDB: the
//! rows each relation finds, the statements it sends, and the rows its writes leave.

mod common;

use common::{
    Allocation, Backend, Customer, Document, Office, PickupPoint, PickupTime, Revision, Statements,
    Task, TrackingTask, User, placeholders, seed, sorted,
};
use laravel::db::{self, col};
use laravel::model::{Model, create, row, update};
use laravel_composite_relations::{CompositeHasMany, Error};

/// Runs `scenario` inside an application on `backend`, or does nothing when the tests don't run
/// on that database.
async fn run(
    backend: Backend,
    scenario: impl AsyncFnOnce() -> laravel::Result<()>,
) -> laravel::Result<()> {
    let Some(app) = backend.app() else {
        return Ok(());
    };
    app.scope(scenario).await
}

/// Makes a test of each scenario for each database.
macro_rules! on_every_database {
    ($($scenario:ident),* $(,)?) => {
        mod sqlite {
            $(
                #[laravel::test]
                async fn $scenario() -> laravel::Result<()> {
                    super::run(super::Backend::Sqlite, super::$scenario).await
                }
            )*
        }

        mod postgres {
            $(
                #[laravel::test]
                async fn $scenario() -> laravel::Result<()> {
                    super::run(super::Backend::Postgres, super::$scenario).await
                }
            )*
        }

        mod mysql {
            $(
                #[laravel::test]
                async fn $scenario() -> laravel::Result<()> {
                    super::run(super::Backend::MySql, super::$scenario).await
                }
            )*
        }

        mod mariadb {
            $(
                #[laravel::test]
                async fn $scenario() -> laravel::Result<()> {
                    super::run(super::Backend::MariaDb, super::$scenario).await
                }
            )*
        }
    };
}

on_every_database!(
    has_many_reads_one_parents_rows,
    a_scope_narrows_a_model_query,
    loading_many_parents_is_one_statement,
    a_thousand_keys_make_one_statement_each,
    no_parents_and_null_keys_make_no_statement,
    has_one_takes_the_first_in_order,
    belongs_to_finds_the_owner,
    nulls_match_nulls_as_in_the_php_package,
    nulls_never_match_when_turned_off,
    a_self_relation_reads_its_own_table,
    keys_of_text_and_integer_columns,
    keys_of_enum_columns_with_other_names,
    keys_of_uuid_columns,
    a_key_that_holds_the_owners_primary_key,
    existence_conditions_filter_parents,
    counts_filter_order_and_load,
    creating_through_the_relation_sets_every_key_column,
    a_null_key_value_cannot_fill_a_column_that_holds_no_null,
    saving_moves_an_existing_row,
    associate_and_dissociate,
    factories_set_every_key_column,
    loads_take_clauses_nested_relations_and_limits,
    nested_responses_serialize_beside_the_parent,
    definition_conditions_apply_everywhere,
    queries_run_on_the_related_models_connection,
);

fn task_ids(tasks: &[Task]) -> Vec<i64> {
    sorted(tasks, |task| task.id)
}

fn tracking_ids(tasks: &[TrackingTask]) -> Vec<i64> {
    sorted(tasks, |task| task.id)
}

/// The users in key order, as the database gave their keys.
async fn users() -> laravel::Result<Vec<User>> {
    User::query().order_by(User::id.asc()).get().await
}

async fn has_many_reads_one_parents_rows() -> laravel::Result<()> {
    let seeded = seed().await?;
    let statements = Statements::listen();

    let tasks = User::tasks().get(seeded.alice()).await?;
    assert_eq!(task_ids(&tasks), seeded.task_ids(&[1, 2, 6]));
    let sent = statements.selects();
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert!(
        sent[0].starts_with("select tasks.* from tasks where tasks.team_id = "),
        "{}",
        sent[0]
    );
    assert!(sent[0].contains(" and tasks.category_id = "), "{}", sent[0]);
    assert_eq!(placeholders(&sent[0]), 2, "{}", sent[0]);

    // Dave shares Alice's team and category, so he has her tasks.
    let tasks = User::tasks().get(seeded.dave()).await?;
    assert_eq!(task_ids(&tasks), seeded.task_ids(&[1, 2, 6]));
    let tasks = User::tasks().get(seeded.bob()).await?;
    assert_eq!(task_ids(&tasks), seeded.task_ids(&[3]));
    assert!(User::tasks().get(seeded.erin()).await?.is_empty());
    assert_eq!(statements.selects().len(), 3);

    assert_eq!(User::tasks().name(), "tasks");
    assert_eq!(
        User::tasks().columns(),
        [("team_id", "team_id"), ("category_id", "category_id")]
    );
    assert_eq!(
        User::tasks()
            .key(seeded.bob())
            .expect("a whole key")
            .to_string(),
        "(1, 2)"
    );
    Ok(())
}

async fn a_scope_narrows_a_model_query() -> laravel::Result<()> {
    let seeded = seed().await?;
    let statements = Statements::listen();

    let open = Task::query()
        .scope(User::tasks().of(seeded.alice()))
        .filter(Task::done.eq(false))
        .order_by(Task::id.desc())
        .get()
        .await?;
    let mut expected = seeded.task_ids(&[1, 6]);
    expected.reverse();
    assert_eq!(
        open.iter().map(|task| task.id).collect::<Vec<_>>(),
        expected
    );

    let count = Task::query()
        .scope(User::tasks().of(seeded.alice()))
        .count()
        .await?;
    assert_eq!(count, 3);
    let none = Task::query()
        .scope(User::tasks().of(seeded.erin()))
        .exists()
        .await?;
    assert!(!none);
    let page = Task::query()
        .scope(User::tasks().of(seeded.dave()))
        .order_by(Task::id.asc())
        .paginate(2)
        .await?;
    assert_eq!(page.items().len(), 2);
    assert_eq!(page.total(), 3);
    assert_eq!(statements.selects().len(), 5);

    // A scoped update and delete touch only the parent's rows.
    let updated = Task::query()
        .scope(User::tasks().of(seeded.bob()))
        .update()
        .done(true)
        .await?;
    assert_eq!(updated, 1);
    assert!(Task::find_or_fail(seeded.tasks[2].id).await?.done);
    assert!(!Task::find_or_fail(seeded.tasks[3].id).await?.done);

    // A key that matches nothing finds nothing.
    let nothing = TrackingTask::query()
        .scope(Allocation::tracking_tasks().of(&seeded.allocations[2]))
        .count()
        .await?;
    assert_eq!(nothing, 0);
    Ok(())
}

async fn loading_many_parents_is_one_statement() -> laravel::Result<()> {
    let seeded = seed().await?;
    let users = users().await?;
    let statements = Statements::listen();

    let tasks = User::tasks().load(&users).await?;
    let sent = statements.selects();
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert!(
        sent[0].contains("where (tasks.team_id, tasks.category_id) in (("),
        "{}",
        sent[0]
    );
    // Alice and Dave share a key, which the statement binds once: four keys, two values each.
    assert_eq!(placeholders(&sent[0]), 8, "{}", sent[0]);

    assert_eq!(
        task_ids(tasks.get(seeded.alice())),
        seeded.task_ids(&[1, 2, 6])
    );
    assert_eq!(
        task_ids(tasks.get(seeded.dave())),
        seeded.task_ids(&[1, 2, 6])
    );
    assert_eq!(task_ids(tasks.get(seeded.bob())), seeded.task_ids(&[3]));
    assert_eq!(task_ids(tasks.get(seeded.carol())), seeded.task_ids(&[4]));
    assert!(tasks.get(seeded.erin()).is_empty());
    assert_eq!(tasks.len(), 3);
    assert_eq!(tasks.name(), "tasks");
    let key = User::tasks().key(seeded.carol()).expect("a whole key");
    assert_eq!(task_ids(tasks.get_key(&key)), seeded.task_ids(&[4]));

    // The same parent twice is one key.
    let twice = vec![seeded.bob().clone(), seeded.bob().clone()];
    let loaded = User::tasks().load(&twice).await?;
    assert_eq!(loaded.get(&twice[1]).len(), 1);
    let sent = statements.selects();
    assert_eq!(placeholders(&sent[0]), 2, "{}", sent[0]);
    Ok(())
}

async fn a_thousand_keys_make_one_statement_each() -> laravel::Result<()> {
    let seeded = seed().await?;
    let rows: Vec<db::Values> = (0..1001)
        .map(|number| {
            db::Values::new()
                .set("team_id", 1000 + number)
                .set("category_id", 7)
                .set("name", format!("User {number}"))
                .set("created_at", laravel::now())
                .set("updated_at", laravel::now())
        })
        .collect();
    db::table("users").insert(rows).await?;
    let users = User::all().await?;
    assert_eq!(users.len(), 1006);
    let statements = Statements::listen();

    let tasks = User::tasks().load(&users).await?;
    let sent = statements.selects();
    assert_eq!(
        sent.len(),
        2,
        "1005 keys make a statement for each thousand"
    );
    assert_eq!(placeholders(&sent[0]), 2000);
    assert_eq!(placeholders(&sent[1]), 10);
    assert_eq!(
        task_ids(tasks.get(seeded.alice())),
        seeded.task_ids(&[1, 2, 6])
    );

    let counts = User::tasks().count_for(&users).await?;
    assert_eq!(statements.selects().len(), 2);
    assert_eq!(counts.get(seeded.alice()), 3);
    Ok(())
}

async fn no_parents_and_null_keys_make_no_statement() -> laravel::Result<()> {
    let seeded = seed().await?;
    let statements = Statements::listen();

    assert!(User::tasks().load(&[]).await?.is_empty());
    assert!(User::tasks().count_for(&[]).await?.into_map().is_empty());

    // A key that is NULL in every column matches nothing, without a query.
    let all_null = &seeded.allocations[2];
    assert!(Allocation::tracking_tasks().key(all_null).is_none());
    assert!(Allocation::tracking_tasks().get(all_null).await?.is_empty());
    let loaded = Allocation::tracking_tasks()
        .load(std::slice::from_ref(all_null))
        .await?;
    assert!(loaded.get(all_null).is_empty());
    let nothing = &seeded.tracking[3];
    assert!(TrackingTask::allocation().get(nothing).await?.is_none());
    assert!(statements.take().is_empty());
    Ok(())
}

async fn has_one_takes_the_first_in_order() -> laravel::Result<()> {
    let seeded = seed().await?;
    let users = users().await?;
    let statements = Statements::listen();

    let latest = User::latest_task().get(seeded.alice()).await?;
    assert_eq!(latest.map(|task| task.id), Some(seeded.tasks[5].id));
    let sent = statements.selects();
    assert!(sent[0].ends_with("limit 1"), "{}", sent[0]);
    assert!(User::latest_task().get(seeded.erin()).await?.is_none());

    let loaded = User::latest_task().load(&users).await?;
    assert_eq!(
        loaded.get(seeded.dave()).map(|task| task.id),
        Some(seeded.tasks[5].id)
    );
    assert_eq!(
        loaded.get(seeded.bob()).map(|task| task.id),
        Some(seeded.tasks[2].id)
    );
    assert!(loaded.get(seeded.erin()).is_none());
    assert_eq!(loaded.len(), 3);
    assert_eq!(statements.selects().len(), 2);
    Ok(())
}

async fn belongs_to_finds_the_owner() -> laravel::Result<()> {
    let seeded = seed().await?;
    let tasks = Task::query().order_by(Task::id.asc()).get().await?;
    let statements = Statements::listen();

    let user = Task::user().get(&seeded.tasks[2]).await?;
    assert_eq!(user.map(|user| user.id), Some(seeded.bob().id));
    // Two users share the first task's key; the relation's ordering picks Alice.
    let user = Task::user().get(&seeded.tasks[0]).await?;
    assert_eq!(user.map(|user| user.id), Some(seeded.alice().id));
    assert!(Task::user().get(&seeded.tasks[4]).await?.is_none());
    assert_eq!(statements.selects().len(), 3);

    let owners = Task::user().load(&tasks).await?;
    let sent = statements.selects();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains("where (users.team_id, users.category_id) in (("),
        "{}",
        sent[0]
    );
    let owner = |task: &Task| owners.get(task).map(|user| user.name.clone());
    assert_eq!(owner(&tasks[0]).as_deref(), Some("Alice"));
    assert_eq!(owner(&tasks[2]).as_deref(), Some("Bob"));
    assert_eq!(owner(&tasks[3]).as_deref(), Some("Carol"));
    assert_eq!(owner(&tasks[4]), None);
    assert_eq!(owners.len(), 3);
    Ok(())
}

async fn nulls_match_nulls_as_in_the_php_package() -> laravel::Result<()> {
    let seeded = seed().await?;
    let [a1, a2, a3, a4, a5] = &seeded.allocations;
    let statements = Statements::listen();

    let tasks = Allocation::tracking_tasks().get(a2).await?;
    assert_eq!(tracking_ids(&tasks), seeded.tracking_ids(&[3]));
    let sent = statements.selects();
    assert!(
        sent[0].contains("tracking_tasks.vehicle_id is null"),
        "{}",
        sent[0]
    );

    let allocations = Allocation::query()
        .order_by(Allocation::id.asc())
        .get()
        .await?;
    let loaded = Allocation::tracking_tasks().load(&allocations).await?;
    let sent = statements.selects();
    assert_eq!(sent.len(), 2, "{sent:#?}");
    // Whole keys go into the row-value list, keys with a NULL into their own branches.
    assert!(sent[1].contains(") in (("), "{}", sent[1]);
    assert!(
        sent[1].contains("tracking_tasks.vehicle_id is null"),
        "{}",
        sent[1]
    );
    assert!(
        sent[1].contains("tracking_tasks.booking_id is null"),
        "{}",
        sent[1]
    );
    assert_eq!(tracking_ids(loaded.get(a1)), seeded.tracking_ids(&[1, 2]));
    assert_eq!(tracking_ids(loaded.get(a2)), seeded.tracking_ids(&[3]));
    assert!(loaded.get(a3).is_empty());
    assert!(loaded.get(a4).is_empty());
    assert_eq!(tracking_ids(loaded.get(a5)), seeded.tracking_ids(&[6]));

    // The other way, too: a tracking task whose vehicle is NULL belongs to a2.
    let owners = TrackingTask::allocation().load(&seeded.tracking).await?;
    let label = |task: &TrackingTask| owners.get(task).map(|allocation| allocation.label.clone());
    assert_eq!(label(&seeded.tracking[0]).as_deref(), Some("a1"));
    assert_eq!(label(&seeded.tracking[2]).as_deref(), Some("a2"));
    assert_eq!(label(&seeded.tracking[3]), None);
    assert_eq!(label(&seeded.tracking[4]), None);
    assert_eq!(label(&seeded.tracking[5]).as_deref(), Some("a5"));
    Ok(())
}

async fn nulls_never_match_when_turned_off() -> laravel::Result<()> {
    let seeded = seed().await?;
    let [a1, a2, _, _, a5] = &seeded.allocations;
    let statements = Statements::listen();

    assert!(
        Allocation::strict_tracking_tasks()
            .get(a2)
            .await?
            .is_empty()
    );
    assert!(Allocation::strict_tracking_tasks().key(a2).is_none());
    assert!(
        statements.take().is_empty(),
        "a key with a NULL needs no query"
    );

    let loaded = Allocation::strict_tracking_tasks()
        .load(&seeded.allocations)
        .await?;
    let sent = statements.selects();
    assert!(!sent[0].contains("is null"), "{}", sent[0]);
    assert_eq!(tracking_ids(loaded.get(a1)), seeded.tracking_ids(&[1, 2]));
    assert!(loaded.get(a2).is_empty());
    assert!(loaded.get(a5).is_empty());

    let found = Allocation::query()
        .filter(Allocation::strict_tracking_tasks().exists())
        .get()
        .await?;
    assert_eq!(sorted(&found, |allocation| allocation.id), [a1.id]);
    let counts = Allocation::strict_tracking_tasks()
        .count_for(&seeded.allocations)
        .await?;
    assert_eq!(counts.get(a1), 2);
    assert_eq!(counts.get(a2), 0);
    Ok(())
}

async fn a_self_relation_reads_its_own_table() -> laravel::Result<()> {
    let seeded = seed().await?;
    let [first, second, no_vehicle, nothing, other, vehicle_only] = &seeded.tracking;

    let siblings = TrackingTask::sub_tasks().get(first).await?;
    assert_eq!(tracking_ids(&siblings), seeded.tracking_ids(&[1, 2]));
    let loaded = TrackingTask::sub_tasks().load(&seeded.tracking).await?;
    assert_eq!(
        tracking_ids(loaded.get(no_vehicle)),
        seeded.tracking_ids(&[3])
    );
    assert!(loaded.get(nothing).is_empty());

    let statements = Statements::listen();
    let with_siblings = TrackingTask::query()
        .filter(TrackingTask::sub_tasks().exists())
        .get()
        .await?;
    assert_eq!(
        tracking_ids(&with_siblings),
        sorted([first, second, no_vehicle, other, vehicle_only], |task| {
            task.id
        })
    );
    let sent = statements.selects();
    assert!(sent[0].contains("as laravel_composite"), "{}", sent[0]);

    // The condition names the table by its own name and applies to the subquery's rows.
    let next_to_second = TrackingTask::query()
        .filter(TrackingTask::sub_tasks().exists_where(TrackingTask::note.eq("second")))
        .get()
        .await?;
    assert_eq!(tracking_ids(&next_to_second), seeded.tracking_ids(&[1, 2]));
    let counted = TrackingTask::query()
        .filter(TrackingTask::sub_tasks().count().ge(2))
        .get()
        .await?;
    assert_eq!(tracking_ids(&counted), seeded.tracking_ids(&[1, 2]));
    Ok(())
}

async fn keys_of_text_and_integer_columns() -> laravel::Result<()> {
    let seeded = seed().await?;
    let [depot, harbour, station] = &seeded.points;
    let statements = Statements::listen();

    let times = PickupPoint::pickup_times().load(&seeded.points).await?;
    assert_eq!(statements.selects().len(), 1);
    let days = |point: &PickupPoint| -> Vec<String> {
        times
            .get(point)
            .iter()
            .map(|time| time.days.clone())
            .collect()
    };
    assert_eq!(days(depot), ["mon", "tue"]);
    assert_eq!(days(harbour), ["wed"]);
    assert!(days(station).is_empty());
    assert_eq!(
        PickupPoint::pickup_times()
            .key(depot)
            .expect("a whole key")
            .to_string(),
        r#"("AAA", 1)"#
    );

    let served = PickupPoint::query()
        .filter(PickupPoint::pickup_times().exists())
        .order_by(PickupPoint::id.asc())
        .get()
        .await?;
    assert_eq!(
        sorted(&served, |point| point.id),
        sorted([depot, harbour], |point| point.id)
    );
    let points = PickupTime::pickup_point().load(&seeded.times).await?;
    let name = |time: &PickupTime| points.get(time).map(|point| point.name.clone());
    assert_eq!(name(&seeded.times[1]).as_deref(), Some("Depot"));
    assert_eq!(name(&seeded.times[3]), None);

    let created = PickupPoint::pickup_times()
        .create(station)
        .days("fri")
        .await?;
    assert_eq!(
        (created.contract_number.as_str(), created.pickup_index),
        ("BBB", 1)
    );
    assert_eq!(PickupPoint::pickup_times().get(station).await?.len(), 1);
    Ok(())
}

async fn keys_of_enum_columns_with_other_names() -> laravel::Result<()> {
    let seeded = seed().await?;
    let [dublin, boston, berlin] = &seeded.offices;
    let statements = Statements::listen();

    let desks = Office::desks().load(&seeded.offices).await?;
    let sent = statements.selects();
    assert!(
        sent[0].contains("where (desks.region, desks.office_code) in (("),
        "{}",
        sent[0]
    );
    let labels = |office: &Office| -> Vec<String> {
        desks
            .get(office)
            .iter()
            .map(|desk| desk.label.clone())
            .collect()
    };
    assert_eq!(labels(dublin), ["A", "C"]);
    assert_eq!(labels(boston), ["B"]);
    assert!(labels(berlin).is_empty());
    assert_eq!(
        Office::desks()
            .key(dublin)
            .expect("a whole key")
            .to_string(),
        r#"("eu", 10)"#
    );

    let counts = Office::desks().count_for(&seeded.offices).await?;
    assert_eq!(counts.get(dublin), 2);
    assert_eq!(counts.get(berlin), 0);
    let created = Office::desks().create(berlin).label("E").await?;
    assert_eq!((created.region, created.office_code), (berlin.region, 20));
    Ok(())
}

async fn keys_of_uuid_columns() -> laravel::Result<()> {
    let acme = laravel::str::uuid7();
    let globex = laravel::str::uuid7();
    let mut documents = Vec::new();
    for (tenant, number, title) in [
        (acme, 1, "Contract"),
        (acme, 2, "Invoice"),
        (globex, 1, "Memo"),
    ] {
        documents.push(
            Document::create()
                .tenant_id(tenant)
                .number(number)
                .title(title)
                .await?,
        );
    }
    for (tenant, number, summary) in [
        (acme, 1, "draft"),
        (acme, 1, "signed"),
        (globex, 1, "sent"),
        (globex, 2, "lost"),
    ] {
        Revision::create()
            .tenant_id(tenant)
            .document_number(number)
            .summary(summary)
            .await?;
    }
    let statements = Statements::listen();

    let revisions = Document::revisions().load(&documents).await?;
    let sent = statements.selects();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains("where (revisions.tenant_id, revisions.document_number) in (("),
        "{}",
        sent[0]
    );
    let summaries = |document: &Document| -> Vec<String> {
        revisions
            .get(document)
            .iter()
            .map(|revision| revision.summary.clone())
            .collect()
    };
    assert_eq!(summaries(&documents[0]), ["draft", "signed"]);
    assert!(summaries(&documents[1]).is_empty());
    assert_eq!(summaries(&documents[2]), ["sent"]);
    assert_eq!(
        Document::revisions()
            .key(&documents[2])
            .expect("a whole key")
            .to_string(),
        format!("(\"{globex}\", 1)")
    );

    let revised = Document::query()
        .filter(Document::revisions().exists())
        .order_by(Document::id.asc())
        .get()
        .await?;
    assert_eq!(
        revised
            .iter()
            .map(|document| document.title.as_str())
            .collect::<Vec<_>>(),
        ["Contract", "Memo"]
    );
    let counts = Document::revisions().count_for(&documents).await?;
    assert_eq!(counts.get(&documents[0]), 2);
    let created = Document::revisions()
        .create(&documents[1])
        .summary("paid")
        .await?;
    assert_eq!((created.tenant_id, created.document_number), (acme, 2));
    let owner = Revision::document().get(&created).await?;
    assert_eq!(
        owner.map(|document| document.title),
        Some("Invoice".to_owned())
    );
    Ok(())
}

async fn a_key_that_holds_the_owners_primary_key() -> laravel::Result<()> {
    let seeded = seed().await?;
    let [acme, globex, initech] = &seeded.customers;
    let [a1, a2, _, a4, _] = &seeded.allocations;

    assert_eq!(
        Allocation::customer()
            .get(a1)
            .await?
            .map(|customer| customer.id),
        Some(acme.id)
    );
    // `customer_id` is NULL, and `customers.id` can't be, so the NULL matches nothing.
    assert!(Allocation::customer().get(a2).await?.is_none());
    let owners = Allocation::customer().load(&seeded.allocations).await?;
    assert_eq!(owners.get(a4).map(|customer| customer.id), Some(globex.id));
    assert_eq!(owners.len(), 2);

    let allocations = Customer::allocations().load(&seeded.customers).await?;
    assert_eq!(
        allocations
            .get(acme)
            .iter()
            .map(|allocation| allocation.id)
            .collect::<Vec<_>>(),
        [a1.id]
    );
    assert!(allocations.get(initech).is_empty());

    // A create through the relation copies the customer's key into a nullable column.
    let created = Customer::allocations().create(initech).label("a6").await?;
    assert_eq!(
        (created.customer_id, created.booking_id),
        (Some(initech.id), Some(9))
    );
    assert_eq!(
        Allocation::customer()
            .get(&created)
            .await?
            .map(|customer| customer.id),
        Some(initech.id)
    );
    Ok(())
}

async fn existence_conditions_filter_parents() -> laravel::Result<()> {
    let seeded = seed().await?;
    let statements = Statements::listen();

    let busy = User::query().filter(User::tasks().exists()).get().await?;
    let sent = statements.selects();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains("exists (select * from tasks where"),
        "{}",
        sent[0]
    );
    assert!(
        sent[0].contains("tasks.team_id = users.team_id and tasks.category_id = users.category_id"),
        "{}",
        sent[0]
    );
    let ids = |users: &[User]| sorted(users, |user| user.id);
    assert_eq!(
        ids(&busy),
        sorted(
            [seeded.alice(), seeded.bob(), seeded.carol(), seeded.dave()],
            |user| user.id
        )
    );
    let idle = User::query().filter(!User::tasks().exists()).get().await?;
    assert_eq!(ids(&idle), [seeded.erin().id]);
    let finished = User::query()
        .filter(User::tasks().exists_where(Task::done.eq(true)))
        .get()
        .await?;
    assert_eq!(
        ids(&finished),
        sorted([seeded.alice(), seeded.dave()], |user| user.id)
    );
    let either = User::query()
        .filter(User::tasks().exists_where(Task::title.eq("Ship")) | User::name.eq("Erin"))
        .get()
        .await?;
    assert_eq!(
        ids(&either),
        sorted([seeded.carol(), seeded.erin()], |user| user.id)
    );

    // A belongs-to relation filters its parents the same way.
    let owned = Task::query().filter(Task::user().exists()).get().await?;
    assert_eq!(task_ids(&owned), seeded.task_ids(&[1, 2, 3, 4, 6]));
    let orphans = Task::query().filter(!Task::user().exists()).get().await?;
    assert_eq!(task_ids(&orphans), seeded.task_ids(&[5]));

    // NULL matches NULL, and a key that is NULL in every column matches nothing.
    let [a1, a2, a3, a4, a5] = &seeded.allocations;
    let tracked = Allocation::query()
        .filter(Allocation::tracking_tasks().exists())
        .get()
        .await?;
    assert_eq!(
        sorted(&tracked, |row| row.id),
        sorted([a1, a2, a5], |row| row.id)
    );
    let untracked = Allocation::query()
        .filter(!Allocation::tracking_tasks().exists())
        .get()
        .await?;
    assert_eq!(
        sorted(&untracked, |row| row.id),
        sorted([a3, a4], |row| row.id)
    );
    Ok(())
}

async fn counts_filter_order_and_load() -> laravel::Result<()> {
    let seeded = seed().await?;
    let users = users().await?;
    let statements = Statements::listen();

    let busiest = User::query()
        .filter(User::tasks().count().ge(2))
        .order_by(User::id.asc())
        .get()
        .await?;
    assert_eq!(
        busiest.iter().map(|user| user.id).collect::<Vec<_>>(),
        [seeded.alice().id, seeded.dave().id]
    );
    let by_open = User::query()
        .order_by(User::tasks().count_where(Task::done.eq(false)).desc())
        .order_by(User::id.asc())
        .get()
        .await?;
    assert_eq!(by_open[0].id, seeded.alice().id);
    assert_eq!(by_open[4].id, seeded.erin().id);
    assert_eq!(statements.selects().len(), 2);

    let counts = User::tasks().count_for(&users).await?;
    let sent = statements.selects();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains("group by tasks.team_id, tasks.category_id"),
        "{}",
        sent[0]
    );
    assert_eq!(counts.get(seeded.alice()), 3);
    assert_eq!(counts.get(seeded.dave()), 3);
    assert_eq!(counts.get(seeded.bob()), 1);
    assert_eq!(counts.get(seeded.erin()), 0);
    assert_eq!(counts.into_map().len(), 3);

    let tracked = Allocation::tracking_tasks()
        .count_for(&seeded.allocations)
        .await?;
    let [a1, a2, a3, a4, a5] = &seeded.allocations;
    assert_eq!(
        [a1, a2, a3, a4, a5].map(|allocation| tracked.get(allocation)),
        [2, 1, 0, 0, 1]
    );
    Ok(())
}

async fn creating_through_the_relation_sets_every_key_column() -> laravel::Result<()> {
    let seeded = seed().await?;
    let erin = seeded.erin();

    let created = User::tasks().create(erin).title("Onboard").await?;
    assert_eq!((created.team_id, created.category_id), (3, 3));
    assert!(!created.done);

    let filled = create!(Task {
        title: "Write the report",
        done: true,
        ..User::tasks().keys(erin)
    })
    .await?;
    assert_eq!((filled.team_id, filled.category_id), (3, 3));
    let listed = create!([
        Task {
            title: "One",
            ..User::tasks().keys(seeded.bob())
        },
        Task {
            title: "Two",
            ..User::tasks().keys(seeded.bob())
        },
    ])
    .await?;
    assert!(
        listed
            .iter()
            .all(|task| (task.team_id, task.category_id) == (1, 2))
    );
    assert_eq!(User::tasks().get(erin).await?.len(), 2);
    assert_eq!(User::tasks().get(seeded.bob()).await?.len(), 3);

    // A field after the fill replaces the relation's value.
    let moved = create!(Task {
        title: "Elsewhere",
        category_id: 9,
        ..User::tasks().keys(erin)
    })
    .await?;
    assert_eq!((moved.team_id, moved.category_id), (3, 9));

    // A NULL in a nullable pair goes in as NULL, and the new row is the parent's.
    let a2 = &seeded.allocations[1];
    let tracked = Allocation::tracking_tasks()
        .create(a2)
        .note("added")
        .await?;
    assert_eq!((tracked.booking_id, tracked.vehicle_id), (Some(1), None));
    assert_eq!(Allocation::tracking_tasks().get(a2).await?.len(), 2);

    // A belongs-to relation's keys fill the child's foreign key columns.
    let owned = create!(Task {
        title: "Carol's",
        ..Task::user().keys(seeded.carol())
    })
    .await?;
    assert_eq!((owned.team_id, owned.category_id), (2, 1));

    // `row!` takes them too, for `insert` and `upsert`.
    let review = seeded.tasks[2].id;
    let written = Task::upsert(
        [
            row!(Task {
                id: review,
                title: "Reviewed",
                ..User::tasks().keys(seeded.bob())
            }),
            row!(Task {
                id: 9001,
                title: "Fresh",
                ..User::tasks().keys(seeded.bob())
            }),
        ],
        [Task::id],
        [Task::title],
    )
    .await?;
    assert!(written >= 2, "{written}");
    assert_eq!(Task::find_or_fail(review).await?.title, "Reviewed");
    let fresh = Task::find_or_fail(9001).await?;
    assert_eq!((fresh.team_id, fresh.category_id), (1, 2));
    let inserted = Task::insert([row!(Task {
        title: "Inserted",
        ..User::tasks().keys(erin)
    })])
    .await?;
    assert_eq!(inserted, 1);
    assert_eq!(User::tasks().get(erin).await?.len(), 3);

    // The README's upsert, on the unique index of (team_id, category_id, title). Its rows set
    // `done`, which it updates: MySQL takes an update's values from the inserted rows.
    let marked = Task::upsert(
        ["Reviewed", "Retired"].map(|title| {
            row!(Task {
                title,
                done: true,
                ..User::tasks().keys(seeded.bob())
            })
        }),
        (Task::team_id, Task::category_id, Task::title),
        [Task::done],
    )
    .await?;
    assert!(marked >= 2, "{marked}");
    let mut bobs: Vec<(String, bool)> = User::tasks()
        .get(seeded.bob())
        .await?
        .into_iter()
        .map(|task| (task.title, task.done))
        .collect();
    bobs.sort();
    let expected = [
        ("Fresh", false),
        ("One", false),
        ("Retired", true),
        ("Reviewed", true),
        ("Two", false),
    ];
    assert_eq!(bobs, expected.map(|(title, done)| (title.to_owned(), done)));
    Ok(())
}

async fn a_null_key_value_cannot_fill_a_column_that_holds_no_null() -> laravel::Result<()> {
    let seeded = seed().await?;
    let before = Task::query().count().await?;

    // `vehicle_id` is NULL, and `tasks.category_id` is an `i64`.
    let error = TrackingTask::tasks()
        .create(&seeded.tracking[2])
        .title("Nowhere")
        .await
        .expect_err("NULL can't go into category_id");
    assert_eq!(
        error.downcast_ref::<Error>(),
        Some(&Error::NullKey {
            relation: "tasks",
            column: "category_id"
        })
    );
    assert!(error.to_string().contains("`category_id`"), "{error}");
    assert_eq!(Task::query().count().await?, before);

    // A whole key fills them.
    let created = TrackingTask::tasks()
        .create(&seeded.tracking[4])
        .title("Somewhere")
        .await?;
    assert_eq!((created.team_id, created.category_id), (2, 3));
    Ok(())
}

async fn saving_moves_an_existing_row() -> laravel::Result<()> {
    let seeded = seed().await?;
    let mut orphan = seeded.tasks[4].clone();
    let statements = Statements::listen();

    User::tasks().save(seeded.carol(), &mut orphan).await?;
    assert_eq!((orphan.team_id, orphan.category_id), (2, 1));
    let sent = statements.take();
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert!(sent[0].starts_with("update tasks set"), "{}", sent[0]);
    let stored = Task::find_or_fail(orphan.id).await?;
    assert_eq!((stored.team_id, stored.category_id), (2, 1));
    assert_eq!(
        task_ids(&User::tasks().get(seeded.carol()).await?),
        seeded.task_ids(&[4, 5])
    );

    // Saving a row under the parent it already has writes nothing.
    let _ = statements.take();
    User::tasks().save(seeded.carol(), &mut orphan).await?;
    assert!(statements.take().is_empty());

    // `update!` takes the keys as a fill, which is what `save` does.
    update!(orphan {
        ..User::tasks().keys(seeded.erin())
    })
    .await?;
    assert_eq!((orphan.team_id, orphan.category_id), (3, 3));
    let stored = Task::find_or_fail(orphan.id).await?;
    assert_eq!((stored.team_id, stored.category_id), (3, 3));
    Ok(())
}

async fn associate_and_dissociate() -> laravel::Result<()> {
    let seeded = seed().await?;
    let statements = Statements::listen();

    let mut orphan = seeded.tasks[4].clone();
    Task::user().associate(&mut orphan, seeded.erin()).await?;
    assert_eq!((orphan.team_id, orphan.category_id), (3, 3));
    let stored = Task::find_or_fail(orphan.id).await?;
    assert_eq!((stored.team_id, stored.category_id), (3, 3));
    assert_eq!(
        Task::user().get(&stored).await?.map(|user| user.id),
        Some(seeded.erin().id)
    );

    // Dissociating sets every foreign key column to NULL.
    let mut first = seeded.tracking[0].clone();
    TrackingTask::allocation().dissociate(&mut first).await?;
    assert_eq!((first.booking_id, first.vehicle_id), (None, None));
    let stored = TrackingTask::find_or_fail(first.id).await?;
    assert_eq!((stored.booking_id, stored.vehicle_id), (None, None));
    assert!(TrackingTask::allocation().get(&stored).await?.is_none());

    // Associating gives the columns the owner's values, NULL included.
    let a2 = &seeded.allocations[1];
    TrackingTask::allocation().associate(&mut first, a2).await?;
    assert_eq!((first.booking_id, first.vehicle_id), (Some(1), None));
    assert_eq!(
        TrackingTask::allocation()
            .get(&first)
            .await?
            .map(|row| row.id),
        Some(a2.id)
    );

    // A task's key columns can't hold NULL: nothing is written.
    let _ = statements.take();
    let mut plan = seeded.tasks[0].clone();
    let error = Task::user()
        .dissociate(&mut plan)
        .await
        .expect_err("tasks.team_id isn't nullable");
    assert_eq!(
        error.downcast_ref::<Error>(),
        Some(&Error::NotNullable {
            relation: "user",
            column: "team_id"
        })
    );
    assert!(statements.take().is_empty());
    assert_eq!((plan.team_id, plan.category_id), (1, 1));
    Ok(())
}

async fn factories_set_every_key_column() -> laravel::Result<()> {
    let seeded = seed().await?;
    let erin = seeded.erin();

    let made = Task::factory()
        .count(3)
        .state(User::tasks().state_for(erin))
        .create()
        .await?;
    assert!(
        made.iter()
            .all(|task| (task.team_id, task.category_id) == (3, 3))
    );
    assert_eq!(User::tasks().get(erin).await?.len(), 3);

    let owned = Task::factory()
        .state(Task::user().state_for(seeded.bob()))
        .create()
        .await?;
    assert_eq!((owned.team_id, owned.category_id), (1, 2));

    let user = User::factory()
        .after_creating(User::tasks().creating(Task::factory().count(2)))
        .create()
        .await?;
    let tasks = User::tasks().get(&user).await?;
    assert_eq!(tasks.len(), 2);
    assert!(
        tasks
            .iter()
            .all(|task| (task.team_id, task.category_id) == (user.team_id, user.category_id))
    );
    Ok(())
}

async fn loads_take_clauses_nested_relations_and_limits() -> laravel::Result<()> {
    let seeded = seed().await?;
    let users = users().await?;
    let statements = Statements::listen();

    let tasks = User::tasks()
        .query(|query| query.filter(Task::done.eq(false)).order_by(Task::id.desc()))
        .with(Task::project)
        .limit_per_parent(1)
        .load(&users)
        .await?;
    let sent = statements.selects();
    assert_eq!(sent.len(), 2, "{sent:#?}");
    // The second is the ORM's own eager load of the tasks' projects, by their keys.
    assert!(
        sent[1].starts_with("select projects.")
            && sent[1].contains(" from projects where projects.id in ("),
        "{}",
        sent[1]
    );
    let alices = tasks.get(seeded.alice());
    assert_eq!(alices.len(), 1);
    assert_eq!(alices[0].id, seeded.tasks[5].id);
    let project: &Option<common::Project> = &alices[0].project;
    let project = project.as_ref().expect("the task has a project");
    assert_eq!(project.name, "Gemini");

    // One parent's load limits its query.
    let two = User::tasks()
        .query(|query| query.order_by(Task::id.asc()))
        .limit_per_parent(2)
        .get(seeded.alice())
        .await?;
    assert_eq!(
        two.iter().map(|task| task.id).collect::<Vec<_>>(),
        seeded.task_ids(&[1, 2])
    );
    let sent = statements.selects();
    assert!(sent[0].ends_with("limit 2"), "{}", sent[0]);
    Ok(())
}

async fn nested_responses_serialize_beside_the_parent() -> laravel::Result<()> {
    let seeded = seed().await?;
    let users = users().await?;

    let tasks = User::open_tasks()
        .query(|query| query.order_by(Task::id.asc()))
        .load(&users)
        .await?;
    let nested = tasks.nest(users.clone());
    assert_eq!(nested.len(), 5);
    assert_eq!(nested[0].name, "Alice");
    let json = serde_json::to_value(&nested)?;
    assert_eq!(json[0]["name"], "Alice");
    assert_eq!(json[0]["team_id"], 1);
    let titles: Vec<&str> = json[0]["tasks"]
        .as_array()
        .expect("the tasks are a list")
        .iter()
        .map(|task| task["title"].as_str().expect("a title"))
        .collect();
    assert_eq!(titles, ["Plan", "Test"]);
    // Dave shares Alice's key and gets the same tasks.
    assert_eq!(json[3]["tasks"], json[0]["tasks"]);
    assert_eq!(json[4]["tasks"], serde_json::json!([]));

    let latest = User::latest_task().load(&users).await?;
    let json = serde_json::to_value(latest.nest(users))?;
    assert_eq!(json[1]["latest_task"]["title"], "Review");
    assert_eq!(json[4]["latest_task"], serde_json::Value::Null);
    assert_eq!(json[4]["name"], seeded.erin().name);
    Ok(())
}

async fn definition_conditions_apply_everywhere() -> laravel::Result<()> {
    let seeded = seed().await?;
    let users = users().await?;

    let open = User::open_tasks().get(seeded.alice()).await?;
    assert_eq!(task_ids(&open), seeded.task_ids(&[1, 6]));
    let loaded = User::open_tasks().load(&users).await?;
    assert_eq!(
        task_ids(loaded.get(seeded.dave())),
        seeded.task_ids(&[1, 6])
    );
    let counts = User::open_tasks().count_for(&users).await?;
    assert_eq!(counts.get(seeded.alice()), 2);
    let scoped = Task::query()
        .scope(User::open_tasks().of(seeded.alice()))
        .count()
        .await?;
    assert_eq!(scoped, 2);

    // Bob's only task becomes done, so he no longer has open tasks.
    let mut review = seeded.tasks[2].clone();
    review.update().done(true).await?;
    let with_open = User::query()
        .filter(User::open_tasks().exists())
        .get()
        .await?;
    assert_eq!(
        sorted(&with_open, |user| user.id),
        sorted([seeded.alice(), seeded.carol(), seeded.dave()], |user| user
            .id)
    );
    let relation: CompositeHasMany<User, Task> = User::open_tasks();
    assert_eq!(
        format!("{relation:?}"),
        r#"CompositeHasMany(User::tasks)["tasks.team_id = users.team_id", "tasks.category_id = users.category_id"]"#
    );
    Ok(())
}

async fn queries_run_on_the_related_models_connection() -> laravel::Result<()> {
    let seeded = seed().await?;
    let users = users().await?;

    // The related model names a connection the application doesn't have, so its queries fail
    // there.
    let error = User::remote_tasks()
        .get(seeded.alice())
        .await
        .expect_err("the `elsewhere` connection isn't configured");
    assert!(error.to_string().contains("elsewhere"), "{error}");
    let error = User::remote_tasks()
        .load(&users)
        .await
        .expect_err("the `elsewhere` connection isn't configured");
    assert!(error.to_string().contains("elsewhere"), "{error}");
    let error = User::remote_tasks()
        .count_for(&users)
        .await
        .expect_err("the `elsewhere` connection isn't configured");
    assert!(error.to_string().contains("elsewhere"), "{error}");

    // `db::using_connection` moves a model on the default connection.
    let error = db::using_connection("nowhere", User::tasks().load(&users))
        .await
        .expect_err("the `nowhere` connection isn't configured");
    assert!(error.to_string().contains("nowhere"), "{error}");

    // On the default connection everything is where it was.
    assert_eq!(User::tasks().load(&users).await?.len(), 3);
    assert_eq!(<Task as Model>::META.table, "tasks");
    let rows = db::table("tasks")
        .filter(col("team_id").eq(1))
        .count()
        .await?;
    assert_eq!(rows, 4);
    Ok(())
}

#[laravel::test]
fn a_relation_without_columns_names_itself_when_used() {
    let relation: CompositeHasMany<User, Task> = CompositeHasMany::new("tasks");
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| relation.exists()))
        .expect_err("a relation needs a pair of columns");
    let message = panic.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(
        message.contains("`User::tasks` needs a pair of columns"),
        "{message}"
    );
}
