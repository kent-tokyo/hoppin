use super::*;

fn any_day() -> (u16, u8, u8) {
    let (y, m, d): (u16, u8, u8) = (kani::any(), kani::any(), kani::any());
    kani::assume((1..=9999).contains(&y) && (1..=12).contains(&m));
    kani::assume(d >= 1 && d <= days_in_month(y, m));
    (y, m, d)
}

/// Date -> day number -> date gives the same date, for every day of the
/// years 1 to 9999.
#[kani::proof]
fn a_day_number_turns_back_into_its_date() {
    let (y, m, d) = any_day();
    assert!(date_of_days(days_from_civil(y, m, d)) == (y, m, d));
}

/// The next date on the calendar has the next day number: no day is skipped
/// or counted twice.
#[kani::proof]
fn day_numbers_follow_the_calendar() {
    let (y, m, d) = any_day();
    let next = if d < days_in_month(y, m) {
        (y, m, d + 1)
    } else if m < 12 {
        (y, m + 1, 1)
    } else {
        (y + 1, 1, 1)
    };
    assert!(days_from_civil(next.0, next.1, next.2) == days_from_civil(y, m, d) + 1);
}

/// Going back up to 1200 months gives a real month, exactly that many
/// months earlier.
#[kani::proof]
fn months_back_are_exact() {
    let (y, m): (u16, u8) = (kani::any(), kani::any());
    kani::assume(Period::month(y, m).is_some());
    let n: u32 = kani::any();
    kani::assume(n <= 1200);
    let Period::Month { year, month } = month_minus((y, m), n) else {
        unreachable!()
    };
    assert!((1..=12).contains(&month));
    let index = |y: u16, m: u8| u32::from(y) * 12 + u32::from(m);
    assert!(index(year, month) + n == index(y, m));
}

/// A month or year ends after it starts, and holds itself. (For days this
/// follows from the two proofs above.)
#[kani::proof]
fn a_period_ends_after_it_starts() {
    let (y, m): (u16, u8) = (kani::any(), kani::any());
    let period = if kani::any() {
        Period::month(y, m)
    } else {
        Period::year(y)
    };
    if let Some(p) = period {
        assert!(p.start_date() < p.end_exclusive_date());
        assert!(p.contains(p));
    }
}

/// Dates read from files and periods know the same calendar, leap years
/// included.
#[kani::proof]
fn dates_and_periods_know_the_same_days() {
    let (y, m, d): (u16, u8, u8) = (kani::any(), kani::any(), kani::any());
    kani::assume(valid_year(y));
    assert!(crate::date::Date::new(y, m, d).is_some() == Period::day(y, m, d).is_some());
}
