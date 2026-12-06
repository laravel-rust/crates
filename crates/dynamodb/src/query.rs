//! Reading items: the query builder, and how it decides between GetItem, Query and Scan.

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::stream::{BoxStream, StreamExt, try_stream};
use serde::de::DeserializeOwned;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value, json};

use crate::client::{Connection, DynamoDb};
use crate::definition::{Index, KeySchema};
use crate::error::Error;
use crate::expression::{Attr, Condition, Expressions, Node, Path, attr};
use crate::model::{Model, Update};
use crate::raw::{Decorator, Operation, RawDynamoDbQuery, decorate};
use crate::value::{IntoKey, Item, item_from_json, item_json, key_text, marshal_item, pick};

/// With a filter, a request reads at least this many items, so that a selective filter
/// doesn't take a request per item.
const FILTERED_BATCH: usize = 25;

/// How a clause joins the clauses before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Boolean {
    And,
    Or,
}

/// Where a query starts reading.
#[derive(Debug, Clone)]
enum Start {
    /// After this exclusive start key.
    Key(Item),
    /// After this model, whose key attributes, and those of the index, are taken.
    Model(Item),
    /// After the key encoded in a cursor.
    Cursor(String),
}

/// A query on a model's table.
///
/// It reads with `GetItem` when its conditions name one whole key with `=`, with `Query`
/// when a partition key, of the table or of one of the model's [indexes](Model::INDEXES), is
/// compared with `=`, and with `Scan` otherwise. [`to_dynamodb_query`](Self::to_dynamodb_query)
/// shows which, and the request.
///
/// ```no_run
/// # use laravel_dynamodb::{Model, KeySchema, KeyType};
/// # #[derive(serde::Serialize, serde::Deserialize)]
/// # struct Order { customer_id: String, order_id: String, total: u32 }
/// # impl Model for Order {
/// #     const TABLE: &'static str = "orders";
/// #     const KEY: KeySchema = KeySchema::hash("customer_id", KeyType::String).range("order_id", KeyType::String);
/// # }
/// # async fn example() -> Result<(), laravel_dynamodb::Error> {
/// let orders = Order::query()
///     .where_eq("customer_id", "c-1")
///     .where_begins_with("order_id", "2026-")
///     .where_gt("total", 100)
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
#[must_use = "a query does nothing until it is run"]
pub struct Query<M> {
    clauses: Vec<(Boolean, Node)>,
    index: Option<String>,
    select: Vec<Path>,
    limit: Option<usize>,
    start: Option<Start>,
    consistent: bool,
    forward: Option<bool>,
    decorators: Vec<Decorator>,
    scoped: bool,
    model: PhantomData<fn() -> M>,
}

impl<M> Clone for Query<M> {
    fn clone(&self) -> Self {
        Self {
            clauses: self.clauses.clone(),
            index: self.index.clone(),
            select: self.select.clone(),
            limit: self.limit,
            start: self.start.clone(),
            consistent: self.consistent,
            forward: self.forward,
            decorators: self.decorators.clone(),
            scoped: self.scoped,
            model: PhantomData,
        }
    }
}

impl<M> fmt::Debug for Query<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Query")
            .field("model", &std::any::type_name::<M>())
            .field("clauses", &self.clauses)
            .field("index", &self.index)
            .field("limit", &self.limit)
            .finish_non_exhaustive()
    }
}

macro_rules! where_methods {
    ($(
        $and:ident, $or:ident, ($($arg:ident: $type:ty),*) => |$attr:ident| $condition:expr, $doc:literal;
    )*) => {
        impl<M: Model> Query<M> {
            $(
                #[doc = concat!("Only items where ", $doc, ".")]
                pub fn $and(self, path: impl Into<Path>, $($arg: $type),*) -> Self {
                    let $attr: Attr = attr(path);
                    self.filter($condition)
                }

                #[doc = concat!("Or items where ", $doc, ".")]
                pub fn $or(self, path: impl Into<Path>, $($arg: $type),*) -> Self {
                    let $attr: Attr = attr(path);
                    self.or_filter($condition)
                }
            )*
        }
    };
}

where_methods! {
    where_eq, or_where_eq, (value: impl Serialize) => |a| a.eq(value), "the attribute equals the value";
    where_ne, or_where_ne, (value: impl Serialize) => |a| a.ne(value), "the attribute doesn't equal the value";
    where_gt, or_where_gt, (value: impl Serialize) => |a| a.gt(value), "the attribute is greater than the value";
    where_ge, or_where_ge, (value: impl Serialize) => |a| a.ge(value), "the attribute is greater than or equal to the value";
    where_lt, or_where_lt, (value: impl Serialize) => |a| a.lt(value), "the attribute is less than the value";
    where_le, or_where_le, (value: impl Serialize) => |a| a.le(value), "the attribute is less than or equal to the value";
    where_between, or_where_between, (low: impl Serialize, high: impl Serialize) => |a| a.between(low, high), "the attribute is between the two values, both included";
    where_begins_with, or_where_begins_with, (prefix: impl Serialize) => |a| a.begins_with(prefix), "the attribute starts with the prefix";
    where_contains, or_where_contains, (value: impl Serialize) => |a| a.contains(value), "the string, set or list contains the value";
    where_not_contains, or_where_not_contains, (value: impl Serialize) => |a| a.not_contains(value), "the string, set or list doesn't contain the value";
    where_exists, or_where_exists, () => |a| a.exists(), "the attribute exists";
    where_not_exists, or_where_not_exists, () => |a| a.not_exists(), "the attribute doesn't exist";
}

impl<M: Model> Query<M> {
    /// Only items where the attribute equals one of the values.
    pub fn where_in<V: Serialize>(
        self,
        path: impl Into<Path>,
        values: impl IntoIterator<Item = V>,
    ) -> Self {
        self.filter(attr(path).is_in(values))
    }

    /// Or items where the attribute equals one of the values.
    pub fn or_where_in<V: Serialize>(
        self,
        path: impl Into<Path>,
        values: impl IntoIterator<Item = V>,
    ) -> Self {
        self.or_filter(attr(path).is_in(values))
    }
}

impl<M: Model> Default for Query<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M: Model> Query<M> {
    /// A query on every item of the model's table.
    pub fn new() -> Self {
        Self {
            clauses: Vec::new(),
            index: None,
            select: Vec::new(),
            limit: None,
            start: None,
            consistent: false,
            forward: None,
            decorators: Vec::new(),
            scoped: true,
            model: PhantomData,
        }
    }

    /// Only items that meet the condition, as well as the conditions before it.
    pub fn filter(mut self, condition: Condition) -> Self {
        self.clauses.push((Boolean::And, condition.0));
        self
    }

    /// Or items that meet the condition.
    pub fn or_filter(mut self, condition: Condition) -> Self {
        self.clauses.push((Boolean::Or, condition.0));
        self
    }

    /// Only items that meet the conditions of the group, as the PHP package's
    /// `where(function ($query) { .. })` does.
    pub fn where_group(self, group: impl FnOnce(Self) -> Self) -> Self {
        match group(Self::new()).condition() {
            Some(condition) => self.filter(Condition(condition)),
            None => self,
        }
    }

    /// Or items that meet the conditions of the group.
    pub fn or_where_group(self, group: impl FnOnce(Self) -> Self) -> Self {
        match group(Self::new()).condition() {
            Some(condition) => self.or_filter(Condition(condition)),
            None => self,
        }
    }

    /// Run the query on this index of the model's table, as `withIndex` does. Most of the
    /// time the index is found from the conditions.
    pub fn with_index(mut self, index: impl Into<String>) -> Self {
        self.index = Some(index.into());
        self
    }

    /// Read only these attributes. Items read with a projection usually don't fit the model:
    /// read them with [`get_items`](Self::get_items) or [`get_as`](Self::get_as).
    pub fn select<P: Into<Path>>(mut self, paths: impl IntoIterator<Item = P>) -> Self {
        self.select = paths.into_iter().map(Into::into).collect();
        self
    }

    /// Return at most this many items.
    ///
    /// Unlike DynamoDB's own `Limit`, which counts the items read before the filter, this
    /// counts the items returned: the query reads on until it has them or the table ends.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// The same as [`limit`](Self::limit), as `take` is in Laravel.
    pub fn take(self, limit: usize) -> Self {
        self.limit(limit)
    }

    /// Start after this model: the item the previous page ended with, as `after` does.
    pub fn after(mut self, model: &M) -> Self {
        self.start = Some(match marshal_item(model) {
            Ok(item) => Start::Model(item),
            Err(_) => Start::Cursor(String::from("!")),
        });
        self
    }

    /// Start after this key, as `afterKey` does: [`Page::last_key`] gives it. `None` starts
    /// at the beginning.
    pub fn after_key(mut self, key: Option<Item>) -> Self {
        self.start = key.map(Start::Key);
        self
    }

    /// Start after the key encoded in a cursor, from [`Page::next_cursor`]. `None` starts at
    /// the beginning, so a cursor from a request's query string can be passed as it is.
    pub fn after_cursor(mut self, cursor: Option<&str>) -> Self {
        self.start = cursor.map(|cursor| Start::Cursor(cursor.to_owned()));
        self
    }

    /// Read with strong consistency. Global indexes don't support it.
    pub fn consistent(mut self) -> Self {
        self.consistent = true;
        self
    }

    /// Return items from the highest sort key to the lowest. Only a `Query` has an order.
    pub fn descending(mut self) -> Self {
        self.forward = Some(false);
        self
    }

    /// Change the request before it is sent, as `decorate` does. Decorators run in the order
    /// they were added.
    pub fn decorate(
        mut self,
        decorator: impl Fn(&mut RawDynamoDbQuery) + Send + Sync + 'static,
    ) -> Self {
        self.decorators.push(Arc::new(decorator));
        self
    }

    /// Leave out the model's [`global_scope`](Model::global_scope).
    pub fn without_global_scope(mut self) -> Self {
        self.scoped = false;
        self
    }

    /// Apply a scope: a function that adds to a query.
    pub fn scope(self, scope: impl FnOnce(Self) -> Self) -> Self {
        scope(self)
    }

    /// Apply the callback when `condition` is `true`.
    pub fn when(self, condition: bool, then: impl FnOnce(Self) -> Self) -> Self {
        if condition { then(self) } else { self }
    }

    /// The query's conditions as one, with `and` binding tighter than `or`.
    fn condition(&self) -> Option<Node> {
        let mut groups: Vec<Vec<Node>> = Vec::new();
        for (position, (boolean, node)) in self.clauses.iter().enumerate() {
            if position == 0 || *boolean == Boolean::Or {
                groups.push(Vec::new());
            }
            if let Some(group) = groups.last_mut() {
                group.push(node.clone());
            }
        }

        let mut groups: Vec<Node> = groups
            .into_iter()
            .map(|mut nodes| {
                if nodes.len() == 1 {
                    nodes.remove(0)
                } else {
                    Node::And(nodes)
                }
            })
            .collect();
        match groups.len() {
            0 => None,
            1 => groups.pop(),
            _ => Some(Node::Or(groups)),
        }
    }

    /// The query with the model's global scope applied.
    fn scoped(self) -> Self {
        if self.scoped {
            let mut query = M::global_scope(Self {
                scoped: false,
                ..self
            });
            query.scoped = false;
            query
        } else {
            self
        }
    }

    /// How the query reads.
    fn plan(&self) -> Plan {
        let index = self.index.as_deref();
        let declared = index.and_then(|name| M::INDEXES.iter().find(|index| index.name == name));

        // Key conditions only come from conditions that all hold: an `or` at the top makes
        // the query a scan.
        let conjuncts = if self
            .clauses
            .iter()
            .skip(1)
            .any(|(boolean, _)| *boolean == Boolean::Or)
        {
            None
        } else {
            let mut conjuncts = Vec::new();
            for (_, node) in &self.clauses {
                flatten(node, &mut conjuncts);
            }
            Some(conjuncts)
        };
        let Some(conjuncts) = conjuncts.filter(|conjuncts| !conjuncts.is_empty()) else {
            return Plan {
                op: Operation::Scan,
                index: index.map(str::to_owned),
                index_key: declared.map(|index| index.key),
                key: Vec::new(),
                filter: self.condition(),
                get: None,
            };
        };

        // The table's key comes first, then the indexes in the order the model declares them.
        let candidates: Vec<(Option<&Index>, KeySchema)> = match (index, declared) {
            (Some(_), Some(declared)) => vec![(Some(declared), declared.key)],
            (Some(_), None) => Vec::new(),
            (None, _) => std::iter::once((None, M::KEY))
                .chain(M::INDEXES.iter().map(|index| (Some(index), index.key)))
                .collect(),
        };

        let mut chosen: Option<(Option<&Index>, KeySchema, Fit)> = None;
        for (candidate, schema) in candidates {
            let Some(fit) = fit(&conjuncts, &schema) else {
                continue;
            };
            let better = chosen
                .as_ref()
                .is_none_or(|(_, _, best)| fit.range.is_some() && best.range.is_none());
            if better {
                chosen = Some((candidate, schema, fit));
            }
        }

        let Some((candidate, schema, fit)) = chosen else {
            return Plan {
                op: Operation::Scan,
                index: index.map(str::to_owned),
                index_key: declared.map(|index| index.key),
                key: Vec::new(),
                filter: self.condition(),
                get: None,
            };
        };

        let mut key = vec![conjuncts[fit.hash].clone()];
        key.extend(fit.range.map(|range| conjuncts[range].clone()));
        let rest: Vec<Node> = conjuncts
            .iter()
            .enumerate()
            .filter(|(position, _)| *position != fit.hash && Some(*position) != fit.range)
            .map(|(_, node)| node.clone())
            .collect();

        // One whole key of the table with `=`, and nothing else, is one item.
        let exact = candidate.is_none()
            && rest.is_empty()
            && (schema.range.is_none()
                || fit.range.is_some_and(|range| {
                    conjuncts[range].key_attribute().is_some_and(|(_, eq)| eq)
                }));
        let get = exact.then(|| equalities(&key)).flatten();

        Plan {
            op: if get.is_some() {
                Operation::GetItem
            } else {
                Operation::Query
            },
            index: candidate.map(|index| index.name.to_owned()),
            index_key: candidate.map(|index| index.key),
            key,
            filter: match rest.len() {
                0 => None,
                1 => rest.into_iter().next(),
                _ => Some(Node::And(rest)),
            },
            get,
        }
    }

    /// The request the query sends first: the operation, and the body.
    ///
    /// ```no_run
    /// # use laravel_dynamodb::{Model, KeySchema, KeyType, Operation};
    /// # #[derive(serde::Serialize, serde::Deserialize)]
    /// # struct Order { customer_id: String, order_id: String, total: u32 }
    /// # impl Model for Order {
    /// #     const TABLE: &'static str = "orders";
    /// #     const KEY: KeySchema = KeySchema::hash("customer_id", KeyType::String).range("order_id", KeyType::String);
    /// # }
    /// # fn example() -> Result<(), laravel_dynamodb::Error> {
    /// let raw = Order::query().where_gt("total", 10).to_dynamodb_query()?;
    ///
    /// assert_eq!(raw.op, Operation::Scan);
    /// assert_eq!(raw.query["FilterExpression"], "#total > :v1");
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails outside the application, or when a value can't be written as an attribute.
    pub fn to_dynamodb_query(&self) -> Result<RawDynamoDbQuery, Error> {
        let query = self.clone().scoped();
        let connection = model_connection::<M>()?;
        let plan = query.plan();
        let start = query.start_key(&plan)?;

        query.request(&connection, &plan, query.limit, start, false)
    }

    /// The operation the query reads with: `GetItem`, `Query` or `Scan`, before decorators.
    pub fn operation(&self) -> Operation {
        self.clone().scoped().plan().op
    }

    /// The exclusive start key for the plan.
    fn start_key(&self, plan: &Plan) -> Result<Option<Item>, Error> {
        Ok(match &self.start {
            None => None,
            Some(Start::Key(key)) => Some(key.clone()),
            Some(Start::Model(item)) => Some(plan.resume_key::<M>(item)),
            Some(Start::Cursor(cursor)) => Some(decode_cursor(cursor)?),
        })
    }

    fn request(
        &self,
        connection: &Connection,
        plan: &Plan,
        limit: Option<usize>,
        start: Option<Item>,
        count: bool,
    ) -> Result<RawDynamoDbQuery, Error> {
        let mut body = Map::new();
        body.insert(
            "TableName".to_owned(),
            Value::String(connection.table_name(M::TABLE)),
        );
        let mut expressions = Expressions::default();

        if let Some(key) = &plan.get {
            body.insert("Key".to_owned(), item_json(key));
            body.insert("ConsistentRead".to_owned(), Value::Bool(true));
        } else {
            if let Some(index) = &plan.index {
                body.insert("IndexName".to_owned(), Value::String(index.clone()));
            }
            if plan.op == Operation::Query {
                let key = match plan.key.as_slice() {
                    [single] => single.clone(),
                    nodes => Node::And(nodes.to_vec()),
                };
                body.insert(
                    "KeyConditionExpression".to_owned(),
                    Value::String(expressions.condition(&key)?),
                );
            }
            if let Some(filter) = &plan.filter {
                body.insert(
                    "FilterExpression".to_owned(),
                    Value::String(expressions.condition(filter)?),
                );
            }
            if let Some(limit) = limit {
                body.insert("Limit".to_owned(), json!(limit.max(1)));
            }
            if let Some(start) = start {
                body.insert("ExclusiveStartKey".to_owned(), item_json(&start));
            }
            if self.consistent {
                body.insert("ConsistentRead".to_owned(), Value::Bool(true));
            }
            if let (Some(forward), Operation::Query) = (self.forward, &plan.op) {
                body.insert("ScanIndexForward".to_owned(), Value::Bool(forward));
            }
            if count {
                body.insert("Select".to_owned(), Value::String("COUNT".to_owned()));
            }
        }
        if !self.select.is_empty() && !count {
            let mut paths = self.select.clone();
            if plan.get.is_none() {
                for name in plan.key_names::<M>() {
                    let path = Path::attribute(name);
                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                }
            }
            body.insert(
                "ProjectionExpression".to_owned(),
                Value::String(expressions.projection(&paths)),
            );
        }
        expressions.apply(&mut body)?;

        let mut raw = RawDynamoDbQuery {
            op: plan.op.clone(),
            query: Value::Object(body),
        };
        decorate(&mut raw, &self.decorators);
        Ok(raw)
    }

    /// Read items, a page at a time, until `want` items are found or the items end.
    ///
    /// DynamoDB's `Limit` counts the items it reads, before the filter. Without a filter it
    /// asks for exactly the items still wanted. With one it reads at least
    /// [`FILTERED_BATCH`] items a request, keeps what it wants, and resumes after the last
    /// item it kept.
    async fn fetch(
        &self,
        connection: &Connection,
        plan: &Plan,
        want: Option<usize>,
        mut start: Option<Item>,
    ) -> Result<(Vec<Item>, Option<Item>), Error> {
        let mut items = Vec::new();
        let filtered = plan.filter.is_some();

        loop {
            let remaining = want.map(|want| want.saturating_sub(items.len()));
            let limit = remaining.map(|remaining| {
                if filtered {
                    remaining.max(FILTERED_BATCH)
                } else {
                    remaining
                }
            });
            let raw = self.request(connection, plan, limit, start.take(), false)?;
            let answer = connection.call(raw.op.as_str(), raw.query).await?;

            if raw.op == Operation::GetItem {
                if let Some(item) = answer.get("Item") {
                    items.push(read_item(&raw.op, item)?);
                }
                return Ok((items, None));
            }

            if let Some(found) = answer.get("Items").and_then(Value::as_array) {
                for item in found {
                    items.push(read_item(&raw.op, item)?);
                }
            }
            let last = match answer.get("LastEvaluatedKey") {
                Some(key) => Some(read_item(&raw.op, key)?),
                None => None,
            };

            if let Some(want) = want
                && items.len() >= want
            {
                if items.len() > want {
                    items.truncate(want);
                    let resume = items.last().map(|item| plan.resume_key::<M>(item));
                    return Ok((items, resume));
                }
                return Ok((items, last));
            }
            match last {
                Some(last) => start = Some(last),
                None => return Ok((items, None)),
            }
        }
    }

    async fn run(self, want: Option<usize>) -> Result<(Vec<Item>, Option<Item>), Error> {
        let query = self.scoped();
        let connection = model_connection::<M>()?;
        let plan = query.plan();
        let start = query.start_key(&plan)?;

        query.fetch(&connection, &plan, want, start).await
    }

    /// Every matching item, or as many as the [`limit`](Self::limit), as the model.
    ///
    /// # Errors
    ///
    /// Fails when DynamoDB refuses the request, or an item doesn't fit the model.
    pub async fn get(self) -> Result<Vec<M>, Error> {
        self.get_as().await
    }

    /// Every matching item, read into another type, such as one that fits a projection.
    ///
    /// # Errors
    ///
    /// Fails when DynamoDB refuses the request, or an item doesn't fit the type.
    pub async fn get_as<T: DeserializeOwned>(self) -> Result<Vec<T>, Error> {
        self.get_items()
            .await?
            .into_iter()
            .map(|item| unmarshal::<T>(M::TABLE, item))
            .collect()
    }

    /// Every matching item, as it is stored.
    ///
    /// # Errors
    ///
    /// Fails when DynamoDB refuses the request.
    pub async fn get_items(self) -> Result<Vec<Item>, Error> {
        let limit = self.limit;
        Ok(self.run(limit).await?.0)
    }

    /// The first matching item.
    ///
    /// # Errors
    ///
    /// Fails when DynamoDB refuses the request, or the item doesn't fit the model.
    pub async fn first(self) -> Result<Option<M>, Error> {
        let (items, _) = self.run(Some(1)).await?;
        items
            .into_iter()
            .next()
            .map(|item| unmarshal::<M>(M::TABLE, item))
            .transpose()
    }

    /// The first matching item, or [`Error::NotFound`], which answers `404`.
    ///
    /// # Errors
    ///
    /// Fails when nothing matches, and as [`first`](Self::first) does.
    pub async fn first_or_fail(self) -> Result<M, Error> {
        let description = self.describe();
        self.first().await?.ok_or_else(|| Error::NotFound {
            model: short_type_name::<M>(),
            key: description,
        })
    }

    /// How many items match, counted by DynamoDB without returning them.
    ///
    /// # Errors
    ///
    /// Fails when DynamoDB refuses the request.
    pub async fn count(self) -> Result<u64, Error> {
        let query = self.scoped();
        let connection = model_connection::<M>()?;
        let plan = query.plan();
        if plan.op == Operation::GetItem {
            let (items, _) = query.fetch(&connection, &plan, Some(1), None).await?;
            return Ok(items.len() as u64);
        }

        let mut start = query.start_key(&plan)?;
        let mut count: u64 = 0;
        loop {
            let raw = query.request(&connection, &plan, None, start.take(), true)?;
            let answer = connection.call(raw.op.as_str(), raw.query).await?;
            count += answer.get("Count").and_then(Value::as_u64).unwrap_or(0);
            match answer.get("LastEvaluatedKey") {
                Some(key) => start = Some(read_item(&raw.op, key)?),
                None => break,
            }
            if query.limit.is_some_and(|limit| count >= limit as u64) {
                break;
            }
        }

        Ok(query.limit.map_or(count, |limit| count.min(limit as u64)))
    }

    /// One page of up to `per_page` items, and where the next page starts.
    ///
    /// ```no_run
    /// # use laravel_dynamodb::{Model, KeySchema, KeyType};
    /// # #[derive(serde::Serialize, serde::Deserialize)]
    /// # struct Order { customer_id: String, order_id: String }
    /// # impl Model for Order {
    /// #     const TABLE: &'static str = "orders";
    /// #     const KEY: KeySchema = KeySchema::hash("customer_id", KeyType::String).range("order_id", KeyType::String);
    /// # }
    /// # async fn example() -> Result<(), laravel_dynamodb::Error> {
    /// let first = Order::query().where_eq("customer_id", "c-1").page(20).await?;
    /// let second = Order::query()
    ///     .where_eq("customer_id", "c-1")
    ///     .after_key(first.last_key().cloned())
    ///     .page(20)
    ///     .await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when DynamoDB refuses the request, or an item doesn't fit the model.
    pub async fn page(self, per_page: usize) -> Result<Page<M>, Error> {
        let (items, next) = self.run(Some(per_page.max(1))).await?;
        let items = items
            .into_iter()
            .map(|item| unmarshal::<M>(M::TABLE, item))
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Page { items, next })
    }

    /// Every matching item, `size` at a time, as `chunk` does. Each chunk is read when the
    /// stream gets to it.
    ///
    /// ```no_run
    /// use laravel::stream::TryStreamExt;
    /// # use laravel_dynamodb::{Model, KeySchema, KeyType};
    /// # #[derive(serde::Serialize, serde::Deserialize)]
    /// # struct Order { customer_id: String, order_id: String }
    /// # impl Model for Order {
    /// #     const TABLE: &'static str = "orders";
    /// #     const KEY: KeySchema = KeySchema::hash("customer_id", KeyType::String).range("order_id", KeyType::String);
    /// # }
    ///
    /// # async fn example() -> Result<(), laravel_dynamodb::Error> {
    /// let mut chunks = Order::query().chunk(100);
    /// while let Some(orders) = chunks.try_next().await? {
    ///     println!("{} orders", orders.len());
    /// }
    /// # Ok(()) }
    /// ```
    pub fn chunk(self, size: usize) -> BoxStream<'static, Result<Vec<M>, Error>> {
        let size = size.max(1);
        try_stream! {
            let query = self.scoped();
            let connection = model_connection::<M>()?;
            let plan = query.plan();
            let mut start = query.start_key(&plan)?;
            loop {
                let (items, next) = query.fetch(&connection, &plan, Some(size), start.take()).await?;
                if !items.is_empty() {
                    yield items
                        .into_iter()
                        .map(|item| unmarshal::<M>(M::TABLE, item))
                        .collect::<Result<Vec<_>, _>>()?;
                }
                match next {
                    Some(next) => start = Some(next),
                    None => break,
                }
            }
        }
        .boxed()
    }

    /// Remove attributes from the one item the query's key conditions name, as
    /// `removeAttribute` does, and return the item as it is afterwards.
    ///
    /// # Errors
    ///
    /// Fails when the conditions don't name one whole key with `=`, or the item doesn't
    /// exist.
    pub fn remove_attributes<P: Into<Path>>(
        self,
        paths: impl IntoIterator<Item = P>,
    ) -> Update<'static, M> {
        let plan = self.plan();
        let key = plan.get.ok_or_else(|| {
            Error::InvalidRequest(format!(
                "removing attributes needs the whole key of `{}` compared with `=`, and no other condition",
                M::TABLE
            ))
        });

        paths
            .into_iter()
            .fold(Update::for_key(key), |update, path| update.remove(path))
    }

    /// What the query looks for, for messages.
    fn describe(&self) -> String {
        match self.condition() {
            Some(node) => {
                let mut expressions = Expressions::default();
                match expressions.condition(&node) {
                    Ok(text) => {
                        let mut body = Map::new();
                        let _ = expressions.apply(&mut body);
                        let mut text = text;
                        let mut replacements: Vec<(String, String)> = Vec::new();
                        if let Some(Value::Object(names)) = body.get("ExpressionAttributeNames") {
                            for (placeholder, name) in names {
                                replacements.push((
                                    placeholder.clone(),
                                    name.as_str().unwrap_or_default().to_owned(),
                                ));
                            }
                        }
                        if let Some(Value::Object(values)) = body.get("ExpressionAttributeValues") {
                            for (placeholder, value) in values {
                                replacements.push((placeholder.clone(), shown(value)));
                            }
                        }
                        // Longer placeholders first, so `:v1` doesn't replace the start of `:v10`.
                        replacements
                            .sort_by_key(|(placeholder, _)| std::cmp::Reverse(placeholder.len()));
                        for (placeholder, replacement) in replacements {
                            text = text.replace(&placeholder, &replacement);
                        }
                        format!("the query `{text}`")
                    }
                    Err(_) => "the query".to_owned(),
                }
            }
            None => "the query".to_owned(),
        }
    }
}

/// How a query reads.
#[derive(Debug)]
struct Plan {
    op: Operation,
    index: Option<String>,
    index_key: Option<KeySchema>,
    key: Vec<Node>,
    filter: Option<Node>,
    get: Option<Item>,
}

impl Plan {
    /// The attributes that make up a start key: the table's key, and the index's.
    fn key_names<M: Model>(&self) -> Vec<&'static str> {
        let mut names = M::KEY.names();
        if let Some(index) = &self.index_key {
            for name in index.names() {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names
    }

    /// The exclusive start key that resumes after this item.
    fn resume_key<M: Model>(&self, item: &Item) -> Item {
        pick(item, &self.key_names::<M>())
    }
}

/// Which conditions a key schema can take as its key conditions.
#[derive(Debug)]
struct Fit {
    hash: usize,
    range: Option<usize>,
}

fn flatten(node: &Node, into: &mut Vec<Node>) {
    match node {
        Node::And(nodes) => {
            for node in nodes {
                flatten(node, into);
            }
        }
        node => into.push(node.clone()),
    }
}

/// The key conditions this key schema can use, if it can be queried at all: its partition
/// key must be compared with `=`, and neither key attribute may be read by another condition,
/// as DynamoDB refuses key attributes in a filter of a query.
fn fit(conjuncts: &[Node], schema: &KeySchema) -> Option<Fit> {
    let hash = schema.hash.name;
    let hash_position = conjuncts
        .iter()
        .position(|node| node.key_attribute() == Some((hash, true)))?;
    if conjuncts
        .iter()
        .enumerate()
        .any(|(position, node)| position != hash_position && node.mentions(hash))
    {
        return None;
    }

    let range = match schema.range {
        None => None,
        Some(range) => {
            let mentioning: Vec<usize> = conjuncts
                .iter()
                .enumerate()
                .filter(|(_, node)| node.mentions(range.name))
                .map(|(position, _)| position)
                .collect();
            match mentioning.as_slice() {
                [] => None,
                [only]
                    if conjuncts[*only]
                        .key_attribute()
                        .is_some_and(|(name, _)| name == range.name) =>
                {
                    Some(*only)
                }
                _ => return None,
            }
        }
    };

    Some(Fit {
        hash: hash_position,
        range,
    })
}

/// The key the `=` conditions name, when they all are `=` with a value.
fn equalities(nodes: &[Node]) -> Option<Item> {
    let mut key = Item::default();
    for node in nodes {
        match node {
            Node::Compare {
                path,
                comparator: crate::expression::Comparator::Eq,
                value: Ok(value),
            } => {
                key.insert(path.top_level()?.to_owned(), value.clone());
            }
            _ => return None,
        }
    }
    Some(key)
}

pub(crate) fn model_connection<M: Model>() -> Result<Connection, Error> {
    DynamoDb::require()?.connection(M::CONNECTION)
}

fn read_item(op: &Operation, json: &Value) -> Result<Item, Error> {
    item_from_json(json).map_err(|reason| Error::InvalidResponse {
        operation: op.to_string(),
        reason,
    })
}

pub(crate) fn unmarshal<T: DeserializeOwned>(table: &str, item: Item) -> Result<T, Error> {
    serde_dynamo::from_item(item).map_err(|error| Error::Unmarshal {
        table: table.to_owned(),
        target: std::any::type_name::<T>().to_owned(),
        reason: error.to_string(),
    })
}

pub(crate) fn short_type_name<T>() -> String {
    let name = std::any::type_name::<T>();
    name.rsplit("::").next().unwrap_or(name).to_owned()
}

/// A value of DynamoDB's JSON as a message shows it: `"text"`, `12`, `true`.
fn shown(value: &Value) -> String {
    match value.as_object().and_then(|value| value.iter().next()) {
        Some((kind, Value::String(text))) if kind == "S" => format!("{text:?}"),
        Some((kind, Value::String(number))) if kind == "N" => number.clone(),
        Some((kind, Value::Bool(flag))) if kind == "BOOL" => flag.to_string(),
        Some((kind, _)) if kind == "NULL" => "null".to_owned(),
        _ => value.to_string(),
    }
}

/// A key as an opaque cursor for a URL.
fn encode_cursor(key: &Item) -> String {
    URL_SAFE_NO_PAD.encode(item_json(key).to_string())
}

fn decode_cursor(cursor: &str) -> Result<Item, Error> {
    let invalid = || Error::InvalidCursor(cursor.chars().take(100).collect());
    let bytes = URL_SAFE_NO_PAD
        .decode(cursor.trim())
        .map_err(|_| invalid())?;
    let json: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;

    item_from_json(&json).map_err(|_| invalid())
}

/// One page of a query's items, and where the next page starts.
#[derive(Debug, Clone, PartialEq)]
pub struct Page<M> {
    items: Vec<M>,
    next: Option<Item>,
}

impl<M> Page<M> {
    /// The page's items.
    #[must_use]
    pub fn items(&self) -> &[M] {
        &self.items
    }

    /// The page's items, owned.
    #[must_use]
    pub fn into_items(self) -> Vec<M> {
        self.items
    }

    /// How many items the page has.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the page has no items.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The key the next page starts after (DynamoDB's `LastEvaluatedKey`), as the PHP
    /// package's `lastKey()` gives it. `None` when the items ended on this page.
    #[must_use]
    pub fn last_key(&self) -> Option<&Item> {
        self.next.as_ref()
    }

    /// Whether there may be more items after this page.
    #[must_use]
    pub fn has_more(&self) -> bool {
        self.next.is_some()
    }

    /// [`last_key`](Self::last_key) as an opaque text for a URL, which
    /// [`Query::after_cursor`] reads back.
    #[must_use]
    pub fn next_cursor(&self) -> Option<String> {
        self.next.as_ref().map(encode_cursor)
    }

    /// The page with each item changed.
    #[must_use]
    pub fn map<U>(self, change: impl FnMut(M) -> U) -> Page<U> {
        Page {
            items: self.items.into_iter().map(change).collect(),
            next: self.next,
        }
    }
}

impl<M> IntoIterator for Page<M> {
    type Item = M;
    type IntoIter = std::vec::IntoIter<M>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.into_iter()
    }
}

/// A page serializes as `{"data": [..], "next_cursor": ".."}`, the cursor being `null` on the
/// last page.
impl<M: Serialize> Serialize for Page<M> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;

        let mut page = serializer.serialize_struct("Page", 2)?;
        page.serialize_field("data", &self.items)?;
        page.serialize_field("next_cursor", &self.next_cursor())?;
        page.end()
    }
}

/// A description of the key, for [`Error::NotFound`].
pub(crate) fn describe_key<M: Model>(key: &Item) -> String {
    key_text(&M::KEY, key)
}

/// Read one item by its key.
pub(crate) async fn get_item<M: Model>(
    key: Item,
    select: &[Path],
    consistent: bool,
) -> Result<Option<Item>, Error> {
    let connection = model_connection::<M>()?;
    let mut body = Map::new();
    body.insert(
        "TableName".to_owned(),
        Value::String(connection.table_name(M::TABLE)),
    );
    body.insert("Key".to_owned(), item_json(&key));
    if consistent {
        body.insert("ConsistentRead".to_owned(), Value::Bool(true));
    }
    if !select.is_empty() {
        let mut expressions = Expressions::default();
        body.insert(
            "ProjectionExpression".to_owned(),
            Value::String(expressions.projection(select)),
        );
        expressions.apply(&mut body)?;
    }

    let answer = connection.call("GetItem", Value::Object(body)).await?;
    answer
        .get("Item")
        .map(|item| read_item(&Operation::GetItem, item))
        .transpose()
}

/// The key of a model's item.
pub(crate) fn key_of<M: Model>(key: impl IntoKey) -> Result<Item, Error> {
    key.into_key(&M::KEY, M::TABLE)
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;
    use crate::definition::{Index, KeyType};

    #[derive(Debug, Serialize, Deserialize)]
    struct Order {
        customer_id: String,
        order_id: String,
        status: String,
        total: u32,
    }

    impl Model for Order {
        const TABLE: &'static str = "orders";
        const KEY: KeySchema =
            KeySchema::hash("customer_id", KeyType::String).range("order_id", KeyType::String);
        const INDEXES: &'static [Index] = &[
            Index::global(
                "status_index",
                KeySchema::hash("status", KeyType::String).range("total", KeyType::Number),
            ),
            Index::global(
                "status_only_index",
                KeySchema::hash("status", KeyType::String),
            ),
            Index::local(
                "customer_total_index",
                KeySchema::hash("customer_id", KeyType::String).range("total", KeyType::Number),
            ),
        ];
    }

    fn plan(query: Query<Order>) -> (Operation, Option<String>, Vec<String>, Option<String>) {
        let plan = query.plan();
        let mut expressions = Expressions::default();
        let key = plan
            .key
            .iter()
            .map(|node| expressions.condition(node).unwrap())
            .collect();
        let filter = plan
            .filter
            .as_ref()
            .map(|node| expressions.condition(node).unwrap());
        (plan.op, plan.index, key, filter)
    }

    #[test]
    fn no_conditions_scan() {
        let (op, index, key, filter) = plan(Order::query());

        assert_eq!(op, Operation::Scan);
        assert_eq!((index, key, filter), (None, vec![], None));
    }

    #[test]
    fn a_whole_key_with_equals_reads_one_item() {
        let query = Order::query()
            .where_eq("customer_id", "c-1")
            .where_eq("order_id", "o-1");

        assert_eq!(query.plan().op, Operation::GetItem);
        assert_eq!(
            key_text(&Order::KEY, &query.plan().get.unwrap()),
            "customer_id = \"c-1\", order_id = \"o-1\""
        );
    }

    #[test]
    fn the_partition_key_queries_the_table_and_the_rest_filters() {
        let (op, index, key, filter) = plan(
            Order::query()
                .where_eq("customer_id", "c-1")
                .where_begins_with("order_id", "2026")
                .where_contains("note", "gift"),
        );

        assert_eq!(op, Operation::Query);
        assert_eq!(index, None);
        assert_eq!(key, ["#customer_id = :v1", "begins_with(#order_id, :v2)"]);
        assert_eq!(filter.as_deref(), Some("contains(#note, :v3)"));
    }

    #[test]
    fn an_index_is_used_when_its_partition_key_is_compared_with_equals() {
        let (op, index, key, filter) = plan(Order::query().where_eq("status", "paid"));

        assert_eq!(op, Operation::Query);
        assert_eq!(index.as_deref(), Some("status_index"));
        assert_eq!(key, ["#status = :v1"]);
        assert_eq!(filter, None);
    }

    #[test]
    fn an_index_whose_sort_key_is_constrained_wins() {
        let (_, index, key, filter) = plan(
            Order::query()
                .where_eq("customer_id", "c-1")
                .where_gt("total", 100),
        );
        assert_eq!(index.as_deref(), Some("customer_total_index"));
        assert_eq!(key, ["#customer_id = :v1", "#total > :v2"]);
        assert_eq!(filter, None);

        let (_, index, _, filter) = plan(
            Order::query()
                .where_eq("customer_id", "c-1")
                .where_eq("status", "paid"),
        );
        assert_eq!(index, None);
        assert_eq!(filter.as_deref(), Some("#status = :v2"));
    }

    #[test]
    fn a_chosen_index_is_used() {
        let (op, index, key, filter) = plan(
            Order::query()
                .where_eq("status", "paid")
                .where_gt("total", 5)
                .with_index("status_only_index"),
        );

        assert_eq!(op, Operation::Query);
        assert_eq!(index.as_deref(), Some("status_only_index"));
        assert_eq!(key, ["#status = :v1"]);
        assert_eq!(filter.as_deref(), Some("#total > :v2"));
    }

    #[test]
    fn an_or_at_the_top_scans() {
        let (op, index, key, filter) = plan(
            Order::query()
                .where_eq("customer_id", "c-1")
                .or_where_eq("status", "paid")
                .where_gt("total", 3),
        );

        assert_eq!(op, Operation::Scan);
        assert_eq!((index, key), (None, vec![]));
        assert_eq!(
            filter.as_deref(),
            Some("#customer_id = :v1 OR (#status = :v2 AND #total > :v3)")
        );
    }

    #[test]
    fn a_key_attribute_that_would_land_in_the_filter_rules_the_key_out() {
        // Two conditions on the sort key: DynamoDB takes one in the key condition and refuses
        // the other in the filter, so the table's key can't be used, nor the local index.
        let (op, index, _, filter) = plan(
            Order::query()
                .where_eq("customer_id", "c-1")
                .where_gt("order_id", "a")
                .where_lt("order_id", "m"),
        );
        assert_eq!(op, Operation::Query);
        assert_eq!(index.as_deref(), Some("customer_total_index"));
        assert_eq!(
            filter.as_deref(),
            Some("#order_id > :v2 AND #order_id < :v3")
        );

        let (op, _, _, _) = plan(
            Order::query()
                .where_eq("status", "paid")
                .where_ne("status", "void"),
        );
        assert_eq!(op, Operation::Scan);
    }

    #[test]
    fn groups_join_with_and() {
        let (op, _, key, filter) = plan(Order::query().where_eq("customer_id", "c-1").where_group(
            |query| {
                query
                    .where_eq("status", "paid")
                    .or_where_eq("status", "sent")
            },
        ));

        assert_eq!(op, Operation::Query);
        assert_eq!(key, ["#customer_id = :v1"]);
        assert_eq!(filter.as_deref(), Some("#status = :v2 OR #status = :v3"));
    }

    #[test]
    fn cursors_go_both_ways() {
        let mut key = Item::default();
        key.insert("customer_id".into(), crate::AttributeValue::S("c-1".into()));
        key.insert("order_id".into(), crate::AttributeValue::S("o/9+".into()));
        let page = Page {
            items: vec![1],
            next: Some(key.clone()),
        };

        let cursor = page.next_cursor().unwrap();
        assert!(
            cursor
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        );
        assert_eq!(decode_cursor(&cursor).unwrap(), key);
        assert_eq!(
            decode_cursor("not a cursor").unwrap_err(),
            Error::InvalidCursor("not a cursor".to_owned())
        );
        assert_eq!(
            serde_json::to_value(&page).unwrap(),
            json!({ "data": [1], "next_cursor": cursor })
        );
    }
}
