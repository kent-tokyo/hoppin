#[test]
fn mentions_version_and_encodings() {
    let r = super::report();
    assert!(r.contains(hoppin_core::VERSION));
    assert!(r.contains("cp932"));
    assert!(r.contains("gb18030"));
    assert!(r.contains("xlsx"));
    assert!(r.contains("sqlite"));
}
