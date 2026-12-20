//! Cron expression parsing and next-fire calculation.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use chrono::{DateTime, Datelike, Duration, TimeZone, Timelike, Utc, Weekday};

/// Parsed five-field cron expression (minute granularity, UTC evaluation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronExpression {
    minutes: CronField,
    hours: CronField,
    days_of_month: CronField,
    months: CronField,
    days_of_week: CronField,
}

impl CronExpression {
    /// Parse a standard five-field cron expression.
    pub fn parse(expression: &str) -> Result<Self, String> {
        let parts: Vec<_> = expression.split_whitespace().collect();
        if parts.len() != 5 {
            return Err("cron expression must have exactly five fields".to_string());
        }

        Ok(Self {
            minutes: CronField::parse(parts[0], 0, 59)?,
            hours: CronField::parse(parts[1], 0, 23)?,
            days_of_month: CronField::parse(parts[2], 1, 31)?,
            months: CronField::parse(parts[3], 1, 12)?,
            days_of_week: CronField::parse(parts[4], 0, 6)?,
        })
    }

    /// Return the next matching time strictly after `after`.
    pub fn next_after(&self, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let mut candidate = after + Duration::minutes(1);
        candidate = candidate.with_second(0)?.with_nanosecond(0)?;

        let horizon = candidate + Duration::days(366 * 5);
        let mut iterations = 0usize;
        const MAX_ITERATIONS: usize = 366 * 24 * 60;

        while candidate <= horizon && iterations < MAX_ITERATIONS {
            iterations += 1;
            if self.matches_parts(
                candidate.minute(),
                candidate.hour(),
                candidate.day(),
                candidate.month(),
                candidate.weekday(),
            ) {
                return Some(candidate);
            }
            candidate = self.bump_minute(candidate)?;
        }
        None
    }

    /// Whether wall-clock fields match this cron expression.
    pub fn matches_parts(
        &self,
        minute: u32,
        hour: u32,
        day: u32,
        month: u32,
        weekday: Weekday,
    ) -> bool {
        self.minutes.contains(minute)
            && self.hours.contains(hour)
            && self.days_of_month.contains(day)
            && self.months.contains(month)
            && self.days_of_week.contains(weekday_to_cron(weekday))
    }

    fn bump_minute(&self, datetime: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let minute = datetime.minute();
        let hour = datetime.hour();
        let day = datetime.day();
        let month = datetime.month();
        let year = datetime.year();

        if let Some(next_minute) = self.minutes.next_strictly_after(minute) {
            return datetime
                .with_minute(next_minute)?
                .with_second(0)
                .and_then(|value| value.with_nanosecond(0));
        }

        let next_hour = self
            .hours
            .next_strictly_after(hour)
            .unwrap_or(*self.hours.allowed.first()?);
        let hour_rolled = next_hour <= hour;
        let mut next = datetime
            .with_hour(next_hour)?
            .with_minute(*self.minutes.allowed.first()?)?
            .with_second(0)?;
        next = next.with_nanosecond(0)?;

        if !hour_rolled {
            return Some(next);
        }

        self.bump_day(next, day, month, year)
    }

    fn bump_day(
        &self,
        datetime: DateTime<Utc>,
        day: u32,
        month: u32,
        year: i32,
    ) -> Option<DateTime<Utc>> {
        if let Some(next_day) = self.days_of_month.next_strictly_after(day) {
            return datetime
                .with_day(next_day)?
                .with_hour(*self.hours.allowed.first()?)?
                .with_minute(*self.minutes.allowed.first()?)?
                .with_second(0)
                .and_then(|value| value.with_nanosecond(0));
        }

        let next_month = self
            .months
            .next_strictly_after(month)
            .unwrap_or(*self.months.allowed.first()?);
        let month_rolled = next_month <= month;
        let next_year = if month_rolled { year + 1 } else { year };
        let next = Utc
            .with_ymd_and_hms(
                next_year,
                next_month,
                *self.days_of_month.allowed.first()?,
                *self.hours.allowed.first()?,
                *self.minutes.allowed.first()?,
                0,
            )
            .single()?;

        if !month_rolled {
            return Some(next);
        }

        Some(next)
    }
}

/// Parse and cache cron expressions for reuse across ticks.
pub fn cached_parse(expression: &str) -> Result<CronExpression, String> {
    static CACHE: OnceLock<Mutex<HashMap<String, CronExpression>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().expect("cron cache lock");
    if let Some(parsed) = guard.get(expression) {
        return Ok(parsed.clone());
    }
    let parsed = CronExpression::parse(expression)?;
    guard.insert(expression.to_string(), parsed.clone());
    Ok(parsed)
}

/// Next fire time for a cron expression after `after`.
pub fn expression_next_after(expression: &str, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
    cached_parse(expression)
        .ok()
        .and_then(|cron| cron.next_after(after))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CronField {
    allowed: Vec<u32>,
}

impl CronField {
    fn parse(input: &str, min: u32, max: u32) -> Result<Self, String> {
        let mut allowed = Vec::new();
        for segment in input.split(',') {
            parse_segment(segment.trim(), min, max, &mut allowed)?;
        }
        allowed.sort_unstable();
        allowed.dedup();
        if allowed.is_empty() {
            return Err("cron field must resolve to at least one value".to_string());
        }
        Ok(Self { allowed })
    }

    fn contains(&self, value: u32) -> bool {
        self.allowed.binary_search(&value).is_ok()
    }

    fn next_strictly_after(&self, value: u32) -> Option<u32> {
        self.allowed
            .iter()
            .copied()
            .find(|candidate| *candidate > value)
    }
}

fn parse_segment(segment: &str, min: u32, max: u32, allowed: &mut Vec<u32>) -> Result<(), String> {
    if segment.is_empty() {
        return Err("empty cron segment".to_string());
    }

    let (base, step) = if let Some((base, step)) = segment.split_once('/') {
        let step = step
            .parse::<u32>()
            .map_err(|_| format!("invalid cron step '{step}'"))?;
        if step == 0 {
            return Err("cron step must be greater than zero".to_string());
        }
        (base, step)
    } else {
        (segment, 1)
    };

    let (start, end) = if base == "*" {
        (min, max)
    } else if let Some((start, end)) = base.split_once('-') {
        let start = parse_bounded_value(start, min, max)?;
        let end = parse_bounded_value(end, min, max)?;
        if start > end {
            return Err(format!("invalid cron range '{base}'"));
        }
        (start, end)
    } else {
        let value = parse_bounded_value(base, min, max)?;
        (value, value)
    };

    let mut value = start;
    while value <= end {
        allowed.push(value);
        let Some(next) = value.checked_add(step) else {
            break;
        };
        if next == value {
            break;
        }
        value = next;
    }

    Ok(())
}

fn parse_bounded_value(input: &str, min: u32, max: u32) -> Result<u32, String> {
    let value = input
        .parse::<u32>()
        .map_err(|_| format!("invalid cron value '{input}'"))?;
    if value < min || value > max {
        return Err(format!("cron value '{input}' out of range {min}..={max}"));
    }
    Ok(value)
}

fn weekday_to_cron(weekday: Weekday) -> u32 {
    match weekday {
        Weekday::Sun => 0,
        Weekday::Mon => 1,
        Weekday::Tue => 2,
        Weekday::Wed => 3,
        Weekday::Thu => 4,
        Weekday::Fri => 5,
        Weekday::Sat => 6,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn next_after_finds_hourly_slot() {
        let cron = CronExpression::parse("0 * * * *").unwrap();
        let after = Utc.with_ymd_and_hms(2026, 1, 1, 10, 30, 0).unwrap();
        let next = cron.next_after(after).unwrap();
        assert_eq!(next, Utc.with_ymd_and_hms(2026, 1, 1, 11, 0, 0).unwrap());
    }

    #[test]
    fn cached_parse_reuses_parsed_expression() {
        let first = cached_parse("15 4 * * *").unwrap();
        let second = cached_parse("15 4 * * *").unwrap();
        assert_eq!(first, second);
    }
}
