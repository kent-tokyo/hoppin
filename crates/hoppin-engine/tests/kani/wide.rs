use super::*;

fn any_strategy() -> RoundingStrategy {
    match kani::any::<u8>() % 7 {
        0 => RoundingStrategy::ToZero,
        1 => RoundingStrategy::AwayFromZero,
        2 => RoundingStrategy::ToNegativeInfinity,
        3 => RoundingStrategy::ToPositiveInfinity,
        4 => RoundingStrategy::MidpointAwayFromZero,
        5 => RoundingStrategy::MidpointTowardZero,
        _ => RoundingStrategy::MidpointNearestEven,
    }
}

fn any_wide() -> Wide {
    let w = Wide::new(kani::any(), kani::any());
    kani::assume(w.is_some());
    w.unwrap()
}

/// The three rules for the nearest number: what is kept is never more than
/// half a unit from the number, and a half goes where its rule says.
#[kani::proof]
fn a_midpoint_rule_takes_the_nearer_number() {
    let (rest, unit): (u128, u128) = (kani::any(), kani::any());
    kani::assume(rest > 0 && rest < unit);
    let strategy = any_strategy();
    kani::assume(matches!(
        strategy,
        RoundingStrategy::MidpointAwayFromZero
            | RoundingStrategy::MidpointTowardZero
            | RoundingStrategy::MidpointNearestEven
    ));
    let (odd, negative): (bool, bool) = (kani::any(), kani::any());
    let away = rounds_away(strategy, rest.cmp(&(unit - rest)), odd, negative);
    let off = if away { unit - rest } else { rest };
    assert!(off <= unit - off);
    if rest == unit - rest {
        assert!(match strategy {
            RoundingStrategy::MidpointAwayFromZero => away,
            RoundingStrategy::MidpointTowardZero => !away,
            _ => away == odd,
        });
    }
}

/// Up and down are toward the two infinities, whatever the sign.
#[kani::proof]
fn floor_and_ceiling_follow_the_sign() {
    let negative: bool = kani::any();
    let half = [Ordering::Less, Ordering::Equal, Ordering::Greater][kani::any::<usize>() % 3];
    let odd = kani::any();
    let down = rounds_away(RoundingStrategy::ToNegativeInfinity, half, odd, negative);
    let up = rounds_away(RoundingStrategy::ToPositiveInfinity, half, odd, negative);
    assert!(down == negative && up == !negative);
}

/// Cutting any number of digits off any number of up to 38 neither overflows
/// nor grows the number.
#[kani::proof]
fn cutting_digits_never_overflows() {
    let m: u128 = kani::any();
    let drop: u32 = kani::any();
    kani::assume(m < 10u128.pow(DIGITS) && drop >= 1 && drop <= 2 * DIGITS + 1);
    let q = cut(m, drop, any_strategy(), kani::any());
    assert!(q <= m / 10 + 1);
}

/// Rounding any value to any number of places gives a number of at most 38
/// digits, or says it is too long; it never panics.
#[kani::proof]
fn rounding_any_value_to_any_places_is_safe() {
    let w = any_wide();
    if let Ok(r) = w.round(kani::any(), any_strategy()) {
        assert!(r.mantissa.unsigned_abs() < 10u128.pow(DIGITS) && r.scale <= DIGITS);
    }
}

/// The sum without big integers is the sum at the larger scale, when the two
/// scales are the same.
#[kani::proof]
fn a_narrow_sum_is_exact() {
    let (a, b) = (any_wide(), any_wide());
    kani::assume(a.scale == b.scale);
    match a.add_narrow(b) {
        Some(sum) => {
            assert!(sum.scale == a.scale);
            assert!(sum.mantissa == a.mantissa + b.mantissa);
        }
        // Then more than 38 digits, which the big integers take.
        None => assert!(
            a.mantissa
                .checked_add(b.mantissa)
                .is_none_or(|n| n.unsigned_abs() >= 10u128.pow(DIGITS))
        ),
    }
}
