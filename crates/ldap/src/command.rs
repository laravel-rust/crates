//! The `ldap:test` and `ldap:rootdse` commands.

use std::time::Instant;

use laravel::console::{Console, command};

use crate::connection::{Connection, Ldap};
use crate::error::Error;

/// Test the application's LDAP connections: connect and bind as each one's account.
#[command("ldap:test")]
pub async fn test(
    /// The connection to test. Every connection is tested when it is left out
    connection: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let connections = connections(connection.as_deref())?;

    let mut rows = Vec::new();
    let mut failed = false;
    for connection in connections {
        console.info(format!(
            "Testing LDAP connection [{}]...",
            connection.name()
        ));

        // A fresh connection, so the test says something about now.
        connection.disconnect().await;
        let started = Instant::now();
        let result = connection.connect().await;
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;

        let (successful, message) = match result {
            Ok(()) => ("✔ Yes", "Successfully connected.".to_owned()),
            Err(error) => {
                failed = true;
                ("✘ No", error.to_string())
            }
        };
        rows.push([
            connection.name().to_owned(),
            successful.to_owned(),
            connection
                .config()
                .username
                .clone()
                .unwrap_or_else(|| "(anonymous)".to_owned()),
            message,
            format!("{elapsed:.2}ms"),
        ]);
    }

    console.table(
        [
            "Connection",
            "Successful",
            "Username",
            "Message",
            "Response Time",
        ],
        rows,
    );

    Ok(u8::from(failed))
}

/// Show the root DSE of an LDAP connection: what the server says about itself.
#[command("ldap:rootdse")]
pub async fn root_dse(
    /// The connection to ask. The default connection when it is left out
    connection: Option<String>,
    /// The attributes to show, separated by commas. Every attribute when it is left out
    #[arg(long, value_name = "NAMES")]
    attributes: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    let connection = connections(connection.as_deref())?
        .into_iter()
        .next()
        .ok_or_else(|| Error::UnknownConnection("default".to_owned()))?;
    let entry = connection.root_dse().await?;

    let wanted: Option<Vec<String>> = attributes.map(|names| {
        names
            .split(',')
            .map(|name| name.trim().to_lowercase())
            .filter(|name| !name.is_empty())
            .collect()
    });

    let rows: Vec<[String; 2]> = entry
        .attribute_names()
        .into_iter()
        .filter(|name| {
            wanted
                .as_ref()
                .is_none_or(|wanted| wanted.contains(&name.to_lowercase()))
        })
        .map(|name| [name.to_owned(), entry.values(name).join("\n")])
        .collect();

    console.table(["Attribute", "Values"], rows);
    Ok(())
}

/// The connection with this name, or every connection when there is no name. For one
/// connection of `ldap:rootdse`, the default one comes first.
fn connections(name: Option<&str>) -> Result<Vec<Connection>, Error> {
    let ldap = Ldap::current().ok_or(Error::NotRegistered)?;

    Ok(match name {
        Some(name) => vec![ldap.connection(name)?],
        None => {
            let mut connections = vec![ldap.default_connection()?];
            connections.extend(
                ldap.connections()
                    .into_iter()
                    .filter(|connection| connection.name() != ldap.config().default),
            );
            connections
        }
    })
}
