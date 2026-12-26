use super::*;

/// The borrowed fast path gives what `parse_number` gives.
#[test]
fn cow_matches_parse_number() {
    let pieces = [
        "", "-", "+", "0", "1", "7", "00", ".", ",", " ", "(", ")", "¥", "%", "e", "12",
    ];
    let mut all = vec![String::new()];
    for _ in 0..4 {
        let next: Vec<String> = all
            .iter()
            .flat_map(|a| pieces.iter().map(move |p| format!("{a}{p}")))
            .collect();
        all.extend(next);
        all.sort_unstable();
        all.dedup();
    }
    for s in &all {
        assert_eq!(
            parse_number_cow(s).map(Cow::into_owned),
            parse_number(s),
            "{s:?}"
        );
    }
}
