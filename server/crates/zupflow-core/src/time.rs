//! Instants: milliseconds since the Unix epoch, UTC. Stored as that integer,
//! shown in the API as ISO 8601 with milliseconds and a `Z`, the way the
//! contract's `Instant` is written: `2026-10-05T12:34:56.789Z`.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Timestamp(i64);

impl Timestamp {
    pub fn now() -> Self {
        Self(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX)),
        )
    }

    /// From a stored value.
    pub fn from_millis(millis: i64) -> Self {
        Self(millis)
    }

    pub fn millis(self) -> i64 {
        self.0
    }

    /// An instant written as the contract's `Instant` takes it: ISO 8601 in
    /// UTC, `YYYY-MM-DDTHH:MM:SS`, optional fractional seconds (kept to the
    /// millisecond), and `Z`. `None` for anything else, an offset included.
    pub fn parse(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        let digits = |range: std::ops::Range<usize>| -> Option<i64> {
            let part = text.get(range)?;
            (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| part.parse().ok())
                .flatten()
        };
        if bytes.len() < 20 || bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
            return None;
        }
        if bytes.get(10) != Some(&b'T') || bytes.get(13) != Some(&b':') || bytes.get(16) != Some(&b':') {
            return None;
        }
        let (year, month, day) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
        let (hour, minute, second) = (digits(11..13)?, digits(14..16)?, digits(17..19)?);
        let rest = text.get(19..)?.strip_suffix('Z')?;
        let milli = match rest.strip_prefix('.') {
            None if rest.is_empty() => 0,
            Some(fraction) if !fraction.is_empty() && fraction.bytes().all(|byte| byte.is_ascii_digit()) => {
                let kept: String = fraction.chars().chain("00".chars()).take(3).collect();
                kept.parse().ok()?
            }
            _ => return None,
        };
        let days_in_month = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
            2 => 28,
            _ => return None,
        };
        if day < 1 || day > days_in_month || hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        let days = days_from_civil(year, month, day);
        Some(Self(
            ((days * 24 + hour) * 60 + minute) * 60_000 + second * 1_000 + milli,
        ))
    }
}

/// A civil date (proleptic Gregorian) to days since 1970-01-01, after
/// Howard Hinnant's `days_from_civil`.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Where the time comes from. Every deployment reads the system's clock;
/// tests bring one they move themselves, so leases and delays expire exactly
/// when a test says.
pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
}

/// The system's clock: [`Timestamp::now`].
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// Days since 1970-01-01 to a civil date (proleptic Gregorian), after
/// Howard Hinnant's `civil_from_days`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    // Both are in range by construction: day 1..=31, month 1..=12.
    (year, u32::try_from(month).unwrap_or(1), u32::try_from(day).unwrap_or(1))
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.0.div_euclid(86_400_000);
        let in_day = self.0.rem_euclid(86_400_000);
        let (year, month, day) = civil_from_days(days);
        let (hour, minute) = (in_day / 3_600_000, in_day / 60_000 % 60);
        let (second, milli) = (in_day / 1_000 % 60, in_day % 1_000);
        write!(
            f,
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{milli:03}Z"
        )
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_contract_format_back() {
        for millis in [
            0,
            1_791_203_696_789,
            951_782_400_000,
            1_767_225_599_999,
            1_709_164_800_000,
        ] {
            let at = Timestamp::from_millis(millis);
            assert_eq!(Timestamp::parse(&at.to_string()), Some(at));
        }
        assert_eq!(
            Timestamp::parse("2026-10-05T12:34:56Z"),
            Some(Timestamp::from_millis(1_791_203_696_000))
        );
        assert_eq!(
            Timestamp::parse("2026-10-05T12:34:56.7891234Z"),
            Some(Timestamp::from_millis(1_791_203_696_789))
        );
        assert_eq!(
            Timestamp::parse("2026-10-05T12:34:56.7Z"),
            Some(Timestamp::from_millis(1_791_203_696_700))
        );
        for refused in [
            "2026-10-05T12:34:56",
            "2026-10-05T12:34:56+00:00",
            "2026-10-05 12:34:56Z",
            "2026-02-30T00:00:00Z",
            "2025-02-29T00:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-10-05T24:00:00Z",
            "2026-10-05T12:34:56.Z",
            "2026-1-05T12:34:56Z",
            "yesterday",
            "",
        ] {
            assert_eq!(Timestamp::parse(refused), None, "{refused}");
        }
    }

    #[test]
    fn writes_the_contract_format() {
        assert_eq!(Timestamp::from_millis(0).to_string(), "1970-01-01T00:00:00.000Z");
        // 2026-10-05T12:34:56.789Z
        assert_eq!(
            Timestamp::from_millis(1_791_203_696_789).to_string(),
            "2026-10-05T12:34:56.789Z"
        );
        // A leap day, and the last millisecond of a year.
        assert_eq!(
            Timestamp::from_millis(951_782_400_000).to_string(),
            "2000-02-29T00:00:00.000Z"
        );
        assert_eq!(
            Timestamp::from_millis(1_767_225_599_999).to_string(),
            "2025-12-31T23:59:59.999Z"
        );
        assert_eq!(
            serde_json::to_value(Timestamp::from_millis(0)).expect("serializes"),
            serde_json::json!("1970-01-01T00:00:00.000Z")
        );
    }
}
