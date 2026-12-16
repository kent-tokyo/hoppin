//! `hoppin replace`: build the period replace plan and, with `--execute`, run
//! it on Snowflake, then send the webhook notification.

use std::path::Path;
use std::time::Instant;

use hoppin_core::notify::{JobReport, JobStatus};
use std::io::{BufRead, BufReader, Read};

use hoppin_core::fingerprint::Sha256Hasher;
use hoppin_csv::{CsvOptions, CsvReader, Row};
use hoppin_snowflake::{RowSource, RunOptions, SnowflakeConfig, connect, is_unchanged, run_plan};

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
        Ok(outcome) => {
            report.rows = Some(outcome.rows);
            report.unchanged = outcome.unchanged;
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

/// What an executed run did.
#[derive(Debug, Default)]
struct Outcome {
    rows: u64,
    /// `--skip-unchanged` found the same load already in place.
    unchanged: bool,
}

/// Connect and run the plan.
fn execute(p: &Prepared) -> Result<Outcome, String> {
    let Some(plan) = &p.plan else {
        println!("{}", p.text.trim_end());
        return Ok(Outcome::default());
    };
    if p.skip_unchanged && p.files.is_empty() {
        return Err("--skip-unchanged needs source files to compare".into());
    }
    for f in &p.files {
        if !is_csv(f) {
            return Err(format!(
                "{f}: only CSV / TSV / TXT files (plain or .gz) can be loaded yet (Excel support is coming in 0.2.0)"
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
        if p.skip_unchanged
            && is_unchanged(&mut session, plan)
                .await
                .map_err(|e| format!("cannot read the load history: {e}"))?
        {
            return Ok(Outcome {
                rows: 0,
                unchanged: true,
            });
        }
        run_plan(&mut session, plan, &mut source, RunOptions::default())
            .await
            .map(|r| Outcome {
                rows: r.rows,
                unchanged: false,
            })
            .map_err(|e| e.to_string())
    })
}

/// CSV / TSV / TXT, plain or gzip (`.csv.gz`).
pub fn is_csv(path: &str) -> bool {
    let lower = path.to_lowercase();
    let name = lower.strip_suffix(".gz").unwrap_or(&lower);
    let ext = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().into_owned());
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
    current: Option<(String, CsvReader, Vec<usize>, SharedHasher)>,
    /// SHA-256 of each finished file, in order.
    hashes: Vec<String>,
}

/// How replace reads its source files. Changing this changes the load
/// fingerprint (`--skip-unchanged`), so a file read differently is reloaded.
pub fn read_options() -> CsvOptions {
    CsvOptions {
        header: hoppin_csv::HeaderMode::Yes,
        ..CsvOptions::default()
    }
}

/// [`read_options`] as text, for the load fingerprint.
pub fn read_options_label() -> String {
    format!("csv {:?}", read_options())
}

/// Hash of the bytes read so far, and how many there were.
type SharedHasher = std::rc::Rc<std::cell::RefCell<Option<(Sha256Hasher, u64)>>>;

/// Passes bytes through and hashes them (the raw file, before gzip).
struct HashingReader<R> {
    inner: R,
    hasher: SharedHasher,
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if let Some((h, len)) = self.hasher.borrow_mut().as_mut() {
            h.update(&buf[..n]);
            *len += n as u64;
        }
        Ok(n)
    }
}

/// Open a CSV / TSV file, plain or gzip (by content, like `inspect`),
/// hashing the file's bytes as they are read.
fn open_hashed(path: &str) -> std::io::Result<(CsvReader, SharedHasher)> {
    let hasher: SharedHasher =
        std::rc::Rc::new(std::cell::RefCell::new(Some((Sha256Hasher::new(), 0))));
    let raw = HashingReader {
        inner: std::fs::File::open(path)?,
        hasher: hasher.clone(),
    };
    let mut buffered = BufReader::new(raw);
    let gzip = buffered.fill_buf()?.starts_with(&[0x1F, 0x8B]);
    let reader = if gzip {
        CsvReader::from_reader(
            flate2::bufread::MultiGzDecoder::new(buffered),
            read_options(),
        )?
    } else {
        CsvReader::from_reader(buffered, read_options())?
    };
    Ok((reader, hasher))
}

impl CsvFiles {
    pub fn new(files: Vec<String>, columns: Vec<String>) -> CsvFiles {
        CsvFiles {
            files: files.into_iter(),
            columns,
            current: None,
            hashes: Vec::new(),
        }
    }

    fn open_next(&mut self) -> Result<bool, String> {
        let Some(path) = self.files.next() else {
            return Ok(false);
        };
        let (reader, hasher) = open_hashed(&path).map_err(|e| format!("{path}: {e}"))?;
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
        self.current = Some((path, reader, index, hasher));
        Ok(true)
    }
}

/// The hash of the whole file. The reader normally consumes every byte; if
/// it stopped short (or the file changed size meanwhile), hash the file
/// again from disk so the result always matches `sha256_file`.
fn finish_hash(path: &str, h: Sha256Hasher, len: u64) -> std::io::Result<String> {
    if std::fs::metadata(path)?.len() == len {
        Ok(h.finish())
    } else {
        crate::replace_plan::sha256_file(Path::new(path))
    }
}

impl RowSource for CsvFiles {
    fn columns(&self) -> &[String] {
        &self.columns
    }

    fn source_hashes(&self) -> Option<Vec<String>> {
        (self.current.is_none() && self.files.len() == 0).then(|| self.hashes.clone())
    }

    fn next_row(&mut self) -> Result<Option<Vec<Option<String>>>, String> {
        loop {
            if self.current.is_none() && !self.open_next()? {
                return Ok(None);
            }
            let (path, reader, index, hasher) = self.current.as_mut().expect("opened above");
            match reader.next() {
                None => {
                    let hasher = hasher.clone();
                    let (path, ..) = self.current.take().expect("opened above");
                    let (h, len) = hasher.borrow_mut().take().expect("hashed once");
                    let hash = finish_hash(&path, h, len).map_err(|e| format!("{path}: {e}"))?;
                    self.hashes.push(hash);
                }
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
    fn history_records_file_hashes() {
        let d = tempdir("hash");
        let f = write(&d, "売上_202611.csv", "年月,金額\n202611,100\n".as_bytes());
        let args: Vec<String> = [
            "--table",
            "DB.S.売上",
            "--month-column",
            "年月",
            "--columns",
            "年月,金額",
            "--period",
            "202611",
            "--skip-unchanged",
            "--execute",
            &f,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let p = prepare(&args).unwrap();
        assert!(p.skip_unchanged);
        let plan = p.plan.unwrap();
        // SHA-256 of the file contents, recorded with the load.
        let hash = "sha256:c15a4411f8ea48345bc5ac6cbb19dac81a0eb8e1362ad9dfee9911c7ddaf1fae";
        assert!(p.text.contains(hash), "{}", p.text);
        let check = plan.unchanged_check.clone().unwrap();
        assert!(check.contains("WHERE fingerprint = 'sha256:"), "{check}");
        // Same contents → same fingerprint; changed contents → different.
        let again = prepare(&args).unwrap().plan.unwrap();
        assert_eq!(again.unchanged_check, plan.unchanged_check);
        write(&d, "売上_202611.csv", "年月,金額\n202611,101\n".as_bytes());
        let changed = prepare(&args).unwrap().plan.unwrap();
        assert_ne!(changed.unchanged_check, plan.unchanged_check);

        // Without --skip-unchanged the files are not read up front: the
        // hashes are computed while loading. Dry runs never read them.
        let no_skip: Vec<String> = args
            .iter()
            .filter(|a| *a != "--skip-unchanged")
            .cloned()
            .collect();
        let p = prepare(&no_skip).unwrap();
        assert!(p.plan.unwrap().unchanged_check.is_none());
        assert!(p.text.contains("computed while loading"), "{}", p.text);
    }

    #[test]
    fn hashes_while_reading_match_a_separate_hash() {
        let d = tempdir("readhash");
        let body = "年月,金額\n202611,100\n202611,200\n";
        let plain = write(&d, "売上_202611.csv", body.as_bytes());
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut gz, body.as_bytes()).unwrap();
        let gz = write(&d, "売上_202612.csv.gz", &gz.finish().unwrap());
        let mut src = CsvFiles::new(
            vec![plain.clone(), gz.clone()],
            vec!["年月".into(), "金額".into()],
        );
        assert_eq!(src.source_hashes(), None);
        let mut n = 0;
        while src.next_row().unwrap().is_some() {
            n += 1;
        }
        assert_eq!(n, 4, "the .gz file is read too");
        let expected: Vec<String> = [&plain, &gz]
            .iter()
            .map(|f| crate::replace_plan::sha256_file(Path::new(f)).unwrap())
            .collect();
        assert_eq!(src.source_hashes(), Some(expected));
    }

    #[test]
    fn excel_is_not_loaded_yet() {
        assert!(is_csv("a/売上_202611.CSV"));
        assert!(is_csv("a/売上_202611.csv.gz"));
        assert!(is_csv("a/売上_202611.TSV.GZ"));
        assert!(!is_csv("売上_202611.gz"));
        assert!(!is_csv("売上_202611.xlsx"));
    }
}
