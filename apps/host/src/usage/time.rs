//! Calendar-day math for usage queries. Buckets are UTC half-hours; the page,
//! custom ranges and price effective days use local calendar days.
use serde::{Deserialize, Serialize};

pub const DAY_SECS: i64 = 86_400;
pub const RETENTION_MONTHS: i32 = 24;
pub const MAX_RANGE_DAYS: i64 = 800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeZone {
    Local,
    Utc,
    /// Minutes east of UTC. Used by deterministic snapshot/query tests.
    Fixed(i32),
}

impl TimeZone {
    pub fn fixed(self) -> Option<i32> {
        match self { TimeZone::Fixed(minutes) => Some(minutes), _ => None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Period {
    Today,
    Last7,
    Last30,
    Last90,
    All,
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RangeError {
    Invalid,
    Order,
    Future,
    Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayRange {
    pub from: String,
    pub to: String,
    /// UTC seconds, inclusive start of `from` in the selected zone.
    pub start_epoch: i64,
    /// UTC seconds, exclusive end of `to` in the selected zone.
    pub end_epoch: i64,
}

impl DayRange {
    pub fn day_count(&self) -> i64 {
        days_from_civil_str(&self.from).zip(days_from_civil_str(&self.to)).map_or(0, |(a, b)| b - a + 1)
    }
    pub fn contains_epoch(&self, epoch: i64) -> bool { epoch >= self.start_epoch && epoch < self.end_epoch }
}

pub fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

// Pure proleptic-Gregorian date math (Howard Hinnant). Day 0 is 1970-01-01.
pub fn days_from_civil(y: i32, m: u32, d: u32) -> Option<i64> {
    if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = i64::from(m) + if m > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

pub fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (mp + if mp < 10 { 3 } else { -9 }) as u32;
    ((y + i64::from(m <= 2)) as i32, m, d)
}

pub fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    }
}

pub fn day_key(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn parse_day(value: &str) -> Option<i64> {
    if value.len() != 10 { return None; }
    let b = value.as_bytes();
    if b[4] != b'-' || b[7] != b'-' { return None; }
    if !b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit()) { return None; }
    let y: i32 = value[0..4].parse().ok()?;
    let m: u32 = value[5..7].parse().ok()?;
    let d: u32 = value[8..10].parse().ok()?;
    days_from_civil(y, m, d)
}

pub fn days_from_civil_str(day: &str) -> Option<i64> { parse_day(day) }
pub fn add_days(day: &str, n: i64) -> String {
    parse_day(day).map_or_else(|| day.to_owned(), |d| day_key(d + n))
}

pub fn add_months_first(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let total = i64::from(year) * 12 + i64::from(month.saturating_sub(1)) + i64::from(delta);
    ((total.div_euclid(12)) as i32, (total.rem_euclid(12) + 1) as u32)
}

// A Windows SYSTEMTIME expressed as UTC fields. Conversion to/from local zone
// is delegated to the current Windows time-zone rules, including DST.
#[cfg(windows)]
fn to_system_time(epoch: i64) -> windows_sys::Win32::Foundation::SYSTEMTIME {
    let (y, m, d) = civil_from_days(epoch.div_euclid(DAY_SECS));
    let sod = epoch.rem_euclid(DAY_SECS);
    let weekday = (epoch.div_euclid(DAY_SECS) + 4).rem_euclid(7) as u16; // Sunday = 0
    windows_sys::Win32::Foundation::SYSTEMTIME {
        wYear: y as u16, wMonth: m as u16, wDayOfWeek: weekday, wDay: d as u16,
        wHour: (sod / 3600) as u16, wMinute: ((sod % 3600) / 60) as u16,
        wSecond: (sod % 60) as u16, wMilliseconds: 0,
    }
}

#[cfg(windows)]
fn from_system_time(st: &windows_sys::Win32::Foundation::SYSTEMTIME) -> i64 {
    let days = days_from_civil(i32::from(st.wYear), u32::from(st.wMonth), u32::from(st.wDay)).unwrap_or(0);
    days * DAY_SECS + i64::from(st.wHour) * 3600 + i64::from(st.wMinute) * 60 + i64::from(st.wSecond)
}

#[cfg(windows)]
fn local_parts(epoch: i64) -> (i32, u32, u32, u16, u16, u16) {
    use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
    let utc = to_system_time(epoch);
    let mut local = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    let ok = unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) };
    if ok == 0 {
        let (y, m, d) = civil_from_days(epoch.div_euclid(DAY_SECS));
        let sod = epoch.rem_euclid(DAY_SECS);
        return (y, m, d, (sod / 3600) as u16, ((sod % 3600) / 60) as u16, (sod % 60) as u16);
    }
    (i32::from(local.wYear), u32::from(local.wMonth), u32::from(local.wDay), local.wHour, local.wMinute, local.wSecond)
}

/// Wall-clock parts (year, month, day, hour, minute, second) in the chosen zone.
pub fn zoned_parts(epoch: i64, tz: TimeZone) -> (i32, u32, u32, u16, u16, u16) {
    match tz {
        TimeZone::Utc => {
            let (y, m, d) = civil_from_days(epoch.div_euclid(DAY_SECS));
            let sod = epoch.rem_euclid(DAY_SECS);
            (y, m, d, (sod / 3600) as u16, ((sod % 3600) / 60) as u16, (sod % 60) as u16)
        }
        TimeZone::Fixed(minutes) => {
            let local = epoch + i64::from(minutes) * 60;
            let (y, m, d) = civil_from_days(local.div_euclid(DAY_SECS));
            let sod = local.rem_euclid(DAY_SECS);
            (y, m, d, (sod / 3600) as u16, ((sod % 3600) / 60) as u16, (sod % 60) as u16)
        }
        TimeZone::Local => local_parts(epoch),
    }
}

pub fn zoned_day(epoch: i64, tz: TimeZone) -> String {
    let (y, m, d, ..) = zoned_parts(epoch, tz);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn zoned_hour(epoch: i64, tz: TimeZone) -> u16 { zoned_parts(epoch, tz).3 }

/// Days since the Unix epoch for the local calendar date of `epoch`.
pub fn zoned_day_index(epoch: i64, tz: TimeZone) -> i64 {
    let (y, m, d, ..) = zoned_parts(epoch, tz);
    days_from_civil(y, m, d).unwrap_or(0)
}

/// 0 = Monday ... 6 = Sunday, matching the original fixed Monday-first weeks.
pub fn weekday_index(epoch: i64, tz: TimeZone) -> u8 {
    (zoned_day_index(epoch, tz) + 3).rem_euclid(7) as u8
}

/// UTC seconds of local midnight at the start of `day` in `tz`.
pub fn day_start_epoch(day: &str, tz: TimeZone) -> Option<i64> {
    let days = parse_day(day)?;
    match tz {
        TimeZone::Utc => Some(days * DAY_SECS),
        TimeZone::Fixed(minutes) => Some(days * DAY_SECS - i64::from(minutes) * 60),
        TimeZone::Local => {
            use windows_sys::Win32::System::Time::TzSpecificLocalTimeToSystemTime;
            let (y, m, d) = civil_from_days(days);
            let local = windows_sys::Win32::Foundation::SYSTEMTIME {
                wYear: y as u16, wMonth: m as u16, wDayOfWeek: 0, wDay: d as u16,
                wHour: 0, wMinute: 0, wSecond: 0, wMilliseconds: 0,
            };
            let mut utc = windows_sys::Win32::Foundation::SYSTEMTIME::default();
            let ok = unsafe { TzSpecificLocalTimeToSystemTime(std::ptr::null(), &local, &mut utc) };
            if ok == 0 {
                // A nonexistent local midnight (rare DST rule) still has to
                // produce an ordered bound; use the UTC civil day as a fallback.
                return Some(days * DAY_SECS);
            }
            Some(from_system_time(&utc))
        }
    }
}

pub fn today(tz: TimeZone, now: i64) -> String { zoned_day(now, tz) }

pub fn resolve_period(period: Period, from: Option<&str>, to: Option<&str>, tz: TimeZone, now: i64) -> Result<DayRange, RangeError> {
    let today_key = today(tz, now);
    let (from_day, to_day) = match period {
        Period::Today => (today_key.clone(), today_key.clone()),
        Period::Last7 => (add_days(&today_key, -6), today_key.clone()),
        Period::Last30 => (add_days(&today_key, -29), today_key.clone()),
        Period::Last90 => (add_days(&today_key, -89), today_key.clone()),
        Period::All => {
            let days = parse_day(&today_key).ok_or(RangeError::Invalid)?;
            let (y, m, _) = civil_from_days(days);
            let (fy, fm) = add_months_first(y, m, -RETENTION_MONTHS);
            (format!("{fy:04}-{fm:02}-01"), today_key.clone())
        }
        Period::Custom => {
            let (from, to) = (from.unwrap_or(""), to.unwrap_or(""));
            let (Some(f), Some(t)) = (parse_day(from), parse_day(to)) else { return Err(RangeError::Invalid); };
            let today_days = parse_day(&today_key).ok_or(RangeError::Invalid)?;
            if f > t { return Err(RangeError::Order); }
            if t > today_days { return Err(RangeError::Future); }
            if t - f > MAX_RANGE_DAYS { return Err(RangeError::Span); }
            (from.to_owned(), to.to_owned())
        }
    };
    let start_epoch = day_start_epoch(&from_day, tz).ok_or(RangeError::Invalid)?;
    let end_epoch = day_start_epoch(&add_days(&to_day, 1), tz).ok_or(RangeError::Invalid)?;
    if end_epoch <= start_epoch { return Err(RangeError::Invalid); }
    Ok(DayRange { from: from_day, to: to_day, start_epoch, end_epoch })
}

pub fn rolling_days(days: i64, tz: TimeZone, now: i64) -> DayRange {
    let today_key = today(tz, now);
    let from = add_days(&today_key, -(days.max(1) - 1));
    DayRange {
        start_epoch: day_start_epoch(&from, tz).unwrap_or(0),
        end_epoch: day_start_epoch(&add_days(&today_key, 1), tz).unwrap_or(0),
        from, to: today_key,
    }
}

pub fn format_local_datetime(epoch: i64, tz: TimeZone) -> String {
    let (y, m, d, h, min, _) = zoned_parts(epoch, tz);
    format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}")
}

pub fn local_day_bounds(day: &str, tz: TimeZone) -> Option<(i64, i64)> {
    let start = day_start_epoch(day, tz)?;
    let end = day_start_epoch(&add_days(day, 1), tz)?;
    (end > start).then_some((start, end))
}

#[cfg(windows)]
fn wide_zone_name(units: &[u16]) -> String {
    let len = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..len]).trim().to_owned()
}

/// Current Windows time-zone key (or standard name) plus the present UTC
/// offset, for example "China Standard Time (UTC+08:00)".
pub fn local_time_zone_label() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Time::GetDynamicTimeZoneInformation;
        let mut info = windows_sys::Win32::System::Time::DYNAMIC_TIME_ZONE_INFORMATION::default();
        let state = unsafe { GetDynamicTimeZoneInformation(&mut info) };
        if state != u32::MAX {
            let key = wide_zone_name(&info.TimeZoneKeyName);
            let standard = wide_zone_name(&info.StandardName);
            let name = if key.is_empty() { standard } else { key };
            let now = now_epoch();
            let (year, month, day, hour, minute, second) = local_parts(now);
            let local = days_from_civil(year, month, day).unwrap_or(0) * DAY_SECS
                + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second);
            let minutes = ((local - now) / 60) as i32;
            let sign = if minutes < 0 { '-' } else { '+' };
            let minutes = minutes.abs();
            let offset = format!("UTC{sign}{:02}:{:02}", minutes / 60, minutes % 60);
            if !name.is_empty() {
                return format!("{name} ({offset})");
            }
            return offset;
        }
    }
    "UTC".to_owned()
}
