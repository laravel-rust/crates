//! Reading the values a field is compared with: numbers, durations, dates and times, levels.

use super::Context;

const SECOND: f64 = 1_000.0;
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// A number: `500`, `-1`, `2.5`.
pub(crate) fn number(text: &str) -> Option<f64> {
    let text = text.trim();

    if text.is_empty() || !text.bytes().any(|byte| byte.is_ascii_digit()) {
        return None;
    }

    text.parse::<f64>().ok().filter(|value| value.is_finite())
}

/// A class of HTTP statuses, `5xx`: from its first status to the first of the next class.
pub(crate) fn status_class(text: &str) -> Option<(f64, f64)> {
    let lower = text.trim().to_ascii_lowercase();
    let bytes = lower.as_bytes();

    if bytes.len() == 3 && (b'1'..=b'9').contains(&bytes[0]) && &bytes[1..] == b"xx" {
        let first = f64::from(bytes[0] - b'0') * 100.0;
        return Some((first, first + 100.0));
    }

    None
}

/// A duration, in microseconds, and how much one step of its last digit is: `200ms`, `1.5s`,
/// `90us`, `2m`, `1h`. A number alone is milliseconds.
pub(crate) fn duration(text: &str) -> Option<(f64, f64)> {
    let text = text.trim();
    let split = text
        .char_indices()
        .find(|(index, character)| {
            !(character.is_ascii_digit() || *character == '.' || (*index == 0 && *character == '-'))
        })
        .map_or(text.len(), |(index, _)| index);
    let (figure, unit) = text.split_at(split);
    let value = number(figure)?;
    let unit = unit.trim().to_lowercase();
    let scale = match unit.as_str() {
        "" | "ms" | "msec" | "millisecond" | "milliseconds" => SECOND,
        "us" | "µs" | "μs" | "microsecond" | "microseconds" => 1.0,
        "s" | "sec" | "secs" | "second" | "seconds" => SECOND * SECOND,
        "m" | "min" | "mins" | "minute" | "minutes" => 60.0 * SECOND * SECOND,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3_600.0 * SECOND * SECOND,
        "d" | "day" | "days" => 86_400.0 * SECOND * SECOND,
        _ => return None,
    };
    let decimals = figure
        .split_once('.')
        .map_or(0, |(_, fraction)| fraction.len());
    let step = scale / 10_f64.powi(i32::try_from(decimals).unwrap_or(0));

    Some(((value * scale).round(), step.max(1.0)))
}

/// A level's number, as the log table keeps it: `error` is 1, `trace` is 5.
pub(crate) fn level(text: &str) -> Option<i64> {
    match text.trim().to_ascii_lowercase().as_str() {
        "error" | "err" => Some(1),
        "warn" | "warning" => Some(2),
        "info" => Some(3),
        "debug" => Some(4),
        "trace" => Some(5),
        _ => None,
    }
}

/// `true` or `false`, and their usual spellings.
pub(crate) fn boolean(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" => Some(true),
        "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

/// A moment, in milliseconds since the epoch, and the end of the stretch it names: a whole
/// day for a date, a minute for a time to the minute. Dates and times without a zone are in
/// the reader's own zone.
///
/// - `now`, `now-15m`, `now-2h`, `now-7d`, `now-1w`, `now+30s`
/// - `2026-12-15`, `2026-12-15 10:30`, `2026-12-15T10:30:15`, `2026-12-15T10:30:15.250Z`,
///   `2026-12-15T10:30+04:00`
/// - `10:30`, today
pub(crate) fn moment(text: &str, context: Context) -> Option<(i64, i64)> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();

    if let Some(rest) = lower.strip_prefix("now") {
        let at = context.now + relative(rest)?;
        return Some((at, at + 1));
    }

    let offset = i64::from(context.offset_minutes) * MINUTE;

    // A time alone: today, in the reader's zone.
    if let Some((time, step)) = clock(text) {
        let today = (context.now + offset).div_euclid(DAY) * DAY;
        let at = today + time - offset;
        return Some((at, at + step));
    }

    let (date, rest) = text.split_at(text.len().min(10));
    let day = calendar_day(date)?;

    if rest.is_empty() {
        let at = day * DAY - offset;
        return Some((at, at + DAY));
    }

    let rest = rest
        .strip_prefix('T')
        .or_else(|| rest.strip_prefix('t'))
        .or_else(|| rest.strip_prefix(' '))?;
    let (time, zone) = split_zone(rest);
    let (time, step) = clock(time)?;
    let zone = match zone {
        Some(zone) => zone_offset(zone)?,
        None => offset,
    };
    let at = day * DAY + time - zone;

    Some((at, at + step))
}

/// `-15m`, `+2h`, or nothing, in milliseconds. Several may follow each other: `-1d+2h`.
fn relative(text: &str) -> Option<i64> {
    let mut total = 0;
    let mut rest = text.trim();

    while !rest.is_empty() {
        let sign = match rest.as_bytes()[0] {
            b'-' => -1,
            b'+' => 1,
            _ => return None,
        };
        rest = &rest[1..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();

        if digits == 0 {
            return None;
        }

        let amount: i64 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        let unit = rest.chars().next()?;
        let size = match unit {
            's' => 1_000,
            'm' => MINUTE,
            'h' => HOUR,
            'd' => DAY,
            'w' => 7 * DAY,
            _ => return None,
        };
        rest = &rest[unit.len_utf8()..];
        total += sign * amount.checked_mul(size)?;
    }

    Some(total)
}

/// `HH:MM`, `HH:MM:SS` or `HH:MM:SS.fff`: milliseconds into the day, and how long the stretch
/// it names lasts.
fn clock(text: &str) -> Option<(i64, i64)> {
    let mut parts = text.split(':');
    let hours = two_digits(parts.next()?)?;
    let minutes = two_digits(parts.next()?)?;
    let (seconds, millis, step) = match parts.next() {
        None => (0, 0, MINUTE),
        Some(seconds) => {
            let (whole, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
            let whole = two_digits(whole)?;

            if fraction.is_empty() {
                (whole, 0, 1_000)
            } else {
                if fraction.len() > 9 || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }

                let digits: String = fraction.chars().chain("000".chars()).take(3).collect();
                (whole, digits.parse().ok()?, 1)
            }
        }
    };

    if parts.next().is_some() || hours > 23 || minutes > 59 || seconds > 59 {
        return None;
    }

    Some((
        hours * HOUR + minutes * MINUTE + seconds * 1_000 + millis,
        step,
    ))
}

fn two_digits(text: &str) -> Option<i64> {
    (text.len() == 2 && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// A time and the zone written after it, if one is: `10:30Z`, `10:30+04:00`.
fn split_zone(text: &str) -> (&str, Option<&str>) {
    if let Some(time) = text.strip_suffix('Z').or_else(|| text.strip_suffix('z')) {
        return (time, Some("Z"));
    }

    match text.rfind(['+', '-']) {
        Some(index) if index > 0 => (&text[..index], Some(&text[index..])),
        _ => (text, None),
    }
}

/// `Z`, `+04:00`, `-0530`: milliseconds east of UTC.
fn zone_offset(zone: &str) -> Option<i64> {
    if zone == "Z" {
        return Some(0);
    }

    let sign = if zone.starts_with('-') { -1 } else { 1 };
    let digits: String = zone[1..]
        .chars()
        .filter(|character| *character != ':')
        .collect();

    if digits.len() != 4 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    let hours: i64 = digits[..2].parse().ok()?;
    let minutes: i64 = digits[2..].parse().ok()?;

    (hours <= 14 && minutes <= 59).then_some(sign * (hours * HOUR + minutes * MINUTE))
}

/// `YYYY-MM-DD`, as days since the epoch.
fn calendar_day(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();

    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }

    let year: i64 = text[..4].parse().ok()?;
    let month: i64 = text[5..7].parse().ok()?;
    let day: i64 = text[8..].parse().ok()?;

    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }

    Some(days_from_civil(year, month, day))
}

const fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 of a date in the proleptic Gregorian calendar.
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;

    era * 146_097 + day_of_era - 719_468
}
