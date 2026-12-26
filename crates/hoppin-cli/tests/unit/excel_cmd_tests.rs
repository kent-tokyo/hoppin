use super::*;

fn args(s: &str) -> Vec<String> {
    s.split_whitespace().map(String::from).collect()
}

#[test]
fn dispatch() {
    assert!(wants(&args("売上_202611.xlsx")));
    assert!(wants(&args("data/*.XLS --json")));
    assert!(wants(&args("--sheet 2 export.html")));
    assert!(!wants(&args("a.csv")));
    assert!(!wants(&args("a.csv b.xlsx")));
    assert!(!wants(&args("--encoding cp932 a.tsv")));
    assert!(!wants(&args("--help")));
}

#[test]
fn options() {
    let a = parse_args(&args(
        "--sheet 11月 --header-row 4 --xls-codepage 932 a.xls",
    ))
    .unwrap();
    assert_eq!(a.files, ["a.xls"]);
    assert_eq!(a.options.xls_codepage, Some(932));
    assert!(parse_args(&args("--delimiter tab a.xlsx")).is_err());
    assert_eq!(a.options.max_memory, Some(DEFAULT_MAX_MEMORY));

    let a = parse_args(&args(
        "--header-rows 2 --data-start 6 --merged fill --skip-hidden --max-memory 512M a.xlsx",
    ))
    .unwrap();
    assert_eq!(a.options.header_rows, 2);
    assert_eq!(a.options.data_start, Some(6));
    assert_eq!(a.options.merged, hoppin_excel::MergedCells::Fill);
    assert!(a.options.skip_hidden);
    assert_eq!(a.options.max_memory, Some(512 << 20));
    let a = parse_args(&args("--range b3:f a.xlsx")).unwrap();
    assert_eq!(
        a.options.range.map(|r| r.to_string()).as_deref(),
        Some("B3:F")
    );
    for bad in [
        "--header-rows 0",
        "--data-start 0",
        "--merged all",
        "--max-memory 2X",
        "--range F3:B9",
    ] {
        assert!(
            parse_args(&args(&format!("{bad} a.xlsx"))).is_err(),
            "{bad}"
        );
    }
    assert_eq!(parse_size("none"), Ok(None));
    assert_eq!(parse_size("4g"), Ok(Some(4 << 30)));
    assert_eq!(parse_size("1000"), Ok(Some(1000)));
    assert!(wants_convert(&args("--skip-hidden a.bin out.csv")));
}

#[test]
fn password_from_environment() {
    let env = |v: &str| (v == "PW").then(|| "hoppin".to_string());
    assert_eq!(password_from("PW", env), Ok(Password("hoppin".into())));
    let err = password_from("NOPE", env).unwrap_err();
    assert!(err.contains("NOPE"), "{err}");
    assert!(wants(&args("--password-env PW book.bin")));
}

#[test]
fn inspects_a_fixture() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/excel/report_layout.xlsx"
    );
    assert_eq!(run_inspect(&[path.to_string()]), Ok(0));
}
