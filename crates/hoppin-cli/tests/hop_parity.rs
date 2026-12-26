//! Import and run the pipelines in `fixtures/hop/parity` and compare their
//! output with what Apache Hop 2.20 wrote for the same files. Each `x.hpl`
//! has Hop's own output next to it as `x.csv`; neither Java nor Hop is needed.

mod common;

use std::path::{Path, PathBuf};

/// Pipelines that carry BigNumber values through: Hop writes `3.0` where
/// Hoppin writes `3`, so numbers in these are compared by value.
fn by_value(name: &str) -> bool {
    name.starts_with("fn")
        || name.starts_with("cvNumber")
        || name.starts_with("cvBigNumber")
        || name == "cvsn"
        || name == "roundBigNumber"
}

fn number(cell: &str) -> String {
    let t = cell.trim();
    if t.parse::<f64>().is_err() {
        return cell.to_string();
    }
    let t = if t.contains('.') && !t.contains(['e', 'E']) {
        t.trim_end_matches('0').trim_end_matches('.')
    } else {
        t
    };
    if t == "-0" { "0" } else { t }.to_string()
}

/// XML without the declaration and the space between tags, where only the
/// layout differs.
fn xml(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let body = match text.split_once("?>") {
        Some((_, body)) => body,
        None => &text,
    };
    let mut out = String::new();
    for part in body.split_inclusive('>') {
        let trimmed = part.trim_start();
        out.push_str(if trimmed.starts_with('<') {
            trimmed
        } else {
            part
        });
    }
    out.trim_end().to_string()
}

/// Header and rows. The data has no commas or quotes inside values. Rows are
/// sorted unless the pipeline is about their order.
fn records(path: &Path, name: &str) -> Vec<Vec<String>> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut rows: Vec<Vec<String>> = text
        .lines()
        .map(|line| {
            line.split(',')
                .map(|c| {
                    if by_value(name) {
                        number(c)
                    } else {
                        c.to_string()
                    }
                })
                .collect()
        })
        .collect();
    if !name.starts_with("sort") && rows.len() > 1 {
        rows[1..].sort();
    }
    rows
}

#[test]
fn output_matches_apache_hop() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/parity");
    let work = std::env::temp_dir().join(format!("hoppin-parity-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();

    let mut names: Vec<String> = std::fs::read_dir(&fixtures)
        .unwrap()
        .filter_map(|e| {
            let file = e.unwrap().file_name().into_string().unwrap();
            file.strip_suffix(".hpl").map(str::to_string)
        })
        .collect();
    names.sort();
    assert!(names.len() >= 50, "only {} fixtures", names.len());

    // The files the pipelines read.
    for e in std::fs::read_dir(&fixtures).unwrap() {
        let path = e.unwrap().path();
        if path
            .extension()
            .is_some_and(|x| x == "txt" || x == "json" || x == "xml")
        {
            std::fs::copy(&path, work.join(path.file_name().unwrap())).unwrap();
        }
    }

    let mut failures = Vec::new();
    for name in &names {
        let hpl = work.join(format!("{name}.hpl"));
        std::fs::copy(fixtures.join(format!("{name}.hpl")), &hpl).unwrap();
        let toml = work.join(format!("{name}.hoppin.toml"));
        let (ok, _, err) = common::hoppin_ok(&[
            "hop",
            "import",
            hpl.to_str().unwrap(),
            "--output",
            toml.to_str().unwrap(),
        ]);
        if !ok {
            failures.push(format!("{name}: import failed: {err}"));
            continue;
        }
        std::fs::create_dir_all(work.join("out")).unwrap();
        let (ok, _, err) = common::hoppin_ok(&["run", toml.to_str().unwrap()]);
        if !ok {
            failures.push(format!("{name}: run failed: {err}"));
            continue;
        }
        // An .xml beside an expected .csv is the pipeline's input.
        if !fixtures.join(format!("{name}.csv")).exists() {
            let expected = xml(&fixtures.join(format!("{name}.xml")));
            let actual = xml(&work.join(format!("out/{name}.xml")));
            if expected != actual {
                failures.push(format!("{name}: Hop {expected}\nHoppin {actual}"));
            }
            continue;
        }
        let expected = records(&fixtures.join(format!("{name}.csv")), name);
        let actual = records(&work.join(format!("out/{name}.csv")), name);
        if expected != actual {
            let first = (0..expected.len().max(actual.len()))
                .find(|&i| expected.get(i) != actual.get(i))
                .unwrap_or(0);
            failures.push(format!(
                "{name}: line {first}: Hop {:?}, Hoppin {:?}",
                expected.get(first),
                actual.get(first)
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&work);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
