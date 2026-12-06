//! The `bugsnag:deploy` command.

use laravel::console::{Console, command};

use crate::client::{Bugsnag, BuildInfo};
use crate::error::Error;

/// Notify Bugsnag of a build.
///
/// Run it from your deploy script, once per release. Bugsnag ties the build to the
/// application's version, BUGSNAG_APP_VERSION, and to its release stage.
#[command("bugsnag:deploy")]
pub async fn deploy(
    /// The URL of the repository the code is in
    #[arg(long, value_name = "URL")]
    repository: Option<String>,
    /// The commit that was built
    #[arg(long, value_name = "COMMIT")]
    revision: Option<String>,
    /// Where the repository is hosted, when its URL doesn't say: github, gitlab, bitbucket, ...
    #[arg(long, value_name = "NAME")]
    provider: Option<String>,
    /// Who or what made the build. Defaults to the user running the command
    #[arg(long, value_name = "NAME")]
    builder: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    let client = Bugsnag::current().ok_or(Error::NotRegistered)?;

    if repository.is_some() != revision.is_some() {
        console.warn("Bugsnag links a build to source code only when --repository and --revision are both given.");
    }

    let mut build = BuildInfo::new();
    build.repository = repository;
    build.revision = revision;
    build.provider = provider;
    build.builder = builder;

    client.build(build).await?;

    console.success(format!(
        "Notified Bugsnag of the build of version {} for the {} release stage.",
        client.config().app_version.as_deref().unwrap_or_default(),
        client.release_stage(),
    ));

    Ok(())
}
