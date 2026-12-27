//! Period replace ("洗い替え") review: the web form's request, the dry run
//! it produces and the equivalent command line.
//!
//! The planning itself lives in the `hoppin` command line package; it is
//! passed in as a [`Planner`] so this crate does not depend on it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Runs `hoppin replace-plan` with these arguments (without the
/// subcommand) and returns what it decided.
pub type Planner = Arc<dyn Fn(&[String]) -> Result<PlanView, String> + Send + Sync>;

/// Runs the load of `hoppin replace --execute` with these arguments, only if
/// its plan still has the digest that was reviewed.
pub type Runner = Arc<dyn Fn(&[String], &str) -> Result<RunView, RunError> + Send + Sync>;

/// What a load did.
#[derive(Debug, Clone, Serialize)]
pub struct RunView {
    pub rows: u64,
    /// The same load was already in place; nothing was written.
    pub unchanged: bool,
    pub load_id: String,
}

/// Why a load did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// The files or the plan are not the ones that were reviewed.
    Changed,
    Failed(String),
}

/// What a dry run decided, for the confirmation screen.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PlanView {
    /// Every selected month, oldest first.
    pub months: Vec<MonthRow>,
    pub run_month: String,
    /// Files excluded because their name has no month.
    pub unknown_files: Vec<String>,
    /// The same file given twice, ignored.
    pub duplicate_files: Vec<String>,
    /// SQL run inside one transaction, empty when there is nothing to do.
    pub sql: String,
    /// The full dry-run text, as the command line prints it.
    pub text: String,
    /// Identifies what was reviewed: the arguments, the months and the
    /// content of the files. Empty when there is nothing to do.
    pub digest: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct MonthRow {
    /// `YYYYMM`.
    pub month: String,
    /// `replace` (delete then insert from the files), `skip` (no file,
    /// left as it is) or `delete` (no file, rows deleted).
    pub action: &'static str,
    pub files: Vec<String>,
}

impl PlanView {
    /// Builds the month rows from the plan's decisions.
    pub fn new(
        months: &[String],
        picked: &[(String, String)],
        cleared: &[String],
        run_month: String,
    ) -> PlanView {
        let months = months
            .iter()
            .map(|m| {
                let files: Vec<String> = picked
                    .iter()
                    .filter(|(_, pm)| pm == m)
                    .map(|(f, _)| f.clone())
                    .collect();
                let action = if !files.is_empty() {
                    "replace"
                } else if cleared.contains(m) {
                    "delete"
                } else {
                    "skip"
                };
                MonthRow {
                    month: m.clone(),
                    action,
                    files,
                }
            })
            .collect();
        PlanView {
            months,
            run_month,
            ..PlanView::default()
        }
    }
}

/// The form on the confirmation screen.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ReplaceForm {
    /// Folder with the monthly files.
    pub folder: String,
    /// File name pattern inside `folder`, like `売上明細表_*.csv`.
    pub pattern: String,
    /// `DB.SCHEMA.TABLE`.
    pub table: String,
    /// `month` (a `YYYYMM` text column) or `date`.
    pub period_kind: String,
    pub period_column: String,
    pub columns: Vec<String>,
    pub sum_columns: Vec<String>,
    /// `202611`, `this-month,last-month`, `last-3-months`, `2026` ...
    pub period: String,
    /// `skip` (default), `error` or `delete`.
    pub on_missing: String,
    /// `all` (default) or `error`.
    pub same_month: String,
    pub skip_unrecognized: bool,
    /// `strict` (default), `first`, `last` or `pattern:<name>`.
    pub period_from_name: String,
    /// `YYYYMM`, to try a schedule as if run in another month.
    pub today: String,
    /// Named Snowflake connection (`HOPPIN_SNOWFLAKE_NAME_*`).
    pub connection: String,
}

/// A file matched by the form's folder and pattern.
#[derive(Debug, Clone, Serialize)]
pub struct FoundFile {
    pub name: String,
    pub path: String,
    /// Months found in the name (`YYYYMM`); more than one needs a
    /// `period_from_name` rule.
    pub months: Vec<String>,
    pub bytes: u64,
}

/// Files in `folder` matching `pattern`, sorted by name.
pub fn find_files(folder: &str, pattern: &str) -> Result<Vec<FoundFile>, String> {
    let folder = folder.trim();
    if folder.is_empty() {
        return Err("folder is empty".into());
    }
    let dir = Path::new(folder);
    if !dir.is_dir() {
        return Err(format!("not a folder: {folder}"));
    }
    let pattern = match pattern.trim() {
        "" => "*",
        p => p,
    };
    if pattern.contains(['/', '\\']) {
        return Err("the pattern is a file name, without folders".into());
    }
    let full = dir.join(pattern);
    let mut out: Vec<FoundFile> = glob::glob(&full.to_string_lossy())
        .map_err(|e| format!("invalid pattern `{pattern}`: {e}"))?
        .filter_map(Result::ok)
        .filter(|p| p.is_file())
        .map(|p: PathBuf| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            FoundFile {
                months: hoppin_core::period::months_in_name(&name)
                    .iter()
                    .map(|m| m.key())
                    .collect(),
                bytes: p.metadata().map(|m| m.len()).unwrap_or(0),
                path: p.to_string_lossy().into_owned(),
                name,
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Arguments for `hoppin replace-plan` / `hoppin replace` from the form.
pub fn args(form: &ReplaceForm, files: &[FoundFile]) -> Result<Vec<String>, String> {
    let need = |v: &str, what: &str| {
        if v.trim().is_empty() {
            Err(format!("{what} is required"))
        } else {
            Ok(v.trim().to_string())
        }
    };
    let mut a = vec!["--table".to_string(), need(&form.table, "table")?];
    let col = need(&form.period_column, "period column")?;
    match form.period_kind.as_str() {
        "date" => a.extend(["--date-column".into(), col]),
        "" | "month" => a.extend(["--month-column".into(), col]),
        k => return Err(format!("period kind must be month or date, not `{k}`")),
    }
    let list = |v: &[String]| {
        v.iter()
            .map(|c| c.trim())
            .filter(|c| !c.is_empty())
            .collect::<Vec<_>>()
            .join(",")
    };
    let columns = list(&form.columns);
    if columns.is_empty() {
        return Err("columns are required".into());
    }
    a.extend(["--columns".into(), columns]);
    let sums = list(&form.sum_columns);
    if !sums.is_empty() {
        a.extend(["--sum-columns".into(), sums]);
    }
    a.extend(["--period".into(), need(&form.period, "period")?]);
    for (flag, value, default) in [
        ("--on-missing", &form.on_missing, "skip"),
        ("--same-month", &form.same_month, "all"),
        ("--period-from-name", &form.period_from_name, "strict"),
    ] {
        let v = value.trim();
        if !v.is_empty() && v != default {
            a.extend([flag.to_string(), v.to_string()]);
        }
    }
    if form.skip_unrecognized {
        a.push("--skip-unrecognized".into());
    }
    if !form.today.trim().is_empty() {
        a.extend(["--today".into(), form.today.trim().to_string()]);
    }
    if !form.connection.trim().is_empty() {
        a.extend(["--connection".into(), form.connection.trim().to_string()]);
    }
    if files.is_empty() {
        return Err("no file matches the pattern in this folder".into());
    }
    a.extend(files.iter().map(|f| f.path.clone()));
    Ok(a)
}

/// The command that runs the same plan, quoted for the current OS's shell.
pub fn command_line(args: &[String], execute: bool) -> String {
    let mut parts = vec!["hoppin".to_string(), "replace".to_string()];
    parts.extend(args.iter().map(|a| quote(a)));
    if execute {
        parts.push("--execute".into());
    }
    parts.join(" ")
}

fn quote(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || "-_.,:/=+@".contains(c) || c == '\\');
    if plain {
        return s.to_string();
    }
    if cfg!(windows) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> ReplaceForm {
        ReplaceForm {
            folder: "/data".into(),
            pattern: "売上_*.csv".into(),
            table: "DB.SALES.MONTHLY".into(),
            period_kind: "month".into(),
            period_column: "YM".into(),
            columns: vec!["店舗".into(), " 金額 ".into(), "".into()],
            sum_columns: vec!["金額".into()],
            period: "last-2-months".into(),
            on_missing: "skip".into(),
            same_month: "".into(),
            skip_unrecognized: true,
            period_from_name: "strict".into(),
            today: "".into(),
            connection: "".into(),
        }
    }

    fn file(name: &str) -> FoundFile {
        FoundFile {
            name: name.into(),
            path: format!("/data/{name}"),
            months: vec![],
            bytes: 0,
        }
    }

    #[test]
    fn form_to_args() {
        let a = args(&form(), &[file("売上_202611.csv")]).unwrap();
        assert_eq!(
            a,
            [
                "--table",
                "DB.SALES.MONTHLY",
                "--month-column",
                "YM",
                "--columns",
                "店舗,金額",
                "--sum-columns",
                "金額",
                "--period",
                "last-2-months",
                "--skip-unrecognized",
                "/data/売上_202611.csv"
            ]
        );
        assert!(args(&form(), &[]).is_err());
        let mut f = form();
        f.columns.clear();
        assert!(args(&f, &[file("a.csv")]).is_err());
    }

    #[test]
    fn command_quotes_spaces() {
        let cmd = command_line(&["--table".into(), "/my data/売上 202611.csv".into()], true);
        assert!(cmd.starts_with("hoppin replace --table "));
        assert!(cmd.ends_with(" --execute"));
        assert!(
            cmd.contains("'/my data/売上 202611.csv'")
                || cmd.contains("\"/my data/売上 202611.csv\"")
        );
    }

    #[test]
    fn month_rows() {
        let v = PlanView::new(
            &["202610".into(), "202611".into(), "202612".into()],
            &[("a_202611.csv".into(), "202611".into())],
            &["202612".into()],
            "202612".into(),
        );
        let actions: Vec<_> = v.months.iter().map(|m| m.action).collect();
        assert_eq!(actions, ["skip", "replace", "delete"]);
        assert_eq!(v.months[1].files, ["a_202611.csv"]);
    }

    #[test]
    fn finds_files_with_months() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["売上_202611.csv", "売上_202610.csv", "memo.txt"] {
            std::fs::write(dir.path().join(n), "a\n1\n").unwrap();
        }
        let found = find_files(&dir.path().to_string_lossy(), "売上_*.csv").unwrap();
        let names: Vec<_> = found.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["売上_202610.csv", "売上_202611.csv"]);
        assert_eq!(found[1].months, ["202611"]);
        assert!(find_files(&dir.path().to_string_lossy(), "../*.csv").is_err());
        assert!(find_files("/no/such/folder", "*").is_err());
    }
}
