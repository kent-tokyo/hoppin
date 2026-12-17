//! Pipeline unit tests (`*.test.toml`) in the folder `hoppin serve` was
//! started in: listing them and running one.

use std::path::{Component, Path, PathBuf};

use hoppin_engine::unit_test;
use serde::Serialize;

use crate::secret;

/// One test file found.
#[derive(Debug, Clone, Serialize)]
pub struct TestFile {
    /// Relative to the folder, with `/`.
    pub path: String,
    pub name: String,
    /// The pipeline it tests, as written in the file.
    pub pipeline: String,
    /// The pipeline relative to the folder, when it is inside it.
    pub pipeline_path: Option<String>,
    /// The file could not be read as a test.
    pub problem: Option<String>,
}

/// Answer of `GET /api/tests`.
#[derive(Debug, Serialize)]
pub struct TestList {
    pub folder: String,
    pub tests: Vec<TestFile>,
}

/// Answer of `POST /api/tests/run`.
#[derive(Debug, Serialize)]
pub struct TestResult {
    pub path: String,
    pub name: String,
    pub ok: bool,
    pub failures: Vec<String>,
    pub elapsed_ms: u64,
}

fn relative(base: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(base).ok()?;
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

fn describe(base: &Path, path: &Path) -> Option<TestFile> {
    let rel = relative(base, path)?;
    let text = std::fs::read_to_string(path).ok()?;
    let named = rel.to_ascii_lowercase().ends_with(".test.toml");
    if !named && !unit_test::is_test(&text) {
        return None;
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = file_name
        .strip_suffix(".test.toml")
        .or_else(|| file_name.strip_suffix(".toml"))
        .unwrap_or(&file_name)
        .to_string();
    Some(match unit_test::parse(&text) {
        Ok(t) => {
            let dir = path.parent().unwrap_or(base);
            TestFile {
                pipeline_path: relative(base, &dir.join(&t.pipeline)),
                name: if t.name.is_empty() { stem } else { t.name },
                pipeline: t.pipeline,
                path: rel,
                problem: None,
            }
        }
        Err(e) => TestFile {
            path: rel,
            name: stem,
            pipeline: String::new(),
            pipeline_path: None,
            problem: Some(e),
        },
    })
}

/// Tests under `base`, by path.
pub fn list(base: &Path) -> TestList {
    let mut paths = Vec::new();
    crate::files::candidates_all(base, &mut paths);
    let mut tests: Vec<TestFile> = paths.iter().filter_map(|p| describe(base, p)).collect();
    tests.sort_by(|a, b| a.path.cmp(&b.path));
    TestList {
        folder: base.display().to_string(),
        tests,
    }
}

/// Runs the test `rel` (as listed by [`list`]). `secrets`: passwords typed
/// in the page; kept passwords fill the others. Blocks.
pub fn run(base: &Path, rel: &str, secrets: &[(String, String)]) -> Result<TestResult, String> {
    let p = Path::new(rel);
    if p.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!(
            "{rel}: only tests in the folder hoppin serve was started in can be run"
        ));
    }
    let path: PathBuf = base.join(p);
    if !path.is_file() {
        return Err(format!("{rel}: no such file"));
    }
    let secrets = passwords(&path, secrets);
    let r = unit_test::run_file(&path, &secrets, &[]);
    Ok(TestResult {
        path: rel.to_string(),
        name: r.name,
        ok: r.ok,
        failures: r.failures,
        elapsed_ms: r.elapsed.as_millis() as u64,
    })
}

/// `secrets` plus kept passwords the tested pipeline names.
fn passwords(test: &Path, secrets: &[(String, String)]) -> Vec<(String, String)> {
    let Ok(t) = unit_test::read(test) else {
        return secrets.to_vec();
    };
    let dir = test.parent().unwrap_or(Path::new("."));
    let pipe = dir.join(&t.pipeline);
    let text = std::fs::read_to_string(&pipe).unwrap_or_default();
    let params: Vec<(String, String)> = hoppin_engine::definition::read(&pipe)
        .map(|d| d.parameters)
        .unwrap_or_default();
    let names = secret::wanted_in(&params, std::iter::once(text.as_str()));
    secret::fill_names(names, secrets)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIPE: &str = r#"
name = "合計"

[[steps]]
name = "売上"
type = "csv-input"
file = "売上.csv"

[[steps]]
name = "出力"
type = "csv-output"
file = "out.csv"

[[hops]]
from = "売上"
to = "出力"
"#;

    fn folder() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hoppin-server-tests-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::write(dir.join("合計.toml"), PIPE).unwrap();
        std::fs::write(dir.join("売上.csv"), "店舗,金額\n東京,100\n").unwrap();
        std::fs::write(dir.join("tests/in.csv"), "店舗,金額\n大阪,5\n").unwrap();
        std::fs::write(dir.join("tests/want.csv"), "店舗,金額\n大阪,5\n").unwrap();
        std::fs::write(dir.join("tests/bad.csv"), "店舗,金額\n大阪,6\n").unwrap();
        let test = |want: &str| {
            format!(
                "name = \"大阪\"\npipeline = \"../合計.toml\"\n\n[[input]]\nstep = \"売上\"\nfile = \"in.csv\"\n\n[[expect]]\nstep = \"出力\"\nfile = \"{want}\"\n"
            )
        };
        std::fs::write(dir.join("tests/ok.test.toml"), test("want.csv")).unwrap();
        std::fs::write(dir.join("tests/fail.test.toml"), test("bad.csv")).unwrap();
        std::fs::write(dir.join("tests/broken.test.toml"), "pipeline = 3").unwrap();
        dir
    }

    #[test]
    fn lists_and_runs_tests() {
        let dir = folder();
        let l = list(&dir);
        let paths: Vec<&str> = l.tests.iter().map(|t| t.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "tests/broken.test.toml",
                "tests/fail.test.toml",
                "tests/ok.test.toml"
            ]
        );
        assert!(l.tests[0].problem.is_some());
        assert_eq!(l.tests[2].name, "大阪");
        assert_eq!(l.tests[2].pipeline_path.as_deref(), Some("合計.toml"));

        let ok = run(&dir, "tests/ok.test.toml", &[]).unwrap();
        assert!(ok.ok, "{:?}", ok.failures);
        let bad = run(&dir, "tests/fail.test.toml", &[]).unwrap();
        assert!(!bad.ok);
        assert!(!bad.failures.is_empty());
        assert!(run(&dir, "../x.test.toml", &[]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
