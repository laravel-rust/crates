//! The tables a deep relation passes through, and the joins and conditions that connect them.
//!
//! A path starts at the parent's table and ends at the related table. Every step names one table
//! and the conditions that join it to the table before it. Queries read the related table and
//! join the earlier tables backwards, so a model query of the related model can take the joins.

use laravel::db::{Builder, Condition, Expr, Order, Source, col};

/// The alias of the column that holds each related row's parent key in an eager load.
pub(crate) const THROUGH: &str = "laravel_through_key";

/// The alias of the parent's table, when a query joins it.
pub(crate) const PARENT: &str = "laravel_parent";

/// The alias of the derived table that a count reads.
pub(crate) const DEEP: &str = "laravel_deep";

/// The alias of the count in a grouped count query.
pub(crate) const COUNT: &str = "laravel_count";

/// Which of the two tables of a link a column belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    /// The step's own table.
    This,
    /// The table before the step, or the parent's table for the first step.
    Previous,
}

/// One condition that joins a step's table to the table before it.
#[derive(Clone, Debug)]
pub(crate) enum Link {
    /// The step's `this` column equals the previous table's `previous` column.
    Columns { this: String, previous: String },
    /// A type column of one of the two tables holds a model's morph name, as polymorphic
    /// relations store it.
    Value {
        side: Side,
        column: String,
        value: &'static str,
    },
}

impl Link {
    /// Returns the link as a condition on the tables named `this` and `previous`.
    fn condition(&self, this: &str, previous: &str) -> Condition {
        match self {
            Self::Columns {
                this: column,
                previous: other,
            } => col(format!("{this}.{column}")).eq(col(format!("{previous}.{other}"))),
            Self::Value {
                side,
                column,
                value,
            } => {
                let table = match side {
                    Side::This => this,
                    Side::Previous => previous,
                };
                col(format!("{table}.{column}")).eq(*value)
            }
        }
    }

    /// Returns the link as the step before sees it, for a reversed path.
    fn reversed(&self) -> Self {
        match self {
            Self::Columns { this, previous } => Self::Columns {
                this: previous.clone(),
                previous: this.clone(),
            },
            Self::Value {
                side,
                column,
                value,
            } => Self::Value {
                side: match side {
                    Side::This => Side::Previous,
                    Side::Previous => Side::This,
                },
                column: column.clone(),
                value,
            },
        }
    }
}

/// One table of a path, and how it joins the table before it.
#[derive(Clone, Debug)]
pub(crate) struct Step {
    /// The table's name.
    pub(crate) table: String,
    /// The name the queries give the table, when the relation sets one.
    pub(crate) alias: Option<String>,
    /// The conditions that join the table to the one before it. Every step has at least one.
    pub(crate) links: Vec<Link>,
}

/// The tables from a parent's table to the related table.
#[derive(Clone, Debug)]
pub(crate) struct Path {
    /// The parent model's table.
    pub(crate) parent_table: String,
    /// The parent model's key column.
    pub(crate) parent_key: String,
    /// The tables after the parent's, the related table last.
    pub(crate) steps: Vec<Step>,
    /// Conditions every related row meets.
    pub(crate) filters: Vec<Condition>,
    /// How the related rows are ordered.
    pub(crate) orders: Vec<Order>,
}

/// How a query reaches the parent from the first step's table.
///
/// When a column of the first step's table holds the parent's key, the query doesn't read the
/// parent's table. When the first step joins another column of the parent, the query joins the
/// parent's table under the alias `laravel_parent` and reads the key there.
struct Parent {
    /// The expression that holds a related row's parent key.
    through: Expr,
    /// Conditions on the first step's own columns.
    conditions: Vec<Condition>,
    /// The parent's table and the condition that joins it, when the query reads it.
    join: Option<(Source, Condition)>,
}

impl Path {
    /// Starts a path at a parent's table.
    pub(crate) fn new(parent_table: impl Into<String>, parent_key: impl Into<String>) -> Self {
        Self {
            parent_table: parent_table.into(),
            parent_key: parent_key.into(),
            steps: Vec::new(),
            filters: Vec::new(),
            orders: Vec::new(),
        }
    }

    /// Adds a step.
    pub(crate) fn push(&mut self, table: impl Into<String>, links: Vec<Link>) {
        self.steps.push(Step {
            table: table.into(),
            alias: None,
            links,
        });
    }

    /// The table of the last step so far, which is the related table once the path is whole.
    pub(crate) fn last_mut(&mut self) -> &mut Step {
        self.steps
            .last_mut()
            .expect("a deep relation needs a step before `alias` or `and_on`")
    }

    /// The name each step's table has in the queries: its alias, or its own name.
    ///
    /// A table that a later step reads again gets the alias `laravel_deep_<position>`, counting
    /// steps from 1, unless the relation gave it one. The last step's table is the related table,
    /// which keeps its own name, so that the related model's columns name it.
    ///
    /// # Panics
    ///
    /// Panics when the path has no steps, or when the related table has an alias.
    pub(crate) fn names(&self) -> Vec<String> {
        let Some(last) = self.steps.last() else {
            panic!(
                "a deep relation needs at least one step, such as `has_many(..)` or `belongs_to(..)`"
            );
        };
        if let Some(alias) = &last.alias {
            panic!(
                "the related table `{}` can't have an alias (`{alias}`): queries name it by its own \
                 name, so give the alias to the intermediate table that reads the same table",
                last.table
            );
        }

        self.steps
            .iter()
            .enumerate()
            .map(|(index, step)| match &step.alias {
                Some(alias) => alias.clone(),
                None => {
                    let read_again = self.steps[index + 1..]
                        .iter()
                        .any(|later| later.alias.is_none() && later.table == step.table);
                    if read_again {
                        format!("laravel_deep_{}", index + 1)
                    } else {
                        step.table.clone()
                    }
                }
            })
            .collect()
    }

    /// Returns `query`, which reads the related table, joined to the table of every earlier step.
    fn joined<M>(&self, mut query: Builder<M>, names: &[String]) -> Builder<M> {
        for index in (1..self.steps.len()).rev() {
            let previous = &self.steps[index - 1];
            let source = source(&previous.table, &names[index - 1]);
            let on = condition(&self.steps[index].links, &names[index], &names[index - 1]);
            query = query.join(source, on);
        }
        query
    }

    /// How the first step reaches the parent.
    fn parent(&self, names: &[String]) -> Parent {
        let first = &self.steps[0];
        let this = &names[0];
        let direct = first
            .links
            .iter()
            .any(|link| matches!(link, Link::Columns { .. }))
            && first.links.iter().all(|link| match link {
                Link::Columns { previous, .. } => *previous == self.parent_key,
                Link::Value { side, .. } => *side == Side::This,
            });
        if !direct {
            return Parent {
                through: col(format!("{PARENT}.{}", self.parent_key)),
                conditions: Vec::new(),
                join: Some((
                    Source::from(format!("{} as {PARENT}", self.parent_table)),
                    condition(&first.links, this, PARENT),
                )),
            };
        }

        let mut through: Option<Expr> = None;
        let mut conditions = Vec::new();
        for link in &first.links {
            match link {
                Link::Columns { this: column, .. } => {
                    let column = col(format!("{this}.{column}"));
                    match &through {
                        // Another column that holds the parent's key holds the same value.
                        Some(through) => conditions.push(column.eq(through.clone())),
                        None => through = Some(column),
                    }
                }
                Link::Value { column, value, .. } => {
                    conditions.push(col(format!("{this}.{column}")).eq(*value));
                }
            }
        }

        Parent {
            through: through.expect("a direct link has a column"),
            conditions,
            join: None,
        }
    }

    /// Returns `query`, which reads the related table, with the joins and conditions that reach
    /// the parent, and the expression that holds each row's parent key.
    ///
    /// The relation's filters apply. Its ordering doesn't: [`Path::ordered`] adds it.
    pub(crate) fn rows<M>(&self, query: Builder<M>) -> (Builder<M>, Expr) {
        let names = self.names();
        let query = self.joined(query, &names);
        let parent = self.parent(&names);
        let query = match parent.join {
            Some((source, on)) => query.join(source, on),
            None => query,
        };
        let query = filtered(query, parent.conditions);

        (
            filtered(query, self.filters.iter().cloned()),
            parent.through,
        )
    }

    /// Returns `query` ordered as the relation orders its rows.
    pub(crate) fn ordered<M>(&self, query: Builder<M>) -> Builder<M> {
        self.orders
            .iter()
            .cloned()
            .fold(query, |query, order| query.order_by(order))
    }

    /// Returns the path from the related table back to the parent's table.
    ///
    /// The relation's filters stay, and its ordering is dropped. The new related table is the old
    /// parent's table, and `related_key` is the key column of the old related model.
    pub(crate) fn reversed(&self, related_key: &str) -> Self {
        let count = self.steps.len();
        let mut steps = Vec::with_capacity(count);
        // The step before the old related table becomes the first step, and so on. Each step
        // joins the next one in the old order with the old link turned around.
        for index in (0..count - 1).rev() {
            steps.push(Step {
                table: self.steps[index].table.clone(),
                alias: self.steps[index].alias.clone(),
                links: self.steps[index + 1]
                    .links
                    .iter()
                    .map(Link::reversed)
                    .collect(),
            });
        }
        steps.push(Step {
            table: self.parent_table.clone(),
            alias: None,
            links: self.steps[0].links.iter().map(Link::reversed).collect(),
        });

        Self {
            parent_table: self.steps[count - 1].table.clone(),
            parent_key: related_key.to_owned(),
            steps,
            filters: self.filters.clone(),
            orders: Vec::new(),
        }
    }
}

/// Returns the source that reads `table` under `name`.
fn source(table: &str, name: &str) -> Source {
    if table == name {
        Source::from(table)
    } else {
        Source::from(format!("{table} as {name}"))
    }
}

/// Returns the conditions of `links` as one condition.
fn condition(links: &[Link], this: &str, previous: &str) -> Condition {
    laravel::db::all(links.iter().map(|link| link.condition(this, previous)))
}

/// Returns `query` with each of `conditions`.
fn filtered<M>(query: Builder<M>, conditions: impl IntoIterator<Item = Condition>) -> Builder<M> {
    conditions
        .into_iter()
        .fold(query, |query, condition| query.filter(condition))
}

/// The snake case of a struct's name, as `#[model]` forms it for its own conventions: an
/// underscore before each capital letter but the first, so `BlogPost` becomes `blog_post`.
pub(crate) fn snake_case(name: &str) -> String {
    let mut snake = String::with_capacity(name.len() + 4);
    for (index, character) in name.chars().enumerate() {
        if character.is_uppercase() && index > 0 {
            snake.push('_');
        }
        snake.extend(character.to_lowercase());
    }
    snake
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(this: &str, previous: &str) -> Vec<Link> {
        vec![Link::Columns {
            this: this.to_owned(),
            previous: previous.to_owned(),
        }]
    }

    fn country_comments() -> Path {
        let mut path = Path::new("countries", "id");
        path.push("users", link("country_id", "id"));
        path.push("posts", link("user_id", "id"));
        path.push("comments", link("post_id", "id"));
        path
    }

    #[test]
    fn tables_keep_their_names_when_each_is_read_once() {
        assert_eq!(country_comments().names(), ["users", "posts", "comments"]);
    }

    #[test]
    fn a_table_read_again_gets_an_alias_and_the_related_table_keeps_its_name() {
        let mut path = Path::new("posts", "id");
        path.push("comments", link("post_id", "id"));
        path.push("comments", link("parent_id", "id"));
        assert_eq!(path.names(), ["laravel_deep_1", "comments"]);

        path.steps[0].alias = Some("parents".to_owned());
        assert_eq!(path.names(), ["parents", "comments"]);
    }

    #[test]
    #[should_panic(expected = "can't have an alias")]
    fn the_related_table_has_no_alias() {
        let mut path = country_comments();
        path.last_mut().alias = Some("notes".to_owned());
        let _ = path.names();
    }

    #[test]
    #[should_panic(expected = "at least one step")]
    fn a_path_needs_a_step() {
        let _ = Path::new("countries", "id").names();
    }

    #[test]
    fn reversing_turns_every_link_around() {
        let reversed = country_comments().reversed("id");
        assert_eq!(reversed.parent_table, "comments");
        assert_eq!(reversed.parent_key, "id");
        let tables: Vec<&str> = reversed
            .steps
            .iter()
            .map(|step| step.table.as_str())
            .collect();
        assert_eq!(tables, ["posts", "users", "countries"]);
        let Link::Columns { this, previous } = &reversed.steps[0].links[0] else {
            panic!("a column link");
        };
        assert_eq!((this.as_str(), previous.as_str()), ("id", "post_id"));
        let Link::Columns { this, previous } = &reversed.steps[2].links[0] else {
            panic!("a column link");
        };
        assert_eq!((this.as_str(), previous.as_str()), ("id", "country_id"));
    }

    #[test]
    fn a_morph_value_changes_sides_when_reversed() {
        let link = Link::Value {
            side: Side::This,
            column: "commentable_type".to_owned(),
            value: "post",
        };
        let Link::Value { side, .. } = link.reversed() else {
            panic!("a value link");
        };
        assert_eq!(side, Side::Previous);
    }

    #[test]
    fn snake_case_matches_the_model_macro() {
        assert_eq!(snake_case("Country"), "country");
        assert_eq!(snake_case("BlogPost"), "blog_post");
        assert_eq!(snake_case("RoleUser"), "role_user");
    }
}
