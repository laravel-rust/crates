//! What the process itself uses: processor time and memory, as the operating system counts
//! them. On Linux they are read from `/proc` and the limits of a container from its control
//! group. Elsewhere there is nothing to read, and nothing is recorded.

use std::collections::HashMap;

/// Processor time is counted in hundredths of a second on every Linux.
const TICK_MICROS: u64 = 10_000;

/// A memory limit this large is no limit: control groups without one report a number near
/// the largest they can hold.
const NO_LIMIT: u64 = 1 << 60;

/// What a process may use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Limits {
    /// The processors the process can run on.
    pub(crate) cpus: Option<u32>,
    /// The processor time its container allows, in thousandths of a processor.
    pub(crate) cpu_limit: Option<u32>,
    /// The memory its container allows, in bytes.
    pub(crate) memory_limit: Option<u64>,
}

/// What a process has used so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reading {
    /// Processor time since the process started, in microseconds.
    pub(crate) cpu: u64,
    /// Memory held right now, in bytes.
    pub(crate) memory: u64,
}

/// What a process used in one minute.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    /// Processor time, in microseconds, since this minute was last written.
    pub(crate) cpu: u64,
    /// The most memory held at once in the minute so far, in bytes.
    pub(crate) memory: u64,
}

/// Follows the process from one reading to the next.
#[derive(Debug, Default)]
pub(crate) struct Meter {
    last: Option<u64>,
    minutes: HashMap<i64, Usage>,
}

impl Meter {
    /// Take a reading into the minute it was made in.
    pub(crate) fn note(&mut self, minute: i64, reading: Reading) {
        let used = self.last.map_or(0, |last| reading.cpu.saturating_sub(last));
        let usage = self.minutes.entry(minute).or_default();

        self.last = Some(reading.cpu);
        usage.cpu += used;
        usage.memory = usage.memory.max(reading.memory);
    }

    /// What there is to write: every minute with a reading. The processor time of each is
    /// handed over once. The memory of the newest minute is kept, because the most a minute
    /// held is only known when the minute is over.
    pub(crate) fn take(&mut self, current: i64) -> Vec<(i64, Usage)> {
        let mut taken: Vec<(i64, Usage)> = self
            .minutes
            .iter()
            .map(|(minute, usage)| (*minute, *usage))
            .collect();

        taken.sort_unstable_by_key(|(minute, _)| *minute);
        self.minutes.retain(|minute, _| *minute >= current);

        for usage in self.minutes.values_mut() {
            usage.cpu = 0;
        }

        taken
    }
}

/// The processor time in a line of `/proc/<pid>/stat`: the fourteenth and fifteenth fields,
/// counted in ticks. The second field is the program's name in parentheses, and may hold
/// spaces and parentheses of its own.
fn cpu_of(stat: &str) -> Option<u64> {
    let after = &stat[stat.rfind(')')? + 1..];
    let mut fields = after.split_ascii_whitespace().skip(11);
    let user: u64 = fields.next()?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;

    Some((user + system).saturating_mul(TICK_MICROS))
}

/// The memory a process holds, from the `VmRSS` line of `/proc/<pid>/status`.
fn memory_of(status: &str) -> Option<u64> {
    let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
    let kilobytes: u64 = line.split_ascii_whitespace().nth(1)?.parse().ok()?;

    Some(kilobytes.saturating_mul(1_024))
}

/// A control group's `cpu.max`: the time allowed per period, or `max` for no limit.
fn cpu_limit_of(max: &str) -> Option<u32> {
    let mut parts = max.split_ascii_whitespace();
    let quota: u64 = parts.next()?.parse().ok()?;
    let period: u64 = parts.next()?.parse().ok()?;

    limit_of(quota, period)
}

fn limit_of(quota: u64, period: u64) -> Option<u32> {
    if period == 0 {
        return None;
    }

    u32::try_from(quota.saturating_mul(1_000) / period)
        .ok()
        .filter(|limit| *limit > 0)
}

/// A control group's memory limit, in bytes. `max`, or a number too large to be one, is none.
fn memory_limit_of(max: &str) -> Option<u64> {
    max.trim()
        .parse::<u64>()
        .ok()
        .filter(|limit| *limit > 0 && *limit < NO_LIMIT)
}

fn file(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// What the process has used so far, where the operating system says.
pub(crate) fn read() -> Option<Reading> {
    Some(Reading {
        cpu: cpu_of(&file("/proc/self/stat")?)?,
        memory: memory_of(&file("/proc/self/status")?)?,
    })
}

/// What the process may use: the processors it sees, and the limits of its control group,
/// of the second version or the first.
pub(crate) fn limits() -> Limits {
    let cpu_limit = file("/sys/fs/cgroup/cpu.max")
        .and_then(|max| cpu_limit_of(&max))
        .or_else(|| {
            let quota = file("/sys/fs/cgroup/cpu/cpu.cfs_quota_us")?
                .trim()
                .parse()
                .ok()?;
            let period = file("/sys/fs/cgroup/cpu/cpu.cfs_period_us")?
                .trim()
                .parse()
                .ok()?;

            limit_of(quota, period)
        });
    let memory_limit = file("/sys/fs/cgroup/memory.max")
        .or_else(|| file("/sys/fs/cgroup/memory/memory.limit_in_bytes"))
        .and_then(|max| memory_limit_of(&max));

    Limits {
        cpus: std::thread::available_parallelism()
            .ok()
            .and_then(|cpus| u32::try_from(cpus.get()).ok()),
        cpu_limit,
        memory_limit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processor_time_is_read_past_a_name_with_spaces_and_parentheses() {
        let stat = "4242 (my app (v2)) S 1 4242 4242 0 -1 4194560 1200 0 3 0 250 75 0 0 20 0 9 0 100 2000000 5000 18446744073709551615";

        assert_eq!(cpu_of(stat), Some(3_250_000));
        assert_eq!(cpu_of("4242 (short) S 1 2"), None);
        assert_eq!(cpu_of("no name at all"), None);
    }

    #[test]
    fn memory_is_read_in_bytes() {
        let status = "Name:\tapp\nVmPeak:\t  900000 kB\nVmRSS:\t   51200 kB\nThreads:\t9\n";

        assert_eq!(memory_of(status), Some(52_428_800));
        assert_eq!(memory_of("Name:\tapp\n"), None);
    }

    #[test]
    fn a_container_limit_is_read_and_no_limit_is_none() {
        assert_eq!(cpu_limit_of("200000 100000\n"), Some(2_000));
        assert_eq!(cpu_limit_of("50000 100000"), Some(500));
        assert_eq!(cpu_limit_of("max 100000"), None);
        assert_eq!(cpu_limit_of(""), None);
        assert_eq!(limit_of(150_000, 100_000), Some(1_500));
        assert_eq!(limit_of(100_000, 0), None);

        assert_eq!(memory_limit_of("536870912\n"), Some(536_870_912));
        assert_eq!(memory_limit_of("max\n"), None);
        assert_eq!(memory_limit_of("9223372036854771712"), None);
    }

    #[test]
    fn a_meter_counts_processor_time_between_readings_and_keeps_the_most_memory() {
        let mut meter = Meter::default();
        let reading = |cpu, memory| Reading { cpu, memory };

        // The first reading says where the count starts: nothing was used before it.
        meter.note(60, reading(5_000_000, 100));
        meter.note(60, reading(5_400_000, 300));
        meter.note(60, reading(5_900_000, 200));

        assert_eq!(
            meter.take(60),
            vec![(
                60,
                Usage {
                    cpu: 900_000,
                    memory: 300
                }
            )]
        );

        // The minute goes on: its processor time is new, its memory is the most so far.
        meter.note(60, reading(6_000_000, 250));
        meter.note(120, reading(6_300_000, 50));

        assert_eq!(
            meter.take(120),
            vec![
                (
                    60,
                    Usage {
                        cpu: 100_000,
                        memory: 300
                    }
                ),
                (
                    120,
                    Usage {
                        cpu: 300_000,
                        memory: 50
                    }
                )
            ]
        );
        assert_eq!(meter.take(120), vec![(120, Usage { cpu: 0, memory: 50 })]);
    }

    #[test]
    fn this_process_can_be_read_where_there_is_a_proc() {
        if std::path::Path::new("/proc/self/stat").exists() {
            let reading = read().expect("a reading");

            assert!(reading.memory > 0);
            assert!(limits().cpus.is_some_and(|cpus| cpus > 0));
        }
    }
}
