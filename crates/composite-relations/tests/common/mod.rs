//! Models, composite relations, seed rows and databases that the tests share.
//!
//! Every test runs on SQLite. It also runs on PostgreSQL when
//! `LARAVEL_COMPOSITE_RELATIONS_PGSQL_URL` names a database, such as
//! `postgres://composite:secret@127.0.0.1:5432/composite_tests`, on MySQL when
//! `LARAVEL_COMPOSITE_RELATIONS_MYSQL_URL` does, and on MariaDB when
//! `LARAVEL_COMPOSITE_RELATIONS_MARIADB_URL` does, such as
//! `mariadb://composite:secret@127.0.0.1:3306/composite_tests`. The user must be allowed to
//! create databases, because each test gets a copy. Without a variable, the test on that
//! database passes without doing anything.

#![allow(dead_code, missing_docs)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel_composite_relations::{CompositeBelongsTo, CompositeHasMany, CompositeHasOne};
use serde::{Deserialize, Serialize};

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

#[model]
pub struct Project {
    pub id: i64,
    pub name: String,
}

#[model]
pub struct User {
    pub id: i64,
    pub team_id: i64,
    pub category_id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
pub struct Task {
    pub id: i64,
    pub team_id: i64,
    pub category_id: i64,
    pub project_id: Option<i64>,
    pub title: String,
    #[default]
    pub done: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub project: BelongsTo<Option<Project>>,
}

/// The tasks table read through a connection that the tests never configure, to show where a
/// composite relation's queries go.
#[model(table = "tasks", connection = "elsewhere")]
pub struct RemoteTask {
    pub id: i64,
    pub team_id: i64,
    pub category_id: i64,
}

#[model]
pub struct Customer {
    pub id: i64,
    pub booking_id: i64,
    pub name: String,
}

#[model]
pub struct Allocation {
    pub id: i64,
    pub booking_id: Option<i64>,
    pub vehicle_id: Option<i64>,
    pub customer_id: Option<i64>,
    pub label: String,
}

#[model]
pub struct TrackingTask {
    pub id: i64,
    pub booking_id: Option<i64>,
    pub vehicle_id: Option<i64>,
    pub note: String,
}

#[model]
pub struct PickupPoint {
    pub id: i64,
    pub contract_number: String,
    pub pickup_index: i32,
    pub name: String,
}

#[model]
pub struct PickupTime {
    pub id: i64,
    pub contract_number: String,
    pub pickup_index: i32,
    pub days: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Region {
    Eu,
    Us,
}

#[model]
pub struct Office {
    pub id: i64,
    pub region: Region,
    pub code: i64,
    pub name: String,
}

#[model]
pub struct Desk {
    pub id: i64,
    pub region: Region,
    pub office_code: i64,
    pub label: String,
}

#[model]
pub struct Document {
    pub id: i64,
    pub tenant_id: Uuid,
    pub number: i64,
    pub title: String,
}

#[model]
pub struct Revision {
    pub id: i64,
    pub tenant_id: Uuid,
    pub document_number: i64,
    pub summary: String,
}

impl Document {
    /// A key of a UUID column and an integer column, as multi-tenant tables have them.
    pub fn revisions() -> CompositeHasMany<Document, Revision> {
        CompositeHasMany::new("revisions")
            .on(Revision::tenant_id, Document::tenant_id)
            .on(Revision::document_number, Document::number)
            .order_by(Revision::id.asc())
    }
}

impl Revision {
    pub fn document() -> CompositeBelongsTo<Revision, Document> {
        CompositeBelongsTo::new("document")
            .on(Revision::tenant_id, Document::tenant_id)
            .on(Revision::document_number, Document::number)
    }
}

impl User {
    /// The README's example: a user's tasks are the tasks of the user's team and category.
    pub fn tasks() -> CompositeHasMany<User, Task> {
        CompositeHasMany::new("tasks")
            .on(Task::team_id, User::team_id)
            .on(Task::category_id, User::category_id)
    }

    /// The tasks that aren't done: a condition in the definition.
    pub fn open_tasks() -> CompositeHasMany<User, Task> {
        Self::tasks().filter(Task::done.eq(false))
    }

    /// The task with the highest key.
    pub fn latest_task() -> CompositeHasOne<User, Task> {
        CompositeHasOne::new("latest_task")
            .on(Task::team_id, User::team_id)
            .on(Task::category_id, User::category_id)
            .order_by(Task::id.desc())
    }

    /// The tasks of a model on a connection the tests don't configure.
    pub fn remote_tasks() -> CompositeHasMany<User, RemoteTask> {
        CompositeHasMany::new("remote_tasks")
            .on(RemoteTask::team_id, User::team_id)
            .on(RemoteTask::category_id, User::category_id)
    }
}

impl Task {
    /// The user of the task's team and category. Two users can share a key, so the relation
    /// orders by key to pick the same one every time.
    pub fn user() -> CompositeBelongsTo<Task, User> {
        CompositeBelongsTo::new("user")
            .on(Task::team_id, User::team_id)
            .on(Task::category_id, User::category_id)
            .order_by(User::id.asc())
    }
}

impl Allocation {
    /// Both sides nullable, as the PHP package's tests have them.
    pub fn tracking_tasks() -> CompositeHasMany<Allocation, TrackingTask> {
        CompositeHasMany::new("tracking_tasks")
            .on(TrackingTask::booking_id, Allocation::booking_id)
            .on(TrackingTask::vehicle_id, Allocation::vehicle_id)
            .order_by(TrackingTask::id.asc())
    }

    /// The same relation with SQL's NULL rules.
    pub fn strict_tracking_tasks() -> CompositeHasMany<Allocation, TrackingTask> {
        Self::tracking_tasks().nulls_never_match()
    }

    /// A key that includes the related model's primary key: `(customer_id, booking_id)` holds
    /// `(id, booking_id)`.
    pub fn customer() -> CompositeBelongsTo<Allocation, Customer> {
        CompositeBelongsTo::new("customer")
            .on(Allocation::customer_id, Customer::id)
            .on(Allocation::booking_id, Customer::booking_id)
    }
}

impl Customer {
    pub fn allocations() -> CompositeHasMany<Customer, Allocation> {
        CompositeHasMany::new("allocations")
            .on(Allocation::customer_id, Customer::id)
            .on(Allocation::booking_id, Customer::booking_id)
    }
}

impl TrackingTask {
    pub fn allocation() -> CompositeBelongsTo<TrackingTask, Allocation> {
        CompositeBelongsTo::new("allocation")
            .on(TrackingTask::booking_id, Allocation::booking_id)
            .on(TrackingTask::vehicle_id, Allocation::vehicle_id)
    }

    /// A self-relation, as the PHP package's `subTasks`: the tracking tasks with the same key,
    /// this one included.
    pub fn sub_tasks() -> CompositeHasMany<TrackingTask, TrackingTask> {
        CompositeHasMany::new("sub_tasks")
            .on(TrackingTask::booking_id, TrackingTask::booking_id)
            .on(TrackingTask::vehicle_id, TrackingTask::vehicle_id)
            .order_by(TrackingTask::id.asc())
    }

    /// Nullable values going into columns that aren't: a create from a key with a NULL fails.
    pub fn tasks() -> CompositeHasMany<TrackingTask, Task> {
        CompositeHasMany::new("tasks")
            .on(Task::team_id, TrackingTask::booking_id)
            .on(Task::category_id, TrackingTask::vehicle_id)
    }
}

impl PickupPoint {
    /// A key of a text column and an integer column.
    pub fn pickup_times() -> CompositeHasMany<PickupPoint, PickupTime> {
        CompositeHasMany::new("pickup_times")
            .on(PickupTime::contract_number, PickupPoint::contract_number)
            .on(PickupTime::pickup_index, PickupPoint::pickup_index)
            .order_by(PickupTime::id.asc())
    }
}

impl PickupTime {
    pub fn pickup_point() -> CompositeBelongsTo<PickupTime, PickupPoint> {
        CompositeBelongsTo::new("pickup_point")
            .on(PickupTime::contract_number, PickupPoint::contract_number)
            .on(PickupTime::pickup_index, PickupPoint::pickup_index)
    }
}

impl Office {
    /// A key of an enum column and an integer column, with other column names on each side.
    pub fn desks() -> CompositeHasMany<Office, Desk> {
        CompositeHasMany::new("desks")
            .on(Desk::region, Office::region)
            .on(Desk::office_code, Office::code)
            .order_by(Desk::id.asc())
    }
}

#[factory(User)]
pub struct UserFactory;

impl UserFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
        create!(User {
            team_id: fake.number(500..600_i64),
            category_id: fake.number(500..600_i64),
            name: fake.name(),
        })
    }
}

#[factory(Task)]
pub struct TaskFactory;

impl TaskFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Task> {
        create!(Task {
            team_id: 0,
            category_id: 0,
            title: fake.sentence(),
        })
    }
}

/// The rows every test starts from, with the keys the database gave them.
pub struct Seeded {
    pub projects: [Project; 2],
    /// Alice (1, 1), Bob (1, 2), Carol (2, 1), Dave (1, 1) like Alice, Erin (3, 3) without tasks.
    pub users: [User; 5],
    /// Plan (1, 1), Build (1, 1, done), Review (1, 2), Ship (2, 1), Orphan (2, 2), Test (1, 1).
    pub tasks: [Task; 6],
    /// c1 booking 1, c2 booking 2, c3 booking 9.
    pub customers: [Customer; 3],
    /// a1 (1, 1, c1), a2 (1, NULL), a3 (NULL, NULL), a4 (2, 2, c2), a5 (NULL, 5).
    pub allocations: [Allocation; 5],
    /// first (1, 1), second (1, 1), no vehicle (1, NULL), nothing (NULL, NULL), other (2, 3),
    /// vehicle only (NULL, 5).
    pub tracking: [TrackingTask; 6],
    /// AAA/1, AAA/2, BBB/1.
    pub points: [PickupPoint; 3],
    /// mon and tue at AAA/1, wed at AAA/2, thu at BBB/2.
    pub times: [PickupTime; 4],
    /// eu/10, us/10, eu/20.
    pub offices: [Office; 3],
    /// A eu/10, B us/10, C eu/10, D us/20.
    pub desks: [Desk; 4],
}

impl Seeded {
    pub fn alice(&self) -> &User {
        &self.users[0]
    }

    pub fn bob(&self) -> &User {
        &self.users[1]
    }

    pub fn carol(&self) -> &User {
        &self.users[2]
    }

    pub fn dave(&self) -> &User {
        &self.users[3]
    }

    pub fn erin(&self) -> &User {
        &self.users[4]
    }

    /// The keys of `tasks`, by their positions in [`Seeded::tasks`] counted from 1.
    pub fn task_ids(&self, positions: &[usize]) -> Vec<i64> {
        positions
            .iter()
            .map(|position| self.tasks[position - 1].id)
            .collect()
    }

    /// The keys of tracking tasks, by their positions counted from 1.
    pub fn tracking_ids(&self, positions: &[usize]) -> Vec<i64> {
        positions
            .iter()
            .map(|position| self.tracking[position - 1].id)
            .collect()
    }
}

async fn user(name: &str, team: i64, category: i64) -> laravel::Result<User> {
    User::create()
        .name(name)
        .team_id(team)
        .category_id(category)
        .await
}

async fn task(
    title: &str,
    team: i64,
    category: i64,
    project: &Project,
    done: bool,
) -> laravel::Result<Task> {
    Task::create()
        .title(title)
        .team_id(team)
        .category_id(category)
        .project_id(project.id)
        .done(done)
        .await
}

async fn allocation(
    label: &str,
    booking: Option<i64>,
    vehicle: Option<i64>,
    customer: Option<&Customer>,
) -> laravel::Result<Allocation> {
    Allocation::create()
        .label(label)
        .booking_id(booking)
        .vehicle_id(vehicle)
        .customer_id(customer.map(|customer| customer.id))
        .await
}

async fn tracking(
    note: &str,
    booking: Option<i64>,
    vehicle: Option<i64>,
) -> laravel::Result<TrackingTask> {
    TrackingTask::create()
        .note(note)
        .booking_id(booking)
        .vehicle_id(vehicle)
        .await
}

/// Writes the rows the tests read.
pub async fn seed() -> laravel::Result<Seeded> {
    let projects = [
        Project::create().name("Apollo").await?,
        Project::create().name("Gemini").await?,
    ];
    let users = [
        user("Alice", 1, 1).await?,
        user("Bob", 1, 2).await?,
        user("Carol", 2, 1).await?,
        user("Dave", 1, 1).await?,
        user("Erin", 3, 3).await?,
    ];
    let tasks = [
        task("Plan", 1, 1, &projects[0], false).await?,
        task("Build", 1, 1, &projects[0], true).await?,
        task("Review", 1, 2, &projects[1], false).await?,
        task("Ship", 2, 1, &projects[1], false).await?,
        task("Orphan", 2, 2, &projects[0], false).await?,
        task("Test", 1, 1, &projects[1], false).await?,
    ];
    let customers = [
        Customer::create().booking_id(1).name("Acme").await?,
        Customer::create().booking_id(2).name("Globex").await?,
        Customer::create().booking_id(9).name("Initech").await?,
    ];
    let allocations = [
        allocation("a1", Some(1), Some(1), Some(&customers[0])).await?,
        allocation("a2", Some(1), None, None).await?,
        allocation("a3", None, None, None).await?,
        allocation("a4", Some(2), Some(2), Some(&customers[1])).await?,
        allocation("a5", None, Some(5), None).await?,
    ];
    let tracking = [
        tracking("first", Some(1), Some(1)).await?,
        tracking("second", Some(1), Some(1)).await?,
        tracking("no vehicle", Some(1), None).await?,
        tracking("nothing", None, None).await?,
        tracking("other", Some(2), Some(3)).await?,
        tracking("vehicle only", None, Some(5)).await?,
    ];
    let points = [
        PickupPoint::create()
            .contract_number("AAA")
            .pickup_index(1)
            .name("Depot")
            .await?,
        PickupPoint::create()
            .contract_number("AAA")
            .pickup_index(2)
            .name("Harbour")
            .await?,
        PickupPoint::create()
            .contract_number("BBB")
            .pickup_index(1)
            .name("Station")
            .await?,
    ];
    let mut times = Vec::new();
    for (contract, index, days) in [
        ("AAA", 1, "mon"),
        ("AAA", 1, "tue"),
        ("AAA", 2, "wed"),
        ("BBB", 2, "thu"),
    ] {
        times.push(
            PickupTime::create()
                .contract_number(contract)
                .pickup_index(index)
                .days(days)
                .await?,
        );
    }
    let offices = [
        Office::create()
            .region(Region::Eu)
            .code(10)
            .name("Dublin")
            .await?,
        Office::create()
            .region(Region::Us)
            .code(10)
            .name("Boston")
            .await?,
        Office::create()
            .region(Region::Eu)
            .code(20)
            .name("Berlin")
            .await?,
    ];
    let mut desks = Vec::new();
    for (region, code, label) in [
        (Region::Eu, 10, "A"),
        (Region::Us, 10, "B"),
        (Region::Eu, 10, "C"),
        (Region::Us, 20, "D"),
    ] {
        desks.push(
            Desk::create()
                .region(region)
                .office_code(code)
                .label(label)
                .await?,
        );
    }

    Ok(Seeded {
        projects,
        users,
        tasks,
        customers,
        allocations,
        tracking,
        points,
        times: times.try_into().expect("four pickup times"),
        offices,
        desks: desks.try_into().expect("four desks"),
    })
}

/// A database the tests run on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Sqlite,
    Postgres,
    MySql,
    MariaDb,
}

impl Backend {
    /// The database's URL, or `None` when the tests don't run on it.
    fn url(self) -> Option<String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);

        let variable = match self {
            // A file for each test, so that tests don't wait on each other's write locks.
            Self::Sqlite => {
                return Some(format!(
                    "sqlite://{}/composite-relations-{}-{}.sqlite?mode=rwc",
                    env!("CARGO_TARGET_TMPDIR"),
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::SeqCst)
                ));
            }
            Self::Postgres => "LARAVEL_COMPOSITE_RELATIONS_PGSQL_URL",
            Self::MySql => "LARAVEL_COMPOSITE_RELATIONS_MYSQL_URL",
            Self::MariaDb => "LARAVEL_COMPOSITE_RELATIONS_MARIADB_URL",
        };
        std::env::var(variable).ok().filter(|url| !url.is_empty())
    }

    const fn connection(self) -> &'static str {
        match self {
            Self::Sqlite => "sqlite",
            Self::Postgres => "pgsql",
            Self::MySql => "mysql",
            Self::MariaDb => "mariadb",
        }
    }

    /// An application on this database, refreshed with the test migrations, or `None` when the
    /// tests don't run on it.
    pub fn app(self) -> Option<Application> {
        Some(self.configure(&self.url()?).create())
    }

    fn configure(self, url: &str) -> ApplicationBuilder {
        Application::configure()
            .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
            .with_env("DB_CONNECTION", self.connection())
            .with_env("DATABASE_URL", url)
            .with_migrations(migrations())
            .refresh_database()
    }
}

/// The statements the application runs, as `db::listen` sees them.
#[derive(Clone, Default)]
pub struct Statements(Arc<Mutex<Vec<String>>>);

impl Statements {
    /// Starts listening. Call it once in a test, inside the application.
    pub fn listen() -> Self {
        let statements = Self::default();
        let log = Arc::clone(&statements.0);
        db::listen(move |query| {
            log.lock()
                .expect("the log isn't poisoned")
                .push(query.sql.clone());
        });
        statements
    }

    /// The statements seen since the last `take`, without quotes and in lowercase, so that the
    /// four databases' quoting reads alike. Transaction statements are left out.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().expect("the log isn't poisoned"))
            .into_iter()
            .map(|sql| sql.replace(['"', '`'], "").to_lowercase())
            .filter(|sql| {
                !matches!(
                    sql.split_whitespace().next(),
                    Some("begin" | "commit" | "rollback" | "savepoint" | "release" | "start")
                )
            })
            .collect()
    }

    /// The `select` statements seen since the last `take`, as [`take`](Self::take) gives them.
    pub fn selects(&self) -> Vec<String> {
        self.take()
            .into_iter()
            .filter(|sql| sql.starts_with("select"))
            .collect()
    }
}

/// The number of placeholders in `sql`, `?` or `$n`.
pub fn placeholders(sql: &str) -> usize {
    sql.matches('?').count() + sql.matches('$').count()
}

/// The keys of `models`, sorted.
pub fn sorted<'a, M: 'a>(
    models: impl IntoIterator<Item = &'a M>,
    key: impl Fn(&M) -> i64,
) -> Vec<i64> {
    let mut keys: Vec<i64> = models.into_iter().map(key).collect();
    keys.sort_unstable();
    keys
}
