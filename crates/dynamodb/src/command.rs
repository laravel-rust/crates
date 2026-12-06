//! The `dynamodb:migrate` and `dynamodb:tables` commands.

use laravel::console::{Console, command};

use crate::client::DynamoDb;
use crate::schema::Schema;

/// Create the DynamoDB tables the application registered, as the tables of models.
///
/// Register a model's table with `config.section_mut::<DynamoDbConfig>().table::<Order>()` in
/// `with_config`. Tables that exist are left as they are.
#[command("dynamodb:migrate")]
pub async fn migrate(
    /// Drop the registered tables, with every item in them, and create them again
    #[arg(long)]
    fresh: bool,
    /// Drop tables in production without asking
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    let dynamodb = DynamoDb::require()?;
    let tables = dynamodb.config().tables().to_vec();
    if tables.is_empty() {
        console.warn(
            "No DynamoDB tables are registered. Add them in `with_config` with `config.section_mut::<DynamoDbConfig>().table::<YourModel>()`.",
        );
        return Ok(());
    }

    if fresh && laravel::config().app.env.is_production() && !force {
        let answer = console
            .confirm("The application is in production. Drop every registered DynamoDB table?")
            .default(false)
            .await?;
        if !answer {
            console.warn("Nothing was dropped.");
            return Ok(());
        }
    }

    for definition in &tables {
        let connection = dynamodb.connection(definition.connection)?;
        let name = connection.table_name(definition.name);

        if fresh && Schema::has_table(definition).await? {
            console.step(format!("Dropping {name}"));
            Schema::drop_table(definition).await?;
        }
        if Schema::create_table_if_missing(definition).await? {
            console.success(format!(
                "Created {name} on the {} connection.",
                connection.name()
            ));
        } else {
            console.info(format!("{name} exists already."));
        }
    }

    Ok(())
}

/// List the DynamoDB tables the application registered, and whether each exists.
#[command("dynamodb:tables")]
pub async fn tables(console: &mut Console) -> laravel::Result<()> {
    let dynamodb = DynamoDb::require()?;
    let mut rows = Vec::new();

    for definition in dynamodb.config().tables() {
        let connection = dynamodb.connection(definition.connection)?;
        let exists = Schema::has_table(definition).await?;
        let key = definition.key.names().join(", ");
        let indexes = definition
            .indexes
            .iter()
            .map(|index| index.name)
            .collect::<Vec<_>>()
            .join(", ");
        rows.push([
            connection.table_name(definition.name),
            connection.name().to_owned(),
            key,
            indexes,
            if exists { "yes" } else { "no" }.to_owned(),
        ]);
    }

    if rows.is_empty() {
        console.warn("No DynamoDB tables are registered.");
    } else {
        console.table(["Table", "Connection", "Key", "Indexes", "Exists"], rows);
    }

    Ok(())
}
