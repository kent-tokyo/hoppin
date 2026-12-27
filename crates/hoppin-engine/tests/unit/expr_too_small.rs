use super::*;

#[test]
fn a_quotient_that_would_become_0_is_an_error() {
    let tiny = Decimal::new(1, 28);
    assert!(
        divide(tiny, Decimal::from(10))
            .unwrap_err()
            .contains("too small")
    );
    assert_eq!(divide(Decimal::ZERO, Decimal::from(10)), Ok(Decimal::ZERO));
    assert_eq!(divide(tiny, Decimal::ONE), Ok(tiny));
    // avg() of 1e-28 and 0 divides the sum by 2.
    assert!(divide(tiny, Decimal::from(2)).is_err_and(|e| e.contains("too small")));
}
