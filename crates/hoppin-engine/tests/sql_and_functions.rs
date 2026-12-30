//! `sql` steps and the functions of a pipeline, from definition to file.

use std::path::{Path, PathBuf};

use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, plan, run};

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-sql-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("common")).unwrap();
    std::fs::write(
        d.join("sales.csv"),
        "支店,金額,日\n東京,0.10,2026-11-01\n大阪,19.99,2026-11-02\n東京,0.20,2026-12-01\n",
    )
    .unwrap();
    std::fs::write(d.join("stores.csv"), "支店,地域\n東京,関東\n大阪,近畿\n").unwrap();
    std::fs::write(
        d.join("common/functions.toml"),
        "[functions]\n\"税込(金額)\" = \"round(金額 * ${RATE}, 2)\"\n",
    )
    .unwrap();
    d
}

fn opts(d: &Path) -> RunOptions {
    RunOptions {
        base_dir: d.to_path_buf(),
        ..RunOptions::default()
    }
}

const INPUTS: &str = r#"
[[steps]]
name = "店舗"
type = "csv-input"
file = "stores.csv"

[[steps]]
name = "売上"
type = "csv-input"
file = "sales.csv"
"#;

const OUTPUT: &str = r#"
[[steps]]
name = "書出"
type = "csv-output"
file = "out.csv"
"#;

fn try_run(d: &Path, toml: &str) -> Result<String, String> {
    let def = parse(toml)?;
    // What is written reads back the same.
    assert_eq!(parse(&def.to_toml()).unwrap(), def);
    run(&def, &opts(d))?;
    Ok(std::fs::read_to_string(d.join("out.csv")).unwrap())
}

#[test]
fn groups_and_joins() {
    let d = dir("join");
    let toml = format!(
        "{INPUTS}
[[steps]]
name = \"集計\"
type = \"sql\"
sql = \"\"\"
SELECT m.地域, SUM(s.金額) AS 合計
FROM 売上 AS s JOIN 店舗 AS m ON m.支店 = s.支店
GROUP BY m.地域
ORDER BY 合計\"\"\"
with = \"店舗\"
{OUTPUT}
[[hops]]
from = \"売上\"
to = \"集計\"

[[hops]]
from = \"店舗\"
to = \"集計\"

[[hops]]
from = \"集計\"
to = \"書出\"
"
    );
    assert_eq!(
        try_run(&d, &toml).unwrap(),
        "地域,合計\n関東,0.30\n近畿,19.99\n"
    );
    let _ = std::fs::remove_dir_all(&d);
}

fn shared(sql: &str) -> String {
    format!(
        "function-files = [\"common/functions.toml\"]
[parameters]
RATE = \"1.1\"
[functions]
\"二倍(x)\" = \"税込(x) * 2\"

[[steps]]
name = \"売上\"
type = \"csv-input\"
file = \"sales.csv\"

[[steps]]
name = \"抽出\"
type = \"filter\"
condition = \"税込(金額) > 0.11\"

[[steps]]
name = \"計算\"
type = \"calc\"
columns = {{ \"税込額\" = \"税込(金額)\" }}

[[steps]]
name = \"集計\"
type = \"sql\"
sql = \"{sql}\"
{OUTPUT}"
    )
}

#[test]
fn functions_of_a_file_work_in_every_step() {
    let d = dir("functions");
    let toml = shared("SELECT 支店, 税込額, 二倍(金額) AS 二倍 FROM 計算 ORDER BY 支店");
    assert_eq!(
        try_run(&d, &toml).unwrap(),
        "支店,税込額,二倍\n大阪,21.99,43.98\n東京,0.22,0.44\n"
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn problems_are_found_before_the_run() {
    let d = dir("check");
    let check = |toml: &str| plan(&parse(toml).unwrap(), &opts(&d)).map(|_| ()).err();
    // The columns are known only when the input is opened.
    let e = try_run(&d, &shared("SELECT 税込み(金額) AS a FROM 計算")).unwrap_err();
    assert!(
        e.contains("did you mean `税込`") && e.contains("集計"),
        "{e}"
    );
    assert!(!d.join("out.csv").exists());

    std::fs::write(
        d.join("common/functions.toml"),
        "[functions]\n\"二倍(y)\" = \"y\"\n",
    )
    .unwrap();
    let e = check(&shared("SELECT 1 AS a")).unwrap();
    assert!(e.contains("defined twice"), "{e}");
    std::fs::remove_file(d.join("common/functions.toml")).unwrap();
    let e = check(&shared("SELECT 1 AS a")).unwrap();
    assert!(
        e.contains("function file") && e.contains("functions.toml"),
        "{e}"
    );

    let e = parse("[functions]\n\"a(x)\" = \"y\"\n").unwrap_err();
    assert!(e.contains("not one of its parameters"), "{e}");
    let e = parse("[[steps]]\nname = \"a\"\ntype = \"sql\"\nsql = \"DROP TABLE x\"\n").unwrap_err();
    assert!(e.contains("only a SELECT"), "{e}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn more_rows_than_memory() {
    let d = dir("large");
    let mut csv = String::from("k,v\n");
    for i in 0..60_000 {
        csv += &format!(
            "key {:05} {},{}.25\n",
            (i * 7919) % 60_000,
            "x".repeat(60),
            i
        );
    }
    std::fs::write(d.join("sales.csv"), csv).unwrap();
    let toml = format!(
        "[[steps]]
name = \"売上\"
type = \"csv-input\"
file = \"sales.csv\"

[[steps]]
name = \"集計\"
type = \"sql\"
memory = \"1MB\"
sql = \"SELECT COUNT(*) AS n, SUM(v) AS s, MIN(k) AS k FROM (SELECT * FROM 売上 ORDER BY k) t\"
{OUTPUT}"
    );
    let out = try_run(&d, &toml).unwrap();
    assert!(
        out.starts_with("n,s,k\n60000,1799985000,key 00000 x"),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// `random()` given to a function that reads its parameter twice, or named
/// and used twice in a query, is one value.
#[test]
fn a_changing_value_is_calculated_once() {
    let d = dir("once");
    let toml = format!(
        r#"
[functions]
"diff(x)" = "x - x"
"same(x)" = "if(x = x, 1, 0)"
"twice(x)" = "diff(x) + x - x"
[[steps]]
name = "売上"
type = "csv-input"
file = "sales.csv"

[[steps]]
name = "計算"
type = "calc"
columns = {{ "d" = "diff(random())", "u" = "same(uuid())", "n" = "twice(random())" }}
[[steps]]
name = "集計"
type = "sql"
sql = """
WITH w AS (SELECT random() AS r FROM input)
SELECT SUM(d) + SUM(u) - COUNT(*) + SUM(n) AS calc,
       SUM(diff(random())) AS in_sql,
       (SELECT COUNT(*) FROM (SELECT r, r AS q FROM (SELECT random() AS r FROM input)) WHERE r <> q) AS derived,
       (SELECT COUNT(*) FROM w WHERE r - r <> 0) AS from_with
FROM input"""
{OUTPUT}
[[hops]]
from = "売上"
to = "計算"
[[hops]]
from = "計算"
to = "集計"
[[hops]]
from = "集計"
to = "書出"
"#
    );
    let out = try_run(&d, &toml).unwrap();
    assert_eq!(out, "calc,in_sql,derived,from_with\n0,0,0,0\n", "{out}");

    let named = toml.replace(
        "SUM(d) + SUM(u)",
        "random() AS r, r + 1 AS s, SUM(d) + SUM(u)",
    );
    let e = try_run(&d, &named).unwrap_err();
    assert!(e.contains("calculate it in a query in brackets"), "{e}");
}
