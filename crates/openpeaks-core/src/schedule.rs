//! Recurrence rules for scheduled assistant tasks.

use chrono::{
    DateTime, Datelike, Days, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta,
    TimeZone, Utc, Weekday,
};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Recurrence {
    Once {
        date: NaiveDate,
    },
    Daily,
    /// Monday to Friday.
    Weekdays,
    Weekly {
        days: Vec<Weekday>,
    },
    /// 1 to 31; short months use their last day.
    Monthly {
        day: u32,
    },
}

/// A recurrence at a wall-clock time in an IANA time zone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    pub recurrence: Recurrence,
    #[serde(with = "hour_minute")]
    pub time: NaiveTime,
    pub time_zone: Tz,
}

/// Rejects schedules that can never run (empty weekly days, monthly day 0 or 32).
pub fn validate(schedule: &Schedule) -> Result<(), CoreError> {
    match &schedule.recurrence {
        Recurrence::Weekly { days } => {
            if days.is_empty() {
                return Err(CoreError::Config(
                    "weekly schedule requires at least one weekday".into(),
                ));
            }
            let mut seen = [false; 7];
            for day in days {
                let index = day.num_days_from_monday() as usize;
                if seen[index] {
                    return Err(CoreError::Config(format!(
                        "weekly schedule lists {day:?} more than once"
                    )));
                }
                seen[index] = true;
            }
        }
        Recurrence::Monthly { day } => {
            if !(1..=31).contains(day) {
                return Err(CoreError::Config(format!(
                    "monthly schedule day must be between 1 and 31, got {day}"
                )));
            }
        }
        Recurrence::Once { .. } | Recurrence::Daily | Recurrence::Weekdays => {}
    }
    Ok(())
}

/// Rejects a one-off whose wall-clock time is not after `now`, as well as
/// schedules rejected by [`validate`].
pub fn validate_at(schedule: &Schedule, now: DateTime<Utc>) -> Result<(), CoreError> {
    validate(schedule)?;
    if let Recurrence::Once { date } = schedule.recurrence {
        let future = resolve_local(schedule.time_zone, date.and_time(schedule.time))
            .is_some_and(|instant| instant > now);
        if !future {
            return Err(CoreError::Input(
                "That time has already passed. Pick a future date and time.".into(),
            ));
        }
    }
    Ok(())
}

/// The first occurrence strictly after `after`, in the schedule's time zone.
/// A wall time skipped by a clock change moves to the first valid minute after
/// the gap; a repeated wall time runs once; monthly days past the end of a
/// short month use its last day. `None` for a one-off already past or a
/// schedule that never matches.
pub fn next_after(schedule: &Schedule, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if validate(schedule).is_err() {
        return None;
    }
    let time_zone = schedule.time_zone;
    if let Recurrence::Once { date } = schedule.recurrence {
        let instant = resolve_local(time_zone, date.and_time(schedule.time))?;
        return (instant > after).then_some(instant);
    }

    let start_date = after.with_timezone(&time_zone).date_naive();
    for offset in 0..=400u64 {
        let Some(date) = start_date.checked_add_days(Days::new(offset)) else {
            break;
        };
        if !matches_date(&schedule.recurrence, date) {
            continue;
        }
        let Some(instant) = resolve_local(time_zone, date.and_time(schedule.time)) else {
            continue;
        };
        if instant > after {
            return Some(instant);
        }
    }
    None
}

fn matches_date(recurrence: &Recurrence, date: NaiveDate) -> bool {
    match recurrence {
        Recurrence::Once { .. } => false,
        Recurrence::Daily => true,
        Recurrence::Weekdays => matches!(
            date.weekday(),
            Weekday::Mon | Weekday::Tue | Weekday::Wed | Weekday::Thu | Weekday::Fri
        ),
        Recurrence::Weekly { days } => days.contains(&date.weekday()),
        Recurrence::Monthly { day } => {
            let last = days_in_month(date.year(), date.month()).unwrap_or(31);
            date.day() == (*day).min(last)
        }
    }
}

fn days_in_month(year: i32, month: u32) -> Option<u32> {
    let (next_year, next_month) = if month == 12 {
        (year.checked_add(1)?, 1)
    } else {
        (year, month + 1)
    };
    let first = NaiveDate::from_ymd_opt(next_year, next_month, 1)?;
    Some(first.pred_opt()?.day())
}

fn resolve_local(time_zone: Tz, local: NaiveDateTime) -> Option<DateTime<Utc>> {
    match time_zone.from_local_datetime(&local) {
        LocalResult::Single(instant) => Some(instant.with_timezone(&Utc)),
        LocalResult::Ambiguous(first, second) => {
            let first = first.with_timezone(&Utc);
            let second = second.with_timezone(&Utc);
            Some(first.min(second))
        }
        LocalResult::None => {
            // The wall time fell in a spring-forward gap: run at the first
            // valid minute after the gap.
            for minutes in 1..=180i64 {
                let shifted = local.checked_add_signed(TimeDelta::minutes(minutes))?;
                match time_zone.from_local_datetime(&shifted) {
                    LocalResult::Single(instant) => {
                        return Some(instant.with_timezone(&Utc));
                    }
                    LocalResult::Ambiguous(first, second) => {
                        let first = first.with_timezone(&Utc);
                        let second = second.with_timezone(&Utc);
                        return Some(first.min(second));
                    }
                    LocalResult::None => {}
                }
            }
            None
        }
    }
}

mod hour_minute {
    use chrono::NaiveTime;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(time: &NaiveTime, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&time.format("%H:%M"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<NaiveTime, D::Error> {
        let value = String::deserialize(deserializer)?;
        NaiveTime::parse_from_str(&value, "%H:%M").map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn time(hour: u32, minute: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(hour, minute, 0).unwrap()
    }

    fn schedule(recurrence: Recurrence, hour: u32, minute: u32, zone: &str) -> Schedule {
        Schedule {
            recurrence,
            time: time(hour, minute),
            time_zone: zone.parse::<Tz>().unwrap(),
        }
    }

    fn utc(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(year, month, day, hour, minute, 0)
            .unwrap()
    }

    #[test]
    fn validates_recurrence_rules() {
        let mut s = schedule(
            Recurrence::Weekly {
                days: vec![Weekday::Mon, Weekday::Wed],
            },
            9,
            0,
            "UTC",
        );
        assert!(validate(&s).is_ok());
        s.recurrence = Recurrence::Weekly { days: vec![] };
        assert!(matches!(validate(&s), Err(CoreError::Config(_))));
        s.recurrence = Recurrence::Weekly {
            days: vec![Weekday::Mon, Weekday::Mon],
        };
        assert!(matches!(validate(&s), Err(CoreError::Config(_))));
        s.recurrence = Recurrence::Monthly { day: 0 };
        assert!(matches!(validate(&s), Err(CoreError::Config(_))));
        s.recurrence = Recurrence::Monthly { day: 32 };
        assert!(matches!(validate(&s), Err(CoreError::Config(_))));
        s.recurrence = Recurrence::Monthly { day: 31 };
        assert!(validate(&s).is_ok());
        assert!(validate(&schedule(Recurrence::Daily, 9, 0, "UTC")).is_ok());
        assert!(validate(&schedule(Recurrence::Weekdays, 9, 0, "UTC")).is_ok());
        assert!(
            validate(&schedule(
                Recurrence::Once {
                    date: date(2026, 1, 1)
                },
                9,
                0,
                "UTC"
            ))
            .is_ok()
        );
    }

    #[test]
    fn dst_gap_runs_at_first_valid_minute() {
        let s = schedule(Recurrence::Daily, 2, 30, "America/New_York");
        // 2026-03-08 00:00 EST; 02:30 does not exist and becomes 03:00 EDT.
        let next = next_after(&s, utc(2026, 3, 8, 5, 0)).unwrap();
        assert_eq!(next, utc(2026, 3, 8, 7, 0));
    }

    #[test]
    fn repeated_wall_time_runs_once_at_the_earlier_instant() {
        let s = schedule(Recurrence::Daily, 1, 30, "America/New_York");
        // First 01:30 on 2026-11-01 is EDT (05:30Z), not EST (06:30Z).
        let first = next_after(&s, utc(2026, 11, 1, 0, 0)).unwrap();
        assert_eq!(first, utc(2026, 11, 1, 5, 30));
        // Immediately after the first occurrence, skip the repeated 01:30.
        let second = next_after(&s, first).unwrap();
        assert_eq!(second, utc(2026, 11, 2, 6, 30));
    }

    #[test]
    fn monthly_short_months_use_the_last_day() {
        let s = schedule(Recurrence::Monthly { day: 31 }, 9, 0, "UTC");
        assert_eq!(
            next_after(&s, utc(2026, 2, 1, 0, 0)).unwrap(),
            utc(2026, 2, 28, 9, 0)
        );
        assert_eq!(
            next_after(&s, utc(2027, 2, 1, 0, 0)).unwrap(),
            utc(2027, 2, 28, 9, 0)
        );
        assert_eq!(
            next_after(&s, utc(2028, 2, 1, 0, 0)).unwrap(),
            utc(2028, 2, 29, 9, 0)
        );
    }

    #[test]
    fn weekly_matches_listed_days() {
        let s = schedule(
            Recurrence::Weekly {
                days: vec![Weekday::Mon, Weekday::Wed, Weekday::Fri],
            },
            10,
            0,
            "UTC",
        );
        // 2026-01-04 is a Sunday.
        let mon = next_after(&s, utc(2026, 1, 4, 12, 0)).unwrap();
        assert_eq!(mon, utc(2026, 1, 5, 10, 0));
        let wed = next_after(&s, mon).unwrap();
        assert_eq!(wed, utc(2026, 1, 7, 10, 0));
        let fri = next_after(&s, wed).unwrap();
        assert_eq!(fri, utc(2026, 1, 9, 10, 0));
        let next_mon = next_after(&s, fri).unwrap();
        assert_eq!(next_mon, utc(2026, 1, 12, 10, 0));
    }

    #[test]
    fn weekdays_skip_the_weekend() {
        let s = schedule(Recurrence::Weekdays, 10, 0, "UTC");
        // Friday 2026-01-09 10:00Z -> Monday 2026-01-12 10:00Z.
        let next = next_after(&s, utc(2026, 1, 9, 10, 0)).unwrap();
        assert_eq!(next, utc(2026, 1, 12, 10, 0));
    }

    #[test]
    fn once_is_only_returned_when_in_the_future() {
        let s = schedule(
            Recurrence::Once {
                date: date(2026, 5, 1),
            },
            8,
            0,
            "UTC",
        );
        assert_eq!(
            next_after(&s, utc(2026, 4, 30, 0, 0)),
            Some(utc(2026, 5, 1, 8, 0))
        );
        assert_eq!(next_after(&s, utc(2026, 5, 1, 8, 0)), None);
        assert_eq!(next_after(&s, utc(2026, 5, 2, 0, 0)), None);
    }

    #[test]
    fn validate_at_rejects_past_one_offs_only() {
        let now = utc(2026, 5, 1, 9, 0);
        let past = schedule(
            Recurrence::Once {
                date: date(2026, 4, 30),
            },
            8,
            0,
            "UTC",
        );
        assert!(matches!(validate_at(&past, now), Err(CoreError::Input(_))));
        let exactly_now = schedule(
            Recurrence::Once {
                date: date(2026, 5, 1),
            },
            9,
            0,
            "UTC",
        );
        assert!(matches!(
            validate_at(&exactly_now, now),
            Err(CoreError::Input(_))
        ));
        let future = schedule(
            Recurrence::Once {
                date: date(2026, 5, 1),
            },
            9,
            1,
            "UTC",
        );
        assert!(validate_at(&future, now).is_ok());
        // The time zone is the schedule's, not UTC.
        let late_local = schedule(
            Recurrence::Once {
                date: date(2026, 5, 1),
            },
            23,
            0,
            "America/Los_Angeles",
        );
        assert!(validate_at(&late_local, now).is_ok());
        // Recurring schedules are unaffected by a past time of day.
        assert!(validate_at(&schedule(Recurrence::Daily, 1, 0, "UTC"), now).is_ok());
        assert!(
            validate_at(
                &schedule(
                    Recurrence::Weekly {
                        days: vec![Weekday::Mon]
                    },
                    1,
                    0,
                    "UTC"
                ),
                now
            )
            .is_ok()
        );
    }

    #[test]
    fn invalid_schedule_has_no_next_occurrence() {
        let s = schedule(Recurrence::Monthly { day: 32 }, 9, 0, "UTC");
        assert_eq!(next_after(&s, utc(2026, 1, 1, 0, 0)), None);
    }
}
