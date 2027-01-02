use super::*;

const REPORT: &str = "株式会社サンプル\n2026年12月売上実績\n出力日,2027/01/01\n\
商品コード,商品名,売上\n001,商品A,12000\n002,商品B,15000\n商品コード,商品名,売上\n\
003,商品C,18000\n合計,,45000\n※消費税を含む\n";

const CHINESE: &str = "销售明细表\n\n,商品,,金额,\n日期,编号,名称,单价,合计额\n\
2026-12-01,001,苹果,3.5,35\n2026-12-02,002,香蕉,2,20\n总计,,,,55\n备注：含税\n";

fn write(text: &str, encoding: &str) -> tempfile::NamedTempFile {
    let file = tempfile::NamedTempFile::new().unwrap();
    let out = if encoding == "utf-8-bom" {
        [b"\xEF\xBB\xBF".as_slice(), text.as_bytes()].concat()
    } else {
        hoppin_encoding::encode::encode_strict(text, encoding.parse().unwrap()).unwrap()
    };
    std::fs::write(file.path(), out).unwrap();
    file
}

fn table(path: &Path, rules: Option<StructureRules>) -> (Vec<String>, Vec<Vec<String>>) {
    let mut reader = StructuredReader::open(path, CsvOptions::default(), rules).unwrap();
    let headers = reader.headers().to_vec();
    let mut rows = Vec::new();
    while let Some(row) = reader.next_row().unwrap() {
        if let StructuredRow::Data { fields, .. } = row {
            rows.push(fields);
        }
    }
    (headers, rows)
}

#[test]
fn japanese_report_in_every_encoding() {
    for encoding in ["utf-8", "utf-8-bom", "cp932", "gb18030"] {
        let file = write(REPORT, encoding);
        let options = CsvOptions {
            encoding: Some(encoding.parse().unwrap()),
            ..CsvOptions::default()
        };
        let s = analyze(file.path(), options).unwrap();
        assert_eq!(s.headers, ["商品コード", "商品名", "売上"], "{encoding}");
        assert_eq!(s.header_lines, [4], "{encoding}");
        assert_eq!(s.preamble.lines, [1, 2, 3]);
        assert_eq!(s.repeated_header.lines, [7]);
        assert_eq!(s.possible_totals.lines, [9]);
        assert_eq!(s.footer.lines, [10]);
        // The total row stays; leading zeros are kept as text.
        assert_eq!(s.data, 4);
    }
}

#[test]
fn chinese_group_header_and_notes() {
    let file = write(CHINESE, "gb18030");
    let (headers, rows) = table(file.path(), None);
    assert_eq!(
        headers,
        ["日期", "商品_编号", "商品_名称", "金额_单价", "金额_合计额"]
    );
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0][1], "001");
}

#[test]
fn saved_rules_read_next_months_file() {
    let first = write(REPORT, "utf-8");
    let rules = analyze(first.path(), CsvOptions::default()).unwrap().rules;
    let json = serde_json::to_string(&rules).unwrap();
    let rules: StructureRules = serde_json::from_str(&json).unwrap();
    let next = write(
        "別の会社名\n商品コード,商品名,売上\n004,商品D,1\n005,商品E,2\n006,商品F,3\n",
        "utf-8",
    );
    let (_, rows) = table(next.path(), Some(rules.clone()));
    assert_eq!(rows.len(), 3);
    let changed = write("コード,名前,売上\n1,a,2\n", "utf-8");
    let error = StructuredReader::open(changed.path(), CsvOptions::default(), Some(rules))
        .err()
        .unwrap();
    assert!(error.to_string().contains("layout has changed"), "{error}");
}

#[test]
fn header_moved_down_keeps_the_rows_above_it() {
    let file = write(
        "1,2026-01-01\n2,2026-01-02\nid,date\n3,2026-01-03\n",
        "utf-8",
    );
    let (headers, rows) = table(file.path(), None);
    assert_eq!(headers, ["id", "date"]);
    assert_eq!(rows.len(), 3);
}

#[test]
fn short_rows_are_invalid_not_dropped() {
    let file = write("a,b,c\n1,2,3\n4,5\n6,7,8\n9,10\n", "utf-8");
    let s = analyze(file.path(), CsvOptions::default()).unwrap();
    assert_eq!((s.data, s.invalid.lines), (2, vec![3, 5]));
    assert_eq!(s.footer.count, 0);
}

#[test]
fn headerless_and_single_quote() {
    let file = write("1,'a,b',2\n3,'c,d',4\n5,'e,f',6\n", "utf-8");
    let s = analyze(file.path(), CsvOptions::default()).unwrap();
    assert!(s.header_lines.is_empty());
    assert_eq!((s.rules.quote, s.rules.columns, s.data), ('\'', 3, 3));
}

#[test]
fn lines_of_a_crlf_file_with_empty_lines() {
    let file = write("title\r\n\r\na,b\r\n1,2\r\n\r\n3,4\r\n", "utf-8");
    let s = analyze(file.path(), CsvOptions::default()).unwrap();
    assert_eq!(s.header_lines, [3]);
    assert_eq!((s.first_data_line, s.last_data_line), (Some(4), Some(6)));
}

#[test]
fn escaped_quotes_and_spaces_after_the_delimiter() {
    let file = write(
        "name,size,note\n\"A\",\"48\\\"\",\"x, y\"\nB,2,z\nC,3,w\n",
        "utf-8",
    );
    let (_, rows) = table(file.path(), None);
    assert_eq!(rows[0], ["A", "48\"", "x, y"]);

    let file = write(
        "date, qty, name\n2026-12-01, 2, \"a, b\"\n2026-12-02, 3, c\n",
        "utf-8",
    );
    let (headers, rows) = table(file.path(), None);
    assert_eq!(headers, ["date", "qty", "name"]);
    assert_eq!(rows[0], ["2026-12-01", "2", "a, b"]);
}

#[test]
fn columns_lined_up_with_spaces() {
    let report = "売上一覧\n\
商品コード  商品名        数量  金額\n\
001         りんご        2     300\n\
002         青森 ふじ     10    1500\n\
003         みかん              900\n";
    let file = write(report, "cp932");
    let options = CsvOptions {
        encoding: Some("cp932".parse().unwrap()),
        ..CsvOptions::default()
    };
    let s = analyze(file.path(), options.clone()).unwrap();
    assert_eq!(s.headers, ["商品コード", "商品名", "数量", "金額"]);
    assert!(!s.rules.column_starts.is_empty());
    let mut reader = StructuredReader::open(file.path(), options, Some(s.rules)).unwrap();
    let mut rows = Vec::new();
    while let Some(row) = reader.next_row().unwrap() {
        if let StructuredRow::Data { fields, .. } = row {
            rows.push(fields);
        }
    }
    assert_eq!(rows[1], ["002", "青森 ふじ", "10", "1500"]);
    assert_eq!(rows[2], ["003", "みかん", "", "900"]);
}

#[test]
fn a_gzip_report_is_read() {
    use std::io::Write as _;
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), Default::default());
    gz.write_all(REPORT.as_bytes()).unwrap();
    std::fs::write(file.path(), gz.finish().unwrap()).unwrap();
    assert_eq!(table(file.path(), None).1.len(), 4);
}
