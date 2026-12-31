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

/// Both date systems end on 9999-12-31, at different serials.
#[test]
fn no_date_past_the_year_9999() {
    assert_eq!(ts(2_957_003.0, true), "9999-12-31 00:00:00");
    assert_eq!(serial_to_timestamp(2_957_004.0, true), None);
    assert_eq!(serial_to_timestamp(2_958_465.0, true), None);
    assert_eq!(ts(2_958_465.0, false), "9999-12-31 00:00:00");
    assert_eq!(serial_to_timestamp(2_958_466.0, false), None);
}
