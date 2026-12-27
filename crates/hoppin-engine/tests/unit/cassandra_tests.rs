use super::*;

#[test]
fn url_parts() {
    let s = server("cassandra://me:p%40ss@a,b:9043/ks").unwrap();
    assert_eq!(s.nodes, ["a:9042", "b:9043"]);
    assert_eq!(s.password.as_deref(), Some("p@ss"));
    assert_eq!(s.keyspace.as_deref(), Some("ks"));
    let e = server("cassandra://me:secret@/ks").unwrap_err();
    assert!(!e.contains("secret"), "{e}");
}

#[test]
fn decimals_keep_every_digit() {
    for text in [
        "0",
        "-0.05",
        "123456789012345678901234567890.123456789",
        "-7",
    ] {
        let (bytes, places) = exact(text).unwrap();
        assert_eq!(decimal_text(&bytes, places).unwrap(), text);
    }
    assert_eq!(decimal_text(&[5], -3).unwrap(), "5000");
}
