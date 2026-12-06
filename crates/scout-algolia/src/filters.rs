//! A search's filters as Algolia's `filters` expression.
//!
//! Algolia filters numbers with comparisons, such as `views >= 10`, without faceting, and text,
//! booleans and IDs as facets, such as `category:'rust'`, which `search:index` declares. Its
//! expressions join single filters with `AND`, group the alternatives of one filter with `OR`,
//! and negate single filters with `NOT`, which is all a search's filters need.

use laravel::search::{Index, Operator};
use serde_json::Value as Json;

use crate::Error;
use crate::plan::{NULLS, nullable};

/// A search's filters as Algolia runs them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Filters {
    /// No filter: every record passes.
    All,
    /// The expression records must pass.
    Expression(String),
    /// A filter no record can pass, such as `is_in` an empty list, so there's nothing to ask.
    Nothing,
}

/// The `filters` expression of `conditions` on `index`: each a field, an operator and the value
/// or values it compares with.
pub(crate) fn filters(
    index: &Index,
    conditions: &[(&str, Operator, &Json)],
) -> Result<Filters, Error> {
    let nullable = nullable(index);
    let mut clauses = Vec::new();

    for &(field, operator, value) in conditions {
        match clause(index, &nullable, field, operator, value)? {
            Clause::Always => {}
            Clause::Never => return Ok(Filters::Nothing),
            Clause::Filter(filter) => clauses.push(filter),
        }
    }

    Ok(if clauses.is_empty() {
        Filters::All
    } else {
        Filters::Expression(clauses.join(" AND "))
    })
}

/// One condition, as Algolia runs it.
enum Clause {
    Always,
    Never,
    Filter(String),
}

fn clause(
    index: &Index,
    nullable: &[&str],
    field: &str,
    operator: Operator,
    value: &Json,
) -> Result<Clause, Error> {
    let null = |negated: bool| {
        if nullable.contains(&field) {
            let filter = format!("{NULLS}:{}", quote(field));
            Clause::Filter(if negated {
                format!("NOT {filter}")
            } else {
                filter
            })
        } else if negated {
            // A field that can't be empty is never `null`.
            Clause::Always
        } else {
            Clause::Never
        }
    };

    match (operator, value) {
        (Operator::Eq, Json::Null) => Ok(null(false)),
        (Operator::Ne, Json::Null) => Ok(null(true)),
        (Operator::In | Operator::NotIn, Json::Array(values)) => {
            let negated = operator == Operator::NotIn;
            // A `null` in the list matches the records that list the field as empty, and none
            // when the field can't be empty...
            let empty = nullable.contains(&field);
            if empty && values.iter().any(Json::is_null) && values.iter().any(Json::is_number) {
                return Err(Error::Unsupported(format!(
                    "Algolia can't match `{field}` against numbers and `null` in one filter, because it only joins \
                     filters of one kind with `OR`; filter `{field}` with `is_null` in a search of its own"
                )));
            }
            let mut each = Vec::new();
            for value in values {
                if !value.is_null() {
                    each.push(compare(
                        index,
                        field,
                        if negated { Operator::Ne } else { Operator::Eq },
                        value,
                    )?);
                } else if empty {
                    let filter = format!("{NULLS}:{}", quote(field));
                    each.push(if negated {
                        format!("NOT {filter}")
                    } else {
                        filter
                    });
                }
            }
            Ok(match (negated, each.as_slice()) {
                (false, []) => Clause::Never,
                (true, []) => Clause::Always,
                (false, [one]) => Clause::Filter(one.clone()),
                (false, _) => Clause::Filter(format!("({})", each.join(" OR "))),
                (true, _) => Clause::Filter(each.join(" AND ")),
            })
        }
        (_, value) => compare(index, field, operator, value).map(Clause::Filter),
    }
}

/// One comparison of `field` with a single value.
fn compare(index: &Index, field: &str, operator: Operator, value: &Json) -> Result<String, Error> {
    match value {
        Json::Number(number) => {
            let symbol = match operator {
                Operator::Eq => "=",
                Operator::Ne => "!=",
                Operator::Lt => "<",
                Operator::Le => "<=",
                Operator::Gt => ">",
                Operator::Ge => ">=",
                _ => return Err(unsupported_operator(field)),
            };
            Ok(format!("{field} {symbol} {number}"))
        }
        Json::String(_) | Json::Bool(_) => {
            let facet = match value.as_str() {
                Some(text) => format!("{field}:{}", quote(text)),
                None => format!("{field}:{value}"),
            };
            match operator {
                Operator::Eq => Ok(facet),
                Operator::Ne => Ok(format!("NOT {facet}")),
                Operator::Lt | Operator::Le | Operator::Gt | Operator::Ge => {
                    Err(Error::Unsupported(format!(
                        "Algolia compares only numbers with `lt`, `le`, `gt` and `ge`, and `{field}` of index `{}` holds {}; \
                     filter it with `eq`, `ne`, `is_in` or `is_not_in`, or keep a number to compare",
                        index.name,
                        if value.is_boolean() {
                            "booleans"
                        } else {
                            "text"
                        }
                    )))
                }
                _ => Err(unsupported_operator(field)),
            }
        }
        other => Err(Error::Unsupported(format!(
            "Algolia can't filter `{field}` by {other}; compare it with a number, a string or a boolean"
        ))),
    }
}

fn unsupported_operator(field: &str) -> Error {
    Error::Unsupported(format!(
        "the Algolia engine doesn't know this way to filter `{field}`; use `eq`, `ne`, `lt`, `le`, `gt`, `ge`, \
         `is_in` or `is_not_in`"
    ))
}

/// A facet value in quotes, with `\` and `'` escaped, as Laravel Scout writes them.
pub(crate) fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

#[cfg(test)]
mod tests {
    use laravel::search::{Field, Kind, Text};
    use serde_json::json;

    use super::*;

    const fn field(name: &'static str, kind: Kind, optional: bool) -> Field {
        Field {
            name,
            kind,
            optional,
            text: None,
            weight: 1,
            filter: true,
            sort: false,
        }
    }

    static FIELDS: [Field; 6] = [
        Field {
            text: Some(Text::Contains),
            filter: false,
            ..field("title", Kind::Text, false)
        },
        field("category", Kind::Text, false),
        field("published", Kind::Bool, false),
        field("views", Kind::Integer, false),
        field("rating", Kind::Float, true),
        field("published_at", Kind::Timestamp, true),
    ];

    fn posts() -> Index {
        Index {
            name: "posts".into(),
            model: "Post",
            key: "id",
            key_kind: Kind::Integer,
            fields: &FIELDS,
            dimensions: None,
        }
    }

    fn run(conditions: &[(&str, Operator, Json)]) -> Result<Filters, Error> {
        let borrowed: Vec<(&str, Operator, &Json)> = conditions
            .iter()
            .map(|(field, operator, value)| (*field, *operator, value))
            .collect();
        filters(&posts(), &borrowed)
    }

    fn expression(conditions: &[(&str, Operator, Json)]) -> String {
        match run(conditions) {
            Ok(Filters::Expression(expression)) => expression,
            other => panic!("expected an expression, got {other:?}"),
        }
    }

    #[test]
    fn no_conditions_filter_nothing_out() {
        assert_eq!(run(&[]), Ok(Filters::All));
    }

    #[test]
    fn numbers_compare_and_the_rest_are_facets() {
        assert_eq!(
            expression(&[
                ("published", Operator::Eq, json!(true)),
                ("category", Operator::Eq, json!("rust")),
                ("views", Operator::Ge, json!(10)),
                ("views", Operator::Lt, json!(1000)),
                ("rating", Operator::Gt, json!(4.5)),
                ("id", Operator::Ne, json!(3)),
            ]),
            "published:true AND category:'rust' AND views >= 10 AND views < 1000 AND rating > 4.5 AND id != 3"
        );
    }

    #[test]
    fn negations_of_facets_use_not() {
        assert_eq!(
            expression(&[
                ("published", Operator::Ne, json!(false)),
                ("category", Operator::Ne, json!("go")),
            ]),
            "NOT published:false AND NOT category:'go'"
        );
    }

    #[test]
    fn lists_become_alternatives_or_exclusions() {
        assert_eq!(
            expression(&[("category", Operator::In, json!(["go", "rust"]))]),
            "(category:'go' OR category:'rust')"
        );
        assert_eq!(
            expression(&[("views", Operator::In, json!([1, 2, 3]))]),
            "(views = 1 OR views = 2 OR views = 3)"
        );
        assert_eq!(
            expression(&[("category", Operator::In, json!(["go"]))]),
            "category:'go'"
        );
        assert_eq!(
            expression(&[("category", Operator::NotIn, json!(["go", "php"]))]),
            "NOT category:'go' AND NOT category:'php'"
        );
        assert_eq!(
            expression(&[("id", Operator::NotIn, json!([4, 5]))]),
            "id != 4 AND id != 5"
        );
    }

    #[test]
    fn empty_lists_match_nothing_or_everything() {
        assert_eq!(
            run(&[
                ("published", Operator::Eq, json!(true)),
                ("category", Operator::In, json!([])),
            ]),
            Ok(Filters::Nothing)
        );
        assert_eq!(
            run(&[("category", Operator::NotIn, json!([]))]),
            Ok(Filters::All)
        );
    }

    #[test]
    fn empty_fields_are_found_through_their_list() {
        assert_eq!(
            expression(&[
                ("published_at", Operator::Eq, Json::Null),
                ("rating", Operator::Ne, Json::Null),
            ]),
            "_nulls:'published_at' AND NOT _nulls:'rating'"
        );
        // A field that can't be empty never is.
        assert_eq!(
            run(&[("category", Operator::Eq, Json::Null)]),
            Ok(Filters::Nothing)
        );
        assert_eq!(
            run(&[("views", Operator::Ne, Json::Null)]),
            Ok(Filters::All)
        );
    }

    #[test]
    fn text_values_are_quoted_and_escaped() {
        assert_eq!(
            expression(&[("category", Operator::Eq, json!("it's \\ AND OR"))]),
            r"category:'it\'s \\ AND OR'"
        );
    }

    #[test]
    fn text_and_booleans_dont_compare_by_size() {
        let error = run(&[("category", Operator::Gt, json!("m"))]).unwrap_err();

        assert!(
            error.to_string().contains("compares only numbers"),
            "{error}"
        );
        assert!(run(&[("published", Operator::Le, json!(true))]).is_err());
    }

    #[test]
    fn null_in_a_list_matches_empty_fields() {
        assert!(run(&[("rating", Operator::In, json!([4.5, null]))]).is_err());
        assert_eq!(
            expression(&[("published_at", Operator::NotIn, json!([null]))]),
            "NOT _nulls:'published_at'"
        );
        // `category` is never empty, so `null` adds no alternative.
        assert_eq!(
            expression(&[("category", Operator::In, json!(["go", null]))]),
            "category:'go'"
        );
        assert_eq!(
            run(&[("category", Operator::In, json!([null]))]),
            Ok(Filters::Nothing)
        );
    }
}
