//! The processes that record, read back for the dashboard: who they are, where they run,
//! what each did and used, and whether the memory of one keeps growing.

use std::collections::HashMap;

use laravel::db::{self, col};
use laravel::time::Timestamp;

use super::read::Window;
use super::write::PROCESS;

/// How many instances a page lists at most.
const LISTED: u64 = 500;

/// An instance's row.
#[derive(Debug, Clone, db::FromRow)]
pub(crate) struct InstanceRow {
    pub(crate) id: i64,
    pub(crate) instance: String,
    pub(crate) role: Option<String>,
    pub(crate) cluster: Option<String>,
    pub(crate) namespace: Option<String>,
    pub(crate) pod: Option<String>,
    pub(crate) container: Option<String>,
    pub(crate) node: Option<String>,
    pub(crate) host: Option<String>,
    pub(crate) pid: Option<i64>,
    pub(crate) release: Option<String>,
    pub(crate) environment: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) cpus: Option<i64>,
    pub(crate) cpu_limit: Option<i64>,
    pub(crate) memory_limit: Option<i64>,
    pub(crate) started_at: Timestamp,
    pub(crate) seen_at: Timestamp,
}

const COLUMNS: [&str; 18] = [
    "id",
    "instance",
    "role",
    "cluster",
    "namespace",
    "pod",
    "container",
    "node",
    "host",
    "pid",
    "release",
    "environment",
    "version",
    "cpus",
    "cpu_limit",
    "memory_limit",
    "started_at",
    "seen_at",
];

fn moment(millis: i64) -> Timestamp {
    Timestamp::from_millisecond(millis).unwrap_or(Timestamp::UNIX_EPOCH)
}

/// The role of a process that runs and ends: a console command, one run of the scheduler
/// among them. It has a row, so that what it ran knows where it ran, and it is no instance
/// of its service: a scheduler alone starts one every minute, and one that has ended is
/// neither up nor silent.
pub(crate) const PASSING: &str = "command";

/// The instances of a service that were alive at some time in a window, the one heard from
/// last first: its servers and its queue workers, the processes that stay.
pub(crate) async fn alive(application: &str, window: &Window) -> laravel::Result<Vec<InstanceRow>> {
    db::table("observe_instances")
        .select(COLUMNS)
        .filter(
            col("application").eq(application)
                & (col("role").ne(PASSING) | col("role").is_null())
                & col("seen_at").ge(moment(window.from))
                & col("started_at").le(moment(window.to)),
        )
        .order_by(col("seen_at").desc())
        .order_by(col("id").desc())
        .limit(LISTED)
        .get()
        .await
}

/// Every process of a service there is a row for, to settle a search by where something
/// ran: the processes that stay, and the newest of those that ran and ended. The two are
/// read apart, because a scheduler's runs would otherwise push the pods of last week out
/// of what is read.
pub(crate) async fn known(application: &str) -> laravel::Result<Vec<InstanceRow>> {
    let mut rows: Vec<InstanceRow> = db::table("observe_instances")
        .select(COLUMNS)
        .filter(
            col("application").eq(application) & (col("role").ne(PASSING) | col("role").is_null()),
        )
        .order_by(col("seen_at").desc())
        .limit(LISTED * 4)
        .get()
        .await?;

    rows.extend(
        db::table("observe_instances")
            .select(COLUMNS)
            .filter(col("application").eq(application) & col("role").eq(PASSING))
            .order_by(col("seen_at").desc())
            .limit(LISTED * 4)
            .get::<InstanceRow>()
            .await?,
    );

    Ok(rows)
}

/// One process of a service, by the name it records under.
pub(crate) async fn named(
    application: &str,
    instance: &str,
) -> laravel::Result<Option<InstanceRow>> {
    db::table("observe_instances")
        .select(COLUMNS)
        .filter(col("application").eq(application) & col("instance").eq(instance))
        .first()
        .await
}

/// How many of a service's processes keep taking more memory in a window.
pub(crate) async fn growing(application: &str, window: &Window) -> laravel::Result<usize> {
    let rows = alive(application, window).await?;
    let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
    let readings = memory(&ids, window).await?;

    Ok(rows
        .iter()
        .filter(|row| {
            let limit = row.memory_limit.and_then(|limit| u64::try_from(limit).ok());

            readings
                .get(&row.id)
                .is_some_and(|readings| growth(readings, limit).is_some())
        })
        .count())
}

/// What an instance ran of one kind, or used, in a window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Total {
    pub(crate) count: u64,
    pub(crate) failed: u64,
    pub(crate) client_errors: u64,
    pub(crate) duration_sum: u64,
    /// Processor time, in microseconds.
    pub(crate) cpu: u64,
    /// The most memory of its own held at once, in bytes.
    pub(crate) memory: u64,
    /// The most that was resident at once, in bytes: its own memory and the files it mapped.
    pub(crate) resident: u64,
    /// The minutes there are figures for.
    pub(crate) minutes: u64,
}

fn unsigned(value: Option<i64>) -> u64 {
    value
        .and_then(|value| u64::try_from(value).ok())
        .unwrap_or_default()
}

/// What each instance ran and used in a window, by instance and kind. The kind `process`
/// holds the processor time and the memory.
pub(crate) async fn totals(
    ids: &[i64],
    window: &Window,
) -> laravel::Result<HashMap<(i64, String), Total>> {
    let mut found = HashMap::new();
    let (first, last) = (window.first_second(), window.last_second());

    for chunk in ids.chunks(200) {
        #[expect(clippy::type_complexity)]
        let rows: Vec<(
            i64,
            String,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            i64,
        )> = db::table("observe_instance_rollups")
            .select((
                col("instance_id"),
                col("kind"),
                col("count").sum(),
                col("failed").sum(),
                col("client_errors").sum(),
                col("duration_sum").sum(),
                col("cpu").sum(),
                col("memory").max(),
                col("resident").max(),
                col("id").count(),
            ))
            .filter(
                col("instance_id").is_in(chunk.to_vec())
                    & col("bucket").ge(first)
                    & col("bucket").le(last),
            )
            .group_by(["instance_id", "kind"])
            .get()
            .await?;

        for (
            id,
            kind,
            count,
            failed,
            client_errors,
            duration_sum,
            cpu,
            memory,
            resident,
            minutes,
        ) in rows
        {
            found.insert(
                (id, kind),
                Total {
                    count: unsigned(count),
                    failed: unsigned(failed),
                    client_errors: unsigned(client_errors),
                    duration_sum: unsigned(duration_sum),
                    cpu: unsigned(cpu),
                    memory: unsigned(memory),
                    resident: unsigned(resident),
                    minutes: unsigned(Some(minutes)),
                },
            );
        }
    }

    Ok(found)
}

/// The memory each instance held at the start of every slot of a window: the second, and
/// the bytes. One reading per slot is what a trend is read from, and it keeps a month of
/// minutes from being fetched.
pub(crate) async fn memory(
    ids: &[i64],
    window: &Window,
) -> laravel::Result<HashMap<i64, Vec<(i64, u64)>>> {
    let mut found: HashMap<i64, Vec<(i64, u64)>> = HashMap::new();
    let (first, last) = (window.first_second(), window.last_second());
    let slot = window.slot.max(60);

    for chunk in ids.chunks(200) {
        let on_a_slot: db::Condition = db::raw!("bucket % {slot} = 0").into();
        let rows: Vec<(i64, i64, i64)> = db::table("observe_instance_rollups")
            .select(["instance_id", "bucket", "memory"])
            .filter(
                col("instance_id").is_in(chunk.to_vec())
                    & col("kind").eq(PROCESS)
                    & col("bucket").ge(first)
                    & col("bucket").le(last)
                    & on_a_slot,
            )
            .order_by(col("bucket").asc())
            .get()
            .await?;

        for (id, second, bytes) in rows {
            if let Ok(bytes) = u64::try_from(bytes)
                && bytes > 0
            {
                found.entry(id).or_default().push((second, bytes));
            }
        }
    }

    Ok(found)
}

/// Memory that keeps growing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Growth {
    /// Bytes gained per hour, along the line through the readings.
    pub(crate) per_hour: f64,
    /// Where that line starts and ends, in bytes.
    pub(crate) from: f64,
    pub(crate) to: f64,
    /// How long the readings span, in seconds.
    pub(crate) over: i64,
    /// How many hours until the line reaches the limit, when there is one above it.
    pub(crate) hours_left: Option<f64>,
}

/// How few readings say nothing, and how short a stretch: thirty readings a minute apart
/// span twenty-nine minutes.
const READINGS: usize = 30;
const STRETCH: i64 = 29 * 60;

/// How well the readings have to follow a line and how much they have to gain along it for
/// growth to count as steady, and how much of what was held at the most may be given back
/// before the memory counts as used and returned.
const FIT: f64 = 0.8;
const GAIN: f64 = 0.10;
const GAIN_BYTES: f64 = 8.0 * 1_048_576.0;
const GIVEN_BACK: f64 = 0.05;

/// The line through some readings by least squares: its slope per second, its value at the
/// first reading, and how well the readings follow it (1 is exactly).
#[expect(clippy::cast_precision_loss)]
fn line(readings: &[(i64, u64)]) -> Option<(f64, f64, f64)> {
    let first = readings.first()?.0;
    let count = readings.len() as f64;
    let (mut sum_x, mut sum_y) = (0.0, 0.0);

    for (second, bytes) in readings {
        sum_x += (second - first) as f64;
        sum_y += *bytes as f64;
    }

    let (mean_x, mean_y) = (sum_x / count, sum_y / count);
    let (mut spread_x, mut spread_y, mut together) = (0.0, 0.0, 0.0);

    for (second, bytes) in readings {
        let (x, y) = ((second - first) as f64 - mean_x, *bytes as f64 - mean_y);

        spread_x += x * x;
        spread_y += y * y;
        together += x * y;
    }

    if spread_x <= 0.0 {
        return None;
    }

    let slope = together / spread_x;
    let fit = if spread_y <= 0.0 {
        0.0
    } else {
        (together * together) / (spread_x * spread_y)
    };

    Some((slope, mean_y - slope * mean_x, fit))
}

/// Whether an instance's memory keeps growing: nothing of it is given back in the window,
/// and it climbs along a line to the window's end, gaining a tenth and eight megabytes at
/// least. Memory that fills up after a start and then stays level, or that is given back
/// every so often, is not that.
///
/// A process takes what it needs when it starts, often in one step, and a step is no line.
/// So the readings are looked at whole, then from their largest step on, then without their
/// first quarter and without their first half, and the stretch that follows a line best is
/// the one that is told: a leak behind a start is found, and its rate is the leak's and not
/// the start's.
#[expect(clippy::cast_precision_loss)]
pub(crate) fn growth(readings: &[(i64, u64)], limit: Option<u64>) -> Option<Growth> {
    let (first, last) = (readings.first()?, readings.last()?);

    if readings.len() < READINGS || last.0 - first.0 < STRETCH {
        return None;
    }

    // Memory that comes back down was in use, not lost.
    let mut top = 0_u64;

    for (_, bytes) in readings {
        top = top.max(*bytes);

        if (*bytes as f64) < top as f64 * (1.0 - GIVEN_BACK) {
            return None;
        }
    }

    // The largest step from one reading to the next, when it is a large part of all the
    // window gained: what comes after it is the process at work.
    let lowest = readings.iter().map(|(_, bytes)| *bytes).min().unwrap_or(0);
    let step = readings
        .windows(2)
        .enumerate()
        .map(|(index, pair)| (index + 1, pair[1].1.saturating_sub(pair[0].1)))
        .max_by_key(|(_, gained)| *gained)
        .filter(|(_, gained)| {
            *gained as f64 >= GAIN_BYTES && *gained as f64 >= (top - lowest) as f64 * 0.2
        })
        .map(|(index, _)| index);
    let mut best: Option<(f64, Growth)> = None;
    let mut tried = Vec::with_capacity(4);

    for from in [
        Some(0),
        step,
        Some(readings.len() / 4),
        Some(readings.len() / 2),
    ]
    .into_iter()
    .flatten()
    {
        if tried.contains(&from) {
            continue;
        }

        tried.push(from);

        let Some((fit, found)) = climb(&readings[from..], limit) else {
            continue;
        };

        // A longer stretch says more: a shorter one has to follow its line clearly better.
        if best.as_ref().is_none_or(|(known, _)| fit > known + 0.02) {
            best = Some((fit, found));
        }
    }

    best.map(|(_, found)| found)
}

/// A stretch of readings that climbs along a line to its end, with how well it follows it.
#[expect(clippy::cast_precision_loss)]
fn climb(readings: &[(i64, u64)], limit: Option<u64>) -> Option<(f64, Growth)> {
    let (first, last) = (readings.first()?, readings.last()?);
    let over = last.0 - first.0;

    if readings.len() < READINGS || over < STRETCH {
        return None;
    }

    let (slope, start, fit) = line(readings)?;
    let end = start + slope * over as f64;
    let (_, later) = readings.split_at(readings.len() / 2);
    let later_slope = line(later).map_or(0.0, |(slope, _, _)| slope);

    if slope <= 0.0
        || fit < FIT
        || end - start < GAIN_BYTES
        || end - start < start.max(1.0) * GAIN
        || later_slope < slope * 0.25
    {
        return None;
    }

    let newest = last.1 as f64;
    let hours_left = limit
        .map(|limit| limit as f64)
        .filter(|limit| *limit > newest)
        .map(|limit| (limit - newest) / slope / 3_600.0);

    Some((
        fit,
        Growth {
            per_hour: slope * 3_600.0,
            from: start,
            to: end,
            over,
            hours_left,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_048_576;

    fn every_minute(bytes: impl Fn(i64) -> u64, minutes: i64) -> Vec<(i64, u64)> {
        (0..minutes)
            .map(|minute| (minute * 60, bytes(minute)))
            .collect()
    }

    #[test]
    fn memory_that_climbs_steadily_is_growth_with_a_rate_and_a_time_left() {
        // 100 MB, a megabyte more every minute, with a little noise.
        let readings = every_minute(
            |minute| 100 * MB + minute.unsigned_abs() * MB + (minute.unsigned_abs() % 3) * 200_000,
            60,
        );
        let found = growth(&readings, Some(512 * MB)).expect("growth");

        assert!((found.per_hour / MB as f64 - 60.0).abs() < 1.0, "{found:?}");
        assert!((found.from / MB as f64 - 100.0).abs() < 1.0, "{found:?}");
        assert_eq!(found.over, 59 * 60);
        // About 353 MB to go at 60 MB an hour.
        assert!(
            found
                .hours_left
                .is_some_and(|hours| (hours - 5.9).abs() < 0.2),
            "{found:?}"
        );
        assert_eq!(
            growth(&readings, None).and_then(|found| found.hours_left),
            None
        );
    }

    #[test]
    fn memory_that_fills_up_and_stays_level_is_not_growth() {
        // A start: up to 300 MB in ten minutes, then level.
        let warm = every_minute(
            |minute| 100 * MB + minute.min(10).unsigned_abs() * 20 * MB,
            60,
        );
        assert_eq!(growth(&warm, None), None);

        let level = every_minute(
            |minute| 200 * MB + (minute.unsigned_abs() % 5) * 100_000,
            120,
        );
        assert_eq!(growth(&level, None), None);
    }

    #[test]
    fn memory_that_is_given_back_is_not_growth() {
        // Up for twenty minutes, then back down, again and again.
        let saw = every_minute(
            |minute| 100 * MB + (minute.unsigned_abs() % 20) * 5 * MB,
            120,
        );
        assert_eq!(growth(&saw, None), None);

        // Up for most of the window, and released at its end.
        let released = every_minute(
            |minute| {
                if minute < 55 {
                    100 * MB + minute.unsigned_abs() * MB
                } else {
                    100 * MB
                }
            },
            60,
        );
        assert_eq!(growth(&released, None), None);
    }

    #[test]
    fn a_leak_behind_a_start_is_found_with_its_own_rate() {
        // 60 MB for three minutes, 380 MB from the fourth, as a process takes what it needs
        // at once, and three megabytes more every minute after that.
        let readings = every_minute(
            |minute| {
                if minute < 3 {
                    60 * MB
                } else {
                    380 * MB + (minute.unsigned_abs() - 3) * 3 * MB
                }
            },
            60,
        );
        let found = growth(&readings, Some(1_024 * MB)).expect("growth");

        // The leak's rate, not the start's: 180 MB an hour.
        assert!(
            (found.per_hour / MB as f64 - 180.0).abs() < 4.0,
            "{found:?}"
        );
        assert!((found.from / MB as f64 - 380.0).abs() < 1.0, "{found:?}");
        assert!(found.over < 59 * 60, "{found:?}");
        assert!(
            found
                .hours_left
                .is_some_and(|hours| (hours - 2.6).abs() < 0.2),
            "{found:?}"
        );

        // It is found as soon as there is half an hour of it behind the start.
        let early = every_minute(
            |minute| {
                if minute < 2 {
                    60 * MB
                } else {
                    380 * MB + (minute.unsigned_abs() - 2) * 3 * MB
                }
            },
            33,
        );
        let found = growth(&early, None).expect("growth");
        assert!(
            (found.per_hour / MB as f64 - 180.0).abs() < 4.0,
            "{found:?}"
        );

        // The same start with nothing after it is no growth.
        let started = every_minute(|minute| if minute < 3 { 60 * MB } else { 380 * MB }, 60);
        assert_eq!(growth(&started, None), None);

        // A climb that follows a release is use that comes and goes, however long it is.
        let refilling = every_minute(
            |minute| {
                if minute < 20 {
                    200 * MB + minute.unsigned_abs() * 4 * MB
                } else {
                    150 * MB + (minute.unsigned_abs() - 20) * 4 * MB
                }
            },
            60,
        );
        assert_eq!(growth(&refilling, None), None);
    }

    #[test]
    fn a_small_gain_or_a_short_stretch_says_nothing() {
        // Two megabytes in an hour.
        let small = every_minute(|minute| 100 * MB + minute.unsigned_abs() * 35_000, 60);
        assert_eq!(growth(&small, None), None);

        // A steep climb, but only for twenty minutes.
        let short = every_minute(|minute| 100 * MB + minute.unsigned_abs() * 5 * MB, 20);
        assert_eq!(growth(&short, None), None);
        assert_eq!(growth(&[], None), None);
    }
}
