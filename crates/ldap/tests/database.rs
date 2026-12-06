//! Directory users kept in the application's database: synchronized when they sign in,
//! imported in bulk, and let in with their stored password while the directory is down.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::auth::{Auth, Authenticatable, RememberToken};
use laravel::foundation::ApplicationBuilder;
use laravel::hash::{Password, PasswordHash};
use laravel::model::{self, create, model};
use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_ldap::{LdapAuthenticatable, LdapServiceProvider, Model, openldap};

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

/// The application's users.
#[model]
#[derive(Authenticatable)]
struct User {
    id: i64,
    name: String,
    email: String,
    guid: Option<String>,
    #[serde(skip)]
    password: Option<PasswordHash>,
    #[serde(skip)]
    remember_token: Option<RememberToken>,
    created_at: Timestamp,
    updated_at: Timestamp,
}

impl LdapAuthenticatable for User {
    type Model = openldap::User;

    async fn from_ldap(
        ldap: openldap::User,
        password: Option<&Password>,
    ) -> laravel::Result<Option<Self>> {
        let Some(guid) = ldap.guid() else {
            return Ok(None);
        };
        let name = ldap.display_name();
        let email = ldap.email().unwrap_or_default().to_owned();

        let user = match password {
            // Keep a hash of the password, for signing in while the directory is down.
            Some(password) => {
                User::update_or_create(
                    User::guid.eq(guid),
                    create!(User {
                        name,
                        email,
                        password,
                        ..
                    }),
                )
                .await?
            }
            None => {
                User::update_or_create(User::guid.eq(guid), create!(User { name, email, .. }))
                    .await?
            }
        };

        Ok(Some(user))
    }
}

#[laravel::input]
#[validate(anyone)]
struct Login {
    #[validate(required)]
    email: String,
    #[validate(required)]
    password: Password,
}

async fn login(auth: Auth<User>, form: Valid<Login>) -> laravel::Result<String> {
    let user = laravel_ldap::attempt(&auth, &form.email, &form.password)
        .fallback(true)
        .await?;

    Ok(format!("Welcome, {}", user.name))
}

async fn strict_login(auth: Auth<User>, form: Valid<Login>) -> laravel::Result<String> {
    let user = laravel_ldap::attempt(&auth, &form.email, &form.password).await?;

    Ok(format!("Welcome, {}", user.name))
}

/// A database file that no other test of this run uses.
fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    format!(
        "sqlite://{}/ldap-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_migrations(migrations())
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_envs([
            ("LDAP_HOST", "ldap.example.com"),
            ("LDAP_BASE_DN", "dc=example,dc=com"),
            ("LDAP_USERNAME", "cn=admin,dc=example,dc=com"),
            ("LDAP_PASSWORD", "secret"),
        ])
        .with_providers(|providers| {
            providers.add(LdapServiceProvider);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.post("/login", login);
                route.post("/strict-login", strict_login);
            });
        })
        .refresh_database()
}

fn create() -> Application {
    configure().create()
}

async fn directory_user(uid: &str, name: &str) -> laravel::Result<openldap::User> {
    Ok(openldap::User::create(
        format!("uid={uid},{{base}}"),
        [
            ("cn", name.to_owned()),
            ("sn", name.split(' ').next_back().unwrap_or(name).to_owned()),
            ("mail", format!("{uid}@example.com")),
            ("userPassword", format!("{uid}-password")),
        ],
    )
    .await?)
}

#[laravel::test(app = create)]
async fn a_directory_user_is_kept_in_the_database_when_they_sign_in(
    app: Application,
) -> laravel::Result<()> {
    let _directory = laravel_ldap::fake();
    let mut ldap = directory_user("jdoe", "John Doe").await?;
    ldap.refresh().await?;
    let guid = ldap.guid().expect("an entryUUID");

    let response = app
        .post("/login")
        .form([("email", "jdoe@example.com"), ("password", "jdoe-password")])
        .await;
    response.assert_ok().assert_see("Welcome, John Doe");

    let user = User::first_where(User::guid.eq(guid.clone()))
        .await?
        .expect("kept in the database");
    assert_eq!(user.email, "jdoe@example.com");
    assert!(user.password.is_some(), "the password's hash is kept");
    response.assert_authenticated_as(&user);

    // A change in the directory reaches the database at the next sign-in.
    ldap.set("cn", "Johnny Doe");
    ldap.save().await?;
    app.post("/login")
        .form([("email", "jdoe@example.com"), ("password", "jdoe-password")])
        .await
        .assert_see("Welcome, Johnny Doe");
    assert_eq!(User::query().count().await?, 1);
    let user = User::first_where(User::guid.eq(guid))
        .await?
        .expect("the same user");
    assert_eq!(user.name, "Johnny Doe");

    // A wrong password changes nothing and signs nobody in.
    app.post("/login")
        .form([("email", "jdoe@example.com"), ("password", "wrong")])
        .await
        .assert_invalid(&["email"])
        .assert_guest();

    Ok(())
}

#[laravel::test(app = create)]
async fn import_brings_every_directory_user_in(_app: Application) -> laravel::Result<()> {
    let _directory = laravel_ldap::fake();
    for (uid, name) in [
        ("jdoe", "John Doe"),
        ("asmith", "Anna Smith"),
        ("cjones", "Carl Jones"),
    ] {
        directory_user(uid, name).await?;
    }

    assert_eq!(laravel_ldap::import::<User>().await?, 3);
    assert_eq!(User::query().count().await?, 3);
    let anna = User::first_where(User::email.eq("asmith@example.com"))
        .await?
        .expect("imported");
    assert_eq!(anna.name, "Anna Smith");
    assert!(anna.password.is_none(), "an import has no password to keep");

    // Importing again updates the same rows.
    assert_eq!(laravel_ldap::import::<User>().await?, 3);
    assert_eq!(User::query().count().await?, 3);

    Ok(())
}

fn create_while_the_directory_is_down() -> Application {
    configure()
        .with_envs([
            ("LDAP_HOST", "127.0.0.1"),
            ("LDAP_PORT", "9"),
            ("LDAP_TIMEOUT", "2"),
        ])
        .create()
}

#[laravel::test(app = create_while_the_directory_is_down)]
async fn the_stored_password_lets_them_in_while_the_directory_is_down(
    app: Application,
) -> laravel::Result<()> {
    let user = create!(User {
        name: "John Doe",
        email: "jdoe@example.com",
        guid: Some("b4cf4328-8602-1041-8a35-f38c165daae1".to_owned()),
        password: Password::from("jdoe-password"),
    })
    .await?;

    app.post("/login")
        .form([("email", "jdoe@example.com"), ("password", "jdoe-password")])
        .await
        .assert_ok()
        .assert_authenticated_as(&user);

    app.post("/login")
        .form([("email", "jdoe@example.com"), ("password", "wrong")])
        .await
        .assert_invalid(&["email"]);

    // Without the fallback, a directory that can't be reached is a server error.
    app.post("/strict-login")
        .form([("email", "jdoe@example.com"), ("password", "jdoe-password")])
        .await
        .assert_server_error();

    Ok(())
}

#[test]
fn the_directory_user_type_is_the_model_users_sign_in_as() {
    fn model_of<U: LdapAuthenticatable>() -> &'static str {
        std::any::type_name::<U::Model>()
    }

    assert!(model_of::<User>().ends_with("openldap::User"));
    assert_eq!(openldap::User::guid_key(), "entryUUID");
}
