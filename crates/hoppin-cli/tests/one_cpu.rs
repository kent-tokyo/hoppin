//! A run on several CPUs gives what a run on one CPU gives: the output bytes,
//! the counts and the rejected rows. `taskset` holds the run
//! to one CPU, which turns every parallel path off. Linux only, and nothing is
//! compared on fewer than three CPUs.
#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::Command;

/// Exit code, the JSON report without its times, and the output file.
fn run(dir: &Path, one_cpu: bool) -> (Option<i32>, String, Vec<u8>) {
    let _ = std::fs::remove_file(dir.join("out.csv"));
    let mut command = if one_cpu {
        let mut c = Command::new("taskset");
        c.args(["-c", &first_cpu(), env!("CARGO_BIN_EXE_hoppin")]);
        c
    } else {
        Command::new(env!("CARGO_BIN_EXE_hoppin"))
    };
    let out = command
        .args(["run", "p.toml", "--json"])
        .current_dir(dir)
        .output()
        .unwrap();
    let report: String = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .filter(|line| !line.trim_start().starts_with("\"seconds\""))
        .collect::<Vec<_>>()
        .join("\n");
    let file = std::fs::read(dir.join("out.csv")).unwrap_or_default();
    (out.status.code(), report, file)
}

/// A CPU this process may run on.
fn first_cpu() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let allowed = status
        .lines()
        .find_map(|l| l.strip_prefix("Cpus_allowed_list:"))
        .unwrap();
    allowed.trim().split(['-', ',']).next().unwrap().to_string()
}

/// Runs `pipeline` both ways and returns the exit code and report.
fn same(files: &[(&str, Vec<u8>)], pipeline: &str) -> (Option<i32>, String) {
    let dir = tempfile::tempdir().unwrap();
    for (name, data) in files {
        std::fs::write(dir.path().join(name), data).unwrap();
    }
    std::fs::write(dir.path().join("p.toml"), pipeline).unwrap();
    let one = run(dir.path(), true);
    if std::thread::available_parallelism().map_or(1, |n| n.get()) < 3 {
        return (one.0, one.1);
    }
    // The order in which threads finish differs between runs.
    for _ in 0..3 {
        let many = run(dir.path(), false);
        assert_eq!(many.0, one.0);
        assert_eq!(many.1, one.1);
        assert!(many.2 == one.2, "the output files differ");
    }
    (one.0, one.1)
}

/// More rows than are sorted on one thread.
const ROWS: usize = 120_000;

/// Rows with quoted values, empty values and, every 997th, a bad number.
fn data(bad: impl Fn(usize) -> Option<&'static str>) -> String {
    let mut text = String::from("id,name,amount\n");
    for i in 0..ROWS {
        let name = match i % 7 {
            0 => "\"東京,大阪\"".to_string(),
            1 => "\"say \"\"hi\"\"\nagain\"".to_string(),
            2 => String::new(),
            _ => format!("名前{}", i * 31 % 1009),
        };
        let amount = bad(i).map_or_else(|| (i * 7919 % 1000).to_string(), str::to_string);
        text.push_str(&format!("{i},{name},{amount}\n"));
    }
    text
}

const STEPS: &str = r#"format = 1
[[steps]]
name = "read"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "types"
type = "cast"
columns = { id = "integer", amount = "integer" }
[[steps]]
name = "tax"
type = "calc"
columns = { gross = "amount * 110 / 100", per = "id / (amount - 1000)" }
[[steps]]
name = "keep"
type = "filter"
condition = "amount > 100"
[[steps]]
name = "order"
type = "sort"
columns = ["name", "amount"]
[[steps]]
name = "write"
type = "csv-output"
file = "out.csv"
"#;

#[test]
fn rows_and_rejects_are_the_same() {
    let input = data(|i| (i % 997 == 5).then_some("x")).into_bytes();
    let (code, report) = same(&[("in.csv", input)], STEPS);
    assert_eq!(code, Some(2), "{report}");
}

#[test]
fn without_a_sort_the_order_is_the_inputs() {
    let pipeline = STEPS.replace(
        "[[steps]]\nname = \"order\"\ntype = \"sort\"\ncolumns = [\"name\", \"amount\"]\n",
        "",
    );
    assert_ne!(pipeline, STEPS);
    let (code, report) = same(&[("in.csv", data(|_| None).into_bytes())], &pipeline);
    assert_eq!(code, Some(0), "{report}");
}

#[test]
fn a_row_that_is_not_utf8_is_the_same() {
    // A byte that is not UTF-8, after rows that were already handed on.
    let mut input = data(|_| None).into_bytes();
    let at = input.windows(7).position(|w| w == b"\n60000,").unwrap() + 7;
    input.insert(at, 0xff);
    let (code, report) = same(&[("in.csv", input)], STEPS);
    assert_eq!(code, Some(2), "{report}");
}

#[test]
fn a_row_with_too_many_fields_is_the_same() {
    let mut input = data(|_| None);
    let at = input.find("\n60000,").unwrap() + 1;
    input.insert_str(at, "1,2,3,4,5\n");
    let (code, report) = same(&[("in.csv", input.into_bytes())], STEPS);
    assert_eq!(code, Some(2), "{report}");
}

#[test]
fn fuzzy_matches_are_the_same() {
    let master: String = (0..6_000)
        .map(|i| format!("{i},company {i:05}\n"))
        .collect();
    let asked: String = (0..3_000)
        .map(|i| format!("compony {:05}\n", i * 13 % 6_000))
        .collect();
    let pipeline = r#"format = 1
[[steps]]
name = "asked"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "master"
type = "csv-input"
file = "master.csv"
[[steps]]
name = "match"
type = "fuzzy-lookup"
from = "master"
column = "q"
lookup-column = "name"
algorithm = "levenshtein"
mode = "all"
max = 2
max-matches = 5
score-column = "d"
values = [{ column = "code", name = "code" }]
[[steps]]
name = "write"
type = "csv-output"
file = "out.csv"
[[hops]]
from = "asked"
to = "match"
[[hops]]
from = "master"
to = "match"
[[hops]]
from = "match"
to = "write"
"#;
    let files = [
        ("in.csv", format!("q\n{asked}").into_bytes()),
        ("master.csv", format!("code,name\n{master}").into_bytes()),
    ];
    let (code, report) = same(&files, pipeline);
    assert_eq!(code, Some(0), "{report}");
}
