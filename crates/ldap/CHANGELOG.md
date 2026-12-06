# Changelog

All notable changes to `laravel-ldap` are documented here.

## 0.1.0

- `LdapServiceProvider`, which reads the `LDAP_*` variables of the PHP package: one connection, or several named in `LDAP_CONNECTIONS`, with several hosts each, StartTLS or LDAP over TLS, a certificate authority of your own, and a timeout.
- Connections that bind as the configured account when first used, keep one connection for the operations that follow, and reconnect when it was lost.
- A query builder: `filter` and `or_filter` with filters built from `attr`, the PHP package's `where_*` and `or_where_*` methods, raw filters, base DN and scope, selects, limits, sorting, paged searches, `chunk`, and `paginate` into Laravel's `Paginator`. Every value is escaped.
- `Entry`, with change tracking, `save`, `update`, `add_values`, `remove_values`, `rename`, `move_to`, `delete`, `delete_recursive` and `refresh`.
- Models for OpenLDAP and Active Directory users, groups and organizational units, and `model!` for your own. Group membership, direct and through nested groups. Password changes and resets. Active Directory account flags, GUIDs and SIDs.
- Signing users in by binding as them: `LdapUsers` for Laravel's session guard, `attempt` and `validate`, sign-in scopes and rules, Active Directory's reasons for refusing, and `LdapAuthenticatable` for users kept in your database, with `import` and a fallback to the stored password.
- The `ldap:test` and `ldap:rootdse` commands.
- `laravel_ldap::fake()`, a directory kept in memory for your tests.
