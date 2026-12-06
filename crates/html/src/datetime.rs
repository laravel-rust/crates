//! Writing dates and times the way `date`, `datetime-local` and `time` inputs read them.

/// The format a date or time input needs its value in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    /// `2026-10-05`
    Date,
    /// `2026-10-05T14:30:00`
    DateTime,
    /// `14:30:00`
    Time,
}

impl Format {
    /// The value in this format, or the value as it is when it isn't a date or time this
    /// module reads.
    pub(crate) fn apply(self, value: &str) -> String {
        self.format(value).unwrap_or_else(|| value.to_owned())
    }

    fn format(self, value: &str) -> Option<String> {
        let Parsed { date, time } = parse(value)?;
        let (hour, minute, second) = time.unwrap_or_default();

        match self {
            Self::Date => {
                let (year, month, day) = date?;

                Some(format!("{year:04}-{month:02}-{day:02}"))
            }
            Self::DateTime => {
                let (year, month, day) = date?;

                Some(format!(
                    "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}"
                ))
            }
            Self::Time => Some(format!("{hour:02}:{minute:02}:{second:02}")),
        }
    }
}

struct Parsed {
    date: Option<(u32, u32, u32)>,
    time: Option<(u32, u32, u32)>,
}

/// Reads `2026-10-05`, `2026-10-05T14:30`, `2026-10-05 14:30:00.5`, a time on its own such as
/// `14:30`, and the same with an offset or a zone after it, as in `2026-10-05T14:30:00Z` and
/// `2026-10-05T18:30:00+04:00[Asia/Dubai]`. The date and time are kept as they're written.
fn parse(value: &str) -> Option<Parsed> {
    let value = value.trim();

    let Some((date, rest)) = date(value) else {
        let (time, rest) = time(value)?;

        return rest.is_empty().then_some(Parsed {
            date: None,
            time: Some(time),
        });
    };

    if rest.is_empty() {
        return Some(Parsed {
            date: Some(date),
            time: None,
        });
    }

    let rest = match rest.strip_prefix(['T', 't']) {
        Some(rest) => rest,
        None if rest.starts_with(' ') => rest.trim_start(),
        None => return None,
    };
    let (time, rest) = time(rest)?;

    zone(rest).then_some(Parsed {
        date: Some(date),
        time: Some(time),
    })
}

/// A number of exactly `length` digits at the start of the text, and what follows it.
fn digits(text: &str, length: usize) -> Option<(u32, &str)> {
    let number = text.get(..length)?;

    if !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    Some((number.parse().ok()?, &text[length..]))
}

fn date(text: &str) -> Option<((u32, u32, u32), &str)> {
    let (year, rest) = digits(text, 4)?;
    let (month, rest) = digits(rest.strip_prefix('-')?, 2)?;
    let (day, rest) = digits(rest.strip_prefix('-')?, 2)?;

    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };

    (1..=days)
        .contains(&day)
        .then_some(((year, month, day), rest))
}

fn time(text: &str) -> Option<((u32, u32, u32), &str)> {
    let (hour, rest) = digits(text, 2)?;
    let (minute, rest) = digits(rest.strip_prefix(':')?, 2)?;

    let (second, rest) = match rest.strip_prefix(':') {
        Some(rest) => digits(rest, 2)?,
        None => (0, rest),
    };

    // A fraction of a second is read and dropped.
    let rest = match rest.strip_prefix(['.', ',']) {
        Some(fraction) => {
            let end = fraction
                .find(|character: char| !character.is_ascii_digit())
                .unwrap_or(fraction.len());

            if end == 0 {
                return None;
            }

            &fraction[end..]
        }
        None => rest,
    };

    (hour < 24 && minute < 60 && second < 60).then_some(((hour, minute, second), rest))
}

/// Whether what follows a time is nothing, an offset, or an offset with a zone's name.
fn zone(text: &str) -> bool {
    let text = text.trim();

    let text = match text.find('[') {
        Some(open) if text.ends_with(']') => text[..open].trim_end(),
        Some(_) => return false,
        None => text,
    };

    if text.is_empty() || text.eq_ignore_ascii_case("z") || text.eq_ignore_ascii_case("utc") {
        return true;
    }

    let Some(offset) = text.strip_prefix(['+', '-']) else {
        return false;
    };
    let offset = offset.replace(':', "");

    matches!(offset.len(), 2 | 4 | 6) && offset.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::Format::{Date, DateTime, Time};

    #[test]
    fn a_date_and_time_is_written_in_each_format() {
        let value = "2017-09-04T23:33:32";

        assert_eq!(Date.apply(value), "2017-09-04");
        assert_eq!(DateTime.apply(value), "2017-09-04T23:33:32");
        assert_eq!(Time.apply(value), "23:33:32");
    }

    #[test]
    fn a_space_may_separate_the_date_from_the_time() {
        assert_eq!(DateTime.apply("2020-01-20 15:00:12"), "2020-01-20T15:00:12");
        assert_eq!(DateTime.apply("2020-01-20  15:00"), "2020-01-20T15:00:00");
    }

    #[test]
    fn a_date_on_its_own_has_midnight_as_its_time() {
        assert_eq!(Date.apply("2026-10-05"), "2026-10-05");
        assert_eq!(DateTime.apply("2026-10-05"), "2026-10-05T00:00:00");
        assert_eq!(Time.apply("2026-10-05"), "00:00:00");
    }

    #[test]
    fn a_time_on_its_own_gets_its_seconds() {
        assert_eq!(Time.apply("11:30"), "11:30:00");
        assert_eq!(Time.apply("11:30:15"), "11:30:15");
        assert_eq!(Time.apply("11:30:15.250"), "11:30:15");
        // There's no date to write.
        assert_eq!(Date.apply("11:30"), "11:30");
        assert_eq!(DateTime.apply("11:30"), "11:30");
    }

    #[test]
    fn an_offset_or_a_zone_is_dropped_and_the_time_kept_as_written() {
        assert_eq!(
            DateTime.apply("2026-10-05T14:30:00Z"),
            "2026-10-05T14:30:00"
        );
        assert_eq!(
            DateTime.apply("2026-10-05T14:30:00.123456Z"),
            "2026-10-05T14:30:00"
        );
        assert_eq!(Date.apply("2026-10-05T23:30:00+04:00"), "2026-10-05");
        assert_eq!(Time.apply("2026-10-05T18:30:00+0400"), "18:30:00");
        assert_eq!(
            DateTime.apply("2026-10-05T18:30:00+04:00[Asia/Dubai]"),
            "2026-10-05T18:30:00"
        );
        assert_eq!(Time.apply("2026-10-05 18:30:00 UTC"), "18:30:00");
    }

    #[test]
    fn anything_else_is_left_as_it_is() {
        for value in [
            "",
            "notadate",
            "timeoclock",
            "2026-13-01",
            "2026-02-30",
            "2025-02-29",
            "2026-10-05T25:00",
            "2026-10-05T10:61",
            "2026-10-05X10:00",
            "2026-10-05T10:00 tomorrow",
            "2026-10-05T10:00:00.",
            "2026-10-05T10:00+4",
            "2026-10-05T10:00[Asia/Dubai",
            "26-10-05",
            "10:00 extra",
            "１２:３０",
        ] {
            assert_eq!(Date.apply(value), value, "{value}");
            assert_eq!(DateTime.apply(value), value, "{value}");
            assert_eq!(Time.apply(value), value, "{value}");
        }
    }

    #[test]
    fn a_leap_day_is_a_date() {
        assert_eq!(Date.apply("2024-02-29"), "2024-02-29");
        assert_eq!(DateTime.apply("2000-02-29"), "2000-02-29T00:00:00");
        // 1900 wasn't a leap year, so there's nothing to format.
        assert_eq!(DateTime.apply("1900-02-29"), "1900-02-29");
    }

    #[test]
    fn surrounding_spaces_are_ignored() {
        assert_eq!(Date.apply("  2026-10-05  "), "2026-10-05");
    }
}
