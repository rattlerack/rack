//! The one time form rack writes and accepts: RFC 3339 UTC with whole seconds.

use std::fmt;

/// A point in time, in whole seconds since 1970-01-01T00:00:00Z.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time(i64);

impl Time {
    /// The time `seconds` after 1970-01-01T00:00:00Z.
    pub const fn from_unix(seconds: i64) -> Time {
        Time(seconds)
    }

    /// Seconds since 1970-01-01T00:00:00Z.
    pub const fn unix(self) -> i64 {
        self.0
    }

    /// The time `seconds` later.
    pub const fn add(self, seconds: i64) -> Time {
        Time(self.0 + seconds)
    }

    /// The current time, to the second.
    pub fn now() -> Time {
        let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("the clock is after 1970");
        Time(d.as_secs() as i64)
    }
}

impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&format_time(*self))
    }
}

/// Days from 1970-01-01 to the proleptic Gregorian date `y-m-d`.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The proleptic Gregorian date `days` after 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, m, d)
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        4 | 6 | 9 | 11 => 30,
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        _ => 31,
    }
}

/// The UTC time of a calendar date and a time of day, if they name one: a valid proleptic
/// Gregorian date, hours to 23, minutes and seconds to 59.
pub fn from_civil(y: i64, mo: i64, d: i64, h: i64, mi: i64, sec: i64) -> Option<Time> {
    if !(1..=12).contains(&mo) || d < 1 || d > days_in_month(y, mo) || !(0..=23).contains(&h) || !(0..=59).contains(&mi) || !(0..=59).contains(&sec) {
        return None;
    }
    Some(Time(days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + sec))
}

/// Parses an RFC 3339 UTC time with whole seconds, the one form rack writes and accepts:
/// `YYYY-MM-DDTHH:MM:SSZ`, from 1970 on.
pub fn parse_time(s: &str) -> Result<Time, String> {
    let bad = || format!("{s:?} is not an RFC 3339 UTC time of the form YYYY-MM-DDTHH:MM:SSZ");
    let b = s.as_bytes();
    if b.len() != 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || b[19] != b'Z' {
        return Err(bad());
    }
    let num = |from: usize, to: usize| -> Option<i64> {
        b[from..to].iter().try_fold(0i64, |n, &c| c.is_ascii_digit().then(|| n * 10 + (c - b'0') as i64))
    };
    let (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(sec)) =
        (num(0, 4), num(5, 7), num(8, 10), num(11, 13), num(14, 16), num(17, 19))
    else {
        return Err(bad());
    };
    let Some(Time(t)) = from_civil(y, mo, d, h, mi, sec) else {
        return Err(bad());
    };
    if t < 0 {
        return Err(format!("{s:?} is before 1970-01-01T00:00:00Z"));
    }
    Ok(Time(t))
}

/// Writes `t` in the form [`parse_time`] reads.
pub fn format_time(t: Time) -> String {
    let days = t.0.div_euclid(86400);
    let secs = t.0.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs / 60 % 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_parse_and_format_in_one_form() {
        for (s, unix) in [
            ("1970-01-01T00:00:00Z", 0),
            ("2026-12-19T00:00:00Z", 1797638400),
            ("2000-02-29T23:59:59Z", 951868799),
            ("2027-01-04T04:20:00Z", 1799036400),
            ("9999-12-31T23:59:59Z", 253402300799),
        ] {
            assert_eq!(parse_time(s), Ok(Time(unix)), "{s}");
            assert_eq!(format_time(Time(unix)), s);
        }
        for s in [
            "1969-12-31T23:59:59Z",
            "2026-12-19T00:00:00+00:00",
            "2026-12-19T00:00:00.5Z",
            "2026-12-19 00:00:00Z",
            "2026-12-19T00:00:00z",
            "2026-13-01T00:00:00Z",
            "2026-02-29T00:00:00Z",
            "2026-04-31T00:00:00Z",
            "2026-12-19T24:00:00Z",
            "2026-12-19T00:60:00Z",
            "2026-12-19T00:00:60Z",
            "2026-12-00T00:00:00Z",
            "+026-12-19T00:00:00Z",
            "2026-1-19T00:00:00Z",
            "",
        ] {
            assert!(parse_time(s).is_err(), "{s} parsed");
        }
    }
}
