//! Tests of the reader and of the advice.
//!
//! The helpers here read a statement and say one thing about it, so that a test can put
//! the statement and what is expected of it side by side.

use super::index::{KnownIndex, KnownTable, Role, Suggestion, Verdict, Why, advise};
use super::reading::MAX_COLUMNS;
use super::sql::{ColumnRef, ColumnUse, Shape, TableRef, Use, Verb, shape};

mod builder;
mod clauses;
mod conditions;
mod existing;
mod joined;
mod nested;
mod never_fail;
mod sources;
mod statements;
mod tokens;
mod wanted;

/// The shape of a statement that has to be readable.
fn read(statement: &str) -> Shape {
    shape(statement).unwrap_or_else(|| panic!("could not read: {statement}"))
}

fn written(column: &ColumnRef) -> String {
    match &column.qualifier {
        Some(qualifier) => format!("{qualifier}.{}", column.column),
        None => column.column.clone(),
    }
}

/// The tables of a statement, each as `name` or `name as alias`.
fn tables(statement: &str) -> Vec<String> {
    read(statement)
        .tables
        .iter()
        .map(|table| match &table.alias {
            Some(alias) => format!("{} as {alias}", table.name),
            None => table.name.clone(),
        })
        .collect()
}

/// The comparisons with values of a statement, each as the column and what it lets an
/// index do.
fn uses(statement: &str) -> Vec<(String, Use)> {
    read(statement)
        .filters
        .iter()
        .map(|filter| (written(&filter.column), filter.kind))
        .collect()
}

fn joins(statement: &str) -> Vec<(String, String)> {
    read(statement)
        .joins
        .iter()
        .map(|(one, other)| (written(one), written(other)))
        .collect()
}

fn order(statement: &str) -> Vec<(String, bool)> {
    read(statement)
        .order
        .iter()
        .map(|(column, descending)| (written(column), *descending))
        .collect()
}

fn group(statement: &str) -> Vec<String> {
    read(statement).group.iter().map(written).collect()
}

fn equal(column: &str) -> (String, Use) {
    (column.to_owned(), Use::Equal)
}

fn range(column: &str) -> (String, Use) {
    (column.to_owned(), Use::Range)
}

fn unusable(column: &str) -> (String, Use) {
    (column.to_owned(), Use::Unusable)
}

fn pair(one: &str, other: &str) -> (String, String) {
    (one.to_owned(), other.to_owned())
}

fn index(name: &str, columns: &[&str]) -> KnownIndex {
    KnownIndex {
        name: name.to_owned(),
        columns: columns.iter().map(|column| (*column).to_owned()).collect(),
        unique: false,
        primary: false,
    }
}

fn unique(name: &str, columns: &[&str]) -> KnownIndex {
    KnownIndex {
        unique: true,
        ..index(name, columns)
    }
}

fn primary(name: &str, columns: &[&str]) -> KnownIndex {
    KnownIndex {
        unique: true,
        primary: true,
        ..index(name, columns)
    }
}

fn table(name: &str, columns: &[&str], indexes: Vec<KnownIndex>) -> KnownTable {
    KnownTable {
        name: name.to_owned(),
        columns: columns.iter().map(|column| (*column).to_owned()).collect(),
        indexes,
    }
}

/// A small shop, with nothing indexed but what a migration indexes by itself.
fn shop() -> Vec<KnownTable> {
    vec![
        table(
            "customers",
            &[
                "id",
                "email",
                "name",
                "country",
                "referrer_id",
                "created_at",
            ],
            vec![
                primary("customers_pkey", &["id"]),
                unique("customers_email_unique", &["email"]),
            ],
        ),
        table(
            "orders",
            &[
                "id",
                "customer_id",
                "status",
                "total",
                "created_at",
                "shipped_at",
            ],
            vec![primary("orders_pkey", &["id"])],
        ),
        table(
            "order_items",
            &["id", "order_id", "product_id", "kind", "quantity"],
            vec![primary("order_items_pkey", &["id"])],
        ),
        table(
            "products",
            &["id", "slug", "name", "price", "stock"],
            vec![
                primary("products_pkey", &["id"]),
                unique("products_slug_unique", &["slug"]),
            ],
        ),
        table(
            "posts",
            &["id", "author_id", "title", "published_at"],
            vec![primary("posts_pkey", &["id"])],
        ),
        table(
            "comments",
            &["id", "post_id", "author_id", "approved", "created_at"],
            vec![primary("comments_pkey", &["id"])],
        ),
        table(
            "wide",
            &["id", "a", "b", "c", "d", "e", "f"],
            vec![primary("wide_pkey", &["id"])],
        ),
    ]
}

/// The shop with more indexes on one of its tables.
fn shop_with(name: &str, indexes: Vec<KnownIndex>) -> Vec<KnownTable> {
    let mut tables = shop();
    let table = tables
        .iter_mut()
        .find(|table| table.name == name)
        .expect("a table of the shop");

    table.indexes.extend(indexes);
    tables
}

/// The verdicts for a statement that has to be readable.
fn verdicts(statement: &str, tables: &[KnownTable]) -> Vec<Verdict> {
    let shape = shape(statement).unwrap_or_else(|| panic!("could not read: {statement}"));
    let verdicts = advise(&shape, tables);

    check(&verdicts, tables, statement);
    verdicts
}

fn suggestion(table: &str, columns: &[(&str, Role)]) -> Suggestion {
    Suggestion {
        table: table.to_owned(),
        columns: columns
            .iter()
            .map(|(column, _)| (*column).to_owned())
            .collect(),
        roles: columns.iter().map(|(_, role)| *role).collect(),
        extends: None,
        certain: true,
    }
}

fn suggest(table: &str, columns: &[(&str, Role)]) -> Verdict {
    Verdict::Suggest(suggestion(table, columns))
}

fn extend(table: &str, columns: &[(&str, Role)], existing: &str) -> Verdict {
    Verdict::Suggest(Suggestion {
        extends: Some(existing.to_owned()),
        ..suggestion(table, columns)
    })
}

fn uncertain(table: &str, columns: &[(&str, Role)]) -> Verdict {
    Verdict::Suggest(Suggestion {
        certain: false,
        ..suggestion(table, columns)
    })
}

fn served(table: &str, index: &str) -> Verdict {
    Verdict::Served {
        table: table.to_owned(),
        index: index.to_owned(),
    }
}

fn nothing(table: &str, why: Why) -> Verdict {
    Verdict::Nothing {
        table: table.to_owned(),
        why,
    }
}

/// What has to hold for every verdict, whatever the statement.
fn check(verdicts: &[Verdict], tables: &[KnownTable], statement: &str) {
    for verdict in verdicts {
        let known = tables
            .iter()
            .find(|table| table.name.eq_ignore_ascii_case(verdict.table()))
            .unwrap_or_else(|| panic!("a verdict for an unknown table: {statement}"));

        match verdict {
            Verdict::Suggest(suggestion) => {
                let columns = &suggestion.columns;

                assert!(!columns.is_empty(), "no columns: {statement}");
                assert!(columns.len() <= MAX_COLUMNS, "too wide: {statement}");
                assert_eq!(columns.len(), suggestion.roles.len(), "{statement}");
                for (position, column) in columns.iter().enumerate() {
                    assert!(
                        known.columns.contains(column),
                        "`{column}` is no column of `{}`: {statement}",
                        known.name
                    );
                    assert!(
                        !columns[..position]
                            .iter()
                            .any(|before| before.eq_ignore_ascii_case(column)),
                        "`{column}` twice: {statement}"
                    );
                }
                for existing in &known.indexes {
                    assert!(
                        !existing.columns.starts_with(columns),
                        "`{}` already starts with {columns:?}: {statement}",
                        existing.name
                    );
                }
                if let Some(extends) = &suggestion.extends {
                    assert!(
                        known
                            .indexes
                            .iter()
                            .any(|existing| existing.name == *extends),
                        "extends an index that is not there: {statement}"
                    );
                }
                assert!(!suggestion.name().is_empty() && suggestion.name().len() <= 63);
                assert!(suggestion.sql('"').starts_with("create index \""));
                assert!(suggestion.migration().starts_with("tx.schema().alter("));
            }
            Verdict::Served { index, .. } => {
                assert!(
                    known.indexes.iter().any(|existing| existing.name == *index),
                    "served by an index that is not there: {statement}"
                );
            }
            Verdict::Nothing { .. } => {}
        }
    }
}
