use super::*;

#[test]
fn a_long_separator_is_not_split_inside_quotes() {
    let read = |input: &str| {
        let mut out = String::new();
        Lines::new(input.as_bytes(), Some("||".into()), None, None, b',', b'"')
            .read_to_string(&mut out)
            .unwrap();
        out.replace('\u{1f}', "^")
    };
    assert_eq!(read("a||\"b||c\"||d\n"), "a^\"b||c\"^d\n");
    // Doubled quotes, a value over two lines, and a quote inside a value.
    assert_eq!(read("\"x\"\"||\"||y\n"), "\"x\"\"||\"^y\n");
    assert_eq!(read("\"a\n||\"||b\n"), "\"a\n||\"^b\n");
    assert_eq!(read("5\" pipe||1\n"), "5\" pipe^1\n");
}
