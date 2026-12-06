//! The `rollbar:deploy` command.

use laravel::console::{Console, command};

use crate::client::Rollbar;
use crate::delivery::{Deploy, DeployStatus};
use crate::error::Error;

/// Notify Rollbar of a deploy.
///
/// Run it from your deploy script. Rollbar shows the deploy in the environment's deploy list
/// and tells which deploy an item first appeared after.
#[command("rollbar:deploy")]
pub async fn deploy(
    /// The revision that was deployed, such as a git SHA. Defaults to ROLLBAR_CODE_VERSION
    #[arg(long, value_name = "REVISION")]
    revision: Option<String>,
    /// The environment it was deployed to. Defaults to the application's
    #[arg(long, value_name = "NAME")]
    environment: Option<String>,
    /// What the deploy is about
    #[arg(long, value_name = "TEXT")]
    comment: Option<String>,
    /// The Rollbar user who deployed
    #[arg(long, value_name = "NAME")]
    rollbar_username: Option<String>,
    /// The user on the machine who deployed. Defaults to the user running the command
    #[arg(long, value_name = "NAME")]
    local_username: Option<String>,
    /// How the deploy went: started, succeeded, failed or timed_out
    #[arg(long, value_name = "STATUS")]
    status: Option<DeployStatus>,
    console: &mut Console,
) -> laravel::Result<()> {
    let client = Rollbar::current().ok_or(Error::NotRegistered)?;

    let mut deploy = Deploy::new();
    deploy.revision = revision;
    deploy.environment = environment;
    deploy.comment = comment;
    deploy.rollbar_username = rollbar_username;
    deploy.local_username = local_username;
    deploy.status = status;

    let revision = deploy
        .revision
        .clone()
        .or_else(|| client.config().code_version.clone())
        .unwrap_or_default();
    let environment = deploy
        .environment
        .clone()
        .unwrap_or_else(|| client.environment().to_owned());

    let id = client.deploy(deploy).await?;

    match id {
        Some(id) => console.success(format!(
            "Notified Rollbar of the deploy of {revision} to {environment}, deploy {id}."
        )),
        None => console.success(format!(
            "Notified Rollbar of the deploy of {revision} to {environment}."
        )),
    }

    Ok(())
}
