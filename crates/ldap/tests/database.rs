//! Directory users kept in the application's database: synchronized when they sign in,
//! imported in bulk, and let in with their stored password while the directory is down.

use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::auth::{Auth, Authenticatable, RememberToken, TwoFactor, TwoFactorCredentials};
use laravel::crypt::Encrypted;
use laravel::foundation::ApplicationBuilder;
use laravel::hash::{Password, PasswordHash};
use laravel::model::{self, create, model, update};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::ValidRequest;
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
    #[serde(skip)]
    two_factor: Option<Encrypted<TwoFactorCredentials>>,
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

        let mut user =
            User::update_or_create(User::guid.eq(guid), create!(User { name, email, .. })).await?;

        // Keep a hash of the password, for signing in while the directory is down. Laravel signs
        // a user out of their other devices when their hash changes, so the hash stays while it
        // fits the password.
        if let Some(password) = password {
            let fits = match &user.password {
                Some(hash) => laravel::hash::check(password, hash).await,
                None => false,
            };
            if !fits {
                update!(user { password }).await?;
            }
        }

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

/// The README's handler that counts attempts, as Laravel's own `attempt` does by itself.
async fn limited_login(auth: Auth<User>, form: ValidRequest<Login>) -> laravel::Result<String> {
    let key = format!(
        "ldap-login:{}|{}",
        form.email.trim().to_lowercase(),
        form.request().ip_network()
    );
    rate_limit::attempt(&key, Limit::per_minute(5)).await??;

    let user = laravel_ldap::attempt(&auth, &form.email, &form.password).await?;
    rate_limit::clear(&key).await?;

    Ok(format!("Welcome, {}", user.name))
}

async fn whoami(auth: Auth<User>) -> laravel::Result<String> {
    Ok(match auth.user().await? {
        Some(user) => user.name,
        None => "nobody".to_owned(),
    })
}

#[laravel::auth::page(two_factor_challenge)]
async fn show_challenge(two_factor: TwoFactor<User>) -> laravel::Result<String> {
    Ok(match two_factor.challenged_user().await? {
        Some(user) => format!("A code for {}, please", user.name),
        None => "Nobody is signing in".to_owned(),
    })
}

#[laravel::input]
#[validate(anyone)]
struct Challenge {
    #[validate(required)]
    code: Password,
}

async fn challenge(two_factor: TwoFactor<User>, form: Valid<Challenge>) -> laravel::Result<String> {
    let user = two_factor.challenge(&form.code).await?;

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
            // For the challenge page, which is marked in this crate and not in one named `app`.
            auth.discover(env!("CARGO_CRATE_NAME"));
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.post("/login", login);
                route.post("/strict-login", strict_login);
                route.post("/limited-login", limited_login);
                route.get("/whoami", whoami);
                route.get("/two-factor-challenge", show_challenge);
                route.post("/two-factor-challenge", challenge);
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

/// Laravel Rust 0.6 brought two-factor authentication, which its own `attempt` asks for.
#[laravel::test(app = create)]
async fn a_user_with_a_second_factor_is_asked_for_the_code(
    app: Application,
) -> laravel::Result<()> {
    let _directory = laravel_ldap::fake();
    let mut ldap = directory_user("jdoe", "John Doe").await?;
    ldap.refresh().await?;
    let credentials = TwoFactorCredentials::generate()?;
    let user = create!(User {
        name: "John Doe",
        email: "jdoe@example.com",
        guid: ldap.guid(),
        two_factor: &credentials,
    })
    .await?;
    assert!(user.has_two_factor());

    // The directory accepts the password, and nobody is signed in yet.
    let response = app
        .post("/strict-login")
        .form([("email", "jdoe@example.com"), ("password", "jdoe-password")])
        .await;
    response
        .assert_redirect_to("/two-factor-challenge")
        .assert_guest();
    app.get("/two-factor-challenge")
        .with_cookies_from(&response)
        .await
        .assert_see("A code for John Doe, please");

    // Signing in kept the second factor, and the code finishes it.
    let kept = User::find_or_fail(user.id).await?;
    assert!(kept.has_two_factor(), "from_ldap leaves the second factor");
    app.post("/two-factor-challenge")
        .with_cookies_from(&response)
        .form([("code", credentials.current_code())])
        .await
        .assert_see("Welcome, John Doe")
        .assert_authenticated_as(&user);

    // A JSON client is told so, as by Laravel's own `attempt`.
    app.post("/strict-login")
        .json(serde_json::json!({"email": "jdoe@example.com", "password": "jdoe-password"}))
        .await
        .assert_json(serde_json::json!({"two_factor": true}))
        .assert_guest();

    // A wrong password never reaches the challenge.
    app.post("/strict-login")
        .form([("email", "jdoe@example.com"), ("password", "wrong")])
        .await
        .assert_invalid(&["email"])
        .assert_guest();

    // A user without a second factor signs in at once, as before.
    directory_user("asmith", "Anna Smith").await?;
    app.post("/strict-login")
        .form([
            ("email", "asmith@example.com"),
            ("password", "asmith-password"),
        ])
        .await
        .assert_ok()
        .assert_see("Welcome, Anna Smith");

    Ok(())
}

/// Laravel signs a session out when its user's password hash changes.
#[laravel::test(app = create)]
async fn signing_in_again_leaves_the_other_devices_signed_in(
    app: Application,
) -> laravel::Result<()> {
    let _directory = laravel_ldap::fake();
    directory_user("jdoe", "John Doe").await?;

    let laptop = app
        .post("/strict-login")
        .form([("email", "jdoe@example.com"), ("password", "jdoe-password")])
        .await;
    laptop.assert_ok();
    let phone = app
        .post("/strict-login")
        .form([("email", "jdoe@example.com"), ("password", "jdoe-password")])
        .await;
    phone.assert_ok();

    app.get("/whoami")
        .with_cookies_from(&phone)
        .await
        .assert_see("John Doe");
    app.get("/whoami")
        .with_cookies_from(&laptop)
        .await
        .assert_see("John Doe");

    Ok(())
}

/// The README's way to count attempts, which `laravel_ldap::attempt` doesn't do by itself.
#[laravel::test(app = create)]
async fn the_readmes_handler_limits_each_login(app: Application) -> laravel::Result<()> {
    let _directory = laravel_ldap::fake();
    directory_user("jdoe", "John Doe").await?;
    directory_user("asmith", "Anna Smith").await?;

    for _ in 0..5 {
        app.post("/limited-login")
            .form([("email", "jdoe@example.com"), ("password", "wrong")])
            .await
            .assert_invalid(&["email"]);
    }
    // The sixth attempt of the minute is turned away before the directory is asked, even with
    // the right password, and in whatever case the login is written.
    app.post("/limited-login")
        .form([("email", "JDoe@example.com"), ("password", "jdoe-password")])
        .await
        .assert_status(429);

    // Another login has attempts of its own, and the right password clears its count.
    for _ in 0..7 {
        app.post("/limited-login")
            .form([
                ("email", "asmith@example.com"),
                ("password", "asmith-password"),
            ])
            .await
            .assert_ok()
            .assert_see("Welcome, Anna Smith");
    }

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
