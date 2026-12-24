//! The local time of day, without a time-zone crate.
//!
//! Linux keeps the computer's time zone in `/etc/localtime`, a small file in the standard
//! "TZif" format: a list of the moments the clocks change (to and from summer time) with the
//! offset from UTC after each, followed by a rule (such as `PST8PDT,M3.2.0,M11.1.0`) for dates
//! after the list ends. [`local_time`] reads it to turn the UTC clock into the local time.
//! Without the file (or if it can't be read), UTC is used.
//!
//! Windows has no such file; it keeps the offset in force right now in its registry (its settings
//! database), which [`windows_offset`] asks for. Past times get today's offset too, so a time from
//! the other half of the year can be an hour off there.

use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::quiet_command::quiet_command;

/// Where the time-zone file lives.
const ZONE_FILE: &str = "/etc/localtime";
/// Where Windows keeps its time zone.
const WINDOWS_ZONE_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\TimeZoneInformation";
/// Seconds in an hour and a day.
const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

/// The offset last read, and the UTC hour it was read in (`unix seconds / HOUR`), so the file is
/// read at most once an hour rather than every frame. (A `Mutex` is a lock that lets one part
/// of the program at a time use the value inside, so it can be shared safely.)
static CACHED: Mutex<Option<(i64, i64)>> = Mutex::new(None);

/// A local moment: the time of day and the day of the year.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalTime {
	/// Hours after midnight (0 up to 24, with fractions).
	pub hour: f32,
	/// Days since 1 January (0 on 1 January, up to 365 on 31 December in a leap year).
	pub day: f32,
}

/// The local time right now.
pub fn local_time() -> LocalTime {
	let now = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |since| since.as_secs() as i64);
	let local = now + local_offset(now);
	LocalTime {
		hour: hour_of_day(local),
		day: day_of_year(local),
	}
}

/// A local date and time of day, to the minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTime {
	pub year: i64,
	/// 1 to 12.
	pub month: i64,
	/// 1 to 31.
	pub day: i64,
	/// 0 to 23.
	pub hour: i64,
	/// 0 to 59.
	pub minute: i64,
}

/// The local date and time at `unix` seconds after 1 January 1970 (UTC), using the computer's
/// time zone.
pub fn local_datetime(unix: u64) -> LocalDateTime {
	let unix = unix as i64;
	date_time_at(unix + local_offset(unix))
}

/// The calendar date and time of day at `seconds` after midnight on 1 January 1970, with no
/// time zone applied.
fn date_time_at(seconds: i64) -> LocalDateTime {
	let year = year_of(seconds);
	let day_number = seconds.div_euclid(DAY);
	// The month is the last one that has already started by this day.
	let month = (1..=12)
		.rev()
		.find(|&m| days_from_civil(year, m, 1) <= day_number)
		.unwrap_or(1);
	let time_of_day = seconds.rem_euclid(DAY);
	LocalDateTime {
		year,
		month,
		day: day_number - days_from_civil(year, month, 1) + 1,
		hour: time_of_day / HOUR,
		minute: time_of_day % HOUR / 60,
	}
}

/// The day of the year (0 on 1 January) at `seconds` after midnight on 1 January 1970.
fn day_of_year(seconds: i64) -> f32 {
	let days = seconds.div_euclid(DAY);
	(days - days_from_civil(year_of(seconds), 1, 1)) as f32
}

/// The hour of the day (0 up to 24) at `seconds` after midnight on 1 January 1970.
fn hour_of_day(seconds: i64) -> f32 {
	seconds.rem_euclid(DAY) as f32 / HOUR as f32
}

/// The local offset from UTC (seconds, east positive) at `unix` seconds, from the time-zone
/// file, remembered for the rest of the hour. 0 (UTC) if the file can't be read.
fn local_offset(unix: i64) -> i64 {
	if cfg!(target_os = "windows") {
		return windows_offset();
	}
	let hour = unix.div_euclid(HOUR);
	if let Ok(cached) = CACHED.lock()
		&& let Some((read_in, offset)) = *cached
		&& read_in == hour
	{
		return offset;
	}
	let offset = std::fs::read(ZONE_FILE)
		.ok()
		.and_then(|bytes| offset_from_zone_file(&bytes, unix))
		.unwrap_or(0);
	if let Ok(mut cached) = CACHED.lock() {
		*cached = Some((hour, offset));
	}
	offset
}

/// The offset from UTC (seconds, east positive) Windows uses now, asked for once an hour. 0 (UTC)
/// if it can't be found.
fn windows_offset() -> i64 {
	static ASKED: Mutex<Option<(Instant, i64)>> = Mutex::new(None);
	let Ok(mut asked) = ASKED.lock() else {
		return 0;
	};
	if let Some((when, offset)) = *asked
		&& when.elapsed() < Duration::from_secs(HOUR as u64)
	{
		return offset;
	}
	let offset = quiet_command("reg")
		.args(["query", WINDOWS_ZONE_KEY, "/v", "ActiveTimeBias"])
		.output()
		.ok()
		.and_then(|output| offset_from_registry(&String::from_utf8_lossy(&output.stdout)))
		.unwrap_or(0);
	*asked = Some((Instant::now(), offset));
	offset
}

/// The offset (seconds, east positive) in what `reg query` prints for `ActiveTimeBias`: a line
/// such as `ActiveTimeBias    REG_DWORD    0xffffffc4`. The number is in minutes, west positive,
/// with negative ones written as 32-bit two's complement (this one is -60: UTC+1).
fn offset_from_registry(text: &str) -> Option<i64> {
	let line = text.lines().find(|line| line.contains("ActiveTimeBias"))?;
	let hex = line.split_whitespace().last()?.strip_prefix("0x")?;
	let minutes_west = u32::from_str_radix(hex, 16).ok()?.cast_signed();
	Some(-i64::from(minutes_west) * 60)
}

/// The offset from UTC (seconds, east positive) at `unix` seconds in the TZif file `bytes`, or
/// `None` if they aren't a TZif file this understands.
fn offset_from_zone_file(bytes: &[u8], unix: i64) -> Option<i64> {
	let first = Header::read(bytes)?;
	// Version 2 and later files repeat the data with 64-bit times, then end with the rule.
	if first.version == 0 {
		return first.offset_at(bytes, Header::SIZE, 4, unix);
	}
	let second_at = Header::SIZE + first.data_size(4);
	let second = Header::read(bytes.get(second_at..)?)?;
	let data_at = second_at + Header::SIZE;
	let after_list = second.after_last_change(bytes, data_at, unix)?;
	if after_list {
		let footer = bytes.get(data_at + second.data_size(8)..)?;
		let rule = std::str::from_utf8(footer).ok()?.trim();
		if let Some(offset) = Rule::parse(rule).map(|rule| rule.offset_at(unix)) {
			return Some(offset);
		}
	}
	second.offset_at(bytes, data_at, 8, unix)
}

/// A TZif header: the format version and how many of each kind of entry follow.
#[derive(Debug, Clone, Copy)]
struct Header {
	version: u8,
	ut_flags: usize,
	std_flags: usize,
	leaps: usize,
	changes: usize,
	kinds: usize,
	name_bytes: usize,
}

impl Header {
	const SIZE: usize = 44;

	fn read(bytes: &[u8]) -> Option<Self> {
		if bytes.get(..4)? != b"TZif" {
			return None;
		}
		let count = |at: usize| -> Option<usize> {
			let field: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
			usize::try_from(u32::from_be_bytes(field)).ok()
		};
		let version = match *bytes.get(4)? {
			0 => 0,
			v @ b'2'..=b'9' => v - b'0',
			_ => return None,
		};
		Some(Header {
			version,
			ut_flags: count(20)?,
			std_flags: count(24)?,
			leaps: count(28)?,
			changes: count(32)?,
			kinds: count(36)?,
			name_bytes: count(40)?,
		})
	}

	/// How many bytes of data follow the header, with times `time_size` bytes long.
	fn data_size(self, time_size: usize) -> usize {
		self.changes * time_size
			+ self.changes
			+ self.kinds * 6
			+ self.name_bytes
			+ self.leaps * (time_size + 4)
			+ self.std_flags
			+ self.ut_flags
	}

	/// The moment of clock change `index`, in the data starting at `data_at`.
	fn change_time(
		self,
		bytes: &[u8],
		data_at: usize,
		time_size: usize,
		index: usize,
	) -> Option<i64> {
		let at = data_at + index * time_size;
		let field = bytes.get(at..at + time_size)?;
		Some(if time_size == 8 {
			i64::from_be_bytes(field.try_into().ok()?)
		} else {
			i64::from(i32::from_be_bytes(field.try_into().ok()?))
		})
	}

	/// Whether `unix` is at or after the last clock change listed (or there are none).
	fn after_last_change(self, bytes: &[u8], data_at: usize, unix: i64) -> Option<bool> {
		match self.changes.checked_sub(1) {
			None => Some(true),
			Some(last) => Some(unix >= self.change_time(bytes, data_at, 8, last)?),
		}
	}

	/// The offset in force at `unix`: the one set by the last clock change at or before it (or,
	/// before the first change, the file's first kind of time).
	fn offset_at(self, bytes: &[u8], data_at: usize, time_size: usize, unix: i64) -> Option<i64> {
		let mut kind = 0;
		for index in 0..self.changes {
			if self.change_time(bytes, data_at, time_size, index)? > unix {
				break;
			}
			kind = usize::from(*bytes.get(data_at + self.changes * time_size + index)?);
		}
		let kinds_at = data_at + self.changes * time_size + self.changes;
		let at = kinds_at + kind * 6;
		let field: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
		Some(i64::from(i32::from_be_bytes(field)))
	}
}

/// A time-zone rule like `PST8PDT,M3.2.0,M11.1.0`: standard time 8 hours behind UTC (written
/// west-positive, the POSIX way), summer time an hour ahead of that, starting on the second
/// Sunday of March and ending on the first Sunday of November, each at 02:00 local time.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Rule {
	/// Offsets from UTC (seconds, east positive) in standard and summer time.
	standard: i64,
	summer: i64,
	/// When summer time starts and ends, if it does.
	change: Option<(Change, Change)>,
}

/// A yearly clock change: the `day` of the week (0 Sunday) in `week` 1 to 5 (5 the last) of
/// `month` 1 to 12, at `time` seconds after local midnight.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Change {
	month: i64,
	week: i64,
	day: i64,
	time: i64,
}

impl Rule {
	/// Read a rule, or `None` for one this doesn't understand.
	fn parse(text: &str) -> Option<Rule> {
		let mut rest = text;
		skip_name(&mut rest)?;
		let standard = -read_offset(&mut rest)?;
		if rest.is_empty() {
			return Some(Rule {
				standard,
				summer: standard,
				change: None,
			});
		}
		skip_name(&mut rest)?;
		let summer = if rest.starts_with(',') {
			standard + HOUR
		} else {
			-read_offset(&mut rest)?
		};
		let mut parts = rest.strip_prefix(',')?.split(',');
		let start = Change::parse(parts.next()?)?;
		let end = Change::parse(parts.next()?)?;
		Some(Rule {
			standard,
			summer,
			change: Some((start, end)),
		})
	}

	/// The offset from UTC (seconds, east positive) at `unix` seconds under this rule.
	fn offset_at(self, unix: i64) -> i64 {
		let Some((start, end)) = self.change else {
			return self.standard;
		};
		let year = year_of(unix + self.standard);
		// Summer time starts by the standard-time clock and ends by the summer-time one.
		let starts = start.moment(year) - self.standard;
		let ends = end.moment(year) - self.summer;
		let summer = if starts < ends {
			unix >= starts && unix < ends
		} else {
			// South of the equator, summer runs over the new year.
			unix >= starts || unix < ends
		};
		if summer { self.summer } else { self.standard }
	}
}

impl Change {
	/// Read `Mm.w.d` or `Mm.w.d/time`. (Rules can also give days of the year, `Jn` or `n`, but
	/// no current time zone uses them.)
	fn parse(text: &str) -> Option<Change> {
		let (date, time) = match text.split_once('/') {
			Some((date, time)) => (date, read_time(time)?),
			None => (text, 2 * HOUR),
		};
		let mut fields = date.strip_prefix('M')?.split('.');
		let mut next = || fields.next()?.parse::<i64>().ok();
		let (month, week, day) = (next()?, next()?, next()?);
		let valid = (1..=12).contains(&month) && (1..=5).contains(&week) && (0..=6).contains(&day);
		valid.then_some(Change {
			month,
			week,
			day,
			time,
		})
	}

	/// The local moment of this change in `year`, in seconds after local midnight on
	/// 1 January 1970.
	fn moment(self, year: i64) -> i64 {
		let first = days_from_civil(year, self.month, 1);
		// 1 January 1970 was a Thursday (day 4).
		let first_weekday = (first + 4).rem_euclid(7);
		let mut date = 1 + (self.day - first_weekday).rem_euclid(7) + 7 * (self.week - 1);
		let length = days_from_civil(year, self.month + 1, 1) - first;
		while date > length {
			date -= 7;
		}
		(first + date - 1) * DAY + self.time
	}
}

/// Step past a zone name: letters, or anything inside `<` and `>` (such as `<+03>`).
fn skip_name(text: &mut &str) -> Option<()> {
	if let Some(inside) = text.strip_prefix('<') {
		*text = &inside[inside.find('>')? + 1..];
		return Some(());
	}
	let letters = text
		.find(|c: char| !c.is_ascii_alphabetic())
		.unwrap_or(text.len());
	(letters >= 3).then(|| *text = &text[letters..])
}

/// Read an offset like `8`, `-1`, `+5:30` or `-10:30:00` as seconds (west positive, as written).
fn read_offset(text: &mut &str) -> Option<i64> {
	let end = text
		.find(|c: char| !(c.is_ascii_digit() || c == ':' || c == '+' || c == '-'))
		.unwrap_or(text.len());
	let offset = read_time(&text[..end])?;
	*text = &text[end..];
	Some(offset)
}

/// Read a time like `2`, `-1`, `+5:30` or `26:00:00` as seconds.
fn read_time(text: &str) -> Option<i64> {
	let (sign, digits) = match text.strip_prefix('-') {
		Some(rest) => (-1, rest),
		None => (1, text.strip_prefix('+').unwrap_or(text)),
	};
	let mut seconds = 0;
	for (part, scale) in digits.split(':').zip([HOUR, 60, 1]) {
		seconds += part.parse::<i64>().ok()? * scale;
	}
	Some(sign * seconds)
}

/// Days from 1 January 1970 to `day` of `month` (1 to 12; 13 is January of the next year) in
/// `year`, with the usual "days from civil" arithmetic (years made to start in March, so the
/// leap day falls at the end).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
	let (year, month) = if month > 12 {
		(year + 1, month - 12)
	} else {
		(year, month)
	};
	let year = if month <= 2 { year - 1 } else { year };
	let era = year.div_euclid(400);
	let year_of_era = year - era * 400;
	let march_month = (month + 9) % 12;
	let day_of_year = (153 * march_month + 2) / 5 + day - 1;
	let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
	era * 146_097 + day_of_era - 719_468
}

/// The calendar year of the local moment `seconds` after local midnight on 1 January 1970.
fn year_of(seconds: i64) -> i64 {
	let days = seconds.div_euclid(DAY);
	// Start from a guess and correct it: a year is never off by more than one either way.
	let mut year = 1970 + days.div_euclid(365);
	while days_from_civil(year, 1, 1) > days {
		year -= 1;
	}
	while days_from_civil(year + 1, 1, 1) <= days {
		year += 1;
	}
	year
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn windows_offsets_are_read_from_the_registry() {
		let printed = |value: &str| {
			format!("\r\n{WINDOWS_ZONE_KEY}\r\n    ActiveTimeBias    REG_DWORD    {value}\r\n\r\n")
		};
		// UTC-8 (480 minutes west), UTC+1 and UTC.
		assert_eq!(offset_from_registry(&printed("0x1e0")), Some(-8 * HOUR));
		assert_eq!(offset_from_registry(&printed("0xffffffc4")), Some(HOUR));
		assert_eq!(offset_from_registry(&printed("0x0")), Some(0));
		assert_eq!(offset_from_registry("ERROR: not found"), None);
	}

	#[test]
	fn date_and_time_from_seconds() {
		let at = |year, month, day, hour, minute| LocalDateTime {
			year,
			month,
			day,
			hour,
			minute,
		};
		assert_eq!(date_time_at(0), at(1970, 1, 1, 0, 0));
		// The last second of 2024, and the first of 2025.
		assert_eq!(date_time_at(1_735_689_599), at(2024, 12, 31, 23, 59));
		assert_eq!(date_time_at(1_735_689_600), at(2025, 1, 1, 0, 0));
		// A leap day, and the day after it.
		assert_eq!(date_time_at(1_709_210_096), at(2024, 2, 29, 12, 34));
		assert_eq!(date_time_at(1_709_251_200), at(2024, 3, 1, 0, 0));
	}

	#[test]
	fn calendar_days_count_from_1970() {
		assert_eq!(days_from_civil(1970, 1, 1), 0);
		assert_eq!(days_from_civil(2000, 3, 1), 11_017);
		assert_eq!(days_from_civil(2024, 2, 29), 19_782);
		// Month 13 is January of the next year.
		assert_eq!(days_from_civil(2024, 13, 1), days_from_civil(2025, 1, 1));
		assert_eq!(year_of(0), 1970);
		assert_eq!(year_of(1_735_689_599), 2024); // the last second of 2024
		assert_eq!(year_of(1_735_689_600), 2025);
	}

	#[test]
	fn us_pacific_changes_its_clocks_in_march_and_november() {
		let rule = Rule::parse("PST8PDT,M3.2.0,M11.1.0").expect("a valid rule");
		assert_eq!(rule.offset_at(1_705_320_000), -8 * HOUR); // 15 January 2024
		assert_eq!(rule.offset_at(1_719_835_200), -7 * HOUR); // 1 July 2024
		// Summer time starts at 02:00 PST on Sunday 10 March 2024, which is 10:00 UTC.
		assert_eq!(rule.offset_at(1_710_064_799), -8 * HOUR);
		assert_eq!(rule.offset_at(1_710_064_800), -7 * HOUR);
		// It ends at 02:00 PDT on Sunday 3 November 2024, which is 09:00 UTC.
		assert_eq!(rule.offset_at(1_730_624_399), -7 * HOUR);
		assert_eq!(rule.offset_at(1_730_624_400), -8 * HOUR);
	}

	#[test]
	fn the_last_sunday_rule_and_changes_at_other_hours() {
		let rule = Rule::parse("GMT0BST,M3.5.0/1,M10.5.0").expect("a valid rule");
		assert_eq!(rule.offset_at(1_719_835_200), HOUR); // 1 July 2024
		assert_eq!(rule.offset_at(1_733_011_200), 0); // 1 December 2024
		// Summer time starts at 01:00 GMT on Sunday 31 March 2024.
		assert_eq!(rule.offset_at(1_711_846_799), 0);
		assert_eq!(rule.offset_at(1_711_846_800), HOUR);
	}

	#[test]
	fn southern_summers_run_over_the_new_year() {
		let rule = Rule::parse("AEST-10AEDT,M10.1.0,M4.1.0/3").expect("a valid rule");
		assert_eq!(rule.offset_at(1_705_320_000), 11 * HOUR); // 15 January 2024
		assert_eq!(rule.offset_at(1_719_835_200), 10 * HOUR); // 1 July 2024
	}

	#[test]
	fn zones_without_summer_time_and_odd_names() {
		assert_eq!(
			Rule::parse("<+03>-3").map(|r| r.offset_at(0)),
			Some(3 * HOUR)
		);
		assert_eq!(
			Rule::parse("IST-5:30").map(|r| r.offset_at(0)),
			Some(5 * HOUR + 30 * 60)
		);
		assert_eq!(Rule::parse("UTC0").map(|r| r.offset_at(0)), Some(0));
		assert_eq!(Rule::parse("nonsense"), None);
		assert_eq!(Rule::parse("PST8PDT,J60,J300"), None);
	}

	/// A small version 2 TZif file: two kinds of time (UTC-8 and UTC-7), clock changes at
	/// `changes` (alternating, starting with UTC-7), and `rule` at the end.
	fn zone_file(changes: &[i64], rule: &str) -> Vec<u8> {
		let header = |count: usize| {
			let mut header = b"TZif2".to_vec();
			header.extend([0; 15]);
			for n in [0, 0, 0, count, 2, 8] {
				header.extend((n as u32).to_be_bytes());
			}
			header
		};
		let kinds = |bytes: &mut Vec<u8>| {
			for (offset, name) in [(-8 * HOUR, 0u8), (-7 * HOUR, 4)] {
				bytes.extend((offset as i32).to_be_bytes());
				bytes.extend([u8::from(name == 4), name]);
			}
			bytes.extend(b"PST\0PDT\0");
		};
		let mut bytes = header(changes.len());
		for &moment in changes {
			bytes.extend((moment as i32).to_be_bytes());
		}
		for i in 0..changes.len() {
			bytes.push(((i + 1) % 2) as u8);
		}
		kinds(&mut bytes);
		bytes.extend(header(changes.len()));
		for &moment in changes {
			bytes.extend(moment.to_be_bytes());
		}
		for i in 0..changes.len() {
			bytes.push(((i + 1) % 2) as u8);
		}
		kinds(&mut bytes);
		bytes.extend(format!("\n{rule}\n").as_bytes());
		bytes
	}

	#[test]
	fn zone_files_give_the_offset_from_their_list_of_changes() {
		// Summer time from 10 March to 3 November 2024 (UTC moments).
		let file = zone_file(&[1_710_064_800, 1_730_624_400], "PST8PDT,M3.2.0,M11.1.0");
		let at = |unix: i64| offset_from_zone_file(&file, unix);
		assert_eq!(at(1_705_320_000), Some(-8 * HOUR)); // before the first change
		assert_eq!(at(1_719_835_200), Some(-7 * HOUR)); // between them
		// After the list ends, the rule takes over: July 2030 is summer time again.
		assert_eq!(at(1_909_224_000), Some(-7 * HOUR));
	}

	#[test]
	fn files_that_are_not_zone_files_are_refused() {
		assert_eq!(offset_from_zone_file(b"", 0), None);
		assert_eq!(offset_from_zone_file(b"not a zone file at all", 0), None);
		let mut cut_short = zone_file(&[1_710_064_800], "PST8PDT,M3.2.0,M11.1.0");
		cut_short.truncate(60);
		assert_eq!(offset_from_zone_file(&cut_short, 0), None);
	}

	#[test]
	fn days_of_the_year_start_from_1_january() {
		assert_eq!(day_of_year(0), 0.0); // 1 January 1970
		assert_eq!(day_of_year(1_719_835_200), 182.0); // 1 July 2024, a leap year
		assert_eq!(day_of_year(1_735_689_599), 365.0); // 31 December 2024
		assert_eq!(day_of_year(1_735_689_600), 0.0); // 1 January 2025
	}

	#[test]
	fn hours_of_the_day_wrap_round_midnight() {
		assert_eq!(hour_of_day(0), 0.0);
		assert_eq!(hour_of_day(DAY + 6 * HOUR), 6.0);
		assert_eq!(hour_of_day(-HOUR), 23.0);
		assert!((hour_of_day(HOUR / 2) - 0.5).abs() < 1e-6);
	}
}
