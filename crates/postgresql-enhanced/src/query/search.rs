//! Full-text search with weights and every query mode of PostgreSQL.

use laravel::db::{Condition, Expr, IntoColumn, IntoCondition, Order};

use crate::raw::RawSql;
use crate::schema::weight_letter;
use crate::sql::name;

use super::conditions::column_sql;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Plain,
    Phrase,
    Websearch,
    Raw,
}

/// A full-text search, from [`full_text_search`], for `filter`, `order_by` and selecting its
/// [`relevance`](Self::relevance).
///
/// It writes the same `tsvector` as [`Table::full_text`](crate::Table::full_text) with the same
/// language and weights, so a search uses that index. Without weights, it's also the vector
/// Laravel Rust's own `db::search` and full-text index write.
#[derive(Clone, Debug)]
#[must_use]
pub struct FullTextSearch {
    columns: Vec<String>,
    terms: String,
    language: String,
    weights: Vec<char>,
    mode: Mode,
}

/// Search `columns` for `terms` with PostgreSQL's full-text search.
///
/// ```
/// use laravel::db;
/// use laravel_postgresql_enhanced::full_text_search;
///
/// let search = full_text_search(["title", "description"], "postgresql")
///     .language("english")
///     .weight(["A", "B"]);
///
/// let books = db::table("books")
///     .select(("title", search.relevance().alias("rank")))
///     .filter(search.clone())
///     .order_by(search);
/// ```
///
/// # Panics
///
/// The returned search's `language` and `weight` panic on a configuration name or a weight that
/// can't be one, as their documentation says.
#[track_caller]
pub fn full_text_search(
    columns: impl IntoIterator<Item: IntoColumn>,
    terms: impl Into<String>,
) -> FullTextSearch {
    FullTextSearch {
        columns: columns.into_iter().map(column_sql).collect(),
        terms: terms.into(),
        language: "english".to_owned(),
        weights: Vec::new(),
        mode: Mode::Plain,
    }
}

impl FullTextSearch {
    /// The text search configuration, such as `spanish`, or `simple` for no stemming. The default
    /// is `english`.
    ///
    /// # Panics
    ///
    /// Panics when the name has characters other than letters, digits, `_` and `.`.
    #[track_caller]
    pub fn language(mut self, language: impl Into<String>) -> Self {
        let language = language.into();
        if let Err(error) = name("text search configuration", &language, true) {
            panic!("{error}");
        }
        self.language = language;
        self
    }

    /// The weight of each column, from `A`, the most relevant, to `D`, which ranks matches in
    /// heavier columns higher.
    ///
    /// # Panics
    ///
    /// Panics on a weight other than `A`, `B`, `C` or `D`, or more weights than columns.
    #[track_caller]
    pub fn weight(mut self, weights: impl IntoIterator<Item: AsRef<str>>) -> Self {
        self.weights = weights
            .into_iter()
            .map(|weight| weight_letter(weight.as_ref()).unwrap_or_else(|error| panic!("{error}")))
            .collect();
        assert!(
            self.weights.len() <= self.columns.len(),
            "a full-text search has more weights than columns"
        );
        self
    }

    /// Match every word in order, next to each other, with `phraseto_tsquery`.
    pub const fn phrase(mut self) -> Self {
        self.mode = Mode::Phrase;
        self
    }

    /// Read the terms as a web search engine does, with `websearch_to_tsquery`: quotes for a
    /// phrase, `or` between alternatives and `-` before a word to exclude.
    pub const fn websearch(mut self) -> Self {
        self.mode = Mode::Websearch;
        self
    }

    /// Pass the terms to `to_tsquery` as they are, with `&`, `|`, `!` and `<->`. The terms must
    /// be a valid query, or PostgreSQL fails the search, so don't pass a visitor's input.
    pub const fn raw(mut self) -> Self {
        self.mode = Mode::Raw;
        self
    }

    fn vector(&self) -> String {
        self.columns
            .iter()
            .enumerate()
            .map(|(position, column)| {
                let vector = format!("to_tsvector('{}', coalesce({column}, ''))", self.language);
                match self.weights.get(position) {
                    Some(weight) => format!("setweight({vector}, '{weight}')"),
                    None => vector,
                }
            })
            .collect::<Vec<_>>()
            .join(" || ")
    }

    fn query_function(&self) -> String {
        let function = match self.mode {
            Mode::Plain => "plainto_tsquery",
            Mode::Phrase => "phraseto_tsquery",
            Mode::Websearch => "websearch_to_tsquery",
            Mode::Raw => "to_tsquery",
        };
        format!("{function}('{}', ", self.language)
    }

    /// How well each row matches, from `ts_rank`, for `select` or `order_by`. Weighted columns
    /// count more.
    pub fn relevance(&self) -> Expr {
        RawSql::new(format!(
            "ts_rank({}, {}",
            self.vector(),
            self.query_function()
        ))
        .value(self.terms.clone())
        .sql("))")
        .finish()
        .into()
    }
}

impl From<FullTextSearch> for Condition {
    fn from(search: FullTextSearch) -> Self {
        RawSql::new(format!(
            "({}) @@ {}",
            search.vector(),
            search.query_function()
        ))
        .value(search.terms.clone())
        .sql(")")
        .finish()
        .into()
    }
}

impl IntoCondition for FullTextSearch {
    fn into_condition(self) -> Option<Condition> {
        Some(self.into())
    }
}

impl<T: Into<Condition>> std::ops::BitAnd<T> for FullTextSearch {
    type Output = Condition;

    fn bitand(self, rhs: T) -> Condition {
        Condition::from(self) & rhs
    }
}

impl<T: Into<Condition>> std::ops::BitOr<T> for FullTextSearch {
    type Output = Condition;

    fn bitor(self, rhs: T) -> Condition {
        Condition::from(self) | rhs
    }
}

impl std::ops::Not for FullTextSearch {
    type Output = Condition;

    fn not(self) -> Condition {
        !Condition::from(self)
    }
}

/// Order by relevance, the best matches first.
impl From<FullTextSearch> for Order {
    fn from(search: FullTextSearch) -> Self {
        search.relevance().desc()
    }
}
