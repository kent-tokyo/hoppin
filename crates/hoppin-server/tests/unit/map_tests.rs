use super::*;

fn write(base: &Path, name: &str, text: &str) {
    let path = base.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Sales from a CSV into a staging table, on into a report, and a file the
/// report writes that a third pipeline reads with a pattern.
fn folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    write(
        base,
        "load.hoppin.toml",
        r#"name = "load"
[[steps]]
name = "in"
type = "data-grid"
columns = ["amount"]
rows = [["1"]]
[[steps]]
name = "rename"
type = "rename"
columns = { amount = "total" }
[[steps]]
name = "out"
type = "db-output"
url = "postgres://bob:hunter2@db/sales"
table = "STAGING"
"#,
    );
    write(
        base,
        "report.hoppin.toml",
        r#"name = "report"
[[steps]]
name = "read"
type = "db-input"
url = "postgres://bob:hunter2@db/sales"
table = "staging"
[[steps]]
name = "write"
type = "csv-output"
file = "out/report-2026.csv"
"#,
    );
    write(
        base,
        "send.hoppin.toml",
        r#"name = "send"
[[steps]]
name = "files"
type = "csv-input"
file = "out/report-*.csv"
[[steps]]
name = "copy"
type = "csv-output"
file = "sent.csv"
"#,
    );
    write(
        base,
        "nightly.hoppin.toml",
        r#"name = "nightly"
[[actions]]
name = "a"
type = "pipeline"
file = "load.hoppin.toml"
[[actions]]
name = "b"
type = "pipeline"
file = "missing.hoppin.toml"
[[actions]]
name = "c"
type = "pipeline"
file = "${WHICH}.toml"
"#,
    );
    dir
}

fn node<'m>(m: &'m Map, label: &str) -> &'m Node {
    m.nodes
        .iter()
        .find(|n| n.label == label)
        .unwrap_or_else(|| panic!("no node {label}: {:?}", m.nodes))
}

fn has(m: &Map, from: &str, to: &str, kind: &str) -> bool {
    let (from, to) = (&node(m, from).id, &node(m, to).id);
    m.edges
        .iter()
        .any(|e| e.from == *from && e.to == *to && e.kind == kind)
}

#[test]
fn data_and_calls_are_linked_without_running_anything() {
    let dir = folder();
    let m = build(dir.path(), false, &[]);
    assert!(has(&m, "load", "staging", "append"), "{:?}", m.edges);
    assert!(has(&m, "staging", "report", "read"), "{:?}", m.edges);
    assert!(has(&m, "report", "report-2026.csv", "write"));
    assert!(has(&m, "report-2026.csv", "report-*.csv", "match"));
    assert!(has(&m, "report-*.csv", "send", "read"));
    assert!(has(&m, "nightly", "load", "call"));
    assert_eq!(node(&m, "load").steps, ["out"]);
    let lost: Vec<&str> = m.unknown.iter().map(|u| u.name.as_str()).collect();
    assert!(lost.contains(&"missing.hoppin.toml"), "{lost:?}");
    // The password is nowhere.
    assert!(!serde_json::to_string(&m).unwrap().contains("hunter2"));
    assert!(!dir.path().join("out").exists());
}

#[test]
fn a_column_is_followed_into_the_pipeline_that_wrote_it() {
    let dir = folder();
    let t = trace(
        dir.path(),
        false,
        ColumnRequest {
            path: "report.hoppin.toml".into(),
            step: "write".into(),
            column: "total".into(),
        },
    );
    let paths: Vec<_> = t.segments.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(paths, ["report.hoppin.toml", "load.hoppin.toml"]);
    assert_eq!(t.segments[0].sources[0].writers[0].step, "out");
    let origin = &t.segments[1].nodes;
    assert!(
        origin
            .iter()
            .any(|n| n.step == "in" && n.column == "amount" && n.status == "source"),
        "{origin:?}"
    );
}

#[test]
fn a_thousand_definitions_are_mapped_quickly() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..1000 {
        write(
            dir.path(),
            &format!("p{i}.hoppin.toml"),
            &format!(
                "name = \"p{i}\"\n[[steps]]\nname = \"in\"\ntype = \"csv-input\"\n\
                 file = \"d{i}.csv\"\n[[steps]]\nname = \"out\"\ntype = \"csv-output\"\n\
                 file = \"d{}.csv\"\n",
                i + 1
            ),
        );
    }
    let started = std::time::Instant::now();
    let m = build(dir.path(), false, &[]);
    assert_eq!(m.nodes.len(), 1000 + 1001);
    assert_eq!(m.edges.len(), 2000);
    // Debug builds are much slower than released ones.
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
}
