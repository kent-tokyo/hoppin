//! Import and run the pipelines in `fixtures/hop/parity` and compare their
//! output with what Apache Hop 2.20 wrote for the same files. Each `x.hpl`
//! has Hop's own output next to it as `x.csv`; neither Java nor Hop is needed.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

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

/// Hop's Memory Group By returns its groups in the order of a Java
/// `HashMap`, which means nothing: those rows alone are compared as a set.
/// Every other pipeline is compared row by row.
fn any_order(pipeline: &str) -> bool {
    pipeline.contains("<type>MemoryGroupBy</type>") && !pipeline.contains("<type>SortRows</type>")
}

/// Header and rows, read as CSV: a comma, quote or line break inside quotes
/// is part of the value. A value is kept with whether it was quoted, since
/// Hop writes an empty text and no value differently.
fn records(text: &str, any_order: bool) -> Vec<Vec<(bool, String)>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let (mut value, mut quoted, mut inside) = (String::new(), false, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if inside {
            if c != '"' {
                value.push(c);
            } else if chars.next_if_eq(&'"').is_some() {
                value.push('"');
            } else {
                inside = false;
            }
            continue;
        }
        match c {
            '"' if value.is_empty() && !quoted => (quoted, inside) = (true, true),
            ',' => {
                row.push((std::mem::take(&mut quoted), std::mem::take(&mut value)));
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                row.push((std::mem::take(&mut quoted), std::mem::take(&mut value)));
                rows.push(std::mem::take(&mut row));
            }
            c => value.push(c),
        }
    }
    if quoted || !value.is_empty() || !row.is_empty() {
        row.push((quoted, value));
        rows.push(row);
    }
    if any_order && rows.len() > 1 {
        rows[1..].sort();
    }
    rows
}

#[test]
fn quoted_values_are_one_value() {
    let rows = records("a,b\n\"x,y\",\"say \"\"hi\"\"\nthere\"\n", false);
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[1],
        [(true, "x,y".into()), (true, "say \"hi\"\nthere".into())]
    );
    assert_ne!(records("a\n\"\"\n", false), records("a\n\n", false));
}

#[test]
fn a_wrong_row_order_is_seen() {
    let (right, wrong) = ("k\na\nb\n", "k\nb\na\n");
    assert_ne!(records(right, false), records(wrong, false));
    assert_eq!(records(right, true), records(wrong, true));
    assert!(!any_order("<type>SortRows</type>"));
}

/// What differs when `name` runs in `work`, if anything.
fn compare(name: &str, fixtures: &Path, work: &Path) -> Option<String> {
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
        return Some(format!("{name}: import failed: {err}"));
    }
    std::fs::create_dir_all(work.join("out")).unwrap();
    let (ok, _, err) = common::hoppin_ok(&["run", toml.to_str().unwrap()]);
    if !ok {
        return Some(format!("{name}: run failed: {err}"));
    }
    // An .xml beside an expected .csv is the pipeline's input.
    if !fixtures.join(format!("{name}.csv")).exists() {
        let expected = xml(&fixtures.join(format!("{name}.xml")));
        let actual = xml(&work.join(format!("out/{name}.xml")));
        if expected != actual {
            return Some(format!("{name}: Hop {expected}\nHoppin {actual}"));
        }
        return None;
    }
    let read = |path: PathBuf| {
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    };
    let set = any_order(&read(hpl.clone()));
    let expected = records(&read(fixtures.join(format!("{name}.csv"))), set);
    let actual = records(&read(work.join(format!("out/{name}.csv"))), set);
    if expected != actual {
        let first = (0..expected.len().max(actual.len()))
            .find(|&i| expected.get(i) != actual.get(i))
            .unwrap_or(0);
        return Some(format!(
            "{name}: line {first}: Hop {:?}, Hoppin {:?}",
            expected.get(first),
            actual.get(first)
        ));
    }

    None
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
    // `jsm_`, `jsn_` and `jsn2_` files run a script, which needs the `javascript` feature.
    names.retain(|n| {
        cfg!(feature = "javascript") || !(n.starts_with("jsm_") || n.starts_with("jsn"))
    });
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

    std::fs::create_dir_all(work.join("out")).unwrap();
    // Each pipeline has files of its own, so they run side by side.
    let next = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(name) = names.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Some(failure) = compare(name, &fixtures, &work) {
                        failures.lock().unwrap().push(failure);
                    }
                }
            });
        }
    });
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    let _ = std::fs::remove_dir_all(&work);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
