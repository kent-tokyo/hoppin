//! Apache Hop project settings: `project-config.json`, environment files
//! and relational database connections under `metadata/rdbms/`.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

/// A database connection defined in the project metadata.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Connection {
    pub name: String,
    /// Hop database type (`pluginId`), such as `POSTGRESQL`.
    pub database: String,
    pub file: PathBuf,
}

/// Settings found for a Hop project.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Project {
    /// The folder with `project-config.json` (or the folder analysed).
    pub root: PathBuf,
    /// Whether `project-config.json` was found.
    pub has_config: bool,
    /// Variables from `project-config.json` and environment files.
    pub variables: Vec<String>,
    pub metadata_folder: PathBuf,
    pub connections: Vec<Connection>,
    /// Problems reading the settings (not fatal).
    pub problems: Vec<String>,
}

impl Project {
    /// Finds the project for `path` (a folder or a file): the nearest folder
    /// at or above it with `project-config.json`; otherwise `path` itself.
    pub fn find(path: &Path) -> Project {
        let start = if path.is_file() {
            path.parent().unwrap_or(Path::new(".")).to_path_buf()
        } else {
            path.to_path_buf()
        };
        let mut dir = Some(start.as_path());
        while let Some(d) = dir {
            if d.join("project-config.json").is_file() {
                // `a.hpl` has the parent "": the current folder.
                let d = if d.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    d
                };
                return Project::load(d);
            }
            dir = d.parent();
        }
        let mut p = Project {
            root: start.clone(),
            metadata_folder: start.join("metadata"),
            ..Project::default()
        };
        p.read_connections();
        p
    }

    /// Whether the run configuration `name` is Hop's local engine with
    /// nothing that changes a run: `local`, or one defined so here.
    pub fn runs_locally(&self, name: &str) -> bool {
        if name.eq_ignore_ascii_case("local") {
            return true;
        }
        if name.contains(['/', '\\', '$']) {
            return false;
        }
        let found: Vec<bool> = ["pipeline-run-configuration", "workflow-run-configuration"]
            .iter()
            .filter_map(|kind| {
                let path = self.metadata_folder.join(kind).join(format!("{name}.json"));
                read_json(&path).ok()
            })
            .map(|json| plain_local(&json))
            .collect();
        !found.is_empty() && found.iter().all(|plain| *plain)
    }

    /// Reads `root/project-config.json`.
    pub fn load(root: &Path) -> Project {
        let mut p = Project {
            root: root.to_path_buf(),
            has_config: true,
            metadata_folder: root.join("metadata"),
            ..Project::default()
        };
        let path = root.join("project-config.json");
        match read_json(&path) {
            Ok(json) => {
                if let Some(folder) = json.get("metadataBaseFolder").and_then(Value::as_str) {
                    p.metadata_folder = p.resolve(folder, root);
                }
                p.variables.extend(variable_names(json.get("config")));
            }
            Err(e) => p.problems.push(format!("{}: {e}", path.display())),
        }
        p.read_connections();
        p
    }

    /// Adds the variables of a Hop environment file
    /// (`{"variables": [{"name": ..., "value": ...}]}`).
    pub fn add_environment_file(&mut self, path: &Path) -> Result<(), String> {
        let json = read_json(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let names = variable_names(Some(&json));
        if names.is_empty() && json.get("variables").is_none() {
            return Err(format!(
                "{}: not a Hop environment file (no \"variables\" list)",
                path.display()
            ));
        }
        self.variables.extend(names);
        Ok(())
    }

    /// Replaces `${PROJECT_HOME}` and the current-folder variables in a
    /// path; `None` if other variables remain.
    pub fn resolve_path(&self, value: &str, current_folder: &Path) -> Option<PathBuf> {
        let p = self.resolve(value, current_folder);
        (!p.to_string_lossy().contains("${")).then_some(p)
    }

    fn resolve(&self, value: &str, current_folder: &Path) -> PathBuf {
        let root = std::path::absolute(&self.root).unwrap_or_else(|_| self.root.clone());
        let mut v = value.replace("${PROJECT_HOME}", &root.to_string_lossy());
        for name in [
            "${Internal.Entry.Current.Folder}",
            "${Internal.Pipeline.Filename.Directory}",
            "${Internal.Workflow.Filename.Directory}",
        ] {
            v = v.replace(name, &current_folder.to_string_lossy());
        }
        if !cfg!(windows) {
            // Paths written on Windows (`${PROJECT_HOME}\\sales.hpl`).
            v = v.replace('\\', "/");
        }
        let p = PathBuf::from(v);
        if p.is_relative() {
            current_folder.join(p)
        } else {
            p
        }
    }

    fn read_connections(&mut self) {
        let dir = self.metadata_folder.join("rdbms");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        files.sort();
        for file in files {
            match read_json(&file) {
                Ok(json) => {
                    let name = json
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| file.file_stem().map(|s| s.to_string_lossy().into_owned()))
                        .unwrap_or_default();
                    let database = json
                        .get("rdbms")
                        .and_then(Value::as_object)
                        .and_then(|o| o.iter().next())
                        .map(|(key, v)| {
                            v.get("pluginId")
                                .and_then(Value::as_str)
                                .unwrap_or(key)
                                .to_string()
                        })
                        .unwrap_or_default();
                    // A generic connection is what its JDBC URL says.
                    let database = match manual_url(&json) {
                        Some((id, _)) if database == "GENERIC" => id.to_string(),
                        _ => database,
                    };
                    self.connections.push(Connection {
                        name,
                        database,
                        file,
                    });
                }
                Err(e) => self.problems.push(format!("{}: {e}", file.display())),
            }
        }
    }
}

/// The database type and `host:port/database` of a connection's manual JDBC
/// URL (which Hop uses instead of the host fields). Only the PostgreSQL,
/// MySQL and MariaDB forms are read; URL options are dropped.
pub(crate) fn manual_url(connection: &Value) -> Option<(&'static str, String)> {
    let url = connection
        .get("rdbms")?
        .as_object()?
        .values()
        .next()?
        .get("manualUrl")?
        .as_str()?;
    let (kind, rest) = url.trim().strip_prefix("jdbc:")?.split_once("://")?;
    let id = match kind {
        "postgresql" => "POSTGRESQL",
        "mysql" => "MYSQL",
        "mariadb" => "MARIADB",
        _ => return None,
    };
    let rest = rest.split(['?', ';']).next()?;
    (!rest.is_empty()).then(|| (id, rest.to_string()))
}

fn plain_local(json: &Value) -> bool {
    let engine = json
        .get("engineRunConfiguration")
        .and_then(Value::as_object);
    let Some(local) = engine.filter(|e| e.len() == 1).and_then(|e| e.get("Local")) else {
        return false;
    };
    let off = |k: &str| !local.get(k).and_then(Value::as_bool).unwrap_or(false);
    off("safe_mode")
        && off("transactional")
        && json
            .get("configurationVariables")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
}

pub(crate) fn read_json(path: &Path) -> Result<Value, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read the file: {e}"))?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    serde_json::from_slice(bytes).map_err(|e| format!("not valid JSON: {e}"))
}

fn variable_names(v: Option<&Value>) -> Vec<String> {
    v.and_then(|v| v.get("variables"))
        .and_then(Value::as_array)
        .map(|vars| {
            vars.iter()
                .filter_map(|v| v.get("name").and_then(Value::as_str))
                .filter(|n| !n.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}
