//! The fake's tables, and the operations DynamoDB runs on them.

use std::collections::{BTreeMap, HashMap};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use super::Failure;
use super::eval::{self, item_size, type_name};
use super::expr::{
    self, Cmp, Cond, DocPath, KeyCondition, Placeholders, RangeCondition, Step, UpdateAction,
};
use super::number::Num;
use crate::value::{AttributeValue, Item, item_json};

/// DynamoDB returns at most this much data from one query or scan.
const PAGE_BYTES: usize = 1024 * 1024;

/// The largest item DynamoDB stores.
const ITEM_BYTES: usize = 400 * 1024;

pub(crate) fn validation(message: impl Into<String>) -> Failure {
    Failure {
        status: 400,
        code: "ValidationException".to_owned(),
        message: message.into(),
    }
}

pub(crate) fn not_found(table: &str) -> Failure {
    Failure {
        status: 400,
        code: "ResourceNotFoundException".to_owned(),
        message: format!("Requested resource not found: Table: {table} not found"),
    }
}

fn condition_failed() -> Failure {
    Failure {
        status: 400,
        code: "ConditionalCheckFailedException".to_owned(),
        message: "The conditional request failed".to_owned(),
    }
}

/// A key value in an order: numbers by value, strings and binary by bytes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Scalar {
    N(Num),
    S(String),
    B(Vec<u8>),
}

fn scalar(value: &AttributeValue) -> Option<Scalar> {
    match value {
        AttributeValue::N(number) => Num::parse(number).map(Scalar::N),
        AttributeValue::S(text) => Some(Scalar::S(text.clone())),
        AttributeValue::B(bytes) => Some(Scalar::B(bytes.clone())),
        _ => None,
    }
}

/// A key: its partition attribute, and its sort attribute.
#[derive(Debug, Clone)]
pub(crate) struct KeyDef {
    hash: (String, String),
    range: Option<(String, String)>,
}

impl KeyDef {
    fn names(&self) -> Vec<&str> {
        std::iter::once(self.hash.0.as_str())
            .chain(self.range.as_ref().map(|range| range.0.as_str()))
            .collect()
    }

    fn attributes(&self) -> impl Iterator<Item = &(String, String)> {
        std::iter::once(&self.hash).chain(self.range.as_ref())
    }

    fn schema_json(&self) -> Value {
        let mut schema = vec![json!({ "AttributeName": self.hash.0, "KeyType": "HASH" })];
        if let Some(range) = &self.range {
            schema.push(json!({ "AttributeName": range.0, "KeyType": "RANGE" }));
        }
        Value::Array(schema)
    }

    /// The item's place in this key's order, when it has the key's attributes with their
    /// types.
    fn position(&self, item: &Item) -> Option<Vec<Scalar>> {
        let mut position = Vec::new();
        for (name, kind) in self.attributes() {
            let value = item.get(name)?;
            if type_name(value) != kind {
                return None;
            }
            position.push(scalar(value)?);
        }
        Some(position)
    }
}

#[derive(Debug, Clone)]
enum Projection {
    All,
    KeysOnly,
    Include(Vec<String>),
}

#[derive(Debug, Clone)]
struct IndexDef {
    name: String,
    global: bool,
    key: KeyDef,
    projection: Projection,
    projection_json: Value,
    throughput: Option<Value>,
}

/// One table of the fake.
#[derive(Debug, Clone)]
pub(crate) struct Table {
    name: String,
    key: KeyDef,
    indexes: Vec<IndexDef>,
    definitions: Value,
    billing: Option<String>,
    throughput: Option<Value>,
    created: f64,
    items: BTreeMap<Vec<Scalar>, Item>,
}

impl Table {
    pub(crate) fn create(body: &Value) -> Result<Self, Failure> {
        let name = body["TableName"]
            .as_str()
            .filter(|name| (3..=255).contains(&name.len()))
            .ok_or_else(|| validation("TableName must be between 3 and 255 characters long"))?
            .to_owned();
        let definitions = body["AttributeDefinitions"]
            .as_array()
            .ok_or_else(|| validation("AttributeDefinitions is required"))?;
        let kinds: HashMap<&str, &str> = definitions
            .iter()
            .filter_map(|definition| {
                Some((
                    definition["AttributeName"].as_str()?,
                    definition["AttributeType"].as_str()?,
                ))
            })
            .collect();
        if kinds.values().any(|kind| !matches!(*kind, "S" | "N" | "B")) {
            return Err(validation("Member must satisfy enum value set: [B, N, S]"));
        }

        let key = key_def(&body["KeySchema"], &kinds)?;
        let billing = body["BillingMode"].as_str().map(str::to_owned);
        let provisioned = billing.as_deref() != Some("PAY_PER_REQUEST");
        let throughput = body.get("ProvisionedThroughput").cloned();
        if provisioned && throughput.is_none() {
            return Err(validation(
                "One or more parameter values were invalid: ReadCapacityUnits and WriteCapacityUnits must both be specified when BillingMode is PROVISIONED",
            ));
        }

        let mut indexes = Vec::new();
        for (field, global) in [
            ("GlobalSecondaryIndexes", true),
            ("LocalSecondaryIndexes", false),
        ] {
            for index in body[field].as_array().into_iter().flatten() {
                let index_name = index["IndexName"]
                    .as_str()
                    .ok_or_else(|| validation("IndexName is required"))?
                    .to_owned();
                let index_key = key_def(&index["KeySchema"], &kinds)?;
                if !global && (index_key.hash.0 != key.hash.0 || key.range.is_none()) {
                    return Err(validation(
                        "One or more parameter values were invalid: Table KeySchema does not have a range key, which is required when specifying a LocalSecondaryIndex",
                    ));
                }
                let projection = match index["Projection"]["ProjectionType"].as_str() {
                    Some("ALL") | None => Projection::All,
                    Some("KEYS_ONLY") => Projection::KeysOnly,
                    Some("INCLUDE") => Projection::Include(
                        index["Projection"]["NonKeyAttributes"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|name| name.as_str().map(str::to_owned))
                            .collect(),
                    ),
                    Some(other) => {
                        return Err(validation(format!("Unknown ProjectionType: {other}")));
                    }
                };
                if indexes
                    .iter()
                    .any(|known: &IndexDef| known.name == index_name)
                {
                    return Err(validation(format!(
                        "One or more parameter values were invalid: Duplicate index name: {index_name}"
                    )));
                }
                indexes.push(IndexDef {
                    name: index_name,
                    global,
                    key: index_key,
                    projection,
                    projection_json: index["Projection"].clone(),
                    throughput: index.get("ProvisionedThroughput").cloned(),
                });
            }
        }

        let used: Vec<&str> = key
            .names()
            .into_iter()
            .chain(indexes.iter().flat_map(|index| index.key.names()))
            .collect();
        if let Some(unused) = kinds.keys().find(|name| !used.contains(name)) {
            return Err(validation(format!(
                "One or more parameter values were invalid: Some AttributeDefinitions are not used. AttributeDefinitions: [{unused}]"
            )));
        }

        Ok(Self {
            name,
            key,
            indexes,
            definitions: Value::Array(definitions.clone()),
            billing,
            throughput,
            created: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |elapsed| elapsed.as_secs_f64()),
            items: BTreeMap::new(),
        })
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The table as `DescribeTable` describes it.
    pub(crate) fn describe(&self, status: &str) -> Value {
        let size: usize = self.items.values().map(item_size).sum();
        let mut table = json!({
            "TableName": self.name,
            "TableStatus": status,
            "TableArn": format!("arn:aws:dynamodb:fake:000000000000:table/{}", self.name),
            "KeySchema": self.key.schema_json(),
            "AttributeDefinitions": self.definitions,
            "CreationDateTime": self.created,
            "ItemCount": self.items.len(),
            "TableSizeBytes": size,
        });
        if let Some(mode) = &self.billing {
            table["BillingModeSummary"] = json!({ "BillingMode": mode });
        }
        if let Some(throughput) = &self.throughput {
            table["ProvisionedThroughput"] = throughput.clone();
        }

        let describe = |index: &IndexDef| {
            let count = self
                .items
                .values()
                .filter(|item| index.key.position(item).is_some())
                .count();
            let mut json = json!({
                "IndexName": index.name,
                "KeySchema": index.key.schema_json(),
                "Projection": index.projection_json,
                "ItemCount": count,
            });
            if index.global {
                json["IndexStatus"] = json!("ACTIVE");
                if let Some(throughput) = &index.throughput {
                    json["ProvisionedThroughput"] = throughput.clone();
                }
            }
            json
        };
        let global: Vec<Value> = self
            .indexes
            .iter()
            .filter(|index| index.global)
            .map(describe)
            .collect();
        let local: Vec<Value> = self
            .indexes
            .iter()
            .filter(|index| !index.global)
            .map(describe)
            .collect();
        if !global.is_empty() {
            table["GlobalSecondaryIndexes"] = Value::Array(global);
        }
        if !local.is_empty() {
            table["LocalSecondaryIndexes"] = Value::Array(local);
        }
        table
    }

    /// Every item, in key order.
    pub(crate) fn items(&self) -> Vec<Item> {
        self.items.values().cloned().collect()
    }

    /// Check a `Key`: exactly the key's attributes, with their types.
    fn key_of(&self, key: &Value) -> Result<(Vec<Scalar>, Item), Failure> {
        let mismatch = || validation("The provided key element does not match the schema");
        let key: Item = serde_json::from_value(key.clone()).map_err(|_| mismatch())?;
        if key.len() != self.key.names().len() {
            return Err(mismatch());
        }
        let position = self.key.position(&key).ok_or_else(mismatch)?;
        Ok((position, key))
    }

    /// Check an item about to be stored, and its place.
    fn checked(&self, item: &Item) -> Result<Vec<Scalar>, Failure> {
        for (name, kind) in self.key.attributes() {
            let value = item.get(name).ok_or_else(|| {
                validation(format!(
                    "One or more parameter values were invalid: Missing the key {name} in the item"
                ))
            })?;
            if type_name(value) != kind {
                return Err(validation(format!(
                    "One or more parameter values were invalid: Type mismatch for key {name} expected: {kind} actual: {}",
                    type_name(value)
                )));
            }
            if matches!(value, AttributeValue::S(text) if text.is_empty())
                || matches!(value, AttributeValue::B(bytes) if bytes.is_empty())
            {
                return Err(validation(format!(
                    "One or more parameter values are not valid. The AttributeValue for a key attribute cannot contain an empty string value. Key: {name}"
                )));
            }
        }
        for index in &self.indexes {
            for (name, kind) in index.key.attributes() {
                let Some(value) = item.get(name) else {
                    continue;
                };
                if type_name(value) != kind {
                    return Err(validation(format!(
                        "One or more parameter values were invalid: Type mismatch for Index Key {name} Expected: {kind} Actual: {} IndexName: {}",
                        type_name(value),
                        index.name
                    )));
                }
                if matches!(value, AttributeValue::S(text) if text.is_empty()) {
                    return Err(validation(format!(
                        "One or more parameter values are not valid. A value specified for a secondary index key is not supported. The AttributeValue for a key attribute cannot contain an empty string value. IndexName: {}, IndexKey: {name}",
                        index.name
                    )));
                }
            }
        }
        check_values(item)?;
        if item_size(item) > ITEM_BYTES {
            return Err(validation(
                "Item size has exceeded the maximum allowed size",
            ));
        }

        self.key
            .position(item)
            .ok_or_else(|| validation("The provided key element does not match the schema"))
    }

    fn index(&self, name: &str) -> Result<&IndexDef, Failure> {
        self.indexes
            .iter()
            .find(|index| index.name == name)
            .ok_or_else(|| {
                validation(format!(
                    "The table does not have the specified index: {name}"
                ))
            })
    }

    /// The attributes an index holds for an item.
    fn projected(&self, index: &IndexDef, item: &Item) -> Item {
        let keep: Vec<&str> = match &index.projection {
            Projection::All => return item.clone(),
            Projection::KeysOnly => self
                .key
                .names()
                .into_iter()
                .chain(index.key.names())
                .collect(),
            Projection::Include(names) => self
                .key
                .names()
                .into_iter()
                .chain(index.key.names())
                .chain(names.iter().map(String::as_str))
                .collect(),
        };
        let mut projected = Item::default();
        for name in keep {
            if let Some(value) = item.get(name) {
                projected.insert(name.to_owned(), value.clone());
            }
        }
        projected
    }

    /// The key attributes of an item for `LastEvaluatedKey`.
    fn last_key(&self, index: Option<&IndexDef>, item: &Item) -> Item {
        let mut key = Item::default();
        let names = self
            .key
            .names()
            .into_iter()
            .chain(index.map(|index| index.key.names()).unwrap_or_default());
        for name in names {
            if let Some(value) = item.get(name) {
                key.insert(name.to_owned(), value.clone());
            }
        }
        key
    }

    /// A start key's place in the order of a query or scan of the table or the index.
    fn start_position(
        &self,
        index: Option<&IndexDef>,
        start: &Value,
        scan: bool,
    ) -> Result<Vec<Scalar>, Failure> {
        let invalid = || {
            validation(
                "The provided starting key is invalid: The provided key element does not match the schema",
            )
        };
        let start: Item = serde_json::from_value(start.clone()).map_err(|_| invalid())?;
        let table = self.key.position(&start).ok_or_else(invalid)?;

        let mut position = match index {
            None => table,
            Some(index) => {
                let mut position = index.key.position(&start).ok_or_else(invalid)?;
                position.extend(table);
                position
            }
        };
        // A query's order leaves out the partition key, which all its items share.
        if !scan {
            position.remove(0);
        }
        Ok(position)
    }
}

fn key_def(schema: &Value, kinds: &HashMap<&str, &str>) -> Result<KeyDef, Failure> {
    let schema = schema
        .as_array()
        .filter(|schema| !schema.is_empty() && schema.len() <= 2)
        .ok_or_else(|| validation("KeySchema must have one or two elements"))?;
    let mut hash = None;
    let mut range = None;
    for element in schema {
        let name = element["AttributeName"]
            .as_str()
            .ok_or_else(|| validation("AttributeName is required"))?;
        let kind = kinds.get(name).ok_or_else(|| {
            validation(format!(
                "One or more parameter values were invalid: Some index key attributes are not defined in AttributeDefinitions. Keys: [{name}]"
            ))
        })?;
        let attribute = (name.to_owned(), (*kind).to_owned());
        match element["KeyType"].as_str() {
            Some("HASH") if hash.is_none() => hash = Some(attribute),
            Some("RANGE") if range.is_none() => range = Some(attribute),
            _ => {
                return Err(validation(
                    "Invalid KeySchema: a key has one HASH and at most one RANGE element",
                ));
            }
        }
    }

    Ok(KeyDef {
        hash: hash.ok_or_else(|| {
            validation("Invalid KeySchema: The first KeySchemaElement is not a HASH key type")
        })?,
        range,
    })
}

/// Sets may not be empty, nor hold the same value twice, and numbers must be numbers.
fn check_values(item: &Item) -> Result<(), Failure> {
    fn check(value: &AttributeValue) -> Result<(), Failure> {
        match value {
            AttributeValue::N(number) if Num::parse(number).is_none() => Err(validation(
                "The parameter cannot be converted to a numeric value",
            )),
            AttributeValue::Ss(set) if set.is_empty() => Err(validation(
                "One or more parameter values were invalid: An string set  may not be empty",
            )),
            AttributeValue::Ns(set) if set.is_empty() => Err(validation(
                "One or more parameter values were invalid: An number set  may not be empty",
            )),
            AttributeValue::Bs(set) if set.is_empty() => Err(validation(
                "One or more parameter values were invalid: An binary set  may not be empty",
            )),
            AttributeValue::Ss(set) if (1..set.len()).any(|at| set[..at].contains(&set[at])) => {
                Err(validation(
                    "One or more parameter values were invalid: Input collection contains duplicates",
                ))
            }
            AttributeValue::Ns(set) => {
                for number in set {
                    check(&AttributeValue::N(number.clone()))?;
                }
                Ok(())
            }
            AttributeValue::L(list) => list.iter().try_for_each(check),
            AttributeValue::M(map) => map.values().try_for_each(check),
            _ => Ok(()),
        }
    }
    item.values().try_for_each(check)
}

fn read_item(value: &Value, field: &str) -> Result<Item, Failure> {
    serde_json::from_value(value.clone()).map_err(|error| {
        validation(format!(
            "One or more parameter values were invalid: {field}: {error}"
        ))
    })
}

fn condition_of(
    body: &Value,
    field: &str,
    placeholders: &mut Placeholders<'_>,
) -> Result<Option<Cond>, Failure> {
    body.get(field)
        .and_then(Value::as_str)
        .map(|text| {
            expr::condition(text, placeholders)
                .map_err(|reason| validation(format!("Invalid {field}: {reason}")))
        })
        .transpose()
}

fn projection_of(
    body: &Value,
    placeholders: &mut Placeholders<'_>,
) -> Result<Option<Vec<DocPath>>, Failure> {
    body.get("ProjectionExpression")
        .and_then(Value::as_str)
        .map(|text| {
            expr::projection(text, placeholders)
                .map_err(|reason| validation(format!("Invalid ProjectionExpression: {reason}")))
        })
        .transpose()
}

fn unused(placeholders: &Placeholders<'_>) -> Result<(), Failure> {
    placeholders.check_unused().map_err(validation)
}

fn consumed(body: &Value, table: &str, answer: &mut Map<String, Value>) {
    if matches!(
        body["ReturnConsumedCapacity"].as_str(),
        Some("TOTAL" | "INDEXES")
    ) {
        answer.insert(
            "ConsumedCapacity".to_owned(),
            json!({ "TableName": table, "CapacityUnits": 1.0 }),
        );
    }
}

fn returned(body: &Value, allowed: &[&str]) -> Result<String, Failure> {
    let value = body["ReturnValues"].as_str().unwrap_or("NONE");
    if allowed.contains(&value) {
        Ok(value.to_owned())
    } else {
        Err(validation(format!(
            "ReturnValues can not be {value} for this operation"
        )))
    }
}

impl Table {
    pub(crate) fn get_item(&self, body: &Value) -> Result<Value, Failure> {
        let (position, _) = self.key_of(&body["Key"])?;
        let mut placeholders = Placeholders::new(body);
        let projection = projection_of(body, &mut placeholders)?;
        unused(&placeholders)?;

        let mut answer = Map::new();
        if let Some(item) = self.items.get(&position) {
            let item = match &projection {
                Some(paths) => eval::project(item, paths),
                None => item.clone(),
            };
            answer.insert("Item".to_owned(), item_json(&item));
        }
        consumed(body, &self.name, &mut answer);
        Ok(Value::Object(answer))
    }

    pub(crate) fn put_item(&mut self, body: &Value) -> Result<Value, Failure> {
        let item = read_item(&body["Item"], "Item")?;
        let position = self.checked(&item)?;
        let mut placeholders = Placeholders::new(body);
        let condition = condition_of(body, "ConditionExpression", &mut placeholders)?;
        unused(&placeholders)?;
        let returns = returned(body, &["NONE", "ALL_OLD"])?;

        let old = self.items.get(&position).cloned();
        if let Some(condition) = &condition
            && !eval::holds(old.as_ref().unwrap_or(&Item::default()), condition)
        {
            return Err(condition_failed());
        }
        self.items.insert(position, item);

        let mut answer = Map::new();
        if returns == "ALL_OLD"
            && let Some(old) = old
        {
            answer.insert("Attributes".to_owned(), item_json(&old));
        }
        consumed(body, &self.name, &mut answer);
        Ok(Value::Object(answer))
    }

    pub(crate) fn delete_item(&mut self, body: &Value) -> Result<Value, Failure> {
        let (position, _) = self.key_of(&body["Key"])?;
        let mut placeholders = Placeholders::new(body);
        let condition = condition_of(body, "ConditionExpression", &mut placeholders)?;
        unused(&placeholders)?;
        let returns = returned(body, &["NONE", "ALL_OLD"])?;

        let old = self.items.get(&position).cloned();
        if let Some(condition) = &condition
            && !eval::holds(old.as_ref().unwrap_or(&Item::default()), condition)
        {
            return Err(condition_failed());
        }
        self.items.remove(&position);

        let mut answer = Map::new();
        if returns == "ALL_OLD"
            && let Some(old) = old
        {
            answer.insert("Attributes".to_owned(), item_json(&old));
        }
        consumed(body, &self.name, &mut answer);
        Ok(Value::Object(answer))
    }

    pub(crate) fn update_item(&mut self, body: &Value) -> Result<Value, Failure> {
        let (position, key) = self.key_of(&body["Key"])?;
        let mut placeholders = Placeholders::new(body);
        let actions: Vec<UpdateAction> = match body.get("UpdateExpression").and_then(Value::as_str)
        {
            Some(text) => expr::update(text, &mut placeholders)
                .map_err(|reason| validation(format!("Invalid UpdateExpression: {reason}")))?,
            None => Vec::new(),
        };
        let condition = condition_of(body, "ConditionExpression", &mut placeholders)?;
        unused(&placeholders)?;
        let returns = returned(
            body,
            &["NONE", "ALL_OLD", "UPDATED_OLD", "ALL_NEW", "UPDATED_NEW"],
        )?;

        for action in &actions {
            let path = match action {
                UpdateAction::Set(path, _)
                | UpdateAction::Remove(path)
                | UpdateAction::Add(path, _)
                | UpdateAction::Delete(path, _) => path,
            };
            if let Some(Step::Name(name)) = path.first()
                && self.key.names().contains(&name.as_str())
            {
                return Err(validation(format!(
                    "One or more parameter values were invalid: Cannot update attribute {name}. This attribute is part of the key"
                )));
            }
        }

        let old = self.items.get(&position).cloned();
        let before = old.clone().unwrap_or_default();
        if let Some(condition) = &condition
            && !eval::holds(&before, condition)
        {
            return Err(condition_failed());
        }

        let mut item = old.clone().unwrap_or(key);
        let touched = eval::apply(&before, &mut item, &actions).map_err(validation)?;
        self.checked(&item)?;
        self.items.insert(position, item.clone());

        let pick = |item: &Item| {
            let mut picked = Item::default();
            for name in &touched {
                if let Some(value) = item.get(name) {
                    picked.insert(name.clone(), value.clone());
                }
            }
            picked
        };
        let attributes = match returns.as_str() {
            "ALL_NEW" => Some(item),
            "UPDATED_NEW" => Some(pick(&item)),
            "ALL_OLD" => old,
            "UPDATED_OLD" => old.as_ref().map(pick),
            _ => None,
        };

        let mut answer = Map::new();
        if let Some(attributes) = attributes.filter(|attributes| !attributes.is_empty()) {
            answer.insert("Attributes".to_owned(), item_json(&attributes));
        }
        consumed(body, &self.name, &mut answer);
        Ok(Value::Object(answer))
    }

    /// `Query` and `Scan`.
    pub(crate) fn read(&self, body: &Value, scan: bool) -> Result<Value, Failure> {
        let index = body["IndexName"]
            .as_str()
            .map(|name| self.index(name))
            .transpose()?;
        if index.is_some_and(|index| index.global) && body["ConsistentRead"] == true {
            return Err(validation(
                "Consistent reads are not supported on global secondary indexes",
            ));
        }
        let key = index.map_or(&self.key, |index| &index.key);

        let mut placeholders = Placeholders::new(body);
        let key_condition: Option<KeyCondition> = if scan {
            None
        } else {
            let text = body["KeyConditionExpression"]
                .as_str()
                .ok_or_else(|| validation("Either the KeyConditions or KeyConditionExpression parameter must be specified in the request."))?;
            let condition = expr::condition(text, &mut placeholders).map_err(|reason| {
                validation(format!("Invalid KeyConditionExpression: {reason}"))
            })?;
            Some(
                expr::key_condition(
                    &condition,
                    &key.hash.0,
                    key.range.as_ref().map(|range| range.0.as_str()),
                )
                .map_err(validation)?,
            )
        };
        let filter = condition_of(body, "FilterExpression", &mut placeholders)?;
        let projection = projection_of(body, &mut placeholders)?;
        unused(&placeholders)?;

        if let (Some(filter), false) = (&filter, scan) {
            let mut mentioned = BTreeMap::new();
            expr::mentioned(filter, &mut mentioned);
            if let Some(name) = key
                .names()
                .into_iter()
                .find(|name| mentioned.contains_key(*name))
            {
                return Err(validation(format!(
                    "Filter Expression can only contain non-primary key attributes: Primary key attribute: {name}"
                )));
            }
        }
        let limit = match body.get("Limit") {
            Some(limit) => Some(
                limit
                    .as_u64()
                    .filter(|limit| *limit >= 1)
                    .ok_or_else(|| validation("Limit must be greater than or equal to 1"))?,
            ),
            None => None,
        };
        let count_only = body["Select"] == "COUNT";
        let forward = body["ScanIndexForward"] != false;
        let segment = match (body["Segment"].as_u64(), body["TotalSegments"].as_u64()) {
            (Some(segment), Some(total)) if segment < total => Some((segment, total)),
            (None, None) => None,
            _ => return Err(validation("Segment must be less than TotalSegments")),
        };

        // The items the table or the index holds, each with its place in the order.
        let mut rows: Vec<(Vec<Scalar>, Item)> = Vec::new();
        for (table_position, item) in &self.items {
            let (place, held) = match index {
                None => (table_position.clone(), item.clone()),
                Some(index) => {
                    let Some(mut place) = index.key.position(item) else {
                        continue;
                    };
                    place.extend(table_position.iter().cloned());
                    (place, self.projected(index, item))
                }
            };
            rows.push((place, held));
        }

        if let Some(condition) = &key_condition {
            let hash = scalar(&condition.hash.1);
            rows.retain(|(place, item)| {
                Some(&place[0]) == hash.as_ref()
                    && condition.range.as_ref().is_none_or(|(name, range)| {
                        item.get(name).is_some_and(|value| in_range(value, range))
                    })
            });
            // A query orders by the sort key, then by the table's key.
            for (place, _) in &mut rows {
                place.remove(0);
            }
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        if !forward && !scan {
            rows.reverse();
        }
        if let Some((segment, total)) = segment {
            rows.retain(|(place, _)| segment_of(&place[0], total) == segment);
        }

        if let Some(start) = body.get("ExclusiveStartKey") {
            let start = self.start_position(index, start, scan)?;
            rows.retain(|(place, _)| {
                if forward || scan {
                    *place > start
                } else {
                    *place < start
                }
            });
        }

        let mut items = Vec::new();
        let mut scanned = 0;
        let mut bytes = 0;
        let mut last = None;
        let total = rows.len();
        for (position, (_, item)) in rows.into_iter().enumerate() {
            scanned += 1;
            bytes += item_size(&item);
            if filter
                .as_ref()
                .is_none_or(|filter| eval::holds(&item, filter))
            {
                items.push(item.clone());
            }
            let full = limit.is_some_and(|limit| scanned as u64 >= limit) || bytes >= PAGE_BYTES;
            if full {
                if limit.is_some_and(|limit| scanned as u64 >= limit) || position + 1 < total {
                    last = Some(self.last_key(index, &item));
                }
                break;
            }
        }

        let mut answer = Map::new();
        answer.insert("Count".to_owned(), json!(items.len()));
        answer.insert("ScannedCount".to_owned(), json!(scanned));
        if !count_only {
            let items: Vec<Value> = items
                .iter()
                .map(|item| match &projection {
                    Some(paths) => item_json(&eval::project(item, paths)),
                    None => item_json(item),
                })
                .collect();
            answer.insert("Items".to_owned(), Value::Array(items));
        }
        if let Some(last) = last {
            answer.insert("LastEvaluatedKey".to_owned(), item_json(&last));
        }
        consumed(body, &self.name, &mut answer);
        Ok(Value::Object(answer))
    }

    /// The items with these keys, for `BatchGetItem`.
    pub(crate) fn get_many(&self, request: &Value) -> Result<Vec<Value>, Failure> {
        let mut placeholders = Placeholders::new(request);
        let projection = projection_of(request, &mut placeholders)?;
        unused(&placeholders)?;

        let mut found = Vec::new();
        let mut seen = Vec::new();
        for key in request["Keys"].as_array().into_iter().flatten() {
            let (position, _) = self.key_of(key)?;
            if seen.contains(&position) {
                return Err(validation("Provided list of item keys contains duplicates"));
            }
            if let Some(item) = self.items.get(&position) {
                found.push(match &projection {
                    Some(paths) => item_json(&eval::project(item, paths)),
                    None => item_json(item),
                });
            }
            seen.push(position);
        }
        Ok(found)
    }

    /// Check one request of `BatchWriteItem`, and the key it writes.
    pub(crate) fn check_write(&self, request: &Value) -> Result<Vec<Scalar>, Failure> {
        if let Some(put) = request.get("PutRequest") {
            let item = read_item(&put["Item"], "Item")?;
            self.checked(&item)
        } else if let Some(delete) = request.get("DeleteRequest") {
            Ok(self.key_of(&delete["Key"])?.0)
        } else {
            Err(validation(
                "A request must have a PutRequest or a DeleteRequest",
            ))
        }
    }

    pub(crate) fn write(&mut self, request: &Value) -> Result<(), Failure> {
        let position = self.check_write(request)?;
        match request.get("PutRequest") {
            Some(put) => {
                self.items
                    .insert(position, read_item(&put["Item"], "Item")?);
            }
            None => {
                self.items.remove(&position);
            }
        }
        Ok(())
    }
}

fn in_range(value: &AttributeValue, range: &RangeCondition) -> bool {
    use std::cmp::Ordering;

    match range {
        RangeCondition::Compare(comparator, bound) => match eval::order(value, bound) {
            Some(order) => match comparator {
                Cmp::Eq => order == Ordering::Equal,
                Cmp::Lt => order == Ordering::Less,
                Cmp::Le => order != Ordering::Greater,
                Cmp::Gt => order == Ordering::Greater,
                Cmp::Ge => order != Ordering::Less,
                Cmp::Ne => false,
            },
            None => false,
        },
        RangeCondition::Between(low, high) => {
            matches!(
                eval::order(value, low),
                Some(Ordering::Greater | Ordering::Equal)
            ) && matches!(
                eval::order(value, high),
                Some(Ordering::Less | Ordering::Equal)
            )
        }
        RangeCondition::BeginsWith(prefix) => match (value, prefix) {
            (AttributeValue::S(text), AttributeValue::S(prefix)) => {
                text.starts_with(prefix.as_str())
            }
            (AttributeValue::B(bytes), AttributeValue::B(prefix)) => bytes.starts_with(prefix),
            _ => false,
        },
    }
}

/// Which segment of a parallel scan an item falls in, by its partition key.
fn segment_of(scalar: &Scalar, total: u64) -> u64 {
    let text = format!("{scalar:?}");
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    hash % total
}
