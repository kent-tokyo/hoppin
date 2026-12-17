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
