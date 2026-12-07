//! The fields and relations a repository lets a request name, the counterpart of the PHP
//! package's `$fieldSearchable`.

use std::any::type_name;
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use laravel::db::{Builder, Condition, Expr, IntoExpr};
use laravel::model::{Column, IntoCount, IntoEager, IntoHas, Model, Relation};
use serde::de::DeserializeOwned;

/// How a search compares a field with the searched value, the conditions of the PHP package's
/// `$fieldSearchable` (`'name' => 'like'`).
///
/// A request may also choose one with `searchFields=name:like`, among the conditions that
/// [`CriteriaConfig::accepted_conditions`](crate::CriteriaConfig) accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Operator {
    /// `=`, the default in the PHP package.
    Equals,
    /// `!=` or `<>`.
    NotEquals,
    /// `<`.
    Less,
    /// `<=`.
    LessOrEqual,
    /// `>`.
    Greater,
    /// `>=`.
    GreaterOrEqual,
    /// `like`: the field contains the value. `%` and `_` in the value match only themselves.
    /// `ilike` reads as `like`, which already ignores case on PostgreSQL.
    Like,
    /// `in`: the field equals one of the comma-separated values, as in `id:1,2,3`.
    In,
    /// `between`: the field is between two comma-separated values, as in `price:100,500`.
    Between,
}

impl Operator {
    /// The condition as the PHP package writes it, such as `=` or `like`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Equals => "=",
            Self::NotEquals => "!=",
            Self::Less => "<",
            Self::LessOrEqual => "<=",
            Self::Greater => ">",
            Self::GreaterOrEqual => ">=",
            Self::Like => "like",
            Self::In => "in",
            Self::Between => "between",
        }
    }

    /// Whether a bare search value (`search=John`, without a field name) applies to fields
    /// with this condition. As in the PHP package, it doesn't apply to `in` and `between`.
    pub(crate) const fn takes_bare_values(self) -> bool {
        !matches!(self, Self::In | Self::Between)
    }
}

impl fmt::Display for Operator {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The error of an [`Operator`] that doesn't parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownOperator(pub String);

impl fmt::Display for UnknownOperator {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "`{}` isn't a search condition", self.0)
    }
}

impl std::error::Error for UnknownOperator {}

/// Reads a condition as the PHP package writes it, ignoring case: `=`, `!=`, `<>`, `<`, `<=`,
/// `>`, `>=`, `like`, `ilike`, `in` or `between`.
impl FromStr for Operator {
    type Err = UnknownOperator;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Ok(match text.trim().to_ascii_lowercase().as_str() {
            "=" | "==" => Self::Equals,
            "!=" | "<>" => Self::NotEquals,
            "<" => Self::Less,
            "<=" => Self::LessOrEqual,
            ">" => Self::Greater,
            ">=" => Self::GreaterOrEqual,
            "like" | "ilike" => Self::Like,
            "in" => Self::In,
            "between" => Self::Between,
            _ => return Err(UnknownOperator(text.to_owned())),
        })
    }
}

/// Turns query-string text into a value of a column's type, as an expression to bind.
type Parse = fn(&str) -> Option<Expr>;

/// A field that a request may search, sort by and name.
pub(crate) struct SearchField<M: Model> {
    /// The name a request uses, such as `title` or `author.name`.
    pub(crate) name: String,
    /// The column's name, without its table.
    pub(crate) column: &'static str,
    /// The column, qualified with its table.
    pub(crate) expr: Expr,
    /// The condition a search uses unless `searchFields` sets another.
    pub(crate) operator: Operator,
    /// Reads a searched value into the column's type.
    pub(crate) parse: Parse,
    /// The relation the column belongs to, for a field of a related model.
    pub(crate) relation: Option<Arc<RelationDef<M>>>,
}

impl<M: Model> Clone for SearchField<M> {
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            column: self.column,
            expr: self.expr.clone(),
            operator: self.operator,
            parse: self.parse,
            relation: self.relation.clone(),
        }
    }
}

impl<M: Model> fmt::Debug for SearchField<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SearchField")
            .field("name", &self.name)
            .field("column", &self.column)
            .field("operator", &self.operator)
            .field(
                "relation",
                &self.relation.as_ref().map(|relation| &relation.name),
            )
            .finish()
    }
}

impl<M: Model> SearchField<M> {
    pub(crate) fn own<T>(name: &str, column: Column<M, T>, operator: Operator) -> Self
    where
        T: DeserializeOwned + IntoExpr + 'static,
    {
        Self {
            name: name.to_owned(),
            column: column.name(),
            expr: column.expr(),
            operator,
            parse: parse::<T>,
            relation: None,
        }
    }

    pub(crate) fn related<N, T>(
        name: &str,
        relation: Arc<RelationDef<M>>,
        column: Column<N, T>,
        operator: Operator,
    ) -> Self
    where
        N: Model,
        T: DeserializeOwned + IntoExpr + 'static,
    {
        Self {
            name: name.to_owned(),
            column: column.name(),
            expr: column.expr(),
            operator,
            parse: parse::<T>,
            relation: Some(relation),
        }
    }

    /// The condition that this field, compared with `operator`, meets `value`, or `None` when the
    /// value isn't of the field's type.
    pub(crate) fn condition(&self, operator: Operator, value: &Value) -> Option<Condition> {
        let expr = self.expr.clone();
        let condition = match (operator, value) {
            (Operator::Like, Value::One(text)) => expr.contains(text),
            (Operator::In, Value::List(items)) => {
                let values = items
                    .iter()
                    .map(|item| (self.parse)(item))
                    .collect::<Option<Vec<_>>>()?;
                expr.is_in(values)
            }
            (Operator::Between, Value::List(items)) => match items.as_slice() {
                [low, high] => expr.between((self.parse)(low)?, (self.parse)(high)?),
                _ => return None,
            },
            (Operator::Equals, Value::One(text)) => expr.eq((self.parse)(text)?),
            (Operator::NotEquals, Value::One(text)) => expr.ne((self.parse)(text)?),
            (Operator::Less, Value::One(text)) => expr.lt((self.parse)(text)?),
            (Operator::LessOrEqual, Value::One(text)) => expr.le((self.parse)(text)?),
            (Operator::Greater, Value::One(text)) => expr.gt((self.parse)(text)?),
            (Operator::GreaterOrEqual, Value::One(text)) => expr.ge((self.parse)(text)?),
            _ => return None,
        };

        Some(match &self.relation {
            Some(relation) => (relation.exists)(Some(condition)),
            None => condition,
        })
    }
}

/// A searched value: one value, or the comma-separated values of `in` and `between`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    One(String),
    List(Vec<String>),
}

/// Reads `text` into the column type `T`: as a string first, then as a JSON number, boolean or
/// `null`, and `1` and `0` as booleans.
fn parse<T: DeserializeOwned + IntoExpr>(text: &str) -> Option<Expr> {
    let value = serde_json::from_value::<T>(serde_json::Value::String(text.to_owned()))
        .or_else(|_| serde_json::from_str::<T>(text))
        .or_else(|error| match text {
            "1" => serde_json::from_value::<T>(serde_json::Value::Bool(true)),
            "0" => serde_json::from_value::<T>(serde_json::Value::Bool(false)),
            _ => Err(error),
        })
        .ok()?;

    Some(value.into_expr())
}

/// A relation a request may name in `with`, `withCount` and `orderBy`, and search through.
pub(crate) struct RelationDef<M: Model> {
    /// The name a request uses, such as `author`.
    pub(crate) name: String,
    /// The related model's table.
    pub(crate) table: &'static str,
    /// The related model's key column.
    pub(crate) key: &'static str,
    /// The related model's columns.
    pub(crate) columns: Vec<&'static str>,
    /// The column of this model that a `#[belongs_to]` relation reads, such as `author_id`.
    pub(crate) foreign_key: Option<&'static str>,
    pub(crate) with: Arc<dyn Fn(Builder<M>) -> Builder<M> + Send + Sync>,
    pub(crate) with_count: Arc<dyn Fn(Builder<M>) -> Builder<M> + Send + Sync>,
    pub(crate) exists: Arc<dyn Fn(Option<Condition>) -> Condition + Send + Sync>,
}

impl<M: Model> fmt::Debug for RelationDef<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RelationDef")
            .field("name", &self.name)
            .field("table", &self.table)
            .field("foreign_key", &self.foreign_key)
            .finish_non_exhaustive()
    }
}

impl<M: Model> RelationDef<M> {
    pub(crate) fn new<R>(name: &str, relation: R) -> Self
    where
        R: Relation<M> + IntoEager<M> + IntoCount<M> + IntoHas<M>,
    {
        let type_name = type_name::<R>();
        // A relation is the method that `#[model]` generates for its field, so the last segment
        // of the method's path is the field's name, which `Meta` lists beside a `#[belongs_to]`
        // relation's foreign key.
        let field = type_name.rsplit("::").next().unwrap_or(type_name);
        let foreign_key = M::META
            .columns
            .iter()
            .find(|column| column.relations.contains(&field))
            .map(|column| column.name);
        let related = &<R as Relation<M>>::Related::META;

        Self {
            name: name.to_owned(),
            table: related.table,
            key: related.key.name(),
            columns: related.columns.iter().map(|column| column.name).collect(),
            foreign_key,
            with: Arc::new(move |query: Builder<M>| query.with(relation)),
            with_count: Arc::new(move |query: Builder<M>| query.with_count(relation)),
            exists: Arc::new(move |condition: Option<Condition>| match condition {
                Some(condition) => relation.exists_where(condition),
                None => relation.exists(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operators_read_the_php_spellings() {
        for (text, operator) in [
            ("=", Operator::Equals),
            ("!=", Operator::NotEquals),
            ("<>", Operator::NotEquals),
            ("<", Operator::Less),
            ("<=", Operator::LessOrEqual),
            (">", Operator::Greater),
            (">=", Operator::GreaterOrEqual),
            ("like", Operator::Like),
            ("LIKE", Operator::Like),
            ("ilike", Operator::Like),
            ("in", Operator::In),
            (" between ", Operator::Between),
        ] {
            assert_eq!(text.parse::<Operator>().unwrap(), operator, "{text}");
        }
        assert!("not like".parse::<Operator>().is_err());
        assert!("; drop table users".parse::<Operator>().is_err());
        assert_eq!(Operator::Like.to_string(), "like");
    }

    #[test]
    fn values_parse_into_the_column_type() {
        assert!(parse::<i64>("17").is_some());
        assert!(parse::<i64>("17.5").is_none());
        assert!(parse::<i64>("abc").is_none());
        assert!(parse::<i64>("1 or 1=1").is_none());
        assert!(parse::<String>("1 or 1=1").is_some());
        assert!(parse::<bool>("true").is_some());
        assert!(parse::<bool>("1").is_some());
        assert!(parse::<bool>("yes").is_none());
        assert!(parse::<f64>("2.5").is_some());
        assert!(parse::<Option<i64>>("4").is_some());
    }
}
