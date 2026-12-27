# LDAP for Laravel Rust

[![Crates.io](https://img.shields.io/crates/v/laravel-ldap.svg)](https://crates.io/crates/laravel-ldap)
[![Documentation](https://docs.rs/laravel-ldap/badge.svg)](https://docs.rs/laravel-ldap)
[![CI](https://github.com/laravel-rust/crates/actions/workflows/ci.yml/badge.svg)](https://github.com/laravel-rust/crates/actions/workflows/ci.yml)

Connect a [Laravel Rust](https://laravel.com/rust) application to OpenLDAP, Active Directory or another LDAP directory. Search it with a query builder that escapes every value, read and change its entries, work with users and groups, and sign your users in with their directory password:

```rust,no_run
use laravel_ldap::Model;
use laravel_ldap::openldap::User;

# async fn example() -> Result<(), laravel_ldap::Error> {
let engineers = User::query()
    .where_equals("departmentNumber", "Engineering")
    .where_ends_with("mail", "@example.com")
    .get()
    .await?;

for engineer in &engineers {
    if engineer.is_member_of("cn=on-call,ou=Groups,{base}").await? {
        println!("{} is on call", engineer.display_name());
    }
}
# Ok(())
# }
```

It is the Laravel Rust counterpart of [directorytree/ldaprecord-laravel](https://github.com/DirectoryTree/LdapRecord-Laravel) for PHP, and reads the same `LDAP_*` variables. [Coming from the PHP package](#coming-from-the-php-package) lists what maps to what, and what is different. It talks to the directory with [ldap3](https://crates.io/crates/ldap3).

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
    - [One connection](#one-connection)
    - [Several connections](#several-connections)
    - [TLS](#tls)
    - [All variables](#all-variables)
    - [Changing the configuration in code](#changing-the-configuration-in-code)
- [Usage](#usage)
    - [Searching](#searching)
    - [Filters and escaping](#filters-and-escaping)
    - [Large results](#large-results)
    - [Reading entries](#reading-entries)
    - [Creating, changing and deleting entries](#creating-changing-and-deleting-entries)
    - [Models](#models)
    - [Users and groups](#users-and-groups)
    - [Passwords](#passwords)
    - [Active Directory accounts](#active-directory-accounts)
    - [Connections](#connections)
    - [Commands](#commands)
    - [Logging](#logging)
- [Signing users in](#signing-users-in)
    - [Signing in with directory users](#signing-in-with-directory-users)
    - [Who may sign in](#who-may-sign-in)
    - [Keeping users in your database](#keeping-users-in-your-database)
    - [Checking a password yourself](#checking-a-password-yourself)
- [Testing your application](#testing-your-application)
- [Coming from the PHP package](#coming-from-the-php-package)
- [Development](#development)

## Requirements

- Laravel Rust 0.7
- For Laravel Rust 0.6, use version 0.5 of this crate (`cargo add laravel-ldap@0.5`); for Laravel Rust 0.5, version 0.4; for Laravel Rust 0.4, version 0.3; for Laravel Rust 0.3, version 0.2; for Laravel Rust 0.2, version 0.1
- Rust 1.99 or later
- An LDAP directory, such as OpenLDAP, Active Directory, 389 Directory Server or FreeIPA, and an account the application can bind as, unless your directory lets anonymous users read it
- To [keep signed-in users in your database](#keeping-users-in-your-database), one of Laravel Rust's database features, such as `database-postgres`, which new applications have, or `database-sqlite`

## Installation

Add the crate to your application:

```shell
cargo add laravel-ldap
```

Then register the service provider in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_ldap::LdapServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(LdapServiceProvider);
        })
}
```

The provider reads the `LDAP_*` variables, and then:

- makes the application's connections, which connect and bind the first time they are used, and binds them in the container as [`Ldap`], so a handler can ask for `Inject<Ldap>`
- makes the user providers for signing in with [OpenLDAP and Active Directory users](#signing-in-with-directory-users)
- adds the `ldap:test` and `ldap:rootdse` [commands](#commands)

## Configuration

### One connection

Add your directory to your `.env` file:

```ini
LDAP_HOST=ldap.example.com
LDAP_USERNAME="cn=admin,dc=example,dc=com"
LDAP_PASSWORD=secret
LDAP_BASE_DN="dc=example,dc=com"
LDAP_STARTTLS=true
```

`LDAP_USERNAME` is the DN of the account the application binds as. Active Directory also takes `admin@example.com` or `EXAMPLE\admin`. The account needs to read the users and groups your application works with, and to change them if it does. Leave `LDAP_USERNAME` and `LDAP_PASSWORD` out to bind anonymously, which works only when your directory lets anonymous users read it.

`LDAP_BASE_DN` is where searches start. A DN you write in your code can say `{base}` for it, as in `ou=People,{base}`.

Check that the application gets in:

```shell
laravel ldap:test
```

### Several connections

Name your connections in `LDAP_CONNECTIONS`, and give each its own variables, as in `LDAP_ALPHA_HOSTS` for the connection `alpha`:

```ini
LDAP_CONNECTIONS=corp,partners
LDAP_CONNECTION=corp

LDAP_CORP_HOSTS=dc1.corp.example.com,dc2.corp.example.com
LDAP_CORP_USERNAME="CORP\svc-app"
LDAP_CORP_PASSWORD=secret
LDAP_CORP_BASE_DN="dc=corp,dc=example,dc=com"
LDAP_CORP_STARTTLS=true

LDAP_PARTNERS_HOSTS=ldap.partners.example.com
LDAP_PARTNERS_BASE_DN="dc=partners,dc=example,dc=com"
LDAP_PARTNERS_TLS=true
```

`LDAP_CONNECTION` names the default connection, which is the first one listed when it is left out. When a connection has several hosts, they are tried in order until one answers.

### TLS

Use one of the two ways of encrypting the connection, which a directory needs before it takes a password change:

- `LDAP_STARTTLS=true` connects to the plain LDAP port, `389`, and switches to TLS before binding.
- `LDAP_TLS=true` connects with LDAP over TLS, `ldaps://`, on port `636`.

The server's certificate is checked against the operating system's certificate authorities. A directory whose certificate your own authority signed needs that authority's certificate, in a PEM file:

```ini
LDAP_TLS_CA_CERT=/etc/ssl/certs/corp-ca.pem
```

`LDAP_TLS_INSECURE=true` accepts any certificate. Use it only on your own machine: it makes TLS useless against anyone who can intercept the connection.

### All variables

For several connections, put the connection's name after `LDAP_`, as in `LDAP_CORP_HOSTS`.

| Variable | Default | What it sets |
| --- | --- | --- |
| `LDAP_CONNECTION` | `default` | The default connection, or the name of the only one |
| `LDAP_CONNECTIONS` | *none* | The names of several connections, separated by commas |
| `LDAP_HOST` / `LDAP_HOSTS` | `127.0.0.1` | The servers, separated by commas, tried in order |
| `LDAP_PORT` | `389`, or `636` with `LDAP_TLS` | The port |
| `LDAP_BASE_DN` | *none* | Where searches start, and what `{base}` stands for |
| `LDAP_USERNAME` | *none* | The DN the application binds as. Without it, it binds anonymously |
| `LDAP_PASSWORD` | *none* | That account's password |
| `LDAP_TIMEOUT` | `5` | How many seconds connecting, and each operation, may take |
| `LDAP_STARTTLS` | `false` | Switch to TLS with StartTLS before binding |
| `LDAP_TLS` | `false` | Connect with LDAP over TLS (`ldaps://`) |
| `LDAP_TLS_CA_CERT` | The system's | A PEM file with the certificate authorities to trust |
| `LDAP_TLS_INSECURE` | `false` | Accept any certificate. For development only |
| `LDAP_LOGGING` | `true` | Whether connections, binds and sign-ins are [logged](#logging) |
| `LDAP_LOGIN_ATTRIBUTE` | `mail` | The attribute users [sign in](#signing-users-in) by, such as `uid` or `sAMAccountName` |
| `LDAP_LOGIN_FIELD` | The user type's, `email` | The form field a failed sign-in puts its message on |

The PHP package's `LDAP_{NAME}_OPT_X_TLS_CACERTFILE` is read as `LDAP_{NAME}_TLS_CA_CERT`, and `LDAP_{NAME}_OPT_X_TLS_REQUIRE_CERT=never` as `LDAP_{NAME}_TLS_INSECURE=true`.

### Changing the configuration in code

[`LdapConfig`] is an ordinary [configuration section](https://laravel.com/rust/docs/configuration). Your application's `with_config` runs after the provider, so what you set there wins over the environment:

```rust,no_run
use std::time::Duration;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_ldap::{ConnectionConfig, LdapConfig, LdapServiceProvider};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(LdapServiceProvider);
        })
        .with_config(|config, env| {
            let ldap = config.section_mut::<LdapConfig>();

            let mut archive = ConnectionConfig::new("ldap.archive.example.com", "dc=archive,dc=example,dc=com")
                .credentials("cn=reader,dc=archive,dc=example,dc=com", env.get::<String>("ARCHIVE_PASSWORD").unwrap_or_default());
            archive.use_starttls = true;
            archive.timeout = Duration::from_secs(2);
            ldap.connections.insert("archive".to_owned(), archive);

            ldap.auth.login_attribute = "uid".to_owned();
        })
}
```

Sign-in [scopes and rules](#who-may-sign-in) can only be set here.

## Usage

### Searching

A query starts from a [model](#models), which only finds entries of its kind, or from `laravel_ldap::query()`, which finds any entry. Add conditions, then run it:

```rust,no_run
use laravel_ldap::Model;
use laravel_ldap::openldap::User;

# async fn example() -> Result<(), laravel_ldap::Error> {
let staff = User::query()
    .within("ou=People,{base}")
    .where_equals("employeeType", "staff")
    .or_where_starts_with("title", "Senior")
    .order_by("sn")
    .get()
    .await?;

let john = User::find_by("uid", "jdoe").await?;
let anna = User::find("uid=asmith,ou=People,{base}").await?;
let someone = User::query().where_has("telephoneNumber").first().await?;
let how_many = User::query().where_contains("cn", "Smith").count().await?;
# Ok(())
# }
```

| Method | What it does |
| --- | --- |
| `get()` | Every entry the query finds |
| `first()`, `first_or_fail()` | The first one, or `None`; or a `404` error |
| `find(dn)`, `find_or_fail(dn)` | The entry with this DN |
| `find_by(attribute, value)`, `find_by_or_fail(..)` | The first entry with this value |
| `find_by_guid(guid)` | The entry with this unique identifier, such as an `entryUUID` |
| `count()`, `exists()` | How many entries it finds, and whether it finds any |
| `chunk(size)`, `paginate(per_page)` | Large results, [a page at a time](#large-results) |

And the conditions:

| Method | Filter |
| --- | --- |
| `where_equals(a, v)`, `where_not_equals(a, v)` | `(a=v)`, `(!(a=v))` |
| `where_starts_with`, `where_ends_with`, `where_contains` | `(a=v*)`, `(a=*v)`, `(a=*v*)` |
| `where_not_starts_with`, `where_not_ends_with`, `where_not_contains` | The same, negated |
| `where_has(a)`, `where_not_has(a)` | `(a=*)`, `(!(a=*))` |
| `where_in(a, [..])` | `(\|(a=v1)(a=v2))` |
| `where_between(a, from, to)` | `(&(a>=from)(a<=to))` |
| `where_greater_or_equal`, `where_less_or_equal` | `(a>=v)`, `(a<=v)` |
| `where_approximately_equals` | `(a~=v)` |

Each has an `or_` form, as in `or_where_equals`, which joins the query so far with *or*. Conditions join from left to right: `a`, then *or* `b`, then *and* `c` is `((a or b) and c)`. A model's object classes always apply on top, so an *or* never finds entries of another kind.

The rest of the query:

| Method | What it does |
| --- | --- |
| `within(dn)` | Search below this DN instead of the base DN |
| `list()`, `read()`, `recursive()` | Search one level down, only the base entry itself, or the whole tree (the default) |
| `select([..])`, `add_select([..])` | Ask for these attributes only, or for these too, such as operational attributes like `createTimestamp` |
| `limit(n)` | Find at most `n` entries |
| `order_by(a)`, `order_by_desc(a)` | Sort by an attribute's first value |
| `on(connection)` | Run on another [connection](#connections) |
| `when(condition, \|query\| ..)` | Add conditions only when `condition` is true |

Most LDAP servers can't sort, so entries are sorted after they arrived, and a sorted query reads every entry it matches, even with a limit.

### Filters and escaping

Every value is escaped when the filter is written out, so a value can come straight from a form: `*)(uid=*` finds a user whose `uid` is those eight characters, and nobody else.

For more than one condition at a time, write the filter with [`attr`], and join filters with `&` for *and*, `|` for *or* and `!` for *not*:

```rust
use laravel_ldap::{any, attr, query};

let departments = ["Sales", "Support"];
let query = query().filter(
    attr("objectClass").eq("person")
        & any(departments.iter().map(|department| attr("departmentNumber").eq(*department)))
        & !attr("employeeType").eq("contractor"),
);

assert_eq!(
    query.to_filter()?.to_string(),
    "(&(objectClass=person)(|(departmentNumber=Sales)(departmentNumber=Support))(!(employeeType=contractor)))"
);
# Ok::<(), laravel_ldap::Error>(())
```

`filter` skips `None`, which helps with optional search fields, and `or_filter` joins with *or*. [`attr`] also has `exists`, `missing`, `starts_with`, `ends_with`, `contains`, `ge`, `le`, `between`, `approx`, `is_in`, `is_not_in`, and `matches` for an extensible match such as Active Directory's `1.2.840.113556.1.4.803` bitwise rule. `any` of no filters matches nothing, and `all` of none matches everything.

A filter you have as text can go in with `raw_filter("(&(objectClass=user)(cn=J*))")`, or be parsed with [`Filter::parse`]. Its values are taken as written, so never put input from a user in one. To write values into a filter yourself, escape them with `laravel_ldap::escape`, and values in a DN with `laravel_ldap::escape_dn`:

```rust
assert_eq!(laravel_ldap::escape("*)(uid=*"), r"\2a\29\28uid=\2a");
assert_eq!(laravel_ldap::escape_dn("Doe, John"), r"Doe\, John");
```

### Large results

Directories send at most so many entries for one search, often 1000. Queries ask for them in pages of 1000 entries with the paged results control, so `get()` finds them all. `page_size(n)` asks for smaller pages.

To go through a large directory without holding all of it in memory, take it a page at a time. `chunk` returns a stream of pages, as Laravel's own `chunk_by_id` does:

```rust,no_run
use laravel::stream::TryStreamExt;
use laravel_ldap::Model;
use laravel_ldap::openldap::User;

# async fn example() -> Result<(), laravel_ldap::Error> {
let mut pages = User::query().where_equals("employeeType", "staff").chunk(500);

while let Some(users) = pages.try_next().await? {
    for user in users {
        tracing::info!(dn = user.dn(), "checking");
    }
}
# Ok(())
# }
```

To show a list a page at a time, `paginate` returns Laravel's [`Paginator`](https://laravel.com/rust/docs/pagination), for the page the request's `page` parameter asks for:

```rust,no_run
use laravel::pagination::Paginator;
use laravel::prelude::*;
use laravel_ldap::Model;
use laravel_ldap::openldap::User;

pub async fn index() -> laravel::Result<Json<Paginator<User>>> {
    Ok(Json(User::query().order_by("cn").paginate(25).await?))
}
```

`.page(3)` fetches another page. LDAP has no offsets, so the directory is read up to the end of the results to count them, and only the page's entries are kept.

### Reading entries

Every model is an [`Entry`]: a DN and its attributes. Attribute names are found in any letter case, and every attribute can hold several values:

```rust,no_run
use laravel_ldap::Model;
use laravel_ldap::openldap::User;

# async fn example() -> Result<(), laravel_ldap::Error> {
let user = User::find_by_or_fail("uid", "jdoe").await?;

user.dn(); // "uid=jdoe,ou=People,dc=example,dc=com"
user.rdn(); // "uid=jdoe"
user.parent_dn(); // Some("ou=People,dc=example,dc=com")
user.name(); // "jdoe"
user.first("cn"); // Some("John Doe")
user.values("mail"); // ["jdoe@example.com", "john.doe@example.com"]
user.has("telephoneNumber"); // false
user.has_value("objectClass", "inetOrgPerson"); // true
user.first_bytes("jpegPhoto"); // the photo's bytes
user.guid(); // Some("b4cf4328-8602-1041-8a35-f38c165daae1")
# Ok(())
# }
```

An entry serializes as its DN and its attributes, so a handler can return it as JSON. Values that aren't text are written in base64, and attributes that hold a password are left out, as they are of the entry's `Debug` output.

### Creating, changing and deleting entries

```rust,no_run
use laravel_ldap::Model;
use laravel_ldap::openldap::{OrganizationalUnit, User};

# async fn example() -> Result<(), laravel_ldap::Error> {
OrganizationalUnit::create("ou=Contractors,{base}", [("ou", "Contractors")]).await?;

let mut user = User::create(
    "uid=bwayne,ou=Contractors,{base}",
    [("cn", "Bruce Wayne"), ("sn", "Wayne"), ("mail", "bwayne@example.com")],
)
.await?;

// Changes are kept until `save` sends them, as one modification.
user.set("title", "Consultant")
    .set("telephoneNumber", ["+1 555 0100", "+1 555 0101"])
    .remove("description");
user.save().await?;

// These go to the directory right away.
user.add_values("mail", "bruce@example.com").await?;
user.remove_values("mail", "bwayne@example.com").await?;

user.rename("bruce").await?; // uid=bruce,ou=Contractors,dc=example,dc=com
user.move_to("ou=People,{base}").await?; // uid=bruce,ou=People,dc=example,dc=com
user.refresh().await?; // read it again
user.delete().await?;
# Ok(())
# }
```

`set` takes text, lists, numbers, `bool`s, `Option`s and [`Binary`] data; no value removes the attribute. `is_dirty()` and `dirty()` say what `save` would send. `delete` refuses an entry with entries inside it, which `delete_recursive` deletes first. `Entry::new(dn)` makes any entry, which needs its `objectClass` before `save` adds it.

A failure says what the directory answered, such as `entryAlreadyExists (68)` for a DN that is taken, and [`Error::code`] gives the result code.

### Models

A model is a kind of entry: the object classes that pick it out of the directory, and the attribute that identifies it for good. The crate has these:

| Model | Finds | Identified by |
| --- | --- | --- |
| `openldap::User` | `inetOrgPerson` | `entryUUID` |
| `openldap::Group` | `groupOfNames` and `groupOfUniqueNames` | `entryUUID` |
| `openldap::OrganizationalUnit` | `organizationalUnit` | `entryUUID` |
| `active_directory::User` | `user`, but not `computer` | `objectGUID` |
| `active_directory::Group` | `group` | `objectGUID` |
| `active_directory::OrganizationalUnit` | `organizationalUnit` | `objectGUID` |
| [`Entry`] | Any entry | `entryUUID` |

The OpenLDAP models fit other directories that use the standard schema, such as 389 Directory Server. Declare a model for another kind of entry with `model!`:

```rust
use laravel_ldap::Model;

laravel_ldap::model! {
    /// The directory's printers.
    pub struct Printer {
        object_classes: ["top", "device"],
        guid_key: "entryUUID",
        connection: "corp",
    }
}

let printer = Printer::make("cn=floor-2,ou=Printers,{base}");
assert!(printer.has_value("objectClass", "device"));
```

`guid_key` and `connection` may be left out. For more control, such as a filter that isn't only object classes, implement [`Model`] yourself.

### Users and groups

Groups list their members' DNs in `member` or `uniqueMember`. A user's groups, and a group's members, come from those lists, so membership works without the `memberOf` attribute that some servers lack:

```rust,no_run
use laravel_ldap::{Entry, Model};
use laravel_ldap::openldap::{Group, User};

# async fn example() -> Result<(), laravel_ldap::Error> {
let user = User::find_by_or_fail("uid", "jdoe").await?;

let groups = user.groups().get().await?; // the groups that list the user
let every_group = user.all_groups().await?; // and the groups that list those, and so on
let on_call = user.is_member_of("cn=on-call,ou=Groups,{base}").await?; // directly or through other groups

let mut group = Group::find_or_fail("cn=on-call,ou=Groups,{base}").await?;
let users: Vec<User> = group.members().await?; // members that are users
let everyone: Vec<Entry> = group.members().await?; // every member
group.add_member(user.dn()).await?;
group.remove_member(user.dn()).await?;
group.has_member(user.dn()); // as the group was read
# Ok(())
# }
```

`user.groups()` is a query, so it can be narrowed down. A new `openldap::Group` is a `groupOfNames`, which must keep at least one member: give it one when you create it, and OpenLDAP refuses to remove the last one.

### Passwords

```rust,no_run
use laravel_ldap::Model;
use laravel_ldap::openldap::User;

# async fn example() -> Result<(), laravel_ldap::Error> {
let mut user = User::find_by_or_fail("uid", "jdoe").await?;

// As the application's account, such as when an administrator resets it.
user.set_password("correct horse battery staple").await?;

// As the user, who must give the current one.
user.change_password("correct horse battery staple", "a new one").await?;
# Ok(())
# }
```

OpenLDAP users' passwords change with the Password Modify extended operation, so the server hashes them as it is configured to. Active Directory users' passwords go in `unicodePwd`, as Active Directory asks. Passwords are only sent over [StartTLS or TLS](#tls): without it, both fail with an error that says so.

### Active Directory accounts

```rust,no_run
use laravel_ldap::{Model, attr};
use laravel_ldap::active_directory::User;

# async fn example() -> Result<(), laravel_ldap::Error> {
let mut user = User::find_by_or_fail("sAMAccountName", "jdoe").await?;

user.username(); // the sAMAccountName
user.principal_name(); // the userPrincipalName, jdoe@example.com
user.sid(); // Some("S-1-5-21-1004336348-1177238915-682003330-1105")
user.guid(); // the objectGUID, written as a GUID

if user.is_enabled() {
    user.disable();
    user.save().await?;
}

// Disabled accounts, with the bitwise matching rule.
let disabled = User::query()
    .filter(attr("userAccountControl").matches("1.2.840.113556.1.4.803", "2"))
    .get()
    .await?;
# Ok(())
# }
```

`find_by_guid` takes an `objectGUID` written as a GUID and searches for its bytes. A user's primary group, usually *Domain Users*, isn't in their `groups()`, because Active Directory doesn't list it in the group's `member`.

### Connections

Models use the default connection unless they say otherwise. A query, or a new entry, can use another:

```rust,no_run
use laravel_ldap::Model;
use laravel_ldap::openldap::User;

# async fn example() -> Result<(), laravel_ldap::Error> {
let partners = User::on("partners").get().await?;

let mut guest = User::make("uid=guest,ou=People,{base}");
guest.use_connection("partners").set("cn", "Guest").set("sn", "Guest");
guest.save().await?;

let connection = laravel_ldap::connection("partners")?;
let everything = connection.query().get().await?;
let root = connection.root_dse().await?; // what the server says about itself
# Ok(())
# }
```

A connection connects and binds as its account the first time it is used, keeps that connection for the operations that follow, and reconnects when it was lost. A search that fails because the connection was lost is tried once more on a new one.

### Commands

`ldap:test` connects and binds with each connection, or the one you name, and shows how it went, as the PHP package's command does. It exits with `1` when one fails:

```shell
laravel ldap:test
laravel ldap:test partners
```

`ldap:rootdse` shows what a server says about itself: its naming contexts, LDAP versions, and the controls and extensions it supports:

```shell
laravel ldap:rootdse --attributes=namingContexts,supportedControl
```

### Logging

With `LDAP_LOGGING` on, which it is unless you turn it off, connections, binds and sign-ins are written to your application's log at `info` (`LDAP bound`, `LDAP user bound`, `LDAP sign-in` with its outcome), hosts that can't be reached at `warn`, and searches and changes at `debug`, with how long they took. Passwords are never logged.

## Signing users in

Laravel's own `attempt` checks a password against a hash it keeps. A directory keeps its passwords itself, so a user signs in with [`laravel_ldap::attempt`]: it finds the user by `LDAP_LOGIN_ATTRIBUTE`, binds as them with the password they typed, and logs them in with Laravel's session guard.

The PHP package offers two ways, and so does this crate: the signed-in user is the directory entry itself, or a user in your database that the directory's user is copied into.

### Signing in with directory users

Register Laravel's session guard with the directory's users in `src/app.rs`:

```rust,no_run
use laravel::Application;
use laravel::foundation::ApplicationBuilder;
use laravel_ldap::{LdapServiceProvider, LdapUsers};
use laravel_ldap::openldap::User;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(LdapServiceProvider);
        })
        .with_auth(|auth, _| {
            auth.session::<LdapUsers<User>>();
        })
}
```

With Active Directory, use `laravel_ldap::active_directory::User`. Say which attribute users sign in by:

```ini
LDAP_LOGIN_ATTRIBUTE=uid
LDAP_LOGIN_FIELD=username
```

Then sign them in from your login form's handler:

```rust,no_run
use laravel::auth::{Auth, Authenticated};
use laravel::hash::Password;
use laravel::prelude::*;
use laravel_ldap::openldap::User;

#[laravel::input]
#[validate(anyone)]
pub struct Login {
    #[validate(required)]
    username: String,
    #[validate(required)]
    password: Password,
}

pub async fn login(auth: Auth<User>, form: Valid<Login>) -> laravel::Result<Redirect> {
    laravel_ldap::attempt(&auth, &form.username, &form.password).await?;

    Ok(Redirect::to("/dashboard"))
}

pub async fn dashboard(user: Authenticated<User>) -> String {
    format!("Hello, {}", user.display_name())
}
```

When the user is unknown, the password is wrong, or a [rule](#who-may-sign-in) says no, `attempt` fails with the validation error Laravel's `attempt` gives: *These credentials do not match our records.* on the `LDAP_LOGIN_FIELD` field. A browser goes back to the form with it, and a JSON client gets a `422`. Like Laravel's, the message is [translated](https://laravel.com/rust/docs/localization) when your `lang` files have its English text as a key.

Since Laravel Rust 0.6, Laravel's own `attempt` allows each login five attempts a minute. `laravel_ldap::attempt` doesn't count attempts, so count them in your handler with Laravel's [rate limiter](https://laravel.com/rust/docs/rate-limiting#limiting-your-own-code), for each login and client network as Laravel does. A `ValidRequest` holds the form and the request it came in:

```rust,no_run
use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::ValidRequest;
use laravel_ldap::openldap::User;

#[laravel::input]
#[validate(anyone)]
pub struct Login {
    #[validate(required)]
    username: String,
    #[validate(required)]
    password: Password,
}

pub async fn login(auth: Auth<User>, form: ValidRequest<Login>) -> laravel::Result<Redirect> {
    let key = format!(
        "ldap-login:{}|{}",
        form.username.trim().to_lowercase(),
        form.request().ip_network()
    );
    rate_limit::attempt(&key, Limit::per_minute(5)).await??;

    laravel_ldap::attempt(&auth, &form.username, &form.password).await?;
    rate_limit::clear(&key).await?;

    Ok(Redirect::to("/dashboard"))
}
```

The sixth attempt of a minute gets a `429` before the directory is asked, and the right password clears the count. Counting matters more with a directory than without one: many directories lock an account after a few wrong passwords.

The session keeps the user's GUID, and every request that asks for the user reads them from the directory: a user who is deleted from the directory, or no longer matches the [scopes](#who-may-sign-in), is signed out. While the directory can't be reached, those requests fail. Passwords belong to the directory, so Laravel's `update_password` fails, and *remember me* has nowhere to keep its token and does nothing. If you need either, or your application has to keep working while the directory is down, [keep your users in your database](#keeping-users-in-your-database).

With the `database` session driver, the session table's `user_id` column holds the user's GUID, so define it with `table.uuid("user_id")`, as [Laravel's session guide](https://laravel.com/rust/docs/session) shows for users with UUIDs, in place of `laravel::session::table!()`:

```rust,ignore
table.string("id").primary();
table.uuid("user_id").nullable().index();
table.string("ip_address").length(45).nullable();
table.text("user_agent").nullable();
table.long_text("payload");
table.timestamp("last_activity").index();
```

### Who may sign in

Scopes narrow down the query that finds the user, before any password is tried. Rules run after the directory accepted the password, with the user's entry. Both are set in `with_config`:

```rust,no_run
use laravel::Application;
use laravel_ldap::{Entry, LdapConfig, attr};

let app = Application::configure().with_config(|config, _| {
    let auth = &mut config.section_mut::<LdapConfig>().auth;

    auth.scope(|query| query.within("ou=People,{base}"))
        .scope(|query| query.filter(attr("employeeType").ne("contractor")))
        .only_members_of("cn=staff,ou=Groups,{base}")
        .rule(|user: Entry| async move { Ok(!user.has_value("description", "suspended")) });
});
# let _ = app;
```

`only_members_of` lets in members of the group, directly or through groups inside it. A user who fails a scope or a rule gets the same message as a wrong password.

Active Directory says why it refused a password it would otherwise accept, such as an expired password or a locked account. With `auth.explain_failures = true`, the message says so too: *Your password has expired.*, *Your account is disabled.*, *Your account is locked.*, and so on, each translated in the same way. It is off by default, because it tells whoever tries a password that the account exists.

### Keeping users in your database

To keep users in your own `users` table, implement [`LdapAuthenticatable`] for your user [model](https://laravel.com/rust/docs/models), which needs one of Laravel Rust's database features, such as `database-postgres` or `database-sqlite`. `from_ldap` gets the directory's user after their password was accepted, and returns your user, created or brought up to date:

```rust,no_run
use laravel::auth::{Authenticatable, RememberToken};
use laravel::hash::{self, Password, PasswordHash};
use laravel::model::{create, model, update};
use laravel::time::Timestamp;
use laravel_ldap::{LdapAuthenticatable, Model, openldap};

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub guid: Option<String>,
    #[serde(skip)]
    pub password: Option<PasswordHash>,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl LdapAuthenticatable for User {
    type Model = openldap::User;

    async fn from_ldap(ldap: openldap::User, password: Option<&Password>) -> laravel::Result<Option<Self>> {
        let Some(guid) = ldap.guid() else {
            return Ok(None);
        };
        let name = ldap.display_name();
        let email = ldap.email().unwrap_or_default().to_owned();

        let mut user = User::update_or_create(User::guid.eq(guid), create!(User { name, email, .. })).await?;

        // Keep a hash of the password, for signing in while the directory is down. The hash
        // stays while it fits the password: a new one would sign the user's other devices out.
        if let Some(password) = password {
            let fits = match &user.password {
                Some(kept) => hash::check(password, kept).await,
                None => false,
            };
            if !fits {
                update!(user { password }).await?;
            }
        }

        Ok(Some(user))
    }
}
```

Your `users` table needs a nullable, unique `guid` column, and a nullable `password`:

```rust,ignore
table.string("guid").nullable().unique();
table.string("password").nullable();
```

Register the session guard with your model's provider, `auth.session::<model::Users<User>>()`, and sign users in the same way, with `laravel_ldap::attempt(&auth, ..)`. Requests then find the user in your database, so the application keeps working while the directory is down, and *remember me* works. `fallback(true)` lets users in with the hash `from_ldap` kept when the directory can't be reached:

```rust,no_run
use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::prelude::*;
# use laravel::auth::Authenticatable;
# use laravel::hash::PasswordHash;
# use laravel_ldap::LdapAuthenticatable;
# #[derive(Clone)] pub struct User;
# impl Authenticatable for User {
#     type Id = i64;
#     fn auth_id(&self) -> i64 { 1 }
#     fn auth_password(&self) -> Option<&PasswordHash> { None }
#     fn remember_token(&self) -> Option<&str> { None }
# }
# impl LdapAuthenticatable for User {
#     type Model = laravel_ldap::openldap::User;
#     async fn from_ldap(_: Self::Model, _: Option<&Password>) -> laravel::Result<Option<Self>> { Ok(None) }
# }

#[laravel::input]
#[validate(anyone)]
pub struct Login {
    #[validate(required)]
    email: String,
    #[validate(required)]
    password: Password,
    #[serde(default)]
    remember: bool,
}

pub async fn login(auth: Auth<User>, form: Valid<Login>) -> laravel::Result<Redirect> {
    laravel_ldap::attempt(&auth, &form.email, &form.password)
        .remember(form.remember)
        .fallback(true)
        .await?;

    Ok(Redirect::to("/dashboard"))
}
```

Laravel signs a user out of their other sessions when their password hash changes, which is why `from_ldap` above makes a new hash only when the kept one no longer fits the password.

A user in your database can turn on Laravel's [two-factor authentication](https://laravel.com/rust/docs/two-factor-authentication), which needs a `two_factor` field on your user model and a challenge page. `laravel_ldap::attempt` then does what Laravel's own `attempt` does: once the directory has accepted the password, it fails with `TwoFactorRequired`, which `?` turns into the redirect to your challenge page, and the user is signed in when they enter their code there. Your login handler stays as it is. Users who are directory entries have nowhere to keep a second factor.

To bring every directory user in ahead of time, as the PHP package's `ldap:import` does, call `import` from a command of yours. It goes through the users the sign-in scopes find, a page at a time, and calls `from_ldap` without a password:

```rust,no_run
# mod models { pub type User = laravel_ldap::openldap::User; }
use laravel::console::{Console, command};

use crate::models::User;

/// Bring the directory's users into the database.
#[command("ldap:import")]
pub async fn import(console: &mut Console) -> laravel::Result<()> {
    let imported = laravel_ldap::import::<User>().await?;
    console.success(format!("Imported {imported} users."));

    Ok(())
}
# fn main() {}
```

### Checking a password yourself

`laravel_ldap::validate(&auth, login, password)` checks a login and a password as `attempt` does, and returns the user without signing them in. A connection can also check a DN and a password: `connection.attempt(dn, password)` binds on a connection of its own and says whether the directory accepted them. An empty DN or password is never sent, because many servers take a DN without a password as an anonymous bind.

## Testing your application

Your tests shouldn't need a directory. `laravel_ldap::fake()` swaps every connection for a directory kept in memory until it is dropped. Queries, models, changes and sign-ins all work against it, and it answers as a server does: a DN that is taken, a parent that doesn't exist or a wrong password are refused. Each connection's base DN exists without being added.

```rust,ignore
use laravel::testing::prelude::*;
use laravel_ldap::Model;
use laravel_ldap::openldap::{Group, OrganizationalUnit, User};

#[laravel::test]
async fn users_sign_in_with_their_directory_password(app: Application) -> laravel::Result<()> {
    let directory = laravel_ldap::fake();
    OrganizationalUnit::create("ou=People,{base}", [("ou", "People")]).await?;
    OrganizationalUnit::create("ou=Groups,{base}", [("ou", "Groups")]).await?;
    let user = User::create(
        "uid=jdoe,ou=People,{base}",
        [("cn", "John Doe"), ("sn", "Doe"), ("userPassword", "secret")],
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
```

The test posts to the login handler of [Signing in with directory users](#signing-in-with-directory-users), with `LDAP_LOGIN_ATTRIBUTE=uid` and `LDAP_LOGIN_FIELD=username`, and creates what the sign-in [scopes and rules](#who-may-sign-in) look for: a user in `ou=People` who isn't a contractor, in the `staff` group. Create whatever your own scopes and rules look for, or they turn your test users away as they would turn away anyone else.

A user binds with the `userPassword` you gave them, compared as it is written, or with the password `set_password` gave them.

| Method | What it does |
| --- | --- |
| `acting_as(dn)` | Let this DN sign in with any password, as the PHP package's `actingAs` does |
| `refuse_bind(dn, diagnostic)` | Refuse this DN's binds with *invalid credentials* and Active Directory's diagnostic message, such as `... data 532 ...` for an expired password |
| `entry(dn)`, `entries()` | What the directory holds, with operational attributes |
| `binds()` | The DNs users bound as, and whether their password was accepted |
| `assert_exists(dn)`, `assert_missing(dn)` | Whether an entry is in the directory |
| `assert_bound(dn)`, `assert_not_bound(dn)` | Whether a user bound as this DN with an accepted password |

`fake.connection("partners")` gives another connection's directory. The fake keeps `entryUUID`, `createTimestamp` and `modifyTimestamp` for every entry, works out `memberOf` from the groups' members, and gives every entry an `objectGUID`. It understands Active Directory's bitwise and in-chain matching rules, and refuses removing the last member of a `groupOfNames`, as OpenLDAP does.

## Coming from the PHP package

| directorytree/ldaprecord-laravel | laravel-ldap |
| --- | --- |
| `LdapRecord\Laravel\LdapServiceProvider` | `LdapServiceProvider` |
| `config/ldap.php` | `LdapConfig` |
| `LDAP_HOST`, `LDAP_USERNAME`, `LDAP_CONNECTIONS`, `LDAP_{NAME}_HOSTS` and the others | The same names |
| `Container::getConnection('alpha')` | `laravel_ldap::connection("alpha")?` |
| `User::where('cn', '=', 'John')`, `->orWhere(..)` | `User::query().where_equals("cn", "John")`, `.or_where_equals(..)` |
| `whereStartsWith`, `whereContains`, `whereHas`, `whereIn`, `whereBetween` and the rest | `where_starts_with`, `where_contains`, `where_has`, `where_in`, `where_between`, ... |
| `andFilter`, `orFilter`, `notFilter` | `filter(a & b)`, `filter(a \| b)`, `filter(!a)` |
| `rawFilter('(..)')` | `raw_filter("(..)")` |
| `in('ou=People,{base}')` | `within("ou=People,{base}")` |
| `listing()`, `read()`, `recursive()` | `list()`, `read()`, `recursive()` |
| `paginate(1000)` | `get()`, which pages by itself, and `page_size(..)` |
| `chunk(1000, fn ..)` | `chunk(1000)`, a stream of pages, as Laravel's `chunk_by_id` |
| `slice($page, $perPage)` | `paginate(per_page).page(page)`, which returns Laravel's `Paginator` |
| `orderBy('cn')` | `order_by("cn")` |
| `first()`, `firstOrFail()`, `find($dn)`, `findBy(..)`, `findByGuid(..)` | `first()`, `first_or_fail()`, `find(dn)`, `find_by(..)`, `find_by_guid(..)` |
| `getUnescapedQuery()` | `to_filter()?.to_string()` |
| `$user->getFirstAttribute('mail')`, `$user->mail` | `user.first("mail")`, `user.values("mail")` |
| `$user->mail = 'x'; $user->save()` | `user.set("mail", "x"); user.save().await?` |
| `User::create([..])` | `User::create(dn, [..])` |
| `addAttribute`, `removeAttribute` | `add_values`, `remove_values` |
| `rename(..)`, `move(..)`, `delete()`, `delete(recursive: true)` | `rename(..)`, `move_to(..)`, `delete()`, `delete_recursive()` |
| `getDn()`, `getRdn()`, `getParentDn()`, `getName()`, `getConvertedGuid()` | `dn()`, `rdn()`, `parent_dn()`, `name()`, `guid()` |
| `$user->groups()->get()`, `->recursive()->exists($group)` | `user.groups().get()`, `user.is_member_of(dn)` |
| `$group->members()->get()`, `attach`, `detach` | `group.members::<User>()`, `add_member`, `remove_member` |
| `$user->password = '..'`, `changePassword($old, $new)` | `set_password(..)`, `change_password(old, new)` |
| `isEnabled()`, `userAccountControl` | `is_enabled()`, `enable()`, `disable()` |
| `class Printer extends Model { $objectClasses }` | `laravel_ldap::model! { .. }` |
| An `ldap` provider in `config/auth.php` | `auth.session::<LdapUsers<User>>()` |
| `Auth::attempt(['mail' => .., 'password' => ..])` | `laravel_ldap::attempt(&auth, login, password)`, with `LDAP_LOGIN_ATTRIBUTE=mail` |
| `'rules' => [..]`, `'scopes' => [..]` | `auth.rule(..)`, `auth.only_members_of(..)`, `auth.scope(..)` |
| `'database' => ['model' => .., 'sync_attributes' => ..]` | `impl LdapAuthenticatable for User` |
| `'sync_passwords' => true`, the `fallback` credential | Store the hash in `from_ldap`, and `.fallback(true)` |
| `ListensForLdapBindFailure` | `auth.explain_failures = true` |
| `php artisan ldap:test`, `ldap:rootdse` | `laravel ldap:test`, `laravel ldap:rootdse` |
| `php artisan ldap:import` | `laravel_ldap::import::<User>()` in a command of yours |
| `DirectoryEmulator::setup('default')` | `laravel_ldap::fake()` |
| `$fake->actingAs($user)` | `fake.acting_as(user.dn())` |

Some things work differently:

- Queries page by themselves, so `get()` finds every entry, however many the server sends for one search.
- Sorting happens after the entries arrived, because ldap3 has no server-side sort control and many servers lack it.
- `LDAP_TLS` means LDAP over TLS and `LDAP_STARTTLS` means StartTLS, as in version 4 of the PHP package. Version 3 used `LDAP_SSL` and `LDAP_TLS` for them.
- With directory users signed in, *remember me* does nothing, as in the PHP package.
- A rule gets the user's entry, and nothing about a database model: in `from_ldap` you decide about your own users.
- The fake directory keeps its entries in memory, not in SQLite, and understands raw filters.

Not carried over: SASL binds, query caching (`LDAP_CACHE`), `ldap:browse`, the `make:ldap-*` generators, model events, the Windows single sign-on middleware, Active Directory's ranged retrieval of groups with more than 1500 members, and restoring deleted Active Directory objects.

## Development

The crate lives in the [laravel-rust/crates](https://github.com/laravel-rust/crates) workspace. Its tests run in booted Laravel Rust applications against the fake directory, with SQLite for the users kept in a database:

```shell
cargo test -p laravel-ldap
cargo clippy -p laravel-ldap --all-targets -- -D warnings
```

`tests/openldap.rs` runs the same kind of tests against a real OpenLDAP server, over plain LDAP, StartTLS and LDAPS, when it is told where one is. `tests/openldap/slapd.conf` sets the server up, and `tests/openldap/seed.ldif` holds the people, groups and accounts the tests expect:

```shell
LARAVEL_LDAP_OPENLDAP=127.0.0.1:389 \
LARAVEL_LDAP_OPENLDAP_TLS_PORT=636 \
LARAVEL_LDAP_OPENLDAP_CA=/path/to/ca.pem \
cargo test -p laravel-ldap --test openldap
```

The crate was run against OpenLDAP 2.6. It has not been run against Active Directory: its Active Directory models follow Microsoft's documentation and the PHP package, and were checked against the fake directory only. If something behaves differently on your directory, please open an issue.

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## Security vulnerabilities

Please report a security issue privately through the **Security** tab of the [repository](https://github.com/laravel-rust/crates) instead of opening a public issue.

## License

MIT. See [LICENSE.md](LICENSE.md).

[`Ldap`]: https://docs.rs/laravel-ldap/latest/laravel_ldap/struct.Ldap.html
[`LdapConfig`]: https://docs.rs/laravel-ldap/latest/laravel_ldap/struct.LdapConfig.html
[`Entry`]: https://docs.rs/laravel-ldap/latest/laravel_ldap/struct.Entry.html
[`Binary`]: https://docs.rs/laravel-ldap/latest/laravel_ldap/struct.Binary.html
[`Model`]: https://docs.rs/laravel-ldap/latest/laravel_ldap/trait.Model.html
[`attr`]: https://docs.rs/laravel-ldap/latest/laravel_ldap/fn.attr.html
[`Filter::parse`]: https://docs.rs/laravel-ldap/latest/laravel_ldap/struct.Filter.html#method.parse
[`Error::code`]: https://docs.rs/laravel-ldap/latest/laravel_ldap/enum.Error.html#method.code
[`LdapAuthenticatable`]: https://docs.rs/laravel-ldap/latest/laravel_ldap/trait.LdapAuthenticatable.html
[`laravel_ldap::attempt`]: https://docs.rs/laravel-ldap/latest/laravel_ldap/fn.attempt.html
