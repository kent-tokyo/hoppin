use super::*;

/// What `sum` moves out of its 128 bits and what it keeps are together what
/// was there and what was added.
#[kani::proof]
fn a_carried_sum_loses_nothing() {
    let (small, units): (i128, i128) = (kani::any(), kani::any());
    match carry(small, units) {
        (kept, None) => assert!(small.checked_add(units) == Some(kept)),
        (kept, Some(moved)) => {
            assert!(small.checked_add(units).is_none());
            assert!(kept == units && moved == small);
        }
    }
}
