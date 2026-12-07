//! `module:publish-stubs`: copy the stubs into the application to change what generators write.

use laravel::console::{Console, command};

use super::{Setup, fail};
use crate::scaffold::stub::STUBS;
use crate::scaffold::{relative, write};

/// Copy the generators' stubs into the application.
///
/// `module:make` and the generators use a copy there in place of their own.
#[command("module:publish-stubs")]
pub async fn publish_stubs(
    /// Replace copies that exist.
    #[arg(long, short)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let setup = match Setup::load() {
        Ok(setup) => setup,
        Err(error) => return Ok(fail(console, &error)),
    };

    let mut copied = 0;
    let mut kept = 0;
    for (name, contents) in STUBS {
        let path = setup.config.stubs_path.join(name);
        if path.exists() && !force {
            kept += 1;
            continue;
        }
        if let Err(error) = write(&path, contents) {
            return Ok(fail(console, &error));
        }
        copied += 1;
    }

    let directory = relative(&setup.config.stubs_path, &setup.base);
    console.success(format!("Copied {copied} stubs to {directory}."));
    if kept > 0 {
        console.info(format!(
            "Kept {kept} stubs that were there already. Pass --force to replace them."
        ));
    }

    Ok(0)
}
