use super::*;

/// Every date written as `YYYY-MM-DD` reads back as itself.
#[kani::proof]
#[kani::unwind(10)]
fn an_iso_date_reads_back() {
    let date = Date::new(kani::any(), kani::any(), kani::any());
    kani::assume(date.is_some_and(|d| d.year <= 9999));
    let bytes = date.unwrap().iso_bytes().unwrap();
    assert!(parse_iso(&bytes) == Some(date));
}

/// Any ten bytes are a day of the calendar or refused, never a panic.
#[kani::proof]
#[kani::unwind(12)]
fn iso_digits_give_a_real_date_or_none() {
    let bytes: [u8; 10] = kani::any();
    if let Some(Some(d)) = parse_iso(&bytes) {
        assert!((1..=12).contains(&d.month));
        assert!(d.day >= 1 && d.day <= days_in_month(d.year, d.month));
        // What was read is what was written.
        assert!(d.iso_bytes() == Some(bytes));
    }
}

/// Up to four characters are a number of at most 9999 or refused.
#[kani::proof]
#[kani::unwind(6)]
fn num_reads_up_to_four_digits() {
    let bytes: [u8; 4] = kani::any();
    kani::assume(bytes.is_ascii());
    let len: usize = kani::any();
    kani::assume(len <= 4);
    let text = std::str::from_utf8(&bytes[..len]).unwrap();
    if let Some(n) = num(text, 1, 4) {
        assert!(n <= 9999);
    }
}
