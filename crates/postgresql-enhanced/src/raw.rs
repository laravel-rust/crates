//! Raw SQL with bound values, built the way `db::raw!` builds it.
//!
//! `db::raw!` takes SQL written in the source. The helpers here write SQL at run time, such as a
//! rendered column followed by an operator, so they make the [`Raw`] the way the macro's
//! expansion does: SQL first, then values, each with the SQL that follows it. This is the only
//! module that uses those calls.

use laravel::db::sqlx::AssertSqlSafe;
use laravel::db::{self, Raw, Value};

/// A [`Raw`] that starts with SQL written at run time.
pub(crate) struct RawSql {
    raw: Raw,
}

impl RawSql {
    /// Start with `sql`, which the caller vouches for.
    pub(crate) fn new(sql: impl Into<String>) -> Self {
        Self {
            raw: db::raw!(AssertSqlSafe(sql.into())),
        }
    }

    /// Bind a value, which becomes a placeholder.
    pub(crate) fn value<'a>(mut self, value: impl Into<Value<'a>>) -> Self {
        self.raw.__value(value);
        self
    }

    /// Continue with SQL from the source.
    pub(crate) fn sql(mut self, sql: &'static str) -> Self {
        self.raw.__sql(sql);
        self
    }

    pub(crate) fn finish(self) -> Raw {
        self.raw
    }
}
