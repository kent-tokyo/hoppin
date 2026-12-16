//! `hoppin replace`: build the period replace plan and, with `--execute`, run
//! it on Snowflake, then send the webhook notification.

use std::path::Path;
use std::time::Instant;

use hoppin_core::notify::{JobReport, JobStatus};
use hoppin_csv::{CsvOptions, CsvReader, Row};
use hoppin_snowflake::{RowSource, RunOptions, SnowflakeConfig, connect, run_plan};

use crate::replace_plan::{Prepared, prepare};

/// Run the command. Returns the process exit code.
pub fn run(raw: &[String]) -> u8 {
    let p = match prepare(raw) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    if !p.execute {
        print!("{}", p.text);
        if p.plan.is_some() {
            println!("-- dry run: nothing was changed. Add --execute to run it.");
        }
        return 0;
    }
    let job = p
        .job
        .clone()
        .unwrap_or_else(|| format!("replace {}", p.table));
    let started = Instant::now();
    let result = execute(&p);
    let mut report = JobReport::new(
        job,
        if result.is_ok() {
            JobStatus::Success
        } else {
            JobStatus::Failure
        },
    );
    report.target = Some(p.table.clone());
    report.files = p.files.clone();
    report.skipped_periods = p.skipped.clone();
    if let Some(plan) = &p.plan {
        report.load_id = Some(plan.load_id().to_string());
        report.periods = Some(plan.deleted.label());
    }
    report.duration_ms = Some(started.elapsed().as_millis() as u64);
    let code = match &result {
        Ok(rows) => {
            report.rows = Some(*rows);
            println!("{}", report.summary());
            0
        }
        Err(e) => {
            report.error = Some(e.clone());
            eprintln!("error: {e}");
            1
        }
    };
    let deliveries = crate::notify::send(&p.notify, &report);
    crate::notify::report_deliveries(&deliveries);
    code
}

/// Connect and run the plan. Returns the rows loaded.
fn execute(p: &Prepared) -> Result<u64, String> {
    let Some(plan) = &p.plan else {
        println!("{}", p.text.trim_end());
        return Ok(0);
    };
    for f in &p.files {
        if !is_csv(f) {
            return Err(format!(
                "{f}: only CSV / TSV / TXT files can be loaded yet (Excel support is coming in 0.2.0)"
            ));
        }
    }
    let config = SnowflakeConfig::from_env().map_err(|e| e.to_string())?;
    let mut source = CsvFiles::new(p.files.clone(), p.columns.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the async runtime: {e}"))?;
    runtime.block_on(async {
        let mut session = connect(&config)
            .await
            .map_err(|e| format!("cannot connect to Snowflake: {e}"))?;
        run_plan(&mut session, plan, &mut source, RunOptions::default())
            .await
            .map(|r| r.rows)
            .map_err(|e| e.to_string())
    })
}

fn is_csv(path: &str) -> bool {
    let ext = Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    matches!(ext.as_deref(), Some("csv" | "tsv" | "txt"))
}

/// Reads the selected columns from several CSV files in turn.
///
/// Each file must have a header row naming every column to load; the
/// columns are matched by name, so their order in the file does not matter.
/// Any row that can't be read cleanly stops the load.
pub struct CsvFiles {
    files: std::vec::IntoIter<String>,
    columns: Vec<String>,
    current: Option<(String, CsvReader, Vec<usize>)>,
}

impl CsvFiles {
    pub fn new(files: Vec<String>, columns: Vec<String>) -> CsvFiles {
        CsvFiles {
            files: files.into_iter(),
            columns,
            current: None,
        }
    }

    fn open_next(&mut self) -> Result<bool, String> {
        let Some(path) = self.files.next() else {
            return Ok(false);
        };
        let options = CsvOptions {
            header: hoppin_csv::HeaderMode::Yes,
            ..CsvOptions::default()
        };
        let reader = CsvReader::open(&path, options).map_err(|e| format!("{path}: {e}"))?;
        let headers = reader.headers();
        let mut index = Vec::with_capacity(self.columns.len());
        for c in &self.columns {
            match headers.iter().position(|h| h.trim() == c) {
                Some(i) => index.push(i),
                None => {
                    return Err(format!(
                        "{path}: column {c:?} not found in the header ({})",
                        headers.join(", ")
                    ));
                }
            }
        }
        self.current = Some((path, reader, index));
        Ok(true)
    }
}

impl RowSource for CsvFiles {
    fn columns(&self) -> &[String] {
        &self.columns
    }

    fn next_row(&mut self) -> Result<Option<Vec<Option<String>>>, String> {
        loop {
            if self.current.is_none() && !self.open_next()? {
                return Ok(None);
            }
            let (path, reader, index) = self.current.as_mut().expect("opened above");
            match reader.next() {
                None => self.current = None,
                Some(Err(e)) => return Err(format!("{path}: {e}")),
                Some(Ok(Row::Bad(bad))) => {
                    return Err(format!("{path} line {}: {}", bad.line, bad.reason));
                }
                Some(Ok(Row::Good(rec))) => {
                    let options = reader.options();
                    let row = index
                        .iter()
                        .map(|&i| {
                            let v = rec.fields.get(i).map(String::as_str).unwrap_or("");
                            (!options.is_null(v)).then(|| v.to_string())
                        })
                        .collect();
                    return Ok(Some(row));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, body: &[u8]) -> String {
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        p.to_string_lossy().into_owned()
    }

    fn tempdir(tag: &str) -> std::path::PathBuf {
        let d =
            std::env::temp_dir().join(format!("hoppin-replace-exec-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_selected_columns_across_files() {
        let d = tempdir("cols");
        let a = write(
            &d,
            "売上_202610.csv",
            "金額,年月,メモ\n100,202610,x\n,202610,y\n".as_bytes(),
        );
        // Second file: Shift_JIS-free UTF-8 with BOM and a different column order.
        let b = write(
            &d,
            "売上_202611.csv",
            "\u{feff}年月,金額\n202611,300\n".as_bytes(),
        );
        let mut src = CsvFiles::new(vec![a, b], vec!["年月".into(), "金額".into()]);
        let mut rows = Vec::new();
        while let Some(r) = src.next_row().unwrap() {
            rows.push(r);
        }
        assert_eq!(
            rows,
            vec![
                vec![Some("202610".into()), Some("100".into())],
                vec![Some("202610".into()), None],
                vec![Some("202611".into()), Some("300".into())],
            ]
        );
    }

    #[test]
    fn missing_column_and_bad_rows_stop() {
        let d = tempdir("bad");
        let a = write(&d, "売上_202611.csv", "年月\n202611\n".as_bytes());
        let mut src = CsvFiles::new(vec![a], vec!["年月".into(), "金額".into()]);
        assert!(src.next_row().unwrap_err().contains("金額"));

        let b = write(
            &d,
            "x_202611.csv",
            "年月,金額\n202611,1\n202611\n".as_bytes(),
        );
        let mut src = CsvFiles::new(vec![b], vec!["年月".into(), "金額".into()]);
        assert!(src.next_row().unwrap().is_some());
        assert!(src.next_row().unwrap_err().contains("line 3"));
    }

    #[test]
    fn excel_is_not_loaded_yet() {
        assert!(is_csv("a/売上_202611.CSV"));
        assert!(!is_csv("売上_202611.xlsx"));
    }
}
