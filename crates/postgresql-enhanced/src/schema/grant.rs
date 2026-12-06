//! The grants a second database role needs most often.

use crate::on::{On, Operation, change};
use crate::sql::{dollar_quote, quote, text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    Connect,
    ReadOnly,
    ReadWrite,
}

/// Privileges to grant a role, from [`Postgres::grant_connect`](crate::Postgres::grant_connect),
/// [`grant_read_only`](crate::Postgres::grant_read_only) or
/// [`grant_read_write`](crate::Postgres::grant_read_write).
///
/// A grant on the tables of a schema covers the tables that exist now. With
/// [`include_future`](Self::include_future), it also covers the tables that the role running the
/// grant creates later.
///
/// ```no_run
/// # async fn example(tx: &mut laravel::db::AnyTransaction<'_>) -> laravel::Result<()> {
/// use laravel_postgresql_enhanced::TransactionExt as _;
///
/// tx.postgres().grant_connect("reporting").await?;
/// tx.postgres().grant_read_only("reporting").schema("public").include_future().await?;
/// # Ok(()) }
/// ```
#[must_use = "a change runs only when you `.await` it"]
pub struct Grant<'a> {
    on: On<'a>,
    access: Access,
    role: String,
    schema: String,
    include_future: bool,
}

impl<'a> Grant<'a> {
    pub(crate) fn connect(on: On<'a>, role: String) -> Self {
        Self::new(on, Access::Connect, role)
    }

    pub(crate) fn read_only(on: On<'a>, role: String) -> Self {
        Self::new(on, Access::ReadOnly, role)
    }

    pub(crate) fn read_write(on: On<'a>, role: String) -> Self {
        Self::new(on, Access::ReadWrite, role)
    }

    fn new(on: On<'a>, access: Access, role: String) -> Self {
        Self {
            on,
            access,
            role,
            schema: "public".to_owned(),
            include_future: false,
        }
    }

    /// The schema whose tables the grant covers. The default is `public`.
    pub fn schema(mut self, schema: impl Into<String>) -> Self {
        self.schema = schema.into();
        self
    }

    /// Also cover the tables, and for read-write the sequences, that the role running the grant
    /// creates in the schema later.
    pub const fn include_future(mut self) -> Self {
        self.include_future = true;
        self
    }
}

/// A role as `grant` names it: quoted, except the words PostgreSQL reads as roles.
pub(crate) fn role(name: &str) -> String {
    match name.to_ascii_lowercase().as_str() {
        "public" | "current_user" | "session_user" | "current_role" => name.to_ascii_lowercase(),
        _ => quote(name),
    }
}

impl<'a> Operation<'a> for Grant<'a> {
    fn on(&mut self) -> &mut On<'a> {
        &mut self.on
    }

    fn on_ref(&self) -> &On<'a> {
        &self.on
    }

    fn what(&self) -> &'static str {
        match self.access {
            Access::Connect => "grant_connect",
            Access::ReadOnly => "grant_read_only",
            Access::ReadWrite => "grant_read_write",
        }
    }

    fn statements(&self, _version: u32) -> laravel::Result<Vec<String>> {
        let role = role(&self.role);
        let schema = quote(&self.schema);
        let statements = match self.access {
            // The database's name comes from the server, so the statement is built there.
            Access::Connect => vec![format!(
                "do {}",
                dollar_quote(&format!(
                    " begin execute format('grant connect on database %I to %s', current_database(), {}); end ",
                    text(&role)?
                ))
            )],
            Access::ReadOnly => {
                let mut statements = vec![
                    format!("grant usage on schema {schema} to {role}"),
                    format!("grant select on all tables in schema {schema} to {role}"),
                ];
                if self.include_future {
                    statements.push(format!(
                        "alter default privileges in schema {schema} grant select on tables to {role}"
                    ));
                }
                statements
            }
            Access::ReadWrite => {
                let mut statements = vec![
                    format!("grant usage on schema {schema} to {role}"),
                    format!(
                        "grant select, insert, update, delete on all tables in schema {schema} to {role}"
                    ),
                    format!("grant usage on all sequences in schema {schema} to {role}"),
                ];
                if self.include_future {
                    statements.push(format!(
                        "alter default privileges in schema {schema} grant select, insert, update, delete on tables to {role}"
                    ));
                    statements.push(format!(
                        "alter default privileges in schema {schema} grant usage on sequences to {role}"
                    ));
                }
                statements
            }
        };
        Ok(statements)
    }
}

change!(Grant);
