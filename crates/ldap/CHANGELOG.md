# Changelog

All notable changes to `laravel-ldap` are documented here.

## 0.6.0

For Laravel Rust 0.7, which came out on 26 December 2026 and which 0.5 can't be built with. Version 0.5 stays the one for applications on Laravel Rust 0.6, 0.4 for Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-ldap@0.5`.

Nothing changes in how the package is used.

## 0.5.0

For Laravel Rust 0.6, which came out on 26 December 2026 and which 0.4 can't be built with. Version 0.4 stays the one for applications on Laravel Rust 0.5, 0.3 for Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-ldap@0.4`.

### Changed

- Laravel Rust 0.6 brought two-factor authentication, which Laravel's own `attempt` asks for. `laravel_ldap::attempt` asks for it too: when the directory accepts the password of a user of your database who turned it on, the attempt fails with Laravel's `TwoFactorRequired`, which sends them to your challenge page, and they are signed in once they enter their code. Your login handler stays as it is.

### Fixed

- The README's `from_ldap` keeps the stored hash of a password while it fits the password. It made a new hash at every sign-in, and Laravel signs a user out of their other sessions when their hash changes, so signing in on a second device signed the first one out. A `from_ldap` written after the README's needs the same change.
- The README shows how to count sign-in attempts in your login handler. Since Laravel Rust 0.6, Laravel's own `attempt` allows each login five attempts a minute by itself, which `laravel_ldap::attempt` doesn't do, and the README only pointed to Laravel's guide.

Nothing else changes in how the package is used.

## 0.4.0

For Laravel Rust 0.5, which came out on 22 December 2026 and which 0.3 can't be built with. Version 0.3 stays the one for applications on Laravel Rust 0.4, 0.2 for Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-ldap@0.3`.

### Changed

- What a refused sign-in says is translated as Laravel's own message is since Laravel Rust 0.5. `attempt` looks *These credentials do not match our records.*, and each reason Active Directory gives with `auth.explain_failures`, up in your application's translations by its English text. Without a translation, each reads as before.

Nothing else changes in how the package is used.

## 0.3.0

For Laravel Rust 0.4, which came out on 16 December 2026 and which 0.2 can't be built with. Version 0.2 stays the one for applications on Laravel Rust 0.3, and 0.1 for Laravel Rust 0.2: `cargo add laravel-ldap@0.2`.

Nothing changes in how the package is used.

## 0.2.0

For Laravel Rust 0.3, which came out on 8 December 2026 and which 0.1 can't be built with. Version 0.1 stays the one for applications on Laravel Rust 0.2: `cargo add laravel-ldap@0.1`.

Nothing changes in how the package is used.

## 0.1.1

- Documentation changes only. The code is the same as 0.1.0.
- The test in *Testing your application* creates the `staff` group that the sign-in rule of *Who may sign in* looks for, so it passes in an application set up as the README says, and the README says which login handler and variables the test expects.
- The `ldap:import` command of *Keeping users in your database*, and of `import`'s documentation, imports `crate::models::User`, which compiles inside your application; `app::models::User` didn't.
- The example of signing in with the stored password while the directory is down shows its `Login` form, with the `remember` field it uses, and redirects to `/dashboard`.
- *Requirements* and *Keeping users in your database* say that a user model needs one of Laravel Rust's database features.

## 0.1.0

- `LdapServiceProvider`, which reads the `LDAP_*` variables of the PHP package: one connection, or several named in `LDAP_CONNECTIONS`, with several hosts each, StartTLS or LDAP over TLS, a certificate authority of your own, and a timeout.
- Connections that bind as the configured account when first used, keep one connection for the operations that follow, and reconnect when it was lost.
- A query builder: `filter` and `or_filter` with filters built from `attr`, the PHP package's `where_*` and `or_where_*` methods, raw filters, base DN and scope, selects, limits, sorting, paged searches, `chunk`, and `paginate` into Laravel's `Paginator`. Every value is escaped.
- `Entry`, with change tracking, `save`, `update`, `add_values`, `remove_values`, `rename`, `move_to`, `delete`, `delete_recursive` and `refresh`.
- Models for OpenLDAP and Active Directory users, groups and organizational units, and `model!` for your own. Group membership, direct and through nested groups. Password changes and resets. Active Directory account flags, GUIDs and SIDs.
- Signing users in by binding as them: `LdapUsers` for Laravel's session guard, `attempt` and `validate`, sign-in scopes and rules, Active Directory's reasons for refusing, and `LdapAuthenticatable` for users kept in your database, with `import` and a fallback to the stored password.
- The `ldap:test` and `ldap:rootdse` commands.
- `laravel_ldap::fake()`, a directory kept in memory for your tests.
