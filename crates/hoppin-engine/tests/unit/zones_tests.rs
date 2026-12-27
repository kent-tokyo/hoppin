use super::*;

fn utc(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap()
}

#[test]
fn current_rules() {
    // British Columbia stays on -07:00 from 2026 (tzdata 2026a).
    let van = Tz::from_str_insensitive("america/vancouver").unwrap();
    let t = van.from_utc_datetime(&utc("2026-12-01 12:00"));
    assert_eq!(t.format("%H:%M %:z").to_string(), "05:00 -07:00");
    assert_eq!("America/Vancouver".parse::<Tz>(), Ok(van));
    assert!("america/vancouver".parse::<Tz>().is_err());
}

#[test]
fn repeated_and_skipped_times() {
    let ny: Tz = "America/New_York".parse().unwrap();
    let twice = ny.from_local_datetime(&utc("2026-11-01 01:30"));
    let (a, b) = (twice.earliest().unwrap(), twice.latest().unwrap());
    assert_eq!(a.format("%:z %Z").to_string(), "-04:00 EDT");
    assert_eq!(b.format("%:z %Z").to_string(), "-05:00 EST");
    assert_eq!(
        ny.from_local_datetime(&utc("2026-03-08 02:30")),
        MappedLocalTime::None
    );
}
