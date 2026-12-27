use super::*;

fn fixture(name: &str) -> String {
    format!("{}/../../fixtures/excel/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn run(input: &str, extra: &[&str]) -> (u8, Vec<u8>) {
    let dir = std::env::temp_dir().join(format!("hoppin-xc-{}-{input}", std::process::id()));
    let out = dir.with_extension("csv");
    let mut args = vec![fixture(input), out.display().to_string()];
    args.extend(extra.iter().map(|s| s.to_string()));
    let code = run_convert(&args).unwrap();
    let bytes = std::fs::read(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    (code, bytes)
}

#[test]
fn report_to_utf8() {
    let (code, bytes) = run("report_layout.xlsx", &[]);
    assert_eq!(code, 0);
    let text = String::from_utf8(bytes).unwrap();
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some("伝票番号,日付,得意先名,数量,金額（税込）")
    );
    assert_eq!(
        lines.next(),
        Some("0001,2026-11-01,株式会社サンプル,3,1650")
    );
    assert_eq!(lines.next(), Some("0002,2026-11-02,髙橋商店,1,550.5"));
}

#[test]
fn to_cp932_rejects_what_it_cannot_hold() {
    // ① and 髙 are in CP932, so nothing is rejected.
    let (code, bytes) = run("ja_basic.xlsx", &["--to", "cp932"]);
    assert_eq!(code, 0);
    let text = hoppin_encoding::decode_strict(&bytes, TextEncoding::ShiftJis).unwrap();
    assert!(text.contains("髙橋の﨑ラーメン①"), "{text}");
    assert!(text.contains("2019-05-01"), "{text}");
}

#[test]
fn options() {
    let a = parse_args(&[
        "a.xlsx".into(),
        "b.csv".into(),
        "--sheet".into(),
        "2".into(),
        "--out-delimiter".into(),
        "tab".into(),
    ])
    .unwrap();
    assert_eq!(a.delimiter, b'\t');
    assert!(a.options.sheet.is_some());
    assert!(parse_args(&["a.xlsx".into()]).is_err());
    assert!(parse_args(&["a.xlsx".into(), "a.xlsx".into()]).is_err());
}

#[test]
fn several_sheets_with_a_sheet_column() {
    let (code, out) = run(
        "monthly_sheets.xlsx",
        &["--sheet", "2026-10,2026-11", "--sheet-column", "月"],
    );
    assert_eq!(code, 0);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "月,日付,商品,金額\n2026-10,2026-10-01,りんご,120\n2026-10,2026-10-31,みかん,80\n2026-11,2026-11-02,ぶどう,300.5\n"
    );
    assert!(
        parse_args(&[
            "a.xlsx".into(),
            "b.csv".into(),
            "--sheet-column".into(),
            "x".into()
        ])
        .is_err()
    );
}

#[test]
fn merged_layout_with_options() {
    let (code, out) = run(
        "merged_layout.xlsx",
        &["--header-rows", "2", "--merged", "fill", "--skip-hidden"],
    );
    assert_eq!(code, 0);
    let out = String::from_utf8(out).unwrap();
    assert!(
        out.starts_with("地域,支店,売上_数量,売上_金額,予算\n関東,東京,10,1000,1200\n"),
        "{out}"
    );
}

#[test]
fn writes_xlsx() {
    let dir = std::env::temp_dir().join(format!("hoppin-xc-{}-xlsx", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("out.xlsx").display().to_string();
    let code = run_convert(&[fixture("report_layout.xlsx"), out.clone()]).unwrap();
    assert_eq!(code, 0);
    let r = hoppin_excel::ExcelReader::open(&out, ExcelOptions::default()).unwrap();
    assert_eq!(r.headers()[0], "伝票番号");
    assert!(
        parse_args(&[
            fixture("report_layout.xlsx"),
            out,
            "--to".into(),
            "cp932".into()
        ])
        .is_err()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn never_overwrites_the_input() {
    let dir = std::env::temp_dir().join(format!("hoppin-xc-{}-guard", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("book.xlsx");
    std::fs::copy(fixture("ja_basic.xlsx"), &input).unwrap();
    let before = std::fs::read(&input).unwrap();
    let s = |p: &Path| p.display().to_string();
    let alias = dir.join(".").join("book.xlsx");
    for args in [
        vec![s(&input), s(&alias)],
        vec![
            "--reject".into(),
            s(&alias),
            s(&input),
            s(&dir.join("o.csv")),
        ],
        vec![
            "--reject".into(),
            s(&dir.join("o.csv")),
            s(&input),
            s(&dir.join("o.csv")),
        ],
    ] {
        assert!(run_convert(&args).is_err(), "{args:?}");
    }
    assert_eq!(std::fs::read(&input).unwrap(), before);
    assert!(!dir.join("o.csv").exists());
}
