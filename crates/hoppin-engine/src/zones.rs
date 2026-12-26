//! IANA time zones for `chrono`, from the database bundled in `jiff-tzdb`
//! (`chrono-tz` 0.10.4 carries tzdata 2025b).

use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;
use std::sync::{Mutex, OnceLock, PoisonError};

use chrono::{FixedOffset, MappedLocalTime, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use jiff::tz::{AmbiguousOffset, TimeZone as Rules};

/// A named zone, such as `Asia/Tokyo`.
#[derive(Clone, Copy)]
pub struct Tz {
    name: &'static str,
    rules: &'static Rules,
}

impl Tz {
    /// The zone of an IANA name, in any letter case.
    pub fn from_str_insensitive(name: &str) -> Result<Tz, String> {
        let (name, data) =
            jiff_tzdb::get(name).ok_or_else(|| format!("unknown time zone {name:?}"))?;
        static CACHE: OnceLock<Mutex<HashMap<&'static str, &'static Rules>>> = OnceLock::new();
        let mut cache = CACHE
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let rules = match cache.get(name) {
            Some(r) => *r,
            None => {
                let rules = Rules::tzif(name, data).map_err(|e| e.to_string())?;
                // Once per zone name, so it stays small.
                let rules: &'static Rules = Box::leak(Box::new(rules));
                cache.insert(name, rules);
                rules
            }
        };
        Ok(Tz { name, rules })
    }

    /// Coordinated Universal Time.
    pub fn utc() -> Tz {
        static UTC: Rules = Rules::UTC;
        Tz {
            name: "UTC",
            rules: &UTC,
        }
    }

    pub fn name(self) -> &'static str {
        self.name
    }

    fn offset(self, seconds: i32, abbreviation: &'static str) -> ZoneOffset {
        ZoneOffset {
            zone: self,
            fixed: FixedOffset::east_opt(seconds).unwrap_or_else(utc_offset),
            abbreviation,
        }
    }
}

fn utc_offset() -> FixedOffset {
    FixedOffset::east_opt(0).expect("zero is an offset")
}

/// Like `chrono-tz`: the exact name, or in any letter case with
/// [`Tz::from_str_insensitive`].
impl FromStr for Tz {
    type Err = String;

    fn from_str(s: &str) -> Result<Tz, String> {
        let tz = Tz::from_str_insensitive(s)?;
        if tz.name == s {
            Ok(tz)
        } else {
            Err(format!("unknown time zone {s:?}"))
        }
    }
}

impl PartialEq for Tz {
    fn eq(&self, other: &Tz) -> bool {
        self.name == other.name
    }
}

impl Eq for Tz {}

impl fmt::Debug for Tz {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

impl fmt::Display for Tz {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

/// The offset a zone has at one moment.
#[derive(Clone, Copy)]
pub struct ZoneOffset {
    zone: Tz,
    fixed: FixedOffset,
    abbreviation: &'static str,
}

impl chrono::Offset for ZoneOffset {
    fn fix(&self) -> FixedOffset {
        self.fixed
    }
}

impl fmt::Debug for ZoneOffset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.abbreviation)
    }
}

impl fmt::Display for ZoneOffset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.abbreviation)
    }
}

impl TimeZone for Tz {
    type Offset = ZoneOffset;

    fn from_offset(offset: &ZoneOffset) -> Tz {
        offset.zone
    }

    fn offset_from_local_date(&self, local: &NaiveDate) -> MappedLocalTime<ZoneOffset> {
        self.offset_from_local_datetime(&local.and_time(NaiveTime::MIN))
    }

    fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> MappedLocalTime<ZoneOffset> {
        use chrono::{Datelike, Timelike};
        let Some(civil) = i16::try_from(local.year()).ok().and_then(|year| {
            jiff::civil::DateTime::new(
                year,
                local.month() as i8,
                local.day() as i8,
                local.hour() as i8,
                local.minute() as i8,
                local.second() as i8,
                0,
            )
            .ok()
        }) else {
            return MappedLocalTime::None;
        };
        // The abbreviation belongs to a moment: the one this local time
        // names with that offset.
        let at = |offset: jiff::tz::Offset| {
            let unix = local.and_utc().timestamp() - i64::from(offset.seconds());
            let mut found = self.offset_from_utc_datetime(
                &chrono::DateTime::from_timestamp(unix, 0).map_or(*local, |t| t.naive_utc()),
            );
            found.fixed = FixedOffset::east_opt(offset.seconds()).unwrap_or_else(utc_offset);
            found
        };
        match self.rules.to_ambiguous_timestamp(civil).offset() {
            AmbiguousOffset::Unambiguous { offset } => MappedLocalTime::Single(at(offset)),
            AmbiguousOffset::Gap { .. } => MappedLocalTime::None,
            AmbiguousOffset::Fold { before, after } => {
                MappedLocalTime::Ambiguous(at(before), at(after))
            }
        }
    }

    fn offset_from_utc_date(&self, utc: &NaiveDate) -> ZoneOffset {
        self.offset_from_utc_datetime(&utc.and_time(NaiveTime::MIN))
    }

    fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> ZoneOffset {
        let seconds = utc.and_utc().timestamp();
        let at = jiff::Timestamp::from_second(seconds).unwrap_or(if seconds < 0 {
            jiff::Timestamp::MIN
        } else {
            jiff::Timestamp::MAX
        });
        let rules: &'static Rules = self.rules;
        let info = rules.to_offset_info(at);
        self.offset(info.offset().seconds(), intern(info.abbreviation()))
    }
}

/// Zone abbreviations (`JST`, `+0330`): a few hundred distinct ones.
fn intern(text: &str) -> &'static str {
    static SEEN: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();
    let mut seen = SEEN
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = seen.iter().find(|s| **s == text) {
        return found;
    }
    let kept: &'static str = Box::leak(text.to_owned().into_boxed_str());
    seen.push(kept);
    kept
}

#[cfg(test)]
mod tests {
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
}
