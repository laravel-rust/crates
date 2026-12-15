//! What the process itself uses: processor time and memory, as the operating system counts
//! them. On Linux they are read from `/proc` and the limits of a container from its control
//! group. Elsewhere there is nothing to read, and nothing is recorded.
//!
//! Memory is counted twice. What a process holds of its own, its heap and its stacks, is
//! what it asked for and has not given back: that is the figure that is charted, held
//! against the limit and watched for growth. What it has resident besides are files it has
//! mapped, its own program among them, which the system takes back when memory is short:
//! with them it is the figure `ps` and `top` show, and it is kept for comparison.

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
    /// Memory of its own held right now, in bytes: heap and stacks.
    pub(crate) memory: u64,
    /// Everything resident right now, in bytes: its own memory and the files it has mapped.
    pub(crate) resident: u64,
}

/// What a process used in one minute.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    /// Processor time, in microseconds, since this minute was last written.
    pub(crate) cpu: u64,
    /// The most memory of its own held at once in the minute so far, in bytes.
    pub(crate) memory: u64,
    /// The most that was resident at once in the minute so far, in bytes.
    pub(crate) resident: u64,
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
        usage.resident = usage.resident.max(reading.resident);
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

/// One figure of `/proc/<pid>/status`, which counts memory in kilobytes, in bytes.
fn figure_of(status: &str, name: &str) -> Option<u64> {
    let line = status.lines().find(|line| {
        line.strip_prefix(name)
            .is_some_and(|rest| rest.starts_with(':'))
    })?;
    let kilobytes: u64 = line.split_ascii_whitespace().nth(1)?.parse().ok()?;

    Some(kilobytes.saturating_mul(1_024))
}

/// The memory a process holds, from `/proc/<pid>/status`: what is its own (`RssAnon`) and
/// everything that is resident (`VmRSS`). A kernel older than 4.5 doesn't tell the two
/// apart, and both are then what is resident.
fn memory_of(status: &str) -> Option<(u64, u64)> {
    let resident = figure_of(status, "VmRSS")?;

    Some((figure_of(status, "RssAnon").unwrap_or(resident), resident))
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
    let (memory, resident) = memory_of(&file("/proc/self/status")?)?;

    Some(Reading {
        cpu: cpu_of(&file("/proc/self/stat")?)?,
        memory,
        resident,
    })
}

/// Where the control groups are mounted.
const GROUPS: &str = "/sys/fs/cgroup";

/// The control groups a process is in, as `/proc/<pid>/cgroup` lists them: the one group
/// of the second version, and of the first version the groups of the controllers that
/// limit memory and processor time.
#[derive(Debug, Default, PartialEq, Eq)]
struct Groups {
    unified: Option<String>,
    memory: Option<String>,
    cpu: Option<String>,
}

fn groups_of(cgroup: &str) -> Groups {
    let mut groups = Groups::default();

    for line in cgroup.lines() {
        let mut parts = line.splitn(3, ':');
        let (Some(_), Some(controllers), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let path = path.trim().to_owned();

        if controllers.is_empty() {
            groups.unified = Some(path);
        } else {
            for controller in controllers.split(',') {
                match controller {
                    "memory" => groups.memory = Some(path.clone()),
                    "cpu" => groups.cpu = Some(path.clone()),
                    _ => {}
                }
            }
        }
    }

    groups
}

/// A group and every group above it, the nearest first, as directories under a mount:
/// `/a/b` gives `/a/b`, `/a` and the mount itself. A limit set on any of them holds for
/// everything below.
fn ladder(mount: &str, path: &str) -> Vec<String> {
    let mut steps = Vec::new();
    let mut path = path.trim_end_matches('/');

    // A path that leads out of the mount names no group in it.
    if path.split('/').any(|part| part == "..") {
        path = "";
    }

    loop {
        steps.push(format!("{mount}{path}"));

        match path.rfind('/') {
            Some(at) => path = &path[..at],
            None => break,
        }
    }

    steps
}

/// What a process may use, from the control groups it is in: its own group and every group
/// above it, whichever allows the least. A container sees its own group at the top. A
/// service started by systemd, and a process in a group inside its container, is limited
/// further down, where `cgroup` says it is.
fn limits_in(cgroup: &str, read: impl Fn(&str) -> Option<String>) -> (Option<u32>, Option<u64>) {
    let groups = groups_of(cgroup);
    let mut memory: Vec<u64> = Vec::new();
    let mut cpu: Vec<u32> = Vec::new();

    // The second version: one tree with every controller's files.
    for group in ladder(GROUPS, groups.unified.as_deref().unwrap_or_default()) {
        memory.extend(read(&format!("{group}/memory.max")).and_then(|max| memory_limit_of(&max)));
        cpu.extend(read(&format!("{group}/cpu.max")).and_then(|max| cpu_limit_of(&max)));
    }

    // The first version: a tree for each controller.
    for group in ladder(
        &format!("{GROUPS}/memory"),
        groups.memory.as_deref().unwrap_or_default(),
    ) {
        memory.extend(
            read(&format!("{group}/memory.limit_in_bytes")).and_then(|max| memory_limit_of(&max)),
        );
    }

    for group in ladder(
        &format!("{GROUPS}/cpu"),
        groups.cpu.as_deref().unwrap_or_default(),
    ) {
        let quota = read(&format!("{group}/cpu.cfs_quota_us"))
            .and_then(|quota| quota.trim().parse::<u64>().ok());
        let period = read(&format!("{group}/cpu.cfs_period_us"))
            .and_then(|period| period.trim().parse::<u64>().ok());

        if let (Some(quota), Some(period)) = (quota, period) {
            cpu.extend(limit_of(quota, period));
        }
    }

    (cpu.into_iter().min(), memory.into_iter().min())
}

/// What the process may use: the processors it sees, and the limits of the control groups
/// it is in, of the second version or the first.
pub(crate) fn limits() -> Limits {
    let (cpu_limit, memory_limit) = limits_in(&file("/proc/self/cgroup").unwrap_or_default(), file);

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
        // Its own memory apart from the files it has mapped.
        let status = "Name:\tapp\nVmPeak:\t  900000 kB\nVmRSS:\t   51200 kB\nRssAnon:\t   20480 kB\nRssFile:\t   30720 kB\nThreads:\t9\n";
        assert_eq!(memory_of(status), Some((20_971_520, 52_428_800)));

        // An older kernel counts only what is resident.
        let old = "Name:\tapp\nVmPeak:\t  900000 kB\nVmRSS:\t   51200 kB\nThreads:\t9\n";
        assert_eq!(memory_of(old), Some((52_428_800, 52_428_800)));

        assert_eq!(memory_of("Name:\tapp\n"), None);
        // A name that another one starts with is not that one.
        assert_eq!(figure_of("VmRSSExtra:\t 1 kB\n", "VmRSS"), None);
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

    /// Limits as a process finds them, given what `/proc/self/cgroup` says and the files
    /// there are.
    fn found(cgroup: &str, files: &[(&str, &str)]) -> (Option<u32>, Option<u64>) {
        limits_in(cgroup, |path| {
            files
                .iter()
                .find(|(name, _)| *name == path)
                .map(|(_, content)| (*content).to_owned())
        })
    }

    const GB: u64 = 1_073_741_824;
    const NONE_V1: &str = "9223372036854771712";

    #[test]
    fn a_container_sees_its_limits_at_the_top_of_the_tree() {
        // The second version, as Kubernetes and Docker mount it today.
        assert_eq!(
            found(
                "0::/\n",
                &[
                    ("/sys/fs/cgroup/memory.max", "536870912\n"),
                    ("/sys/fs/cgroup/cpu.max", "150000 100000\n"),
                ],
            ),
            (Some(1_500), Some(GB / 2))
        );

        // The first version.
        assert_eq!(
            found(
                "12:memory:/\n3:cpu,cpuacct:/\n1:name=systemd:/\n",
                &[
                    (
                        "/sys/fs/cgroup/memory/memory.limit_in_bytes",
                        "1073741824\n"
                    ),
                    ("/sys/fs/cgroup/cpu/cpu.cfs_quota_us", "50000\n"),
                    ("/sys/fs/cgroup/cpu/cpu.cfs_period_us", "100000\n"),
                ],
            ),
            (Some(500), Some(GB))
        );

        // A container that is told the host's path to its group, and has only its own
        // group mounted: the files of that path are not there, the ones at the top are.
        assert_eq!(
            found(
                "0::/kubepods/burstable/pod42/abc\n",
                &[("/sys/fs/cgroup/memory.max", "268435456\n")],
            ),
            (None, Some(GB / 4))
        );
    }

    #[test]
    fn a_limit_further_down_the_tree_is_found_where_the_process_is() {
        // A service that systemd limits: the top of the tree has no limit of its own.
        assert_eq!(
            found(
                "0::/system.slice/shop.service\n",
                &[
                    (
                        "/sys/fs/cgroup/system.slice/shop.service/memory.max",
                        "536870912\n"
                    ),
                    (
                        "/sys/fs/cgroup/system.slice/shop.service/cpu.max",
                        "max 100000\n"
                    ),
                    ("/sys/fs/cgroup/system.slice/memory.max", "max\n"),
                ],
            ),
            (None, Some(GB / 2))
        );

        // A group inside a container, in the first version: the top says there is none.
        assert_eq!(
            found(
                "4:memory:/sandbox/7f3a/shell\n1:cpu:/\n0::/\n",
                &[
                    ("/sys/fs/cgroup/memory/memory.limit_in_bytes", NONE_V1),
                    (
                        "/sys/fs/cgroup/memory/sandbox/7f3a/shell/memory.limit_in_bytes",
                        "6442450944\n"
                    ),
                    ("/sys/fs/cgroup/cpu/cpu.cfs_quota_us", "-1\n"),
                    ("/sys/fs/cgroup/cpu/cpu.cfs_period_us", "100000\n"),
                ],
            ),
            (None, Some(6 * GB))
        );

        // Whichever group allows the least is the limit: a group above can allow less.
        assert_eq!(
            found(
                "0::/pods/pod42/app\n",
                &[
                    ("/sys/fs/cgroup/pods/pod42/app/memory.max", "2147483648\n"),
                    ("/sys/fs/cgroup/pods/pod42/memory.max", "1073741824\n"),
                    ("/sys/fs/cgroup/pods/pod42/app/cpu.max", "400000 100000\n"),
                    ("/sys/fs/cgroup/pods/cpu.max", "200000 100000\n"),
                ],
            ),
            (Some(2_000), Some(GB))
        );
    }

    #[test]
    fn no_limit_anywhere_is_none_and_odd_paths_lead_nowhere() {
        assert_eq!(found("", &[]), (None, None));
        assert_eq!(
            found("0::/\n", &[("/sys/fs/cgroup/memory.max", "max\n")]),
            (None, None)
        );
        // A path that climbs out of the tree is not followed.
        assert_eq!(
            found(
                "0::/../../etc\n",
                &[
                    ("/sys/fs/cgroup/../../etc/memory.max", "1\n"),
                    ("/sys/fs/cgroup/memory.max", "1073741824\n"),
                ],
            ),
            (None, Some(GB))
        );
        assert_eq!(
            ladder("/sys/fs/cgroup", "/a/b"),
            ["/sys/fs/cgroup/a/b", "/sys/fs/cgroup/a", "/sys/fs/cgroup"]
        );
        assert_eq!(ladder("/sys/fs/cgroup", "/"), ["/sys/fs/cgroup"]);
        assert_eq!(
            groups_of("12:memory:/m\n3:cpu,cpuacct:/c\n0::/u\nnonsense\n"),
            Groups {
                unified: Some("/u".to_owned()),
                memory: Some("/m".to_owned()),
                cpu: Some("/c".to_owned()),
            }
        );
    }

    #[test]
    fn a_meter_counts_processor_time_between_readings_and_keeps_the_most_memory() {
        let mut meter = Meter::default();
        // What is resident is its own memory and a hundred more, here.
        let reading = |cpu, memory| Reading {
            cpu,
            memory,
            resident: memory + 100,
        };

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
                    memory: 300,
                    resident: 400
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
                        memory: 300,
                        resident: 400
                    }
                ),
                (
                    120,
                    Usage {
                        cpu: 300_000,
                        memory: 50,
                        resident: 150
                    }
                )
            ]
        );
        assert_eq!(
            meter.take(120),
            vec![(
                120,
                Usage {
                    cpu: 0,
                    memory: 50,
                    resident: 150
                }
            )]
        );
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
