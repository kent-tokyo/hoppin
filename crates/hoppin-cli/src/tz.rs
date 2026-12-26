//! Time zone for relative periods (`today`, `this-month`, ...).
//!
//! Accepts a UTC offset (`+09:00`), an IANA name (`Asia/Tokyo`, any case),
//! a few unambiguous abbreviations (`JST`, `KST`, ...) and common CJK names
//! (`日本`, `北京时间`, ...). The offset is taken at the moment of the run, so
//! zones with daylight saving time give the right date all year.

use chrono::{Offset, TimeZone, Utc};
use hoppin_engine::zones::Tz;

/// A time zone given by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// A fixed offset in minutes east of UTC.
    Fixed(i32),
    /// A named zone from the IANA time zone database.
    Named(Tz),
}

impl Zone {
    /// UTC offset in minutes at the given Unix time (seconds).
    pub fn offset_minutes_at(self, unix_secs: i64) -> i32 {
        match self {
            Zone::Fixed(m) => m,
            Zone::Named(tz) => {
                let utc = Utc
                    .timestamp_opt(unix_secs, 0)
                    .single()
                    .unwrap_or_else(Utc::now);
                tz.offset_from_utc_datetime(&utc.naive_utc())
                    .fix()
                    .local_minus_utc()
                    / 60
            }
        }
    }

    /// UTC offset in minutes now.
    pub fn offset_minutes_now(self) -> i32 {
        self.offset_minutes_at(Utc::now().timestamp())
    }
}

/// Abbreviations and local names, mapped to IANA names. Only names that
/// mean one zone are listed: `CST` (China or US Central) and `IST` (India,
/// Ireland or Israel) are refused with a hint instead.
const ALIASES: &[(&str, &str)] = &[
    ("UTC", "UTC"),
    ("GMT", "UTC"),
    ("Z", "UTC"),
    ("JST", "Asia/Tokyo"),
    ("KST", "Asia/Seoul"),
    ("HKT", "Asia/Hong_Kong"),
    ("SGT", "Asia/Singapore"),
    // Japanese
    ("日本", "Asia/Tokyo"),
    ("日本時間", "Asia/Tokyo"),
    ("東京", "Asia/Tokyo"),
    ("中国", "Asia/Shanghai"),
    ("中国時間", "Asia/Shanghai"),
    ("北京時間", "Asia/Shanghai"),
    ("台湾", "Asia/Taipei"),
    ("台湾時間", "Asia/Taipei"),
    ("香港", "Asia/Hong_Kong"),
    ("韓国", "Asia/Seoul"),
    ("韓国時間", "Asia/Seoul"),
    // Chinese (Simplified / Traditional)
    ("北京时间", "Asia/Shanghai"),
    ("中国时间", "Asia/Shanghai"),
    ("中國", "Asia/Shanghai"),
    ("台灣", "Asia/Taipei"),
    ("台北", "Asia/Taipei"),
    ("台灣時間", "Asia/Taipei"),
    ("日本时间", "Asia/Tokyo"),
    ("韩国", "Asia/Seoul"),
    // Korean
    ("한국", "Asia/Seoul"),
    ("서울", "Asia/Seoul"),
    ("한국 시간", "Asia/Seoul"),
    ("일본", "Asia/Tokyo"),
    ("중국", "Asia/Shanghai"),
];

/// Abbreviations that mean several zones.
const AMBIGUOUS: &[(&str, &str)] = &[
    (
        "CST",
        "Asia/Shanghai (China) or America/Chicago (US Central)",
    ),
    (
        "IST",
        "Asia/Kolkata (India), Europe/Dublin or Asia/Jerusalem",
    ),
    ("BST", "Europe/London or Asia/Dhaka"),
];

/// Parse `+09:00`, `-05:30`, `+9`, `Asia/Tokyo`, `JST`, `日本時間`, ...
pub fn parse_zone(s: &str) -> Result<Zone, String> {
    let t = s.trim();
    if t.starts_with(['+', '-']) || t.bytes().next().is_some_and(|b| b.is_ascii_digit()) {
        return parse_offset(t).map(Zone::Fixed);
    }
    if let Some((_, hint)) = AMBIGUOUS.iter().find(|(a, _)| a.eq_ignore_ascii_case(t)) {
        return Err(format!(
            "time zone {t:?} is ambiguous: use {hint}, or an offset like +08:00"
        ));
    }
    let name = ALIASES
        .iter()
        .find(|(a, _)| a.eq_ignore_ascii_case(t))
        .map_or(t, |(_, iana)| iana);
    Tz::from_str_insensitive(name)
        .map(Zone::Named)
        .map_err(|_| {
            format!(
                "unknown time zone {t:?}: use an IANA name such as Asia/Tokyo, \
             Asia/Shanghai, Asia/Taipei, Asia/Seoul, an abbreviation such as JST, \
             or an offset like +09:00"
            )
        })
}

/// Parse `+09:00`, `-05:30`, `+9` into minutes.
fn parse_offset(s: &str) -> Result<i32, String> {
    let err = || format!("invalid time zone offset {s:?} (expected like +09:00)");
    let (sign, rest) = match s.as_bytes().first() {
        Some(b'+') => (1, &s[1..]),
        Some(b'-') => (-1, &s[1..]),
        _ => (1, s),
    };
    let (h, m) = rest.split_once(':').unwrap_or((rest, "0"));
    let h: i32 = h.parse().map_err(|_| err())?;
    let m: i32 = m.parse().map_err(|_| err())?;
    if !(0..=14).contains(&h) || !(0..60).contains(&m) {
        return Err(err());
    }
    Ok(sign * (h * 60 + m))
}

#[cfg(test)]
mod tests {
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
}
