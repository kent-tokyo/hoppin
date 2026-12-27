use super::*;

#[test]
fn a_short_shape_is_refused() {
    let mut point = 1_i32.to_le_bytes().to_vec();
    point.extend(1.5_f64.to_le_bytes());
    assert!(wkt(&point).is_err());
    point.extend((-2.0_f64).to_le_bytes());
    assert_eq!(wkt(&point).unwrap().unwrap(), "POINT (1.5 -2)");
}
