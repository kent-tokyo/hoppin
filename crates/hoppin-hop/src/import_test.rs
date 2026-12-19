//! Imports Apache Hop pipeline unit tests (`metadata/unit-test/*.json`,
//! with their data sets in `metadata/dataset/*.json` and CSV files in the
//! data sets folder) as Hoppin test files
//! ([`hoppin_engine::unit_test`]).

use std::path::{Component, Path, PathBuf};

use hoppin_engine::unit_test::{DataSet, TestDef};
use serde_json::Value;

use crate::project::{Project, read_json};

pub struct ImportedTest {
    pub test: TestDef,
    pub notes: Vec<String>,
    /// The pipeline the test runs (to import as well).
    pub runs: Vec<PathBuf>,
}

/// The file a test gets: `x.json` → `x.test.toml` next to it.
pub fn test_file_name(json: &Path) -> PathBuf {
    let stem = json
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    json.with_file_name(format!("{stem}.test.toml"))
}

/// Whether `path` looks like a Hop unit test file.
pub fn is_unit_test(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "json")
        && read_json(path).is_ok_and(|j| j.get("golden_data_sets").is_some())
}

/// `to` written relative to the folder `from` (both made absolute).
pub fn relative(from: &Path, to: &Path) -> PathBuf {
    let abs = |p: &Path| -> Vec<String> {
        let p = if p.is_absolute() {
            p.to_path_buf()
        } else {
            std::env::current_dir().unwrap_or_default().join(p)
        };
        // Through symbolic links (macOS: /var is /private/var), so both
        // sides are written the same way.
        // The part that exists is resolved; the rest is kept as written.
        let mut base = p.as_path();
        let mut rest = Vec::new();
        let p = loop {
            if let Ok(c) = hoppin_core::paths::canonicalize(base) {
                break rest.iter().rev().fold(c, |acc: PathBuf, x| acc.join(x));
            }
            match (base.parent(), base.file_name()) {
                (Some(up), Some(name)) => {
                    rest.push(name.to_os_string());
                    base = up;
                }
                _ => break p.clone(),
            }
        };
        let mut out: Vec<String> = Vec::new();
        for c in p.components() {
            match c {
                Component::ParentDir => {
                    out.pop();
                }
                Component::CurDir => {}
                c => out.push(c.as_os_str().to_string_lossy().into_owned()),
            }
        }
        out
    };
    let (a, b) = (abs(from), abs(to));
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut p = PathBuf::new();
    for _ in common..a.len() {
        p.push("..");
    }
    for c in &b[common..] {
        p.push(c);
    }
    p
}

/// Forward slashes, so that the file works on every system.
fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .trim_start_matches('\u{feff}')
}

/// Imports the unit test at `path`.
pub fn import_test(path: &Path) -> Result<ImportedTest, String> {
    let json = read_json(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if json.get("golden_data_sets").is_none() {
        return Err(format!(
            "{} is not a Hop pipeline unit test (no golden_data_sets)",
            path.display()
        ));
    }
    // Absolute, so that the project folder is found as a full path.
    let abs = hoppin_core::paths::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = abs.as_path();
    let project = Project::find(path);
    let here = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut notes = Vec::new();
    // The pipeline: relative to the project (or to basePath).
    let pf = s(&json, "pipeline_filename");
    if pf.is_empty() {
        return Err("the test names no pipeline".into());
    }
    let config = read_json(&project.root.join("project-config.json")).ok();
    // Hop sets HOP_UNIT_TESTS_FOLDER to the project's unit tests base path.
    let tests_folder = config
        .as_ref()
        .and_then(|c| c.get("unitTestsBasePath"))
        .and_then(Value::as_str)
        .unwrap_or("${PROJECT_HOME}")
        .to_string();
    let base = s(&json, "basePath").replace("${HOP_UNIT_TESTS_FOLDER}", &tests_folder);
    let base = base.as_str();
    let base_dir = if base.is_empty() {
        project.root.clone()
    } else {
        project
            .resolve_path(base, &project.root)
            .ok_or_else(|| format!("the base path {base} uses a variable without a value"))?
    };
    let pipeline = project
        .resolve_path(pf, &base_dir)
        .ok_or_else(|| format!("the pipeline {pf} uses a variable without a value"))?;
    let hoppin_pipeline =
        PathBuf::from(crate::import_wf::imported_name(&pipeline.to_string_lossy()));
    // The data sets folder.
    let csv_folder = config
        .as_ref()
        .and_then(|c| c.get("dataSetsCsvFolder"))
        .and_then(Value::as_str)
        .and_then(|f| project.resolve_path(f, &project.root))
        .unwrap_or_else(|| project.root.join("datasets"));
    let data_set = |v: &Value, what: &str| -> Result<DataSet, String> {
        let name = s(v, "data_set_name");
        let meta_path = project
            .metadata_folder
            .join("dataset")
            .join(format!("{name}.json"));
        let meta = read_json(&meta_path)
            .map_err(|e| format!("data set {name}: {}: {e}", meta_path.display()))?;
        let file = s(&meta, "base_filename");
        if file.is_empty() {
            return Err(format!("data set {name} has no CSV file name"));
        }
        let folder = match s(&meta, "folder_name") {
            "" | "${HOP_DATASETS_FOLDER}" => csv_folder.clone(),
            f => project
                .resolve_path(f, &project.root)
                .unwrap_or_else(|| csv_folder.clone()),
        };
        // Hop reads the CSV file by position, in the order of the data set's
        // fields; the header line is skipped. So a field's column in the
        // file is the header name at its position.
        let header = csv_header(&folder.join(file));
        let fields: Vec<&str> = meta
            .get("dataset_fields")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|f| s(f, "field_name"))
            .collect();
        let in_file = |d: &str| -> String {
            match (&header, fields.iter().position(|f| *f == d)) {
                (Some(h), Some(i)) if h.len() == fields.len() => h[i].clone(),
                _ => d.to_string(),
            }
        };
        let mut columns = Vec::new();
        let mut mapped = Vec::new();
        for m in v
            .get("field_mappings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (t, d) = (s(m, "transform_field"), s(m, "data_set_field"));
            if !t.is_empty() {
                mapped.push(d.to_string());
                let f = in_file(d);
                if t != f {
                    columns.push((t.to_string(), f));
                }
            }
        }
        // Fields without a mapping keep their name, but may still sit at
        // another header name in the file.
        for d in &fields {
            if !d.is_empty() && !mapped.iter().any(|m| m == d) {
                let f = in_file(d);
                if *d != f {
                    columns.push((d.to_string(), f));
                }
            }
        }
        // The step column of a data set field.
        let step_col = |d: &str| -> String {
            let f = in_file(d);
            columns
                .iter()
                .find(|(_, c)| *c == f)
                .map_or(f, |(t, _)| t.clone())
        };
        let order: Vec<String> = v
            .get("field_order")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|d| d.trim().trim_start_matches('\u{feff}'))
            .filter(|d| !d.is_empty())
            .map(&step_col)
            .collect();
        // Formats of the data set's fields, by step column (numbers with
        // separators, the order of day and month).
        let formats: Vec<(String, String)> = meta
            .get("dataset_fields")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|f| {
                let (name, format) = (s(f, "field_name"), s(f, "field_format"));
                // Numbers shown with a limited number of decimals.
                let decimals = matches!(f.get("field_type").and_then(Value::as_i64), Some(1 | 6))
                    && format.contains('.');
                let useful = format.contains(',')
                    || decimals
                    || (format.contains('d') && format.contains('M'));
                (useful && !name.is_empty()).then(|| (step_col(name), format.to_string()))
            })
            .collect();
        // Number fields (Hop types 1 Number, 5 Integer, 6 BigNumber): Hop
        // compares them as numbers, so " 70" from a text file is 70. Text
        // fields (2 String): an empty field is NULL or empty text.
        let types: Vec<(String, String)> = meta
            .get("dataset_fields")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|f| {
                let ty = match f.get("field_type").and_then(Value::as_i64) {
                    Some(1 | 5 | 6) => "number",
                    // String: Hop writes NULL and empty text alike.
                    Some(2) => "text",
                    _ => return None,
                };
                let name = s(f, "field_name");
                (!name.is_empty()).then(|| (step_col(name), ty.to_string()))
            })
            .collect();
        let step = s(v, "transform_name");
        if step.is_empty() {
            return Err(format!("{what} {name} names no transform"));
        }
        Ok(DataSet {
            step: step.to_string(),
            file: slash(&relative(here, &folder.join(file))),
            columns,
            order,
            compare: Default::default(),
            formats,
            types,
        })
    };
    let mut expect = Vec::new();
    for g in json
        .get("golden_data_sets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        expect.push(data_set(g, "golden data set")?);
    }
    // Hop checks a golden data set at the transform of that name; when the
    // pipeline has none, the data set is never checked. Leave it out too.
    if let Ok(f) = crate::model::HopFile::read(&pipeline) {
        expect.retain(|d| {
            let there = f.steps.iter().any(|st| st.name == d.step);
            if !there {
                notes.push(format!(
                    "the golden data set for `{}` is left out: the pipeline has no transform of that name, so Hop never checks it",
                    d.step
                ));
            }
            there
        });
    }
    if expect.is_empty() {
        return Err("the test has no golden data set, so it checks nothing".into());
    }
    let mut input = Vec::new();
    for g in json
        .get("input_data_sets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let mut d = data_set(g, "input data set")?;
        d.order.clear();
        input.push(d);
    }
    let parameters: Vec<(String, String)> = json
        .get("variableValues")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|v| !s(v, "key").is_empty())
        .map(|v| (s(v, "key").to_string(), s(v, "value").to_string()))
        .collect();
    if json
        .get("database_replacements")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
    {
        notes.push(
            "database replacements are not carried over; the pipeline uses its own connections"
                .into(),
        );
    }
    if json
        .get("trans_test_tweaks")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
    {
        return Err("the test removes or bypasses transforms (tweaks); not supported yet".into());
    }
    let name = match s(&json, "name") {
        "" => path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        n => n.to_string(),
    };
    Ok(ImportedTest {
        test: TestDef {
            name,
            pipeline: slash(&relative(here, &hoppin_pipeline)),
            parameters,
            expect,
            input,
        },
        notes,
        runs: vec![pipeline],
    })
}

/// The column names on the first line of a CSV file, if it can be read.
pub(crate) fn csv_header(path: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(path).ok()?;
    let line = text.lines().next()?.trim_start_matches('\u{feff}');
    let mut names = Vec::new();
    let (mut cur, mut quoted) = (String::new(), false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => names.push(std::mem::take(&mut cur).trim().to_string()),
            _ => cur.push(c),
        }
    }
    names.push(cur.trim().to_string());
    Some(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hop reads data set files by position: the header names are only
    /// used to find each field's column.
    #[test]
    fn csv_header_names() {
        let f = std::env::temp_dir().join(format!("hoppin-header-{}.csv", std::process::id()));
        std::fs::write(&f, "\u{feff}id, \"a,b\" ,\"q\"\"x\"\n1,2,3\n").unwrap();
        assert_eq!(csv_header(&f).unwrap(), ["id", "a,b", "q\"x"]);
        std::fs::remove_file(&f).ok();
        assert!(csv_header(Path::new("/no/such/file.csv")).is_none());
    }

    #[test]
    fn relative_paths() {
        assert_eq!(
            relative(
                Path::new("/p/metadata/unit-test"),
                Path::new("/p/datasets/a.csv")
            ),
            PathBuf::from("../../datasets/a.csv")
        );
        assert_eq!(
            relative(Path::new("/p"), Path::new("/p/./x/../a.hpl")),
            PathBuf::from("a.hpl")
        );
    }

    /// One side through a symbolic link (macOS's /var is /private/var).
    #[cfg(unix)]
    #[test]
    fn relative_through_a_link() {
        let real = std::env::temp_dir().join(format!("hoppin-rel-{}", std::process::id()));
        let link = real.with_extension("link");
        std::fs::create_dir_all(real.join("data")).unwrap();
        std::fs::create_dir_all(real.join("p")).unwrap();
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(
            relative(&link.join("p"), &real.join("data/a.csv")),
            PathBuf::from("../data/a.csv")
        );
        std::fs::remove_file(&link).ok();
        std::fs::remove_dir_all(&real).ok();
    }
}
