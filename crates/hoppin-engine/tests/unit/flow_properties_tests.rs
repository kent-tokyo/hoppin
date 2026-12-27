#[test]
fn java_properties() {
    let p = super::parse_properties(
        "# comment\n! also\na=1\nb : two words\nc   3\nlong = x\\\n    y\nk\\=e=v\\u00e9\na=last\nempty\n",
    );
    let p: Vec<(&str, &str)> = p.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    assert_eq!(
        p,
        [
            ("a", "last"),
            ("b", "two words"),
            ("c", "3"),
            ("long", "xy"),
            ("k=e", "v\u{e9}"),
            ("empty", ""),
        ]
    );
}
