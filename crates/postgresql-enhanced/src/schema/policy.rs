//! Row level security policies.

use laravel::db::Condition;

use super::grant::role;
use crate::Error;
use crate::render;
use crate::sql::{quote, quote_path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    All,
    Select,
    Insert,
    Update,
    Delete,
}

/// A policy that [`Table::policy`](crate::Table::policy) creates or
/// [`Table::alter_policy`](crate::Table::alter_policy) changes. Each option returns the policy, so
/// you may chain them.
///
/// Once a table has [row level security](crate::Table::row_level_security), a role sees and
/// changes only the rows a policy lets it. Policies that allow are combined with `or`, and
/// [`restrictive`](Self::restrictive) ones with `and`. The table's owner and superusers aren't
/// bound by them unless the table [forces them](crate::Table::force_row_level_security).
///
/// ```no_run
/// # async fn example(tx: &mut laravel::db::AnyTransaction<'_>) -> laravel::Result<()> {
/// use laravel::db;
/// use laravel_postgresql_enhanced::TransactionExt as _;
///
/// tx.postgres()
///     .alter("invoices", |table| {
///         table.row_level_security();
///         table
///             .policy("invoices_of_tenant")
///             .to("app")
///             .using(db::raw!("tenant_id = nullif(current_setting('app.tenant_id', true), '')::bigint"));
///         table
///             .policy("invoices_insert_of_tenant")
///             .for_insert()
///             .to("app")
///             .with_check(db::raw!("tenant_id = nullif(current_setting('app.tenant_id', true), '')::bigint"));
///     })
///     .await?;
/// # Ok(()) }
/// ```
///
/// A setting that a connection has set once reads as an empty string after its transaction, so
/// `nullif(.., '')` turns it into NULL, which matches no rows, before the cast.
#[derive(Clone, Debug)]
pub struct PolicyDefinition {
    name: String,
    alter: bool,
    restrictive: bool,
    command: Option<Command>,
    roles: Vec<String>,
    using: Option<Condition>,
    with_check: Option<Condition>,
}

impl PolicyDefinition {
    pub(crate) const fn new(name: String, alter: bool) -> Self {
        Self {
            name,
            alter,
            restrictive: false,
            command: None,
            roles: Vec::new(),
            using: None,
            with_check: None,
        }
    }

    /// Make the policy restrict what the other policies allow, instead of allowing more.
    pub const fn restrictive(&mut self) -> &mut Self {
        self.restrictive = true;
        self
    }

    /// Apply the policy to every command. The default.
    pub const fn for_all(&mut self) -> &mut Self {
        self.command = Some(Command::All);
        self
    }

    /// Apply the policy to `select` only.
    pub const fn for_select(&mut self) -> &mut Self {
        self.command = Some(Command::Select);
        self
    }

    /// Apply the policy to `insert` only, which takes [`with_check`](Self::with_check).
    pub const fn for_insert(&mut self) -> &mut Self {
        self.command = Some(Command::Insert);
        self
    }

    /// Apply the policy to `update` only.
    pub const fn for_update(&mut self) -> &mut Self {
        self.command = Some(Command::Update);
        self
    }

    /// Apply the policy to `delete` only.
    pub const fn for_delete(&mut self) -> &mut Self {
        self.command = Some(Command::Delete);
        self
    }

    /// Apply the policy to a role. Call it again for more roles. Without one, the policy applies
    /// to every role.
    pub fn to(&mut self, role: impl Into<String>) -> &mut Self {
        self.roles.push(role.into());
        self
    }

    /// The rows the policy lets a role see, update or delete.
    pub fn using(&mut self, condition: impl Into<Condition>) -> &mut Self {
        self.using = Some(condition.into());
        self
    }

    /// The rows a role may write. Without it, an update must leave rows that
    /// [`using`](Self::using) lets through.
    pub fn with_check(&mut self, condition: impl Into<Condition>) -> &mut Self {
        self.with_check = Some(condition.into());
        self
    }

    pub(crate) fn sql(&self, table: &str) -> laravel::Result<String> {
        let mut sql = if self.alter {
            if self.restrictive || self.command.is_some() {
                return Err(Error::invalid(format!(
                    "The policy `{}` can't change whether it's restrictive or which command it applies to; drop it and create it again.",
                    self.name
                ))
                .into());
            }
            format!(
                "alter policy {} on {}",
                quote(&self.name),
                quote_path(table)
            )
        } else {
            let mut sql = format!(
                "create policy {} on {}",
                quote(&self.name),
                quote_path(table)
            );
            if self.restrictive {
                sql.push_str(" as restrictive");
            }
            sql.push_str(match self.command.unwrap_or(Command::All) {
                Command::All => " for all",
                Command::Select => " for select",
                Command::Insert => " for insert",
                Command::Update => " for update",
                Command::Delete => " for delete",
            });
            sql
        };
        if !self.roles.is_empty() {
            let roles: Vec<String> = self.roles.iter().map(|name| role(name)).collect();
            sql.push_str(&format!(" to {}", roles.join(", ")));
        }
        if let Some(using) = &self.using {
            sql.push_str(&format!(" using ({})", render::condition(using.clone())?));
        }
        if let Some(check) = &self.with_check {
            sql.push_str(&format!(
                " with check ({})",
                render::condition(check.clone())?
            ));
        }
        Ok(sql)
    }
}
