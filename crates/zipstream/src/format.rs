//! The zip format, written by hand so that an archive can be sent while it is being built.
//!
//! A file is written as a local header, its data, and a data descriptor that carries the
//! checksum and sizes, which aren't known until the data has passed through. After the last
//! file come the central directory, which lists every file again, and the records that end
//! the archive. [`Archive`] produces each of those pieces and keeps count of where it is. It
//! never sees a file's data, only how long the data turned out to be.
//!
//! The layout follows PKWARE's APPNOTE 6.3.

use std::time::{SystemTime, UNIX_EPOCH};

use bytes::{BufMut, Bytes, BytesMut};

const LOCAL_HEADER: u32 = 0x0403_4b50;
const DATA_DESCRIPTOR: u32 = 0x0807_4b50;
const CENTRAL_HEADER: u32 = 0x0201_4b50;
const END_OF_DIRECTORY: u32 = 0x0605_4b50;
const ZIP64_END_OF_DIRECTORY: u32 = 0x0606_4b50;
const ZIP64_LOCATOR: u32 = 0x0706_4b50;

/// The checksum and sizes follow the data instead of sitting in the local header.
const FLAG_DESCRIPTOR: u16 = 1 << 3;
/// The name is UTF-8.
const FLAG_UTF8: u16 = 1 << 11;

const METHOD_STORE: u16 = 0;
const METHOD_DEFLATE: u16 = 8;

const VERSION_CLASSIC: u16 = 20;
const VERSION_ZIP64: u16 = 45;
/// Written by a Unix system, so the file attributes are a Unix mode.
const HOST_UNIX: u16 = 3 << 8;
/// A regular file its owner can write and everyone can read.
const REGULAR_FILE: u32 = 0o100_644 << 16;

const EXTRA_ZIP64: u16 = 0x0001;
const EXTRA_TIMESTAMP: u16 = 0x5455;

/// The largest values the classic format's 16- and 32-bit fields hold. In a directory they
/// mean "look in the Zip64 field instead", so a real value this large needs Zip64 too.
const MAX_16: u64 = 0xFFFF;
const MAX_32: u64 = 0xFFFF_FFFF;

/// The longest name or comment a zip can hold, in bytes.
pub(crate) const MAX_TEXT_BYTES: usize = u16::MAX as usize;

/// A zip archive as it is being written: where it has got to and what it holds so far.
///
/// The archive is written in the classic format, which every tool opens, and uses the Zip64
/// extension only where it has to: for a file of 4 GiB or more, for files that start past
/// the 4 GiB mark, and for 65,535 files or more.
#[derive(Debug, Default)]
pub(crate) struct Archive {
    offset: u64,
    records: Vec<Record>,
    open: Option<Record>,
}

/// One file's entry in the central directory.
#[derive(Debug)]
struct Record {
    name: String,
    deflate: bool,
    time: u16,
    date: u16,
    unix_time: Option<u32>,
    crc: u32,
    compressed: u64,
    uncompressed: u64,
    offset: u64,
    /// Whether the sizes are written as 64-bit numbers.
    wide: bool,
}

impl Archive {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// How many bytes of the archive have been produced.
    pub(crate) const fn offset(&self) -> u64 {
        self.offset
    }

    /// The local header of the next file, whose data must follow. `size` is the length of
    /// the file's data when that is known in advance.
    pub(crate) fn begin(
        &mut self,
        name: &str,
        modified: SystemTime,
        size: Option<u64>,
        deflate: bool,
    ) -> Bytes {
        debug_assert!(self.open.is_none(), "the last file wasn't finished");
        debug_assert!(!name.is_empty() && name.len() <= MAX_TEXT_BYTES);

        // A file is written in Zip64 form only when it is known to need it. Readers that take
        // a zip as a stream expect 64-bit sizes after the data exactly when the sizes need
        // them, so the form isn't used "to be safe".
        let wide = size.is_some_and(|size| size >= MAX_32);

        let (time, date, unix_time) = timestamp(modified);
        let record = Record {
            name: name.to_owned(),
            deflate,
            time,
            date,
            unix_time,
            crc: 0,
            compressed: 0,
            uncompressed: 0,
            offset: self.offset,
            wide,
        };

        let mut extra = BytesMut::with_capacity(29);
        if wide {
            // The real sizes aren't known yet. They follow the data, as 64-bit numbers.
            extra.put_u16_le(EXTRA_ZIP64);
            extra.put_u16_le(16);
            extra.put_u64_le(0);
            extra.put_u64_le(0);
        }
        record.put_timestamp(&mut extra);

        let sizes = if wide { u32::MAX } else { 0 };
        let mut header = BytesMut::with_capacity(30 + name.len() + extra.len());
        header.put_u32_le(LOCAL_HEADER);
        header.put_u16_le(if wide { VERSION_ZIP64 } else { VERSION_CLASSIC });
        header.put_u16_le(record.flags());
        header.put_u16_le(record.method());
        header.put_u16_le(record.time);
        header.put_u16_le(record.date);
        header.put_u32_le(0);
        header.put_u32_le(sizes);
        header.put_u32_le(sizes);
        header.put_u16_le(name.len() as u16);
        header.put_u16_le(extra.len() as u16);
        header.put_slice(name.as_bytes());
        header.put_slice(&extra);

        self.offset += header.len() as u64;
        self.open = Some(record);

        header.freeze()
    }

    /// The data descriptor that closes the file begun last, once all of its data has been
    /// written: `compressed` bytes that held `uncompressed` bytes with the checksum `crc`.
    pub(crate) fn finish(&mut self, crc: u32, compressed: u64, uncompressed: u64) -> Bytes {
        let Some(mut record) = self.open.take() else {
            unreachable!("a file is finished after it is begun");
        };

        if compressed >= MAX_32 || uncompressed >= MAX_32 {
            // A file can outgrow the classic format after its header said it would fit, when
            // its length wasn't known or its data didn't compress. Its sizes are written as
            // 64-bit numbers from here on, as other streaming zip writers do. Tools that read
            // the central directory, as nearly all do, open it.
            record.wide = true;
        }

        record.crc = crc;
        record.compressed = compressed;
        record.uncompressed = uncompressed;

        let mut descriptor = BytesMut::with_capacity(24);
        descriptor.put_u32_le(DATA_DESCRIPTOR);
        descriptor.put_u32_le(crc);
        if record.wide {
            descriptor.put_u64_le(compressed);
            descriptor.put_u64_le(uncompressed);
        } else {
            descriptor.put_u32_le(compressed as u32);
            descriptor.put_u32_le(uncompressed as u32);
        }

        self.offset += compressed + descriptor.len() as u64;
        self.records.push(record);

        descriptor.freeze()
    }

    /// The central directory and the records that end the archive.
    pub(crate) fn end(self, comment: &str) -> Bytes {
        debug_assert!(self.open.is_none(), "the last file wasn't finished");
        debug_assert!(comment.len() <= MAX_TEXT_BYTES);

        let start = self.offset;
        let count = self.records.len() as u64;
        let capacity = self
            .records
            .iter()
            .map(|record| 46 + record.name.len() + 37)
            .sum::<usize>()
            + 98
            + comment.len();

        let mut out = BytesMut::with_capacity(capacity);
        for record in &self.records {
            record.put_central(&mut out);
        }
        let size = out.len() as u64;

        if count >= MAX_16 || size >= MAX_32 || start >= MAX_32 {
            out.put_u32_le(ZIP64_END_OF_DIRECTORY);
            out.put_u64_le(44);
            out.put_u16_le(HOST_UNIX | VERSION_ZIP64);
            out.put_u16_le(VERSION_ZIP64);
            out.put_u32_le(0);
            out.put_u32_le(0);
            out.put_u64_le(count);
            out.put_u64_le(count);
            out.put_u64_le(size);
            out.put_u64_le(start);

            out.put_u32_le(ZIP64_LOCATOR);
            out.put_u32_le(0);
            out.put_u64_le(start + size);
            out.put_u32_le(1);
        }

        out.put_u32_le(END_OF_DIRECTORY);
        out.put_u16_le(0);
        out.put_u16_le(0);
        out.put_u16_le(count.min(MAX_16) as u16);
        out.put_u16_le(count.min(MAX_16) as u16);
        out.put_u32_le(size.min(MAX_32) as u32);
        out.put_u32_le(start.min(MAX_32) as u32);
        out.put_u16_le(comment.len() as u16);
        out.put_slice(comment.as_bytes());

        out.freeze()
    }
}

impl Record {
    fn flags(&self) -> u16 {
        if self.name.is_ascii() {
            FLAG_DESCRIPTOR
        } else {
            FLAG_DESCRIPTOR | FLAG_UTF8
        }
    }

    const fn method(&self) -> u16 {
        if self.deflate {
            METHOD_DEFLATE
        } else {
            METHOD_STORE
        }
    }

    /// The modification time as Unix seconds, which unzip tools prefer to a header's own date
    /// because that one has no time zone and a two-second step.
    fn put_timestamp(&self, extra: &mut BytesMut) {
        if let Some(unix_time) = self.unix_time {
            extra.put_u16_le(EXTRA_TIMESTAMP);
            extra.put_u16_le(5);
            extra.put_u8(1);
            extra.put_u32_le(unix_time);
        }
    }

    fn put_central(&self, out: &mut BytesMut) {
        let far = self.offset >= MAX_32;
        let version = if self.wide || far {
            VERSION_ZIP64
        } else {
            VERSION_CLASSIC
        };

        // The Zip64 field holds exactly the values whose own fields are saturated, in this
        // order.
        let mut extra = BytesMut::with_capacity(37);
        if self.wide || far {
            extra.put_u16_le(EXTRA_ZIP64);
            extra.put_u16_le(if self.wide { 16 } else { 0 } + if far { 8 } else { 0 });
            if self.wide {
                extra.put_u64_le(self.uncompressed);
                extra.put_u64_le(self.compressed);
            }
            if far {
                extra.put_u64_le(self.offset);
            }
        }
        self.put_timestamp(&mut extra);

        out.put_u32_le(CENTRAL_HEADER);
        out.put_u16_le(HOST_UNIX | version);
        out.put_u16_le(version);
        out.put_u16_le(self.flags());
        out.put_u16_le(self.method());
        out.put_u16_le(self.time);
        out.put_u16_le(self.date);
        out.put_u32_le(self.crc);
        if self.wide {
            out.put_u32_le(u32::MAX);
            out.put_u32_le(u32::MAX);
        } else {
            out.put_u32_le(self.compressed as u32);
            out.put_u32_le(self.uncompressed as u32);
        }
        out.put_u16_le(self.name.len() as u16);
        out.put_u16_le(extra.len() as u16);
        out.put_u16_le(0);
        out.put_u16_le(0);
        out.put_u16_le(0);
        out.put_u32_le(REGULAR_FILE);
        out.put_u32_le(if far { u32::MAX } else { self.offset as u32 });
        out.put_slice(self.name.as_bytes());
        out.put_slice(&extra);
    }
}

/// A moment as a zip header holds it: the time and date fields, in UTC, and Unix seconds
/// where they fit the timestamp field. Header dates run from 1980 to 2107.
fn timestamp(moment: SystemTime) -> (u16, u16, Option<u32>) {
    const FIRST_DAY: (u16, u16) = (0, 1 << 5 | 1);

    let Ok(since_epoch) = moment.duration_since(UNIX_EPOCH) else {
        return (FIRST_DAY.0, FIRST_DAY.1, None);
    };

    let seconds = since_epoch.as_secs();
    let unix_time = u32::try_from(seconds)
        .ok()
        .filter(|seconds| *seconds <= i32::MAX as u32);
    let second_of_day = seconds % 86_400;

    // Days since 1970-01-01 to a calendar date, after Howard Hinnant's `civil_from_days`.
    let days = seconds / 86_400 + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);

    if year < 1980 {
        return (FIRST_DAY.0, FIRST_DAY.1, unix_time);
    }

    if year > 2107 {
        return (23 << 11 | 59 << 5 | 29, 127 << 9 | 12 << 5 | 31, unix_time);
    }

    let time = (second_of_day / 3_600) << 11
        | (second_of_day % 3_600 / 60) << 5
        | (second_of_day % 60 / 2);
    let date = (year - 1980) << 9 | month << 5 | day;

    (time as u16, date as u16, unix_time)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    /// A header's date and time fields as (year, month, day, hour, minute, second).
    fn fields(seconds: u64) -> (u16, u16, u16, u16, u16, u16) {
        let (time, date, _) = timestamp(at(seconds));

        (
            (date >> 9) + 1980,
            (date >> 5) & 15,
            date & 31,
            time >> 11,
            (time >> 5) & 63,
            (time & 31) * 2,
        )
    }

    fn u16_at(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
    }

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    fn u64_at(bytes: &[u8], at: usize) -> u64 {
        u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
    }

    #[test]
    fn header_dates_are_the_utc_calendar_date() {
        // 2026-12-05 01:30:44 UTC
        assert_eq!(fields(1_796_434_244), (2026, 12, 5, 1, 30, 44));
        // 2024-02-29 23:59:58 UTC, a leap day
        assert_eq!(fields(1_709_251_198), (2024, 2, 29, 23, 59, 58));
        // 2000-01-01 00:00:00 UTC
        assert_eq!(fields(946_684_800), (2000, 1, 1, 0, 0, 0));
        // Odd seconds round down, because a header's time moves in steps of two.
        assert_eq!(fields(946_684_801), (2000, 1, 1, 0, 0, 0));
    }

    #[test]
    fn dates_outside_the_header_range_are_clamped() {
        assert_eq!(fields(0), (1980, 1, 1, 0, 0, 0));
        // 2200-01-01 00:00:00 UTC
        assert_eq!(fields(7_258_118_400), (2107, 12, 31, 23, 59, 58));

        let before_the_epoch = UNIX_EPOCH - Duration::from_secs(60);
        assert_eq!(timestamp(before_the_epoch), (0, 33, None));
    }

    #[test]
    fn unix_seconds_are_kept_while_they_fit_the_timestamp_field() {
        assert_eq!(timestamp(at(1_796_434_244)).2, Some(1_796_434_244));
        // 2038-01-19 03:14:08 UTC, one second past what a signed 32-bit number holds.
        assert_eq!(timestamp(at(2_147_483_648)).2, None);
    }

    #[test]
    fn a_small_file_is_written_in_the_classic_format() {
        let mut archive = Archive::new();

        let header = archive.begin("hello.txt", at(1_796_434_244), Some(11), false);
        assert_eq!(u32_at(&header, 0), LOCAL_HEADER);
        assert_eq!(u16_at(&header, 4), VERSION_CLASSIC);
        assert_eq!(u16_at(&header, 6), FLAG_DESCRIPTOR);
        assert_eq!(u16_at(&header, 8), METHOD_STORE);
        assert_eq!(u32_at(&header, 18), 0, "the sizes follow the data");
        assert_eq!(u16_at(&header, 26), 9);
        assert_eq!(u16_at(&header, 28), 9, "only the timestamp field");
        assert_eq!(&header[30..39], b"hello.txt");
        assert_eq!(header.len(), 48);

        let descriptor = archive.finish(0x8bd6_9e52, 11, 11);
        assert_eq!(descriptor.len(), 16);
        assert_eq!(u32_at(&descriptor, 0), DATA_DESCRIPTOR);
        assert_eq!(u32_at(&descriptor, 4), 0x8bd6_9e52);
        assert_eq!(u32_at(&descriptor, 8), 11);
        assert_eq!(u32_at(&descriptor, 12), 11);
        assert_eq!(archive.offset(), 48 + 11 + 16);

        let end = archive.end("");
        assert_eq!(u32_at(&end, 0), CENTRAL_HEADER);
        assert_eq!(u16_at(&end, 4), HOST_UNIX | VERSION_CLASSIC);
        assert_eq!(u32_at(&end, 20), 11);
        assert_eq!(u32_at(&end, 24), 11);
        assert_eq!(u32_at(&end, 38), REGULAR_FILE);
        assert_eq!(u32_at(&end, 42), 0, "the file starts the archive");

        // One directory entry of 46 + 9 + 9 bytes, then the 22-byte end record and nothing else.
        assert_eq!(end.len(), 64 + 22);
        assert_eq!(u32_at(&end, 64), END_OF_DIRECTORY);
        assert_eq!(u16_at(&end, 64 + 10), 1);
        assert_eq!(u32_at(&end, 64 + 12), 64);
        assert_eq!(u32_at(&end, 64 + 16), 75);
    }

    #[test]
    fn names_outside_ascii_are_flagged_as_utf8() {
        let mut archive = Archive::new();

        let header = archive.begin("報告.txt", at(0), None, true);

        assert_eq!(u16_at(&header, 6), FLAG_DESCRIPTOR | FLAG_UTF8);
        assert_eq!(u16_at(&header, 8), METHOD_DEFLATE);
        assert_eq!(usize::from(u16_at(&header, 26)), "報告.txt".len());
    }

    #[test]
    fn a_file_known_to_be_huge_is_written_in_zip64_form() {
        let mut archive = Archive::new();

        let header = archive.begin("video.mp4", at(0), Some(5 * GIB), false);
        assert_eq!(u16_at(&header, 4), VERSION_ZIP64);
        assert_eq!(u32_at(&header, 18), u32::MAX);
        assert_eq!(u32_at(&header, 22), u32::MAX);
        assert_eq!(u16_at(&header, 28), 20 + 9);
        assert_eq!(u16_at(&header, 39), EXTRA_ZIP64);

        let descriptor = archive.finish(7, 5 * GIB, 5 * GIB);
        assert_eq!(descriptor.len(), 24);
        assert_eq!(u64_at(&descriptor, 8), 5 * GIB);
        assert_eq!(u64_at(&descriptor, 16), 5 * GIB);

        // A second, small file starts past the 4 GiB mark, so only its offset is 64-bit.
        let second_at = archive.offset();
        archive.begin("notes.txt", at(0), Some(3), false);
        archive.finish(9, 3, 3);
        let directory_at = archive.offset();

        let end = archive.end("");

        // First entry: both sizes in the Zip64 field.
        assert_eq!(u16_at(&end, 6), VERSION_ZIP64);
        assert_eq!(u32_at(&end, 20), u32::MAX);
        assert_eq!(u32_at(&end, 24), u32::MAX);
        assert_eq!(u32_at(&end, 42), 0);
        let extra = 46 + 9;
        assert_eq!(u16_at(&end, extra), EXTRA_ZIP64);
        assert_eq!(u16_at(&end, extra + 2), 16);
        assert_eq!(u64_at(&end, extra + 4), 5 * GIB);
        assert_eq!(u64_at(&end, extra + 12), 5 * GIB);

        // Second entry: real sizes, and the offset in the Zip64 field.
        let second = 46 + 9 + 20 + 9;
        assert_eq!(u32_at(&end, second), CENTRAL_HEADER);
        assert_eq!(u32_at(&end, second + 20), 3);
        assert_eq!(u32_at(&end, second + 42), u32::MAX);
        assert_eq!(u16_at(&end, second + 46 + 9), EXTRA_ZIP64);
        assert_eq!(u16_at(&end, second + 46 + 9 + 2), 8);
        assert_eq!(u64_at(&end, second + 46 + 9 + 4), second_at);

        // The directory starts past 4 GiB, so the Zip64 end records come before the classic one.
        let directory_len = (second + 46 + 9 + 12 + 9) as u64;
        let zip64_end = directory_len as usize;
        assert_eq!(u32_at(&end, zip64_end), ZIP64_END_OF_DIRECTORY);
        assert_eq!(u64_at(&end, zip64_end + 24), 2);
        assert_eq!(u64_at(&end, zip64_end + 40), directory_len);
        assert_eq!(u64_at(&end, zip64_end + 48), directory_at);
        assert_eq!(u32_at(&end, zip64_end + 56), ZIP64_LOCATOR);
        assert_eq!(u64_at(&end, zip64_end + 64), directory_at + directory_len);
        assert_eq!(u32_at(&end, zip64_end + 76), END_OF_DIRECTORY);
        assert_eq!(u16_at(&end, zip64_end + 76 + 10), 2);
        assert_eq!(u32_at(&end, zip64_end + 76 + 16), u32::MAX);
        assert_eq!(end.len(), zip64_end + 76 + 22);
    }

    #[test]
    fn a_file_that_outgrows_its_classic_header_still_gets_true_sizes() {
        let mut archive = Archive::new();

        let header = archive.begin("stream.bin", at(0), None, false);
        assert_eq!(u16_at(&header, 4), VERSION_CLASSIC);

        let descriptor = archive.finish(1, 6 * GIB, 6 * GIB);
        assert_eq!(descriptor.len(), 24);
        assert_eq!(u64_at(&descriptor, 8), 6 * GIB);

        let end = archive.end("");
        assert_eq!(u16_at(&end, 6), VERSION_ZIP64);
        assert_eq!(u32_at(&end, 20), u32::MAX);
        assert_eq!(u64_at(&end, 46 + 10 + 4), 6 * GIB);
    }

    #[test]
    fn a_file_just_under_the_limit_stays_classic() {
        let mut archive = Archive::new();

        let header = archive.begin("almost.bin", at(0), Some(MAX_32 - 1), false);
        assert_eq!(u16_at(&header, 4), VERSION_CLASSIC);
        assert_eq!(archive.finish(1, MAX_32 - 1, MAX_32 - 1).len(), 16);

        let header = archive.begin("exactly.bin", at(0), Some(MAX_32), false);
        assert_eq!(u16_at(&header, 4), VERSION_ZIP64);
        assert_eq!(archive.finish(1, MAX_32, MAX_32).len(), 24);
    }

    #[test]
    fn more_files_than_the_classic_format_counts_switch_to_zip64() {
        let fill = |files: u32| {
            let mut archive = Archive::new();

            for file in 0..files {
                archive.begin(&file.to_string(), at(0), Some(0), false);
                archive.finish(0, 0, 0);
            }

            archive.end("")
        };

        let end = fill(65_534);
        let classic_end = end.len() - 22;
        assert_eq!(u32_at(&end, classic_end), END_OF_DIRECTORY);
        assert_eq!(u16_at(&end, classic_end + 10), 65_534);
        assert_ne!(u32_at(&end, classic_end - 20), ZIP64_LOCATOR);

        let end = fill(65_535);
        let classic_end = end.len() - 22;
        assert_eq!(u16_at(&end, classic_end + 10), u16::MAX);
        assert_eq!(u32_at(&end, classic_end - 20), ZIP64_LOCATOR);
        assert_eq!(u32_at(&end, classic_end - 76), ZIP64_END_OF_DIRECTORY);
        assert_eq!(u64_at(&end, classic_end - 76 + 32), 65_535);
        // Every entry is still a classic one. Only the count needed Zip64.
        assert_eq!(u16_at(&end, 6), VERSION_CLASSIC);
    }
}
