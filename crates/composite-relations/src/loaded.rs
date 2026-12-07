//! What loading a composite relation for a list of parents returns.

use std::collections::HashMap;
use std::fmt;
use std::ops::Deref;

use laravel::model::Model;
use serde::{Serialize, Serializer};

use crate::key::CompositeKey;
use crate::pair::ParentKeys;

/// The related models of a list of parents, by the parents' keys, as
/// [`CompositeHasMany::load`](crate::CompositeRelation::load) returns them.
///
/// The models of each key are in the order the query returned them. Parents with the same key
/// share their models, as two users of one team and category share that pair's tasks.
pub struct Loaded<P: Model, T> {
    name: &'static str,
    related: HashMap<CompositeKey, Vec<T>>,
    keys: ParentKeys<P>,
}

impl<P: Model, T> Loaded<P, T> {
    pub(crate) fn new(
        name: &'static str,
        rows: Vec<(CompositeKey, T)>,
        limit: Option<usize>,
        keys: ParentKeys<P>,
    ) -> Self {
        let mut related: HashMap<CompositeKey, Vec<T>> = HashMap::new();
        for (key, item) in rows {
            let items = related.entry(key).or_default();
            if limit.is_none_or(|limit| items.len() < limit) {
                items.push(item);
            }
        }
        Self {
            name,
            related,
            keys,
        }
    }

    /// The relation's name, which [`nest`](Self::nest) puts the models under.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The related models of `parent`, which are none when it has none.
    #[must_use]
    pub fn get(&self, parent: &P) -> &[T] {
        self.keys.key(parent).map_or(&[], |key| self.get_key(&key))
    }

    /// The related models of the parents with `key`.
    #[must_use]
    pub fn get_key(&self, key: &CompositeKey) -> &[T] {
        self.related.get(key).map_or(&[], Vec::as_slice)
    }

    /// Takes the related models of `parent` out, which also takes them from the other parents
    /// with its key.
    pub fn remove(&mut self, parent: &P) -> Vec<T> {
        self.keys
            .key(parent)
            .and_then(|key| self.related.remove(&key))
            .unwrap_or_default()
    }

    /// The number of keys that have related models.
    #[must_use]
    pub fn len(&self) -> usize {
        self.related.len()
    }

    /// Whether no key has related models.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.related.is_empty()
    }

    /// The keys with their related models, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = (&CompositeKey, &[T])> {
        self.related
            .iter()
            .map(|(key, items)| (key, items.as_slice()))
    }

    /// The related models by key.
    #[must_use]
    pub fn into_map(self) -> HashMap<CompositeKey, Vec<T>> {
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
        let keys: Vec<Option<CompositeKey>> =
            parents.iter().map(|parent| self.keys.key(parent)).collect();
        let mut remaining: HashMap<&CompositeKey, usize> = HashMap::new();
        for key in keys.iter().flatten() {
            *remaining.entry(key).or_default() += 1;
        }
        let mut items = Vec::with_capacity(parents.len());
        for (parent, key) in parents.into_iter().zip(&keys) {
            let related = match key {
                Some(key) => {
                    let left = remaining.get_mut(key).expect("every key is counted");
                    *left -= 1;
                    if *left == 0 {
                        self.related.remove(key).unwrap_or_default()
                    } else {
                        self.related.get(key).cloned().unwrap_or_default()
                    }
                }
                None => Vec::new(),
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

/// The one related model of each parent in a list, by the parents' keys, as loading a
/// [`CompositeHasOne`](crate::CompositeHasOne) or a
/// [`CompositeBelongsTo`](crate::CompositeBelongsTo) returns it.
///
/// A key's model is the first row the query returned for it.
pub struct LoadedOne<P: Model, T> {
    name: &'static str,
    related: HashMap<CompositeKey, T>,
    keys: ParentKeys<P>,
}

impl<P: Model, T> LoadedOne<P, T> {
    pub(crate) fn new(
        name: &'static str,
        rows: Vec<(CompositeKey, T)>,
        keys: ParentKeys<P>,
    ) -> Self {
        let mut related = HashMap::new();
        for (key, item) in rows {
            related.entry(key).or_insert(item);
        }
        Self {
            name,
            related,
            keys,
        }
    }

    /// The relation's name, which [`nest`](Self::nest) puts the model under.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The related model of `parent`, or `None` when it has none.
    #[must_use]
    pub fn get(&self, parent: &P) -> Option<&T> {
        self.keys.key(parent).and_then(|key| self.related.get(&key))
    }

    /// The related model of the parents with `key`.
    #[must_use]
    pub fn get_key(&self, key: &CompositeKey) -> Option<&T> {
        self.related.get(key)
    }

    /// Takes the related model of `parent` out, which also takes it from the other parents with
    /// its key.
    pub fn remove(&mut self, parent: &P) -> Option<T> {
        self.keys
            .key(parent)
            .and_then(|key| self.related.remove(&key))
    }

    /// The number of keys that have a related model.
    #[must_use]
    pub fn len(&self) -> usize {
        self.related.len()
    }

    /// Whether no key has a related model.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.related.is_empty()
    }

    /// The keys with their related model, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = (&CompositeKey, &T)> {
        self.related.iter()
    }

    /// The related models by key.
    #[must_use]
    pub fn into_map(self) -> HashMap<CompositeKey, T> {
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
        let keys: Vec<Option<CompositeKey>> =
            parents.iter().map(|parent| self.keys.key(parent)).collect();
        let mut remaining: HashMap<&CompositeKey, usize> = HashMap::new();
        for key in keys.iter().flatten() {
            *remaining.entry(key).or_default() += 1;
        }
        let mut items = Vec::with_capacity(parents.len());
        for (parent, key) in parents.into_iter().zip(&keys) {
            let related = key.as_ref().and_then(|key| {
                let left = remaining.get_mut(key).expect("every key is counted");
                *left -= 1;
                if *left == 0 {
                    self.related.remove(key)
                } else {
                    self.related.get(key).cloned()
                }
            });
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
/// [`count_for`](crate::CompositeRelation::count_for) returns them.
pub struct Counts<P: Model> {
    counts: HashMap<CompositeKey, u64>,
    keys: ParentKeys<P>,
}

impl<P: Model> Counts<P> {
    pub(crate) const fn new(counts: HashMap<CompositeKey, u64>, keys: ParentKeys<P>) -> Self {
        Self { counts, keys }
    }

    /// The number of related rows of `parent`.
    #[must_use]
    pub fn get(&self, parent: &P) -> u64 {
        self.keys.key(parent).map_or(0, |key| self.get_key(&key))
    }

    /// The number of related rows of the parents with `key`.
    #[must_use]
    pub fn get_key(&self, key: &CompositeKey) -> u64 {
        self.counts.get(key).copied().unwrap_or(0)
    }

    /// The counts by key. A key without related rows isn't in the map.
    #[must_use]
    pub fn into_map(self) -> HashMap<CompositeKey, u64> {
        self.counts
    }
}

impl<P: Model> fmt::Debug for Counts<P> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("Counts").field(&self.counts).finish()
    }
}

/// A parent with what a composite relation loaded for it, ready for a response.
///
/// It derefs to the parent. It serializes as the parent's fields with the related models under
/// the relation's name, as a model with a loaded `#[has_many]` field does:
///
/// ```json
/// { "id": 1, "team_id": 4, "category_id": 2, "tasks": [{ "id": 7, "title": "Ship it" }] }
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
