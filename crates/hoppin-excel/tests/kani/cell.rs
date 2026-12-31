use super::*;

/// Any serial number is a real date and time or refused.
#[kani::proof]
fn any_serial_is_a_real_time_or_none() {
    let serial: f64 = kani::any();
    if let Some(t) = serial_to_timestamp(serial, kani::any()) {
        assert!((1899..=9999).contains(&t.date.year));
        assert!(t.hour < 24 && t.minute < 60 && t.second < 60 && t.nanos < 1_000_000_000);
    }
}
