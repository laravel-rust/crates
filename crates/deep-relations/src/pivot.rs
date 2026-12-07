//! The join tables of many-to-many steps.

use laravel::model::Model;

use crate::path::{Link, Side, snake_case};

/// The join table of a [`belongs_to_many`](crate::DeepRelation::belongs_to_many) step, such as
/// `role_user` between users and roles.
///
/// Every name has the default that `#[belongs_to_many]` uses: the table joins the two models'
/// snake-case names in alphabetical order (`role_user` for `User` and `Role`), its columns are
/// those names with `_id` (`user_id` and `role_id`), and they hold the two models' keys.
///
/// ```
/// use laravel_deep_relations::Pivot;
///
/// let conventional = Pivot::new();
/// let named = Pivot::table("memberships")
///     .foreign_join_key("member_id")
///     .related_join_key("role_id");
/// ```
#[derive(Clone, Debug, Default)]
#[must_use]
pub struct Pivot {
    table: Option<&'static str>,
    foreign_join_key: Option<&'static str>,
    related_join_key: Option<&'static str>,
    local_key: Option<&'static str>,
    related_key: Option<&'static str>,
    alias: Option<String>,
}

impl Pivot {
    /// A join table named by convention, with columns named by convention.
    pub const fn new() -> Self {
        Self {
            table: None,
            foreign_join_key: None,
            related_join_key: None,
            local_key: None,
            related_key: None,
            alias: None,
        }
    }

    /// The join table `table`, with columns named by convention.
    pub const fn table(table: &'static str) -> Self {
        Self {
            table: Some(table),
            foreign_join_key: None,
            related_join_key: None,
            local_key: None,
            related_key: None,
            alias: None,
        }
    }

    /// The join table's column that holds the key of the model before it, such as `user_id`.
    pub const fn foreign_join_key(mut self, column: &'static str) -> Self {
        self.foreign_join_key = Some(column);
        self
    }

    /// The join table's column that holds the key of the model after it, such as `role_id`.
    pub const fn related_join_key(mut self, column: &'static str) -> Self {
        self.related_join_key = Some(column);
        self
    }

    /// The column of the model before the join table that `foreign_join_key` holds, when it isn't
    /// that model's key.
    pub const fn local_key(mut self, column: &'static str) -> Self {
        self.local_key = Some(column);
        self
    }

    /// The column of the model after the join table that `related_join_key` holds, when it isn't
    /// that model's key.
    pub const fn related_key(mut self, column: &'static str) -> Self {
        self.related_key = Some(column);
        self
    }

    /// Reads the join table under another name, for a path that reads it twice or a condition
    /// that names it.
    pub fn alias(mut self, alias: impl Into<String>) -> Self {
        self.alias = Some(alias.into());
        self
    }

    /// The join table's step and the related table's step, from the model `C` to the model `N`.
    pub(crate) fn steps<C: Model, N: Model>(self) -> Steps {
        let current = snake_case(C::META.name);
        let related = snake_case(N::META.name);
        let table = self.table.map_or_else(
            || {
                let mut names = [current.as_str(), related.as_str()];
                names.sort_unstable();
                names.join("_")
            },
            str::to_owned,
        );
        let foreign = self
            .foreign_join_key
            .map_or_else(|| format!("{current}_id"), str::to_owned);
        let related_join = self
            .related_join_key
            .map_or_else(|| format!("{related}_id"), str::to_owned);

        Steps {
            table,
            alias: self.alias,
            to_join_table: vec![Link::Columns {
                this: foreign,
                previous: self.local_key.unwrap_or(C::META.key.name()).to_owned(),
            }],
            to_related: vec![Link::Columns {
                this: self.related_key.unwrap_or(N::META.key.name()).to_owned(),
                previous: related_join,
            }],
        }
    }
}

/// The join table of a polymorphic many-to-many step, such as `taggables`, whose
/// `taggable_type` and `taggable_id` columns hold a post's or a video's morph name and key, and
/// whose `tag_id` column holds a tag's key.
///
/// [`morph_to_many`](crate::DeepRelation::morph_to_many) goes from a post to its tags through it,
/// and [`morphed_by_many`](crate::DeepRelation::morphed_by_many) from a tag to its posts. The type
/// and key columns are the morph name with `_type` and `_id`, and the other column is the tag
/// model's snake-case name with `_id`, as with `#[morph_to_many]`.
///
/// ```
/// use laravel_deep_relations::MorphPivot;
///
/// let taggables = MorphPivot::new("taggables", "taggable");
/// let custom = MorphPivot::new("labels", "labelled")
///     .columns("labelled_kind", "labelled_key")
///     .join_key("label_id");
/// ```
#[derive(Clone, Debug)]
#[must_use]
pub struct MorphPivot {
    table: &'static str,
    type_column: String,
    id_column: String,
    join_key: Option<&'static str>,
    local_key: Option<&'static str>,
    related_key: Option<&'static str>,
    alias: Option<String>,
}

impl MorphPivot {
    /// The join table `table`, whose `<morph>_type` and `<morph>_id` columns hold a model's morph
    /// name and key.
    pub fn new(table: &'static str, morph: &str) -> Self {
        Self {
            table,
            type_column: format!("{morph}_type"),
            id_column: format!("{morph}_id"),
            join_key: None,
            local_key: None,
            related_key: None,
            alias: None,
        }
    }

    /// Names the type and key columns.
    pub fn columns(mut self, type_column: &str, id_column: &str) -> Self {
        type_column.clone_into(&mut self.type_column);
        id_column.clone_into(&mut self.id_column);
        self
    }

    /// Names the column that holds the key of the model on the other side, such as `tag_id`.
    pub const fn join_key(mut self, column: &'static str) -> Self {
        self.join_key = Some(column);
        self
    }

    /// The column of the model before the join table that the join table holds, when it isn't
    /// that model's key.
    pub const fn local_key(mut self, column: &'static str) -> Self {
        self.local_key = Some(column);
        self
    }

    /// The column of the model after the join table that the join table holds, when it isn't
    /// that model's key.
    pub const fn related_key(mut self, column: &'static str) -> Self {
        self.related_key = Some(column);
        self
    }

    /// Reads the join table under another name.
    pub fn alias(mut self, alias: impl Into<String>) -> Self {
        self.alias = Some(alias.into());
        self
    }

    /// The steps from `C`, whose morph name and key the join table holds, to `N`, whose key the
    /// join key holds, as `#[morph_to_many]` goes from a post to its tags.
    pub(crate) fn steps_to_many<C: Model, N: Model>(self) -> Steps {
        let join_key = self
            .join_key
            .map_or_else(|| format!("{}_id", snake_case(N::META.name)), str::to_owned);
        Steps {
            table: self.table.to_owned(),
            alias: self.alias,
            to_join_table: vec![
                Link::Value {
                    side: Side::This,
                    column: self.type_column,
                    value: C::META.morph,
                },
                Link::Columns {
                    this: self.id_column,
                    previous: self.local_key.unwrap_or(C::META.key.name()).to_owned(),
                },
            ],
            to_related: vec![Link::Columns {
                this: self.related_key.unwrap_or(N::META.key.name()).to_owned(),
                previous: join_key,
            }],
        }
    }

    /// The steps from `C`, whose key the join key holds, to `N`, whose morph name and key the
    /// join table holds, as `#[morphed_by_many]` goes from a tag to its posts.
    pub(crate) fn steps_by_many<C: Model, N: Model>(self) -> Steps {
        let join_key = self
            .join_key
            .map_or_else(|| format!("{}_id", snake_case(C::META.name)), str::to_owned);
        Steps {
            table: self.table.to_owned(),
            alias: self.alias,
            to_join_table: vec![Link::Columns {
                this: join_key,
                previous: self.local_key.unwrap_or(C::META.key.name()).to_owned(),
            }],
            to_related: vec![
                Link::Value {
                    side: Side::Previous,
                    column: self.type_column,
                    value: N::META.morph,
                },
                Link::Columns {
                    this: self.related_key.unwrap_or(N::META.key.name()).to_owned(),
                    previous: self.id_column,
                },
            ],
        }
    }
}

/// The two steps of a many-to-many step: the join table, then the related model's table.
pub(crate) struct Steps {
    pub(crate) table: String,
    pub(crate) alias: Option<String>,
    pub(crate) to_join_table: Vec<Link>,
    pub(crate) to_related: Vec<Link>,
}
