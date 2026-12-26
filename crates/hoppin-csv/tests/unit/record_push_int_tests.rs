use super::push_int;

#[test]
fn matches_display() {
    for v in [0, 1, -1, 9, 10, -10, 12345, i64::MAX, i64::MIN] {
        let mut s = String::new();
        push_int(&mut s, v);
        assert_eq!(s, v.to_string());
    }
}
