//! Triggers, which run a function when a table's rows change.

use laravel::db::Condition;

use crate::Error;
use crate::on::Requirement;
use crate::render;
use crate::sql::{fragment, quote, quote_path, replace_names};

/// A trigger that [`Table::trigger`](crate::Table::trigger) adds. Each option returns the
/// trigger, so you may chain them.
///
/// ```no_run
/// # async fn example(tx: &mut laravel::db::AnyTransaction<'_>) -> laravel::Result<()> {
/// use laravel::db::col;
/// use laravel_postgresql_enhanced::TransactionExt as _;
///
/// tx.postgres()
///     .alter("projects", |table| {
///         table.trigger("rollup_quota", "update_quota_by_projects()", "after insert or delete");
///         table
///             .trigger("archive_on_close", "archive_project()", "after update of status")
///             .for_each_row()
///             .when_condition(col("NEW.status").eq("closed"));
///     })
///     .await?;
/// # Ok(()) }
/// ```
#[derive(Clone, Debug)]
pub struct TriggerDefinition {
    name: String,
    function: String,
    fire: String,
    for_each_row: Option<bool>,
    old_table: Option<String>,
    new_table: Option<String>,
    when: Option<Condition>,
    pub(crate) or_replace: bool,
}

impl TriggerDefinition {
    pub(crate) const fn new(name: String, function: String, fire: String) -> Self {
        Self {
            name,
            function,
            fire,
            for_each_row: None,
            old_table: None,
            new_table: None,
            when: None,
            or_replace: false,
        }
    }

    /// Call the function once for every changed row.
    pub const fn for_each_row(&mut self) -> &mut Self {
        self.for_each_row = Some(true);
        self
    }

    /// Call the function once for every statement, however many rows it changes. The default.
    pub const fn for_each_statement(&mut self) -> &mut Self {
        self.for_each_row = Some(false);
        self
    }

    /// Give the function the changed rows as they were, as a table of this name. Only `after`
    /// triggers have it.
    pub fn old_table(&mut self, name: impl Into<String>) -> &mut Self {
        self.old_table = Some(name.into());
        self
    }

    /// Give the function the changed rows as they are now, as a table of this name. Only `after`
    /// triggers have it.
    pub fn new_table(&mut self, name: impl Into<String>) -> &mut Self {
        self.new_table = Some(name.into());
        self
    }

    /// Call the function only for the rows that meet `condition`, which reads the row through
    /// `NEW` and `OLD`, such as `col("NEW.status").eq("closed")`. Only with
    /// [`for_each_row`](Self::for_each_row).
    pub fn when_condition(&mut self, condition: impl Into<Condition>) -> &mut Self {
        self.when = Some(condition.into());
        self
    }

    /// Replace a trigger of the same name on the table. Needs PostgreSQL 14 or later.
    pub const fn or_replace(&mut self) -> &mut Self {
        self.or_replace = true;
        self
    }

    pub(crate) fn requirement(&self) -> Option<Requirement> {
        self.or_replace
            .then(|| Requirement::new(14, "a trigger's `or_replace`"))
    }

    pub(crate) fn sql(&self, table: &str) -> laravel::Result<String> {
        let mut function = fragment("trigger function", self.function.trim())?.to_owned();
        if !function.ends_with(')') {
            function.push_str("()");
        }
        let mut sql = format!(
            "create {}trigger {} {} on {}",
            if self.or_replace { "or replace " } else { "" },
            quote(&self.name),
            fragment("trigger timing and events", self.fire.trim())?,
            quote_path(table)
        );
        if self.new_table.is_some() || self.old_table.is_some() {
            sql.push_str(" referencing");
            if let Some(new) = &self.new_table {
                sql.push_str(&format!(" new table as {}", quote(new)));
            }
            if let Some(old) = &self.old_table {
                sql.push_str(&format!(" old table as {}", quote(old)));
            }
        }
        match self.for_each_row {
            Some(true) => sql.push_str(" for each row"),
            Some(false) => sql.push_str(" for each statement"),
            None => {}
        }
        if let Some(condition) = &self.when {
            if self.for_each_row != Some(true) {
                return Err(Error::invalid(format!(
                    "The trigger `{}` has a condition, which needs `for_each_row`.",
                    self.name
                ))
                .into());
            }
            let condition = render::condition(condition.clone())?;
            // `NEW` and `OLD` are keywords here, and `col("NEW.status")` quotes them.
            let condition = replace_names(&condition, |name| match name {
                "\"NEW\"" => Some("NEW"),
                "\"OLD\"" => Some("OLD"),
                _ => None,
            })?;
            sql.push_str(&format!(" when ({condition})"));
        }
        sql.push_str(&format!(" execute function {function}"));
        Ok(sql)
    }
}
