//! DynamoDB's expressions, read as DynamoDB reads them: conditions, key conditions, updates
//! and projections, with their `#name` and `:value` placeholders.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::reserved::is_reserved;
use crate::value::AttributeValue;

/// One step of a document path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Step {
    Name(String),
    Index(usize),
}

pub(crate) type DocPath = Vec<Step>;

pub(crate) fn path_text(path: &DocPath) -> String {
    let mut text = String::new();
    for step in path {
        match step {
            Step::Name(name) if text.is_empty() => text.push_str(name),
            Step::Name(name) => {
                text.push('.');
                text.push_str(name);
            }
            Step::Index(index) => text.push_str(&format!("[{index}]")),
        }
    }
    text
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// A value an expression reads.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Operand {
    Path(DocPath),
    Value(AttributeValue),
    Size(DocPath),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Cond {
    Compare(Operand, Cmp, Operand),
    Between(Operand, Operand, Operand),
    In(Operand, Vec<Operand>),
    Exists(DocPath),
    NotExists(DocPath),
    Type(DocPath, Operand),
    BeginsWith(Operand, Operand),
    Contains(Operand, Operand),
    And(Box<Cond>, Box<Cond>),
    Or(Box<Cond>, Box<Cond>),
    Not(Box<Cond>),
}

/// What a `SET` action assigns.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SetValue {
    Path(DocPath),
    Value(AttributeValue),
    IfNotExists(DocPath, Box<SetValue>),
    ListAppend(Box<SetValue>, Box<SetValue>),
    Plus(Box<SetValue>, Box<SetValue>),
    Minus(Box<SetValue>, Box<SetValue>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum UpdateAction {
    Set(DocPath, SetValue),
    Remove(DocPath),
    Add(DocPath, AttributeValue),
    Delete(DocPath, AttributeValue),
}

/// An expression that DynamoDB refuses, with its message.
pub(crate) type Refusal = String;

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Word(String),
    Name(String),
    Value(String),
    Number(usize),
    Symbol(&'static str),
}

fn tokenize(text: &str) -> Result<Vec<Token>, Refusal> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut at = 0;

    while at < chars.len() {
        let c = chars[at];
        if c.is_whitespace() {
            at += 1;
            continue;
        }
        let word = |at: &mut usize| {
            let start = *at;
            while *at < chars.len() && (chars[*at].is_alphanumeric() || chars[*at] == '_') {
                *at += 1;
            }
            chars[start..*at].iter().collect::<String>()
        };
        match c {
            '#' => {
                at += 1;
                let name = word(&mut at);
                if name.is_empty() {
                    return Err("Syntax error; token: \"#\"".to_owned());
                }
                tokens.push(Token::Name(format!("#{name}")));
            }
            ':' => {
                at += 1;
                let name = word(&mut at);
                if name.is_empty() {
                    return Err("Syntax error; token: \":\"".to_owned());
                }
                tokens.push(Token::Value(format!(":{name}")));
            }
            '0'..='9' => {
                let start = at;
                while at < chars.len() && chars[at].is_ascii_digit() {
                    at += 1;
                }
                let number: String = chars[start..at].iter().collect();
                tokens.push(Token::Number(number.parse().map_err(|_| {
                    "Syntax error; a list index is too large".to_owned()
                })?));
            }
            c if c.is_alphabetic() || c == '_' => tokens.push(Token::Word(word(&mut at))),
            _ => {
                let two: String = chars[at..(at + 2).min(chars.len())].iter().collect();
                let symbol = match two.as_str() {
                    "<>" => Some("<>"),
                    "<=" => Some("<="),
                    ">=" => Some(">="),
                    _ => None,
                };
                if let Some(symbol) = symbol {
                    tokens.push(Token::Symbol(symbol));
                    at += 2;
                    continue;
                }
                let symbol = match c {
                    '(' => "(",
                    ')' => ")",
                    '[' => "[",
                    ']' => "]",
                    ',' => ",",
                    '.' => ".",
                    '=' => "=",
                    '<' => "<",
                    '>' => ">",
                    '+' => "+",
                    '-' => "-",
                    other => return Err(format!("Syntax error; token: \"{other}\"")),
                };
                tokens.push(Token::Symbol(symbol));
                at += 1;
            }
        }
    }

    Ok(tokens)
}

/// The placeholders of a request, and which of them the expressions used.
pub(crate) struct Placeholders<'a> {
    names: Option<&'a serde_json::Map<String, Value>>,
    values: Option<&'a serde_json::Map<String, Value>>,
    used_names: BTreeSet<String>,
    used_values: BTreeSet<String>,
}

impl<'a> Placeholders<'a> {
    pub(crate) fn new(body: &'a Value) -> Self {
        Self {
            names: body
                .get("ExpressionAttributeNames")
                .and_then(Value::as_object),
            values: body
                .get("ExpressionAttributeValues")
                .and_then(Value::as_object),
            used_names: BTreeSet::new(),
            used_values: BTreeSet::new(),
        }
    }

    fn name(&mut self, placeholder: &str) -> Result<String, Refusal> {
        let name = self
            .names
            .and_then(|names| names.get(placeholder))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                format!("An expression attribute name used in the document path is not defined; attribute name: {placeholder}")
            })?;
        self.used_names.insert(placeholder.to_owned());
        Ok(name.to_owned())
    }

    fn value(&mut self, placeholder: &str) -> Result<AttributeValue, Refusal> {
        let value = self
            .values
            .and_then(|values| values.get(placeholder))
            .ok_or_else(|| {
                format!("An expression attribute value used in expression is not defined; attribute value: {placeholder}")
            })?;
        self.used_values.insert(placeholder.to_owned());
        serde_json::from_value(value.clone()).map_err(|error| {
            format!(
                "ExpressionAttributeValues contains invalid value: {error} for key {placeholder}"
            )
        })
    }

    /// DynamoDB refuses placeholders that no expression uses.
    pub(crate) fn check_unused(&self) -> Result<(), Refusal> {
        if let Some(names) = self.names {
            let unused: Vec<&String> = names
                .keys()
                .filter(|key| !self.used_names.contains(*key))
                .collect();
            if !unused.is_empty() {
                return Err(format!(
                    "Value provided in ExpressionAttributeNames unused in expressions: keys: {{{}}}",
                    unused
                        .iter()
                        .map(|key| key.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        if let Some(values) = self.values {
            let unused: Vec<&String> = values
                .keys()
                .filter(|key| !self.used_values.contains(*key))
                .collect();
            if !unused.is_empty() {
                return Err(format!(
                    "Value provided in ExpressionAttributeValues unused in expressions: keys: {{{}}}",
                    unused
                        .iter()
                        .map(|key| key.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        Ok(())
    }
}

struct Parser<'p, 'a> {
    tokens: Vec<Token>,
    at: usize,
    placeholders: &'p mut Placeholders<'a>,
}

impl<'p, 'a> Parser<'p, 'a> {
    fn new(text: &str, placeholders: &'p mut Placeholders<'a>) -> Result<Self, Refusal> {
        Ok(Self {
            tokens: tokenize(text)?,
            at: 0,
            placeholders,
        })
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    fn keyword(&self, word: &str) -> bool {
        matches!(self.peek(), Some(Token::Word(found)) if found.eq_ignore_ascii_case(word))
    }

    fn symbol(&self, symbol: &str) -> bool {
        matches!(self.peek(), Some(Token::Symbol(found)) if *found == symbol)
    }

    fn expect(&mut self, symbol: &'static str) -> Result<(), Refusal> {
        if self.symbol(symbol) {
            self.at += 1;
            Ok(())
        } else {
            Err(self.unexpected())
        }
    }

    fn unexpected(&self) -> Refusal {
        match self.peek() {
            Some(Token::Word(word)) => format!("Syntax error; token: \"{word}\""),
            Some(Token::Name(name)) | Some(Token::Value(name)) => {
                format!("Syntax error; token: \"{name}\"")
            }
            Some(Token::Number(number)) => format!("Syntax error; token: \"{number}\""),
            Some(Token::Symbol(symbol)) => format!("Syntax error; token: \"{symbol}\""),
            None => "Syntax error; token: <EOF>".to_owned(),
        }
    }

    fn done(&self) -> Result<(), Refusal> {
        if self.at < self.tokens.len() {
            Err(self.unexpected())
        } else {
            Ok(())
        }
    }

    fn path(&mut self) -> Result<DocPath, Refusal> {
        let mut path = vec![Step::Name(self.path_name()?)];
        loop {
            if self.symbol(".") {
                self.at += 1;
                path.push(Step::Name(self.path_name()?));
            } else if self.symbol("[") {
                self.at += 1;
                match self.next() {
                    Some(Token::Number(index)) => path.push(Step::Index(index)),
                    _ => return Err("Syntax error; a list index must be a number".to_owned()),
                }
                self.expect("]")?;
            } else {
                return Ok(path);
            }
        }
    }

    fn path_name(&mut self) -> Result<String, Refusal> {
        match self.next() {
            Some(Token::Name(placeholder)) => self.placeholders.name(&placeholder),
            Some(Token::Word(word)) => {
                if is_reserved(&word) {
                    return Err(format!(
                        "Attribute name is a reserved keyword; reserved keyword: {word}"
                    ));
                }
                Ok(word)
            }
            _ => {
                self.at -= 1;
                Err(self.unexpected())
            }
        }
    }

    fn operand(&mut self) -> Result<Operand, Refusal> {
        match self.peek() {
            Some(Token::Value(placeholder)) => {
                let placeholder = placeholder.clone();
                self.at += 1;
                Ok(Operand::Value(self.placeholders.value(&placeholder)?))
            }
            Some(Token::Word(word))
                if word == "size"
                    && matches!(self.tokens.get(self.at + 1), Some(Token::Symbol("("))) =>
            {
                self.at += 2;
                let path = self.path()?;
                self.expect(")")?;
                Ok(Operand::Size(path))
            }
            _ => Ok(Operand::Path(self.path()?)),
        }
    }

    fn condition(&mut self) -> Result<Cond, Refusal> {
        let mut left = self.conjunction()?;
        while self.keyword("OR") {
            self.at += 1;
            let right = self.conjunction()?;
            left = Cond::Or(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn conjunction(&mut self) -> Result<Cond, Refusal> {
        let mut left = self.negation()?;
        while self.keyword("AND") {
            self.at += 1;
            let right = self.negation()?;
            left = Cond::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn negation(&mut self) -> Result<Cond, Refusal> {
        if self.keyword("NOT") {
            self.at += 1;
            return Ok(Cond::Not(Box::new(self.negation()?)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Cond, Refusal> {
        if self.symbol("(") {
            self.at += 1;
            let inner = self.condition()?;
            self.expect(")")?;
            return Ok(inner);
        }

        if let Some(Token::Word(word)) = self.peek().cloned()
            && matches!(self.tokens.get(self.at + 1), Some(Token::Symbol("(")))
            && word != "size"
        {
            self.at += 2;
            let condition = match word.as_str() {
                "attribute_exists" => Cond::Exists(self.path()?),
                "attribute_not_exists" => Cond::NotExists(self.path()?),
                "attribute_type" => {
                    let path = self.path()?;
                    self.expect(",")?;
                    Cond::Type(path, self.operand()?)
                }
                "begins_with" => {
                    let left = self.operand()?;
                    self.expect(",")?;
                    Cond::BeginsWith(left, self.operand()?)
                }
                "contains" => {
                    let left = self.operand()?;
                    self.expect(",")?;
                    Cond::Contains(left, self.operand()?)
                }
                other => return Err(format!("Invalid function name; function: {other}")),
            };
            self.expect(")")?;
            return Ok(condition);
        }

        let left = self.operand()?;
        if self.keyword("BETWEEN") {
            self.at += 1;
            let low = self.operand()?;
            if !self.keyword("AND") {
                return Err(self.unexpected());
            }
            self.at += 1;
            let high = self.operand()?;
            return Ok(Cond::Between(left, low, high));
        }
        if self.keyword("IN") {
            self.at += 1;
            self.expect("(")?;
            let mut values = vec![self.operand()?];
            while self.symbol(",") {
                self.at += 1;
                values.push(self.operand()?);
            }
            self.expect(")")?;
            if values.len() > 100 {
                return Err("The IN operator takes at most 100 values".to_owned());
            }
            return Ok(Cond::In(left, values));
        }

        let comparator = match self.next() {
            Some(Token::Symbol("=")) => Cmp::Eq,
            Some(Token::Symbol("<>")) => Cmp::Ne,
            Some(Token::Symbol("<")) => Cmp::Lt,
            Some(Token::Symbol("<=")) => Cmp::Le,
            Some(Token::Symbol(">")) => Cmp::Gt,
            Some(Token::Symbol(">=")) => Cmp::Ge,
            _ => {
                self.at -= 1;
                return Err(self.unexpected());
            }
        };
        let right = self.operand()?;
        Ok(Cond::Compare(left, comparator, right))
    }

    fn set_value(&mut self) -> Result<SetValue, Refusal> {
        let left = self.set_operand()?;
        if self.symbol("+") {
            self.at += 1;
            return Ok(SetValue::Plus(
                Box::new(left),
                Box::new(self.set_operand()?),
            ));
        }
        if self.symbol("-") {
            self.at += 1;
            return Ok(SetValue::Minus(
                Box::new(left),
                Box::new(self.set_operand()?),
            ));
        }
        Ok(left)
    }

    fn set_operand(&mut self) -> Result<SetValue, Refusal> {
        match self.peek().cloned() {
            Some(Token::Value(placeholder)) => {
                self.at += 1;
                Ok(SetValue::Value(self.placeholders.value(&placeholder)?))
            }
            Some(Token::Word(word))
                if matches!(self.tokens.get(self.at + 1), Some(Token::Symbol("(")))
                    && (word == "if_not_exists" || word == "list_append") =>
            {
                self.at += 2;
                let value = if word == "if_not_exists" {
                    let path = self.path()?;
                    self.expect(",")?;
                    SetValue::IfNotExists(path, Box::new(self.set_operand()?))
                } else {
                    let first = self.set_operand()?;
                    self.expect(",")?;
                    SetValue::ListAppend(Box::new(first), Box::new(self.set_operand()?))
                };
                self.expect(")")?;
                Ok(value)
            }
            _ => Ok(SetValue::Path(self.path()?)),
        }
    }

    fn update(&mut self) -> Result<Vec<UpdateAction>, Refusal> {
        let mut actions = Vec::new();
        let mut seen = BTreeSet::new();

        while let Some(Token::Word(word)) = self.peek().cloned() {
            let clause = word.to_ascii_uppercase();
            if !matches!(clause.as_str(), "SET" | "REMOVE" | "ADD" | "DELETE") {
                return Err(self.unexpected());
            }
            if !seen.insert(clause.clone()) {
                return Err(format!(
                    "The \"{clause}\" section can only be used once in an update expression;"
                ));
            }
            self.at += 1;

            loop {
                let path = self.path()?;
                match clause.as_str() {
                    "SET" => {
                        self.expect("=")?;
                        actions.push(UpdateAction::Set(path, self.set_value()?));
                    }
                    "REMOVE" => actions.push(UpdateAction::Remove(path)),
                    "ADD" | "DELETE" => {
                        let value = match self.next() {
                            Some(Token::Value(placeholder)) => {
                                self.placeholders.value(&placeholder)?
                            }
                            _ => {
                                self.at -= 1;
                                return Err(self.unexpected());
                            }
                        };
                        actions.push(if clause == "ADD" {
                            UpdateAction::Add(path, value)
                        } else {
                            UpdateAction::Delete(path, value)
                        });
                    }
                    _ => unreachable!("checked above"),
                }
                if self.symbol(",") {
                    self.at += 1;
                } else {
                    break;
                }
            }
        }

        if actions.is_empty() {
            return Err(self.unexpected());
        }
        Ok(actions)
    }
}

/// Read a condition: `ConditionExpression`, `FilterExpression` or `KeyConditionExpression`.
pub(crate) fn condition(text: &str, placeholders: &mut Placeholders<'_>) -> Result<Cond, Refusal> {
    let mut parser = Parser::new(text, placeholders)?;
    if parser.tokens.is_empty() {
        return Err("The expression can not be empty;".to_owned());
    }
    let condition = parser.condition()?;
    parser.done()?;
    Ok(condition)
}

/// Read an `UpdateExpression`.
pub(crate) fn update(
    text: &str,
    placeholders: &mut Placeholders<'_>,
) -> Result<Vec<UpdateAction>, Refusal> {
    let mut parser = Parser::new(text, placeholders)?;
    let actions = parser.update()?;
    parser.done()?;

    // DynamoDB refuses two actions on overlapping paths.
    let paths: Vec<&DocPath> = actions
        .iter()
        .map(|action| match action {
            UpdateAction::Set(path, _)
            | UpdateAction::Remove(path)
            | UpdateAction::Add(path, _)
            | UpdateAction::Delete(path, _) => path,
        })
        .collect();
    for (position, first) in paths.iter().enumerate() {
        for second in &paths[position + 1..] {
            let shorter = first.len().min(second.len());
            if first[..shorter] == second[..shorter] {
                return Err(format!(
                    "Two document paths overlap with each other; must remove or rewrite one of these paths; path one: [{}], path two: [{}]",
                    path_text(first),
                    path_text(second)
                ));
            }
        }
    }

    Ok(actions)
}

/// Read a `ProjectionExpression`.
pub(crate) fn projection(
    text: &str,
    placeholders: &mut Placeholders<'_>,
) -> Result<Vec<DocPath>, Refusal> {
    let mut parser = Parser::new(text, placeholders)?;
    let mut paths = vec![parser.path()?];
    while parser.symbol(",") {
        parser.at += 1;
        paths.push(parser.path()?);
    }
    parser.done()?;
    Ok(paths)
}

/// A key condition, taken apart: the partition key's value, and the sort key's condition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct KeyCondition {
    pub hash: (String, AttributeValue),
    pub range: Option<(String, RangeCondition)>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RangeCondition {
    Compare(Cmp, AttributeValue),
    Between(AttributeValue, AttributeValue),
    BeginsWith(AttributeValue),
}

/// Check that a key condition has the shape DynamoDB accepts: the partition key with `=`,
/// and at most one condition on the sort key, joined with `AND`.
pub(crate) fn key_condition(
    condition: &Cond,
    hash: &str,
    range: Option<&str>,
) -> Result<KeyCondition, Refusal> {
    let mut parts = Vec::new();
    flatten_and(condition, &mut parts)?;

    let mut found_hash = None;
    let mut found_range = None;
    for part in parts {
        let (name, range_condition) = match part {
            Cond::Compare(Operand::Path(path), comparator, Operand::Value(value)) => (
                top_name(path)?,
                RangeCondition::Compare(*comparator, value.clone()),
            ),
            Cond::Between(Operand::Path(path), Operand::Value(low), Operand::Value(high)) => (
                top_name(path)?,
                RangeCondition::Between(low.clone(), high.clone()),
            ),
            Cond::BeginsWith(Operand::Path(path), Operand::Value(prefix)) => {
                (top_name(path)?, RangeCondition::BeginsWith(prefix.clone()))
            }
            _ => return Err("Query key condition not supported".to_owned()),
        };

        if name == hash {
            match range_condition {
                RangeCondition::Compare(Cmp::Eq, value) if found_hash.is_none() => {
                    found_hash = Some((name, value));
                }
                _ => return Err("Query key condition not supported".to_owned()),
            }
        } else if Some(name.as_str()) == range {
            if found_range.is_some()
                || matches!(range_condition, RangeCondition::Compare(Cmp::Ne, _))
            {
                return Err("Query key condition not supported".to_owned());
            }
            found_range = Some((name, range_condition));
        } else {
            return Err(format!(
                "Query condition missed key schema element: {}",
                if found_hash.is_none() {
                    hash
                } else {
                    range.unwrap_or(hash)
                }
            ));
        }
    }

    let hash =
        found_hash.ok_or_else(|| format!("Query condition missed key schema element: {hash}"))?;
    Ok(KeyCondition {
        hash,
        range: found_range,
    })
}

fn flatten_and<'c>(condition: &'c Cond, into: &mut Vec<&'c Cond>) -> Result<(), Refusal> {
    match condition {
        Cond::And(left, right) => {
            flatten_and(left, into)?;
            flatten_and(right, into)
        }
        Cond::Or(..) | Cond::Not(..) => {
            Err("Invalid operator used in KeyConditionExpression: OR".to_owned())
        }
        other => {
            into.push(other);
            Ok(())
        }
    }
}

fn top_name(path: &DocPath) -> Result<String, Refusal> {
    match path.as_slice() {
        [Step::Name(name)] => Ok(name.clone()),
        _ => Err("Key condition expressions can't contain nested attributes".to_owned()),
    }
}

/// The top-level attributes a condition reads.
pub(crate) fn mentioned(condition: &Cond, into: &mut BTreeMap<String, ()>) {
    let mut path = |path: &DocPath| {
        if let Some(Step::Name(name)) = path.first() {
            into.insert(name.clone(), ());
        }
    };
    let operand = |operand: &Operand, path: &mut dyn FnMut(&DocPath)| match operand {
        Operand::Path(found) | Operand::Size(found) => path(found),
        Operand::Value(_) => {}
    };
    match condition {
        Cond::Compare(left, _, right)
        | Cond::BeginsWith(left, right)
        | Cond::Contains(left, right) => {
            operand(left, &mut path);
            operand(right, &mut path);
        }
        Cond::Between(value, low, high) => {
            operand(value, &mut path);
            operand(low, &mut path);
            operand(high, &mut path);
        }
        Cond::In(value, list) => {
            operand(value, &mut path);
            for item in list {
                operand(item, &mut path);
            }
        }
        Cond::Exists(found) | Cond::NotExists(found) | Cond::Type(found, _) => path(found),
        Cond::And(left, right) | Cond::Or(left, right) => {
            mentioned(left, into);
            mentioned(right, into);
        }
        Cond::Not(inner) => mentioned(inner, into),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn body() -> Value {
        json!({
            "ExpressionAttributeNames": { "#s": "status", "#t": "total", "#m": "map" },
            "ExpressionAttributeValues": { ":a": { "S": "paid" }, ":n": { "N": "5" }, ":l": { "L": [] } },
        })
    }

    #[test]
    fn conditions_bind_not_then_and_then_or() {
        let body = body();
        let mut placeholders = Placeholders::new(&body);
        let parsed = condition(
            "#s = :a OR NOT #t > :n AND attribute_exists(#m.deep[2])",
            &mut placeholders,
        )
        .unwrap();

        match parsed {
            Cond::Or(left, right) => {
                assert!(matches!(*left, Cond::Compare(_, Cmp::Eq, _)));
                match *right {
                    Cond::And(left, right) => {
                        assert!(matches!(*left, Cond::Not(_)));
                        assert_eq!(
                            *right,
                            Cond::Exists(vec![
                                Step::Name("map".into()),
                                Step::Name("deep".into()),
                                Step::Index(2)
                            ])
                        );
                    }
                    other => panic!("{other:?}"),
                }
            }
            other => panic!("{other:?}"),
        }
        assert!(placeholders.check_unused().is_err());
    }

    #[test]
    fn reserved_words_and_unknown_placeholders_are_refused() {
        let body = body();
        let mut placeholders = Placeholders::new(&body);
        assert_eq!(
            condition("status = :a", &mut placeholders).unwrap_err(),
            "Attribute name is a reserved keyword; reserved keyword: status"
        );
        assert!(
            condition("#nope = :a", &mut placeholders)
                .unwrap_err()
                .contains("#nope")
        );
        assert!(
            condition("#s = :nope", &mut placeholders)
                .unwrap_err()
                .contains(":nope")
        );
        assert!(condition("#s == :a", &mut placeholders).is_err());
        assert!(condition("", &mut placeholders).is_err());
    }

    #[test]
    fn updates_are_read_with_their_functions() {
        let body = body();
        let mut placeholders = Placeholders::new(&body);
        let actions = update(
            "SET #t = if_not_exists(#t, :n) + :n, #m = list_append(if_not_exists(#m, :l), :l) REMOVE #s",
            &mut placeholders,
        )
        .unwrap();

        assert_eq!(actions.len(), 3);
        assert!(matches!(
            &actions[0],
            UpdateAction::Set(_, SetValue::Plus(..))
        ));
        assert!(matches!(
            &actions[1],
            UpdateAction::Set(_, SetValue::ListAppend(..))
        ));
        assert!(update("SET #t = :n SET #s = :a", &mut placeholders).is_err());
        assert!(
            update("SET #m = :n REMOVE #m.deep", &mut placeholders)
                .unwrap_err()
                .contains("overlap")
        );
    }

    #[test]
    fn key_conditions_take_the_shape_dynamodb_accepts() {
        let body = body();
        let mut placeholders = Placeholders::new(&body);
        let parsed = condition("#s = :a AND begins_with(#t, :a)", &mut placeholders).unwrap();
        let key = key_condition(&parsed, "status", Some("total")).unwrap();
        assert_eq!(key.hash.0, "status");
        assert!(matches!(
            key.range,
            Some((_, RangeCondition::BeginsWith(_)))
        ));

        let parsed = condition("#t = :n", &mut placeholders).unwrap();
        assert!(key_condition(&parsed, "status", Some("total")).is_err());
        let parsed = condition("#s = :a OR #s = :a", &mut placeholders).unwrap();
        assert!(key_condition(&parsed, "status", None).is_err());
    }
}
