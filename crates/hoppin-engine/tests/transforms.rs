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
