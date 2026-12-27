use hoppin_csv::{CsvOptions, CsvReader, HeaderMode};
#[test]
fn reports_actual_physical_header_line_in_both_reader_paths() {
    for (data, line) in [
        ("id,name\n1,a\n", 1),
        ("sep=;\nid;name\n1;a\n", 2),
        ("\"multi\nline\",name\n1,a\n", 1),
    ] {
        let o = CsvOptions {
            header: HeaderMode::Yes,
            ..Default::default()
        };
        assert_eq!(
            CsvReader::from_reader(data.as_bytes(), o.clone())
                .unwrap()
                .header_line(),
            Some(line)
        );
        assert_eq!(
            CsvReader::from_reader_threaded(data.as_bytes(), o)
                .unwrap()
                .header_line(),
            Some(line)
        );
    }
    let r = CsvReader::from_reader(
        "1,a\n2,b\n".as_bytes(),
        CsvOptions {
            header: HeaderMode::No,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(r.header_line(), None);
}
