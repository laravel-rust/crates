use std::path::PathBuf;
use std::time::Duration;

use laravel::console::{Console, command};
use laravel::task;

use crate::receiver::settings;
use crate::storage::Store;

/// What [`clear_stale_chunks`] deleted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cleared {
    /// The files that were deleted, in order.
    pub deleted: Vec<PathBuf>,
    /// The files that couldn't be deleted, each with what the operating system said.
    pub failed: Vec<(PathBuf, String)>,
    /// How many bytes the deleted files held together.
    pub bytes: u64,
}

/// Delete the chunks of uploads that were never finished, and finished files nobody collected.
///
/// An upload goes once it hasn't received a chunk for
/// [`clear_after`](crate::ChunkUploadConfig::clear_after), three hours unless you change it.
/// This is what the `uploads:clear` command and the scheduler run.
///
/// # Errors
///
/// Fails when [`disk`](crate::ChunkUploadConfig::disk) isn't a local disk.
pub async fn clear_stale_chunks() -> laravel::Result<Cleared> {
    clear_chunks_older_than(settings().clear_after).await
}

/// Delete the chunks of every upload that hasn't received one for `age`. `Duration::ZERO`
/// empties the chunk folder, uploads in progress included.
///
/// # Errors
///
/// Fails when [`disk`](crate::ChunkUploadConfig::disk) isn't a local disk.
pub async fn clear_chunks_older_than(age: Duration) -> laravel::Result<Cleared> {
    let store = Store::from_config(&settings())?;
    let swept = task::spawn_blocking(move || store.sweep(age)).await?;

    Ok(Cleared {
        deleted: swept.deleted,
        failed: swept.failed,
        bytes: swept.bytes,
    })
}

/// What the scheduler runs.
pub(crate) async fn scheduled() -> laravel::Result<()> {
    let cleared = clear_stale_chunks().await?;

    if !cleared.deleted.is_empty() || !cleared.failed.is_empty() {
        tracing::info!(
            deleted = cleared.deleted.len(),
            failed = cleared.failed.len(),
            bytes = cleared.bytes,
            "chunk upload: old chunks were cleared"
        );
    }

    Ok(())
}

/// Delete the chunks of uploads that were never finished.
///
/// An upload goes once it hasn't received a chunk for three hours (CHUNK_UPLOAD_CLEAR_AFTER),
/// and so does a finished file nobody collected. Add -v to list every deleted file.
#[command("uploads:clear")]
pub async fn clear(
    /// Delete what is older than this many minutes, instead of the configured age
    #[arg(long, value_name = "MINUTES")]
    older_than: Option<u64>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let config = settings();
    let age = older_than.map_or(config.clear_after, |minutes| {
        Duration::from_secs(minutes * 60)
    });
    let folder = Store::from_config(&config)?.root().to_path_buf();

    let cleared = clear_chunks_older_than(age).await?;

    if cleared.deleted.is_empty() && cleared.failed.is_empty() {
        console.info("Chunks: no old files");
        return Ok(0);
    }

    // The files go to standard output, one a line. Everything about them goes to standard error.
    if console.is_verbose() {
        console.info(format!(
            "Found {} in {}",
            files(cleared.deleted.len() + cleared.failed.len()),
            folder.display()
        ));
        for path in &cleared.deleted {
            console.line(
                path.strip_prefix(&folder)
                    .unwrap_or(path)
                    .display()
                    .to_string(),
            );
        }
    }
    for (path, reason) in &cleared.failed {
        console.error(format!(
            "Chunk not deleted: {} ({reason})",
            path.strip_prefix(&folder).unwrap_or(path).display()
        ));
    }

    let summary = format!(
        "Chunks: cleared {} ({})",
        files(cleared.deleted.len()),
        size(cleared.bytes)
    );
    if cleared.failed.is_empty() {
        console.success(summary);
        Ok(0)
    } else {
        console.warn(summary);
        Ok(1)
    }
}

fn files(count: usize) -> String {
    if count == 1 {
        "1 file".to_owned()
    } else {
        format!("{count} files")
    }
}

fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];

    if bytes < 1024 {
        return format!("{bytes} B");
    }

    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }

    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_sizes() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(1023), "1023 B");
        assert_eq!(size(1024), "1.0 KB");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(size(3 * 1024 * 1024 * 1024), "3.0 GB");
        assert_eq!(size(u64::MAX), "16777216.0 TB");
    }

    #[test]
    fn one_file_is_not_files() {
        assert_eq!(files(0), "0 files");
        assert_eq!(files(1), "1 file");
        assert_eq!(files(2), "2 files");
    }
}
