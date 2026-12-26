//! Local calendar arithmetic. A repeated 09:00 stays at 09:00 across clock changes.
//! Minute values are wall times, not UTC timestamps or elapsed durations.
use crate::usage::time::{self, TimeZone};
use platform_win::locale::tr;

pub(super) const DAY: i64 = 1440;
pub(super) const DAYS: std::ops::RangeInclusive<i64> = -25_567..=2_932_896; // 1900–9999

pub fn day(minute: i64) -> i64 {
    minute.div_euclid(DAY)
}

pub fn now() -> i64 {
    let (y, m, d, h, min, _) = time::zoned_parts(time::now_epoch(), TimeZone::Local);
    time::days_from_civil(y, m, d).unwrap_or_default() * DAY + i64::from(h) * 60 + i64::from(min)
}

pub fn format_day(days: i64) -> String {
    time::day_key(days)
}

fn hm(minute: i64) -> String {
    let m = minute.rem_euclid(DAY);
    format!("{:02}:{:02}", m / 60, m % 60)
}

pub fn format_time(minute: i64) -> String {
    format!("{} {}", format_day(day(minute)), hm(minute))
}

/// A date-only deadline is stored at the last minute of that day.
pub fn time_label(minute: i64, at: i64) -> String {
    relative_label(minute, at, minute.rem_euclid(DAY) != DAY - 1)
}

/// Reminders, availability and completion always have a precise minute.
pub fn minute_label(minute: i64, at: i64) -> String {
    relative_label(minute, at, true)
}

fn relative_label(minute: i64, at: i64, include_time: bool) -> String {
    let mut date = match day(minute) - day(at) {
        -1 => tr("昨天").to_owned(),
        0 => tr("今天").to_owned(),
        1 => tr("明天").to_owned(),
        2 => tr("后天").to_owned(),
        _ => {
            let (y, m, d) = time::civil_from_days(day(minute));
            if y == time::civil_from_days(day(at)).0 {
                platform_win::tr_format!("{m}月{d}日", "{m:02}-{d:02}", "{m}月{d}日")
            } else {
                platform_win::tr_format!("{y}年{m}月{d}日", "{y}-{m:02}-{d:02}", "{y}年{m}月{d}日")
            }
        }
    };
    if include_time {
        date.push(' ');
        date.push_str(&hm(minute));
    }
    date
}

pub fn parse_time(text: &str, end_of_day: bool) -> Result<Option<i64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let (date, clock) = text
        .split_once([' ', 'T'])
        .map_or((text, None), |(d, t)| (d, Some(t.trim())));
    let days = time::parse_day(date)
        .filter(|n| DAYS.contains(n))
        .ok_or("请输入有效日期，例如 2026-12-27")?;
    let min = match clock {
        None => {
            if end_of_day {
                DAY - 1
            } else {
                0
            }
        }
        Some(value) => {
            let invalid = "请选择 00:00 至 23:59 之间的时间";
            let (h, m) = value.split_once(':').ok_or(invalid)?;
            if !(1..=2).contains(&h.len())
                || m.len() != 2
                || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit())
            {
                return Err(invalid.into());
            }
            let h = h.parse::<i64>().map_err(|_| invalid)?;
            let m = m.parse::<i64>().map_err(|_| invalid)?;
            if h > 23 || m > 59 {
                return Err(invalid.into());
            }
            h * 60 + m
        }
    };
    Ok(Some(days * DAY + min))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_days_include_leap_years_and_minutes_before_epoch() {
        for value in [
            "1900-01-01 00:00",
            "1969-12-31 23:59",
            "1970-01-01 00:00",
            "2000-02-29 12:09",
            "9999-12-31 23:59",
        ] {
            let t = parse_time(value, false).unwrap().unwrap();
            assert_eq!(format_time(t), value);
        }
        assert_eq!(parse_time("1969-12-31", true), Ok(Some(-1)));
        assert_eq!(parse_time("1970-01-01T1:05", false), Ok(Some(65)));
        assert_eq!(parse_time("  ", false), Ok(None));
        for v in [
            "1899-12-31",
            "1900-02-29",
            "2026-12-31T24:00",
            "2000-10-10 -1:30",
            "2027-02-28 12:60",
        ] {
            assert!(parse_time(v, false).is_err());
        }
        assert_eq!(time_label(-1, 0), "昨天");
        assert_eq!(time_label(1440 + 65, 0), "明天 01:05");
    }

    #[test]
    fn only_deadlines_hide_the_last_minute() {
        for minute in [-1, DAY - 1, DAY * 2 - 1, DAY * 400 - 1] {
            assert_eq!(
                minute_label(minute, 0),
                format!("{} 23:59", time_label(minute, 0))
            );
        }
        for minute in [-2, 0, 61, DAY - 2, DAY * 400] {
            assert_eq!(minute_label(minute, 0), time_label(minute, 0));
        }
    }
}
