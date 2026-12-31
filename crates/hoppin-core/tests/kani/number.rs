use super::*;

/// Adding any number to any total, at every scale a total can have, is done
/// or refused: no overflow and no panic, and a refusal changes nothing.
#[kani::proof]
#[kani::unwind(7)]
fn adding_to_a_total_never_overflows() {
    let mut total = DecimalTotal {
        units: kani::any(),
        scale: kani::any(),
        count: kani::any(),
    };
    let (n, scale): (i128, u32) = (kani::any(), kani::any());
    kani::assume(total.scale <= MAX_SCALE && scale <= MAX_SCALE);
    kani::assume(total.count < u64::MAX);
    let before = total.clone();
    match total.add_units(n, scale) {
        Some(()) => assert!(total.count == before.count + 1),
        None => assert!(total == before),
    }
}

/// With equal scales the total is the exact sum.
#[kani::proof]
#[kani::unwind(7)]
fn a_total_is_the_exact_sum() {
    let (units, n): (i128, i128) = (kani::any(), kani::any());
    let mut total = DecimalTotal {
        units,
        scale: 2,
        count: 0,
    };
    let done = total.add_units(n, 2).is_some();
    assert!(done == units.checked_add(n).is_some());
    assert!(!done || total.units == units + n);
}
