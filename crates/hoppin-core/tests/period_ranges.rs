use hoppin_core::period::{MonthSet, Period};

// Enumerating selections and dates independently checks the interval predicate
// emitted by both database planners, including gaps and inclusive boundaries.
#[test]
fn ranges_cover_exactly_the_selected_days() {
    let days: Vec<Period> = [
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
    let probes: Vec<_> = (2023..=2026)
        .flat_map(|year| {
            (1..=12).flat_map(move |month| {
                (1..=31).filter_map(move |day| Period::day(year, month, day))
            })
        })
        .collect();
    for mask in 0u32..(1 << days.len()) {
        let selected: Vec<_> = days
            .iter()
            .enumerate()
            .filter_map(|(i, d)| ((mask & (1 << i)) != 0).then_some(*d))
            .collect();
        let set = MonthSet::new(selected.iter().copied());
        let ranges = set.ranges();
        for day in &probes {
            let date = day.start_date();
            let covered = ranges.iter().any(|(first, last)| {
                first.start_date() <= date && date < last.end_exclusive_date()
            });
            assert_eq!(covered, selected.contains(day), "mask={mask} day={day}");
        }
        let mut reversed = selected.clone();
        reversed.reverse();
        reversed.extend(selected.iter().copied());
        assert_eq!(set, MonthSet::new(reversed));
    }
}

#[test]
fn year_expansion_and_month_gaps_match_calendar() {
    let months: Vec<_> = (2023..=2025)
        .flat_map(|year| (1..=12).map(move |month| Period::month(year, month).unwrap()))
        .collect();
    for year in 2023..=2025 {
        let expanded = MonthSet::new([Period::year(year).unwrap()]);
        let individual = MonthSet::new((1..=12).map(|month| Period::month(year, month).unwrap()));
        assert_eq!(expanded, individual);
    }
    for seed in 0u64..10_000 {
        let selected: Vec<_> = months
            .iter()
            .enumerate()
            .filter_map(|(i, period)| {
                let bit = seed.wrapping_mul(6364136223846793005).rotate_left(i as u32);
                (bit & 1 != 0).then_some(*period)
            })
            .collect();
        let set = MonthSet::new(selected.iter().copied());
        let ranges = set.ranges();
        for month in &months {
            let date = month.start_date();
            let covered = ranges.iter().any(|(first, last)| {
                first.start_date() <= date && date < last.end_exclusive_date()
            });
            assert_eq!(
                covered,
                selected.contains(month),
                "seed={seed} month={month}"
            );
        }
    }
}
