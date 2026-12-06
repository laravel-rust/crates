//! Domains: types based on another type, with a check every value must pass.

use laravel::db::Condition;

use crate::on::{On, Operation, change};
use crate::render;
use crate::sql::{fragment, quote, quote_path, quote_paths, replace_names};

/// A check in a domain, where `col("VALUE")` and `col("value")` both mean the value being checked.
pub(crate) fn domain_check(check: &Condition) -> laravel::Result<String> {
    let sql = render::condition(check.clone())?;
    Ok(replace_names(&sql, |name| {
        (name == "\"VALUE\"").then_some("VALUE")
    })?)
}

/// The name PostgreSQL gives a domain's check, which this crate names it explicitly.
fn constraint_name(domain: &str) -> String {
    let name = domain.rsplit('.').next().unwrap_or(domain);
    quote(&format!("{name}_check"))
}

/// A domain to create, from [`Postgres::create_domain`](crate::Postgres::create_domain).
///
/// ```no_run
/// # async fn example(tx: &mut laravel::db::AnyTransaction<'_>) -> laravel::Result<()> {
/// use laravel::db::col;
/// use laravel_postgresql_enhanced::TransactionExt as _;
///
/// tx.postgres().create_domain("price", "numeric(9, 2)").check(col("VALUE").ge(0)).await?;
/// # Ok(()) }
/// ```
#[must_use = "a change runs only when you `.await` it"]
pub struct CreateDomain<'a> {
    on: On<'a>,
    name: String,
    base_type: String,
    check: Option<Condition>,
}

impl<'a> CreateDomain<'a> {
    pub(crate) const fn new(on: On<'a>, name: String, base_type: String) -> Self {
        Self {
            on,
            name,
            base_type,
            check: None,
        }
    }

    /// A condition every value must pass, such as `col("VALUE").ge(0)` or
    /// `db::raw!("VALUE ~ '^[A-Z]{2}-[0-9]+$'")`. The check is named `{domain}_check`.
    pub fn check(mut self, check: impl Into<Condition>) -> Self {
        self.check = Some(check.into());
        self
    }
}

impl<'a> Operation<'a> for CreateDomain<'a> {
    fn on(&mut self) -> &mut On<'a> {
        &mut self.on
    }

    fn on_ref(&self) -> &On<'a> {
        &self.on
    }

    fn what(&self) -> &'static str {
        "create_domain"
    }

    fn statements(&self, _version: u32) -> laravel::Result<Vec<String>> {
        let mut sql = format!(
            "create domain {} as {}",
            quote_path(&self.name),
            fragment("domain base type", &self.base_type)?
        );
        if let Some(check) = &self.check {
            sql.push_str(&format!(
                " constraint {} check ({})",
                constraint_name(&self.name),
                domain_check(check)?
            ));
        }
        Ok(vec![sql])
    }
}

change!(CreateDomain);

/// A domain's check to replace or remove, from
/// [`Postgres::change_domain_constraint`](crate::Postgres::change_domain_constraint) or
/// [`drop_domain_constraint`](crate::Postgres::drop_domain_constraint).
///
/// PostgreSQL checks the values already stored in columns of the domain against a new check, and
/// the change fails if one doesn't pass.
#[must_use = "a change runs only when you `.await` it"]
pub struct ChangeDomainConstraint<'a> {
    on: On<'a>,
    name: String,
    check: Option<Condition>,
}

impl<'a> ChangeDomainConstraint<'a> {
    pub(crate) const fn new(on: On<'a>, name: String, check: Option<Condition>) -> Self {
        Self { on, name, check }
    }
}

impl<'a> Operation<'a> for ChangeDomainConstraint<'a> {
    fn on(&mut self) -> &mut On<'a> {
        &mut self.on
    }

    fn on_ref(&self) -> &On<'a> {
        &self.on
    }

    fn what(&self) -> &'static str {
        if self.check.is_some() {
            "change_domain_constraint"
        } else {
            "drop_domain_constraint"
        }
    }

    fn statements(&self, _version: u32) -> laravel::Result<Vec<String>> {
        let domain = quote_path(&self.name);
        let constraint = constraint_name(&self.name);
        let mut statements = vec![format!(
            "alter domain {domain} drop constraint if exists {constraint}"
        )];
        if let Some(check) = &self.check {
            statements.push(format!(
                "alter domain {domain} add constraint {constraint} check ({})",
                domain_check(check)?
            ));
        }
        Ok(statements)
    }
}

change!(ChangeDomainConstraint);

/// Domains to drop, from [`Postgres::drop_domain`](crate::Postgres::drop_domain) or
/// [`drop_domain_if_exists`](crate::Postgres::drop_domain_if_exists).
#[must_use = "a change runs only when you `.await` it"]
pub struct DropDomains<'a> {
    on: On<'a>,
    names: Vec<String>,
    if_exists: bool,
    cascade: bool,
}

impl<'a> DropDomains<'a> {
    pub(crate) const fn new(on: On<'a>, names: Vec<String>, if_exists: bool) -> Self {
        Self {
            on,
            names,
            if_exists,
            cascade: false,
        }
    }

    /// Also drop the columns of the domains' types.
    pub const fn cascade(mut self) -> Self {
        self.cascade = true;
        self
    }
}

impl<'a> Operation<'a> for DropDomains<'a> {
    fn on(&mut self) -> &mut On<'a> {
        &mut self.on
    }

    fn on_ref(&self) -> &On<'a> {
        &self.on
    }

    fn what(&self) -> &'static str {
        "drop_domain"
    }

    fn statements(&self, _version: u32) -> laravel::Result<Vec<String>> {
        if self.names.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![format!(
            "drop domain {}{}{}",
            if self.if_exists { "if exists " } else { "" },
            quote_paths(&self.names),
            if self.cascade { " cascade" } else { "" }
        )])
    }
}

change!(DropDomains);
