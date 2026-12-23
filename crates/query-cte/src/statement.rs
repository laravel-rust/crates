//! Putting a statement together from the parts the query builder compiles: the `with` clause,
//! then the select, insert, update or delete, with every value in placeholder order.

use laravel::db::{Builder, Driver, Expr, Value};

use crate::Error;
use crate::expression::Expression;
use crate::internals::{self, PROBE};
use crate::sql;

/// A part of a statement that the query builder compiled, with the values its placeholders bind.
/// The placeholders of a part are numbered from 1 on PostgreSQL.
#[derive(Debug)]
pub(crate) struct Piece {
    pub(crate) text: String,
    pub(crate) bindings: Vec<Value<'static>>,
}

impl Piece {
    pub(crate) const fn new(text: String, bindings: Vec<Value<'static>>) -> Self {
        Self { text, bindings }
    }

    pub(crate) const fn empty() -> Self {
        Self::new(String::new(), Vec::new())
    }
}

/// A statement being written, and its values.
#[derive(Debug)]
pub(crate) struct Statement {
    pub(crate) driver: Driver,
    pub(crate) sql: String,
    pub(crate) bindings: Vec<Value<'static>>,
}

impl Statement {
    pub(crate) const fn new(driver: Driver) -> Self {
        Self {
            driver,
            sql: String::new(),
            bindings: Vec::new(),
        }
    }

    pub(crate) fn push(&mut self, sql: &str) {
        self.sql.push_str(sql);
    }

    /// Append a part, renumbering its PostgreSQL placeholders after the values before it.
    pub(crate) fn piece(&mut self, piece: Piece) -> Result<(), Error> {
        let placeholders = sql::placeholders(self.driver, &piece.text)?;
        if placeholders != piece.bindings.len() {
            return Err(Error::invalid(format!(
                "The SQL `{}` has {placeholders} placeholders for {} values. Bind values with `db::raw!` instead of writing placeholders.",
                piece.text,
                piece.bindings.len()
            )));
        }
        match self.driver {
            Driver::Postgres => self
                .sql
                .push_str(&sql::renumber(&piece.text, self.bindings.len())?),
            Driver::MySql | Driver::MariaDb | Driver::Sqlite => self.sql.push_str(&piece.text),
        }
        self.bindings.extend(piece.bindings);
        Ok(())
    }

    /// Write `expressions` as a `with` clause, compiling their queries on the connection `main`
    /// runs on.
    pub(crate) fn with_clause<M>(
        &mut self,
        main: &Builder<M>,
        expressions: &[Expression],
    ) -> laravel::Result<()> {
        let driver = self.driver;
        let recursive = expressions.iter().any(|expression| expression.recursive);
        self.push(if recursive {
            "with recursive "
        } else {
            "with "
        });
        for (index, expression) in expressions.iter().enumerate() {
            expression.validate()?;
            if index > 0 {
                self.push(", ");
            }
            self.push(&sql::quote(driver, &expression.name));
            if !expression.columns.is_empty() {
                self.push(&format!(
                    " ({})",
                    sql::quote_list(driver, &expression.columns)
                ));
            }
            self.push(" as ");
            // MySQL and MariaDB have no materialization hints, and choose for themselves.
            match (expression.materialized, driver) {
                (Some(true), Driver::Postgres | Driver::Sqlite) => self.push("materialized "),
                (Some(false), Driver::Postgres | Driver::Sqlite) => self.push("not materialized "),
                _ => {}
            }
            self.push("(");
            self.piece(expression.query.compile(main, driver)?)?;
            self.push(")");
            if let Some(cycle) = &expression.cycle {
                let columns = sql::quote_list(driver, &cycle.columns);
                match driver {
                    Driver::Postgres => self.push(&format!(
                        " cycle {columns} set {} using {}",
                        sql::quote(driver, &cycle.mark),
                        sql::quote(driver, &cycle.path)
                    )),
                    Driver::MariaDb => self.push(&format!(" cycle {columns} restrict")),
                    Driver::MySql | Driver::Sqlite => {
                        return Err(Error::unsupported(
                            "Cycle detection",
                            "PostgreSQL 14 or later and MariaDB 10.5.2 or later",
                            driver,
                        )
                        .into());
                    }
                }
            }
        }
        Ok(())
    }
}

/// `sql`, a model query's select, with every column of the model's `table` first, as the query
/// builder selects them for a model: a joined table's columns would otherwise replace the model's
/// columns of the same names, such as `id`.
pub(crate) fn with_model_columns(driver: Driver, sql: &str, table: &str) -> String {
    let all = format!("{}.*", sql::quote_path(driver, table));
    if let Some(rest) = sql.strip_prefix("select * from ") {
        format!("select {all} from {rest}")
    } else if let Some(rest) = sql.strip_prefix("select distinct * from ") {
        format!("select distinct {all} from {rest}")
    } else if let Some(rest) = sql.strip_prefix("select distinct ") {
        format!("select distinct {all}, {rest}")
    } else if let Some(rest) = sql.strip_prefix("select ") {
        format!("select {all}, {rest}")
    } else {
        // A union of model queries selects the models' columns in each of its queries.
        sql.to_owned()
    }
}

/// The `where` clause of `query`, such as ` where "user_id" in (..)`, compiled on its connection.
pub(crate) fn filter<M>(query: &Builder<M>, driver: Driver) -> laravel::Result<Piece> {
    let filters = internals::filters(query);
    if filters.is_empty() {
        return Ok(Piece::empty());
    }
    let mut probe = internals::on_connection_of(query, PROBE);
    for condition in filters {
        probe = probe.filter(condition.clone());
    }
    let compiled = internals::compile(&probe)?;
    let prefix = format!("select * from {}", sql::quote(driver, PROBE));
    let text = sql::between(compiled.text(), &prefix, "")?;
    Ok(Piece::new(text.to_owned(), compiled.bindings().to_vec()))
}

/// `expr` compiled on the connection `query` runs on, for the `set` clause of an update.
pub(crate) fn expression<M>(
    query: &Builder<M>,
    driver: Driver,
    expr: Expr,
) -> laravel::Result<Piece> {
    let compiled =
        internals::compile(&internals::on_connection_of(query, PROBE).select([expr.alias(PROBE)]))?;
    let probe = sql::quote(driver, PROBE);
    let text = sql::between(
        compiled.text(),
        "select ",
        &format!(" as {probe} from {probe}"),
    )?;
    Ok(Piece::new(text.to_owned(), compiled.bindings().to_vec()))
}
