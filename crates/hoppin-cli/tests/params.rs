//! Parameters passed from workflows to pipelines and child workflows:
//! defaults, `--param`, action `params`, `set-variables`, names a pipeline
//! uses without declaring them, `--env-file`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn hoppin(dir: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .current_dir(dir)
        .env_remove("REGION")
        .env_remove("YM")
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// Writes one row of its values to `out/<YM>_<REGION>.csv`. `REGION` and
/// `SUFFIX` are used but not declared.
const PIPELINE: &str = r#"
[parameters]
YM = "000000"
[[steps]]
name = "row"
type = "data-grid"
columns = ["ym", "region", "suffix"]
rows = [["${YM}", "${REGION}", "${SUFFIX:-none}"]]
[[steps]]
name = "out"
type = "csv-output"
file = "out/${YM}_${REGION}.csv"
"#;

const CHILD: &str = r#"
[parameters]
YM = ""
REGION = "child-default"
[[actions]]
name = "load"
type = "pipeline"
file = "p.toml"
params = { SUFFIX = "from-child", YM = "${YM}c" }
"#;

const WORKFLOW: &str = r#"
[parameters]
YM = "202611"
REGION = "east"
[[actions]]
name = "first"
type = "pipeline"
file = "p.toml"
params = { SUFFIX = "${YM}-x" }
[[actions]]
name = "switch region"
type = "set-variables"
values = { REGION = "west" }
[[actions]]
name = "second"
type = "pipeline"
file = "p.toml"
[[actions]]
name = "child"
type = "workflow"
file = "child.toml"
[[hops]]
from = "first"
to = "switch region"
[[hops]]
from = "switch region"
to = "second"
[[hops]]
from = "second"
to = "child"
"#;

fn setup(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-params-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("p.toml"), PIPELINE).unwrap();
    std::fs::write(dir.join("child.toml"), CHILD).unwrap();
    std::fs::write(dir.join("w.toml"), WORKFLOW).unwrap();
    dir
}

fn read(dir: &Path, f: &str) -> String {
    std::fs::read_to_string(dir.join("out").join(f))
        .unwrap_or_else(|e| panic!("{f}: {e}"))
        .lines()
        .nth(1)
        .unwrap()
        .to_string()
}

#[test]
fn workflow_values_reach_pipelines_and_children() {
    let dir = setup("flow");
    let (code, out, err) = hoppin(&dir, &["run", "w.toml"]);
    assert_eq!(code, Some(0), "{out}{err}");
    // Defaults, and an action parameter built from them.
    assert_eq!(read(&dir, "202611_east.csv"), "202611,east,202611-x");
    // set-variables reaches a name the pipeline uses without declaring it;
    // SUFFIX was only given to the first run.
    assert_eq!(read(&dir, "202611_west.csv"), "202611,west,none");
    // The child workflow gets YM (it declares it) and REGION (it declares
    // it too, so the parent's current value wins over its default).
    assert_eq!(read(&dir, "202611c_west.csv"), "202611c,west,from-child");
    assert_eq!(std::fs::read_dir(dir.join("out")).unwrap().count(), 3);

    // --param overrides a default all the way down.
    std::fs::remove_dir_all(dir.join("out")).unwrap();
    let (code, out, err) = hoppin(&dir, &["run", "w.toml", "--param", "YM=202612"]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(read(&dir, "202612_east.csv"), "202612,east,202612-x");
    assert_eq!(read(&dir, "202612_west.csv"), "202612,west,none");
    assert_eq!(read(&dir, "202612c_west.csv"), "202612c,west,from-child");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pipeline_alone_env_file_and_mistakes() {
    let dir = setup("alone");
    // Run alone: its default YM; REGION from an env file.
    std::fs::write(dir.join("dev.env"), "REGION=north\n").unwrap();
    let (code, out, err) = hoppin(&dir, &["run", "p.toml", "--env-file", "dev.env"]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(read(&dir, "000000_north.csv"), "000000,north,none");

    // No value for REGION: the message names it and says how to set it.
    let (code, out, err) = hoppin(&dir, &["run", "p.toml"]);
    assert_eq!(code, Some(1), "{out}");
    assert!(err.contains("REGION"), "{err}");

    // A misspelt workflow parameter: did you mean.
    let (code, _, err) = hoppin(&dir, &["run", "w.toml", "--param", "YN=202612"]);
    assert_eq!(code, Some(1));
    assert!(err.contains("did you mean YM?"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `run-each`: the child pipeline runs once per row, with the row's
/// columns, fixed values and the parent's values as its parameters.
#[test]
fn run_each_row() {
    let dir = setup("run-each");
    std::fs::write(
        dir.join("each.toml"),
        r#"
[parameters]
REGION = "north"
[[steps]]
name = "months"
type = "data-grid"
columns = ["月"]
rows = [["202611"], ["202612"]]
[[steps]]
name = "load"
type = "run-each"
file = "p.toml"
params = { YM = "月" }
values = { SUFFIX = "${REGION}-each" }
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&dir, &["run", "each.toml"]);
    assert_eq!(code, Some(0), "{out}{err}");
    for ym in ["202611", "202612"] {
        assert_eq!(
            std::fs::read_to_string(dir.join(format!("out/{ym}_north.csv"))).unwrap(),
            format!("ym,region,suffix\n{ym},north,north-each\n")
        );
    }
    // A child that fails stops the run, naming the row.
    std::fs::write(
        dir.join("bad.toml"),
        "[[steps]]\nname = \"x\"\ntype = \"csv-input\"\nfile = \"missing_${YM}_${SUFFIX}.csv\"\n[[steps]]\nname = \"o\"\ntype = \"csv-output\"\nfile = \"o.csv\"\n",
    )
    .unwrap();
    let each = std::fs::read_to_string(dir.join("each.toml")).unwrap();
    std::fs::write(
        dir.join("each.toml"),
        each.replace("\"p.toml\"", "\"bad.toml\""),
    )
    .unwrap();
    let (code, out, err) = hoppin(&dir, &["run", "each.toml"]);
    assert_ne!(code, Some(0), "{out}");
    assert!(
        err.contains("bad.toml") && err.contains("missing_202611_north-each.csv"),
        "{err}"
    );
    // With result columns every row goes on with the outcome.
    let each = std::fs::read_to_string(dir.join("each.toml")).unwrap();
    std::fs::write(
        dir.join("each.toml"),
        each.replace("values = {", "result = \"ok\"\nerrors = \"n\"\nvalues = {")
            + "[[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"results.csv\"\n",
    )
    .unwrap();
    let (code, out, err) = hoppin(&dir, &["run", "each.toml"]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("results.csv")).unwrap(),
        "月,ok,n\n202611,false,1\n202612,false,1\n"
    );
    // `file-column`: each row names its child; a Hop `.hpl` name runs the
    // `.hoppin.toml` imported next to it.
    std::fs::write(
        dir.join("each.toml"),
        r#"
[[steps]]
name = "which"
type = "data-grid"
columns = ["job", "月"]
rows = [["p.hpl", "202611"], ["${HOPPIN_DIR}/p.toml", "202612"]]
[[steps]]
name = "load"
type = "run-each"
file-column = "job"
params = { YM = "月" }
values = { REGION = "south", SUFFIX = "x" }
"#,
    )
    .unwrap();
    std::fs::copy(dir.join("p.toml"), dir.join("p.hoppin.toml")).unwrap();
    let (code, out, err) = hoppin(&dir, &["run", "each.toml"]);
    assert_eq!(code, Some(0), "{out}{err}");
    for ym in ["202611", "202612"] {
        assert!(dir.join(format!("out/{ym}_south.csv")).exists(), "{ym}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `run-each` with `group`: one run per group, the group's rows go to the
/// child as result rows, and `results` outputs what the child hands back.
#[test]
fn run_each_group_results() {
    let dir = setup("run-each-group");
    std::fs::write(
        dir.join("sum.toml"),
        r#"
[[steps]]
name = "rows"
type = "from-result"
columns = ["key", "qty"]
[[steps]]
name = "num"
type = "cast"
columns = { qty = "integer" }
[[steps]]
name = "sum"
type = "group-by"
group = ["key"]
aggregates = { total = "sum(qty)", n = "count()" }
[[steps]]
name = "back"
type = "to-result"
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("main.toml"),
        r#"
[[steps]]
name = "grid"
type = "data-grid"
columns = ["key", "qty"]
rows = [["a", "1"], ["a", "2"], ["b", "5"], ["c", "1"], ["c", "1"], ["c", "1"]]
[[steps]]
name = "each"
type = "run-each"
file = "sum.toml"
group = ["key"]
results = { key = "string", total = "integer", n = "integer" }
[[steps]]
name = "out"
type = "csv-output"
file = "out/sums.csv"
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&dir, &["run", "main.toml"]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out/sums.csv")).unwrap(),
        "key,total,n\na,3,2\nb,5,1\nc,3,3\n"
    );
    // `group-size`: the input rows go on, each group run once.
    std::fs::write(
        dir.join("main.toml"),
        r#"
[[steps]]
name = "grid"
type = "data-grid"
columns = ["key", "qty"]
rows = [["a", "1"], ["a", "2"], ["b", "5"]]
[[steps]]
name = "each"
type = "run-each"
file = "sum.toml"
group-size = 2
result = "ok"
[[steps]]
name = "out"
type = "csv-output"
file = "out/rows.csv"
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&dir, &["run", "main.toml"]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out/rows.csv")).unwrap(),
        "key,qty,ok\na,1,true\na,2,true\nb,5,true\n"
    );
}
