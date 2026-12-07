# Changelog

All notable changes to `laravel-query-cte` are documented here.

## 0.1.1

Fixes to the README, found by installing 0.1.0 from crates.io in a new application and running every example on SQLite, PostgreSQL, MySQL and MariaDB:

- The running totals read `paid_on` as a `laravel::time::civil::Date`, and say that it's a `date` column. As a `String`, it failed to decode from a `date` column on PostgreSQL, MySQL and MariaDB, and worked only on SQLite, which keeps dates as text. The crate's tests read a `date` column the same way now.
- The `Category` model of "Models" declares the `products` relation and the `Product` model, which the `load` example reads. Before, only the example's hidden lines had them, so the example didn't compile as written.

## 0.1.0

First release, the counterpart of [staudenmeir/laravel-cte](https://github.com/staudenmeir/laravel-cte) for PHP:

- `with_expression`, `with_recursive_expression`, `with_materialized_expression`, `with_non_materialized_expression` and `with_recursive_expression_and_cycle_detection` on the query builder, through the `QueriesExpressions` trait, as one statement with `with` or `with recursive` before the query.
- An expression's query may be a query builder, a union of two for a recursive expression, SQL text, or `db::raw!` with bound values. `columns`, `materialized`, `not_materialized`, `cycle_mark` and `cycle_path` change the last expression.
- Every part of the statement is written for the database of the connection it runs on: PostgreSQL's placeholders are numbered across the parts, SQLite's unions lose the subqueries that would hide a recursive expression's own name, materialized hints are left out on MySQL and MariaDB, and cycle detection is written as PostgreSQL 14 and MariaDB 10.5.2 read it, and refused on MySQL and SQLite.
- `get`, `first`, `sole`, `value`, `pluck`, `count`, `exists`, `cursor`, `paginate`, `into_query` and `to_sql`.
- Models: `ReturnsModels` returns models from a model query with expressions, with the model's columns first, and `FromExpression::from_expression` reads a model's rows from an expression.
- `insert_using`, `update` with the crate's own `values!`, and `delete`, with the expressions where each database takes them. Updates and deletes are refused on MariaDB, which has no `with` before them.
- Statements run on the query's connection, in an open transaction, and on the write connection when the query locks rows or asks for it.
