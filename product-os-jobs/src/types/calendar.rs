//! Calendar-style recurrence (daily / weekly / monthly windows).

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Utc, Weekday};
use serde::{Deserialize, Serialize};

use super::cron_expression_next_after;

/// Structured recurrence similar to calendar event repeat rules.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CalendarTrigger {
    /// IANA timezone label (stored for operators; fire times are evaluated in UTC for now).
    pub timezone: String,
    /// First eligible occurrence (inclusive).
    pub start_at: DateTime<Utc>,
    /// Last eligible occurrence (inclusive); omit for no end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_at: Option<DateTime<Utc>>,
    /// Recurrence pattern.
    pub pattern: CalendarPattern,
}

/// Recurrence pattern kinds.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CalendarPattern {
    /// Every day at a fixed UTC time.
    Daily {
        /// Hour 0–23.
        hour: u32,
        /// Minute 0–59.
        minute: u32,
    },
    /// Selected weekdays at a fixed UTC time (`days_of_week`: 0=Sun … 6=Sat).
    Weekly {
        /// Weekdays when the schedule may fire (0=Sun … 6=Sat).
        days_of_week: Vec<u32>,
        /// Hour 0–23.
        hour: u32,
        /// Minute 0–59.
        minute: u32,
    },
    /// Selected days of month at a fixed UTC time.
    Monthly {
        /// Calendar days of the month (1–31).
        days_of_month: Vec<u32>,
        /// Hour 0–23.
        hour: u32,
        /// Minute 0–59.
        minute: u32,
    },
    /// Fixed interval anchored at `start_at`.
    Interval {
        /// Interval length in seconds.
        seconds: u64,
    },
    /// Advanced five-field cron expression.
    Cron {
        /// Cron expression string.
        expression: String,
    },
}

impl CalendarTrigger {
    /// Next fire strictly after `after`, respecting `start_at` / `end_at`.
    pub fn next_after(&self, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        if let Some(end) = self.end_at {
            if after >= end {
                return None;
            }
        }

        let mut candidate = self.pattern.next_after(after, self.start_at)?;

        if candidate < self.start_at {
            candidate = self
                .pattern
                .next_after(self.start_at - Duration::seconds(1), self.start_at)?;
        }

        if let Some(end) = self.end_at {
            if candidate > end {
                return None;
            }
        }

        Some(candidate)
    }

    /// Validate calendar trigger configuration.
    pub fn validate(&self) -> crate::error::Result<()> {
        if self.timezone.trim().is_empty() {
            return Err(crate::error::JobsError::InvalidSchedule(
                "calendar timezone must not be empty".into(),
            ));
        }
        if let Some(end) = self.end_at {
            if end < self.start_at {
                return Err(crate::error::JobsError::InvalidSchedule(
                    "calendar end_at must be after start_at".into(),
                ));
            }
        }
        match &self.pattern {
            CalendarPattern::Daily { hour, minute } => validate_hm(*hour, *minute),
            CalendarPattern::Weekly {
                days_of_week,
                hour,
                minute,
            } => {
                validate_hm(*hour, *minute)?;
                if days_of_week.is_empty() {
                    return Err(crate::error::JobsError::InvalidSchedule(
                        "weekly calendar requires at least one weekday".into(),
                    ));
                }
                Ok(())
            }
            CalendarPattern::Monthly {
                days_of_month,
                hour,
                minute,
            } => {
                validate_hm(*hour, *minute)?;
                if days_of_month.is_empty() {
                    return Err(crate::error::JobsError::InvalidSchedule(
                        "monthly calendar requires at least one day".into(),
                    ));
                }
                Ok(())
            }
            CalendarPattern::Interval { seconds } => {
                if *seconds == 0 {
                    return Err(crate::error::JobsError::InvalidSchedule(
                        "calendar interval seconds must be greater than zero".into(),
                    ));
                }
                Ok(())
            }
            CalendarPattern::Cron { expression } => crate::cron::cached_parse(expression)
                .map_err(crate::error::JobsError::InvalidSchedule)
                .map(|_| ()),
        }
    }
}

fn validate_hm(hour: u32, minute: u32) -> crate::error::Result<()> {
    if hour > 23 || minute > 59 {
        return Err(crate::error::JobsError::InvalidSchedule(
            "calendar hour/minute out of range".into(),
        ));
    }
    Ok(())
}

impl CalendarPattern {
    fn next_after(&self, after: DateTime<Utc>, start_at: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match self {
            Self::Daily { hour, minute } => next_daily(after, *hour, *minute),
            Self::Weekly {
                days_of_week,
                hour,
                minute,
            } => next_weekly(after, days_of_week, *hour, *minute),
            Self::Monthly {
                days_of_month,
                hour,
                minute,
            } => next_monthly(after, days_of_month, *hour, *minute),
            Self::Interval { seconds } => next_interval(after, start_at, *seconds),
            Self::Cron { expression } => cron_expression_next_after(expression, after),
        }
    }
}

fn slot_on_date(date: NaiveDate, hour: u32, minute: u32) -> Option<DateTime<Utc>> {
    let time = NaiveTime::from_hms_opt(hour, minute, 0)?;
    Some(Utc.from_utc_datetime(&date.and_time(time)))
}

fn next_daily(after: DateTime<Utc>, hour: u32, minute: u32) -> Option<DateTime<Utc>> {
    let mut date = after.date_naive();
    for _ in 0..400 {
        if let Some(slot) = slot_on_date(date, hour, minute) {
            if slot > after {
                return Some(slot);
            }
        }
        date += Duration::days(1);
    }
    None
}

fn next_weekly(
    after: DateTime<Utc>,
    days_of_week: &[u32],
    hour: u32,
    minute: u32,
) -> Option<DateTime<Utc>> {
    if days_of_week.is_empty() {
        return None;
    }
    let mut allowed: Vec<u32> = days_of_week.to_vec();
    allowed.sort_unstable();
    allowed.dedup();

    let mut cursor = after.date_naive();
    for _ in 0..400 {
        if allowed.contains(&weekday_to_cron(cursor.weekday())) {
            if let Some(slot) = slot_on_date(cursor, hour, minute) {
                if slot > after {
                    return Some(slot);
                }
            }
        }
        cursor += Duration::days(1);
    }
    None
}

fn next_monthly(
    after: DateTime<Utc>,
    days_of_month: &[u32],
    hour: u32,
    minute: u32,
) -> Option<DateTime<Utc>> {
    if days_of_month.is_empty() {
        return None;
    }
    let mut allowed: Vec<u32> = days_of_month.to_vec();
    allowed.sort_unstable();
    allowed.dedup();

    let mut year = after.year();
    let mut month = after.month();
    for _ in 0..240 {
        let days_in_month = days_in_month(year, month);
        for day in &allowed {
            if *day == 0 || *day > days_in_month {
                continue;
            }
            let date = NaiveDate::from_ymd_opt(year, month, *day)?;
            if let Some(slot) = slot_on_date(date, hour, minute) {
                if slot > after {
                    return Some(slot);
                }
            }
        }
        if month == 12 {
            month = 1;
            year += 1;
        } else {
            month += 1;
        }
    }
    None
}

fn next_interval(
    after: DateTime<Utc>,
    start_at: DateTime<Utc>,
    seconds: u64,
) -> Option<DateTime<Utc>> {
    let seconds = i64::try_from(seconds).ok()?;
    if seconds <= 0 {
        return None;
    }
    if after < start_at {
        return Some(start_at);
    }
    let elapsed = (after - start_at).num_seconds();
    let periods = elapsed / seconds + 1;
    Some(start_at + Duration::seconds(periods * seconds))
}

fn days_in_month(year: i32, month: u32) -> u32 {
    NaiveDate::from_ymd_opt(
        if month == 12 { year + 1 } else { year },
        if month == 12 { 1 } else { month + 1 },
        1,
    )
    .and_then(|next| {
        NaiveDate::from_ymd_opt(year, month, 1).map(|first| (next - first).num_days() as u32)
    })
    .unwrap_or(28)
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
    fn daily_respects_start_and_end_window() {
        let start = Utc.with_ymd_and_hms(2026, 6, 10, 9, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 6, 12, 9, 0, 0).unwrap();
        let trigger = CalendarTrigger {
            timezone: "UTC".into(),
            start_at: start,
            end_at: Some(end),
            pattern: CalendarPattern::Daily { hour: 9, minute: 0 },
        };

        assert_eq!(
            trigger.next_after(start - Duration::hours(1)).unwrap(),
            start
        );
        assert_eq!(
            trigger.next_after(start).unwrap(),
            Utc.with_ymd_and_hms(2026, 6, 11, 9, 0, 0).unwrap()
        );
        assert!(trigger.next_after(end).is_none());
    }

    #[test]
    fn weekly_fires_on_selected_days() {
        let trigger = CalendarTrigger {
            timezone: "UTC".into(),
            start_at: Utc.with_ymd_and_hms(2026, 6, 9, 8, 0, 0).unwrap(),
            end_at: None,
            pattern: CalendarPattern::Weekly {
                days_of_week: vec![1, 3, 5],
                hour: 10,
                minute: 30,
            },
        };
        let after = Utc.with_ymd_and_hms(2026, 6, 9, 10, 0, 0).unwrap();
        let next = trigger.next_after(after).unwrap();
        assert_eq!(next, Utc.with_ymd_and_hms(2026, 6, 10, 10, 30, 0).unwrap());
    }

    #[test]
    fn interval_is_anchored_to_start_at() {
        let start = Utc.with_ymd_and_hms(2026, 6, 10, 9, 0, 0).unwrap();
        let trigger = CalendarTrigger {
            timezone: "UTC".into(),
            start_at: start,
            end_at: None,
            pattern: CalendarPattern::Interval { seconds: 3600 },
        };
        let after = start + Duration::minutes(90);
        assert_eq!(
            trigger.next_after(after).unwrap(),
            start + Duration::hours(2)
        );
    }

    #[test]
    fn monthly_skips_invalid_days() {
        let trigger = CalendarTrigger {
            timezone: "UTC".into(),
            start_at: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap(),
            end_at: None,
            pattern: CalendarPattern::Monthly {
                days_of_month: vec![31],
                hour: 12,
                minute: 0,
            },
        };
        let after = Utc.with_ymd_and_hms(2026, 1, 31, 12, 0, 0).unwrap();
        let next = trigger.next_after(after).unwrap();
        assert_eq!(next, Utc.with_ymd_and_hms(2026, 3, 31, 12, 0, 0).unwrap());
    }
}
