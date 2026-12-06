//! A suggestion written out: the index's name, the SQL that creates it, and the line for a
//! Laravel migration.

use super::index::Suggestion;

/// The longest name an index gets. PostgreSQL cuts names at 63 bytes without saying so, and
/// MySQL and MariaDB refuse names longer than 64 characters.
const NAME_LIMIT: usize = 63;

/// The name Laravel gives an index by default: `{table}_{columns}_index`, lowercase, with
/// `.` and `-` replaced by `_`.
fn conventional_name(table: &str, columns: &[String]) -> String {
    format!("{table}_{}_index", columns.join("_"))
        .to_lowercase()
        .replace(['-', '.'], "_")
}

/// A short, stable fingerprint of a name: FNV-1a over its bytes.
fn fingerprint(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

/// A name between quotes, with any quote inside it doubled.
fn quoted(name: &str, quote: char) -> String {
    let mut quoted = String::with_capacity(name.len() + 2);

    quoted.push(quote);
    for character in name.chars() {
        if character == quote {
            quoted.push(quote);
        }
        quoted.push(character);
    }
    quoted.push(quote);

    quoted
}

impl Suggestion {
    /// The index's name: the one Laravel would give it, `{table}_{columns}_index`.
    ///
    /// A name longer than 63 bytes is shortened to its beginning, a fingerprint of the
    /// whole name and `_index`, so that it fits every database and two long names that
    /// start alike still differ.
    pub(crate) fn name(&self) -> String {
        let name = conventional_name(&self.table, &self.columns);
        if name.len() <= NAME_LIMIT {
            return name;
        }

        let ending = format!("_{:08x}_index", fingerprint(&name));
        let mut cut = NAME_LIMIT - ending.len();
        while !name.is_char_boundary(cut) {
            cut -= 1;
        }

        format!("{}{ending}", name[..cut].trim_end_matches('_'))
    }

    /// The statement that creates the index, with names quoted by `quote`: `"` for
    /// PostgreSQL and SQLite, a backtick for MySQL and MariaDB.
    pub(crate) fn sql(&self, quote: char) -> String {
        let columns: Vec<String> = self
            .columns
            .iter()
            .map(|column| quoted(column, quote))
            .collect();

        format!(
            "create index {} on {} ({})",
            quoted(&self.name(), quote),
            quoted(&self.table, quote),
            columns.join(", ")
        )
    }

    /// The line that adds the index in a Laravel migration. The index is named only when
    /// the name Laravel would give it by itself is too long.
    pub(crate) fn migration(&self) -> String {
        let columns = match self.columns.as_slice() {
            [column] => format!("{column:?}"),
            columns => format!("{columns:?}"),
        };
        let name = self.name();
        let named = if name == conventional_name(&self.table, &self.columns) {
            String::new()
        } else {
            format!(".name({name:?})")
        };

        format!(
            "tx.schema().alter({:?}, |table| {{ table.index({columns}){named}; }}).await?;",
            self.table
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::advise::index::Role;

    fn suggestion(table: &str, columns: &[&str]) -> Suggestion {
        Suggestion {
            table: table.to_owned(),
            columns: columns.iter().map(|column| (*column).to_owned()).collect(),
            roles: columns.iter().map(|_| Role::Filter).collect(),
            extends: None,
            certain: true,
        }
    }

    #[test]
    fn the_name_is_the_one_laravel_gives() {
        assert_eq!(
            suggestion("orders", &["customer_id", "created_at"]).name(),
            "orders_customer_id_created_at_index"
        );
        assert_eq!(
            suggestion("orders", &["status"]).name(),
            "orders_status_index"
        );
        // Lowercase, with dots and dashes replaced.
        assert_eq!(
            suggestion("Order-Items", &["Product.ID"]).name(),
            "order_items_product_id_index"
        );
    }

    #[test]
    fn a_name_that_is_too_long_is_shortened_and_stays_unique() {
        let long = suggestion(
            "customer_subscription_invoice_line_items",
            &["subscription_plan_id", "billing_period_started_at"],
        );
        let other = suggestion(
            "customer_subscription_invoice_line_items",
            &["subscription_plan_id", "billing_period_ended_at"],
        );
        let name = long.name();

        assert!(conventional_name(&long.table, &long.columns).len() > 64);
        assert_eq!(name.len(), 63);
        assert!(name.starts_with("customer_subscription_invoice_line_items_subscri"));
        assert!(name.ends_with("_index"));
        assert_ne!(name, other.name());
        // The same suggestion always gets the same name.
        assert_eq!(name, long.name());

        // Exactly at the limit, the name is left alone.
        let fits = suggestion(&"t".repeat(50), &["column"]);
        assert_eq!(fits.name().len(), 63);
        assert_eq!(fits.name(), format!("{}_column_index", "t".repeat(50)));
        let over = suggestion(&"t".repeat(51), &["column"]);
        assert_eq!(over.name().len(), 63);
        assert_ne!(over.name(), format!("{}_column_index", "t".repeat(51)));
    }

    #[test]
    fn a_long_name_is_cut_between_characters() {
        // The cut would fall inside a letter of two bytes, so it moves back by one.
        let name = suggestion(&format!("a{}", "ü".repeat(40)), &["größe"]).name();

        assert_eq!(name.len(), 62);
        assert!(name.ends_with("_index"));
        assert!(name.starts_with("aüüü"));
    }

    #[test]
    fn the_sql_quotes_names_the_way_the_database_does() {
        let index = suggestion("orders", &["customer_id", "created_at"]);

        assert_eq!(
            index.sql('"'),
            r#"create index "orders_customer_id_created_at_index" on "orders" ("customer_id", "created_at")"#
        );
        assert_eq!(
            index.sql('`'),
            "create index `orders_customer_id_created_at_index` on `orders` (`customer_id`, `created_at`)"
        );
        // A quote inside a name is doubled.
        assert_eq!(
            suggestion("odd\"table", &["a`b"]).sql('"'),
            r#"create index "odd""table_a`b_index" on "odd""table" ("a`b")"#
        );
        assert_eq!(
            suggestion("odd\"table", &["a`b"]).sql('`'),
            "create index `odd\"table_a``b_index` on `odd\"table` (`a``b`)"
        );
    }

    #[test]
    fn the_migration_line_is_what_a_laravel_migration_takes() {
        assert_eq!(
            suggestion("orders", &["customer_id", "created_at"]).migration(),
            r#"tx.schema().alter("orders", |table| { table.index(["customer_id", "created_at"]); }).await?;"#
        );
        // One column is written without the list.
        assert_eq!(
            suggestion("orders", &["status"]).migration(),
            r#"tx.schema().alter("orders", |table| { table.index("status"); }).await?;"#
        );
    }

    #[test]
    fn the_migration_names_the_index_when_laravel_would_name_it_too_long() {
        let long = suggestion(
            "customer_subscription_invoice_line_items",
            &["subscription_plan_id", "billing_period_started_at"],
        );
        let line = long.migration();

        assert!(
            line.contains(r#"table.index(["subscription_plan_id", "billing_period_started_at"])"#)
        );
        assert!(line.contains(&format!(".name({:?});", long.name())));
    }
}
