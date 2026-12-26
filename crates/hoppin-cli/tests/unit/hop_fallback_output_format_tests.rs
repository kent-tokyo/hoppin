use super::*;

#[test]
fn fallback_rejects_formats_that_cannot_be_safely_counted() {
    let source = r#"
[[steps]]
name = "source"
type = "data-grid"
columns = ["code"]
rows = [["1"]]
[[steps]]
name = "out"
type = "csv-output"
file = "s3://bucket/output.csv"
"#;
    assert!(csv_target(&definition::parse(source).unwrap()).is_ok());
    for option in [
        "header = false",
        "footer = true",
        "ending-line = 'END'",
        "line-ending = 'none'",
        "enclosure = ''",
        "enclosure = '${QUOTE}'",
    ] {
        let input = format!("{source}\n{option}\n");
        assert!(
            csv_target(&definition::parse(&input).unwrap()).is_err(),
            "{option}"
        );
    }
}
