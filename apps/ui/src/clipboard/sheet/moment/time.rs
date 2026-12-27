//! One complete timestamp with a known offset. Deliberately independent from
//! usage-log heuristics and their UTC fallback on local-time conversion errors.
use highlighter_host::usage::time::{civil_from_days, day_key, days_from_civil, parse_day};
use platform_win::locale::pick;
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::Time::*};

const SECOND: i64 = 1000;
const MINUTE: i64 = 60 * SECOND;
const DAY: i64 = 1440 * MINUTE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unit {
    Date,
    Seconds,
    Millis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Problem {
    Syntax,
    Offset,
    Choice,
    Bounds,
    System,
}

impl Problem {
    pub fn label(self) -> &'static str {
        match self {
            Self::Syntax => pick(
                "请选择完整时间，如 2026-12-31 18:30 UTC",
                "Select one time, e.g. 2026-12-31 18:30 UTC",
                "請選擇完整時間，如 2026-12-31 18:30 UTC",
            ),
            Self::Offset => pick(
                "请指定 UTC、Z 或 ±时:分，不能猜测时区",
                "Include UTC, Z or ±hh:mm",
                "請指定 UTC、Z 或 ±時:分，不能猜測時區",
            ),
            Self::Choice => pick(
                "请选择 Unix 时间单位",
                "Choose the Unix time unit",
                "請選擇 Unix 時間單位",
            ),
            Self::Bounds => pick(
                "请检查日期或时间单位，限 1601 至 9999 年",
                "Check the date or time unit (1601–9999)",
                "請檢查日期或時間單位，限 1601 至 9999 年",
            ),
            Self::System => pick(
                "无法读取本机时区规则，请稍后重试",
                "Local time zone unavailable. Try again.",
                "無法讀取本機時區規則，請稍後重試",
            ),
        }
    }
}

#[derive(Clone, Copy)]
enum Precision {
    Minutes,
    Seconds,
    Millis,
}

#[derive(Clone, Copy)]
struct Input {
    utc: i64,
    day: i64,
    precision: Precision,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Value {
    pub local: String,
    pub day_delta: i64,
}

fn numeric(text: &str) -> bool {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit())
}

fn clock(text: &str) -> Option<i64> {
    if text.len() != 5 || text.as_bytes()[2] != b':' {
        return None;
    }
    let two = |s: &str| -> Option<i64> {
        if !s.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        s.parse().ok()
    };
    let hour = two(text.get(..2)?)?;
    let minute = two(text.get(3..)?)?;
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

fn offset(text: &str) -> Result<i64, Problem> {
    if matches!(text, "UTC" | "Z") {
        return Ok(0);
    }
    if !text.starts_with(['+', '-']) || text == "-00:00" {
        return Err(Problem::Offset);
    }
    let minutes = clock(&text[1..])
        .filter(|&n| n <= 14 * 60)
        .ok_or(Problem::Offset)?;
    Ok(if text.starts_with('-') {
        -minutes
    } else {
        minutes
    })
}

fn parse(text: &str, unit: Unit) -> Result<Input, Problem> {
    if text.len() > 96 {
        return Err(Problem::Syntax);
    }
    let text = text.trim();
    if numeric(text) {
        if unit == Unit::Date {
            return Err(Problem::Choice);
        }
        let number: i64 = text.parse().map_err(|_| Problem::Bounds)?;
        let (utc, precision) = if unit == Unit::Millis {
            (number, Precision::Millis)
        } else {
            (
                number.checked_mul(SECOND).ok_or(Problem::Bounds)?,
                Precision::Seconds,
            )
        };
        return Ok(Input {
            utc,
            day: utc.div_euclid(DAY),
            precision,
        });
    }
    if unit != Unit::Date
        || !text.is_ascii()
        || text.len() < 16
        || !matches!(text.as_bytes()[10], b' ' | b'T')
    {
        return Err(Problem::Syntax);
    }
    let day = parse_day(&text[..10]).ok_or(Problem::Syntax)?;
    let minutes = clock(&text[11..16]).ok_or(Problem::Syntax)?;
    let mut rest = &text[16..];
    let mut precision = Precision::Minutes;
    let mut sub = 0;
    if let Some(part) = rest.strip_prefix(':') {
        let seconds = part.get(..2).ok_or(Problem::Syntax)?;
        if !seconds.bytes().all(|c| c.is_ascii_digit()) {
            return Err(Problem::Syntax);
        }
        let seconds: i64 = seconds.parse().map_err(|_| Problem::Syntax)?;
        if seconds > 59 {
            return Err(Problem::Syntax);
        }
        sub = seconds * SECOND;
        precision = Precision::Seconds;
        rest = &part[2..];
        if let Some(part) = rest.strip_prefix('.') {
            let count = part.bytes().take_while(u8::is_ascii_digit).count();
            if !(1..=3).contains(&count) {
                return Err(Problem::Syntax);
            }
            sub +=
                part[..count].parse::<i64>().map_err(|_| Problem::Syntax)? * [0, 100, 10, 1][count];
            precision = Precision::Millis;
            rest = &part[count..];
        }
    }
    let zone = offset(rest.trim_start_matches(' '))?;
    Ok(Input {
        utc: day * DAY + (minutes - zone) * MINUTE + sub,
        day,
        precision,
    })
}

fn valid_day(day: i64) -> bool {
    (days_from_civil(1601, 1, 1).unwrap()..=days_from_civil(9999, 12, 31).unwrap()).contains(&day)
}

fn local_time(utc: i64) -> Option<i64> {
    let (y, m, d) = civil_from_days(utc.div_euclid(DAY));
    let clock = utc.rem_euclid(DAY);
    let source = SYSTEMTIME {
        wYear: y as u16,
        wMonth: m as u16,
        wDay: d as u16,
        wHour: (clock / MINUTE / 60) as u16,
        wMinute: (clock / MINUTE % 60) as u16,
        wSecond: (clock / SECOND % 60) as u16,
        wMilliseconds: (clock % SECOND) as u16,
        ..SYSTEMTIME::default()
    };
    let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        if GetDynamicTimeZoneInformation(&mut zone) == TIME_ZONE_ID_INVALID
            || SystemTimeToTzSpecificLocalTimeEx(&zone, &source, &mut local) == 0
        {
            return None;
        }
    }
    let day = days_from_civil(local.wYear.into(), local.wMonth.into(), local.wDay.into())?;
    Some(
        day * DAY
            + (i64::from(local.wHour) * 60 + i64::from(local.wMinute)) * MINUTE
            + i64::from(local.wSecond) * SECOND
            + i64::from(local.wMilliseconds),
    )
}

pub(super) fn convert(text: &str, unit: Unit) -> Result<Value, Problem> {
    if cfg!(all(test, todo_view_tests)) {
        return convert_with(text, unit, |utc| Some(utc + 480 * MINUTE));
    }
    convert_with(text, unit, local_time)
}

fn convert_with(
    text: &str,
    unit: Unit,
    local_time: impl FnOnce(i64) -> Option<i64>,
) -> Result<Value, Problem> {
    let Input {
        utc,
        day,
        precision,
    } = parse(text, unit)?;
    if !valid_day(day) || !valid_day(utc.div_euclid(DAY)) {
        return Err(Problem::Bounds);
    }
    let local = local_time(utc).ok_or(Problem::System)?;
    let date = local.div_euclid(DAY);
    if !valid_day(date) {
        return Err(Problem::Bounds);
    }
    let delta = local - utc;
    if delta % MINUTE != 0 || delta.abs() > 14 * 60 * MINUTE {
        return Err(Problem::System);
    }
    let sign = if delta >= 0 { '+' } else { '-' };
    let distance = delta.abs() / MINUTE;
    let clock = local.rem_euclid(DAY);
    let time = format!("{:02}:{:02}", clock / MINUTE / 60, clock / MINUTE % 60);
    let time = match precision {
        Precision::Minutes => time,
        Precision::Seconds => format!("{time}:{:02}", clock / SECOND % 60),
        Precision::Millis => format!("{time}:{:02}.{:03}", clock / SECOND % 60, clock % SECOND),
    };
    let i = (date + 3).rem_euclid(7) as usize;
    let weekday = pick(
        ["周一", "周二", "周三", "周四", "周五", "周六", "周日"][i],
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][i],
        ["週一", "週二", "週三", "週四", "週五", "週六", "週日"][i],
    );
    Ok(Value {
        local: format!(
            "{} {weekday} {time} {sign}{:02}:{:02}",
            day_key(date),
            distance / 60,
            distance % 60
        ),
        day_delta: date - day,
    })
}

#[cfg(test)]
mod tests;
