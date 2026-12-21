//! The local files a pipeline, workflow or test definition reads or writes,
//! so that `hoppin mcp` can check them against `--root` before it runs
//! anything. Follows the pipelines, workflows and tests a definition runs.
//!
//! `${NAME}` is filled in as the run would: `--param` values, then the
//! environment, then the `--env-file` values, then the definition's
//! defaults. A value that depends on the rows (a `run-each` parameter from
//! a column) cannot be known in advance and is reported as unresolved.

use std::path::{Path, PathBuf};

use hoppin_engine::definition::{self, StepKind, resolve_path, substitute};
use hoppin_engine::workflow::{self, ActionKind};
use hoppin_engine::{remote, unit_test};

/// How deep definitions may run one another before the walk stops.
const MAX_DEPTH: usize = 16;

#[derive(Debug, Default)]
pub struct Refs {
    /// Every local file or folder named (absolute; `*` and `?` patterns kept).
    pub paths: Vec<PathBuf>,
    /// Paths whose value is not known before the run.
    pub unresolved: Vec<String>,
    /// `shell` actions ("file: action `name`").
    pub shell: Vec<String>,
    seen: Vec<(PathBuf, Vec<(String, String)>)>,
}

#[derive(Clone)]
struct Scope<'a> {
    /// Given values (first match wins): --param, a parent's values.
    given: Vec<(String, String)>,
    env_file: &'a [(String, String)],
    /// The definition's own defaults.
    defaults: Vec<(String, String)>,
}

impl Scope<'_> {
    fn get(&self, name: &str, depth: usize) -> Option<String> {
        if let Some((_, v)) = self.given.iter().find(|(k, _)| k == name) {
            return Some(v.clone());
        }
        if let Ok(v) = std::env::var(name) {
            return Some(v);
        }
        if let Some((_, v)) = self.env_file.iter().rev().find(|(k, _)| k == name) {
            return Some(v.clone());
        }
        let d = self.defaults.iter().find(|(k, _)| k == name)?;
        if depth > 8 {
            return Some(d.1.clone());
        }
        substitute(&d.1, &|n: &str| self.get(n, depth + 1)).ok()
    }

    fn fill(&self, s: &str) -> Result<String, Vec<String>> {
        substitute(s, &|n: &str| self.get(n, 0))
    }
}

/// Walks `file` (a pipeline, workflow or test definition).
pub fn walk(file: &Path, params: &[(String, String)], env_file: &[(String, String)]) -> Refs {
    let mut r = Refs::default();
    r.definition(file, params.to_vec(), env_file, 0);
    r
}

fn folder_of(file: &Path) -> PathBuf {
    file.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

impl Refs {
    fn definition(
        &mut self,
        file: &Path,
        given: Vec<(String, String)>,
        env_file: &[(String, String)],
        depth: usize,
    ) {
        if depth > MAX_DEPTH {
            return;
        }
        let key = (
            hoppin_core::paths::canonicalize(file).unwrap_or_else(|_| file.to_path_buf()),
            given.clone(),
        );
        if self.seen.contains(&key) {
            return;
        }
        self.seen.push(key);
        // A file that cannot be read or parsed: the command reports it.
        let Ok(src) = std::fs::read_to_string(file) else {
            return;
        };
        if workflow::is_workflow(&src) {
            if let Ok(def) = workflow::parse(&src) {
                self.workflow(file, &def, given, env_file, depth);
            }
        } else if unit_test::is_test(&src) {
            if let Ok(def) = unit_test::parse(&src) {
                self.test(file, &def, given, env_file, depth);
            }
        } else if let Ok(def) = definition::parse(&src) {
            self.pipeline(file, &def, given, env_file, depth);
        }
    }

    /// Records one path named in `file`.
    fn path(&mut self, raw: &str, base: &Path, scope: &Scope, file: &Path) -> Option<PathBuf> {
        let not_local = |s: &str| {
            remote::Remote::parse(s).is_some()
                || hoppin_engine::download::WebFile::parse(s).is_some()
        };
        if not_local(raw) {
            return None;
        }
        match scope.fill(raw) {
            Ok(s) if not_local(&s) => None,
            Ok(s) if s.is_empty() => None,
            Ok(s) => {
                let p = resolve_path(&s, base);
                self.paths.push(p.clone());
                Some(p)
            }
            Err(missing) => {
                self.unresolved.push(format!(
                    "{}: `{raw}` ({} has no value before the run)",
                    file.display(),
                    missing
                        .iter()
                        .map(|m| format!("${{{m}}}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
                None
            }
        }
    }

    /// `child`'s given values: `values` (filled in here), then the parent's.
    fn child_given(&self, values: &[(String, String)], scope: &Scope) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = values
            .iter()
            .filter_map(|(k, v)| scope.fill(v).ok().map(|v| (k.clone(), v)))
            .collect();
        out.extend(scope.given.iter().cloned());
        out
    }

    fn pipeline(
        &mut self,
        file: &Path,
        def: &definition::PipelineDef,
        given: Vec<(String, String)>,
        env_file: &[(String, String)],
        depth: usize,
    ) {
        let base = folder_of(file);
        let scope = Scope {
            given,
            env_file,
            defaults: def.parameters.clone(),
        };
        for s in &def.steps {
            match &s.kind {
                StepKind::CsvInput { file: f, .. }
                | StepKind::ExcelInput { file: f, .. }
                | StepKind::CsvOutput { file: f, .. }
                | StepKind::ExcelOutput { file: f }
                | StepKind::JsonInput { file: f, .. }
                | StepKind::JsonOutput { file: f, .. }
                | StepKind::XmlOutput { file: f, .. }
                | StepKind::ParquetInput { file: f, .. }
                | StepKind::XmlInput { file: f, .. }
                | StepKind::ParquetOutput { file: f, .. } => {
                    self.path(f, &base, &scope, file);
                }
                StepKind::FileList { folder, .. } => {
                    self.path(folder, &base, &scope, file);
                }
                StepKind::PropertiesInput { file: f, .. } => {
                    self.path(f, &base, &scope, file);
                }
                StepKind::RunEach(o) => {
                    if let Some(child) = self.path(&o.file, &base, &scope, file) {
                        let given = self.child_given(&o.values, &scope);
                        self.definition(&child, given, env_file, depth + 1);
                    }
                }
                _ => {}
            }
        }
    }

    fn workflow(
        &mut self,
        file: &Path,
        def: &workflow::WorkflowDef,
        given: Vec<(String, String)>,
        env_file: &[(String, String)],
        depth: usize,
    ) {
        let base = folder_of(file);
        let mut defaults = Vec::new();
        // Values set by `set-variables` actions count as known.
        for a in &def.actions {
            if let ActionKind::SetVariables { values } = &a.kind {
                defaults.extend(values.iter().cloned());
            }
        }
        defaults.extend(def.parameters.iter().cloned());
        let scope = Scope {
            given,
            env_file,
            defaults,
        };
        for a in &def.actions {
            match &a.kind {
                ActionKind::Pipeline {
                    file: f, params, ..
                }
                | ActionKind::Workflow {
                    file: f, params, ..
                } => {
                    if let Some(child) = self.path(f, &base, &scope, file) {
                        let given = self.child_given(params, &scope);
                        self.definition(&child, given, env_file, depth + 1);
                    }
                }
                ActionKind::Repeat(r) => {
                    if let Some(child) = self.path(&r.file, &base, &scope, file) {
                        let given = self.child_given(&r.params, &scope);
                        self.definition(&child, given, env_file, depth + 1);
                    }
                }
                ActionKind::Sql { file: Some(f), .. }
                | ActionKind::SnowflakeReplaceStaged { file: f, .. } => {
                    self.path(f, &base, &scope, file);
                }
                ActionKind::PublishS3 { file: f, .. }
                | ActionKind::FileExists { file: f, .. }
                | ActionKind::DeleteFiles { files: f, .. }
                | ActionKind::CreateFile { file: f, .. }
                | ActionKind::WriteFile { file: f, .. } => {
                    self.path(f, &base, &scope, file);
                }
                ActionKind::CreateFolder { folder } | ActionKind::DeleteFolder { folder } => {
                    self.path(folder, &base, &scope, file);
                }
                ActionKind::CopyFiles { files, to, .. }
                | ActionKind::MoveFiles { files, to, .. } => {
                    self.path(files, &base, &scope, file);
                    self.path(to, &base, &scope, file);
                }
                ActionKind::CompareFiles { file: f, other } => {
                    self.path(f, &base, &scope, file);
                    self.path(other, &base, &scope, file);
                }
                ActionKind::RunTests { files } => {
                    for f in files {
                        let Some(p) = self.path(f, &base, &scope, file) else {
                            continue;
                        };
                        let mut tests = Vec::new();
                        if crate::test_cmd::collect(&p, &mut tests).is_ok() {
                            for t in tests {
                                self.definition(&t, scope.given.clone(), env_file, depth + 1);
                            }
                        }
                    }
                }
                ActionKind::Shell { .. } => {
                    self.shell
                        .push(format!("{}: action `{}`", file.display(), a.name));
                }
                _ => {}
            }
        }
    }

    fn test(
        &mut self,
        file: &Path,
        def: &unit_test::TestDef,
        given: Vec<(String, String)>,
        env_file: &[(String, String)],
        depth: usize,
    ) {
        let base = folder_of(file);
        // The test's own values count after the given ones.
        let mut values = given;
        values.extend(def.parameters.iter().cloned());
        let scope = Scope {
            given: values,
            env_file,
            defaults: Vec::new(),
        };
        for set in def.expect.iter().chain(&def.input) {
            self.path(&set.file, &base, &scope, file);
        }
        if let Some(p) = self.path(&def.pipeline, &base, &scope, file) {
            self.definition(&p, scope.given.clone(), env_file, depth + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hoppin-refs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        hoppin_core::paths::canonicalize(&d).unwrap()
    }

    #[test]
    fn pipeline_workflow_and_test() {
        let d = tmpdir("walk");
        std::fs::write(
            d.join("p.hoppin.toml"),
            r#"name = "p"
[parameters]
YM = "202611"
[[steps]]
name = "in"
type = "csv-input"
file = "in/sales_${YM}.csv"
[[steps]]
name = "out"
type = "csv-output"
file = "${OUT_DIR:-out}/sales.csv"
[[hops]]
from = "in"
to = "out"
"#,
        )
        .unwrap();
        std::fs::write(
            d.join("wf.hoppin.toml"),
            r#"name = "wf"
[[actions]]
name = "load"
type = "pipeline"
file = "p.hoppin.toml"
params = { YM = "202612" }
[[actions]]
name = "clean"
type = "delete-files"
files = "tmp/*.csv"
[[actions]]
name = "sh"
type = "shell"
command = "echo hi"
[[hops]]
from = "load"
to = "clean"
[[hops]]
from = "clean"
to = "sh"
"#,
        )
        .unwrap();
        std::fs::write(
            d.join("p.test.toml"),
            r#"pipeline = "p.hoppin.toml"
[[expect]]
step = "in"
file = "expected/in.csv"
"#,
        )
        .unwrap();

        let r = walk(&d.join("p.hoppin.toml"), &[], &[]);
        assert_eq!(
            r.paths,
            [d.join("in/sales_202611.csv"), d.join("out/sales.csv")]
        );
        assert!(r.unresolved.is_empty() && r.shell.is_empty());

        let r = walk(&d.join("wf.hoppin.toml"), &[], &[]);
        assert!(
            r.paths.contains(&d.join("in/sales_202612.csv")),
            "{:?}",
            r.paths
        );
        assert!(r.paths.contains(&d.join("tmp/*.csv")));
        assert_eq!(r.shell.len(), 1);

        // An absolute folder on every platform (`/elsewhere` is relative to
        // the drive on Windows).
        let elsewhere = std::env::temp_dir().join("elsewhere");
        let r = walk(
            &d.join("p.test.toml"),
            &[(
                "OUT_DIR".into(),
                elsewhere.to_string_lossy().replace('\\', "/"),
            )],
            &[],
        );
        assert!(r.paths.contains(&d.join("expected/in.csv")));
        assert!(
            r.paths.contains(&elsewhere.join("sales.csv")),
            "{:?}",
            r.paths
        );

        // A value only known at run time.
        std::fs::write(
            d.join("q.hoppin.toml"),
            "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"${HOPPIN_REFS_TEST_FILE}\"\n",
        )
        .unwrap();
        let r = walk(&d.join("q.hoppin.toml"), &[], &[]);
        assert_eq!(r.unresolved.len(), 1, "{:?}", r.unresolved);
        let r = walk(
            &d.join("q.hoppin.toml"),
            &[],
            &[("HOPPIN_REFS_TEST_FILE".into(), "a.csv".into())],
        );
        assert_eq!(r.paths, [d.join("a.csv")]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
