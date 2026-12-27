//! Conservative, offline suggestions. Parse an explicit leading date/time and
//! trailing standalone tags only; never rewrite text that is already stored.
use super::{
    Task,
    clock::{DAY, DAYS},
    day,
};
use crate::usage::time::parse_day;
use regex::Regex;
use std::sync::LazyLock;

mod notice;
pub(super) mod times;
pub(crate) use notice::outage_drafts;

const CALENDAR_DAY: &str = concat!(
    r"(?:今天|今日|明天|明日|[后後]天|[本这這下]?(?:周|週|星期)[一二三四五六日天]",
    r"|[0-9]{4}-[0-9]{2}-[0-9]{2})"
);
static DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("^{CALENDAR_DAY}")).unwrap());
// Requiring 分 after spoken minutes keeps the 一 in “三点一对一” in the title.
const LOCAL_CLOCK: &str = concat!(
    r"(早上|上午|中午|下午|晚上|傍晚|凌晨)?[ ]*",
    r"([0-9]{1,2}|[零一二两兩三四五六七八九十]{1,3})",
    r"(?:[:：]([0-9]{2})|[点時點时](?:(半)|([0-9]{1,2}|[零一二两兩三四五六七八九十]{1,3})分|[钟鐘])?)"
);
static CLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("^{LOCAL_CLOCK}")).unwrap());
static OFFSET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^([0-9]{1,4}|[零一二两兩三四五六七八九十]{1,3}|半)[ ]*(分钟|分鐘|小时|小時|天)[后後]",
    )
    .unwrap()
});

fn digit(n: char) -> Option<i64> {
    "零一二三四五六七八九"
        .chars()
        .position(|c| c == n)
        .map(|i| i as i64)
}
fn number(text: &str) -> Option<i64> {
    if let Ok(n) = text.parse::<i64>() {
        return Some(n);
    }
    if matches!(text, "两" | "兩") {
        return Some(2);
    }
    match text.chars().collect::<Vec<_>>().as_slice() {
        ['十'] => Some(10),
        [n] => digit(*n),
        ['十', ones] => Some(10 + digit(*ones)?),
        [tens, '十'] => Some(10 * digit(*tens)?),
        [tens, '十', ones] => Some(10 * digit(*tens)? + digit(*ones)?),
        ['零', ones] => digit(*ones),
        _ => None,
    }
}

fn calendar(value: &str, today: i64) -> Option<i64> {
    let days = match value {
        "今天" | "今日" => today,
        "明天" | "明日" => today + 1,
        "后天" | "後天" => today + 2,
        v if v.starts_with(|c: char| c.is_ascii_digit()) => parse_day(v)?,
        _ => {
            let n = match value.chars().last()? {
                '日' | '天' => 7,
                c => digit(c)?,
            };
            let weekday = (today + 3).rem_euclid(7);
            let target = today - weekday + n - 1;
            if value.starts_with('下') || (target < today && !value.starts_with(['本', '这', '這']))
            {
                target + 7
            } else {
                target
            }
        }
    };
    DAYS.contains(&days).then_some(days)
}

fn clock(text: &str) -> Option<(i64, &str)> {
    let m = CLOCK.captures(text)?;
    let mut h = number(&m[2])?;
    let minute = if m.get(4).is_some() {
        30
    } else if let Some(val) = m.get(3).or(m.get(5)) {
        number(val.as_str())?
    } else {
        0
    };
    h = match m.get(1).map(|v| v.as_str()) {
        None if h < 24 => h,
        Some("早上" | "上午" | "凌晨") if h < 12 => h,
        Some("下午" | "晚上" | "傍晚") if (1..12).contains(&h) => h + 12,
        Some("中午") if (11..=12).contains(&h) => h,
        Some("中午") if (1..=2).contains(&h) => h + 12,
        _ => return None,
    };
    let rest = text[m.get(0)?.end()..].trim_start();
    if minute >= 60
        || rest.starts_with([':', '：', '分', '秒', '点', '时', '點', '時'])
        || rest.starts_with(|c: char| c.is_ascii_digit())
    {
        return None;
    }
    Some((h * 60 + minute, rest))
}

fn offset_time(m: &regex::Captures<'_>, at: i64) -> Option<i64> {
    let amount = match (&m[1], &m[2]) {
        ("半", "小时" | "小時") => 30,
        (n, "分钟" | "分鐘") => number(n)?,
        (n, "小时" | "小時") => number(n)? * 60,
        (n, "天") => number(n)? * DAY,
        _ => return None,
    };
    if amount == 0 {
        return None;
    }
    let minute = at.checked_add(amount)?;
    DAYS.contains(&day(minute)).then_some(minute)
}

fn schedule(raw: &str, at: i64) -> Option<(i64, bool, &str)> {
    let (text, prefix) = raw
        .strip_prefix("提醒我")
        .map_or((raw, false), |s| (s.trim_start(), true));
    let (due, timed, remaining) = if let Some(m) = OFFSET.captures(text) {
        (
            offset_time(&m, at)?,
            true,
            text[m.get(0)?.end()..].trim_start(),
        )
    } else {
        let m = DATE.find(text)?;
        if times::unsupported_clock(text) {
            return None;
        }
        let date = calendar(m.as_str(), day(at))?;
        let rest = text[m.end()..].trim_start();
        if let Some((time, suffix)) = clock(rest) {
            (date * DAY + time, true, suffix)
        } else {
            if [
                "早上", "上午", "中午", "下午", "晚上", "傍晚", "凌晨", "今天", "明天", "后天",
            ]
            .iter()
            .any(|s| rest.starts_with(s))
                || CLOCK.is_match(rest)
                || rest.starts_with(|c: char| c.is_ascii_digit())
                || rest.starts_with([':', '：', '-', '/'])
            {
                return None;
            }
            (date * DAY + DAY - 1, false, rest)
        }
    };
    if !DAYS.contains(&day(due)) {
        return None;
    }
    let (title, remind) = remaining
        .strip_prefix("提醒我")
        .map_or((remaining, prefix), |s| (s.trim_start(), true));
    if remind && !timed {
        return None;
    }
    let title = title.trim_start_matches(['，', ',', '：', ':', ' ']);
    let next = title
        .trim_start_matches(['到', '至', '或', '-', '–', '—', '~', '～', '/', '、'])
        .trim_start();
    if title.is_empty() || DATE.is_match(next) || CLOCK.is_match(next) || OFFSET.is_match(next) {
        return None;
    }
    Some((due, remind, title))
}

pub fn recognize(text: &str, at: i64) -> Option<Task> {
    let mut raw = text.trim();
    if raw.is_empty() || raw.len() > 2048 || raw.contains(['\n', '\r']) {
        return None;
    }
    let mut tags = Vec::new();
    while let Some((head, tail)) = raw.rsplit_once(char::is_whitespace) {
        let Some(tag) = tail.strip_prefix('#') else {
            break;
        };
        if !tag.chars().any(char::is_alphabetic)
            || tag.chars().count() > 64
            || !tag
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
        {
            break;
        }
        if !tags.contains(&tag) {
            tags.push(tag);
        }
        raw = head.trim_end();
    }
    let mut task = Task {
        tags: tags.into_iter().rev().map(str::to_owned).collect(),
        ..Task::default()
    };
    if let Some((when, remind, title)) = schedule(raw, at) {
        // “提醒我” requests a notification, not an extra deadline.
        task.due = (!remind).then_some(when);
        task.remind = remind.then_some(when);
        task.title = title.to_owned();
    } else if !task.tags.is_empty() {
        task.title = raw.to_owned();
    } else {
        return None;
    }
    task.valid_fields().ok()?;
    Some(task)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::todo::parse_time;
    fn t(v: &str) -> i64 {
        parse_time(v, true).unwrap().unwrap()
    }
    #[test]
    fn explicit_date_time_and_tags_leave_an_editable_title() {
        let base = t("2026-12-26 11:35");
        for (raw, result) in [
            ("明天下午三点交稿 #工作", "2026-12-27 15:00"),
            ("下周一上午九点半 交稿 #工作", "2026-12-28 09:30"),
            ("周五 14:05 交稿 #工作", "2027-01-01 14:05"),
            ("明天交稿 #工作", "2026-12-27"),
            ("2028-02-29 交稿 #工作", "2028-02-29"),
            ("后天晚上八点二十分交稿 #工作", "2026-12-28 20:20"),
            ("後天晚上八點二十分交稿 #工作", "2026-12-28 20:20"),
            ("下週一下午兩點鐘交稿 #工作", "2026-12-28 14:00"),
        ] {
            let task = recognize(raw, base).unwrap();
            assert_eq!(task.title, "交稿");
            assert_eq!(task.tags, ["工作"]);
            assert_eq!(task.due, Some(t(result)));
            assert_eq!(task.remind, None);
        }
        let task = recognize("半小时后提醒我检查 #工作 #急", base).unwrap();
        assert_eq!(task.remind, Some(base + 30));
        assert_eq!(task.due, None);
        assert_eq!(task.title, "检查");
        assert_eq!(task.tags, ["工作", "急"]);
        let task = recognize("明天下午三点一对一", base).unwrap();
        assert_eq!(task.title, "一对一");
        assert_eq!(task.due, Some(t("2026-12-27 15:00")));
        let task = recognize("明天9点到10点开会 #工作", base).unwrap();
        assert_eq!(task.title, "明天9点到10点开会");
        assert_eq!(task.due, None);
        let task = recognize("提醒我明天10:20交稿", base).unwrap();
        assert_eq!(task.remind, Some(t("2026-12-27 10:20")));
        assert_eq!(task.due, None);
    }
    #[test]
    fn prose_urls_issue_numbers_and_invalid_times_are_not_converted() {
        for input in [
            "今天",
            "明天下午讨论",
            "明天25:60交稿",
            "明天 3:00 PM 交稿",
            "提醒我明天 12:00 a.m. 交稿",
            "明天 3:00 UTC 交稿",
            "明天二十五点开会",
            "明天四点到五点开会",
            "明天9:00–10:30开会",
            "明天或后天交稿",
            "下周一至下周三出差",
            "明天下午三点提醒我后天开会",
            "明天下午15:00交稿",
            "重看明天下午三点的安排",
            "2026-02-29 会议",
            "看 https://a.example/#work",
            "修复 #123",
            "今天 9:30:20 开会",
            "明天开会\n交稿",
            "明天提醒我面试",
        ] {
            assert_eq!(recognize(input, 0), None, "{input}");
        }
    }
}
