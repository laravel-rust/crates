//! How a statement is cut into tokens.

use crate::advise::token::{Token, balanced, collapse, matching_close, scan, tokenize, top_level};

fn word(text: &str) -> Token {
    Token::Word(text.to_owned())
}

fn name(text: &str) -> Token {
    Token::Name(text.to_owned())
}

#[test]
fn a_statement_from_the_query_builder_is_cut_into_its_parts() {
    assert_eq!(
        tokenize(r#"select "id", "users"."name" from "users" where "email" = ? limit ?"#),
        vec![
            word("select"),
            name("id"),
            Token::Comma,
            name("users"),
            Token::Dot,
            name("name"),
            word("from"),
            name("users"),
            word("where"),
            name("email"),
            Token::Op("="),
            Token::Value,
            word("limit"),
            Token::Value,
        ]
    );
}

#[test]
fn names_are_read_in_every_kind_of_quote() {
    assert_eq!(tokenize("`order`"), vec![name("order")]);
    assert_eq!(tokenize(r#""Order Items""#), vec![name("Order Items")]);
    // A doubled quote is a quote inside the name.
    assert_eq!(tokenize(r#""a""b""#), vec![name(r#"a"b"#)]);
    assert_eq!(tokenize("`a``b`"), vec![name("a`b")]);
    // A name that never closes takes the rest.
    assert_eq!(tokenize("`users where"), vec![name("users where")]);
    assert_eq!(tokenize("\""), vec![name("")]);
    assert_eq!(tokenize("``"), vec![name("")]);
}

#[test]
fn everything_that_stands_for_a_value_is_one_kind_of_token() {
    for value in [
        "?",
        "$1",
        "$27",
        ":3",
        ":name",
        "@id",
        "'text'",
        "'it''s'",
        "''",
        "42",
        "4.5",
        ".5",
        "1e9",
        "1.5E-3",
        "0xFF",
        "0b01",
        "E'a\\n'",
        "x'ff'",
        "N'name'",
        "$$text$$",
        "$tag$a $$ b$tag$",
        "'never closed",
    ] {
        assert_eq!(tokenize(value), vec![Token::Value], "{value}");
    }
}

#[test]
fn a_list_shortened_by_the_recorder_keeps_its_ellipsis() {
    assert_eq!(
        tokenize("in (?, ...)"),
        vec![
            word("in"),
            Token::Open,
            Token::Value,
            Token::Comma,
            Token::Ellipsis,
            Token::Close,
        ]
    );
    assert_eq!(
        tokenize("values (?, ...), ..."),
        vec![
            word("values"),
            Token::Open,
            Token::Value,
            Token::Comma,
            Token::Ellipsis,
            Token::Close,
            Token::Comma,
            Token::Ellipsis,
        ]
    );
}

#[test]
fn operators_are_read_longest_first() {
    let operators = |text: &str| -> Vec<&'static str> {
        tokenize(text)
            .into_iter()
            .filter_map(|token| match token {
                Token::Op(operator) => Some(operator),
                _ => None,
            })
            .collect()
    };

    assert_eq!(
        operators("a <= b >= c <> d != e <=> f"),
        ["<=", ">=", "<>", "!=", "<=>"]
    );
    assert_eq!(operators("a=-?"), ["=", "-"]);
    assert_eq!(operators("a::text || b"), ["::", "||"]);
    assert_eq!(
        operators("a->'b'->>'c' #>> d @> e"),
        ["->", "->>", "#>>", "@>"]
    );
    assert_eq!(operators("a !~~* b ~* c"), ["!~~*", "~*"]);
    assert_eq!(operators("a<b>c"), ["<", ">"]);
    assert_eq!(operators("a := b"), [":="]);
}

#[test]
fn a_qualified_name_keeps_its_dots_and_a_number_its_point() {
    assert_eq!(
        tokenize("t.a = 1.5"),
        vec![
            word("t"),
            Token::Dot,
            word("a"),
            Token::Op("="),
            Token::Value
        ]
    );
    assert_eq!(tokenize("`t`.`a`"), vec![name("t"), Token::Dot, name("a")]);
    assert_eq!(tokenize("t.*"), vec![word("t"), Token::Dot, Token::Op("*")]);
}

#[test]
fn comments_are_left_out() {
    assert_eq!(
        tokenize("select a -- the name\nfrom t /* all of\nthem */ where b = ?\n"),
        tokenize("select a from t where b = ?")
    );
    // A comment that never closes takes the rest.
    assert_eq!(
        tokenize("select a /* from t"),
        vec![word("select"), word("a")]
    );
    assert_eq!(
        tokenize("select a -- from t"),
        vec![word("select"), word("a")]
    );
    // A `#` is an operator of PostgreSQL. MySQL's comment that starts with it never
    // arrives: Laravel takes comments out before it records a statement.
    assert_eq!(
        tokenize("a #> b"),
        vec![word("a"), Token::Op("#>"), word("b")]
    );
    assert_eq!(
        tokenize("a # b\nand c"),
        vec![word("a"), Token::Op("#"), word("b"), word("and"), word("c")]
    );
}

#[test]
fn a_text_that_ends_inside_a_quote_or_a_comment_is_reported_as_cut() {
    for statement in [
        "select 'abc",
        "select `abc",
        "select \"abc",
        "select a /* b",
        "select e'abc",
        "select 'it''",
        "select `a``",
    ] {
        assert!(scan(statement).1, "{statement}");
    }
    for statement in [
        "select 'abc'",
        "select `abc`",
        "select a /* b */",
        "select a -- b",
        "select a # b",
        "select 'it''s'",
        "select ''",
        "select `a``b`",
        "select $tag$ never closed",
        "",
    ] {
        assert!(!scan(statement).1, "{statement}");
    }
}

#[test]
fn words_keep_their_case_and_their_odd_letters() {
    assert_eq!(tokenize("SELECT"), vec![word("SELECT")]);
    assert!(tokenize("SeLeCt")[0].is("select"));
    assert!(!name("select").is("select"));
    assert_eq!(tokenize("größe_2"), vec![word("größe_2")]);
    assert_eq!(tokenize("_private"), vec![word("_private")]);
    assert_eq!(tokenize("sys$table"), vec![word("sys$table")]);
    // A letter before a quote is a typed string only when it is one of the known prefixes.
    assert_eq!(tokenize("z'a'"), vec![word("z"), Token::Value]);
}

#[test]
fn what_fits_nothing_is_kept_as_it_is() {
    assert_eq!(
        tokenize("a[1] {x} \\"),
        vec![
            word("a"),
            Token::Other('['),
            Token::Value,
            Token::Other(']'),
            Token::Other('{'),
            word("x"),
            Token::Other('}'),
            Token::Other('\\'),
        ]
    );
    assert_eq!(tokenize("$"), vec![Token::Other('$')]);
    assert_eq!(tokenize("$tag$ never closed"), {
        let mut expected = vec![Token::Other('$'), word("tag$")];
        expected.extend([word("never"), word("closed")]);
        expected
    });
    assert_eq!(tokenize(""), vec![]);
    assert_eq!(tokenize(" \n\t "), vec![]);
}

#[test]
fn parentheses_are_matched() {
    let tokens = tokenize("a (b (c) d) e (f");

    assert_eq!(matching_close(&tokens, 1), Some(7));
    assert_eq!(matching_close(&tokens, 3), Some(5));
    assert_eq!(matching_close(&tokens, 9), None);
    assert!(balanced(&tokenize("(a (b))")));
    assert!(!balanced(&tokens));
    assert!(!balanced(&tokenize("a) (b")));
}

#[test]
fn the_top_level_leaves_out_what_parentheses_hold() {
    let tokens = tokenize("a (b, (c)) , d");
    let top: Vec<&Token> = top_level(&tokens).map(|index| &tokens[index]).collect();

    assert_eq!(
        top,
        [
            &word("a"),
            &Token::Open,
            &Token::Close,
            &Token::Comma,
            &word("d")
        ]
    );

    // A `)` too many does not hide what follows it.
    let tokens = tokenize("a) b");
    assert_eq!(top_level(&tokens).count(), 3);
}

#[test]
fn statements_in_parentheses_fold_into_one_token() {
    let collapsed = collapse(&tokenize(
        "select a from t where b in (select c from u where d in (select e from v)) and f = (g + ?)",
    ));

    assert_eq!(
        collapsed,
        tokenize("select a from t where b in")
            .into_iter()
            .chain([Token::Subquery,])
            .chain(tokenize("and f = (g + ?)"))
            .collect::<Vec<_>>()
    );

    // Behind more parentheses, and with a list of common table expressions.
    assert_eq!(collapse(&tokenize("((select 1))")), vec![Token::Subquery]);
    assert_eq!(
        collapse(&tokenize("(with a as (select 1) select * from a)")),
        vec![Token::Subquery]
    );
    // One that never closes takes the rest.
    assert_eq!(
        collapse(&tokenize("a in (select b from c where")),
        vec![word("a"), word("in"), Token::Subquery]
    );
    // Other parentheses stay.
    assert_eq!(collapse(&tokenize("(a, b)")), tokenize("(a, b)"));
}
