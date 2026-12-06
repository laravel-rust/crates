use std::time::{Duration, Instant};

use laravel::console::{Console, command};
use laravel::task;
use laravel::time::ToSpan;
use laravel::time::tz::TimeZone;

use crate::filters::Filters;
use crate::layer::Tailing;
use crate::printer::{Detail, render};
use crate::record::Record;
use crate::watch::Watch;
use crate::{Error, PailConfig};

/// How often the command looks for new messages.
const LOOK_EVERY_MILLISECONDS: i64 = 100;

/// How often the command tells the application that it is still there.
const BEAT_EVERY: Duration = Duration::from_secs(1);

/// Tail the application's logs.
///
/// Shows every message the application logs from now on, whatever channel it writes them to.
/// Add -v for each message's fields, and -vv for its place in the source and its spans.
#[command("pail", long_running)]
pub async fn pail(
    /// Show only messages with this text anywhere: in the message, its fields or its origin
    #[arg(long, value_name = "TEXT")]
    filter: Option<String>,
    /// Show only messages with this text in the message itself
    #[arg(long, value_name = "TEXT")]
    message: Option<String>,
    /// Show only messages of this level: error, warn, info, debug or trace
    #[arg(long, value_name = "LEVEL")]
    level: Option<String>,
    /// Show only messages logged for the signed-in user with this ID
    #[arg(long, value_name = "ID")]
    auth: Option<String>,
    /// The same as --auth
    #[arg(long, value_name = "ID")]
    user: Option<String>,
    /// Stop after this many seconds
    #[arg(long, value_name = "SECONDS", default_value_t = 3600)]
    timeout: u64,
    console: &mut Console,
) -> laravel::Result<u8> {
    let filters = Filters::new(filter, message, level.as_deref(), auth.or(user))?;

    let directory = {
        let config = laravel::config();

        if !config.get::<PailConfig>().is_some_and(|pail| pail.enabled) {
            return Err(Error::Disabled.into());
        }

        config.app.storage_path("pail")
    };

    // Laravel keeps time in UTC. A person reading a terminal thinks in the time on their wall.
    let zone = TimeZone::system();

    let detail = if console.is_very_verbose() {
        Detail::VeryVerbose
    } else if console.is_verbose() {
        Detail::Verbose
    } else {
        Detail::Normal
    };

    let shutdown = console.trap_shutdown()?;
    let _tailing = Tailing::start();
    let mut watch = Watch::create(&directory).map_err(|error| Error::Directory {
        directory: directory.display().to_string(),
        reason: error.to_string(),
    })?;

    console.info("Tailing application logs. Press Ctrl+C to exit.");
    if detail == Detail::Normal {
        console.info("Use -v to see each message's fields, and -vv for its source and spans.");
    }

    let deadline = Instant::now() + Duration::from_secs(timeout);
    let mut last_beat = Instant::now();

    loop {
        for line in watch.read()? {
            // A line that isn't a record is one this version doesn't understand. Skip it.
            let Ok(record) = serde_json::from_str::<Record>(&line) else {
                continue;
            };

            if filters.accepts(&record) {
                for line in render(&record, detail, &zone) {
                    console.markup(line);
                }
            }
        }

        if last_beat.elapsed() >= BEAT_EVERY {
            watch.beat()?;
            last_beat = Instant::now();
        }

        if shutdown.is_requested() || Instant::now() >= deadline {
            break;
        }

        task::select! {
            () = task::sleep(LOOK_EVERY_MILLISECONDS.milliseconds()) => {}
            () = shutdown.wait() => break,
        }
    }

    Ok(0)
}
