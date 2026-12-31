use super::*;

/// The change between any two totals is computed without overflow, keeps its
/// direction and stays within the limits.
#[kani::proof]
fn a_change_never_overflows() {
    let check = ChangeCheck {
        period: Period::Year(2026),
        measure: Measure::Rows,
        old_sql: String::new(),
        new_sql: String::new(),
        change_sql: None,
    };
    let (old, new): (i64, i64) = (kani::any(), kani::any());
    match Comparison::new(&check, old, new, None).change_bp {
        None => assert!(old == 0),
        Some(bp) => {
            assert!((-CLAMP_BP..=CLAMP_BP).contains(&bp));
            assert!(if new >= old { bp >= 0 } else { bp <= 0 });
        }
    }
}
