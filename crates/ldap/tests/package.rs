//! The crate inside a booted application, against the fake directory: entries, queries,
//! groups, sign-in over HTTP, and the commands.

use laravel::auth::{Auth, Authenticated};
use laravel::container::Registrar;
use laravel::foundation::{ApplicationBuilder, ServiceProvider};
use laravel::hash::Password;
use laravel::pagination::Paginator;
use laravel::prelude::*;
use laravel::stream::{StreamExt, TryStreamExt};
use laravel::testing::prelude::*;
use laravel_ldap::openldap::{Group, OrganizationalUnit, User};
use laravel_ldap::{
    Entry, LdapConfig, LdapServiceProvider, LdapUsers, Model, active_directory, attr,
};
use serde_json::json;

const BASE: &str = "dc=example,dc=com";

#[laravel::input]
#[validate(anyone)]
struct Login {
    #[validate(required)]
    username: String,
    #[validate(required)]
    password: Password,
}

async fn login(auth: Auth<User>, form: Valid<Login>) -> laravel::Result<Json<User>> {
    let user = laravel_ldap::attempt(&auth, &form.username, &form.password).await?;

    Ok(Json(user))
}

async fn me(Authenticated(user): Authenticated<User>) -> Json<serde_json::Value> {
    Json(json!({ "dn": user.dn(), "name": user.display_name(), "email": user.email() }))
}

async fn logout(auth: Auth<User>) -> laravel::Result<&'static str> {
    auth.logout().await?;
    Ok("bye")
}

async fn people() -> laravel::Result<Json<Paginator<User>>> {
    Ok(Json(User::query().order_by("uid").paginate(2).await?))
}

async fn person(Params(uid): Params<String>) -> laravel::Result<Json<User>> {
    Ok(Json(User::query().find_by_or_fail("uid", uid).await?))
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("LDAP_HOST", "ldap.example.com"),
            ("LDAP_BASE_DN", BASE),
            ("LDAP_USERNAME", "cn=admin,dc=example,dc=com"),
            ("LDAP_PASSWORD", "secret"),
            ("LDAP_LOGIN_ATTRIBUTE", "uid"),
            ("LDAP_LOGIN_FIELD", "username"),
        ])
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
                route.post("/logout", logout);
                route.get("/people", people);
                route.get("/people/{uid}", person);
            });
        })
}

fn create() -> Application {
    configure().create()
}

/// The directory the tests start from: two OUs, three people and two nested groups.
async fn seed() -> laravel::Result<()> {
    OrganizationalUnit::create("ou=People,{base}", [("ou", "People")]).await?;
    OrganizationalUnit::create("ou=Groups,{base}", [("ou", "Groups")]).await?;

    for (uid, given, surname, kind) in [
        ("jdoe", "John", "Doe", "staff"),
        ("asmith", "Anna", "Smith", "staff"),
        ("cjones", "Carl", "Jones", "contractor"),
    ] {
        User::create(
            format!("uid={uid},ou=People,{{base}}"),
            [
                ("cn", format!("{given} {surname}")),
                ("sn", surname.to_owned()),
                ("mail", format!("{uid}@example.com")),
                ("employeeType", kind.to_owned()),
                ("userPassword", format!("{uid}-password")),
            ],
        )
        .await?;
    }

    Group::create(
        "cn=devs,ou=Groups,{base}",
        [("member", "uid=jdoe,ou=People,dc=example,dc=com")],
    )
    .await?;
    Group::create(
        "cn=staff,ou=Groups,{base}",
        [(
            "member",
            vec![
                "cn=devs,ou=Groups,dc=example,dc=com",
                "uid=asmith,ou=People,dc=example,dc=com",
            ],
        )],
    )
    .await?;

    Ok(())
}

#[laravel::test(app = create)]
async fn the_configuration_comes_from_the_environment(app: Application) {
    let config = app.config().section::<LdapConfig>();

    assert_eq!(config.default, "default");
    let connection = &config.connections["default"];
    assert_eq!(connection.hosts, ["ldap.example.com"]);
    assert_eq!(connection.base_dn, BASE);
    assert_eq!(config.auth.login_attribute, "uid");
}

#[laravel::test(app = create)]
async fn entries_are_created_found_changed_moved_and_deleted(
    _app: Application,
) -> laravel::Result<()> {
    let directory = laravel_ldap::fake();
    seed().await?;

    directory.assert_exists("uid=jdoe,ou=People,{base}");
    let mut john = User::find("uid=jdoe,ou=People,{base}")
        .await?
        .expect("jdoe");
    assert_eq!(john.display_name(), "John Doe");
    assert_eq!(john.username(), Some("jdoe"));
    assert_eq!(john.email(), Some("jdoe@example.com"));
    assert!(john.guid().is_some(), "the entryUUID is always asked for");
    assert!(
        User::find_by_guid(&john.guid().unwrap()).await?.is_some(),
        "the GUID finds the user"
    );

    john.set("title", "Engineer")
        .push("mail", "john@example.com");
    assert_eq!(john.dirty(), ["mail", "title"]);
    john.save().await?;
    assert!(!john.is_dirty());

    let fresh = User::find_by("mail", "john@example.com")
        .await?
        .expect("found by the new mail");
    assert_eq!(fresh.first("title"), Some("Engineer"));

    john.add_values("telephoneNumber", ["+1 555 0100"]).await?;
    john.remove_values("mail", "john@example.com").await?;
    john.refresh().await?;
    assert_eq!(john.values("mail"), ["jdoe@example.com"]);
    assert_eq!(john.first("telephoneNumber"), Some("+1 555 0100"));

    john.rename("johnd").await?;
    assert_eq!(john.dn(), "uid=johnd,ou=People,dc=example,dc=com");
    assert_eq!(john.username(), Some("johnd"));
    directory.assert_missing("uid=jdoe,ou=People,{base}");

    OrganizationalUnit::create("ou=Alumni,{base}", [("ou", "Alumni")]).await?;
    john.move_to("ou=Alumni,{base}").await?;
    assert_eq!(john.dn(), "uid=johnd,ou=Alumni,dc=example,dc=com");
    assert!(User::find("uid=johnd,ou=Alumni,{base}").await?.is_some());

    john.delete().await?;
    directory.assert_missing("uid=johnd,ou=Alumni,{base}");
    assert!(!john.exists());

    let mut people = Entry::find("ou=People,{base}").await?.expect("the OU");
    let refused = people.delete().await.expect_err("the OU has people in it");
    assert_eq!(refused.code(), Some(66));
    people.delete_recursive().await?;
    directory.assert_missing("ou=People,{base}");
    directory.assert_missing("uid=asmith,ou=People,{base}");

    Ok(())
}

#[laravel::test(app = create)]
async fn the_directory_refuses_what_a_server_refuses(_app: Application) -> laravel::Result<()> {
    let _directory = laravel_ldap::fake();
    seed().await?;

    let taken = User::create(
        "uid=jdoe,ou=People,{base}",
        [("cn", "Again"), ("sn", "Again")],
    )
    .await
    .expect_err("the DN is taken");
    assert_eq!(taken.code(), Some(68));
    assert!(
        taken.to_string().contains("entryAlreadyExists (68)"),
        "{taken}"
    );

    let orphan = User::create("uid=x,ou=Nowhere,{base}", [("cn", "X"), ("sn", "X")])
        .await
        .expect_err("the parent doesn't exist");
    assert_eq!(orphan.code(), Some(32));

    let mut devs = Group::find("cn=devs,ou=Groups,{base}")
        .await?
        .expect("devs");
    let last = devs
        .remove_member("uid=jdoe,ou=People,{base}")
        .await
        .expect_err("a groupOfNames keeps a member");
    assert_eq!(last.code(), Some(65));

    Ok(())
}

#[laravel::test(app = create)]
async fn queries_filter_escape_sort_and_count(_app: Application) -> laravel::Result<()> {
    let _directory = laravel_ldap::fake();
    seed().await?;

    let staff = User::query()
        .where_equals("employeeType", "staff")
        .order_by("uid")
        .get()
        .await?;
    assert_eq!(
        staff
            .iter()
            .map(|user| user.username().unwrap())
            .collect::<Vec<_>>(),
        ["asmith", "jdoe"]
    );

    let either = User::query()
        .where_equals("uid", "jdoe")
        .or_where_equals("uid", "cjones")
        .order_by_desc("uid")
        .get()
        .await?;
    assert_eq!(
        either
            .iter()
            .map(|user| user.username().unwrap())
            .collect::<Vec<_>>(),
        ["jdoe", "cjones"]
    );

    // A value that tries to widen the search matches nothing.
    assert!(
        User::query()
            .where_equals("uid", "*)(uid=*")
            .get()
            .await?
            .is_empty()
    );
    assert!(User::find_by("uid", "*").await?.is_none());

    let filtered = User::query()
        .filter(attr("mail").ends_with("@example.com") & !attr("employeeType").eq("contractor"))
        .count()
        .await?;
    assert_eq!(filtered, 2);

    assert_eq!(User::query().within("ou=Groups,{base}").count().await?, 0);
    assert_eq!(
        laravel_ldap::query()
            .within("{base}")
            .list()
            .count()
            .await?,
        2
    );
    assert!(
        User::query()
            .where_starts_with("cn", "Anna")
            .exists()
            .await?
    );
    assert!(!User::query().where_has("telephoneNumber").exists().await?);
    assert_eq!(User::query().limit(2).get().await?.len(), 2);

    let raw = User::query()
        .raw_filter("(|(uid=jdoe)(uid=asmith))")
        .count()
        .await?;
    assert_eq!(raw, 2);
    let broken = User::query()
        .raw_filter("(uid=jdoe")
        .get()
        .await
        .expect_err("it doesn't parse");
    assert!(matches!(broken, laravel_ldap::Error::InvalidFilter { .. }));

    // Groups and OUs are not users.
    assert_eq!(User::all().await?.len(), 3);
    assert_eq!(Group::all().await?.len(), 2);

    let mut pages = User::query().chunk(2);
    let mut sizes = Vec::new();
    while let Some(users) = pages.try_next().await? {
        sizes.push(users.len());
    }
    assert_eq!(sizes, [2, 1]);

    let sorted: Vec<Vec<User>> = User::query()
        .order_by_desc("uid")
        .chunk(2)
        .try_collect()
        .await?;
    assert_eq!(sorted[0][0].username(), Some("jdoe"));
    assert_eq!(sorted.len(), 2);

    let broken: Vec<_> = User::query().raw_filter("(uid=").chunk(2).collect().await;
    assert!(matches!(
        broken.as_slice(),
        [Err(laravel_ldap::Error::InvalidFilter { .. })]
    ));

    Ok(())
}

#[laravel::test(app = create)]
async fn a_page_of_people_comes_with_the_total(app: Application) -> laravel::Result<()> {
    let _directory = laravel_ldap::fake();
    seed().await?;

    let response = app.get("/people?page=2").await;
    response.assert_ok();
    let page = response.json();
    assert_eq!(page["total"], 3);
    assert_eq!(page["current_page"], 2);
    assert_eq!(page["data"][0]["attributes"]["uid"][0], "jdoe");
    assert!(page["data"][0]["attributes"].get("userPassword").is_none());

    app.get("/people/asmith").await.assert_ok();
    app.get("/people/nobody").await.assert_not_found();

    Ok(())
}

#[laravel::test(app = create)]
async fn groups_list_their_members_and_nest(_app: Application) -> laravel::Result<()> {
    let _directory = laravel_ldap::fake();
    seed().await?;
    let john = User::find_by("uid", "jdoe").await?.expect("jdoe");
    let carl = User::find_by("uid", "cjones").await?.expect("cjones");

    let direct = john.groups().get().await?;
    assert_eq!(
        direct.iter().map(|group| group.name()).collect::<Vec<_>>(),
        ["devs"]
    );

    let all = john.all_groups().await?;
    assert_eq!(
        all.iter().map(|group| group.name()).collect::<Vec<_>>(),
        ["devs", "staff"]
    );
    assert!(john.is_member_of("cn=staff,ou=Groups,{base}").await?);
    assert!(!carl.is_member_of("cn=staff,ou=Groups,{base}").await?);

    let mut staff = Group::find("cn=staff,ou=Groups,{base}")
        .await?
        .expect("staff");
    assert_eq!(staff.member_attribute(), "member");
    assert!(staff.has_member("UID=asmith, ou=People,dc=example,dc=com"));
    let users: Vec<User> = staff.members().await?;
    assert_eq!(
        users.iter().map(|user| user.name()).collect::<Vec<_>>(),
        ["asmith"]
    );
    let everyone: Vec<Entry> = staff.members().await?;
    assert_eq!(everyone.len(), 2);

    staff.add_member(carl.dn()).await?;
    assert!(carl.is_member_of("cn=staff,ou=Groups,{base}").await?);
    staff.remove_member(carl.dn()).await?;
    assert!(!carl.is_member_of("cn=staff,ou=Groups,{base}").await?);

    // A groupOfUniqueNames lists its members in uniqueMember.
    let mut admins = Group::make("cn=admins,ou=Groups,{base}");
    admins
        .set("objectClass", ["top", "groupOfUniqueNames"])
        .set("uniqueMember", carl.dn());
    admins.save().await?;
    assert_eq!(admins.member_attribute(), "uniqueMember");
    assert!(carl.is_member_of("cn=admins,ou=Groups,{base}").await?);
    admins.add_member(john.dn()).await?;
    assert_eq!(admins.member_dns().len(), 2);

    let devs = Group::find("cn=devs,ou=Groups,{base}")
        .await?
        .expect("devs");
    let parents = devs.groups().get().await?;
    assert_eq!(
        parents.iter().map(|group| group.name()).collect::<Vec<_>>(),
        ["staff"]
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn passwords_are_set_and_changed(_app: Application) -> laravel::Result<()> {
    let _directory = laravel_ldap::fake();
    seed().await?;
    let connection = laravel_ldap::default_connection()?;
    let mut john = User::find_by("uid", "jdoe").await?.expect("jdoe");

    assert!(connection.attempt(john.dn(), "jdoe-password").await?);
    assert!(!connection.attempt(john.dn(), "wrong").await?);
    assert!(
        !connection.attempt(john.dn(), "").await?,
        "an empty password is never sent"
    );

    john.set_password("first-new").await?;
    assert!(connection.attempt(john.dn(), "first-new").await?);

    let wrong = john
        .change_password("not-the-current-one", "second-new")
        .await
        .expect_err("the current password is wrong");
    assert_eq!(wrong.code(), Some(53));
    john.change_password("first-new", "second-new").await?;
    assert!(connection.attempt(john.dn(), "second-new").await?);
    assert!(!connection.attempt(john.dn(), "first-new").await?);

    Ok(())
}

#[laravel::test(app = create)]
async fn users_sign_in_with_their_directory_password(app: Application) -> laravel::Result<()> {
    let directory = laravel_ldap::fake();
    seed().await?;
    let john = User::find_by("uid", "jdoe").await?.expect("jdoe");

    let response = app
        .post("/login")
        .form([("username", "jdoe"), ("password", "jdoe-password")])
        .await;
    response.assert_ok().assert_authenticated_as(&john);
    assert_eq!(
        response.json()["dn"],
        "uid=jdoe,ou=People,dc=example,dc=com"
    );
    directory.assert_bound("uid=jdoe,ou=People,{base}");

    let me = app.get("/me").with_cookies_from(&response).await;
    me.assert_ok();
    assert_eq!(me.json()["name"], "John Doe");
    assert_eq!(me.json()["email"], "jdoe@example.com");

    app.post("/logout")
        .with_cookies_from(&response)
        .await
        .assert_ok()
        .assert_guest();

    Ok(())
}

#[laravel::test(app = create)]
async fn a_wrong_password_or_an_unknown_user_is_refused_on_the_login_field(
    app: Application,
) -> laravel::Result<()> {
    let directory = laravel_ldap::fake();
    seed().await?;

    for (username, password) in [
        ("jdoe", "wrong"),
        ("nobody", "jdoe-password"),
        ("*", "jdoe-password"),
    ] {
        app.post("/login")
            .form([("username", username), ("password", password)])
            .await
            .assert_invalid(&["username"])
            .assert_guest();
    }

    let json = app
        .post("/login")
        .json(json!({ "username": "jdoe", "password": "wrong" }))
        .await;
    json.assert_unprocessable();
    assert_eq!(
        json.json()["errors"]["username"][0],
        "These credentials do not match our records."
    );
    directory.assert_not_bound("uid=jdoe,ou=People,{base}");

    // Unknown users are never bound as.
    assert!(
        directory
            .binds()
            .iter()
            .all(|(dn, _)| !dn.contains("nobody"))
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn a_user_who_leaves_the_directory_is_signed_out(app: Application) -> laravel::Result<()> {
    let _directory = laravel_ldap::fake();
    seed().await?;

    let response = app
        .post("/login")
        .form([("username", "asmith"), ("password", "asmith-password")])
        .await;
    response.assert_ok().assert_authenticated();

    User::find_by("uid", "asmith")
        .await?
        .expect("asmith")
        .delete()
        .await?;

    app.get("/me")
        .header("Accept", "application/json")
        .with_cookies_from(&response)
        .await
        .assert_unauthorized();

    Ok(())
}

#[laravel::test(app = create)]
async fn acting_as_lets_any_password_through(app: Application) -> laravel::Result<()> {
    let directory = laravel_ldap::fake();
    seed().await?;
    directory.acting_as("uid=cjones,ou=People,{base}");

    app.post("/login")
        .form([("username", "cjones"), ("password", "whatever")])
        .await
        .assert_ok()
        .assert_authenticated();

    Ok(())
}

fn create_restricted() -> Application {
    configure()
        .with_config(|config, _| {
            let auth = &mut config.section_mut::<LdapConfig>().auth;
            auth.explain_failures = true;
            auth.scope(|query| query.within("ou=People,{base}"))
                .scope(|query| query.filter(attr("employeeType").ne("contractor")))
                .only_members_of("cn=staff,ou=Groups,{base}");
        })
        .create()
}

#[laravel::test(app = create_restricted)]
async fn scopes_and_rules_decide_who_may_sign_in(app: Application) -> laravel::Result<()> {
    let directory = laravel_ldap::fake();
    seed().await?;

    // In staff through devs.
    app.post("/login")
        .form([("username", "jdoe"), ("password", "jdoe-password")])
        .await
        .assert_ok();

    // Outside the scopes: never bound as.
    app.post("/login")
        .form([("username", "cjones"), ("password", "cjones-password")])
        .await
        .assert_invalid(&["username"]);
    directory.assert_not_bound("uid=cjones,ou=People,{base}");

    // A right password, but not in staff.
    User::create(
        "uid=newbie,ou=People,{base}",
        [
            ("cn", "New Bie"),
            ("sn", "Bie"),
            ("userPassword", "newbie-password"),
        ],
    )
    .await?;
    app.post("/login")
        .form([("username", "newbie"), ("password", "newbie-password")])
        .await
        .assert_invalid(&["username"]);
    directory.assert_bound("uid=newbie,ou=People,{base}");

    // Active Directory says why it refused, when asked to.
    directory.refuse_bind(
        "uid=asmith,ou=People,{base}",
        "80090308: LdapErr: DSID-0C09044E, comment: AcceptSecurityContext error, data 532, v4563",
    );
    let expired = app
        .post("/login")
        .json(json!({ "username": "asmith", "password": "asmith-password" }))
        .await;
    expired.assert_unprocessable();
    assert_eq!(
        expired.json()["errors"]["username"][0],
        "Your password has expired."
    );

    Ok(())
}

/// Translations of what a failed sign-in says, as a package or the application's `lang/es.json`
/// would have them.
struct Spanish;

impl ServiceProvider for Spanish {
    fn register(&self, app: &mut Registrar) {
        app.translations(laravel::embed!("tests/lang"));
    }
}

fn create_spanish() -> Application {
    configure()
        .with_env("APP_LOCALE", "es")
        .with_providers(|providers| {
            providers.add(Spanish);
        })
        .with_config(|config, _| {
            config.section_mut::<LdapConfig>().auth.explain_failures = true;
        })
        .create()
}

#[laravel::test(app = create_spanish)]
async fn a_refusal_is_said_in_the_application_s_language(app: Application) -> laravel::Result<()> {
    let directory = laravel_ldap::fake();
    seed().await?;

    let wrong = app
        .post("/login")
        .json(json!({ "username": "jdoe", "password": "wrong" }))
        .await;
    wrong.assert_unprocessable();
    assert_eq!(
        wrong.json()["errors"]["username"][0],
        "Estas credenciales no coinciden con nuestros registros."
    );

    directory.refuse_bind(
        "uid=asmith,ou=People,{base}",
        "80090308: LdapErr: DSID-0C09044E, comment: AcceptSecurityContext error, data 532, v4563",
    );
    let expired = app
        .post("/login")
        .json(json!({ "username": "asmith", "password": "asmith-password" }))
        .await;
    expired.assert_unprocessable();
    assert_eq!(
        expired.json()["errors"]["username"][0],
        "Tu contraseña ha caducado."
    );

    // A reason without a translation is said as it is written.
    directory.refuse_bind(
        "uid=cjones,ou=People,{base}",
        "80090308: LdapErr: DSID-0C09044E, comment: AcceptSecurityContext error, data 775, v4563",
    );
    let locked = app
        .post("/login")
        .json(json!({ "username": "cjones", "password": "cjones-password" }))
        .await;
    locked.assert_unprocessable();
    assert_eq!(
        locked.json()["errors"]["username"][0],
        "Your account is locked."
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn the_test_command_connects_each_connection(app: Application) {
    let _directory = laravel_ldap::fake();

    app.command("ldap:test")
        .await
        .assert_successful()
        .assert_output_contains("Successfully connected.")
        .assert_output_contains("cn=admin,dc=example,dc=com");
}

#[laravel::test(app = create)]
async fn the_rootdse_command_shows_what_the_server_says(app: Application) {
    let _directory = laravel_ldap::fake();

    app.command("ldap:rootdse --attributes=namingContexts")
        .await
        .assert_successful()
        .assert_output_contains("namingContexts")
        .assert_output_contains(BASE)
        .assert_output_missing("vendorName");
}

fn create_unreachable() -> Application {
    configure()
        .with_envs([
            ("LDAP_HOST", "127.0.0.1"),
            ("LDAP_PORT", "9"),
            ("LDAP_TIMEOUT", "2"),
        ])
        .create()
}

#[laravel::test(app = create_unreachable)]
async fn an_unreachable_server_fails_the_test_command(app: Application) {
    app.command("ldap:test")
        .await
        .assert_exit_code(1)
        .assert_output_contains("couldn't reach");
}

#[laravel::test(app = create_unreachable)]
async fn an_unreachable_server_fails_a_query_with_a_server_error(
    app: Application,
) -> laravel::Result<()> {
    let error = User::all().await.expect_err("nothing answers");
    assert!(error.is_unreachable(), "{error}");

    app.get("/people").await.assert_server_error();
    Ok(())
}

fn create_with_two_connections() -> Application {
    configure()
        .with_envs([
            ("LDAP_CONNECTIONS", "corp,partners"),
            ("LDAP_CORP_HOSTS", "dc1.corp.example.com"),
            ("LDAP_CORP_BASE_DN", "dc=corp,dc=example,dc=com"),
            ("LDAP_PARTNERS_HOSTS", "ldap.partners.example.com"),
            ("LDAP_PARTNERS_BASE_DN", "dc=partners,dc=example,dc=com"),
        ])
        .create()
}

#[laravel::test(app = create_with_two_connections)]
async fn each_connection_has_its_own_directory(_app: Application) -> laravel::Result<()> {
    let directory = laravel_ldap::fake();

    OrganizationalUnit::create("ou=People,{base}", [("ou", "People")]).await?;
    let mut partner = OrganizationalUnit::make("ou=Vendors,{base}");
    partner.use_connection("partners").set("ou", "Vendors");
    partner.save().await?;

    directory.assert_exists("ou=People,dc=corp,dc=example,dc=com");
    directory
        .connection("partners")
        .assert_exists("ou=Vendors,dc=partners,dc=example,dc=com");
    assert_eq!(OrganizationalUnit::all().await?.len(), 1);
    assert_eq!(OrganizationalUnit::on("partners").get().await?.len(), 1);
    assert!(laravel_ldap::connection("missing").is_err());

    Ok(())
}

#[laravel::test(app = create)]
async fn active_directory_users_have_guids_flags_and_passwords(
    _app: Application,
) -> laravel::Result<()> {
    let _directory = laravel_ldap::fake();
    active_directory::OrganizationalUnit::create("ou=Staff,{base}", [("ou", "Staff")]).await?;

    let mut user = active_directory::User::create(
        "cn=Jane Roe,ou=Staff,{base}",
        [
            ("sAMAccountName", "jroe"),
            ("userPrincipalName", "jroe@example.com"),
            ("userAccountControl", "512"),
        ],
    )
    .await?;
    user.refresh().await?;
    let guid = user.guid().expect("the objectGUID");
    assert_eq!(guid.len(), 36);
    let found = active_directory::User::find_by_guid(&guid)
        .await?
        .expect("found by GUID");
    assert_eq!(found.username(), Some("jroe"));
    assert_eq!(found.principal_name(), Some("jroe@example.com"));

    user.disable();
    user.save().await?;
    let disabled = active_directory::User::query()
        .filter(attr("userAccountControl").matches("1.2.840.113556.1.4.803", "2"))
        .get()
        .await?;
    assert_eq!(disabled.len(), 1);
    assert!(disabled[0].is_disabled());

    let connection = laravel_ldap::default_connection()?;
    user.set_password("Initial-1").await?;
    assert!(connection.attempt(user.dn(), "Initial-1").await?);
    user.change_password("Initial-1", "Changed-2").await?;
    assert!(connection.attempt(user.dn(), "Changed-2").await?);
    let wrong = user
        .change_password("Initial-1", "Changed-3")
        .await
        .expect_err("the old password is no longer right");
    assert_eq!(wrong.code(), Some(19));

    let mut group =
        active_directory::Group::create("cn=Finance,ou=Staff,{base}", [("cn", "Finance")]).await?;
    group.add_member(user.dn()).await?;
    assert!(user.is_member_of("cn=Finance,ou=Staff,{base}").await?);
    assert_eq!(user.groups().count().await?, 1);

    Ok(())
}

laravel_ldap::model! {
    /// A printer queue, for the test.
    pub struct Printer {
        object_classes: ["top", "device"],
    }
}

#[laravel::test(app = create)]
async fn a_model_of_your_own_finds_only_its_kind(_app: Application) -> laravel::Result<()> {
    let _directory = laravel_ldap::fake();
    seed().await?;
    Printer::create("cn=floor-2,{base}", [("cn", "floor-2")]).await?;

    let printers = Printer::all().await?;
    assert_eq!(printers.len(), 1);
    assert_eq!(printers[0].name(), "floor-2");
    assert_eq!(User::all().await?.len(), 3);

    Ok(())
}

/// The login handler of the README.
async fn readme_login(auth: Auth<User>, form: Valid<Login>) -> laravel::Result<Redirect> {
    laravel_ldap::attempt(&auth, &form.username, &form.password).await?;

    Ok(Redirect::to("/dashboard"))
}

fn create_as_in_the_readme() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("LDAP_HOST", "ldap.example.com"),
            ("LDAP_BASE_DN", BASE),
            ("LDAP_LOGIN_ATTRIBUTE", "uid"),
            ("LDAP_LOGIN_FIELD", "username"),
        ])
        .with_providers(|providers| {
            providers.add(LdapServiceProvider);
        })
        .with_auth(|auth, _| {
            auth.session::<LdapUsers<User>>();
        })
        // The scopes and rules of the README's "Who may sign in".
        .with_config(|config, _| {
            let auth = &mut config.section_mut::<LdapConfig>().auth;

            auth.scope(|query| query.within("ou=People,{base}"))
                .scope(|query| query.filter(attr("employeeType").ne("contractor")))
                .only_members_of("cn=staff,ou=Groups,{base}")
                .rule(|user: Entry| async move { Ok(!user.has_value("description", "suspended")) });
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.post("/login", readme_login);
            });
        })
        .create()
}

/// The test in the README's *Testing your application*, as it is written there, in an
/// application with the README's sign-in scopes and rules.
#[laravel::test(app = create_as_in_the_readme)]
async fn the_readme_test_passes(app: Application) -> laravel::Result<()> {
    let directory = laravel_ldap::fake();
    OrganizationalUnit::create("ou=People,{base}", [("ou", "People")]).await?;
    OrganizationalUnit::create("ou=Groups,{base}", [("ou", "Groups")]).await?;
    let user = User::create(
        "uid=jdoe,ou=People,{base}",
        [
            ("cn", "John Doe"),
            ("sn", "Doe"),
            ("userPassword", "secret"),
        ],
    )
    .await?;
    // The sign-in rule of "Who may sign in" lets in members of staff only.
    Group::create("cn=staff,ou=Groups,{base}", [("member", user.dn())]).await?;

    app.post("/login")
        .form([("username", "jdoe"), ("password", "secret")])
        .await
        .assert_redirect_to("/dashboard")
        .assert_authenticated_as(&user);
    directory.assert_bound("uid=jdoe,ou=People,{base}");

    app.post("/login")
        .form([("username", "jdoe"), ("password", "wrong")])
        .await
        .assert_invalid(&["username"])
        .assert_guest();

    Ok(())
}
