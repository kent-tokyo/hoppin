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
#[path = "../tests/unit/unit_tests_tests.rs"]
mod tests;
