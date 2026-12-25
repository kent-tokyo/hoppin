//! Cell values and Excel serial date conversion.

use std::fmt;

use hoppin_core::date::{Date, Timestamp};

/// One cell value. Maps 1:1 to the engine's value type.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Date(Date),
    Timestamp(Timestamp),
    /// An Excel error value (`#N/A`, `#DIV/0!`, ...).
    Error(String),
}

impl Cell {
    pub fn is_null(&self) -> bool {
        match self {
            Cell::Null => true,
            Cell::Text(s) => s.trim().is_empty(),
            _ => false,
        }
    }

    /// Text form: what a CSV export of the cell would hold. Dates are ISO
    /// 8601, whole numbers have no `.0`, other numbers have at most 15
    /// significant digits (as Excel shows them), errors and NULL are empty.
    pub fn to_text(&self) -> String {
        match self {
            Cell::Null | Cell::Error(_) => String::new(),
            Cell::Bool(b) => b.to_string(),
            Cell::Int(i) => i.to_string(),
            Cell::Float(f) => format_float(*f),
            Cell::Text(s) => s.clone(),
            Cell::Date(d) => d.to_string(),
            Cell::Timestamp(t) => t.to_string(),
        }
    }
}

impl fmt::Display for Cell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_text())
    }
}

/// Formats a number the way Excel displays it in General format, without
/// binary noise: `0.1 + 0.2` gives `0.3`, `1000.0` gives `1000`.
pub fn format_float(f: f64) -> String {
    if !f.is_finite() {
        return f.to_string();
    }
    if f.fract() == 0.0 && f.abs() < 1e15 {
        return format!("{}", f as i64);
    }
    let rounded: f64 = format!("{f:.14e}").parse().unwrap_or(f);
    let s = rounded.to_string();
    if s.contains('e') {
        format!("{rounded}")
    } else {
        s
    }
}

/// Converts an Excel serial date number.
///
/// In the 1900 date system serial 1 is 1900-01-01 and serial 60 is the
/// non-existent 1900-02-29 (kept by Excel for Lotus 1-2-3 compatibility);
/// it is read as 1900-03-01. In the 1904 system serial 0 is 1904-01-01.
/// Returns `None` for negative or out-of-range values.
pub fn serial_to_timestamp(serial: f64, date1904: bool) -> Option<Timestamp> {
    if !serial.is_finite() || !(0.0..2_958_466.0).contains(&serial) {
        return None;
    }
    // Round to the millisecond first so 0.999999 of a day becomes the next day.
    // The last millisecond of 9999-12-31 is the latest there is.
    let total_ms = ((serial * 86_400_000.0).round() as i64).min(2_958_466 * 86_400_000 - 1);
    let days = total_ms.div_euclid(86_400_000);
    let ms = total_ms.rem_euclid(86_400_000);
    // Days since 1970-01-01.
    let epoch_days = if date1904 {
        days - 24_107 // 1904-01-01
    } else if days <= 60 {
        // 1899-12-31 + days; serial 60 (1900-02-29) becomes 1900-03-01.
        (days - 25_568).min(-25_508)
    } else {
        days - 25_569
    };
    make(days_to_date(epoch_days)?, ms)
}

fn make(date: Date, ms: i64) -> Option<Timestamp> {
    Some(Timestamp {
        date,
        hour: (ms / 3_600_000) as u8,
        minute: (ms / 60_000 % 60) as u8,
        second: (ms / 1000 % 60) as u8,
        nanos: (ms % 1000) as u32 * 1_000_000,
    })
}

/// Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
fn days_to_date(z: i64) -> Option<Date> {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    Date::new(u16::try_from(y).ok()?, m as u8, d as u8)
}

/// Whether a timestamp is midnight (no time part).
pub fn is_midnight(t: &Timestamp) -> bool {
    t.hour == 0 && t.minute == 0 && t.second == 0 && t.nanos == 0
}

/// `HH:MM:SS` (with a fraction when present), for time-only cells.
pub fn time_text(t: &Timestamp) -> String {
    let mut s = format!("{:02}:{:02}:{:02}", t.hour, t.minute, t.second);
    if t.nanos > 0 {
        let frac = format!("{:09}", t.nanos);
        s.push('.');
        s.push_str(frac.trim_end_matches('0'));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(serial: f64, d1904: bool) -> String {
        serial_to_timestamp(serial, d1904).unwrap().to_string()
    }

    #[test]
    fn serials_1900() {
        assert_eq!(ts(1.0, false), "1900-01-01 00:00:00");
        assert_eq!(ts(59.0, false), "1900-02-28 00:00:00");
        // Serial 60 is Excel's fictitious 1900-02-29.
        assert_eq!(ts(61.0, false), "1900-03-01 00:00:00");
        assert_eq!(ts(43_586.0, false), "2019-05-01 00:00:00");
        assert_eq!(ts(46_327.0, false), "2026-11-01 00:00:00");
        assert_eq!(ts(46_327.375, false), "2026-11-01 09:00:00");
        assert_eq!(ts(46_327.999_999_999, false), "2026-11-02 00:00:00");
        assert!(serial_to_timestamp(-1.0, false).is_none());
    }

    #[test]
    fn serials_1904() {
        assert_eq!(ts(0.0, true), "1904-01-01 00:00:00");
        // Same date, 1,462 days apart in the two systems.
        assert_eq!(ts(43_586.0 - 1462.0, true), "2019-05-01 00:00:00");
    }

    #[test]
    fn floats() {
        assert_eq!(format_float(1000.0), "1000");
        assert_eq!(format_float(1000.5), "1000.5");
        assert_eq!(format_float(0.1 + 0.2), "0.3");
        assert_eq!(format_float(-2.25), "-2.25");
        assert_eq!(Cell::Float(3.0).to_text(), "3");
    }
}
