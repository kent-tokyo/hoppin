use super::*;

#[test]
fn timed_row_source_preserves_rows_and_hashes() {
    let mut rows =
        hoppin_snowflake::VecSource::new(vec!["name".into()], vec![vec![Some("日本語".into())]]);
    let mut source = TimedRowSource {
        inner: &mut rows,
        enabled: true,
        read_ns: 0,
    };
    assert_eq!(source.columns(), &["name"]);
    assert_eq!(
        source.next_row().unwrap(),
        Some(vec![Some("日本語".into())])
    );
    assert_eq!(source.next_row().unwrap(), None);
    assert_eq!(source.source_hashes(), None);
}

fn write(dir: &Path, name: &str, body: &[u8]) -> String {
    let p = dir.join(name);
    std::fs::write(&p, body).unwrap();
    p.to_string_lossy().into_owned()
}

fn tempdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-replace-exec-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn reads_selected_columns_across_files() {
    let d = tempdir("cols");
    let a = write(
        &d,
        "売上_202610.csv",
        "金額,年月,メモ\n100,202610,x\n,202610,y\n".as_bytes(),
    );
    // Second file: Shift_JIS-free UTF-8 with BOM and a different column order.
    let b = write(
        &d,
        "売上_202611.csv",
        "\u{feff}年月,金額\n202611,300\n".as_bytes(),
    );
    let mut src = CsvFiles::new(vec![a, b], vec!["年月".into(), "金額".into()]);
    let mut rows = Vec::new();
    while let Some(r) = src.next_row().unwrap() {
        rows.push(r);
    }
    assert_eq!(
        rows,
        vec![
            vec![Some("202610".into()), Some("100".into())],
            vec![Some("202610".into()), None],
            vec![Some("202611".into()), Some("300".into())],
        ]
    );
}

#[test]
fn missing_column_and_bad_rows_stop() {
    let d = tempdir("bad");
    let a = write(&d, "売上_202611.csv", "年月\n202611\n".as_bytes());
    let mut src = CsvFiles::new(vec![a], vec!["年月".into(), "金額".into()]);
    assert!(src.next_row().unwrap_err().contains("金額"));

    let b = write(
        &d,
        "x_202611.csv",
        "年月,金額\n202611,1\n202611\n".as_bytes(),
    );
    let mut src = CsvFiles::new(vec![b], vec!["年月".into(), "金額".into()]);
    assert!(src.next_row().unwrap().is_some());
    assert!(src.next_row().unwrap_err().contains("line 3"));
}

#[test]
fn history_records_file_hashes() {
    let d = tempdir("hash");
    let f = write(&d, "売上_202611.csv", "年月,金額\n202611,100\n".as_bytes());
    let args: Vec<String> = [
        "--table",
        "DB.S.売上",
        "--month-column",
        "年月",
        "--columns",
        "年月,金額",
        "--period",
        "202611",
        "--skip-unchanged",
        "--execute",
        &f,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let p = prepare(&args).unwrap();
    assert!(p.skip_unchanged);
    let plan = p.plan.unwrap();
    // SHA-256 of the file contents, recorded with the load.
    let hash = "sha256:c15a4411f8ea48345bc5ac6cbb19dac81a0eb8e1362ad9dfee9911c7ddaf1fae";
    assert!(p.text.contains(hash), "{}", p.text);
    let check = plan.unchanged_check.clone().unwrap();
    assert!(check.contains("WHERE fingerprint = 'sha256:"), "{check}");
    // Same contents → same fingerprint; changed contents → different.
    let again = prepare(&args).unwrap().plan.unwrap();
    assert_eq!(again.unchanged_check, plan.unchanged_check);
    write(&d, "売上_202611.csv", "年月,金額\n202611,101\n".as_bytes());
    let changed = prepare(&args).unwrap().plan.unwrap();
    assert_ne!(changed.unchanged_check, plan.unchanged_check);

    // Without --skip-unchanged the files are not read up front: the
    // hashes are computed while loading. Dry runs never read them.
    let no_skip: Vec<String> = args
        .iter()
        .filter(|a| *a != "--skip-unchanged")
        .cloned()
        .collect();
    let p = prepare(&no_skip).unwrap();
    assert!(p.plan.unwrap().unchanged_check.is_none());
    assert!(p.text.contains("computed while loading"), "{}", p.text);
}

#[test]
fn hashes_while_reading_match_a_separate_hash() {
    let d = tempdir("readhash");
    let body = "年月,金額\n202611,100\n202611,200\n";
    let plain = write(&d, "売上_202611.csv", body.as_bytes());
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut gz, body.as_bytes()).unwrap();
    let gz = write(&d, "売上_202612.csv.gz", &gz.finish().unwrap());
    let mut src = CsvFiles::new(
        vec![plain.clone(), gz.clone()],
        vec!["年月".into(), "金額".into()],
    );
    assert_eq!(src.source_hashes(), None);
    let mut n = 0;
    while src.next_row().unwrap().is_some() {
        n += 1;
    }
    assert_eq!(n, 4, "the .gz file is read too");
    let expected: Vec<String> = [&plain, &gz]
        .iter()
        .map(|f| crate::replace_plan::sha256_file(Path::new(f)).unwrap())
        .collect();
    assert_eq!(src.source_hashes(), Some(expected));
}

fn excel_fixture(dir: &Path, fixture: &str, name: &str) -> String {
    let src = format!(
        "{}/../../fixtures/excel/{fixture}",
        env!("CARGO_MANIFEST_DIR")
    );
    let dst = dir.join(name);
    std::fs::copy(src, &dst).unwrap();
    dst.to_string_lossy().into_owned()
}

#[test]
fn reads_excel_and_csv_files_together() {
    let d = tempdir("excel");
    let x = excel_fixture(&d, "ja_basic.xlsx", "売上明細表_202611.xlsx");
    let c = write(
        &d,
        "売上明細表_202612.csv",
        "日付,金額,得意先\n2026-12-01,10,株式会社CSV\n".as_bytes(),
    );
    let mut src = CsvFiles::new(
        vec![x.clone(), c],
        vec!["日付".into(), "得意先".into(), "金額".into()],
    );
    let mut rows = Vec::new();
    while let Some(r) = src.next_row().unwrap() {
        rows.push(r);
    }
    assert_eq!(rows.len(), 6, "{rows:?}");
    assert_eq!(
        rows[0],
        vec![
            Some("2026-11-01".into()),
            Some("株式会社テスト1".into()),
            Some("1000.5".into())
        ]
    );
    assert_eq!(rows[5][1].as_deref(), Some("株式会社CSV"));
    let hashes = src.source_hashes().unwrap();
    assert_eq!(
        hashes[0],
        crate::replace_plan::sha256_file(Path::new(&x)).unwrap()
    );
}

#[test]
fn added_columns_follow_the_file_columns() {
    let d = tempdir("added");
    let x = excel_fixture(&d, "ja_basic.xlsx", "売上明細表_202611.xlsx");
    let c = write(
        &d,
        "売上明細表_202612.csv",
        "日付,金額\n2026-12-01,10\n".as_bytes(),
    );
    let added = vec![
        crate::load_columns::parse("LOADED_AT=text:2026-12-17 07:30:05").unwrap(),
        crate::load_columns::parse("SRC=file").unwrap(),
        crate::load_columns::parse("SHEET=sheet").unwrap(),
    ];
    let added = crate::load_columns::resolve(&added, chrono::Utc::now(), None, "id");
    let mut src = CsvFiles::new(vec![x, c], vec!["日付".into(), "金額".into()]).with_added(added);
    assert_eq!(src.columns(), ["日付", "金額", "LOADED_AT", "SRC", "SHEET"]);
    let mut rows = Vec::new();
    while let Some(r) = src.next_row().unwrap() {
        rows.push(r);
    }
    assert_eq!(rows.len(), 6, "{rows:?}");
    let first = &rows[0];
    assert_eq!(first[2].as_deref(), Some("2026-12-17 07:30:05"));
    assert_eq!(first[3].as_deref(), Some("売上明細表_202611.xlsx"));
    assert!(first[4].is_some(), "sheet name: {first:?}");
    let last = &rows[5];
    assert_eq!(
        last,
        &vec![
            Some("2026-12-01".into()),
            Some("10".into()),
            Some("2026-12-17 07:30:05".into()),
            Some("売上明細表_202612.csv".into()),
            None,
        ]
    );
}

#[test]
fn loads_keep_the_leading_zeros_excel_shows() {
    let d = tempdir("zero-padded");
    let x = excel_fixture(&d, "zero_padded.xlsx", "codes.xlsx");
    let cols = vec!["コード".to_string(), "数量".to_string()];
    let mut src =
        CsvFiles::new(vec![x], cols).with_excel_options(crate::excel_cmd::default_options());
    let mut rows = Vec::new();
    while let Some(row) = src.next_row().unwrap() {
        rows.push(row.into_iter().map(Option::unwrap).collect::<Vec<_>>());
    }
    assert_eq!(rows, [["000012", "3"], ["000345", "40"], ["1234567", "5"]]);
}

#[test]
fn excel_options_pick_the_header_row() {
    let d = tempdir("excel-layout");
    let x = excel_fixture(&d, "report_layout.xlsx", "売上明細表_202611.xlsx");
    let cols = vec!["伝票番号".to_string(), "金額（税込）".to_string()];
    let mut opts = crate::excel_cmd::default_options();
    opts.header = "4".parse().unwrap();
    let mut src = CsvFiles::new(vec![x.clone()], cols.clone()).with_excel_options(opts);
    let first = src.next_row().unwrap().unwrap();
    assert!(first.iter().all(Option::is_some), "{first:?}");
    // The same columns are not found when the header row is wrong.
    let mut opts = crate::excel_cmd::default_options();
    opts.header = "1".parse().unwrap();
    let mut wrong = CsvFiles::new(vec![x], cols).with_excel_options(opts);
    assert!(
        wrong
            .next_row()
            .unwrap_err()
            .contains("not found in the header")
    );
}

#[test]
fn excel_options_are_parsed_and_part_of_the_fingerprint() {
    let base: Vec<String> = [
        "--table",
        "DB.S.売上",
        "--date-column",
        "日付",
        "--columns",
        "日付,金額",
        "--period",
        "202611",
        "売上明細表_202611.xlsx",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let p = prepare(&base).unwrap();
    let mut with_sheet = base.clone();
    with_sheet.extend(["--sheet", "売上明細", "--header-row", "1"].map(String::from));
    let q = prepare(&with_sheet).unwrap();
    assert_eq!(
        q.excel.sheet,
        Some(hoppin_excel::SheetRef::Name("売上明細".into()))
    );
    let ro = |p: &Prepared| p.inputs.as_ref().unwrap().meta.read_options.clone();
    assert_ne!(ro(&p), ro(&q));
    let mut bad = base.clone();
    bad.extend(["--header-row", "0"].map(String::from));
    assert!(prepare(&bad).is_err());
}

#[test]
fn loadable_files() {
    assert!(is_loadable("a/売上_202611.xlsx"));
    assert!(is_loadable("a/売上_202611.XLSB"));
    assert!(is_loadable("a/売上_202611.xls"));
    assert!(is_loadable("a/売上_202611.csv.gz"));
    assert!(!is_loadable("a/売上_202611.pdf"));
}

#[test]
fn csv_names() {
    assert!(is_csv("a/売上_202611.CSV"));
    assert!(is_csv("a/売上_202611.csv.gz"));
    assert!(is_csv("a/売上_202611.TSV.GZ"));
    assert!(!is_csv("売上_202611.gz"));
    assert!(!is_csv("売上_202611.xlsx"));
}

#[test]
fn skip_rows_leave_out_total_lines_in_csv_and_excel() {
    let d = tempdir("skip-rows");
    let c = write(
        &d,
        "売上_202611.csv",
        "売上番号,年月,店舗,金額\n1,202611,本店,100\n,202611,【小計】,100\n\
             2,202611,返品センター,-5\n,,合計,95\n"
            .as_bytes(),
    );
    let filter = RowFilter::new(vec![
        Rule::Totals,
        Rule::parse("店舗=返品センター").unwrap(),
    ]);
    let mut src =
        CsvFiles::new(vec![c], vec!["年月".into(), "金額".into()]).with_row_filter(filter);
    let mut rows = Vec::new();
    while let Some(r) = src.next_row().unwrap() {
        rows.push(r);
    }
    assert_eq!(rows, vec![vec![Some("202611".into()), Some("100".into())]]);
    let summary = src.row_filter().summary().unwrap();
    assert!(summary.starts_with("skipped 3 rows: "), "{summary}");
    assert!(
        summary.contains("row 3 (total row (【小計】))"),
        "{summary}"
    );
    assert!(summary.contains("row 4 (店舗=返品センター)"), "{summary}");

    // The report layout fixture ends with a 合計 line under the data.
    let x = excel_fixture(&d, "report_layout.xlsx", "売上明細表_202611.xlsx");
    let mut opts = crate::excel_cmd::default_options();
    opts.header = "4".parse().unwrap();
    let cols = vec!["伝票番号".to_string(), "金額（税込）".to_string()];
    let mut src = CsvFiles::new(vec![x], cols)
        .with_excel_options(opts)
        .with_row_filter(RowFilter::new(vec![Rule::Totals]));
    let mut ids = Vec::new();
    while let Some(r) = src.next_row().unwrap() {
        ids.push(r[0].clone());
    }
    assert!(!ids.contains(&Some("合計".into())), "{ids:?}");
    assert!(ids.contains(&Some("0003".into())), "{ids:?}");
    assert_eq!(src.row_filter().skipped, 1);
}

#[test]
fn unpivot_month_columns_after_skipping_totals() {
    let d = tempdir("unpivot");
    let c = write(
        &d,
        "推移_202611.csv",
        "店舗,2026年10月,2026年11月\n本店,110,120\n新宿,,220\n合計,110,340\n".as_bytes(),
    );
    let mut u = Unpivot::parse("2026年10月..2026年11月", Some("対象月,金額")).unwrap();
    u.labels = hoppin_core::unpivot::LabelFormat::YearMonth;
    let mut src = CsvFiles::new(vec![c], vec!["対象月".into(), "店舗".into(), "金額".into()])
        .with_row_filter(RowFilter::new(vec![Rule::Totals]))
        .with_unpivot(Some(u));
    let mut rows = Vec::new();
    while let Some(r) = src.next_row().unwrap() {
        rows.push(r);
    }
    let s = |v: &[&str]| v.iter().map(|x| Some(x.to_string())).collect::<Vec<_>>();
    assert_eq!(
        rows,
        vec![
            s(&["202610", "本店", "110"]),
            s(&["202611", "本店", "120"]),
            s(&["202611", "新宿", "220"]),
        ]
    );
    assert_eq!(src.row_filter().skipped, 1);
    assert!(src.unpivot_summary().unwrap().contains("1 empty value"));
}
