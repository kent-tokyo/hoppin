use super::*;

/// Whatever the machine's zone, a written offset reads back as the same
/// local time.
#[test]
fn offset_round_trips() {
    let pattern = date_pattern("yyyy-MM-dd'T'HH:mm:ssXXX").unwrap();
    let read = parse_with(&pattern, "2022-03-15T10:00:00+09:00").unwrap();
    let written = format_with(&pattern, read);
    assert_eq!(parse_with(&pattern, &written), Some(read));
    // The same moment, written in two offsets.
    assert_eq!(parse_with(&pattern, "2022-03-15T01:00:00Z"), Some(read));
    assert_eq!(parse_with(&pattern, "2022-03-15T10:00:00+0900"), None);
    assert_eq!(parse_with(&pattern, "2022-03-15T10:00:00"), None);
}
