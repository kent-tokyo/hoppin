use super::*;

fn args(s: &[&str]) -> Vec<String> {
    s.iter().map(|a| a.to_string()).collect()
}

#[test]
fn parses_options() {
    let c = parse_args(
        &args(&[
            "--encoding",
            "sjis",
            "--lang",
            "ja",
            "--delimiter",
            "tab",
            "--null",
            "-",
            "a.csv",
        ]),
        false,
    )
    .unwrap();
    assert_eq!(c.options.encoding, Some(TextEncoding::ShiftJis));
    assert_eq!(c.options.lang, Some(LangHint::Ja));
    assert_eq!(c.options.delimiter, Some(b'\t'));
    assert_eq!(c.options.null_values, vec!["-".to_string()]);
    assert_eq!(c.files, vec!["a.csv".to_string()]);
    let c = parse_args(
        &args(&["--type", "金額=decimal,コード=string", "--empty-is-text"]),
        false,
    )
    .unwrap();
    assert_eq!(
        c.types,
        vec![
            ("金額".to_string(), ColumnType::Decimal),
            ("コード".to_string(), ColumnType::String)
        ]
    );
    assert!(!c.options.null_values.contains(&String::new()));
    assert!(parse_args(&args(&["--type", "金額"]), false).is_err());
    assert!(parse_args(&args(&["--type", "金額=money"]), false).is_err());
}

#[test]
fn patterns() {
    let dir = std::env::temp_dir().join(format!("hoppin-glob-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["売上_202610.csv", "売上_202611.csv", "memo.txt"] {
        std::fs::write(dir.join(f), "a\n").unwrap();
    }
    let pat = dir.join("売上_*.csv").to_string_lossy().into_owned();
    let files = expand_patterns(&[pat], false).unwrap();
    assert_eq!(files.len(), 2);
    assert!(files[0].ends_with("売上_202610.csv"));
    let none = dir.join("*.xlsx").to_string_lossy().into_owned();
    let err = expand_patterns(std::slice::from_ref(&none), false).unwrap_err();
    assert!(err.contains("matched no file"), "{err}");
    assert!(expand_patterns(&[none], true).unwrap().is_empty());
    assert_eq!(
        expand_patterns(&args(&["plain.csv"]), false).unwrap(),
        ["plain.csv"]
    );
    let bracketed = dir.join("memo[1].csv");
    std::fs::write(&bracketed, "a\n").unwrap();
    let bracketed = bracketed.to_string_lossy().into_owned();
    assert_eq!(
        expand_patterns(std::slice::from_ref(&bracketed), false).unwrap(),
        [bracketed]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn rejects_bad_options() {
    assert!(parse_args(&args(&["--encoding", "koi8-r"]), false).is_err());
    assert!(parse_args(&args(&["--to", "utf-8"]), false).is_err());
    assert!(parse_args(&args(&["--header", "maybe"]), false).is_err());
    assert!(parse_args(&args(&["--delimiter", "ab"]), false).is_err());
}

fn sandbox(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-convert-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

const SALES: &str = "年月,店舗,金額\n202611,東京,1000\n202611,大阪,2000\n";

fn convert_in(d: &Path, extra: &[&str]) -> Result<u8, String> {
    let mut a: Vec<String> = extra.iter().map(|s| s.to_string()).collect();
    a.iter_mut()
        .for_each(|s| *s = s.replace("{d}", &d.display().to_string()));
    run_convert(&a)
}

#[test]
fn reject_file_cannot_be_the_input() {
    let d = sandbox("reject-input");
    let input = d.join("sales_202611.csv");
    std::fs::write(&input, SALES).unwrap();
    for reject in [
        "{d}/sales_202611.csv",
        "{d}/./sales_202611.csv",
        "{d}/SALES_202611.CSV",
    ] {
        let err = convert_in(
            &d,
            &["--reject", reject, "{d}/sales_202611.csv", "{d}/out.csv"],
        )
        .unwrap_err();
        assert!(err.contains("is the input file"), "{err}");
        assert_eq!(std::fs::read_to_string(&input).unwrap(), SALES);
    }
    assert!(!d.join("out.csv").exists());
}

#[test]
fn output_cannot_be_the_input_or_the_reject_file() {
    let d = sandbox("out-input");
    let input = d.join("in.csv");
    std::fs::write(&input, SALES).unwrap();
    std::fs::create_dir_all(d.join("sub")).unwrap();
    let err = convert_in(&d, &["{d}/in.csv", "{d}/sub/../in.csv"]).unwrap_err();
    assert!(err.contains("is the input file"), "{err}");
    let err = convert_in(
        &d,
        &["--reject", "{d}/out.csv", "{d}/in.csv", "{d}/out.csv"],
    )
    .unwrap_err();
    assert!(err.contains("same file"), "{err}");
    assert_eq!(std::fs::read_to_string(&input).unwrap(), SALES);
}

#[cfg(unix)]
#[test]
fn symlinked_input_is_detected() {
    let d = sandbox("symlink");
    let input = d.join("in.csv");
    std::fs::write(&input, SALES).unwrap();
    std::os::unix::fs::symlink(&input, d.join("link.csv")).unwrap();
    let err = convert_in(
        &d,
        &["--reject", "{d}/link.csv", "{d}/in.csv", "{d}/out.csv"],
    )
    .unwrap_err();
    assert!(err.contains("is the input file"), "{err}");
    assert_eq!(std::fs::read_to_string(&input).unwrap(), SALES);
}

#[test]
fn failed_convert_keeps_existing_output() {
    let d = sandbox("failed");
    std::fs::write(d.join("out.csv"), "previous").unwrap();
    // The input does not exist: nothing is replaced, no temp file is left.
    assert!(convert_in(&d, &["{d}/missing.csv", "{d}/out.csv"]).is_err());
    assert_eq!(
        std::fs::read_to_string(d.join("out.csv")).unwrap(),
        "previous"
    );
    // A successful run replaces it.
    std::fs::write(d.join("in.csv"), SALES).unwrap();
    assert_eq!(convert_in(&d, &["{d}/in.csv", "{d}/out.csv"]).unwrap(), 0);
    assert_eq!(std::fs::read_to_string(d.join("out.csv")).unwrap(), SALES);
    assert_eq!(
        std::fs::read_dir(&d).unwrap().count(),
        2,
        "no temp files left"
    );
}

#[test]
fn plain_numbers_for_xlsx() {
    for yes in ["0", "-12", "1234.50", "0.5", "12345678901234.567"] {
        assert!(is_plain_number(yes), "{yes}");
    }
    for no in [
        "007", "+1", "1.", ".5", "-0", "-0.00", "1e3", "1,234", "", "-", "１２", "0x10",
    ] {
        assert!(!is_plain_number(no), "{no}");
    }
}

/// The 0.1.2 review: `hoppin convert a.csv b.xlsx` succeeded but wrote
/// CSV text into b.xlsx.
#[test]
fn csv_to_xlsx_writes_a_workbook() {
    let dir = std::env::temp_dir().join(format!("hoppin-csv2xlsx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("ja.csv");
    let body = "番号,店舗,金額,メモ\r\n0012,髙島屋,1234.50,\r\n0013,本店,-234,\"1,234\"\r\n\
             0014,支店,12345678901234.567,-0\r\n";
    std::fs::write(&csv, body).unwrap();
    let xlsx = dir.join("out.xlsx");
    let back = dir.join("back.csv");
    let p = |p: &std::path::Path| p.to_str().unwrap().to_string();
    assert_eq!(run_convert(&[p(&csv), p(&xlsx)]).unwrap(), 0);
    assert!(std::fs::read(&xlsx).unwrap().starts_with(b"PK\x03\x04"));
    assert_eq!(
        crate::excel_convert::run_convert(&[p(&xlsx), p(&back)]).unwrap(),
        0
    );
    assert_eq!(
        std::fs::read_to_string(&back)
            .unwrap()
            .replace("\r\n", "\n"),
        "番号,店舗,金額,メモ\n0012,髙島屋,1234.5,\n0013,本店,-234,\"1,234\"\n\
             0014,支店,12345678901234.567,-0\n"
    );
    // --all-text keeps 1234.50 as written.
    assert_eq!(
        run_convert(&["--all-text".into(), p(&csv), p(&xlsx)]).unwrap(),
        0
    );
    crate::excel_convert::run_convert(&[p(&xlsx), p(&back)]).unwrap();
    assert!(std::fs::read_to_string(&back).unwrap().contains("1234.50"));
    // Other spreadsheet formats and CSV-only options are refused.
    for bad in ["out.xls", "out.ods", "out.xlsb"] {
        let e = run_convert(&[p(&csv), p(&dir.join(bad))]).unwrap_err();
        assert!(e.contains(".xlsx only"), "{e}");
        assert!(!dir.join(bad).exists());
    }
    assert!(run_convert(&["--to".into(), "cp932".into(), p(&csv), p(&xlsx)]).is_err());
    assert!(run_convert(&["--all-text".into(), p(&csv), p(&back)]).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
