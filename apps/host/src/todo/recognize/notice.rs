//! Local suggestions for a clearly timed interruption. Only consulted after
//! an explicit AI request returned a valid, empty list. Never schedule alarms.
use super::*;
use crate::todo::format_time;
use platform_win::locale::pick;

static DATES: LazyLock<Regex> = LazyLock::new(|| Regex::new(CALENDAR_DAY).unwrap());
static TIMES: LazyLock<Regex> = LazyLock::new(|| Regex::new(LOCAL_CLOCK).unwrap());
static OUTAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:不可|不能|[无無]法)(?:使用|用|[访訪][问問]|登[录入]|[连連]接|提供服[务務])",
        r"|[暂暫]停(?:使用|[运運]行|[开開]放|服[务務])|停服|停[机機]|服[务務](?:中[断斷]|[暂暫]停)"
    ))
    .unwrap()
});
static EXCLUDE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"取消|撤[销銷]|延期|推[迟遲]|已恢[复復]|[业業][务務]正常|不影[响響]|不[会會]|不再|[无無][需須]",
        r"|非停|不停|未停|不中[断斷]|[时時][区區]|[时時][间間]以|北京[时時][间間]|(?i-u:UTC|GMT)"
    )).unwrap()
});

// Accept one explicit local date + time range. The end may share the same
// date. Never advance an ambiguous overnight time or combine two windows.
fn interval(text: &str, impact: regex::Match<'_>, at: i64) -> Option<(i64, i64)> {
    let mut dates = DATES.find_iter(text);
    let first = dates.next()?;
    let from = calendar(first.as_str(), day(at))?;
    let (start, rest) = clock(text[first.end()..].trim_start())?;
    let rest = rest.strip_prefix('整').unwrap_or(rest).trim_start();
    let rest = rest
        .strip_prefix(['至', '到', '–', '—', '-', '~', '～'])?
        .trim_start();
    let (to, rest) = if let Some(date) = DATE.find(rest) {
        dates.next()?;
        (
            calendar(date.as_str(), day(at))?,
            rest[date.end()..].trim_start(),
        )
    } else {
        (from, rest)
    };
    let (end, rest) = clock(rest)?;
    let rest = rest.strip_prefix('整').unwrap_or(rest).trim_start();
    let start = from * DAY + start;
    let end = to * DAY + end;
    let gap = if impact.end() <= first.start() {
        &text[impact.end()..first.start()]
    } else {
        text.get(text.len() - rest.len()..impact.start())?
    };
    if dates.next().is_some()
        || TIMES.is_match(&text[..first.start()])
        || TIMES.is_match(rest)
        || gap.contains(['。', '！', '？', '!', '?', ';', '；'])
        || gap.chars().count() > 64
        || rest.starts_with(['到', '至', '或', 'Z', '+', '-', '~', '～'])
        || start >= end
        || end <= at
    {
        return None;
    }
    Some((start, end))
}

/// Describe the affected service if a short subject immediately precedes
/// the interruption. Avoid copying whole paragraphs or source metadata.
fn subject(prefix: &str) -> &str {
    let phrase = prefix
        .rsplit(['，', ',', '。', '；', ';', '、', '\n', '：', ':'])
        .next()
        .unwrap_or_default()
        .trim();
    let name = phrase
        .strip_suffix("暂时")
        .or_else(|| phrase.strip_suffix("暫時"))
        .unwrap_or(phrase)
        .trim_end_matches(['将', '將', '均', '暂', '暫'])
        .trim_end();
    if (2..=24).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_alphabetic() || matches!(c, ' ' | '-' | '_'))
    {
        name
    } else {
        pick("服务", "Service", "服務")
    }
}

pub(crate) fn outage_drafts(text: &str, at: i64) -> Option<Vec<Task>> {
    if text.chars().count() > 2048 || EXCLUDE.is_match(text) || times::unsupported_clock(text) {
        return None;
    }
    let impact = OUTAGE.find(text)?;
    let (start, end) = interval(text, impact, at)?;
    let subject = subject(&text[..impact.start()]);
    let (from, to) = (format_time(start), format_time(end));
    let notes = platform_win::tr_format!(
        "{subject}预计暂停时间为 {from} 至 {to}。恢复时间以实际情况为准。",
        "Expected outage for {subject} from {from} to {to}. The actual restart may vary.",
        "{subject}預計暫停時間為 {from} 至 {to}。恢復時間以實際情況為準。"
    );
    let mut tasks = Vec::with_capacity(2);
    if at < start {
        tasks.push(Task {
            id: 1,
            title: pick(
                "停服前安排受影响的工作",
                "Plan affected work before the outage",
                "停服前安排受影響的工作",
            )
            .into(),
            notes: notes.clone(),
            due: Some(start),
            ..Default::default()
        });
    }
    tasks.push(Task {
        id: tasks.len() as u64 + 1,
        title: platform_win::tr_format!(
            "检查{subject}是否恢复",
            "Check whether {subject} is back online",
            "檢查{subject}是否恢復"
        ),
        notes,
        start: Some(end),
        ..Default::default()
    });
    Some(tasks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::todo::{parse_time, validate_drafts};

    fn t(s: &str) -> i64 {
        parse_time(s, false).unwrap().unwrap()
    }

    #[test]
    fn relative_range_spans_midnight_without_a_dependency_or_an_alarm() {
        let source = "测试环境维护, 预计于今日17点整至明日12点整, 演示平台所有业务将不可使用";
        let from = t("2032-02-28 17:00");
        let to = t("2032-02-29 12:00");
        let rows = outage_drafts(source, from - 1).unwrap();
        validate_drafts(&rows).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].start, rows[0].due), (None, Some(from)));
        assert_eq!((rows[1].start, rows[1].due), (Some(to), None));
        assert!(rows[1].title.contains("演示平台"));
        for row in rows {
            assert!(row.notes.contains("2032-02-28 17:00"));
            assert!(row.notes.contains("2032-02-29 12:00"));
            assert!(!row.notes.contains("测试环境维护"));
            assert!(row.remind.is_none() && row.deps.is_empty() && row.original.is_empty());
        }
        let ongoing = outage_drafts(source, from).unwrap();
        assert_eq!(ongoing.len(), 1);
        assert_eq!(ongoing[0].start, Some(to));
        assert_eq!(ongoing[0].id, 1);
    }

    #[test]
    fn absolute_or_same_day_ranges_accept_chinese_clocks_and_end_on_time() {
        let at = t("2030-12-31 09:00");
        for (text, start, end) in [
            (
                "今天 10:15–11:30 暂停使用",
                "2030-12-31 10:15",
                "2030-12-31 11:30",
            ),
            (
                "服務中斷，今日下午三點半到明日上午九點",
                "2030-12-31 15:30",
                "2031-01-01 09:00",
            ),
            (
                "2031-01-02 18:00 至 2031-01-03 02:00，系统暂时无法访问",
                "2031-01-02 18:00",
                "2031-01-03 02:00",
            ),
        ] {
            let rows = outage_drafts(text, at).unwrap();
            assert_eq!(rows[0].due, Some(t(start)));
            assert_eq!(rows[1].start, Some(t(end)));
        }
        let text = "2031-01-01 01:00 至 02:00 停服";
        assert_eq!(outage_drafts(text, t("2031-01-01 01:59")).unwrap().len(), 1);
        assert!(outage_drafts(text, t("2031-01-01 02:00")).is_none());
    }

    #[test]
    fn do_not_invent_work_for_past_ambiguous_unrelated_or_cancelled_notices() {
        let at = t("2030-05-14 15:00");
        for raw in [
            "今日9点至10点，暂停服务",
            "今日9点至明日11点，服务不会中断",
            "今日17点至明日12点停服计划取消",
            "今日17点至明日12点，服务已恢复",
            "今日17点至明日12点，发送邮件",
            "今日17点至12点，系统不可用",
            "今日27点至明日12点，系统不可用",
            "今日17点至明日12点 UTC，系统不可用",
            "今日17点至明日12点 CST，系统不可用",
            "今日17:00 至 明日12:00 JST，系统不可用",
            "今天至明天停服",
            "今天17点至18点，明天9点至12点，系统不可用",
            "今天17点至18点、20点至21点，系统不可用",
            "检查发现系统不可用。今日17点至18点召开例会",
            "今日17:00-18:00 集合。场地无法使用时另行通知",
            "今日17点至明日12点 gmt，系统不可用",
            "系统将暂停服务，时间待定",
        ] {
            assert!(outage_drafts(raw, at).is_none(), "{raw}");
        }
    }
}
