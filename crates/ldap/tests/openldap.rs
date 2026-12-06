//! The crate against a real OpenLDAP server.
//!
//! These tests run when `LARAVEL_LDAP_OPENLDAP` names a server as `host:port`, set up with
//! `tests/openldap/slapd.conf` and loaded with `tests/openldap/seed.ldif`: `dc=example,dc=com`
//! with people, nested groups, the memberof overlay and a reader account that sees at most five
//! entries per search unless it pages. `LARAVEL_LDAP_OPENLDAP_TLS_PORT` and
//! `LARAVEL_LDAP_OPENLDAP_CA` add the LDAPS and StartTLS tests, and
//! `LARAVEL_LDAP_OPENLDAP_OTHER_CA` a CA that didn't sign the server's certificate. Without
//! them, every test passes without doing anything. The tests clean up the entries they add.

use laravel::auth::{Auth, Authenticated};
use laravel::hash::Password;
use laravel::prelude::*;
use laravel::stream::TryStreamExt;
use laravel::testing::prelude::*;
use laravel_ldap::openldap::{Group, OrganizationalUnit, User};
use laravel_ldap::{Entry, Error, LdapServiceProvider, LdapUsers, Model, attr};
use serde_json::json;

struct Server {
    host: String,
    port: String,
    tls_port: Option<String>,
    ca: Option<String>,
    other_ca: Option<String>,
}

fn server() -> Option<Server> {
    let address = std::env::var("LARAVEL_LDAP_OPENLDAP").ok()?;
    let (host, port) = address.rsplit_once(':')?;

    Some(Server {
        host: host.to_owned(),
        port: port.to_owned(),
        tls_port: std::env::var("LARAVEL_LDAP_OPENLDAP_TLS_PORT").ok(),
        ca: std::env::var("LARAVEL_LDAP_OPENLDAP_CA").ok(),
        other_ca: std::env::var("LARAVEL_LDAP_OPENLDAP_OTHER_CA").ok(),
    })
}

/// A name no other run uses, for entries a test makes and removes.
fn unique(prefix: &str) -> String {
    format!(
        "{prefix}-{}",
        &laravel::str::uuid().simple().to_string()[..8]
    )
}

#[laravel::input]
#[validate(anyone)]
struct Login {
    #[validate(required)]
    username: String,
    #[validate(required)]
    password: Password,
}

async fn login(auth: Auth<User>, form: Valid<Login>) -> laravel::Result<String> {
    let user = laravel_ldap::attempt(&auth, &form.username, &form.password).await?;

    Ok(format!("Welcome, {}", user.display_name()))
}

async fn me(Authenticated(user): Authenticated<User>) -> Json<serde_json::Value> {
    Json(
        json!({ "dn": user.dn(), "groups": user.all_groups().await.map(|groups| groups.len()).unwrap_or(0) }),
    )
}

/// An application on the server, as the admin, plus these variables.
fn application(vars: &[(&str, &str)]) -> Option<Application> {
    let server = server()?;
    let mut builder = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("LDAP_HOST", server.host.as_str()),
            ("LDAP_PORT", server.port.as_str()),
            ("LDAP_BASE_DN", "dc=example,dc=com"),
            ("LDAP_USERNAME", "cn=admin,dc=example,dc=com"),
            ("LDAP_PASSWORD", "secret"),
            ("LDAP_LOGIN_ATTRIBUTE", "uid"),
            ("LDAP_LOGIN_FIELD", "username"),
        ]);
    for (key, value) in vars {
        builder = builder.with_env(*key, *value);
    }

    Some(
        builder
            .with_providers(|providers| {
                providers.add(LdapServiceProvider);
            })
            .with_auth(|auth, _| {
                auth.session::<LdapUsers<User>>();
            })
            .with_routing(|routing, _| {
                routing.web(|route| {
                    route.post("/login", login);
                    route.get("/me", me);
                });
            })
            .create(),
    )
}

fn names<M: Model>(models: &[M]) -> Vec<String> {
    models.iter().map(|model| model.entry().name()).collect()
}

#[laravel::test]
async fn the_test_command_binds_over_plain_ldap() {
    let Some(app) = application(&[]) else { return };

    app.command("ldap:test")
        .await
        .assert_successful()
        .assert_output_contains("Successfully connected.");
}

#[laravel::test]
async fn a_wrong_account_password_fails_the_bind() {
    let Some(app) = application(&[("LDAP_PASSWORD", "wrong")]) else {
        return;
    };

    app.command("ldap:test")
        .await
        .assert_exit_code(1)
        .assert_output_contains("invalidCredentials (49)");

    app.scope(async || {
        let error = User::all().await.expect_err("the bind fails");
        assert!(
            matches!(error, Error::BindFailed { code: 49, .. }),
            "{error}"
        );
    })
    .await;
}

#[laravel::test]
async fn starttls_and_ldaps_check_the_certificate() -> laravel::Result<()> {
    let Some(server) = server() else {
        return Ok(());
    };
    let (Some(tls_port), Some(ca)) = (server.tls_port.clone(), server.ca.clone()) else {
        return Ok(());
    };

    for vars in [
        vec![("LDAP_STARTTLS", "true"), ("LDAP_TLS_CA_CERT", ca.as_str())],
        vec![
            ("LDAP_TLS", "true"),
            ("LDAP_PORT", tls_port.as_str()),
            ("LDAP_TLS_CA_CERT", ca.as_str()),
        ],
    ] {
        let app = application(&vars).expect("a server");
        app.scope(async || -> laravel::Result<()> {
            let root = laravel_ldap::default_connection()?.root_dse().await?;
            assert!(root.has_value("namingContexts", "dc=example,dc=com"));
            assert!(User::find_by("uid", "jdoe").await?.is_some());
            Ok(())
        })
        .await?;
    }

    let Some(other) = server.other_ca.as_deref() else {
        return Ok(());
    };
    for vars in [
        vec![("LDAP_STARTTLS", "true"), ("LDAP_TLS_CA_CERT", other)],
        vec![
            ("LDAP_TLS", "true"),
            ("LDAP_PORT", tls_port.as_str()),
            ("LDAP_TLS_CA_CERT", other),
        ],
    ] {
        let app = application(&vars).expect("a server");
        app.scope(async || {
            let error = User::all()
                .await
                .expect_err("the certificate isn't trusted");
            assert!(error.is_unreachable(), "{error}");
            assert!(
                error.to_string().to_lowercase().contains("certificate"),
                "{error}"
            );
        })
        .await;
    }

    // Unless certificates aren't checked at all.
    let app = application(&[
        ("LDAP_TLS", "true"),
        ("LDAP_PORT", tls_port.as_str()),
        ("LDAP_TLS_CA_CERT", other),
        ("LDAP_TLS_INSECURE", "true"),
    ])
    .expect("a server");
    app.scope(async || -> laravel::Result<()> {
        assert!(User::find_by("uid", "jdoe").await?.is_some());
        Ok(())
    })
    .await
}

#[laravel::test]
async fn searches_page_past_the_servers_size_limit() -> laravel::Result<()> {
    // The reader account gets at most 5 entries from a search that doesn't page.
    let Some(app) = application(&[
        ("LDAP_USERNAME", "cn=reader,ou=Services,dc=example,dc=com"),
        ("LDAP_PASSWORD", "reader-secret"),
    ]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let people = User::query().within("ou=People,{base}").get().await?;
        assert!(people.len() >= 23, "{} people", people.len());
        assert_eq!(
            User::query()
                .within("ou=People,{base}")
                .page_size(3)
                .count()
                .await?,
            people.len()
        );
        assert_eq!(User::query().limit(3).get().await?.len(), 3);

        let mut pages = Vec::new();
        let mut stream = User::query()
            .where_equals("departmentNumber", "Load")
            .chunk(6);
        while let Some(users) = stream.try_next().await? {
            pages.push(users.len());
        }
        assert_eq!(pages, [6, 6, 6, 2]);

        let page = User::query()
            .where_equals("departmentNumber", "Load")
            .order_by("uid")
            .paginate(5)
            .page(4)
            .await?;
        assert_eq!(page.total(), 20);
        assert_eq!(
            names(page.items()),
            ["user16", "user17", "user18", "user19", "user20"]
        );

        Ok(())
    })
    .await
}

#[laravel::test]
async fn filters_are_escaped_and_evaluated_by_the_server() -> laravel::Result<()> {
    let Some(app) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        assert!(
            User::query()
                .where_equals("uid", "*)(uid=*")
                .get()
                .await?
                .is_empty()
        );
        assert!(
            User::query()
                .where_equals("uid", "*")
                .get()
                .await?
                .is_empty()
        );

        let found = User::query()
            .filter(attr("employeeType").eq("staff") & attr("departmentNumber").eq("Engineering"))
            .or_filter(attr("uid").eq("cjones"))
            .order_by("uid")
            .get()
            .await?;
        assert_eq!(names(&found), ["cjones", "jdoe"]);

        let contains = User::query().where_contains("cn", "nna Smi").get().await?;
        assert_eq!(names(&contains), ["asmith"]);
        let in_list = User::query()
            .where_in("uid", ["jdoe", "asmith", "nobody"])
            .count()
            .await?;
        assert_eq!(in_list, 2);

        // memberOf comes from the server's memberof overlay.
        let devs = User::query()
            .filter(attr("memberOf").eq("cn=devs,ou=Groups,dc=example,dc=com"))
            .get()
            .await?;
        assert_eq!(names(&devs), ["jdoe"]);

        let john = User::find_by_or_fail("uid", "jdoe").await?;
        let guid = john.guid().expect("entryUUID");
        let again = User::find_by_guid(&guid)
            .await?
            .expect("found by entryUUID");
        assert_eq!(again.dn(), john.dn());
        assert!(User::find("uid=nobody,ou=People,{base}").await?.is_none());

        Ok(())
    })
    .await
}

#[laravel::test]
async fn groups_and_nested_groups_come_from_the_server() -> laravel::Result<()> {
    let Some(app) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let john = User::find_by_or_fail("uid", "jdoe").await?;
        assert_eq!(names(&john.groups().get().await?), ["devs"]);
        let mut all = names(&john.all_groups().await?);
        all.sort();
        assert_eq!(all, ["devs", "staff"]);
        assert!(john.is_member_of("cn=staff,ou=Groups,{base}").await?);
        assert!(!john.is_member_of("cn=admins,ou=Groups,{base}").await?);

        let anna = User::find_by_or_fail("uid", "asmith").await?;
        let mut groups = names(&anna.groups().get().await?);
        groups.sort();
        assert_eq!(
            groups,
            ["admins", "staff"],
            "groupOfNames and groupOfUniqueNames"
        );

        let staff = Group::query()
            .find_or_fail("cn=staff,ou=Groups,{base}")
            .await?;
        let users: Vec<User> = staff.members().await?;
        assert_eq!(names(&users), ["asmith"]);
        let everyone: Vec<Entry> = staff.members().await?;
        assert_eq!(everyone.len(), 2);

        Ok(())
    })
    .await
}

#[laravel::test]
async fn entries_are_written_renamed_moved_and_deleted() -> laravel::Result<()> {
    let Some(app) = application(&[]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        let ou = unique("ou-test");
        let elsewhere = unique("ou-moved");

        let mut unit =
            OrganizationalUnit::create(format!("ou={ou},{{base}}"), [("ou", ou.as_str())]).await?;
        OrganizationalUnit::create(
            format!("ou={elsewhere},{{base}}"),
            [("ou", elsewhere.as_str())],
        )
        .await?;

        // The server adds the naming attribute itself.
        let mut user = User::create(
            format!("uid=tester,ou={ou},{{base}}"),
            [
                ("cn", "Test Er"),
                ("sn", "Er"),
                ("mail", "tester@example.com"),
            ],
        )
        .await?;
        user.refresh().await?;
        assert_eq!(user.username(), Some("tester"));
        assert!(user.guid().is_some());

        user.set("title", "Tester")
            .set("mail", ["tester@example.com", "t@example.com"]);
        user.save().await?;
        let found = User::find_by_or_fail("mail", "t@example.com").await?;
        assert_eq!(found.first("title"), Some("Tester"));

        let duplicate = user
            .add_values("mail", "t@example.com")
            .await
            .expect_err("the value exists");
        assert_eq!(duplicate.code(), Some(20));
        let missing = user
            .remove_values("mail", "nobody@example.com")
            .await
            .expect_err("no such value");
        assert_eq!(missing.code(), Some(16));
        user.remove("title");
        user.save().await?;
        user.refresh().await?;
        assert!(!user.has("title"));

        user.rename("tester2").await?;
        assert_eq!(user.username(), Some("tester2"));
        user.refresh().await?;
        assert_eq!(user.values("uid"), ["tester2"]);

        user.move_to(&format!("ou={elsewhere},{{base}}")).await?;
        assert!(
            User::find(&format!("uid=tester2,ou={elsewhere},{{base}}"))
                .await?
                .is_some()
        );
        assert!(
            User::find(&format!("uid=tester2,ou={ou},{{base}}"))
                .await?
                .is_none()
        );

        let taken = User::create(
            format!("uid=tester2,ou={elsewhere},{{base}}"),
            [("cn", "Again"), ("sn", "Again")],
        )
        .await
        .expect_err("the DN is taken");
        assert_eq!(taken.code(), Some(68));

        unit.delete().await?;
        let mut moved = OrganizationalUnit::query()
            .find_or_fail(&format!("ou={elsewhere},{{base}}"))
            .await?;
        assert_eq!(
            moved.delete().await.expect_err("it has a user").code(),
            Some(66)
        );
        moved.delete_recursive().await?;
        assert!(
            Entry::find(&format!("ou={elsewhere},{{base}}"))
                .await?
                .is_none()
        );

        Ok(())
    })
    .await
}

#[laravel::test]
async fn passwords_change_over_tls_only() -> laravel::Result<()> {
    let Some(server) = server() else {
        return Ok(());
    };
    let Some(ca) = server.ca.clone() else {
        return Ok(());
    };
    let app = application(&[("LDAP_STARTTLS", "true"), ("LDAP_TLS_CA_CERT", ca.as_str())])
        .expect("a server");

    app.scope(async || -> laravel::Result<()> {
        let ou = unique("ou-passwords");
        OrganizationalUnit::create(format!("ou={ou},{{base}}"), [("ou", ou.as_str())]).await?;
        let mut user = User::create(
            format!("uid=pw,ou={ou},{{base}}"),
            [("cn", "Pass Word"), ("sn", "Word")],
        )
        .await?;
        let connection = laravel_ldap::default_connection()?;

        user.set_password("first-secret").await?;
        assert!(connection.attempt(user.dn(), "first-secret").await?);
        user.refresh().await?;
        assert!(
            user.first("userPassword")
                .is_some_and(|hash| hash.starts_with("{SSHA}")),
            "the server hashed it"
        );

        let wrong = user
            .change_password("not-it", "second-secret")
            .await
            .expect_err("wrong password");
        assert_eq!(wrong.code(), Some(53));
        user.change_password("first-secret", "second-secret")
            .await?;
        assert!(connection.attempt(user.dn(), "second-secret").await?);
        assert!(!connection.attempt(user.dn(), "first-secret").await?);
        assert!(!connection.attempt(user.dn(), "").await?);

        Entry::query()
            .find_or_fail(&format!("ou={ou},{{base}}"))
            .await?
            .delete_recursive()
            .await?;
        Ok(())
    })
    .await?;

    // Without TLS, passwords aren't sent.
    let plain = application(&[]).expect("a server");
    plain
        .scope(async || -> laravel::Result<()> {
            let mut john = User::find_by_or_fail("uid", "jdoe").await?;
            let refused = john.set_password("x").await.expect_err("no TLS");
            assert!(refused.to_string().contains("LDAP_STARTTLS"), "{refused}");
            Ok(())
        })
        .await
}

#[laravel::test]
async fn users_sign_in_against_the_server() {
    let Some(app) = application(&[]) else { return };

    let response = app
        .post("/login")
        .form([("username", "jdoe"), ("password", "secret")])
        .await;
    response
        .assert_ok()
        .assert_see("Welcome, John Doe")
        .assert_authenticated();

    let me = app.get("/me").with_cookies_from(&response).await;
    me.assert_ok();
    assert_eq!(me.json()["dn"], "uid=jdoe,ou=People,dc=example,dc=com");
    assert_eq!(me.json()["groups"], 2);

    app.post("/login")
        .form([("username", "jdoe"), ("password", "wrong")])
        .await
        .assert_invalid(&["username"])
        .assert_guest();
    app.post("/login")
        .form([("username", "nobody"), ("password", "secret")])
        .await
        .assert_invalid(&["username"]);
}

#[laravel::test]
async fn an_anonymous_connection_reads_what_anonymous_users_may() -> laravel::Result<()> {
    let Some(app) = application(&[("LDAP_USERNAME", ""), ("LDAP_PASSWORD", "")]) else {
        return Ok(());
    };
    app.scope(async || -> laravel::Result<()> {
        // The server's access rules show nothing to anonymous users.
        assert!(User::all().await?.is_empty());
        let connection = laravel_ldap::default_connection()?;
        assert!(
            connection
                .attempt("uid=jdoe,ou=People,dc=example,dc=com", "secret")
                .await?
        );

        Ok(())
    })
    .await
}
