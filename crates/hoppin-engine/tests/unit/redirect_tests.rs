use super::*;

#[test]
fn origins() {
    assert!(same_origin("https://a.test/x", "https://A.test:443/y"));
    assert!(same_origin("http://a.test/x", "https://a.test/y"));
    assert!(!same_origin("https://a.test/x", "http://a.test/y"));
    assert!(!same_origin("https://a.test/x", "https://b.test/x"));
    assert!(!same_origin("https://a.test/x", "https://a.test:8443/x"));
    assert!(!same_origin("https://a.test/x", "https://a.test.evil/x"));
    assert!(!same_origin("https://a.test/x", "nonsense"));
}
