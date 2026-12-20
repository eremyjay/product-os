//! Lightweight UTC timestamp type backed by [`std::time::SystemTime`].
//!
//! Serializes to/from RFC 3339 strings (e.g. `"2025-01-15T12:34:56.789Z"`) for
//! JSON wire-format compatibility with the daemon protocol and persisted job files.

use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// A UTC timestamp with sub-second precision.
///
/// Wraps [`SystemTime`] and provides RFC 3339 (de)serialization so that JSON
/// output matches the format previously produced by `chrono::DateTime<Utc>`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(SystemTime);

impl Timestamp {
    /// Returns the current UTC time.
    pub fn now() -> Self {
        Self(SystemTime::now())
    }

    /// Creates a `Timestamp` from a [`SystemTime`].
    pub fn from_system_time(t: SystemTime) -> Self {
        Self(t)
    }

    /// Returns the inner [`SystemTime`].
    pub fn as_system_time(&self) -> SystemTime {
        self.0
    }

    /// Formats the timestamp as an RFC 3339 string (e.g. `2025-01-15T12:34:56.789Z`).
    pub fn to_rfc3339(&self) -> String {
        let duration = self.0.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);

        let total_secs = duration.as_secs();
        let nanos = duration.subsec_nanos();

        let (year, month, day, hour, min, sec) = secs_to_datetime(total_secs);

        if nanos == 0 {
            format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
                year, month, day, hour, min, sec
            )
        } else {
            let millis = nanos / 1_000_000;
            if nanos.is_multiple_of(1_000_000) {
                format!(
                    "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
                    year, month, day, hour, min, sec, millis
                )
            } else {
                let micros = nanos / 1_000;
                if nanos.is_multiple_of(1_000) {
                    format!(
                        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}Z",
                        year, month, day, hour, min, sec, micros
                    )
                } else {
                    format!(
                        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:09}Z",
                        year, month, day, hour, min, sec, nanos
                    )
                }
            }
        }
    }

    /// Formats the timestamp using a subset of strftime-style specifiers.
    ///
    /// Supported specifiers: `%Y` (4-digit year), `%m` (month), `%d` (day),
    /// `%H` (hour), `%M` (minute), `%S` (second). All other characters are
    /// passed through literally.
    pub fn format(&self, fmt: &str) -> String {
        let duration = self.0.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
        let (year, month, day, hour, min, sec) = secs_to_datetime(duration.as_secs());

        let mut result = String::with_capacity(fmt.len() + 8);
        let bytes = fmt.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 1 < bytes.len() {
                match bytes[i + 1] {
                    b'Y' => {
                        result.push_str(&format!("{:04}", year));
                        i += 2;
                    }
                    b'm' => {
                        result.push_str(&format!("{:02}", month));
                        i += 2;
                    }
                    b'd' => {
                        result.push_str(&format!("{:02}", day));
                        i += 2;
                    }
                    b'H' => {
                        result.push_str(&format!("{:02}", hour));
                        i += 2;
                    }
                    b'M' => {
                        result.push_str(&format!("{:02}", min));
                        i += 2;
                    }
                    b'S' => {
                        result.push_str(&format!("{:02}", sec));
                        i += 2;
                    }
                    b'%' => {
                        result.push('%');
                        i += 2;
                    }
                    _ => {
                        result.push('%');
                        i += 1;
                    }
                }
            } else {
                result.push(bytes[i] as char);
                i += 1;
            }
        }
        result
    }

    /// Parses an RFC 3339 string into a `Timestamp`.
    ///
    /// Accepts formats like:
    /// - `2025-01-15T12:34:56Z`
    /// - `2025-01-15T12:34:56.123Z`
    /// - `2025-01-15T12:34:56.123456Z`
    /// - `2025-01-15T12:34:56.123456789Z`
    /// - `2025-01-15T12:34:56+00:00`
    fn from_rfc3339(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if s.len() < 20 {
            return Err(format!("timestamp too short: {:?}", s));
        }

        let year: u32 = s[0..4]
            .parse()
            .map_err(|e| format!("invalid year: {}", e))?;
        if s.as_bytes()[4] != b'-' {
            return Err("expected '-' after year".into());
        }
        let month: u32 = s[5..7]
            .parse()
            .map_err(|e| format!("invalid month: {}", e))?;
        if s.as_bytes()[7] != b'-' {
            return Err("expected '-' after month".into());
        }
        let day: u32 = s[8..10]
            .parse()
            .map_err(|e| format!("invalid day: {}", e))?;
        if s.as_bytes()[10] != b'T' && s.as_bytes()[10] != b't' {
            return Err("expected 'T' separator".into());
        }
        let hour: u32 = s[11..13]
            .parse()
            .map_err(|e| format!("invalid hour: {}", e))?;
        if s.as_bytes()[13] != b':' {
            return Err("expected ':' after hour".into());
        }
        let min: u32 = s[14..16]
            .parse()
            .map_err(|e| format!("invalid minute: {}", e))?;
        if s.as_bytes()[16] != b':' {
            return Err("expected ':' after minute".into());
        }
        let sec: u32 = s[17..19]
            .parse()
            .map_err(|e| format!("invalid second: {}", e))?;

        let rest = &s[19..];

        let (nanos, tz_part) = if let Some(stripped) = rest.strip_prefix('.') {
            let tz_start = stripped
                .find(['Z', 'z', '+', '-'])
                .ok_or_else(|| "missing timezone".to_string())?;
            let frac_str = &stripped[..tz_start];
            let nanos = parse_fractional_nanos(frac_str)?;
            (nanos, &stripped[tz_start..])
        } else {
            (0u32, rest)
        };

        // Validate timezone is UTC (Z or +00:00)
        match tz_part {
            "Z" | "z" | "+00:00" | "-00:00" => {}
            other => {
                return Err(format!(
                    "unsupported timezone offset: {:?} (only UTC supported)",
                    other
                ))
            }
        }

        let epoch_secs = datetime_to_secs(year, month, day, hour, min, sec)
            .ok_or_else(|| "invalid date/time values".to_string())?;

        let duration = Duration::new(epoch_secs, nanos);
        Ok(Self(UNIX_EPOCH + duration))
    }
}

fn parse_fractional_nanos(frac: &str) -> Result<u32, String> {
    if frac.is_empty() || frac.len() > 9 {
        return Err(format!("invalid fractional seconds: {:?}", frac));
    }
    let mut padded = String::from(frac);
    while padded.len() < 9 {
        padded.push('0');
    }
    padded
        .parse::<u32>()
        .map_err(|e| format!("invalid fractional seconds: {}", e))
}

impl fmt::Debug for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Timestamp({})", self.to_rfc3339())
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_rfc3339())
    }
}

impl Serialize for Timestamp {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_rfc3339())
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::from_rfc3339(&s).map_err(serde::de::Error::custom)
    }
}

// ---------------------------------------------------------------------------
// Calendar arithmetic (UTC only, no timezone handling needed)
// ---------------------------------------------------------------------------

fn is_leap_year(year: u32) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn days_in_year(year: u32) -> u32 {
    if is_leap_year(year) {
        366
    } else {
        365
    }
}

/// Convert a Unix timestamp (seconds since epoch) to (year, month, day, hour, min, sec).
fn secs_to_datetime(total_secs: u64) -> (u32, u32, u32, u32, u32, u32) {
    let sec = (total_secs % 60) as u32;
    let total_mins = total_secs / 60;
    let min = (total_mins % 60) as u32;
    let total_hours = total_mins / 60;
    let hour = (total_hours % 24) as u32;
    let mut remaining_days = (total_hours / 24) as u32;

    let mut year = 1970u32;
    loop {
        let dy = days_in_year(year);
        if remaining_days < dy {
            break;
        }
        remaining_days -= dy;
        year += 1;
    }

    let mut month = 1u32;
    loop {
        let dm = days_in_month(year, month);
        if remaining_days < dm {
            break;
        }
        remaining_days -= dm;
        month += 1;
    }

    let day = remaining_days + 1;

    (year, month, day, hour, min, sec)
}

/// Convert (year, month, day, hour, min, sec) to seconds since Unix epoch.
fn datetime_to_secs(year: u32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> Option<u64> {
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    if hour > 23 || min > 59 || sec > 60 {
        return None;
    }

    let mut days = 0u64;
    for y in 1970..year {
        days += days_in_year(y) as u64;
    }
    for m in 1..month {
        days += days_in_month(year, m) as u64;
    }
    days += (day - 1) as u64;

    Some(days * 86400 + hour as u64 * 3600 + min as u64 * 60 + sec as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_rfc3339() {
        let ts = Timestamp::now();
        let s = ts.to_rfc3339();
        let parsed = Timestamp::from_rfc3339(&s).expect("failed to parse");
        // Nanosecond precision may truncate, but millisecond precision should survive
        let diff =
            ts.0.duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis()
                .abs_diff(parsed.0.duration_since(UNIX_EPOCH).unwrap().as_millis());
        assert_eq!(diff, 0, "roundtrip mismatch: {} vs {:?}", s, parsed);
    }

    #[test]
    fn parse_various_formats() {
        Timestamp::from_rfc3339("2025-01-15T12:34:56Z").unwrap();
        Timestamp::from_rfc3339("2025-01-15T12:34:56.123Z").unwrap();
        Timestamp::from_rfc3339("2025-01-15T12:34:56.123456Z").unwrap();
        Timestamp::from_rfc3339("2025-01-15T12:34:56.123456789Z").unwrap();
        Timestamp::from_rfc3339("2025-01-15T12:34:56+00:00").unwrap();
    }

    #[test]
    fn serde_roundtrip() {
        let ts = Timestamp::now();
        let json = serde_json::to_string(&ts).unwrap();
        let parsed: Timestamp = serde_json::from_str(&json).unwrap();
        assert_eq!(ts.to_rfc3339(), parsed.to_rfc3339());
    }

    #[test]
    fn known_epoch() {
        let ts = Timestamp::from_system_time(UNIX_EPOCH);
        assert_eq!(ts.to_rfc3339(), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn known_date() {
        // 2024-02-29T00:00:00Z is a leap year date
        let ts = Timestamp::from_rfc3339("2024-02-29T00:00:00Z").unwrap();
        assert_eq!(ts.to_rfc3339(), "2024-02-29T00:00:00Z");
    }
}
