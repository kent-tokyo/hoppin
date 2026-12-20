use hoppin_core::period::{MonthSet, Period, days_from_civil};

fn ordinal(date: (u16, u8, u8)) -> i64 {
    days_from_civil(date.0, date.1, date.2) + 100_000
}

fn main() {
    let days: Vec<_> = [
        (2023, 12, 30),
        (2023, 12, 31),
        (2024, 1, 1),
        (2024, 2, 28),
        (2024, 2, 29),
        (2024, 3, 1),
        (2024, 3, 2),
        (2025, 2, 28),
        (2025, 3, 1),
        (2025, 3, 2),
        (2025, 12, 31),
        (2026, 1, 1),
        (2026, 1, 2),
        (2026, 1, 3),
    ]
    .into_iter()
    .map(|(y, m, d)| Period::day(y, m, d).unwrap())
    .collect();
    for mask in 0u32..(1 << days.len()) {
        let set = MonthSet::new(
            days.iter()
                .enumerate()
                .filter_map(|(i, day)| ((mask & (1 << i)) != 0).then_some(*day)),
        );
        print!("{mask}");
        for (first, last) in set.ranges() {
            print!(
                " {},{}",
                ordinal(first.start_date()),
                ordinal(last.end_exclusive_date())
            );
        }
        println!();
    }
}
