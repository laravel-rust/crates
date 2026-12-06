//! How the comparisons of a WHERE are read.

use super::*;

#[test]
fn every_operator_says_what_an_index_can_do_with_it() {
    for (operator, kind) in [
        ("=", Use::Equal),
        ("==", Use::Equal),
        ("<=>", Use::Equal),
        ("<", Use::Range),
        ("<=", Use::Range),
        (">", Use::Range),
        (">=", Use::Range),
        ("<>", Use::Unusable),
        ("!=", Use::Unusable),
    ] {
        let statement = format!("select * from t where a {operator} ?");
        assert_eq!(uses(&statement), [("a".to_owned(), kind)], "{statement}");
        assert!(!read(&statement).partial, "{statement}");

        // The value may stand on the left.
        let statement = format!("select * from t where ? {operator} a");
        assert_eq!(uses(&statement), [("a".to_owned(), kind)], "{statement}");
    }

    for (test, kind) in [
        ("a in (?, ...)", Use::Equal),
        ("a in (?)", Use::Equal),
        ("a in (?, ?, ?)", Use::Equal),
        ("a not in (?, ...)", Use::Unusable),
        ("a is null", Use::Equal),
        ("a is not null", Use::Unusable),
        ("a is not distinct from ?", Use::Equal),
        ("a is distinct from ?", Use::Unusable),
        // SQLite's equality that counts NULL as a value.
        ("a is ?", Use::Equal),
        ("a is not ?", Use::Unusable),
        ("a is true", Use::Unusable),
        ("a is not false", Use::Unusable),
        ("a between ? and ?", Use::Range),
        ("a not between ? and ?", Use::Unusable),
        ("a like ?", Use::Unusable),
        ("a not like ?", Use::Unusable),
        ("a like ? escape ?", Use::Unusable),
        ("a ilike ?", Use::Unusable),
        ("a not ilike ?", Use::Unusable),
        ("a glob ?", Use::Unusable),
        ("a regexp ?", Use::Unusable),
        ("a similar to ?", Use::Unusable),
        ("a ~ ?", Use::Unusable),
        ("a ~* ?", Use::Unusable),
        ("a !~ ?", Use::Unusable),
        ("a @> ?", Use::Unusable),
        ("a && ?", Use::Unusable),
        // A column that is its own condition, and one that is turned around.
        ("a", Use::Unusable),
        ("not a", Use::Unusable),
        ("not a = ?", Use::Unusable),
        ("not (a = ?)", Use::Unusable),
    ] {
        let statement = format!("select * from t where {test}");
        assert_eq!(uses(&statement), [("a".to_owned(), kind)], "{statement}");
        assert!(!read(&statement).partial, "{statement}");
    }
}

#[test]
fn between_keeps_its_and() {
    let statement = "select * from t where a between ? and ? and b = ?";
    assert_eq!(uses(statement), [range("a"), equal("b")]);
    assert!(!read(statement).partial);

    assert_eq!(
        uses("select * from t where b = ? and a between ? and ? and c > ?"),
        [equal("b"), range("a"), range("c")]
    );
    assert_eq!(
        uses("select * from t where a between ? and ? and c between ? and ?"),
        [range("a"), range("c")]
    );
    assert_eq!(
        uses("select * from t where a not between ? and ? and b = ?"),
        [unusable("a"), equal("b")]
    );
    // The bounds may be computed from values.
    assert_eq!(
        uses("select * from t where a between now() - interval ? day and now()"),
        [range("a")]
    );
    // A value between two columns is a range on each.
    assert_eq!(
        uses("select * from t where ? between starts_at and ends_at"),
        [range("starts_at"), range("ends_at")]
    );
    // A column between two columns is no range an index can read.
    let found = read("select * from t where a between b and c");
    assert!(
        found
            .filters
            .iter()
            .all(|filter| filter.kind == Use::Unusable)
    );
    assert!(found.partial);
    // A function of the column.
    assert_eq!(
        uses("select * from t where date(a) between ? and ?"),
        [unusable("a")]
    );
}

#[test]
fn a_list_is_an_equality_and_so_is_a_subquery() {
    assert_eq!(
        uses("select * from t where a in (?, ...) and b in (?)"),
        [equal("a"), equal("b")]
    );
    // PostgreSQL's way to pass a list as one value.
    assert_eq!(uses("select * from t where a = any(?)"), [equal("a")]);
    assert_eq!(
        uses("select * from t where a = any(?::int[])"),
        [equal("a")]
    );
    assert!(!read("select * from t where a = any(?::int[])").partial);

    let found = read("select * from t where a in (select t_id from u where u.x = ?)");
    assert_eq!(found.filters.len(), 1);
    assert_eq!(found.filters[0].kind, Use::Equal);
    assert!(found.partial);
    assert_eq!(found.subqueries.len(), 1);

    let found = read("select * from t where a not in (select t_id from u)");
    assert_eq!(found.filters[0].kind, Use::Unusable);

    // A list that names columns is no list of values.
    let found = read("select * from t where a in (b, c)");
    assert!(
        found
            .filters
            .iter()
            .all(|filter| filter.kind == Use::Unusable)
    );
    assert!(found.partial);

    // A row of columns against rows of values is beyond this reader.
    let found = read("select * from t where (a, b) in ((?, ...), ...)");
    assert!(
        found
            .filters
            .iter()
            .all(|filter| filter.kind == Use::Unusable)
    );
    assert!(found.partial);
}

#[test]
fn a_column_inside_a_function_a_cast_or_arithmetic_is_unusable() {
    for test in [
        "lower(a) = ?",
        "date(a) = ?",
        "a::date = ?",
        r#""a"::text ilike ?"#,
        "cast(a as date) = ?",
        "a + ? > ?",
        "a * ? = ?",
        "coalesce(a, ?) = ?",
        "json_extract(a, ?) = ?",
        "a->>? = ?",
        "a->? @> ?",
        "length(a) between ? and ?",
        "abs(a) in (?, ...)",
        "? = lower(a)",
        "a collate utf8mb4_bin like ?",
    ] {
        let statement = format!("select * from t where {test}");
        let found = read(&statement);

        assert!(
            found
                .filters
                .iter()
                .any(|filter| filter.column.column == "a"),
            "{statement}: {:?}",
            found.filters
        );
        assert!(
            found
                .filters
                .iter()
                .all(|filter| filter.kind == Use::Unusable),
            "{statement}: {:?}",
            found.filters
        );
    }

    // MySQL's test of a JSON path for null is an OR, which says nothing certain.
    let found = read(
        "select * from t where (json_extract(`a`, ?) is null or json_type(json_extract(`a`, ?)) = json_type(?)) and b = ?",
    );
    assert_eq!(found.filters.len(), 1);
    assert!(found.partial);

    // Understood, so the rest of the statement stays certain.
    let found = read("select * from t where lower(a) = ? and b = ?");
    assert_eq!(
        uses("select * from t where lower(a) = ? and b = ?"),
        [unusable("a"), equal("b")]
    );
    assert!(!found.partial);
}

#[test]
fn the_value_side_may_be_computed_from_values() {
    for value in [
        "?",
        "$1",
        ":id",
        "-?",
        "? + ?",
        "(?)",
        "?::int",
        "?::timestamp with time zone",
        "?::double precision",
        "cast(? as unsigned integer)",
        "cast(? as decimal(10, 2))",
        "now()",
        "now() - interval ? day",
        "date_sub(now(), interval ? day)",
        "current_date",
        "current_timestamp - ?",
        "lower(?)",
        "coalesce(?, ?)",
        "? at time zone ?",
        "array[?, ?]",
        "any(array[?, ?])",
        "any(?::int[])",
        "null",
        "true",
        "(select max(id) from u)",
    ] {
        let statement = format!("select * from t where a = {value}");
        assert_eq!(uses(&statement), [equal("a")], "{statement}");

        let statement = format!("select * from t where a >= {value}");
        assert_eq!(uses(&statement), [range("a")], "{statement}");
    }

    // A value under a collation that the statement names: an ordinary index on the column
    // is not sorted that way.
    for test in [
        "a = ? collate nocase",
        "a >= ? collate utf8mb4_bin",
        r#"a = ? collate "C""#,
        "? collate nocase = a",
        "a in (? collate nocase, ?)",
        "a between ? and ? collate nocase",
        "a is ? collate nocase",
    ] {
        let statement = format!("select * from t where {test}");
        assert_eq!(uses(&statement), [unusable("a")], "{statement}");
        assert!(!read(&statement).partial, "{statement}");
    }

    // A comparison of values says nothing about any column.
    for test in ["? = ?", "1 = 1", "0 = 1", "? is null", "now() > ?"] {
        let statement = format!("select * from t where {test} and a = ?");
        assert_eq!(uses(&statement), [equal("a")], "{statement}");
        assert!(!read(&statement).partial, "{statement}");
    }
}

#[test]
fn two_columns_compared_are_a_join_or_nothing() {
    // Equal columns of one statement are a pair, whichever tables they turn out to be in.
    assert_eq!(joins("select * from t where a = b"), [pair("a", "b")]);
    assert!(uses("select * from t where a = b").is_empty());
    assert_eq!(
        joins("select * from a, b where a.x is not distinct from b.x"),
        [pair("a.x", "b.x")]
    );
    // Any other comparison of two columns, and one with arithmetic, gives nothing to look up.
    assert_eq!(
        uses("select * from t where a < b"),
        [unusable("a"), unusable("b")]
    );
    assert!(joins("select * from t where a < b").is_empty());
    assert!(!read("select * from t where a < b").partial);
    assert_eq!(
        uses("select * from t where a is distinct from b"),
        [unusable("a"), unusable("b")]
    );
    let found = read("select * from t where a = b + ?");
    assert!(found.joins.is_empty());
    assert!(
        found
            .filters
            .iter()
            .all(|filter| filter.kind == Use::Unusable)
    );
    assert!(found.partial);
}

#[test]
fn an_or_makes_nothing_certain() {
    let found = read("select * from t where a = ? or b = ?");
    assert!(found.filters.is_empty());
    assert!(found.filtered && found.partial);

    // AND binds tighter, so this is an OR at the top as well.
    let found = read("select * from t where a = ? and b = ? or c = ?");
    assert!(found.filters.is_empty());
    assert!(found.partial);

    // An OR in parentheses is one condition among the others.
    let statement = "select * from t where (a = ? or b = ?) and c = ?";
    assert_eq!(uses(statement), [equal("c")]);
    assert!(read(statement).partial);

    let statement = "select * from t where c = ? and (a = ? or (b = ? and d = ?))";
    assert_eq!(uses(statement), [equal("c")]);
    assert!(read(statement).partial);

    // An AND in parentheses is just more conditions.
    let statement = "select * from t where (a = ? and b > ?) and (c = ?)";
    assert_eq!(uses(statement), [equal("a"), range("b"), equal("c")]);
    assert!(!read(statement).partial);

    // The `and` inside a `case` is not a cut.
    let statement =
        "select * from t where case when a = ? and b = ? then ? else ? end = ? and c = ?";
    assert_eq!(uses(statement).last(), Some(&equal("c")));

    assert!(read("select * from t where a = ? xor b = ?").partial);
}

#[test]
fn a_list_of_values_is_told_from_one_value() {
    let found = read(
        "select * from t where a in (?, ...) and b in (?) and c = ? and d = any(?) and e in (select id from u) and f not in (?, ...) and g in (?, ?) and h is null",
    );

    assert_eq!(
        found
            .filters
            .iter()
            .map(|filter| (written(&filter.column), filter.kind, filter.several))
            .collect::<Vec<_>>(),
        [
            ("a".to_owned(), Use::Equal, true),
            ("b".to_owned(), Use::Equal, false),
            ("c".to_owned(), Use::Equal, false),
            ("d".to_owned(), Use::Equal, true),
            ("e".to_owned(), Use::Equal, true),
            ("f".to_owned(), Use::Unusable, false),
            ("g".to_owned(), Use::Equal, true),
            ("h".to_owned(), Use::Equal, false),
        ]
    );
}

#[test]
fn a_hash_is_an_operator_and_what_follows_it_is_read() {
    // PostgreSQL's exclusive or. Read as a comment, it would take `b = ?` with it.
    let statement = "select * from t where flags # ? > ? and b = ?";

    assert_eq!(uses(statement), [unusable("flags"), equal("b")]);
    assert!(!read(statement).partial);
    assert_eq!(
        uses("select * from t where doc #>> ? = ? and b = ?"),
        [unusable("doc"), equal("b")]
    );
}
