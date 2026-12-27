use super::*;

fn east(ms: i64) -> Option<i64> {
    Some(ms + 8 * 60 * MINUTE)
}

#[test]
fn meeting_unixtime_and_explicit_zones_share_the_same_event() {
    let utc = convert_with("2026-12-31 18:30 UTC", Unit::Date, east).unwrap();
    assert!(utc.local.starts_with("2027-01-01 "));
    assert!(utc.local.ends_with("02:30 +08:00"));
    assert_eq!(utc.day_delta, 1);
    let seconds = convert_with("2026-12-31T23:30:00+05:00", Unit::Date, east).unwrap();
    assert_eq!(
        seconds,
        convert_with("1798741800", Unit::Seconds, east).unwrap()
    );
    let millis = convert_with("1798741800123", Unit::Millis, east).unwrap();
    assert!(millis.local.ends_with("02:30:00.123 +08:00"));
    assert_eq!(
        millis,
        convert_with("2026-12-31T18:30:00.123Z", Unit::Date, east).unwrap()
    );
    assert!(
        convert_with("2028-02-29 23:44:00.1 -02:00", Unit::Date, east)
            .unwrap()
            .local
            .ends_with("09:44:00.100 +08:00")
    );
}

#[test]
fn unit_and_offset_must_be_explicit_and_invalid_input_never_reaches_windows() {
    for invalid in [
        "",
        "2026-12-31",
        "2026-12-31 18:30",
        "2026-12-31 18:30 CST",
        "18:30Z",
        "2026-02-29 12:00Z",
        "2025-10-10T24:00Z",
        "2025-10-10T23:60Z",
        "2026-12-31 18:30:60Z",
        "2026-12-31 18:30:55.0003Z",
        "2026-12-31T18:30-00:00",
        "2026-12-31 18:30 +14:01",
        "2026-12-31 18:30 UTC 20:00 UTC",
        "会期2026-12-31 18:30Z",
    ] {
        assert!(convert_with(invalid, Unit::Date, |_| panic!("invalid time")).is_err());
    }
    assert_eq!(convert_with("123", Unit::Date, east), Err(Problem::Choice));
    assert_eq!(
        convert_with("9223372036854775807", Unit::Seconds, east),
        Err(Problem::Bounds)
    );
    assert_eq!(
        convert_with("-9223372036854775808", Unit::Millis, east),
        Err(Problem::Bounds)
    );
    assert_eq!(
        convert_with("2026-12-31 18:30Z", Unit::Date, |_| None),
        Err(Problem::System)
    );
}

#[test]
fn repeated_wall_times_keep_the_event_offset_and_signed_epochs_use_floor_division() {
    let transition = parse("2026-11-01T06:00Z", Unit::Date).unwrap().utc;
    let zone = |utc| Some(utc - if utc < transition { 4 } else { 5 } * 60 * MINUTE);
    let first = convert_with("2026-11-01T05:30Z", Unit::Date, zone).unwrap();
    let second = convert_with("2026-11-01T06:30Z", Unit::Date, zone).unwrap();
    assert!(first.local.ends_with("01:30 -04:00"));
    assert!(second.local.ends_with("01:30 -05:00"));
    let west = convert_with("2026-01-01T00:30+12:00", Unit::Date, zone).unwrap();
    assert_eq!(west.day_delta, -1);
    assert!(west.local.starts_with("2025-12-31 "));
    let early = convert_with("-1", Unit::Millis, east).unwrap();
    assert_eq!(early.day_delta, 1);
    assert!(early.local.ends_with("07:59:59.999 +08:00"));
}
