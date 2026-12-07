//! The `dusk:chrome-check` and `dusk:purge` commands.

use std::path::Path;
use std::time::Instant;

use laravel::console::{Console, command};

use crate::config::DuskConfig;

/// Check that Dusk can find Chrome and start it.
///
/// Prints where Chrome is and which version it is, after starting it the way the tests do.
#[command("dusk:chrome-check")]
pub async fn chrome_check(console: &mut Console) -> laravel::Result<()> {
    let config = laravel::config().section::<DuskConfig>().clone();
    let binary = crate::chrome::chrome_binary(&config)?;
    console.info(format!("Chrome is at {}.", binary.display()));

    let started = Instant::now();
    let version = crate::window::version(&binary, &config).await?;
    console.success(format!(
        "{version} started {} and answered in {:.1} seconds.",
        if config.headless {
            "without a window"
        } else {
            "with a window"
        },
        started.elapsed().as_secs_f64()
    ));

    Ok(())
}

/// Delete the screenshots, console logs and page sources that browser tests saved.
#[command("dusk:purge")]
pub async fn purge(console: &mut Console) -> laravel::Result<()> {
    let config = laravel::config().section::<DuskConfig>().clone();
    let base = laravel::config().app.base_path.clone();

    let mut deleted = 0;
    for directory in [
        &config.screenshots_path,
        &config.console_path,
        &config.source_path,
    ] {
        let directory = if directory.is_absolute() {
            directory.clone()
        } else {
            base.join(directory)
        };
        deleted += purge_directory(&directory)?;
    }

    console.success(format!(
        "Deleted {deleted} {} that browser tests saved.",
        if deleted == 1 { "file" } else { "files" }
    ));
    Ok(())
}

/// Delete what is in `directory`, but its `.gitignore`. Returns how many files went.
fn purge_directory(directory: &Path) -> std::io::Result<usize> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Ok(0);
    };

    let mut deleted = 0;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_name() == ".gitignore" {
            continue;
        }
        if entry.file_type()?.is_dir() {
            deleted += purge_directory(&path)?;
            let _ = std::fs::remove_dir(&path);
        } else {
            std::fs::remove_file(&path)?;
            deleted += 1;
        }
    }
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn purging_keeps_the_gitignore() {
        let directory =
            std::env::temp_dir().join(format!("laravel-dusk-purge-{}", std::process::id()));
        std::fs::create_dir_all(directory.join("checkout")).unwrap();
        std::fs::write(directory.join(".gitignore"), "*\n!.gitignore\n").unwrap();
        std::fs::write(directory.join("failure-a-0.png"), "png").unwrap();
        std::fs::write(directory.join("checkout/cart.png"), "png").unwrap();

        assert_eq!(purge_directory(&directory).unwrap(), 2);
        assert!(directory.join(".gitignore").exists());
        assert!(!directory.join("checkout").exists());
        assert_eq!(purge_directory(&directory.join("missing")).unwrap(), 0);

        std::fs::remove_dir_all(&directory).unwrap();
    }
}
