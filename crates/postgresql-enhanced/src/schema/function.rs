//! `create function` and `drop function`.

use crate::Error;
use crate::on::{On, Operation, change};
use crate::sql::{dollar_quote, fragment, name, quote, quote_path};

/// What a function may do, which decides when PostgreSQL may skip calling it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Volatility {
    /// Returns the same result for the same arguments, forever, and changes nothing. PostgreSQL
    /// may compute it once, and may index it.
    Immutable,
    /// Returns the same result for the same arguments within one statement, and changes nothing.
    Stable,
    /// May return something else each call, or change the database. The default.
    Volatile,
}

/// Whether a function may run in a parallel query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parallel {
    /// It may run in parallel workers.
    Safe,
    /// It may run in a parallel query, but only in its leader.
    Restricted,
    /// It stops a query from running in parallel. The default.
    Unsafe,
}

/// Whose privileges a function runs with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    /// The privileges of the role that created the function.
    Definer,
    /// The privileges of the role that calls it. The default.
    Invoker,
}

#[derive(Clone, Debug)]
enum Returns {
    Type(String),
    Table(Vec<(String, String)>),
}

/// A function to create, from [`Postgres::create_function`](crate::Postgres::create_function).
///
/// ```no_run
/// # async fn example(tx: &mut laravel::db::AnyTransaction<'_>) -> laravel::Result<()> {
/// use laravel_postgresql_enhanced::{Parallel, TransactionExt as _, Volatility};
///
/// tx.postgres()
///     .create_function("sales_tax")
///     .parameter("subtotal", "numeric")
///     .returns("numeric")
///     .language("plpgsql")
///     .body("begin return subtotal * 0.06; end;")
///     .await?;
///
/// // One SQL expression, which PostgreSQL 14 and later can inline into the query that calls it.
/// tx.postgres()
///     .create_function("sales_tax_inline")
///     .parameter("subtotal", "numeric")
///     .returns("numeric")
///     .language("sql:expression")
///     .body("subtotal * 0.06")
///     .volatility(Volatility::Immutable)
///     .parallel(Parallel::Safe)
///     .await?;
/// # Ok(()) }
/// ```
#[must_use = "a change runs only when you `.await` it"]
pub struct CreateFunction<'a> {
    on: On<'a>,
    name: String,
    or_replace: bool,
    parameters: Vec<(String, String)>,
    returns: Option<Returns>,
    language: Option<String>,
    body: Option<String>,
    volatility: Option<Volatility>,
    leakproof: Option<bool>,
    called_on_null: Option<bool>,
    security: Option<Security>,
    parallel: Option<Parallel>,
    cost: Option<u32>,
    search_path: Option<Vec<String>>,
}

impl<'a> CreateFunction<'a> {
    pub(crate) const fn new(on: On<'a>, name: String) -> Self {
        Self {
            on,
            name,
            or_replace: false,
            parameters: Vec::new(),
            returns: None,
            language: None,
            body: None,
            volatility: None,
            leakproof: None,
            called_on_null: None,
            security: None,
            parallel: None,
            cost: None,
            search_path: None,
        }
    }

    /// Replace a function with the same name and parameter types. Its return type must stay the
    /// same.
    pub const fn or_replace(mut self) -> Self {
        self.or_replace = true;
        self
    }

    /// Add a parameter, such as `("subtotal", "numeric")`.
    pub fn parameter(mut self, name: impl Into<String>, sql_type: impl Into<String>) -> Self {
        self.parameters.push((name.into(), sql_type.into()));
        self
    }

    /// Return a value of this type, such as `numeric` or `setof users`.
    pub fn returns(mut self, sql_type: impl Into<String>) -> Self {
        self.returns = Some(Returns::Type(sql_type.into()));
        self
    }

    /// Return rows of these columns, such as `[("id", "bigint"), ("email", "text")]`.
    ///
    /// In a `plpgsql` body, these names are variables too, so qualify the table's columns of the
    /// same names, and return exactly these types. A `sql` body needs neither.
    pub fn returns_table<N: Into<String>, T: Into<String>>(
        mut self,
        columns: impl IntoIterator<Item = (N, T)>,
    ) -> Self {
        self.returns = Some(Returns::Table(
            columns
                .into_iter()
                .map(|(name, sql_type)| (name.into(), sql_type.into()))
                .collect(),
        ));
        self
    }

    /// The language the body is written in, such as `plpgsql` or `sql`.
    ///
    /// `sql:expression` makes the body one SQL expression, such as `subtotal * 0.06`, which
    /// PostgreSQL 14 and later store as `return (..)` and can inline into the calling query. On
    /// PostgreSQL 13 it becomes `select (..)`.
    pub fn language(mut self, language: impl Into<String>) -> Self {
        self.language = Some(language.into());
        self
    }

    /// The function's body. On PostgreSQL 14 and later, a body in `sql` is stored as
    /// `begin atomic .. end`, so PostgreSQL checks it now and tracks what it reads. Other languages
    /// are stored between dollar quotes as they're written.
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// Declare what the function may do.
    pub const fn volatility(mut self, volatility: Volatility) -> Self {
        self.volatility = Some(volatility);
        self
    }

    /// Declare that the function reveals nothing about its arguments but its result, so it may run
    /// before row level security checks. Only a superuser may declare it.
    pub const fn leakproof(mut self, leakproof: bool) -> Self {
        self.leakproof = Some(leakproof);
        self
    }

    /// Whether the function runs when an argument is NULL. With `false`, a NULL argument makes
    /// the result NULL without calling it.
    pub const fn called_on_null(mut self, called: bool) -> Self {
        self.called_on_null = Some(called);
        self
    }

    /// Whose privileges the function runs with.
    pub const fn security(mut self, security: Security) -> Self {
        self.security = Some(security);
        self
    }

    /// Whether the function may run in a parallel query.
    pub const fn parallel(mut self, parallel: Parallel) -> Self {
        self.parallel = Some(parallel);
        self
    }

    /// The planner's estimate of what a call costs, in units of `cpu_operator_cost`.
    pub const fn cost(mut self, cost: u32) -> Self {
        self.cost = Some(cost);
        self
    }

    /// The schemas the body finds unqualified names in while it runs, such as
    /// `["pg_catalog", "public"]`.
    pub fn search_path(mut self, schemas: impl laravel::db::schema::IntoColumns) -> Self {
        self.search_path = Some(schemas.into_columns());
        self
    }

    fn sql(&self, version: u32) -> Result<String, Error> {
        let missing = |what: &str| {
            Error::invalid(format!(
                "The function `{}` needs {what}; set it on the change.",
                self.name
            ))
        };
        let returns = self
            .returns
            .as_ref()
            .ok_or_else(|| missing("a return type"))?;
        let language = self
            .language
            .as_deref()
            .ok_or_else(|| missing("a language"))?;
        let body = self.body.as_deref().ok_or_else(|| missing("a body"))?;
        let (language, expression) = match language {
            "sql:expression" => ("sql", true),
            language => (name("language", language, false)?, false),
        };

        let parameters = self
            .parameters
            .iter()
            .map(|(parameter, sql_type)| {
                Ok(format!(
                    "{} {}",
                    quote(parameter),
                    fragment("parameter type", sql_type)?
                ))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let returns = match returns {
            Returns::Type(sql_type) => fragment("return type", sql_type)?.to_owned(),
            Returns::Table(columns) => {
                let columns = columns
                    .iter()
                    .map(|(column, sql_type)| {
                        Ok(format!(
                            "{} {}",
                            quote(column),
                            fragment("column type", sql_type)?
                        ))
                    })
                    .collect::<Result<Vec<_>, Error>>()?;
                format!("table({})", columns.join(", "))
            }
        };

        let mut sql = format!(
            "create {}function {}({}) returns {returns} language {language}",
            if self.or_replace { "or replace " } else { "" },
            quote_path(&self.name),
            parameters.join(", ")
        );
        if let Some(volatility) = self.volatility {
            sql.push_str(match volatility {
                Volatility::Immutable => " immutable",
                Volatility::Stable => " stable",
                Volatility::Volatile => " volatile",
            });
        }
        if let Some(leakproof) = self.leakproof {
            sql.push_str(if leakproof {
                " leakproof"
            } else {
                " not leakproof"
            });
        }
        if let Some(called) = self.called_on_null {
            sql.push_str(if called {
                " called on null input"
            } else {
                " returns null on null input"
            });
        }
        if let Some(security) = self.security {
            sql.push_str(match security {
                Security::Definer => " security definer",
                Security::Invoker => " security invoker",
            });
        }
        if let Some(parallel) = self.parallel {
            sql.push_str(match parallel {
                Parallel::Safe => " parallel safe",
                Parallel::Restricted => " parallel restricted",
                Parallel::Unsafe => " parallel unsafe",
            });
        }
        if let Some(cost) = self.cost {
            sql.push_str(&format!(" cost {cost}"));
        }
        if let Some(schemas) = &self.search_path {
            let schemas: Vec<String> = schemas.iter().map(|schema| quote(schema)).collect();
            sql.push_str(&format!(" set search_path to {}", schemas.join(", ")));
        }

        let standard_bodies = version >= 140_000;
        let body = body.trim();
        sql.push(' ');
        match (language, expression, standard_bodies) {
            ("sql", true, true) => {
                sql.push_str(&format!("return ({})", fragment("expression", body)?))
            }
            ("sql", true, false) => {
                sql.push_str("as ");
                sql.push_str(&dollar_quote(&format!(
                    " select ({}) ",
                    fragment("expression", body)?
                )));
            }
            ("sql", false, true) => {
                sql.push_str(&format!(
                    "begin atomic {}; end",
                    body.trim_end_matches(';').trim_end()
                ));
            }
            _ => {
                sql.push_str("as ");
                sql.push_str(&dollar_quote(&format!(" {body} ")));
            }
        }
        Ok(sql)
    }
}

impl<'a> Operation<'a> for CreateFunction<'a> {
    fn on(&mut self) -> &mut On<'a> {
        &mut self.on
    }

    fn on_ref(&self) -> &On<'a> {
        &self.on
    }

    fn what(&self) -> &'static str {
        "create_function"
    }

    fn depends_on_version(&self) -> bool {
        self.language
            .as_deref()
            .is_some_and(|language| matches!(language, "sql" | "sql:expression"))
    }

    fn statements(&self, version: u32) -> laravel::Result<Vec<String>> {
        Ok(vec![self.sql(version)?])
    }
}

change!(CreateFunction);

/// A function to drop, from [`Postgres::drop_function`](crate::Postgres::drop_function) or
/// [`drop_function_if_exists`](crate::Postgres::drop_function_if_exists).
#[must_use = "a change runs only when you `.await` it"]
pub struct DropFunction<'a> {
    on: On<'a>,
    name: String,
    if_exists: bool,
    arguments: Option<Vec<String>>,
    cascade: bool,
}

impl<'a> DropFunction<'a> {
    pub(crate) const fn new(on: On<'a>, name: String, if_exists: bool) -> Self {
        Self {
            on,
            name,
            if_exists,
            arguments: None,
            cascade: false,
        }
    }

    /// The function's argument types, such as `["numeric"]`, which pick one of several functions
    /// with the same name.
    pub fn arguments(mut self, types: impl laravel::db::schema::IntoColumns) -> Self {
        self.arguments = Some(types.into_columns());
        self
    }

    /// Also drop what depends on the function, such as triggers that call it.
    pub const fn cascade(mut self) -> Self {
        self.cascade = true;
        self
    }
}

impl<'a> Operation<'a> for DropFunction<'a> {
    fn on(&mut self) -> &mut On<'a> {
        &mut self.on
    }

    fn on_ref(&self) -> &On<'a> {
        &self.on
    }

    fn what(&self) -> &'static str {
        "drop_function"
    }

    fn statements(&self, _version: u32) -> laravel::Result<Vec<String>> {
        let mut sql = format!(
            "drop function {}{}",
            if self.if_exists { "if exists " } else { "" },
            quote_path(&self.name)
        );
        if let Some(arguments) = &self.arguments {
            let arguments = arguments
                .iter()
                .map(|argument| fragment("argument type", argument).map(str::to_owned))
                .collect::<Result<Vec<_>, Error>>()?;
            sql.push_str(&format!("({})", arguments.join(", ")));
        }
        if self.cascade {
            sql.push_str(" cascade");
        }
        Ok(vec![sql])
    }
}

change!(DropFunction);
