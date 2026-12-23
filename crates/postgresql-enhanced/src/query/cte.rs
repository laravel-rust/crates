//! Common table expressions: named queries a select reads from, with PostgreSQL's options.

use laravel::db::AssertSqlSafe;
use laravel::db::{self, Builder, Connection, FromRow, Query, Value};

use crate::Error;
use crate::on::check_driver;
use crate::sql::{compile, fragment, quote, quote_list, renumber};

/// A query a [`With`] names: a query builder, or SQL.
pub trait IntoCteQuery {
    /// The query's SQL, with `$1`-style placeholders, and their values.
    ///
    /// # Errors
    ///
    /// Fails when the query can't compile.
    fn into_cte_query(self) -> laravel::Result<(String, Vec<Value<'static>>)>;
}

impl<M> IntoCteQuery for Builder<M> {
    fn into_cte_query(self) -> laravel::Result<(String, Vec<Value<'static>>)> {
        let sql = compile("with_query", &self)?;
        Ok((sql.text().to_owned(), sql.bindings().to_vec()))
    }
}

impl IntoCteQuery for &'static str {
    fn into_cte_query(self) -> laravel::Result<(String, Vec<Value<'static>>)> {
        Ok((fragment("query", self.trim())?.to_owned(), Vec::new()))
    }
}

impl IntoCteQuery for AssertSqlSafe<String> {
    fn into_cte_query(self) -> laravel::Result<(String, Vec<Value<'static>>)> {
        Ok((fragment("query", self.0.trim())?.to_owned(), Vec::new()))
    }
}

#[derive(Debug)]
struct Cte {
    name: String,
    columns: Vec<String>,
    query: laravel::Result<(String, Vec<Value<'static>>)>,
    materialized: Option<bool>,
    search: Option<String>,
    cycle: Option<String>,
}

/// Name a query for a select to read from, as a common table expression.
///
/// ```no_run
/// # #[derive(laravel::db::FromRow)] struct Active { id: i64, last_login_at: Option<laravel::time::Timestamp> }
/// # async fn example() -> laravel::Result<()> {
/// use laravel::db::{self, col};
/// use laravel_postgresql_enhanced::with_query;
///
/// let last_logins = db::table("logins")
///     .select(("user_id", col("created_at").max().alias("last_login_at")))
///     .group_by(["user_id"]);
///
/// let active: Vec<Active> = with_query("last_logins", last_logins)
///     .materialized()
///     .select(
///         db::table("users")
///             .select(["users.id", "last_logins.last_login_at"])
///             .join("last_logins", col("last_logins.user_id").eq(col("users.id"))),
///     )
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
#[must_use]
#[derive(Debug)]
pub struct With {
    ctes: Vec<Cte>,
    recursive: bool,
}

/// Start a [`With`] with one named query.
pub fn with_query(name: impl Into<String>, query: impl IntoCteQuery) -> With {
    With {
        ctes: Vec::new(),
        recursive: false,
    }
    .with(name, query)
}

impl With {
    /// Name another query, which may read the ones before it.
    pub fn with(mut self, name: impl Into<String>, query: impl IntoCteQuery) -> Self {
        self.ctes.push(Cte {
            name: name.into(),
            columns: Vec::new(),
            query: query.into_cte_query(),
            materialized: None,
            search: None,
            cycle: None,
        });
        self
    }

    fn last(&mut self) -> &mut Cte {
        self.ctes
            .last_mut()
            .unwrap_or_else(|| unreachable!("a `With` starts with a query"))
    }

    /// Let the queries read themselves, as `with recursive`, for trees and graphs. A recursive
    /// query is a `union` of a starting query and one that reads the query's own name.
    pub const fn recursive(mut self) -> Self {
        self.recursive = true;
        self
    }

    /// Name the last query's columns.
    pub fn columns(mut self, columns: impl laravel::db::schema::IntoColumns) -> Self {
        self.last().columns = columns.into_columns();
        self
    }

    /// Run the last query once and keep its rows, instead of letting PostgreSQL fold it into the
    /// select that reads it.
    pub fn materialized(mut self) -> Self {
        self.last().materialized = Some(true);
        self
    }

    /// Fold the last query into the select that reads it, even when the select reads it more than
    /// once.
    pub fn not_materialized(mut self) -> Self {
        self.last().materialized = Some(false);
        self
    }

    /// Number the rows of a recursive query in an order, as PostgreSQL's `search` clause, such as
    /// `breadth first by id set ordercol`. Needs PostgreSQL 14 or later.
    pub fn search(mut self, clause: impl Into<String>) -> Self {
        self.last().search = Some(clause.into());
        self
    }

    /// Stop a recursive query at a loop in the data, as PostgreSQL's `cycle` clause, such as
    /// `id set is_cycle using path`. Use it whenever the data can have loops, or the query runs
    /// forever. Needs PostgreSQL 14 or later.
    pub fn cycle(mut self, clause: impl Into<String>) -> Self {
        self.last().cycle = Some(clause.into());
        self
    }

    /// The select that reads the named queries.
    pub fn select<M>(self, query: Builder<M>) -> WithQuery<M> {
        WithQuery {
            with: self,
            query,
            connection: None,
        }
    }
}

/// A select with named queries, from [`With::select`].
#[must_use]
pub struct WithQuery<M> {
    with: With,
    query: Builder<M>,
    connection: Option<String>,
}

impl<M> std::fmt::Debug for WithQuery<M> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WithQuery")
            .field("with", &self.with)
            .field("connection", &self.connection)
            .finish_non_exhaustive()
    }
}

impl<M> WithQuery<M> {
    /// Run on this connection, instead of the default connection.
    pub fn connection(mut self, name: impl Into<String>) -> Self {
        self.connection = Some(name.into());
        self
    }

    /// Return the statement, with `$1`-style placeholders, and the values they bind, in order.
    ///
    /// # Errors
    ///
    /// Fails when a query can't compile.
    pub fn to_sql(&self) -> laravel::Result<(String, Vec<Value<'static>>)> {
        let mut sql = String::from(if self.with.recursive {
            "with recursive "
        } else {
            "with "
        });
        let mut bindings: Vec<Value<'static>> = Vec::new();
        for (position, cte) in self.with.ctes.iter().enumerate() {
            if position > 0 {
                sql.push_str(", ");
            }
            let (text, values) = cte.query.clone()?;
            sql.push_str(&quote(&cte.name));
            if !cte.columns.is_empty() {
                sql.push_str(&format!(" ({})", quote_list(&cte.columns)));
            }
            sql.push_str(match cte.materialized {
                Some(true) => " as materialized (",
                Some(false) => " as not materialized (",
                None => " as (",
            });
            sql.push_str(&renumber(&text, bindings.len())?);
            sql.push(')');
            if let Some(search) = &cte.search {
                sql.push_str(&format!(" search {}", fragment("search clause", search)?));
            }
            if let Some(cycle) = &cte.cycle {
                sql.push_str(&format!(" cycle {}", fragment("cycle clause", cycle)?));
            }
            bindings.extend(values);
        }
        let main = compile("with_query", &self.query)?;
        sql.push(' ');
        sql.push_str(&renumber(main.text(), bindings.len())?);
        bindings.extend(main.bindings().iter().cloned());
        Ok((sql, bindings))
    }

    fn connection_for(&self) -> laravel::Result<Connection> {
        let connection = match &self.connection {
            Some(name) => db::connection(name)?,
            None => db::default_connection()?,
        };
        check_driver("with_query", connection.driver())?;
        Ok(connection)
    }

    /// The statement as a raw query on its connection, for reading `Row`s or setting query
    /// options.
    ///
    /// # Errors
    ///
    /// Fails when a query can't compile, or the connection isn't PostgreSQL.
    pub fn into_query(self) -> laravel::Result<Query<'static>> {
        let connection = self.connection_for()?;
        let (sql, bindings) = self.to_sql()?;
        let mut query = connection.query(AssertSqlSafe(sql));
        for value in bindings {
            query = query.bind(value);
        }
        Ok(query)
    }

    async fn checked(self) -> laravel::Result<Query<'static>> {
        let needs_14 = self
            .with
            .ctes
            .iter()
            .any(|cte| cte.search.is_some() || cte.cycle.is_some());
        if needs_14 {
            let connection = self.connection_for()?;
            let version = connection
                .query("select current_setting('server_version_num')::bigint")
                .scalar::<i64>()
                .await?
                .unwrap_or_default();
            if version < 140_000 {
                return Err(Error::Version {
                    feature: "`search` and `cycle`".to_owned(),
                    needed: 14,
                    found: format!("{}.{}", version / 10_000, version % 10_000),
                }
                .into());
            }
        }
        self.into_query()
    }

    /// Run the select and read every row as `T`.
    ///
    /// # Errors
    ///
    /// Fails when a query can't compile, the connection isn't PostgreSQL, or the query fails.
    pub async fn get<T: FromRow>(self) -> laravel::Result<Vec<T>> {
        self.checked().await?.select_as::<T>().await
    }

    /// Run the select and read its first row as `T`, if it has one.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    pub async fn first<T: FromRow>(self) -> laravel::Result<Option<T>> {
        self.checked().await?.select_one_as::<T>().await
    }
}
