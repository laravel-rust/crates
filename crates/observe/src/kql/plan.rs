//! A query checked against the fields of the list it searches, and matched against rows.

use std::borrow::Cow;

use serde_json::{Map, Value};

use super::schema::{Field, FieldType, Schema};
use super::values;
use super::{Context, KqlError, Literal, Name, Op, Piece, Query, Values};

/// A query that is known to make sense for a list.
#[derive(Debug, Clone)]
pub(crate) struct Plan {
    pub(crate) root: Node,
    pub(crate) schema: &'static Schema,
}

/// One part of a plan.
#[derive(Debug, Clone)]
pub(crate) enum Node {
    /// Any part holds. With no parts, nothing matches.
    Or(Vec<Node>),
    /// Every part holds. With no parts, everything matches.
    And(Vec<Node>),
    Not(Box<Node>),
    Test(Place, Test),
}

impl Node {
    const fn always() -> Self {
        Self::And(Vec::new())
    }

    fn any(mut parts: Vec<Self>) -> Self {
        if parts.len() == 1 {
            parts.remove(0)
        } else {
            Self::Or(parts)
        }
    }

    fn all(mut parts: Vec<Self>) -> Self {
        if parts.len() == 1 {
            parts.remove(0)
        } else {
            Self::And(parts)
        }
    }
}

/// Where a test looks.
#[derive(Debug, Clone)]
pub(crate) enum Place {
    /// One of the list's fields.
    Field(&'static Field),
    /// One of the row's own fields, by its key.
    Key(String),
    /// Every one of the row's own fields whose key matches.
    Keys(Pattern),
}

/// What a value must be like.
#[derive(Debug, Clone)]
pub(crate) enum Test {
    /// There is a value.
    Exists,
    /// The whole value matches.
    Whole(Pattern),
    /// The value contains a match.
    Contains(Pattern),
    /// A number, a duration, a moment, a status or a level between two bounds.
    Between(Range),
    Is(bool),
    /// A value of the row's own fields, which may be text, a number or true and false.
    Loose(Loose),
    /// The value is one of these, letter for letter: the instances a test of where a
    /// process runs was settled to.
    Among(Vec<String>),
}

/// Two bounds; either may be open.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Range {
    pub(crate) low: Option<Bound>,
    pub(crate) high: Option<Bound>,
}

/// One end of a range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Bound {
    pub(crate) value: f64,
    pub(crate) inclusive: bool,
}

impl Range {
    /// From `low` up to, but not with, `high`.
    const fn stretch(low: f64, high: f64) -> Self {
        Self {
            low: Some(Bound {
                value: low,
                inclusive: true,
            }),
            high: Some(Bound {
                value: high,
                inclusive: false,
            }),
        }
    }

    const fn above(value: f64, inclusive: bool) -> Self {
        Self {
            low: Some(Bound { value, inclusive }),
            high: None,
        }
    }

    const fn below(value: f64, inclusive: bool) -> Self {
        Self {
            low: None,
            high: Some(Bound { value, inclusive }),
        }
    }

    pub(crate) fn holds(&self, value: f64) -> bool {
        let above = self.low.is_none_or(|bound| {
            if bound.inclusive {
                value >= bound.value
            } else {
                value > bound.value
            }
        });
        let below = self.high.is_none_or(|bound| {
            if bound.inclusive {
                value <= bound.value
            } else {
                value < bound.value
            }
        });

        above && below
    }
}

/// A value as written, for a field whose type isn't known before a row is read.
#[derive(Debug, Clone)]
pub(crate) struct Loose {
    pub(crate) pattern: Pattern,
    /// The value as a number, when it reads as one.
    pub(crate) number: Option<Range>,
    /// The value as true or false, when it reads as one.
    pub(crate) boolean: Option<bool>,
}

/// Text to look for, in lower case, with wildcards that stand for any characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pattern {
    pub(crate) pieces: Vec<Piece>,
}

impl Pattern {
    fn new(pieces: impl IntoIterator<Item = Piece>) -> Self {
        let mut tidy: Vec<Piece> = Vec::new();

        for piece in pieces {
            match piece {
                // Two wildcards in a row say nothing more than one.
                Piece::Any if tidy.last() == Some(&Piece::Any) => {}
                Piece::Text(text) if text.is_empty() => {}
                Piece::Text(text) => match tidy.last_mut() {
                    Some(Piece::Text(last)) => last.push_str(&text.to_lowercase()),
                    _ => tidy.push(Piece::Text(text.to_lowercase())),
                },
                Piece::Any => tidy.push(Piece::Any),
            }
        }

        Self { pieces: tidy }
    }

    fn of(literal: &Literal) -> Self {
        Self::new(literal.pieces.iter().cloned())
    }

    pub(crate) fn text(text: &str) -> Self {
        Self::new([Piece::Text(text.to_owned())])
    }

    /// The text to find, when there is no wildcard in it.
    pub(crate) fn plain(&self) -> Option<&str> {
        match self.pieces.as_slice() {
            [] => Some(""),
            [Piece::Text(text)] => Some(text),
            _ => None,
        }
    }

    /// The stretches of text, in order.
    fn texts(&self) -> Vec<&str> {
        self.pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Text(text) => Some(text.as_str()),
                Piece::Any => None,
            })
            .collect()
    }

    /// Whether the whole of `text` matches.
    pub(crate) fn matches_whole(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        let open_start = self.pieces.first() == Some(&Piece::Any);
        let open_end = self.pieces.last() == Some(&Piece::Any);

        Self::found(&self.texts(), &text, !open_start, !open_end)
    }

    /// Whether some part of `text` matches.
    pub(crate) fn matches_inside(&self, text: &str) -> bool {
        Self::found(&self.texts(), &text.to_lowercase(), false, false)
    }

    /// Whether the stretches are found in `text` in order, the first at its start and the
    /// last at its end when those are held.
    fn found(texts: &[&str], text: &str, hold_start: bool, hold_end: bool) -> bool {
        let Some((last, before)) = texts.split_last() else {
            // Nothing but wildcards matches anything; nothing at all matches only nothing.
            return !(hold_start && hold_end) || text.is_empty();
        };
        let mut at = 0;

        for (index, part) in before.iter().enumerate() {
            if index == 0 && hold_start {
                if !text.starts_with(part) {
                    return false;
                }

                at = part.len();
            } else {
                match text[at..].find(part) {
                    Some(found) => at += found + part.len(),
                    None => return false,
                }
            }
        }

        let rest = &text[at..];

        match (hold_start && before.is_empty(), hold_end) {
            (true, true) => rest == *last,
            (true, false) => rest.starts_with(last),
            (false, true) => rest.ends_with(last),
            (false, false) => rest.contains(last),
        }
    }
}

/// A value of a row, as a test reads it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Datum<'a> {
    /// The row has no value here.
    Missing,
    Text(Cow<'a, str>),
    /// Several values: the test holds when it holds for one of them.
    Texts(Vec<Cow<'a, str>>),
    /// A number, a duration in microseconds, a moment in milliseconds, a status, a level.
    Number(f64),
    Bool(bool),
}

impl<'a> Datum<'a> {
    pub(crate) fn text(text: &'a str) -> Self {
        Self::Text(Cow::Borrowed(text))
    }

    pub(crate) fn optional(text: Option<&'a str>) -> Self {
        text.map_or(Self::Missing, Self::text)
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "counts and times stay far below 2^53"
    )]
    pub(crate) const fn count(number: u64) -> Self {
        Self::Number(number as f64)
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "counts and times stay far below 2^53"
    )]
    pub(crate) const fn integer(number: i64) -> Self {
        Self::Number(number as f64)
    }

    /// A value of a row's own fields.
    pub(crate) fn json(value: &'a Value) -> Self {
        match value {
            Value::Null => Self::Missing,
            Value::Bool(flag) => Self::Bool(*flag),
            Value::Number(number) => number.as_f64().map_or(Self::Missing, Self::Number),
            Value::String(text) => Self::text(text),
            Value::Array(items) => Self::Texts(
                items
                    .iter()
                    .map(|item| match item {
                        Value::String(text) => Cow::Borrowed(text.as_str()),
                        other => Cow::Owned(other.to_string()),
                    })
                    .collect(),
            ),
            Value::Object(_) => Self::Text(Cow::Owned(value.to_string())),
        }
    }
}

/// A row a plan can be matched against.
pub(crate) trait Record {
    /// The row's value for one of the list's fields, by the field's name.
    fn field(&self, name: &str) -> Datum<'_>;

    /// The row's own fields: a log line's fields, a span's attributes.
    fn own(&self) -> Option<&Map<String, Value>> {
        None
    }
}

/// A number as text, the way JSON writes it.
fn number_text(number: f64) -> String {
    serde_json::Number::from_f64(number).map_or_else(String::new, |number| {
        let text = number.to_string();
        // 349.0 is written 349, as whoever logged it most likely wrote it.
        text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
    })
}

impl Test {
    fn holds(&self, datum: &Datum<'_>) -> bool {
        match (self, datum) {
            (_, Datum::Missing) => false,
            (Self::Exists, Datum::Text(text)) => !text.is_empty(),
            (Self::Exists, Datum::Texts(texts)) => !texts.is_empty(),
            (Self::Exists, _) => true,
            (Self::Whole(pattern), Datum::Text(text)) => pattern.matches_whole(text),
            (Self::Whole(pattern), Datum::Texts(texts)) => {
                texts.iter().any(|text| pattern.matches_whole(text))
            }
            (Self::Whole(pattern), Datum::Number(number)) => {
                pattern.matches_whole(&number_text(*number))
            }
            (Self::Contains(pattern), Datum::Text(text)) => pattern.matches_inside(text),
            (Self::Contains(pattern), Datum::Texts(texts)) => {
                texts.iter().any(|text| pattern.matches_inside(text))
            }
            (Self::Contains(pattern), Datum::Number(number)) => {
                pattern.matches_inside(&number_text(*number))
            }
            (Self::Between(range), Datum::Number(number)) => range.holds(*number),
            // A number someone logged as text is still a number.
            (Self::Between(range), Datum::Text(text)) => {
                values::number(text).is_some_and(|number| range.holds(number))
            }
            (Self::Is(wanted), Datum::Bool(flag)) => wanted == flag,
            (Self::Among(names), Datum::Text(text)) => names.iter().any(|name| name == text),
            (Self::Loose(loose), Datum::Text(text)) => loose.pattern.matches_whole(text),
            (Self::Loose(loose), Datum::Texts(texts)) => {
                texts.iter().any(|text| loose.pattern.matches_whole(text))
            }
            (Self::Loose(loose), Datum::Number(number)) => match loose.number {
                Some(range) => range.holds(*number),
                None => loose.pattern.matches_whole(&number_text(*number)),
            },
            (Self::Loose(loose), Datum::Bool(flag)) => match loose.boolean {
                Some(wanted) => wanted == *flag,
                None => loose
                    .pattern
                    .matches_whole(if *flag { "true" } else { "false" }),
            },
            _ => false,
        }
    }
}

/// One of a row's own fields by its key: the key as written, whatever its case, or a path
/// through nested objects with a dot between the steps.
fn own_value<'a>(own: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    if let Some(value) = own.get(key) {
        return Some(value);
    }

    if let Some((_, value)) = own.iter().find(|(name, _)| name.eq_ignore_ascii_case(key)) {
        return Some(value);
    }

    // `context.tenant` when `context` holds an object.
    key.char_indices()
        .filter(|(_, character)| *character == '.')
        .find_map(|(index, _)| {
            let inner = own_value(own, &key[..index])?.as_object()?;
            own_value(inner, &key[index + 1..])
        })
}

impl Node {
    fn holds(&self, record: &dyn Record) -> bool {
        match self {
            Self::Or(parts) => parts.iter().any(|part| part.holds(record)),
            Self::And(parts) => parts.iter().all(|part| part.holds(record)),
            Self::Not(inner) => !inner.holds(record),
            Self::Test(Place::Field(field), test) => test.holds(&record.field(field.name)),
            Self::Test(Place::Key(key), test) => record
                .own()
                .and_then(|own| own_value(own, key))
                .is_some_and(|value| test.holds(&Datum::json(value))),
            Self::Test(Place::Keys(keys), test) => record.own().is_some_and(|own| {
                own.iter()
                    .any(|(key, value)| keys.matches_whole(key) && test.holds(&Datum::json(value)))
            }),
        }
    }

    /// Whether any test is about where a row's process runs.
    fn placed(&self) -> bool {
        match self {
            Self::Or(parts) | Self::And(parts) => parts.iter().any(Self::placed),
            Self::Not(inner) => inner.placed(),
            Self::Test(Place::Field(field), _) => field.placed,
            Self::Test(..) => false,
        }
    }

    /// Turn every test of where a row's process runs into a test of the row's instance:
    /// one of the instances the test holds for.
    fn settled(self, instance: &'static Field, instances: &[(String, &dyn Record)]) -> Self {
        match self {
            Self::Or(parts) => Self::Or(
                parts
                    .into_iter()
                    .map(|part| part.settled(instance, instances))
                    .collect(),
            ),
            Self::And(parts) => Self::And(
                parts
                    .into_iter()
                    .map(|part| part.settled(instance, instances))
                    .collect(),
            ),
            Self::Not(inner) => Self::Not(Box::new(inner.settled(instance, instances))),
            Self::Test(Place::Field(field), test) if field.placed => {
                let mut names: Vec<String> = instances
                    .iter()
                    .filter(|(_, record)| test.holds(&record.field(field.name)))
                    .map(|(name, _)| name.clone())
                    .collect();

                names.sort();
                names.dedup();

                if names.is_empty() {
                    // No instance fits: no row does.
                    Self::Or(Vec::new())
                } else {
                    Self::Test(Place::Field(instance), Test::Among(names))
                }
            }
            other @ Self::Test(..) => other,
        }
    }

    fn mentions(&self, name: &str) -> bool {
        match self {
            Self::Or(parts) | Self::And(parts) => parts.iter().any(|part| part.mentions(name)),
            Self::Not(inner) => inner.mentions(name),
            Self::Test(Place::Field(field), _) => field.name == name,
            Self::Test(..) => false,
        }
    }

    fn pins(&self, name: &str) -> bool {
        match self {
            // The other parts can only narrow down what the one that pins it finds.
            Self::And(parts) => parts.iter().any(|part| part.pins(name)),
            Self::Or(parts) => !parts.is_empty() && parts.iter().all(|part| part.pins(name)),
            Self::Test(Place::Field(field), Test::Whole(pattern)) => {
                field.name == name && pattern.plain().is_some_and(|text| !text.is_empty())
            }
            Self::Not(_) | Self::Test(..) => false,
        }
    }
}

impl Plan {
    /// Check a query against a list's fields.
    pub(crate) fn new(
        query: &Query,
        schema: &'static Schema,
        context: Context,
    ) -> Result<Self, KqlError> {
        let builder = Builder { schema, context };

        Ok(Self {
            root: builder.query(query)?,
            schema,
        })
    }

    /// Look for one phrase in the list's usual fields, as the dashboard's filters did before
    /// they took queries.
    pub(crate) fn phrase(text: &str, schema: &'static Schema) -> Self {
        let pattern = Pattern::text(text);

        Self {
            root: Node::Or(
                bare_fields(schema)
                    .map(|field| Node::Test(Place::Field(field), Test::Contains(pattern.clone())))
                    .collect(),
            ),
            schema,
        }
    }

    /// Whether the query asks where a row's process runs: its pod, its namespace. Rows
    /// don't say; [`settled`](Self::settled) has to look the instances up first.
    pub(crate) fn placed(&self) -> bool {
        self.root.placed()
    }

    /// The same query with every test of where a process runs settled to the instances it
    /// holds for. Each instance comes with the name rows know it by.
    pub(crate) fn settled(self, instances: &[(String, &dyn Record)]) -> Self {
        let Some(instance) = self
            .schema
            .fields
            .iter()
            .find(|field| field.name == "instance")
        else {
            return self;
        };

        Self {
            root: self.root.settled(instance, instances),
            schema: self.schema,
        }
    }

    /// Whether a row matches.
    pub(crate) fn matches(&self, record: &dyn Record) -> bool {
        self.root.holds(record)
    }

    /// Whether the query names one of the list's fields.
    pub(crate) fn mentions(&self, field: &str) -> bool {
        self.root.mentions(field)
    }

    /// Whether every row the query can find has one of a few values, written out in full,
    /// in this field: `trace: 4bf9...` does, alone or with more tests beside it, and so
    /// does `trace: (4bf9... or 51ac...)`. A wildcard, a `not`, or an `or` whose other
    /// side leaves the field open does not.
    pub(crate) fn pins(&self, field: &str) -> bool {
        self.root.pins(field)
    }
}

fn bare_fields(schema: &'static Schema) -> impl Iterator<Item = &'static Field> {
    schema.fields.iter().filter(|field| field.bare)
}

struct Builder {
    schema: &'static Schema,
    context: Context,
}

/// How to write a value for each type of field, for the sentence that says a value is wrong.
const fn how_to_write(kind: FieldType) -> &'static str {
    match kind {
        FieldType::Text | FieldType::Keyword => "holds text",
        FieldType::Number => "is a number, like 100",
        FieldType::Status => "is an HTTP status: a number like 500, or a class like 5xx",
        FieldType::Duration => {
            "is a duration: write it like 200ms or 1.5s (a number alone is milliseconds)"
        }
        FieldType::Time => {
            "is a date and time: write it like 2026-12-15, \"2026-12-15 10:30\", 10:30 or now-15m"
        }
        FieldType::Bool => "is true or false",
        FieldType::Level => "is one of error, warn, info, debug and trace",
    }
}

impl Builder {
    fn query(&self, query: &Query) -> Result<Node, KqlError> {
        Ok(match query {
            Query::Or(parts) => Node::Or(
                parts
                    .iter()
                    .map(|part| self.query(part))
                    .collect::<Result<_, _>>()?,
            ),
            Query::And(parts) => Node::And(
                parts
                    .iter()
                    .map(|part| self.query(part))
                    .collect::<Result<_, _>>()?,
            ),
            Query::Not(inner, _) => Node::Not(Box::new(self.query(inner)?)),
            Query::Match {
                field: None,
                values,
            } => self.values(values, &|literal| Ok(self.bare(literal)))?,
            Query::Match {
                field: Some(name),
                values,
            } => {
                let places = self.places(name)?;
                self.values(values, &|literal| {
                    self.in_places(&places, |place| self.matched(place, literal))
                })?
            }
            Query::Range { field, op, value } => {
                let places = self.places(field)?;
                self.in_places(&places, |place| self.compared(field, place, *op, value))?
            }
        })
    }

    fn values(
        &self,
        values: &Values,
        leaf: &dyn Fn(&Literal) -> Result<Node, KqlError>,
    ) -> Result<Node, KqlError> {
        Ok(match values {
            Values::One(literal) => leaf(literal)?,
            Values::Or(parts) => Node::Or(
                parts
                    .iter()
                    .map(|part| self.values(part, leaf))
                    .collect::<Result<_, _>>()?,
            ),
            Values::And(parts) => Node::And(
                parts
                    .iter()
                    .map(|part| self.values(part, leaf))
                    .collect::<Result<_, _>>()?,
            ),
            Values::Not(inner) => Node::Not(Box::new(self.values(inner, leaf)?)),
        })
    }

    /// One test in each place a name stands for. A name with a wildcard may stand for fields
    /// of different types: the ones the value doesn't suit are left out, as long as it suits
    /// one.
    fn in_places(
        &self,
        places: &[Place],
        test: impl Fn(&Place) -> Result<Node, KqlError>,
    ) -> Result<Node, KqlError> {
        if let [place] = places {
            return test(place);
        }

        let mut nodes = Vec::new();
        let mut first_error = None;

        for place in places {
            match test(place) {
                Ok(node) => nodes.push(node),
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }

        match (nodes.is_empty(), first_error) {
            (true, Some(error)) => Err(error),
            _ => Ok(Node::any(nodes)),
        }
    }

    /// A value without a field: every word of it must be somewhere in the list's usual
    /// fields. In quotes, the phrase must be in one of them.
    fn bare(&self, literal: &Literal) -> Node {
        if literal.is_any() {
            return Node::always();
        }

        let anywhere = |pattern: &Pattern| {
            Node::Or(
                bare_fields(self.schema)
                    .map(|field| Node::Test(Place::Field(field), Test::Contains(pattern.clone())))
                    .collect(),
            )
        };

        if literal.quoted {
            return anywhere(&Pattern::of(literal));
        }

        Node::all(words(literal).iter().map(anywhere).collect())
    }

    /// The places a name stands for.
    fn places(&self, name: &Name) -> Result<Vec<Place>, KqlError> {
        let dynamic = self.schema.dynamic.as_ref();

        if name.wildcard {
            let pattern = glob(&name.text);
            let mut places: Vec<Place> = self
                .schema
                .fields
                .iter()
                .filter(|field| {
                    pattern.matches_whole(field.name)
                        || field
                            .aliases
                            .iter()
                            .any(|alias| pattern.matches_whole(alias))
                })
                .map(Place::Field)
                .collect();

            if let Some(dynamic) = dynamic {
                let lower = name.text.to_lowercase();

                if let Some(keys) = lower.strip_prefix(dynamic.prefix) {
                    places.push(Place::Keys(glob(keys)));
                } else if places.is_empty() {
                    places.push(Place::Keys(pattern));
                }
            }

            if places.is_empty() {
                return Err(KqlError::new(
                    format!(
                        "No field matches `{}`. {}",
                        name.text,
                        self.fields_sentence()
                    ),
                    name.at,
                ));
            }

            return Ok(places);
        }

        if let Some(field) = self.schema.field(&name.text) {
            return Ok(vec![Place::Field(field)]);
        }

        if let Some(dynamic) = dynamic {
            let has_prefix = name
                .text
                .get(..dynamic.prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(dynamic.prefix));

            if has_prefix && name.text.len() > dynamic.prefix.len() {
                return Ok(vec![Place::Key(
                    name.text[dynamic.prefix.len()..].to_owned(),
                )]);
            }

            if dynamic.dotted && name.text.contains('.') {
                return Ok(vec![Place::Key(name.text.clone())]);
            }
        }

        Err(KqlError::new(
            match self.nearest(&name.text) {
                Some(near) => format!(
                    "There is no field `{}` to search {}s by. Did you mean `{near}`?",
                    name.text, self.schema.item
                ),
                None => format!(
                    "There is no field `{}` to search {}s by. {}",
                    name.text,
                    self.schema.item,
                    self.fields_sentence()
                ),
            },
            name.at,
        ))
    }

    fn fields_sentence(&self) -> String {
        let names: Vec<&str> = self.schema.fields.iter().map(|field| field.name).collect();
        let own = self
            .schema
            .dynamic
            .as_ref()
            .map_or_else(String::new, |dynamic| {
                format!(", and `{}*`", dynamic.prefix)
            });

        format!("The fields are: {}{own}.", names.join(", "))
    }

    /// The field whose name is closest to what was written, when one is close.
    fn nearest(&self, written: &str) -> Option<&'static str> {
        let written = written.to_lowercase();
        let mut best: Option<(usize, &'static str)> = None;

        for field in self.schema.fields {
            for candidate in std::iter::once(&field.name).chain(field.aliases) {
                let distance = distance(&written, candidate);
                let close = distance <= 2.min(candidate.len() / 2)
                    || (written.len() >= 3 && candidate.starts_with(&written));

                if close && best.is_none_or(|(least, _)| distance < least) {
                    best = Some((distance, field.name));
                }
            }
        }

        best.map(|(_, name)| name)
    }

    /// `field: value` for one place.
    fn matched(&self, place: &Place, literal: &Literal) -> Result<Node, KqlError> {
        if literal.is_any() {
            return Ok(Node::Test(place.clone(), Test::Exists));
        }

        let field = match place {
            Place::Field(field) => *field,
            Place::Key(_) | Place::Keys(_) => {
                let text = literal.text();
                let plain = !literal.quoted && !literal.has_wildcard();

                return Ok(Node::Test(
                    place.clone(),
                    Test::Loose(Loose {
                        pattern: Pattern::of(literal),
                        number: plain
                            .then(|| written_number(&text))
                            .flatten()
                            .map(|(number, step)| Range::stretch(number, number + step)),
                        // Only the words: `fields.attempt: 1` looks for the number.
                        boolean: plain
                            .then(|| match text.to_ascii_lowercase().as_str() {
                                "true" => Some(true),
                                "false" => Some(false),
                                _ => None,
                            })
                            .flatten(),
                    }),
                ));
            }
        };
        let text = literal.text();
        let wrong = || {
            KqlError::new(
                format!(
                    "`{}` {}. `{}` isn't one.",
                    field.name,
                    how_to_write(field.kind),
                    text
                ),
                literal.at,
            )
        };
        let no_wildcard = || {
            if literal.has_wildcard() && !literal.quoted {
                Err(KqlError::new(
                    format!(
                        "`{}` {}, so `*` can't stand for part of it. Compare it instead, like `{} >= …`, or write `{}: *` for any value.",
                        field.name,
                        how_to_write(field.kind),
                        field.name,
                        field.name
                    ),
                    literal.at,
                ))
            } else {
                Ok(())
            }
        };
        let test = |test: Test| Node::Test(Place::Field(field), test);

        Ok(match field.kind {
            FieldType::Text => {
                if literal.quoted {
                    test(Test::Contains(Pattern::of(literal)))
                } else {
                    Node::all(
                        words(literal)
                            .into_iter()
                            .map(|word| test(Test::Contains(word)))
                            .collect(),
                    )
                }
            }
            FieldType::Keyword => test(Test::Whole(Pattern::of(literal))),
            FieldType::Number => {
                no_wildcard()?;
                let (number, step) = written_number(&text).ok_or_else(wrong)?;
                test(Test::Between(Range::stretch(number, number + step)))
            }
            FieldType::Status => {
                let (low, high) = status_range(literal).ok_or_else(|| {
                    if literal.has_wildcard() {
                        KqlError::new(
                            format!(
                                "`{}` is an HTTP status. Write a number like 500, a class like 5xx, or the first digits and `*`, like 50*.",
                                field.name
                            ),
                            literal.at,
                        )
                    } else {
                        wrong()
                    }
                })?;
                test(Test::Between(Range::stretch(low, high)))
            }
            FieldType::Duration => {
                no_wildcard()?;
                let (duration, step) = values::duration(&text).ok_or_else(wrong)?;
                test(Test::Between(Range::stretch(duration, duration + step)))
            }
            FieldType::Time => {
                no_wildcard()?;
                let (from, to) = self.moment(&text).ok_or_else(wrong)?;
                test(Test::Between(Range::stretch(from, to)))
            }
            FieldType::Bool => {
                no_wildcard()?;
                test(Test::Is(values::boolean(&text).ok_or_else(wrong)?))
            }
            FieldType::Level => {
                no_wildcard()?;
                let level = level_number(&text).ok_or_else(wrong)?;
                test(Test::Between(Range::stretch(level, level + 1.0)))
            }
        })
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "moments stay far below 2^53 milliseconds"
    )]
    fn moment(&self, text: &str) -> Option<(f64, f64)> {
        values::moment(text, self.context).map(|(from, to)| (from as f64, to as f64))
    }

    /// `field < value` and the other comparisons, for one place.
    fn compared(
        &self,
        name: &Name,
        place: &Place,
        op: Op,
        literal: &Literal,
    ) -> Result<Node, KqlError> {
        let text = literal.text();

        if literal.has_wildcard() && !literal.quoted {
            return Err(KqlError::new(
                format!(
                    "A comparison needs one value, and `*` stands for many. Write a value after `{}`.",
                    op.symbol()
                ),
                literal.at,
            ));
        }

        let points = |value: f64| match op {
            Op::Lt => Range::below(value, false),
            Op::Le => Range::below(value, true),
            Op::Gt => Range::above(value, false),
            Op::Ge => Range::above(value, true),
        };
        let field = match place {
            Place::Field(field) => *field,
            Place::Key(_) | Place::Keys(_) => {
                let number = values::number(&text).ok_or_else(|| {
                    KqlError::new(
                        format!(
                            "`{}` can be compared with a number, like `{} {} 100`. `{text}` isn't one.",
                            name.text,
                            name.text,
                            op.symbol()
                        ),
                        literal.at,
                    )
                })?;

                return Ok(Node::Test(place.clone(), Test::Between(points(number))));
            }
        };
        let wrong = || {
            KqlError::new(
                format!(
                    "`{}` {}. `{}` isn't one.",
                    field.name,
                    how_to_write(field.kind),
                    text
                ),
                literal.at,
            )
        };
        let range = match field.kind {
            FieldType::Text | FieldType::Keyword | FieldType::Bool => {
                return Err(KqlError::new(
                    format!(
                        "`{0}` {1}, so it can't be compared with `{2}`. Write `{0}: {3}` instead.",
                        field.name,
                        how_to_write(field.kind),
                        op.symbol(),
                        if field.kind == FieldType::Bool {
                            "true"
                        } else {
                            "value"
                        }
                    ),
                    name.at.join(literal.at),
                ));
            }
            FieldType::Number | FieldType::Status => {
                points(values::number(&text).ok_or_else(wrong)?)
            }
            FieldType::Duration => points(values::duration(&text).ok_or_else(wrong)?.0),
            // A date names a whole day, a time to the minute a whole minute: after it means
            // after its end, and from it on means from its start.
            FieldType::Time => {
                let (from, to) = self.moment(&text).ok_or_else(wrong)?;

                match op {
                    Op::Lt => Range::below(from, false),
                    Op::Le => Range::below(to, false),
                    Op::Gt => Range::above(to, true),
                    Op::Ge => Range::above(from, true),
                }
            }
            // Levels are kept as numbers that grow as lines matter less: error is 1.
            // "At least a warning" is a number no greater than a warning's.
            FieldType::Level => {
                let level = level_number(&text).ok_or_else(wrong)?;

                match op {
                    Op::Lt => Range::above(level, false),
                    Op::Le => Range::above(level, true),
                    Op::Gt => Range::below(level, false),
                    Op::Ge => Range::below(level, true),
                }
            }
        };

        Ok(Node::Test(Place::Field(field), Test::Between(range)))
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a level is a number from 1 to 5"
)]
fn level_number(text: &str) -> Option<f64> {
    values::level(text).map(|level| level as f64)
}

/// A number, and how much one step of its last written digit is: 1 for `12`, 0.1 for `1.5`.
fn written_number(text: &str) -> Option<(f64, f64)> {
    let number = values::number(text)?;
    let decimals = text
        .trim()
        .split_once('.')
        .map_or(0, |(_, fraction)| fraction.len());

    Some((
        number,
        10_f64.powi(-i32::try_from(decimals.min(12)).unwrap_or(0)),
    ))
}

/// The statuses a value stands for: one status, a class like `5xx`, or first digits and `*`.
fn status_range(literal: &Literal) -> Option<(f64, f64)> {
    let text = literal.text();

    if !literal.has_wildcard() || literal.quoted {
        if let Some(class) = values::status_class(&text) {
            return Some(class);
        }

        let number = values::number(&text)?;
        return Some((number, number + 1.0));
    }

    // `5*`, `50*`: the statuses that start with these digits.
    let digits = text.strip_suffix('*')?;

    if digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    let first: f64 = digits.parse().ok()?;
    let scale = 10_f64.powi(3 - i32::try_from(digits.len()).unwrap_or(3));

    Some((first * scale, (first + 1.0) * scale))
}

/// The words of an unquoted value. A wildcard belongs to the word it touches.
fn words(literal: &Literal) -> Vec<Pattern> {
    let mut words = Vec::new();
    let mut word: Vec<Piece> = Vec::new();

    for piece in &literal.pieces {
        match piece {
            Piece::Any => word.push(Piece::Any),
            Piece::Text(text) => {
                let mut rest = text.as_str();

                while let Some(space) = rest.find(char::is_whitespace) {
                    if space > 0 {
                        word.push(Piece::Text(rest[..space].to_owned()));
                    }

                    if !word.is_empty() {
                        words.push(Pattern::new(std::mem::take(&mut word)));
                    }

                    rest = rest[space..].trim_start();
                }

                if !rest.is_empty() {
                    word.push(Piece::Text(rest.to_owned()));
                }
            }
        }
    }

    if !word.is_empty() {
        words.push(Pattern::new(word));
    }

    words
}

/// How many single-character changes turn one word into the other.
fn distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut row: Vec<usize> = (0..=right.len()).collect();

    for (i, from) in left.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;

        for (j, to) in right.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if from == to {
                diagonal
            } else {
                1 + diagonal.min(above).min(row[j])
            };
            diagonal = above;
        }
    }

    row[right.len()]
}

/// A name with `*` in it as a pattern.
fn glob(text: &str) -> Pattern {
    let mut pieces = Vec::new();

    for (index, part) in text.split('*').enumerate() {
        if index > 0 {
            pieces.push(Piece::Any);
        }

        pieces.push(Piece::Text(part.to_owned()));
    }

    Pattern::new(pieces)
}
