//! What loading a deep relation for a list of parents returns.

use std::collections::HashMap;
use std::fmt;
use std::ops::Deref;

use laravel::model::{Model, ModelList};
use serde::{Serialize, Serializer};

/// Returns the key of `parent`.
pub(crate) fn key_of<P: Model>(parent: &P) -> P::Key {
    std::slice::from_ref(parent)
        .keys()
        .pop()
        .expect("one model has one key")
}

/// The related models of a list of parents, by parent, as
/// [`HasManyDeep::load`](crate::DeepRelation::load) returns them.
///
/// The models of each parent are in the order the query returned them. Parents with the same key
/// share their models.
pub struct Loaded<P: Model, T> {
    name: &'static str,
    related: HashMap<P::Key, Vec<T>>,
}

impl<P: Model, T> Loaded<P, T> {
    pub(crate) fn new(name: &'static str, rows: Vec<(P::Key, T)>, limit: Option<usize>) -> Self {
        let mut related: HashMap<P::Key, Vec<T>> = HashMap::new();
        for (key, item) in rows {
            let items = related.entry(key).or_default();
            if limit.is_none_or(|limit| items.len() < limit) {
                items.push(item);
            }
        }
        Self { name, related }
    }

    /// The relation's name, which [`nest`](Self::nest) puts the models under.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The related models of `parent`, which are none when it has none.
    #[must_use]
    pub fn get(&self, parent: &P) -> &[T] {
        self.get_key(&key_of(parent))
    }

    /// The related models of the parent with `key`.
    #[must_use]
    pub fn get_key(&self, key: &P::Key) -> &[T] {
        self.related.get(key).map_or(&[], Vec::as_slice)
    }

    /// Takes the related models of `parent` out.
    pub fn remove(&mut self, parent: &P) -> Vec<T> {
        self.related.remove(&key_of(parent)).unwrap_or_default()
    }

    /// The number of parents that have related models.
    #[must_use]
    pub fn len(&self) -> usize {
        self.related.len()
    }

    /// Whether no parent has related models.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.related.is_empty()
    }

    /// The parents' keys with their related models, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = (&P::Key, &[T])> {
        self.related
            .iter()
            .map(|(key, items)| (key, items.as_slice()))
    }

    /// The related models by parent key.
    #[must_use]
    pub fn into_map(self) -> HashMap<P::Key, Vec<T>> {
        self.related
    }

    /// Puts each parent together with its related models, in the parents' order, for a response.
    ///
    /// A [`Nested`] serializes as the parent's fields with the related models under the
    /// relation's name.
    #[must_use]
    pub fn nest(mut self, parents: Vec<P>) -> Vec<Nested<P, Vec<T>>>
    where
        T: Clone,
    {
        let keys = parents.keys();
        let mut remaining: HashMap<&P::Key, usize> = HashMap::new();
        for key in &keys {
            *remaining.entry(key).or_default() += 1;
        }
        let mut items = Vec::with_capacity(parents.len());
        for (parent, key) in parents.into_iter().zip(&keys) {
            let left = remaining.get_mut(key).expect("every key is counted");
            *left -= 1;
            let related = if *left == 0 {
                self.related.remove(key).unwrap_or_default()
            } else {
                self.related.get(key).cloned().unwrap_or_default()
            };
            items.push(Nested::new(parent, self.name, related));
        }
        items
    }
}

impl<P: Model, T: fmt::Debug> fmt::Debug for Loaded<P, T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Loaded")
            .field("name", &self.name)
            .field("related", &self.related)
            .finish()
    }
}

/// The one related model of each parent in a list, as loading a
/// [`HasOneDeep`](crate::HasOneDeep) or a [`BelongsToThrough`](crate::BelongsToThrough) returns
/// it.
///
/// A parent's model is the first row the query returned for it.
pub struct LoadedOne<P: Model, T> {
    name: &'static str,
    related: HashMap<P::Key, T>,
}

impl<P: Model, T> LoadedOne<P, T> {
    pub(crate) fn new(name: &'static str, rows: Vec<(P::Key, T)>) -> Self {
        let mut related = HashMap::new();
        for (key, item) in rows {
            related.entry(key).or_insert(item);
        }
        Self { name, related }
    }

    /// The relation's name, which [`nest`](Self::nest) puts the model under.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The related model of `parent`, or `None` when it has none.
    #[must_use]
    pub fn get(&self, parent: &P) -> Option<&T> {
        self.get_key(&key_of(parent))
    }

    /// The related model of the parent with `key`.
    #[must_use]
    pub fn get_key(&self, key: &P::Key) -> Option<&T> {
        self.related.get(key)
    }

    /// Takes the related model of `parent` out.
    pub fn remove(&mut self, parent: &P) -> Option<T> {
        self.related.remove(&key_of(parent))
    }

    /// The number of parents that have a related model.
    #[must_use]
    pub fn len(&self) -> usize {
        self.related.len()
    }

    /// Whether no parent has a related model.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.related.is_empty()
    }

    /// The parents' keys with their related model, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = (&P::Key, &T)> {
        self.related.iter()
    }

    /// The related models by parent key.
    #[must_use]
    pub fn into_map(self) -> HashMap<P::Key, T> {
        self.related
    }

    /// Puts each parent together with its related model, in the parents' order, for a response.
    ///
    /// A [`Nested`] serializes as the parent's fields with the related model, or `null`, under
    /// the relation's name.
    #[must_use]
    pub fn nest(mut self, parents: Vec<P>) -> Vec<Nested<P, Option<T>>>
    where
        T: Clone,
    {
        let keys = parents.keys();
        let mut remaining: HashMap<&P::Key, usize> = HashMap::new();
        for key in &keys {
            *remaining.entry(key).or_default() += 1;
        }
        let mut items = Vec::with_capacity(parents.len());
        for (parent, key) in parents.into_iter().zip(&keys) {
            let left = remaining.get_mut(key).expect("every key is counted");
            *left -= 1;
            let related = if *left == 0 {
                self.related.remove(key)
            } else {
                self.related.get(key).cloned()
            };
            items.push(Nested::new(parent, self.name, related));
        }
        items
    }
}

impl<P: Model, T: fmt::Debug> fmt::Debug for LoadedOne<P, T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LoadedOne")
            .field("name", &self.name)
            .field("related", &self.related)
            .finish()
    }
}

/// The number of related rows of each parent in a list, as
/// [`count_for`](crate::DeepRelation::count_for) returns them.
pub struct Counts<P: Model> {
    counts: HashMap<P::Key, u64>,
}

impl<P: Model> Counts<P> {
    pub(crate) const fn new(counts: HashMap<P::Key, u64>) -> Self {
        Self { counts }
    }

    /// The number of related rows of `parent`.
    #[must_use]
    pub fn get(&self, parent: &P) -> u64 {
        self.get_key(&key_of(parent))
    }

    /// The number of related rows of the parent with `key`.
    #[must_use]
    pub fn get_key(&self, key: &P::Key) -> u64 {
        self.counts.get(key).copied().unwrap_or(0)
    }

    /// The counts by parent key. A parent without related rows isn't in the map.
    #[must_use]
    pub fn into_map(self) -> HashMap<P::Key, u64> {
        self.counts
    }
}

impl<P: Model> fmt::Debug for Counts<P> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("Counts").field(&self.counts).finish()
    }
}

/// A parent with what a deep relation loaded for it, ready for a response.
///
/// It derefs to the parent. It serializes as the parent's fields with the related models under
/// the relation's name, as a model with a loaded `#[has_many]` field does:
///
/// ```json
/// { "id": 1, "name": "Norway", "comments": [{ "id": 7, "body": "First!" }] }
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct Nested<P, R> {
    /// The parent.
    pub model: P,
    /// What the relation loaded for the parent.
    pub related: R,
    name: &'static str,
}

impl<P, R> Nested<P, R> {
    /// Puts `related` with `model`, to serialize under `name`.
    #[must_use]
    pub const fn new(model: P, name: &'static str, related: R) -> Self {
        Self {
            model,
            related,
            name,
        }
    }

    /// The name the related models serialize under.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }
}

impl<P, R> Deref for Nested<P, R> {
    type Target = P;

    fn deref(&self) -> &P {
        &self.model
    }
}

impl<P: fmt::Debug, R: fmt::Debug> fmt::Debug for Nested<P, R> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Nested")
            .field("model", &self.model)
            .field(self.name, &self.related)
            .finish()
    }
}

impl<P: Serialize, R: Serialize> Serialize for Nested<P, R> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        /// The related models as a map with one entry, so that serde flattens them beside the
        /// parent's fields.
        struct Entry<'a, R> {
            name: &'static str,
            related: &'a R,
        }

        impl<R: Serialize> Serialize for Entry<'_, R> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                use serde::ser::SerializeMap;

                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry(self.name, self.related)?;
                map.end()
            }
        }

        #[derive(Serialize)]
        struct Flat<'a, P, R> {
            #[serde(flatten)]
            model: &'a P,
            #[serde(flatten)]
            related: Entry<'a, R>,
        }

        Flat {
            model: &self.model,
            related: Entry {
                name: self.name,
                related: &self.related,
            },
        }
        .serialize(serializer)
    }
}
