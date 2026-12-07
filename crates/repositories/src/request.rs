//! `RequestCriteria`: searching, sorting, filtering and eager loading from the query string.

use std::sync::Arc;

use laravel::db::{self, Builder, Condition, Order, col};
use laravel::http::Request;
use laravel::model::Model;
use laravel::validation::InvalidInput;

use crate::Repository;
use crate::cache;
use crate::config::{CriteriaParams, RepositoryConfig};
use crate::criteria::Criterion;
use crate::fields::{Operator, RelationDef, SearchField, Value};
use crate::presenter::PresentOptions;

/// The most entries a list parameter (`searchFields`, `filter`, `orderBy`, `with`, `withCount`,
/// `include`) or `search` may have.
pub const MAX_ENTRIES: usize = 50;

/// The most values an `in` search may have, as in `id:1,2,3`.
pub const MAX_VALUES: usize = 1000;

/// A criterion that searches, filters, sorts and loads relations as the query string asks, the
/// counterpart of the PHP package's `RequestCriteria`.
///
/// It reads the same parameters as the PHP package (their names are in
/// [`CriteriaParams`](crate::CriteriaParams)):
///
/// | Parameter | Example | Does |
/// | --- | --- | --- |
/// | `search` | `John`, `name:John;email:john@example.com` | Searches every searchable field for the value, or each named field for its own |
/// | `searchFields` | `name:like;email:=` | Searches only these fields, with these conditions |
/// | `searchJoin` | `and` | Requires every field to match, instead of any |
/// | `filter` | `id;name` | Keeps only these fields in [`present`](crate::Repository::present)'s output |
/// | `orderBy` | `name;created_at`, `author\|name` | Sorts by searchable fields, or by a related model's |
/// | `sortedBy` | `desc`, `desc;asc` | The direction of each sort |
/// | `with` | `author;comments` | Loads declared relations |
/// | `withCount` | `comments` | Counts declared relations |
/// | `include` | `author,comments.author` | Asks the presenter for includes |
///
/// Unlike the PHP package, the request may name only what the repository declares: searchable
/// fields for `search`, `searchFields` and `orderBy`, the model's columns for `filter`, and
/// declared relations for `with`, `withCount` and the relation of `orderBy`. A value is read into
/// its column's type and bound, never written into the SQL. Anything else answers with a `422`
/// and the errors of each parameter, instead of the PHP package's database errors.
///
/// `RequestCriteria::new()` reads the query string of the request that is current when a read
/// applies it, so a repository may push it once, as the PHP package's repositories do in `boot`.
#[derive(Debug, Clone, Default)]
pub struct RequestCriteria {
    /// The query parameters, or `None` to read the current request's at each read.
    query: Option<Arc<Vec<(String, String)>>>,
}

impl RequestCriteria {
    /// A criterion that reads the query string of the current request when a read applies it.
    #[must_use]
    pub const fn new() -> Self {
        Self { query: None }
    }

    /// A criterion that reads `query`, such as `search=John&orderBy=id`, for a read outside a
    /// request or a test.
    #[must_use]
    pub fn from_query(query: &str) -> Self {
        Self {
            query: Some(Arc::new(crate::query::parse(query.trim_start_matches('?')))),
        }
    }

    /// A criterion that reads `request`'s query string.
    #[must_use]
    pub fn from_request(request: &Request) -> Self {
        Self::from_query(request.uri().query().unwrap_or_default())
    }

    fn pairs(&self) -> Arc<Vec<(String, String)>> {
        match &self.query {
            Some(query) => Arc::clone(query),
            None => Arc::new(crate::query::current()),
        }
    }

    fn params(&self, config: &RepositoryConfig) -> Params {
        Params::read(
            &self.pairs(),
            &config.criteria.params,
            &config.fractal.include_param,
        )
    }

    /// Applies `filter` and `include` to a presentation.
    pub(crate) fn presentation<M: Model>(
        &self,
        repository: &Repository<M>,
        config: &RepositoryConfig,
        options: &mut PresentOptions,
    ) -> laravel::Result<()> {
        let params = self.params(config);
        let mut errors = Errors::new(config);
        let filter = filter::<M>(&params, &mut errors);
        let _ = repository;
        errors.finish()?;

        if let Some(filter) = filter {
            options.visible = Some(match options.visible.take() {
                Some(visible) => filter
                    .into_iter()
                    .filter(|name| visible.contains(name))
                    .collect(),
                None => filter,
            });
        }
        if let Some(includes) = params.include {
            options.includes.extend(includes);
        }
        Ok(())
    }
}

impl<M: Model> Criterion<M> for RequestCriteria {
    fn apply(&self, query: Builder<M>, repository: &Repository<M>) -> laravel::Result<Builder<M>> {
        let config = cache::config();
        let params = self.params(&config);
        let mut errors = Errors::new(&config);

        let search = search(&params, repository, &config, &mut errors);
        let orders = orders(&params, repository, &mut errors);
        let with = relations(
            params.with.as_deref(),
            repository,
            &config.criteria.params.with,
            &mut errors,
        );
        let with_count = relations(
            params.with_count.as_deref(),
            repository,
            &config.criteria.params.with_count,
            &mut errors,
        );
        filter::<M>(&params, &mut errors);
        errors.finish()?;

        let mut query = match search {
            Search::Nothing => query,
            Search::Matches(condition) => query.filter(*condition),
            Search::NoMatch => query.filter(db::raw!("1 = 0")),
        };
        for order in orders {
            query = match order {
                Sort::Field(order) => query.order_by(order),
                Sort::Joined { table, on, order } => query.left_join(table, *on).order_by(order),
            };
        }
        for relation in with {
            query = (relation.with)(query);
        }
        for relation in with_count {
            query = (relation.with_count)(query);
        }

        Ok(query)
    }

    fn cache_key(&self) -> String {
        // The SQL holds the search and the sort. The relations that `with` and `withCount` load
        // run their own queries, so they go in the key...
        let params = self.params(&cache::config());
        format!(
            "laravel_repositories::RequestCriteria with={:?} withCount={:?}",
            params.with, params.with_count
        )
    }
}

impl<S: Send + Sync> laravel::axum::extract::FromRequestParts<S> for RequestCriteria {
    type Rejection = laravel::Error;

    async fn from_request_parts(
        parts: &mut laravel::axum::http::request::Parts,
        _: &S,
    ) -> laravel::Result<Self> {
        Ok(Self::from_query(parts.uri.query().unwrap_or_default()))
    }
}

/// The parameters as the query string has them, before they are checked against a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Params {
    pub(crate) search: Option<String>,
    pub(crate) search_fields: Option<Vec<String>>,
    pub(crate) search_join: Option<String>,
    pub(crate) filter: Option<Vec<String>>,
    pub(crate) order_by: Option<Vec<String>>,
    pub(crate) sorted_by: Option<Vec<String>>,
    pub(crate) with: Option<Vec<String>>,
    pub(crate) with_count: Option<Vec<String>>,
    pub(crate) include: Option<Vec<String>>,
}

impl Params {
    /// Reads the parameters named `names` from `pairs`.
    ///
    /// A parameter that repeats keeps its last value, as in PHP. A list parameter is either
    /// separated by `;` (`with=a;b`), or given as an array (`with[]=a&with[]=b`). `include` is
    /// separated by commas, as Fractal reads it. Values are trimmed, and empty ones are left out,
    /// as Laravel's `TrimStrings` and `ConvertEmptyStringsToNull` middleware do.
    pub(crate) fn read(pairs: &[(String, String)], names: &CriteriaParams, include: &str) -> Self {
        let one = |name: &str| -> Option<String> {
            pairs
                .iter()
                .rev()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let list = |name: &str, separator: char| -> Option<Vec<String>> {
            let array = format!("{name}[]");
            let items: Vec<String> = pairs
                .iter()
                .filter(|(key, _)| *key == array)
                .flat_map(|(_, value)| value.split(separator))
                .chain(one(name).iter().flat_map(|value| value.split(separator)))
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect();
            (!items.is_empty()).then_some(items)
        };

        Self {
            search: one(&names.search),
            search_fields: list(&names.search_fields, ';'),
            search_join: one(&names.search_join),
            filter: list(&names.filter, ';'),
            order_by: list(&names.order_by, ';'),
            sorted_by: one(&names.sorted_by).map(|sorted| {
                sorted
                    .split(';')
                    .map(|item| item.trim().to_owned())
                    .collect()
            }),
            with: list(&names.with, ';'),
            with_count: list(&names.with_count, ';'),
            include: list(include, ','),
        }
    }
}

/// The errors of each parameter, keyed by the parameter's name.
struct Errors<'a> {
    names: &'a CriteriaParams,
    errors: InvalidInput,
    /// The errors added so far, so that each is reported once.
    added: Vec<(String, String)>,
}

impl<'a> Errors<'a> {
    fn new(config: &'a RepositoryConfig) -> Self {
        Self {
            names: &config.criteria.params,
            errors: InvalidInput::new(),
            added: Vec::new(),
        }
    }

    fn add(&mut self, parameter: &str, message: String) {
        if self
            .added
            .iter()
            .any(|(added, text)| added == parameter && *text == message)
        {
            return;
        }
        self.added.push((parameter.to_owned(), message.clone()));
        self.errors.add(parameter.to_owned(), message);
    }

    fn finish(self) -> laravel::Result<()> {
        if self.errors.is_empty() {
            Ok(())
        } else {
            Err(self.errors.into())
        }
    }
}

/// Checks that a list parameter has at most [`MAX_ENTRIES`] entries.
fn bounded<'v>(
    values: Option<&'v [String]>,
    parameter: &str,
    errors: &mut Errors<'_>,
) -> Option<&'v [String]> {
    let values = values?;
    if values.len() > MAX_ENTRIES {
        errors.add(
            parameter,
            format!("The {parameter} parameter may have at most {MAX_ENTRIES} entries."),
        );
        return None;
    }
    Some(values)
}

/// What the search adds to the query.
enum Search {
    /// No search, or nothing to search with.
    Nothing,
    /// The models that meet the condition.
    Matches(Box<Condition>),
    /// No model: the searched value fits none of the searched fields.
    NoMatch,
}

/// A searched field with its condition and value.
struct Term<'f, M: Model> {
    field: &'f SearchField<M>,
    operator: Operator,
    value: Option<String>,
    /// Whether the value was named for the field (`name:John`), rather than the bare value.
    named: bool,
}

/// Splits `search` into the value for every field and the values named for fields, as the PHP
/// package's `parserSearchValue` and `parserSearchData` do.
///
/// The search is separated by `;`. An entry `field:value` names a value for `field` when
/// `field` is a searchable field; any other entry, such as `John` or `12:30`, is the value for
/// every field, and the first one counts.
fn split_search<'s, M: Model>(
    search: &'s str,
    fields: &[SearchField<M>],
) -> (Option<&'s str>, Vec<(&'s str, &'s str)>) {
    let mut bare = None;
    let mut named = Vec::new();
    for entry in search
        .split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        if let Some((field, value)) = entry.split_once(':')
            && fields
                .iter()
                .any(|searchable| searchable.name == field.trim())
        {
            named.push((field.trim(), value.trim()));
            continue;
        }
        if bare.is_none() {
            bare = Some(entry);
        }
    }
    (bare, named)
}

fn search<M: Model>(
    params: &Params,
    repository: &Repository<M>,
    config: &RepositoryConfig,
    errors: &mut Errors<'_>,
) -> Search {
    let names = errors.names.clone();
    let Some(search) = params.search.as_deref() else {
        return Search::Nothing;
    };
    let fields = repository.fields();
    if fields.is_empty() {
        // As in the PHP package, a repository without searchable fields ignores the search...
        return Search::Nothing;
    }
    if search.split(';').count() > MAX_ENTRIES {
        errors.add(
            &names.search,
            format!(
                "The {} parameter may have at most {MAX_ENTRIES} entries.",
                names.search
            ),
        );
        return Search::Nothing;
    }

    let join_all = match params
        .search_join
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("or") => false,
        Some("and") => true,
        Some(_) => {
            errors.add(
                &names.search_join,
                format!("The {} parameter must be and or or.", names.search_join),
            );
            return Search::Nothing;
        }
    };

    let (bare, named) = split_search(search, fields);

    // The fields `searchFields` chooses, with the conditions it sets...
    let mut chosen: Option<Vec<(&str, Option<Operator>)>> = None;
    if let Some(entries) = bounded(
        params.search_fields.as_deref(),
        &names.search_fields,
        errors,
    ) {
        let mut list = Vec::new();
        for entry in entries {
            let (name, condition) = match entry.split_once(':') {
                Some((name, condition)) => (name.trim(), Some(condition.trim())),
                None => (entry.as_str(), None),
            };
            if !fields.iter().any(|field| field.name == name) {
                errors.add(
                    &names.search_fields,
                    format!(
                        "The {} parameter names `{name}`, which isn't searchable.",
                        names.search_fields
                    ),
                );
                continue;
            }
            let operator = match condition {
                None => None,
                Some(condition) => match condition.parse::<Operator>() {
                    Ok(operator) if config.criteria.accepted_conditions.contains(&operator) => {
                        Some(operator)
                    }
                    _ => {
                        errors.add(
                            &names.search_fields,
                            format!(
                                "The {} parameter asks for the condition `{condition}`, which isn't accepted; use {}.",
                                names.search_fields,
                                accepted(config)
                            ),
                        );
                        continue;
                    }
                },
            };
            list.push((name, operator));
        }
        chosen = Some(list);
    }

    let mut terms = Vec::new();
    for field in fields {
        let named_value = named
            .iter()
            .rev()
            .find(|(name, _)| *name == field.name)
            .map(|(_, value)| *value);
        let operator = match &chosen {
            Some(chosen) => match chosen.iter().find(|(name, _)| *name == field.name) {
                Some((_, operator)) => operator.unwrap_or(field.operator),
                // A field the search names counts even when `searchFields` leaves it out, as in
                // the PHP package...
                None if named_value.is_some() => field.operator,
                None => continue,
            },
            None => field.operator,
        };
        let (value, is_named) = match named_value {
            Some(value) => (Some(value.to_owned()), true),
            None if operator.takes_bare_values() => (bare.map(str::to_owned), false),
            None => (None, false),
        };
        terms.push(Term {
            field,
            operator,
            value,
            named: is_named,
        });
    }

    let mut conditions = Vec::new();
    let mut misses = 0;
    for term in terms {
        let Some(text) = term.value.filter(|text| !text.is_empty()) else {
            continue;
        };
        let value = match term.operator {
            Operator::In | Operator::Between => {
                let items: Vec<String> = text
                    .split(',')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_owned)
                    .collect();
                if items.is_empty() {
                    continue;
                }
                if items.len() > MAX_VALUES {
                    errors.add(
                        &names.search,
                        format!(
                            "The search for {} may have at most {MAX_VALUES} values.",
                            term.field.name
                        ),
                    );
                    continue;
                }
                if term.operator == Operator::Between && items.len() != 2 {
                    errors.add(
                        &names.search,
                        format!(
                            "The search for {} needs two values separated by a comma, such as {}:100,500.",
                            term.field.name, term.field.name
                        ),
                    );
                    continue;
                }
                Value::List(items)
            }
            _ => Value::One(text.clone()),
        };

        match term.field.condition(term.operator, &value) {
            Some(condition) => conditions.push(condition),
            None if term.named => errors.add(
                &names.search,
                format!(
                    "The search for {} has a value of the wrong type: `{text}`.",
                    term.field.name
                ),
            ),
            // The value for every field doesn't fit this one, so the field can't match it...
            None => misses += 1,
        }
    }

    if join_all && misses > 0 {
        return Search::NoMatch;
    }
    let mut conditions = conditions.into_iter();
    match conditions.next() {
        Some(first) => Search::Matches(Box::new(conditions.fold(first, |all, next| {
            if join_all { all & next } else { all | next }
        }))),
        None if misses > 0 => Search::NoMatch,
        None => Search::Nothing,
    }
}

fn accepted(config: &RepositoryConfig) -> String {
    config
        .criteria
        .accepted_conditions
        .iter()
        .map(|operator| operator.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// One sort of `orderBy`.
enum Sort {
    /// A searchable field of the model.
    Field(Order),
    /// A column of a related model's table, joined under an alias.
    Joined {
        table: String,
        on: Box<Condition>,
        order: Order,
    },
}

fn orders<M: Model>(
    params: &Params,
    repository: &Repository<M>,
    errors: &mut Errors<'_>,
) -> Vec<Sort> {
    let names = errors.names.clone();
    let Some(items) = bounded(params.order_by.as_deref(), &names.order_by, errors) else {
        return Vec::new();
    };

    let directions = params.sorted_by.clone().unwrap_or_default();
    // A wrong direction is reported after the orderBy errors, as the parameters come...
    let mut direction_errors = Vec::new();
    let mut sorts = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let direction = directions
            .get(index)
            .filter(|direction| !direction.is_empty())
            .or_else(|| directions.first().filter(|direction| !direction.is_empty()))
            .map_or("asc", String::as_str);
        let descending = match direction.to_ascii_lowercase().as_str() {
            "asc" => Some(false),
            "desc" => Some(true),
            _ => {
                direction_errors.push(format!(
                    "The {} parameter must be asc or desc, not `{direction}`.",
                    names.sorted_by
                ));
                None
            }
        };
        let order = |expr: db::Expr| {
            if descending == Some(true) {
                expr.desc()
            } else {
                expr.asc()
            }
        };

        let sort = match item.split_once('|') {
            None => match repository.fields().iter().find(|field| field.name == *item) {
                Some(field) if field.relation.is_none() => {
                    Some(Sort::Field(order(field.expr.clone())))
                }
                Some(field) => {
                    errors.add(
                        &names.order_by,
                        format!(
                            "The {} parameter sorts by a related column with a `|`, such as {}.",
                            names.order_by,
                            field.name.replacen('.', "|", 1)
                        ),
                    );
                    None
                }
                None => {
                    errors.add(
                        &names.order_by,
                        format!(
                            "The {} parameter names `{item}`, which isn't searchable.",
                            names.order_by
                        ),
                    );
                    None
                }
            },
            Some((target, column)) => match joined(repository, target.trim(), column.trim(), index)
            {
                Ok((table, on, expr)) => Some(Sort::Joined {
                    table,
                    on: Box::new(on),
                    order: order(expr),
                }),
                Err(problem) => {
                    errors.add(
                        &names.order_by,
                        format!("The {} parameter {problem}", names.order_by),
                    );
                    None
                }
            },
        };
        if let (Some(sort), Some(_)) = (sort, descending) {
            sorts.push(sort);
        }
    }
    for message in direction_errors {
        errors.add(&names.sorted_by, message);
    }
    sorts
}

/// The join and the sorted column of `orderBy=target|column`, where `target` is a relation's
/// name or table, optionally followed by `:local_key` or `:local_key,foreign_key`, as in the PHP
/// package's `posts:custom_id,other_id|posts.title`.
fn joined<M: Model>(
    repository: &Repository<M>,
    target: &str,
    column: &str,
    index: usize,
) -> Result<(String, Condition, db::Expr), String> {
    let (name, keys) = match target.split_once(':') {
        Some((name, keys)) => (name.trim(), Some(keys.trim())),
        None => (target, None),
    };
    let relation = find_joined_relation(repository, name)?;

    let (local, foreign) = match keys.map(|keys| keys.split_once(',').unwrap_or((keys, ""))) {
        Some((local, foreign)) => (
            local.trim(),
            (!foreign.trim().is_empty()).then(|| foreign.trim()),
        ),
        None => ("", None),
    };
    let local = if local.is_empty() {
        match relation.foreign_key {
            Some(foreign_key) => foreign_key.to_owned(),
            // The PHP package's default: the singular of the table, then `_id`...
            None => format!("{}_id", singular(relation.table)),
        }
    } else {
        local.to_owned()
    };
    if !M::META.columns.iter().any(|field| field.name == local) {
        return Err(format!(
            "joins `{name}` on `{local}`, which isn't a column of {}; name the key, as {name}:column|{column}.",
            M::META.table
        ));
    }
    let foreign = foreign.unwrap_or(relation.key);
    if !relation.columns.contains(&foreign) {
        return Err(format!(
            "joins `{name}` on `{foreign}`, which isn't a column of {}.",
            relation.table
        ));
    }

    let sorted = match column.split_once('.') {
        Some((qualifier, sorted)) if qualifier == relation.table || qualifier == relation.name => {
            sorted
        }
        Some(_) => {
            return Err(format!(
                "sorts by `{column}`, which isn't a column of {name}."
            ));
        }
        None => column,
    };
    let searchable = format!("{}.{sorted}", relation.name);
    if !repository.fields().iter().any(|field| {
        field.name == searchable
            && field
                .relation
                .as_ref()
                .is_some_and(|other| Arc::ptr_eq(other, relation))
    }) {
        return Err(format!("sorts by `{searchable}`, which isn't searchable."));
    }

    let alias = format!("laravel_order_{index}");
    let table = format!("{} as {alias}", relation.table);
    let on = col(format!("{}.{local}", M::META.table)).eq(col(format!("{alias}.{foreign}")));
    Ok((table, on, col(format!("{alias}.{sorted}"))))
}

/// The declared relation that `name` names, by its own name or by its table.
fn find_joined_relation<'r, M: Model>(
    repository: &'r Repository<M>,
    name: &str,
) -> Result<&'r Arc<RelationDef<M>>, String> {
    if let Some(relation) = repository.find_relation(name) {
        return Ok(relation);
    }
    let by_table: Vec<&Arc<RelationDef<M>>> = repository
        .relations()
        .iter()
        .filter(|relation| relation.table == name)
        .collect();
    match by_table.as_slice() {
        [relation] => Ok(relation),
        [] => Err(format!(
            "names `{name}`, which isn't a relation this repository declares."
        )),
        _ => Err(format!(
            "names the table `{name}`, which several relations read; name the relation instead."
        )),
    }
}

/// A table's name in the singular, the way the PHP package guesses a foreign key: `posts` →
/// `post`, `categories` → `category`, `addresses` → `address`.
fn singular(table: &str) -> String {
    if let Some(stem) = table.strip_suffix("ies") {
        format!("{stem}y")
    } else if let Some(stem) = ["sses", "shes", "ches", "xes", "zes"]
        .iter()
        .find_map(|suffix| {
            table
                .strip_suffix(suffix)
                .map(|stem| format!("{stem}{}", &suffix[..suffix.len() - 2]))
        })
    {
        stem
    } else if let Some(stem) = table.strip_suffix('s').filter(|stem| !stem.ends_with('s')) {
        stem.to_owned()
    } else {
        table.to_owned()
    }
}

fn relations<'r, M: Model>(
    names: Option<&[String]>,
    repository: &'r Repository<M>,
    parameter: &str,
    errors: &mut Errors<'_>,
) -> Vec<&'r Arc<RelationDef<M>>> {
    let Some(names) = bounded(names, parameter, errors) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for name in names {
        match repository.find_relation(name) {
            Some(relation) => {
                if !found.iter().any(|other: &&Arc<RelationDef<M>>| Arc::ptr_eq(other, relation)) {
                    found.push(relation);
                }
            }
            None => errors.add(
                parameter,
                format!("The {parameter} parameter names `{name}`, which isn't a relation this repository declares."),
            ),
        }
    }
    found
}

/// The fields `filter` keeps, each a column of the model.
fn filter<M: Model>(params: &Params, errors: &mut Errors<'_>) -> Option<Vec<String>> {
    let parameter = errors.names.filter.clone();
    let names = bounded(params.filter.as_deref(), &parameter, errors)?;
    let mut kept = Vec::new();
    for name in names {
        match M::META
            .columns
            .iter()
            .find(|column| column.name == name || column.field == name)
        {
            Some(column) => {
                for key in [column.field, column.name] {
                    if !kept.iter().any(|kept| kept == key) {
                        kept.push(key.to_owned());
                    }
                }
            }
            None => errors.add(
                &parameter,
                format!(
                    "The {parameter} parameter names `{name}`, which isn't a column of {}.",
                    M::META.table
                ),
            ),
        }
    }
    Some(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(query: &str) -> Params {
        Params::read(
            &crate::query::parse(query),
            &CriteriaParams::default(),
            "include",
        )
    }

    #[test]
    fn parameters_read_as_the_php_package_reads_them() {
        let params = params(
            "search=name%3AJohn%3Bemail%3Ajohn%40example.com&searchFields=name:like;email:%3D&searchJoin=and\
             &filter=id;name&orderBy=name;created_at&sortedBy=desc;asc&with=author;comments&withCount=comments\
             &include=author,comments.author",
        );
        assert_eq!(
            params.search.as_deref(),
            Some("name:John;email:john@example.com")
        );
        assert_eq!(params.search_fields.unwrap(), ["name:like", "email:="]);
        assert_eq!(params.search_join.as_deref(), Some("and"));
        assert_eq!(params.filter.unwrap(), ["id", "name"]);
        assert_eq!(params.order_by.unwrap(), ["name", "created_at"]);
        assert_eq!(params.sorted_by.unwrap(), ["desc", "asc"]);
        assert_eq!(params.with.unwrap(), ["author", "comments"]);
        assert_eq!(params.with_count.unwrap(), ["comments"]);
        assert_eq!(params.include.unwrap(), ["author", "comments.author"]);
    }

    #[test]
    fn arrays_last_values_and_blanks() {
        let params = params(
            "searchFields[]=name&searchFields[]=email:like&search=first&search=+last+&filter=&with=;;&orderBy=%20",
        );
        assert_eq!(params.search_fields.unwrap(), ["name", "email:like"]);
        assert_eq!(params.search.as_deref(), Some("last"));
        assert_eq!(params.filter, None);
        assert_eq!(params.with, None);
        assert_eq!(params.order_by, None);
        assert_eq!(params.search_join, None);
    }

    #[test]
    fn hostile_query_strings_parse_without_panicking() {
        let long = "a".repeat(100_000);
        for query in [
            "search=%00%01%02&orderBy=%FF",
            "search=;;;;;;;;:::::::;;;;",
            "search=:&searchFields=:&orderBy=|&sortedBy=;",
            "orderBy=users|users.name;%27);DROP TABLE users;--&sortedBy=desc",
            "with=../../etc/passwd&withCount=*&filter=*",
            "search[]=a&search[]=b&searchJoin[]=and",
            "=&&&=&==&search",
            "search=%E0%A4%A&orderBy=%",
            &format!("search={long}"),
            &format!("orderBy={}", "a;".repeat(10_000)),
        ] {
            let _ = params(query);
        }
    }

    #[test]
    fn the_names_come_from_the_configuration() {
        let names = CriteriaParams {
            search: "q".to_owned(),
            ..CriteriaParams::default()
        };
        let params = Params::read(
            &crate::query::parse("q=John&search=Jane"),
            &names,
            "include",
        );
        assert_eq!(params.search.as_deref(), Some("John"));
    }

    #[test]
    fn singulars_follow_the_php_rule() {
        assert_eq!(singular("posts"), "post");
        assert_eq!(singular("categories"), "category");
        assert_eq!(singular("addresses"), "address");
        assert_eq!(singular("boxes"), "box");
        assert_eq!(singular("data"), "data");
        assert_eq!(singular("glass"), "glass");
    }
}
