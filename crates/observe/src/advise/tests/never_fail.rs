//! Whatever the text and whatever the indexes, reading and advising neither fail nor
//! break the rules every verdict has to keep.

use super::*;

/// Statements of every kind this module reads, for the tests that must never fail.
const CORPUS: [&str; 48] = [
    "select `id`, `name`, `price` from `products` where `slug` = ? limit ?",
    "select count(*) as `aggregate` from `products` where `name` like ? escape ?",
    "update `products` set `stock` = `stock` - ? where `id` = ?",
    "insert into `orders` (`customer_id`, `total`, `created_at`) values (?, ...) returning `id`",
    "insert into `products` (`slug`, `name`, `price`) values (?, ...), ...",
    r#"select "orders".* from "orders" where "orders"."customer_id" = ? and "orders"."created_at" >= ? order by "orders"."created_at" desc limit ? offset ?"#,
    "select * from orders where customer_id = ? and status in (?, ...) and shipped_at is null",
    "select * from orders where created_at between ? and ? and total > ?",
    "select * from orders where (status = ? or total > ?) and customer_id = ?",
    "select * from orders where status = ? or total > ?",
    "select * from orders where lower(status) = ? and date(created_at) = ? and total::int > ?",
    "select * from orders where customer_id = ? order by created_at desc, id asc limit ?",
    "select status, count(*) as total from orders where customer_id = ? group by status having count(*) > ? order by total desc",
    "select * from orders o join customers c on c.id = o.customer_id where c.country = ?",
    "select * from orders o left join customers c on c.id = o.customer_id and c.country = ? where o.status = ?",
    "select * from orders o right outer join customers c on c.id = o.customer_id",
    "select * from customers c join orders o on o.customer_id = c.id join order_items i on i.order_id = o.id where i.product_id = ?",
    "select * from orders o, customers c where c.id = o.customer_id and o.total > ?",
    "select * from orders join customers using (id) natural join products",
    "select * from customers c join customers r on r.id = c.referrer_id where c.country = ?",
    "select * from posts where author_id = ? and exists (select 1 from comments where comments.post_id = posts.id and comments.approved = ?)",
    "select * from posts where not exists (select 1 from comments c where c.post_id = posts.id order by c.created_at desc limit ?)",
    r#"select "posts".*, (select count(*) from "comments" where "comments"."post_id" = "posts"."id") as "comments_count" from "posts""#,
    "select * from orders where customer_id in (select id from customers where country = ?)",
    "select * from orders o join (select customer_id, max(created_at) as latest from orders group by customer_id) l on l.customer_id = o.customer_id and l.latest = o.created_at",
    "(select id from customers where country = ?) union (select id from customers where email = ?) order by id limit ?",
    "select * from (select `id` from `customers` where `country` = ?) union all select * from (select `id` from `products`)",
    "with recent as (select * from orders where created_at > ?) select * from recent join customers on customers.id = recent.customer_id where customers.country = ?",
    "with recursive tree (id) as (select id from customers where referrer_id is null union all select c.id from customers c join tree on c.referrer_id = tree.id) select * from tree",
    "update orders o set status = c.country from customers c where c.id = o.customer_id and c.country = ?",
    "update orders o join customers c on c.id = o.customer_id set o.status = ? where c.country = ?",
    "delete from order_items using orders where orders.id = order_items.order_id and orders.status = ?",
    "delete `i` from `order_items` as `i` where `i`.`order_id` = ? and `i`.`kind` <> ?",
    "insert into wide (a) select id from orders where status = ? on conflict (a) do nothing",
    "insert into `orders` (`id`, `total`) values (?, ...) as `excluded` on duplicate key update `total` = `excluded`.`total`",
    "select * from orders use index (orders_pkey) where id = ? for update skip locked",
    "select *, row_number() over (partition by customer_id order by created_at) as n from orders where status = ?",
    "select * from orders where (customer_id, status) in ((?, ...), ...) and total is not distinct from ?",
    "select * from orders where case when status = ? and total > ? then ? else ? end = ? and customer_id = ?",
    "select * from json_each(?) as item join products on products.slug = item.value where products.price > ?",
    "select * from wide where a = ? and b = ? and c = ? and d = ? and e = ? order by f limit ?",
    "select * from orders where created_at > now() - interval ? day and status = any(?::text[]) /* recent */ -- ones",
    "merge into orders using customers on orders.customer_id = customers.id when matched then delete",
    "select a.id from orders a, orders b where a.customer_id = b.customer_id and a.id <> b.id and b.status = ?; select 1",
    "select c.* from customers c left join orders o on o.customer_id = c.id where o.id is null and c.country = ?",
    "select * from customers c right join orders o on o.customer_id = c.id and c.country = ? where c.id is null order by o.created_at desc limit ?",
    "select * from orders where status in (?, ...) and total > ? order by created_at desc limit ?",
    "select * from products where name = ? collate nocase and price # ? > ? and slug = any(array[?, ?])",
];

/// A small generator of numbers that gives the same run every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from((self.0 >> 33) % sides as u64).expect("a small number")
    }
}

/// The shop with a different set of indexes each time.
fn indexed_at_random(dice: &mut Dice) -> Vec<KnownTable> {
    let mut tables = shop();

    for table in &mut tables {
        for number in 0..dice.roll(4) {
            let width = 1 + dice.roll(3);
            let mut columns: Vec<String> = Vec::new();

            for _ in 0..width {
                let column = table.columns[dice.roll(table.columns.len())].clone();
                if !columns.contains(&column) {
                    columns.push(column);
                }
            }
            table.indexes.push(KnownIndex {
                name: format!("{}_random_{number}", table.name),
                columns,
                unique: dice.roll(5) == 0,
                primary: false,
            });
        }
    }

    tables
}

#[test]
fn whatever_the_indexes_no_verdict_breaks_the_rules() {
    let mut dice = Dice(7);

    for _ in 0..400 {
        let tables = indexed_at_random(&mut dice);

        for statement in CORPUS {
            let Some(shape) = shape(statement) else {
                panic!("could not read: {statement}");
            };
            check(&advise(&shape, &tables), &tables, statement);
        }
    }
}

#[test]
fn a_statement_cut_off_anywhere_is_read_without_failing() {
    let tables = shop();

    for statement in CORPUS {
        for (end, _) in statement.char_indices() {
            let cut = &statement[..end];

            if let Some(shape) = shape(cut) {
                check(&advise(&shape, &tables), &tables, cut);
            }
        }
    }
}

#[test]
fn the_words_of_a_statement_in_any_order_are_read_without_failing() {
    let tables = shop();
    let mut dice = Dice(11);

    for statement in CORPUS {
        let words: Vec<&str> = statement.split_whitespace().collect();

        for _ in 0..60 {
            let mut shuffled = words.clone();
            for position in (1..shuffled.len()).rev() {
                shuffled.swap(position, dice.roll(position + 1));
            }
            // Some of them go missing, too.
            shuffled.truncate(1 + dice.roll(shuffled.len()));
            let mixed = shuffled.join(" ");

            if let Some(shape) = shape(&mixed) {
                check(&advise(&shape, &tables), &tables, &mixed);
            }
        }
    }
}

#[test]
fn noise_is_read_without_failing() {
    let tables = shop();
    let mut dice = Dice(13);
    let pieces = [
        "select",
        "from",
        "where",
        "and",
        "or",
        "not",
        "in",
        "is",
        "null",
        "between",
        "like",
        "join",
        "left",
        "on",
        "using",
        "group",
        "by",
        "order",
        "limit",
        "offset",
        "union",
        "with",
        "as",
        "update",
        "set",
        "delete",
        "insert",
        "into",
        "values",
        "exists",
        "case",
        "when",
        "then",
        "end",
        "orders",
        "customers",
        "status",
        "id",
        "o",
        "c",
        "(",
        ")",
        "(",
        ")",
        ",",
        ".",
        "=",
        "<",
        ">",
        "<>",
        "?",
        "...",
        "*",
        "::",
        "'",
        "\"",
        "`",
        ";",
        "--",
        "/*",
        "*/",
        "$1",
        ":a",
        "@",
        "#",
        "[",
        "]",
        "ü",
        "\n",
        "0x",
        "1e",
        ".5",
        "\\",
    ];

    for _ in 0..6_000 {
        let length = 1 + dice.roll(24);
        let mut noise = String::new();

        for _ in 0..length {
            noise.push_str(pieces[dice.roll(pieces.len())]);
            if dice.roll(4) > 0 {
                noise.push(' ');
            }
        }

        if let Some(shape) = shape(&noise) {
            check(&advise(&shape, &tables), &tables, &noise);
        }
    }
}
