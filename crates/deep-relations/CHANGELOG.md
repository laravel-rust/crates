# Changelog

## 0.1.0

- `HasManyDeep` and `HasOneDeep`: relations through any number of tables, with `has_many`, `has_one`, `belongs_to`, `belongs_to_many`, `morph_many`, `morph_one`, `morph_to`, `morph_to_many` and `morphed_by_many` steps, typed columns as keys, custom keys, keys of more than one column, table aliases, and conditions and an ordering in the definition.
- `BelongsToThrough`: a model's ancestor through `belongs_to` and `morph_to` steps.
- `get` for one parent, `of` as a scope for a query of the related model, and `load` for a list of parents with one query for each thousand parents, with clauses, nested relations of the related model, `limit_per_parent`, and join table or intermediate columns through `with_columns`.
- `exists`, `exists_where`, `count` and `count_where` as conditions and orderings for a query of the parent model, and `count_for` for a list of parents.
- `reverse`, and `nest` to put loaded models beside their parents in a response.
- Tested on SQLite, PostgreSQL 16 and MySQL 8.0.
