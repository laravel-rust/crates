//! PostgreSQL's query plans.

use std::future::IntoFuture;
use std::pin::Pin;

use laravel::db::AssertSqlSafe;
use laravel::db::{self, Builder};

use crate::on::check_driver;

/// The plan of a query, from [`QueryExt::explain`](crate::QueryExt::explain). Awaiting it returns
/// the plan as text, one line per node.
///
/// Without [`analyze`](Self::analyze), PostgreSQL only plans the query. With it, PostgreSQL runs
/// the query and adds what happened: rows, time, buffers and WAL for each node.
#[must_use = "a plan is asked for only when you `.await` it"]
pub struct Explain<M> {
    query: Builder<M>,
    analyze: bool,
    connection: Option<String>,
}

impl<M> std::fmt::Debug for Explain<M> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Explain")
            .field("analyze", &self.analyze)
            .field("connection", &self.connection)
            .finish_non_exhaustive()
    }
}

impl<M> Explain<M> {
    pub(crate) const fn new(query: Builder<M>) -> Self {
        Self {
            query,
            analyze: false,
            connection: None,
        }
    }

    /// Run the query too, and report what each step did. The query's rows are discarded, but a
    /// query that writes still writes.
    pub const fn analyze(mut self) -> Self {
        self.analyze = true;
        self
    }

    /// Ask the server of this connection, instead of the default connection.
    pub fn connection(mut self, name: impl Into<String>) -> Self {
        self.connection = Some(name.into());
        self
    }

    const fn options(&self) -> &'static str {
        if self.analyze {
            "analyze true, buffers true, settings true, verbose true, wal true"
        } else {
            "settings true, summary true, verbose true"
        }
    }

    /// Return the `explain` statement, with the query's placeholders, for review and tests.
    ///
    /// # Errors
    ///
    /// Fails when the query can't compile.
    pub fn to_sql(&self) -> laravel::Result<String> {
        Ok(format!(
            "explain ({}) {}",
            self.options(),
            self.query.to_sql()?.text()
        ))
    }

    async fn plan(self) -> laravel::Result<String> {
        let compiled = crate::sql::compile("explain", &self.query)?;
        let connection = match &self.connection {
            Some(name) => db::connection(name)?,
            None => db::default_connection()?,
        };
        check_driver("explain", connection.driver())?;
        let mut query = connection.query(AssertSqlSafe(format!(
            "explain ({}) {}",
            self.options(),
            compiled.text()
        )));
        for value in compiled.bindings() {
            query = query.bind(value);
        }
        let rows = query.select().await?;
        let lines = rows
            .iter()
            .map(|row| row.try_get::<String>(0))
            .collect::<laravel::Result<Vec<_>>>()?;
        Ok(lines.join("\n"))
    }
}

impl<M: Send + 'static> IntoFuture for Explain<M> {
    type Output = laravel::Result<String>;
    type IntoFuture = Pin<Box<dyn Future<Output = laravel::Result<String>> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.plan())
    }
}
