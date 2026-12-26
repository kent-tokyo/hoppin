use super::*;

#[test]
fn delimiters() {
    assert_eq!(delimiter("a,b,c\n1,2,3\n", b'"'), b',');
    assert_eq!(delimiter("a\tb\tc\n1\t2,5\t3\n", b'"'), b'\t');
    assert_eq!(delimiter("a;b;c\n1,5;2;3\n", b'"'), b';');
    assert_eq!(delimiter("a|b\n1|2\n", b'"'), b'|');
    // Commas inside quotes do not count.
    assert_eq!(delimiter("\"x,y\"\t\"z\"\n\"1,2\"\t3\n", b'"'), b'\t');
    assert_eq!(delimiter("single column\nvalue\n", b'"'), b',');
}

#[test]
fn disabled_quoting_applies_to_sample_detection() {
    assert_eq!(
        parse("\"a,b\",c\n", b',', 0, 10),
        vec![vec!["\"a", "b\"", "c"]]
    );
    assert_eq!(parse("'a,b',c\n", b',', b'\'', 10), vec![vec!["a,b", "c"]]);
}

#[test]
fn header_detection() {
    let o = CsvOptions::default();
    let rows = |t: &str| parse(t, b',', b'"', 10);
    assert!(has_header(&rows("日付,金額\n2026-11-01,100\n"), &o));
    assert!(!has_header(&rows("2026-11-01,100\n2026-11-02,200\n"), &o));
    assert!(!has_header(&rows("東京,100\n大阪,200\n"), &o));
    assert!(has_header(&rows("店舗,地域\n東京,関東\n"), &o));
}
