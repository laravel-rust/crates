//! Conditions on attributes, and the expressions DynamoDB reads them from.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::ops::{BitAnd, BitOr, Not};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::error::Error;
use crate::value::{AttributeValue, marshal_value, value_json};

/// A path to an attribute: a name, a key of a map (`address.city`), or an element of a list
/// (`tags[0]`). Paths are written as in the PHP package, and can go any depth:
/// `orders[2].lines[0].sku`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Path(Vec<Segment>);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Segment {
    Name(String),
    Index(usize),
}

impl Path {
    /// Read a path written with dots and brackets.
    #[must_use]
    pub fn parse(path: &str) -> Self {
        let mut segments = Vec::new();
        for part in path.split('.') {
            let (name, mut rest) = match part.find('[') {
                Some(start) => (&part[..start], &part[start..]),
                None => (part, ""),
            };
            if !name.is_empty() || rest.is_empty() {
                segments.push(Segment::Name(name.to_owned()));
            }
            while let Some(inner) = rest.strip_prefix('[') {
                let Some(end) = inner.find(']') else {
                    segments.push(Segment::Name(rest.to_owned()));
                    break;
                };
                match inner[..end].trim().parse() {
                    Ok(index) => segments.push(Segment::Index(index)),
                    Err(_) => segments.push(Segment::Name(format!("[{}]", &inner[..end]))),
                }
                rest = &inner[end + 1..];
            }
        }

        Self(segments)
    }

    /// A top-level attribute whose name has dots or brackets of its own.
    #[must_use]
    pub fn attribute(name: impl Into<String>) -> Self {
        Self(vec![Segment::Name(name.into())])
    }

    /// The name, when the path is a top-level attribute.
    #[must_use]
    pub fn top_level(&self) -> Option<&str> {
        match self.0.as_slice() {
            [Segment::Name(name)] => Some(name),
            _ => None,
        }
    }

    /// The top-level attribute the path starts in.
    #[must_use]
    pub fn root(&self) -> &str {
        match self.0.first() {
            Some(Segment::Name(name)) => name,
            _ => "",
        }
    }

    pub(crate) fn segments(&self) -> &[Segment] {
        &self.0
    }
}

impl From<&str> for Path {
    fn from(path: &str) -> Self {
        Self::parse(path)
    }
}

impl From<String> for Path {
    fn from(path: String) -> Self {
        Self::parse(&path)
    }
}

impl From<&String> for Path {
    fn from(path: &String) -> Self {
        Self::parse(path)
    }
}

impl fmt::Display for Path {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (position, segment) in self.0.iter().enumerate() {
            match segment {
                Segment::Name(name) if position == 0 => formatter.write_str(name)?,
                Segment::Name(name) => write!(formatter, ".{name}")?,
                Segment::Index(index) => write!(formatter, "[{index}]")?,
            }
        }
        Ok(())
    }
}

/// An attribute to write a condition on.
///
/// ```
/// use laravel_dynamodb::attr;
///
/// let condition = attr("status").eq("paid") & (attr("total").gt(100) | attr("vip").exists());
/// # let _ = condition;
/// ```
pub fn attr(path: impl Into<Path>) -> Attr {
    Attr(path.into())
}

/// An attribute, from [`attr`], to compare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr(Path);

/// A value turned into an attribute value, or why it couldn't be.
pub(crate) type Operand = Result<AttributeValue, String>;

fn operand(value: impl Serialize) -> Operand {
    marshal_value(&value).map_err(|error| error.to_string())
}

impl Attr {
    fn compare(self, comparator: Comparator, value: impl Serialize) -> Condition {
        Condition(Node::Compare {
            path: self.0,
            comparator,
            value: operand(value),
        })
    }

    /// Equal to the value.
    #[must_use]
    pub fn eq(self, value: impl Serialize) -> Condition {
        self.compare(Comparator::Eq, value)
    }

    /// Not equal to the value. An item without the attribute matches too.
    #[must_use]
    pub fn ne(self, value: impl Serialize) -> Condition {
        self.compare(Comparator::Ne, value)
    }

    /// Greater than the value.
    #[must_use]
    pub fn gt(self, value: impl Serialize) -> Condition {
        self.compare(Comparator::Gt, value)
    }

    /// Greater than or equal to the value.
    #[must_use]
    pub fn ge(self, value: impl Serialize) -> Condition {
        self.compare(Comparator::Ge, value)
    }

    /// Less than the value.
    #[must_use]
    pub fn lt(self, value: impl Serialize) -> Condition {
        self.compare(Comparator::Lt, value)
    }

    /// Less than or equal to the value.
    #[must_use]
    pub fn le(self, value: impl Serialize) -> Condition {
        self.compare(Comparator::Le, value)
    }

    /// Between the two values, both included.
    #[must_use]
    pub fn between(self, low: impl Serialize, high: impl Serialize) -> Condition {
        Condition(Node::Between {
            path: self.0,
            low: operand(low),
            high: operand(high),
        })
    }

    /// A string or binary value that starts with the prefix.
    #[must_use]
    pub fn begins_with(self, prefix: impl Serialize) -> Condition {
        Condition(Node::BeginsWith {
            path: self.0,
            value: operand(prefix),
        })
    }

    /// A string that contains the text, or a set or list that contains the value.
    #[must_use]
    pub fn contains(self, value: impl Serialize) -> Condition {
        Condition(Node::Contains {
            path: self.0,
            value: operand(value),
        })
    }

    /// The opposite of [`contains`](Self::contains).
    #[must_use]
    pub fn not_contains(self, value: impl Serialize) -> Condition {
        !self.contains(value)
    }

    /// Equal to one of the values. DynamoDB takes up to 100.
    #[must_use]
    pub fn is_in<V: Serialize>(self, values: impl IntoIterator<Item = V>) -> Condition {
        Condition(Node::In {
            path: self.0,
            values: values.into_iter().map(operand).collect(),
        })
    }

    /// The attribute is there, whatever its value.
    #[must_use]
    pub fn exists(self) -> Condition {
        Condition(Node::Exists(self.0))
    }

    /// The attribute isn't there.
    #[must_use]
    pub fn not_exists(self) -> Condition {
        Condition(Node::NotExists(self.0))
    }

    /// The attribute has this type.
    #[must_use]
    pub fn is_type(self, kind: AttributeType) -> Condition {
        Condition(Node::Type { path: self.0, kind })
    }

    /// The size of the attribute: a string's length, a binary's bytes, a set's, list's or
    /// map's elements.
    #[must_use]
    pub fn size(self) -> Size {
        Size(self.0)
    }
}

/// The size of an attribute, from [`Attr::size`], to compare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Size(Path);

macro_rules! size_comparisons {
    ($($method:ident => $comparator:ident, $doc:literal;)*) => {
        impl Size {
            $(
                #[doc = $doc]
                #[must_use]
                pub fn $method(self, size: u64) -> Condition {
                    Condition(Node::Size { path: self.0, comparator: Comparator::$comparator, value: size })
                }
            )*
        }
    };
}

size_comparisons! {
    eq => Eq, "The size is this.";
    ne => Ne, "The size isn't this.";
    gt => Gt, "The size is greater than this.";
    ge => Ge, "The size is this or greater.";
    lt => Lt, "The size is less than this.";
    le => Le, "The size is this or less.";
}

/// The types an attribute can have, for [`Attr::is_type`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AttributeType {
    /// `S`
    String,
    /// `SS`
    StringSet,
    /// `N`
    Number,
    /// `NS`
    NumberSet,
    /// `B`
    Binary,
    /// `BS`
    BinarySet,
    /// `BOOL`
    Boolean,
    /// `NULL`
    Null,
    /// `L`
    List,
    /// `M`
    Map,
}

impl AttributeType {
    /// The name DynamoDB gives the type.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::String => "S",
            Self::StringSet => "SS",
            Self::Number => "N",
            Self::NumberSet => "NS",
            Self::Binary => "B",
            Self::BinarySet => "BS",
            Self::Boolean => "BOOL",
            Self::Null => "NULL",
            Self::List => "L",
            Self::Map => "M",
        }
    }
}

/// How two values are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Comparator {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Comparator {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Ne => "<>",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        }
    }
}

/// An expression, with its attribute names and its values.
type ExpressionParts = (String, Map<String, Value>, Map<String, Value>);

/// A condition on an item: what a query filters on, and what a write requires.
///
/// Make one with [`attr`], and combine conditions with `&` (and), `|` (or) and `!` (not).
#[derive(Debug, Clone, PartialEq)]
pub struct Condition(pub(crate) Node);

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Node {
    Compare {
        path: Path,
        comparator: Comparator,
        value: Operand,
    },
    Between {
        path: Path,
        low: Operand,
        high: Operand,
    },
    BeginsWith {
        path: Path,
        value: Operand,
    },
    Contains {
        path: Path,
        value: Operand,
    },
    In {
        path: Path,
        values: Vec<Operand>,
    },
    Exists(Path),
    NotExists(Path),
    Type {
        path: Path,
        kind: AttributeType,
    },
    Size {
        path: Path,
        comparator: Comparator,
        value: u64,
    },
    And(Vec<Node>),
    Or(Vec<Node>),
    Not(Box<Node>),
    Raw(Raw),
}

/// A condition written as DynamoDB's expression, with its own placeholders.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Raw {
    expression: String,
    names: Vec<(String, String)>,
    values: Vec<(String, Operand)>,
}

impl Condition {
    /// A condition written in DynamoDB's own syntax, for what [`attr`] can't say. Give it
    /// placeholders of its own with [`with_name`](Self::with_name) and
    /// [`with_value`](Self::with_value), with names other than those generated for the rest
    /// of the request (`#a_name`, `:v1`, ...): start yours with `#r_` and `:r_`.
    ///
    /// ```
    /// use laravel_dynamodb::Condition;
    ///
    /// let condition = Condition::raw("#r_stock > #r_reserved")
    ///     .with_name("#r_stock", "stock")
    ///     .with_name("#r_reserved", "reserved");
    /// # let _ = condition;
    /// ```
    #[must_use]
    pub fn raw(expression: impl Into<String>) -> Self {
        Self(Node::Raw(Raw {
            expression: expression.into(),
            names: Vec::new(),
            values: Vec::new(),
        }))
    }

    /// Add an attribute name placeholder to a raw condition.
    #[must_use]
    pub fn with_name(mut self, placeholder: impl Into<String>, name: impl Into<String>) -> Self {
        if let Node::Raw(raw) = &mut self.0 {
            raw.names.push((placeholder.into(), name.into()));
        }
        self
    }

    /// Add a value placeholder to a raw condition.
    #[must_use]
    pub fn with_value(mut self, placeholder: impl Into<String>, value: impl Serialize) -> Self {
        if let Node::Raw(raw) = &mut self.0 {
            raw.values.push((placeholder.into(), operand(value)));
        }
        self
    }

    /// Every one of the conditions. No conditions at all is `None`.
    pub fn all(conditions: impl IntoIterator<Item = Condition>) -> Option<Self> {
        let nodes: Vec<Node> = conditions
            .into_iter()
            .map(|condition| condition.0)
            .collect();
        match nodes.len() {
            0 => None,
            1 => nodes.into_iter().next().map(Self),
            _ => Some(Self(Node::And(nodes))),
        }
    }

    /// Any of the conditions. No conditions at all is `None`.
    pub fn any(conditions: impl IntoIterator<Item = Condition>) -> Option<Self> {
        let nodes: Vec<Node> = conditions
            .into_iter()
            .map(|condition| condition.0)
            .collect();
        match nodes.len() {
            0 => None,
            1 => nodes.into_iter().next().map(Self),
            _ => Some(Self(Node::Or(nodes))),
        }
    }

    /// The condition as DynamoDB reads it, with its placeholders, as a request would carry it.
    ///
    /// ```
    /// use laravel_dynamodb::attr;
    ///
    /// let (expression, names, values) = (attr("status").eq("paid") & attr("total").gt(100)).to_expression()?;
    ///
    /// assert_eq!(expression, "#status = :v1 AND #total > :v2");
    /// assert_eq!(names["#status"], "status");
    /// assert_eq!(values[":v2"], serde_json::json!({ "N": "100" }));
    /// # Ok::<(), laravel_dynamodb::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when a value couldn't be turned into an attribute value.
    pub fn to_expression(&self) -> Result<ExpressionParts, Error> {
        let mut expressions = Expressions::default();
        let expression = expressions.condition(&self.0)?;
        let mut body = Map::new();
        expressions.apply(&mut body)?;
        let names = match body.remove("ExpressionAttributeNames") {
            Some(Value::Object(names)) => names,
            _ => Map::new(),
        };
        let values = match body.remove("ExpressionAttributeValues") {
            Some(Value::Object(values)) => values,
            _ => Map::new(),
        };

        Ok((expression, names, values))
    }
}

impl BitAnd for Condition {
    type Output = Condition;

    fn bitand(self, other: Condition) -> Condition {
        let mut nodes = Vec::new();
        for node in [self.0, other.0] {
            match node {
                Node::And(children) => nodes.extend(children),
                node => nodes.push(node),
            }
        }
        Condition(Node::And(nodes))
    }
}

impl BitOr for Condition {
    type Output = Condition;

    fn bitor(self, other: Condition) -> Condition {
        let mut nodes = Vec::new();
        for node in [self.0, other.0] {
            match node {
                Node::Or(children) => nodes.extend(children),
                node => nodes.push(node),
            }
        }
        Condition(Node::Or(nodes))
    }
}

impl Not for Condition {
    type Output = Condition;

    fn not(self) -> Condition {
        match self.0 {
            Node::Not(inner) => Condition(*inner),
            node => Condition(Node::Not(Box::new(node))),
        }
    }
}

impl Node {
    /// The top-level attribute a key condition can be made from, with the comparison.
    pub(crate) fn key_attribute(&self) -> Option<(&str, bool)> {
        match self {
            Self::Compare {
                path, comparator, ..
            } if *comparator != Comparator::Ne => path
                .top_level()
                .map(|name| (name, *comparator == Comparator::Eq)),
            Self::Between { path, .. } | Self::BeginsWith { path, .. } => {
                path.top_level().map(|name| (name, false))
            }
            _ => None,
        }
    }

    /// Whether the condition reads this top-level attribute anywhere.
    pub(crate) fn mentions(&self, attribute: &str) -> bool {
        match self {
            Self::Compare { path, .. }
            | Self::Between { path, .. }
            | Self::BeginsWith { path, .. }
            | Self::Contains { path, .. }
            | Self::In { path, .. }
            | Self::Exists(path)
            | Self::NotExists(path)
            | Self::Type { path, .. }
            | Self::Size { path, .. } => path.root() == attribute,
            Self::And(nodes) | Self::Or(nodes) => nodes.iter().any(|node| node.mentions(attribute)),
            Self::Not(node) => node.mentions(attribute),
            Self::Raw(raw) => raw.names.iter().any(|(_, name)| name == attribute),
        }
    }
}

/// An action of an update.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    Set(Path, SetValue),
    Remove(Path),
    Add(Path, Operand),
    Delete(Path, Operand),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SetValue {
    Value(Operand),
    IfNotExists(Operand),
    Increment(Operand),
    Decrement(Operand),
    Append(Operand),
    Prepend(Operand),
}

impl Action {
    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::Set(path, _)
            | Self::Remove(path)
            | Self::Add(path, _)
            | Self::Delete(path, _) => path,
        }
    }
}

/// The placeholders of one request, and the expressions written with them.
#[derive(Debug, Default)]
pub(crate) struct Expressions {
    names: BTreeMap<String, String>,
    placeholders: HashMap<String, String>,
    values: BTreeMap<String, AttributeValue>,
    raw_values: BTreeMap<String, AttributeValue>,
    counter: usize,
}

impl Expressions {
    /// The placeholder for an attribute name: `#name` when the name is a plain word, `#a_1`
    /// otherwise.
    pub(crate) fn name(&mut self, name: &str) -> String {
        if let Some(placeholder) = self.placeholders.get(name) {
            return placeholder.clone();
        }

        let plain = name
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        let mut placeholder = if plain {
            format!("#{name}")
        } else {
            format!("#a_{}", self.names.len() + 1)
        };
        let mut attempt = 1;
        while self.names.contains_key(&placeholder) {
            attempt += 1;
            placeholder = format!("#a_{}_{attempt}", self.names.len() + 1);
        }

        self.names.insert(placeholder.clone(), name.to_owned());
        self.placeholders
            .insert(name.to_owned(), placeholder.clone());
        placeholder
    }

    pub(crate) fn path(&mut self, path: &Path) -> String {
        let mut text = String::new();
        for segment in path.segments() {
            match segment {
                Segment::Name(name) => {
                    if !text.is_empty() {
                        text.push('.');
                    }
                    let placeholder = self.name(name);
                    text.push_str(&placeholder);
                }
                Segment::Index(index) => {
                    text.push_str(&format!("[{index}]"));
                }
            }
        }
        text
    }

    pub(crate) fn value(&mut self, value: &Operand) -> Result<String, Error> {
        let value = value.clone().map_err(Error::Marshal)?;
        self.counter += 1;
        let placeholder = format!(":v{}", self.counter);
        self.values.insert(placeholder.clone(), value);
        Ok(placeholder)
    }

    pub(crate) fn condition(&mut self, node: &Node) -> Result<String, Error> {
        Ok(match node {
            Node::Compare {
                path,
                comparator,
                value,
            } => {
                let path = self.path(path);
                format!("{path} {} {}", comparator.as_str(), self.value(value)?)
            }
            Node::Between { path, low, high } => {
                let path = self.path(path);
                let low = self.value(low)?;
                format!("{path} BETWEEN {low} AND {}", self.value(high)?)
            }
            Node::BeginsWith { path, value } => {
                let path = self.path(path);
                format!("begins_with({path}, {})", self.value(value)?)
            }
            Node::Contains { path, value } => {
                let path = self.path(path);
                format!("contains({path}, {})", self.value(value)?)
            }
            Node::In { path, values } => {
                if values.is_empty() {
                    return Err(Error::InvalidRequest(format!(
                        "`{path}` is compared with an empty list; `is_in` needs at least one value"
                    )));
                }
                let path = self.path(path);
                let values = values
                    .iter()
                    .map(|value| self.value(value))
                    .collect::<Result<Vec<_>, _>>()?;
                format!("{path} IN ({})", values.join(", "))
            }
            Node::Exists(path) => format!("attribute_exists({})", self.path(path)),
            Node::NotExists(path) => format!("attribute_not_exists({})", self.path(path)),
            Node::Type { path, kind } => {
                let path = self.path(path);
                let kind = self.value(&Ok(AttributeValue::S(kind.as_str().to_owned())))?;
                format!("attribute_type({path}, {kind})")
            }
            Node::Size {
                path,
                comparator,
                value,
            } => {
                let path = self.path(path);
                let value = self.value(&Ok(AttributeValue::N(value.to_string())))?;
                format!("size({path}) {} {value}", comparator.as_str())
            }
            Node::And(nodes) => self.join(nodes, " AND ", |node| matches!(node, Node::Or(_)))?,
            Node::Or(nodes) => self.join(nodes, " OR ", |node| matches!(node, Node::And(_)))?,
            Node::Not(node) => {
                let inner = self.condition(node)?;
                if matches!(**node, Node::And(_) | Node::Or(_)) {
                    format!("NOT ({inner})")
                } else {
                    format!("NOT {inner}")
                }
            }
            Node::Raw(raw) => {
                for (placeholder, name) in &raw.names {
                    match self.names.get(placeholder) {
                        Some(known) if known != name => {
                            return Err(Error::InvalidRequest(format!(
                                "the placeholder `{placeholder}` stands for both `{known}` and `{name}`"
                            )));
                        }
                        _ => {
                            self.names.insert(placeholder.clone(), name.clone());
                        }
                    }
                }
                for (placeholder, value) in &raw.values {
                    let value = value.clone().map_err(Error::Marshal)?;
                    self.raw_values.insert(placeholder.clone(), value);
                }
                format!("({})", raw.expression)
            }
        })
    }

    fn join(
        &mut self,
        nodes: &[Node],
        separator: &str,
        grouped: impl Fn(&Node) -> bool,
    ) -> Result<String, Error> {
        let parts = nodes
            .iter()
            .map(|node| {
                let text = self.condition(node)?;
                Ok(if grouped(node) {
                    format!("({text})")
                } else {
                    text
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(parts.join(separator))
    }

    pub(crate) fn update(&mut self, actions: &[Action]) -> Result<String, Error> {
        let mut set = Vec::new();
        let mut remove = Vec::new();
        let mut add = Vec::new();
        let mut delete = Vec::new();

        for action in actions {
            match action {
                Action::Set(path, value) => {
                    let target = self.path(path);
                    let value = match value {
                        SetValue::Value(value) => self.value(value)?,
                        SetValue::IfNotExists(value) => {
                            format!("if_not_exists({target}, {})", self.value(value)?)
                        }
                        SetValue::Increment(value) => {
                            let zero = self.value(&Ok(AttributeValue::N("0".to_owned())))?;
                            format!("if_not_exists({target}, {zero}) + {}", self.value(value)?)
                        }
                        SetValue::Decrement(value) => {
                            let zero = self.value(&Ok(AttributeValue::N("0".to_owned())))?;
                            format!("if_not_exists({target}, {zero}) - {}", self.value(value)?)
                        }
                        SetValue::Append(value) => {
                            let empty = self.value(&Ok(AttributeValue::L(Vec::new())))?;
                            format!(
                                "list_append(if_not_exists({target}, {empty}), {})",
                                self.value(value)?
                            )
                        }
                        SetValue::Prepend(value) => {
                            let empty = self.value(&Ok(AttributeValue::L(Vec::new())))?;
                            format!(
                                "list_append({}, if_not_exists({target}, {empty}))",
                                self.value(value)?
                            )
                        }
                    };
                    set.push(format!("{target} = {value}"));
                }
                Action::Remove(path) => remove.push(self.path(path)),
                Action::Add(path, value) => {
                    let path = self.path(path);
                    add.push(format!("{path} {}", self.value(value)?));
                }
                Action::Delete(path, value) => {
                    let path = self.path(path);
                    delete.push(format!("{path} {}", self.value(value)?));
                }
            }
        }

        let mut clauses = Vec::new();
        for (keyword, parts) in [
            ("SET", set),
            ("REMOVE", remove),
            ("ADD", add),
            ("DELETE", delete),
        ] {
            if !parts.is_empty() {
                clauses.push(format!("{keyword} {}", parts.join(", ")));
            }
        }
        if clauses.is_empty() {
            return Err(Error::InvalidRequest(
                "the update changes nothing".to_owned(),
            ));
        }

        Ok(clauses.join(" "))
    }

    pub(crate) fn projection(&mut self, paths: &[Path]) -> String {
        paths
            .iter()
            .map(|path| self.path(path))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Put the placeholders in a request body, next to any the body already has.
    pub(crate) fn apply(self, body: &mut Map<String, Value>) -> Result<(), Error> {
        if !self.names.is_empty() {
            let names = body
                .entry("ExpressionAttributeNames")
                .or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(names) = names {
                for (placeholder, name) in self.names {
                    names.insert(placeholder, Value::String(name));
                }
            }
        }

        let mut values = self.values;
        for (placeholder, value) in self.raw_values {
            if values.contains_key(&placeholder) {
                return Err(Error::InvalidRequest(format!(
                    "the raw condition's placeholder `{placeholder}` is also generated; start yours with `:r_`"
                )));
            }
            values.insert(placeholder, value);
        }
        if !values.is_empty() {
            let target = body
                .entry("ExpressionAttributeValues")
                .or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(target) = target {
                for (placeholder, value) in values {
                    target.insert(placeholder, value_json(&value));
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn render(condition: &Condition) -> (String, Value) {
        let mut expressions = Expressions::default();
        let text = expressions.condition(&condition.0).unwrap();
        let mut body = Map::new();
        expressions.apply(&mut body).unwrap();
        (text, Value::Object(body))
    }

    #[test]
    fn paths_are_read_as_the_php_package_writes_them() {
        assert_eq!(Path::parse("name").top_level(), Some("name"));
        assert_eq!(
            Path::parse("nestedMap.foo").segments(),
            [
                Segment::Name("nestedMap".into()),
                Segment::Name("foo".into())
            ]
        );
        assert_eq!(
            Path::parse("list[0]").segments(),
            [Segment::Name("list".into()), Segment::Index(0)]
        );
        assert_eq!(
            Path::parse("orders[2].lines[0][1].sku").to_string(),
            "orders[2].lines[0][1].sku"
        );
        assert_eq!(Path::parse("a.b").root(), "a");
        assert_eq!(Path::attribute("a.b").top_level(), Some("a.b"));
    }

    #[test]
    fn every_comparison_has_its_expression() {
        let cases = [
            (attr("count").eq(1), "#count = :v1"),
            (attr("count").ne(1), "#count <> :v1"),
            (attr("count").gt(1), "#count > :v1"),
            (attr("count").ge(1), "#count >= :v1"),
            (attr("count").lt(1), "#count < :v1"),
            (attr("count").le(1), "#count <= :v1"),
            (attr("count").between(1, 9), "#count BETWEEN :v1 AND :v2"),
            (attr("name").begins_with("Ba"), "begins_with(#name, :v1)"),
            (attr("name").contains("a"), "contains(#name, :v1)"),
            (attr("name").not_contains("a"), "NOT contains(#name, :v1)"),
            (attr("count").is_in([1, 2, 3]), "#count IN (:v1, :v2, :v3)"),
            (attr("name").exists(), "attribute_exists(#name)"),
            (attr("name").not_exists(), "attribute_not_exists(#name)"),
            (
                attr("name").is_type(AttributeType::String),
                "attribute_type(#name, :v1)",
            ),
            (attr("tags").size().gt(2), "size(#tags) > :v1"),
        ];

        for (condition, expected) in cases {
            assert_eq!(render(&condition).0, expected);
        }
    }

    #[test]
    fn names_and_values_get_placeholders() {
        let (text, body) = render(&(attr("map.inner[1]").eq("x") & attr("first-name").eq(3)));

        assert_eq!(text, "#map.#inner[1] = :v1 AND #a_3 = :v2");
        assert_eq!(
            body,
            json!({
                "ExpressionAttributeNames": { "#map": "map", "#inner": "inner", "#a_3": "first-name" },
                "ExpressionAttributeValues": { ":v1": { "S": "x" }, ":v2": { "N": "3" } },
            })
        );
    }

    #[test]
    fn a_name_used_twice_has_one_placeholder() {
        let (text, body) = render(&(attr("count").gt(1) & attr("count").lt(5)));

        assert_eq!(text, "#count > :v1 AND #count < :v2");
        assert_eq!(
            body["ExpressionAttributeNames"],
            json!({ "#count": "count" })
        );
    }

    #[test]
    fn groups_keep_their_meaning() {
        let condition = attr("a").eq(1) & (attr("b").eq(2) | attr("c").eq(3));
        assert_eq!(render(&condition).0, "#a = :v1 AND (#b = :v2 OR #c = :v3)");

        let condition = (attr("a").eq(1) & attr("b").eq(2)) | attr("c").eq(3);
        assert_eq!(render(&condition).0, "(#a = :v1 AND #b = :v2) OR #c = :v3");

        let condition = !(attr("a").eq(1) | attr("b").eq(2));
        assert_eq!(render(&condition).0, "NOT (#a = :v1 OR #b = :v2)");
        assert_eq!(!!attr("a").exists(), attr("a").exists());
    }

    #[test]
    fn raw_conditions_bring_their_own_placeholders() {
        let condition = attr("status").eq("open")
            & Condition::raw("#r_stock > :r_min")
                .with_name("#r_stock", "stock")
                .with_value(":r_min", 5);
        let (text, body) = render(&condition);

        assert_eq!(text, "#status = :v1 AND (#r_stock > :r_min)");
        assert_eq!(body["ExpressionAttributeNames"]["#r_stock"], "stock");
        assert_eq!(
            body["ExpressionAttributeValues"][":r_min"],
            json!({ "N": "5" })
        );

        let clash = attr("a").eq(1)
            & Condition::raw("#b = :v1")
                .with_name("#b", "b")
                .with_value(":v1", 2);
        let mut expressions = Expressions::default();
        expressions.condition(&clash.0).unwrap();
        assert!(expressions.apply(&mut Map::new()).is_err());
    }

    #[test]
    fn an_empty_list_cant_be_compared() {
        let mut expressions = Expressions::default();
        let empty: [u8; 0] = [];

        assert!(expressions.condition(&attr("a").is_in(empty).0).is_err());
    }

    #[test]
    fn updates_group_their_actions() {
        let mut expressions = Expressions::default();
        let text = expressions
            .update(&[
                Action::Set(
                    Path::parse("status"),
                    SetValue::Value(Ok(AttributeValue::S("paid".into()))),
                ),
                Action::Set(
                    Path::parse("views"),
                    SetValue::Increment(Ok(AttributeValue::N("2".into()))),
                ),
                Action::Set(
                    Path::parse("stock"),
                    SetValue::Decrement(Ok(AttributeValue::N("1".into()))),
                ),
                Action::Set(
                    Path::parse("first_seen"),
                    SetValue::IfNotExists(Ok(AttributeValue::S("now".into()))),
                ),
                Action::Set(
                    Path::parse("log"),
                    SetValue::Append(Ok(AttributeValue::L(vec![]))),
                ),
                Action::Remove(Path::parse("note")),
                Action::Remove(Path::parse("tags[0]")),
                Action::Add(
                    Path::parse("seen"),
                    Ok(AttributeValue::Ss(vec!["a".into()])),
                ),
                Action::Delete(
                    Path::parse("flags"),
                    Ok(AttributeValue::Ss(vec!["b".into()])),
                ),
            ])
            .unwrap();

        assert_eq!(
            text,
            "SET #status = :v1, #views = if_not_exists(#views, :v2) + :v3, \
             #stock = if_not_exists(#stock, :v4) - :v5, #first_seen = if_not_exists(#first_seen, :v6), \
             #log = list_append(if_not_exists(#log, :v7), :v8) \
             REMOVE #note, #tags[0] ADD #seen :v9 DELETE #flags :v10"
        );
        assert!(Expressions::default().update(&[]).is_err());
    }

    #[test]
    fn conditions_know_which_attributes_they_read() {
        let condition = attr("a").eq(1) | (attr("b.c").exists() & !attr("d").gt(2));

        assert!(condition.0.mentions("a"));
        assert!(condition.0.mentions("b"));
        assert!(condition.0.mentions("d"));
        assert!(!condition.0.mentions("c"));
        assert_eq!(attr("a").eq(1).0.key_attribute(), Some(("a", true)));
        assert_eq!(
            attr("a").between(1, 2).0.key_attribute(),
            Some(("a", false))
        );
        assert_eq!(attr("a").ne(1).0.key_attribute(), None);
        assert_eq!(attr("a.b").eq(1).0.key_attribute(), None);
        assert_eq!(attr("a").contains(1).0.key_attribute(), None);
    }
}
