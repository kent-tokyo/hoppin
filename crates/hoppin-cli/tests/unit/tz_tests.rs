use super::*;

fn now(s: &str) -> i32 {
    parse_zone(s).unwrap().offset_minutes_now()
}

#[test]
fn offsets() {
    assert_eq!(parse_zone("+09:00"), Ok(Zone::Fixed(540)));
    assert_eq!(parse_zone("-05:30"), Ok(Zone::Fixed(-330)));
    assert_eq!(parse_zone("+8"), Ok(Zone::Fixed(480)));
    assert_eq!(parse_zone("9"), Ok(Zone::Fixed(540)));
    for bad in ["+15:00", "+09:60", "+x", "+"] {
        assert!(parse_zone(bad).is_err(), "{bad}");
    }
}

#[test]
fn names_and_aliases() {
    for (name, minutes) in [
        ("Asia/Tokyo", 540),
        ("asia/tokyo", 540),
        ("JST", 540),
        ("jst", 540),
        ("日本時間", 540),
        ("Asia/Shanghai", 480),
        ("北京时间", 480),
        ("中国", 480),
        ("Asia/Taipei", 480),
        ("台灣", 480),
        ("Asia/Hong_Kong", 480),
        ("Asia/Seoul", 540),
        ("한국", 540),
        ("UTC", 0),
        ("GMT", 0),
    ] {
        assert_eq!(now(name), minutes, "{name}");
    }
    assert_eq!(
        parse_zone(" Asia/Tokyo "),
        Ok(Zone::Named("Asia/Tokyo".parse().unwrap()))
    );
}

#[test]
fn ambiguous_and_unknown_names_are_refused() {
    let e = parse_zone("CST").unwrap_err();
    assert!(
        e.contains("ambiguous") && e.contains("Asia/Shanghai"),
        "{e}"
    );
    assert!(parse_zone("IST").unwrap_err().contains("ambiguous"));
    let e = parse_zone("Asia/Tokio").unwrap_err();
    assert!(e.contains("unknown time zone"), "{e}");
}

#[test]
fn daylight_saving_time_follows_the_run_date() {
    let ny = parse_zone("America/New_York").unwrap();
    // 2026-01-15 and 2026-07-15 at 12:00 UTC.
    assert_eq!(ny.offset_minutes_at(1_768_478_400), -300);
    assert_eq!(ny.offset_minutes_at(1_784_116_800), -240);
    // Tokyo has no DST.
    let tokyo = parse_zone("Asia/Tokyo").unwrap();
    assert_eq!(tokyo.offset_minutes_at(1_784_116_800), 540);
}
