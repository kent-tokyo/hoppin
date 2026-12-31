//! Standard transforms in pipeline definitions: calc, map, if-null.

use std::path::{Path, PathBuf};

use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, plan, run};

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-tf-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn opts(d: &Path) -> RunOptions {
    RunOptions {
        base_dir: d.to_path_buf(),
        ..RunOptions::default()
    }
}

const INPUT: &str = "\
伝票,区分,数量,単価,売上日,備考
S1,A,3,\"1,200\",2026/11/04,
S2,B,1,500,2026/11/30,至急
S3,Z,2,▲100,2026/12/01,
";

#[test]
fn calc_map_if_null() {
    let d = dir("calc");
    std::fs::write(d.join("in.csv"), INPUT).unwrap();
    let def = parse(
        r#"
[[steps]]
name = "読込"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "計算"
type = "calc"
columns = { "金額" = "数量 * 単価", "税込" = "round(金額 * 1.1)", "年月" = "format_date(売上日, 'yyyyMM')", "区分名" = "case when 区分 = 'A' then '法人' else '個人' end" }

[[steps]]
name = "区分"
type = "map"
column = "区分"
values = { A = "01", B = "02" }
default = "99"

[[steps]]
name = "空欄"
type = "if-null"
columns = { "備考" = "なし" }

[[steps]]
name = "書出"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    let p = plan(&def, &opts(&d)).unwrap();
    let out = p.schemas.last().unwrap();
    let names: Vec<&str> = out.names().collect();
    assert_eq!(
        names,
        [
            "伝票",
            "区分",
            "数量",
            "単価",
            "売上日",
            "備考",
            "金額",
            "税込",
            "年月",
            "区分名"
        ]
    );
    let r = run(&def, &opts(&d)).unwrap();
    assert_eq!(r.report.rejected, 0);
    assert_eq!(
        std::fs::read_to_string(d.join("out.csv")).unwrap(),
        "伝票,区分,数量,単価,売上日,備考,金額,税込,年月,区分名\n\
         S1,01,3,\"1,200\",2026/11/04,なし,3600,3960,202611,法人\n\
         S2,02,1,500,2026/11/30,至急,500,550,202611,個人\n\
         S3,99,2,▲100,2026/12/01,なし,-200,-220,202612,個人\n"
    );
    // Written back, the definition reads the same.
    assert_eq!(parse(&def.to_toml()).unwrap().to_toml(), def.to_toml());
}

#[test]
fn bad_rows_are_rejected_with_the_column() {
    let d = dir("reject");
    std::fs::write(d.join("in.csv"), "伝票,数量\nS1,3\nS2,abc\nS3,0\n").unwrap();
    let def = parse(
        r#"
[[steps]]
name = "読込"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "単価"
type = "calc"
columns = { "単価" = "300 / 数量" }

[[steps]]
name = "書出"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    let r = run(&def, &opts(&d)).unwrap();
    assert_eq!(r.report.rejected, 2);
    let text = format!("{:?}", r.report);
    assert!(
        text.contains("column `数量` is `abc`, not a number"),
        "{text}"
    );
    assert!(text.contains("division by zero"), "{text}");
    assert_eq!(
        std::fs::read_to_string(d.join("out.csv")).unwrap(),
        "伝票,数量,単価\nS1,3,100\n"
    );
}

#[test]
fn friendly_definition_errors() {
    let d = dir("errors");
    std::fs::write(d.join("in.csv"), "伝票,数量\nS1,3\n").unwrap();
    let with = |step: &str| {
        let src = format!(
            "[[steps]]\nname = \"読込\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\n[[steps]]\nname = \"計算\"\n{step}\n\n[[steps]]\nname = \"書出\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n"
        );
        match parse(&src) {
            Err(e) => e,
            Ok(def) => plan(&def, &opts(&d)).err().unwrap_or_default(),
        }
    };
    let e = with("type = \"calc\"\ncolumns = { \"金額\" = \"数量 * 単価\" }");
    assert!(e.contains("no column `単価`"), "{e}");
    let e = with("type = \"calc\"\ncolumns = { \"金額\" = \"sum(数量)\" }");
    assert!(e.contains("unknown function `sum`"), "{e}");
    let e = with("type = \"if-null\"");
    assert!(e.contains("needs `columns`"), "{e}");
}

#[test]
fn sort_group_by_unique() {
    let d = dir("group");
    let mut csv = String::from("伝票,区分,数量,単価\n");
    for i in 0..2000 {
        let k = ["A", "B", "C"][i % 3];
        csv.push_str(&format!("S{i},{k},{},{}\n", i % 5 + 1, 100 * (i % 7)));
    }
    std::fs::write(d.join("in.csv"), &csv).unwrap();
    let src = |memory: &str| {
        format!(
            r#"
[[steps]]
name = "読込"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "型"
type = "cast"
columns = {{ "数量" = "integer", "単価" = "integer" }}

[[steps]]
name = "金額"
type = "calc"
columns = {{ "金額" = "数量 * 単価" }}

[[steps]]
name = "集計"
type = "group-by"
group = ["区分"]
aggregates = {{ "件数" = "count()", "合計" = "sum(金額)", "最大" = "max(金額)", "平均単価" = "avg(単価)" }}
memory = "{memory}"

[[steps]]
name = "並べ替え"
type = "sort"
columns = ["合計 desc"]
memory = "{memory}"

[[steps]]
name = "集計表"
type = "csv-output"
file = "sum.csv"

[[steps]]
name = "単価一覧"
type = "unique"
columns = ["単価"]

[[steps]]
name = "単価順"
type = "sort"
columns = ["単価"]
memory = "{memory}"

[[steps]]
name = "単価表"
type = "csv-output"
file = "prices.csv"

[[hops]]
from = "読込"
to = "型"

[[hops]]
from = "型"
to = "金額"

[[hops]]
from = "金額"
to = "集計"

[[hops]]
from = "集計"
to = "並べ替え"

[[hops]]
from = "並べ替え"
to = "集計表"

[[hops]]
from = "金額"
to = "単価一覧"

[[hops]]
from = "単価一覧"
to = "単価順"

[[hops]]
from = "単価順"
to = "単価表"
"#
        )
    };
    let mut first = None;
    for memory in ["256MB", "1KB"] {
        let def = parse(&src(memory)).unwrap();
        let r = run(&def, &opts(&d)).unwrap();
        assert_eq!(r.report.rejected, 0);
        let sum = std::fs::read_to_string(d.join("sum.csv")).unwrap();
        let prices = std::fs::read_to_string(d.join("prices.csv")).unwrap();
        assert_eq!(
            prices,
            "伝票,区分,数量,単価,金額\nS0,A,1,0,0\nS1,B,2,100,200\nS2,C,3,200,600\nS3,A,4,300,1200\nS4,B,5,400,2000\nS5,C,1,500,500\nS6,A,2,600,1200\n"
        );
        let lines: Vec<&str> = sum.lines().collect();
        assert_eq!(lines[0], "区分,件数,合計,最大,平均単価");
        assert_eq!(lines.len(), 4);
        match &first {
            None => first = Some(sum),
            Some(f) => assert_eq!(f, &sum, "spilling gives the same result"),
        }
        let group = r.steps.iter().find(|s| s.name == "集計").unwrap();
        assert_eq!((group.rows_in, group.rows_out), (2000, 3));
    }
    // Hand-checked totals: 区分 A = rows 0, 3, 6, ...
    let (mut n, mut total) = (0, 0);
    for i in (0..2000).step_by(3) {
        n += 1;
        total += (i % 5 + 1) * 100 * (i % 7);
    }
    assert!(first.unwrap().contains(&format!("A,{n},{total},")));
}

/// Both inputs of the join come from the same step, and the right one only
/// after an aggregate: a step that read one input to the end before the
/// other would wait forever once the queues fill up.
#[test]
fn join_and_lookup_from_one_input() {
    let d = dir("join");
    let mut csv = String::from("伝票,区分,金額\n");
    for i in 0..20_000 {
        csv.push_str(&format!(
            "S{i},{},{}\n",
            ["A", "B", "C", "D"][i % 4],
            i % 10
        ));
    }
    std::fs::write(d.join("in.csv"), &csv).unwrap();
    std::fs::write(
        d.join("master.csv"),
        "コード,名称\nA,法人\nB,個人\nB,個人(新)\n",
    )
    .unwrap();
    let src = |memory: &str, how: &str| {
        format!(
            r#"
[[steps]]
name = "明細"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "区分別"
type = "group-by"
group = ["区分"]
aggregates = {{ "件数" = "count()" }}

[[steps]]
name = "一部"
type = "filter"
condition = "区分 != 'C'"

[[steps]]
name = "結合"
type = "join"
left = "明細"
right = "一部"
keys = ["区分"]
how = "{how}"
memory = "{memory}"

[[steps]]
name = "マスター"
type = "csv-input"
file = "master.csv"

[[steps]]
name = "名称"
type = "lookup"
from = "マスター"
keys = {{ "区分" = "コード" }}
values = ["名称"]
defaults = {{ "名称" = "不明" }}
memory = "{memory}"

[[steps]]
name = "出力"
type = "csv-output"
file = "out.csv"

[[hops]]
from = "明細"
to = "区分別"

[[hops]]
from = "区分別"
to = "一部"

[[hops]]
from = "明細"
to = "結合"

[[hops]]
from = "一部"
to = "結合"

[[hops]]
from = "結合"
to = "名称"

[[hops]]
from = "マスター"
to = "名称"

[[hops]]
from = "名称"
to = "出力"
"#
        )
    };
    for memory in ["256MB", "4KB"] {
        let def = parse(&src(memory, "left")).unwrap();
        let r = run(&def, &opts(&d)).unwrap();
        assert_eq!(r.report.rejected, 0);
        let out = std::fs::read_to_string(d.join("out.csv")).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "伝票,区分,金額,区分_1,件数,名称");
        assert_eq!(lines.len(), 20_001);
        // Sorted by the key, input order kept within a key.
        assert_eq!(lines[1], "S0,A,0,A,5000,法人");
        assert_eq!(lines[5001], "S1,B,1,B,5000,個人(新)");
        assert_eq!(lines[10_001], "S2,C,2,,,不明");
        assert_eq!(lines[20_000], "S19999,D,9,D,5000,不明");
        let def = parse(&src(memory, "inner")).unwrap();
        run(&def, &opts(&d)).unwrap();
        let out = std::fs::read_to_string(d.join("out.csv")).unwrap();
        assert_eq!(out.lines().count(), 15_001);
    }
}

#[test]
fn join_definition_errors() {
    let d = dir("join-errors");
    std::fs::write(d.join("a.csv"), "k,v\n1,x\n").unwrap();
    let base = r#"
[[steps]]
name = "a"
type = "csv-input"
file = "a.csv"

[[steps]]
name = "b"
type = "csv-input"
file = "a.csv"

[[steps]]
name = "j"
type = "join"
left = "a"
right = "bb"
keys = ["k"]

[[steps]]
name = "out"
type = "csv-output"
file = "o.csv"

[[hops]]
from = "a"
to = "j"

[[hops]]
from = "b"
to = "j"

[[hops]]
from = "j"
to = "out"
"#;
    let e = plan(&parse(base).unwrap(), &opts(&d)).unwrap_err();
    assert!(
        e.contains("`bb`, which does not exist (did you mean `b`?)"),
        "{e}"
    );
    let e = plan(
        &parse(
            &base
                .replace("\"bb\"", "\"b\"")
                .replace("keys = [\"k\"]", "keys = [\"kk\"]"),
        )
        .unwrap(),
        &opts(&d),
    )
    .unwrap_err();
    assert!(e.contains("kk") && e.contains("did you mean"), "{e}");
    let e = parse(&base.replace("keys = [\"k\"]", "keys = [\"k\"]\nhow = \"outer\"")).unwrap_err();
    assert!(e.contains("inner, left, right, full"), "{e}");
}

#[test]
fn switch_and_append() {
    let d = dir("switch");
    let mut csv = String::from("伝票,区分,金額\n");
    for i in 0..6000 {
        csv.push_str(&format!(
            "S{i},{},{i}\n",
            ["通常", "返品", "", "サンプル", "値引"][i % 5]
        ));
    }
    std::fs::write(d.join("in.csv"), &csv).unwrap();
    let src = |default: &str| {
        format!(
            r#"
[[steps]]
name = "明細"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "振分"
type = "switch"
column = "区分"
cases = {{ "通常" = "売上", "返品" = "戻り", "" = "戻り" }}
{default}

[[steps]]
name = "売上"
type = "pass"

[[steps]]
name = "戻り"
type = "pass"

[[steps]]
name = "連結"
type = "append"
head = "戻り"
tail = "売上"
memory = "2KB"

[[steps]]
name = "出力"
type = "csv-output"
file = "out.csv"

[[hops]]
from = "明細"
to = "振分"

[[hops]]
from = "振分"
to = "売上"

[[hops]]
from = "振分"
to = "戻り"

[[hops]]
from = "戻り"
to = "連結"

[[hops]]
from = "売上"
to = "連結"

[[hops]]
from = "連結"
to = "出力"
"#
        )
    };
    let def = parse(&src("")).unwrap();
    let r = run(&def, &opts(&d)).unwrap();
    let out = std::fs::read_to_string(d.join("out.csv")).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 1 + 3600);
    // Head (返品 and empty) first, in input order, then the tail.
    assert_eq!(&lines[1..4], ["S1,返品,1", "S2,,2", "S6,返品,6"]);
    assert_eq!(lines[2401], "S0,通常,0");
    assert_eq!(lines[3600], "S5995,通常,5995");
    let sw = r.steps.iter().find(|s| s.name == "振分").unwrap();
    assert_eq!((sw.rows_in, sw.rows_out, sw.skipped), (6000, 3600, 2400));

    // With a default, the other values go to 売上.
    let def = parse(&src("default = \"売上\"")).unwrap();
    run(&def, &opts(&d)).unwrap();
    let out = std::fs::read_to_string(d.join("out.csv")).unwrap();
    assert_eq!(out.lines().count(), 6001);

    // Targets need hops.
    let e = plan(&parse(&src("default = \"売り上げ\"")).unwrap(), &opts(&d)).unwrap_err();
    assert!(
        e.contains("no hop leads there") && e.contains("売上, 戻り"),
        "{e}"
    );
}

#[test]
fn validate_rows() {
    let d = dir("validate");
    std::fs::write(d.join("in.csv"), INPUT).unwrap();
    let src = r#"
[[steps]]
name = "明細"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "検証"
type = "validate"
rules = [
  { column = "伝票", required = true, pattern = "S\\d+" },
  { column = "単価", min = "0" },
  { column = "区分", allowed = ["A", "B"] },
]

[[steps]]
name = "出力"
type = "csv-output"
file = "ok.csv"

[[steps]]
name = "エラー"
type = "csv-output"
file = "ng.csv"

[[hops]]
from = "明細"
to = "検証"

[[hops]]
from = "検証"
to = "出力"

[[hops]]
from = "検証"
to = "エラー"
when = "error"
"#;
    let def = parse(src).unwrap();
    let again = parse(&def.to_toml()).unwrap();
    assert_eq!(def.steps, again.steps);
    run(&def, &opts(&d)).unwrap();
    assert_eq!(
        std::fs::read_to_string(d.join("ok.csv")).unwrap(),
        "伝票,区分,数量,単価,売上日,備考\nS1,A,3,\"1,200\",2026/11/04,\nS2,B,1,500,2026/11/30,至急\n"
    );
    let ng = std::fs::read_to_string(d.join("ng.csv")).unwrap();
    assert!(
        ng.contains("S3,Z,2,▲100,2026/12/01,,検証,単価,単価: `▲100` is less than 0"),
        "{ng}"
    );

    let bad = src.replace("pattern = ", "patern = ");
    let e = parse(&bad).unwrap_err();
    assert!(
        e.contains("rules[1]") && e.contains("did you mean `pattern`"),
        "{e}"
    );
}

/// Several files read as one input: an empty file among them (0 bytes, as
/// an export with nothing to report leaves) adds no rows instead of
/// failing the column check or adding an empty row.
#[test]
fn empty_files_in_a_pattern_are_skipped() {
    let d = dir("empty-files");
    std::fs::write(d.join("in_1.csv"), "a,b\n1,2\n").unwrap();
    std::fs::write(d.join("in_2.csv"), "").unwrap();
    std::fs::write(d.join("in_3.csv"), "a,b\n3,4\n").unwrap();
    std::fs::write(d.join("in_1.jsonl"), "{\"a\":1}\n").unwrap();
    std::fs::write(d.join("in_2.jsonl"), "").unwrap();
    for (input, want) in [("in_*.csv", "a,b\n1,2\n3,4\n"), ("in_*.jsonl", "a\n1\n")] {
        let def = parse(&format!(
            r#"
[[steps]]
name = "in"
type = "{}"
file = "{input}"

[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#,
            if input.ends_with("csv") {
                "csv-input"
            } else {
                "json-input"
            }
        ))
        .unwrap();
        run(&def, &opts(&d)).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("out.csv")).unwrap(), want);
    }
    // Only empty files: no columns, no rows, and an empty output file.
    std::fs::write(d.join("e_1.csv"), "").unwrap();
    std::fs::write(d.join("e_2.csv"), "").unwrap();
    let def = parse(
        r#"
[[steps]]
name = "in"
type = "csv-input"
file = "e_*.csv"

[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    run(&def, &opts(&d)).unwrap();
    assert_eq!(std::fs::read_to_string(d.join("out.csv")).unwrap(), "");
}

/// `cast` and `to_number` take scientific notation (`1.5E+05`, as
/// databases, JSON and spreadsheets write floats) and keep it exact.
#[test]
fn scientific_notation_in_explicit_conversions() {
    let d = dir("scientific");
    std::fs::write(d.join("in.csv"), "v\n1e3\n-1.5E+05\n2.5e-3\nA1E3\n").unwrap();
    let def = parse(
        r#"
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "n"
type = "calc"
columns = { n = "to_number(v)" }

[[steps]]
name = "c"
type = "cast"
columns = { v = "decimal(12,4)" }

[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    let r = run(&def, &opts(&d)).unwrap();
    assert_eq!(r.report.rejected, 1, "A1E3 is not a number");
    assert_eq!(
        std::fs::read_to_string(d.join("out.csv")).unwrap(),
        "v,n\n1000,1000\n-150000,-150000\n0.0025,0.0025\n"
    );
}

/// `power(x, n)` with a whole-number exponent written in the expression is
/// exact; other exponents stay floating point.
#[test]
fn power_with_a_whole_exponent_is_exact() {
    let d = dir("power");
    std::fs::write(d.join("in.csv"), "x\n0.1\n2.5\n").unwrap();
    let def = parse(
        r#"
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "p"
type = "calc"
columns = { p3 = "power(x, 3)", p20 = "power(x, 20)", i = "power(3, 4)", half = "power(4, 0.5)" }

[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    run(&def, &opts(&d)).unwrap();
    assert_eq!(
        std::fs::read_to_string(d.join("out.csv")).unwrap(),
        "x,p3,p20,i,half\n\
         0.1,0.001,0.00000000000000000001,81,2\n\
         2.5,15.625,90949470.17729282379150390625,81,2\n"
    );
}

#[test]
fn clone_rows_preserves_original_and_marks_copies() {
    let d = dir("clone-rows");
    std::fs::write(d.join("in.csv"), "name,copies\n東京,2\n大阪,0\n").unwrap();
    let def = parse(
        r#"
[[steps]]
name = "read"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "clone"
type = "clone-rows"
count-column = "copies"
flag = "is_clone"
number = "clone_number"

[[steps]]
name = "write"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    let reparsed = parse(&def.to_toml()).unwrap();
    assert_eq!(def.to_toml(), reparsed.to_toml());
    let result = run(&reparsed, &opts(&d)).unwrap();
    assert_eq!(result.report.rejected, 0);
    assert_eq!(
        std::fs::read_to_string(d.join("out.csv")).unwrap(),
        "name,copies,is_clone,clone_number\n東京,2,false,0\n東京,2,true,1\n東京,2,true,2\n大阪,0,false,0\n"
    );
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn detect_last_row_handles_empty_single_and_multiple_rows() {
    for (name, input, expected) in [
        ("empty", "name\n", "name,last\n"),
        ("single", "name\n東京\n", "name,last\n東京,true\n"),
        (
            "multiple",
            "name\n東京\n大阪\n",
            "name,last\n東京,false\n大阪,true\n",
        ),
    ] {
        let d = dir(name);
        std::fs::write(d.join("in.csv"), input).unwrap();
        let def = parse(
            r#"
[[steps]]
name = "read"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "last"
type = "detect-last-row"
column = "last"
[[steps]]
name = "write"
type = "csv-output"
file = "out.csv"
"#,
        )
        .unwrap();
        let def = parse(&def.to_toml()).unwrap();
        let result = run(&def, &opts(&d)).unwrap();
        assert_eq!(result.report.rejected, 0);
        assert_eq!(
            std::fs::read_to_string(d.join("out.csv")).unwrap(),
            expected
        );
        std::fs::remove_dir_all(d).unwrap();
    }
}

/// Numbers of up to 38 digits are added, multiplied and rounded as an
/// independent implementation does (`fixtures/precision/make.py`).
#[test]
fn numbers_of_38_digits_match_the_expected_ones() {
    let fixtures =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/precision");
    let dir = std::env::temp_dir().join(format!("hoppin-precision-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut text = String::new();
    let packed = std::fs::File::open(fixtures.join("decimal38.csv.gz")).unwrap();
    std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(packed), &mut text).unwrap();
    std::fs::write(dir.join("in.csv"), text).unwrap();
    // Numbers, not their text: `1.50` is `1.5`.
    let plain = |s: &str| {
        let s = if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.')
        } else {
            s
        };
        s.to_string()
    };
    let table = |name: &str| -> Vec<Vec<String>> {
        let text = std::fs::read_to_string(dir.join(name)).unwrap();
        let rows = text.lines().skip(1);
        rows.map(|l| l.split(',').map(plain).collect()).collect()
    };
    let expected = table("in.csv");
    let steps = [
        "type='calc'\ncolumns={r1='to_number(a) + to_number(b)', r2='to_number(a) - to_number(b)', \
         r3='to_number(c) * to_number(b)', q='if(to_number(b) = 0, null, to_number(c) / to_number(b))', r4='round(a, p)', r5='round_half_even(a, p)', \
         r6='round_up(a, p)', r7='round_down(a, p)', r8='floor(a)', r9='ceil(a)', r10='abs(a)'}",
        "type='sql'\nsql='SELECT id, CAST(a AS decimal(38,8)) + CAST(b AS decimal(38,2)) AS r1, \
         round(CAST(a AS decimal(38,8)), CAST(p AS integer)) AS r4 FROM input'",
    ];
    for (i, step) in steps.iter().enumerate() {
        let def = hoppin_engine::definition::parse(&format!(
            "[[steps]]\nname='in'\ntype='csv-input'\nfile='in.csv'\n\
             [[steps]]\nname='x'\n{step}\n\
             [[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'\n"
        ))
        .unwrap();
        let opts = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        };
        hoppin_engine::runner::run(&def, &opts).unwrap();
        let got = table("out.csv");
        assert_eq!(got.len(), expected.len());
        for (g, e) in got.iter().zip(&expected) {
            // Where each result is in the expected row.
            let (values, columns) = match i {
                0 => (&g[16..], (5..16).collect::<Vec<_>>()),
                _ => (&g[1..], vec![5, 9]),
            };
            for (value, column) in values.iter().zip(columns) {
                assert_eq!(
                    value, &e[column],
                    "row {} column {column}: a={}",
                    e[0], e[1]
                );
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
