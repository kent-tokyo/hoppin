//! `hoppin replace`: build the period replace plan and, with `--execute`, run
//! it on Snowflake, then send the webhook notification.

use hoppin_core::locale::ValueFormat;
use hoppin_core::rowfilter::{RowFilter, Rule};
use hoppin_core::sql::ColumnType;
use hoppin_core::unpivot::{Bound, Unpivot};
use hoppin_engine::snowflake_stage::{S3Stage, StageLocation};
use std::path::Path;
use std::time::Instant;

use hoppin_core::notify::{JobReport, JobStatus};
use std::io::{BufRead, BufReader, Read};

use hoppin_core::fingerprint::Sha256Hasher;
use hoppin_csv::{CsvOptions, CsvReader, Row};
use hoppin_excel::{Cell, ExcelOptions, ExcelReader};
use hoppin_snowflake::{
    RowSource, RunOptions, SnowflakeConfig, StageFiles, connect, is_unchanged, run_plan_typed,
};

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
    let result = execute(&p, &p.files, &mut LoadDiagnostics::default());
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
pub(crate) struct Outcome {
    pub(crate) rows: u64,
    /// `--skip-unchanged` found the same load already in place.
    pub(crate) unchanged: bool,
}

#[derive(Default)]
pub(crate) struct LoadDiagnostics {
    pub rejected_rows: Option<u64>,
    pub failed_plan_step: Option<usize>,
}

/// Connect and run the plan.
pub(crate) fn execute(
    p: &Prepared,
    input: &[String],
    diagnostics: &mut LoadDiagnostics,
) -> Result<Outcome, String> {
    let Some(plan) = &p.plan else {
        println!("{}", p.text.trim_end());
        return Ok(Outcome::default());
    };
    if p.skip_unchanged && p.files.is_empty() {
        return Err("--skip-unchanged needs source files to compare".into());
    }
    for f in &p.files {
        if !is_loadable(f) {
            return Err(format!(
                "{f}: not a file type replace can load (CSV / TSV / TXT, plain or .gz, or a spreadsheet)"
            ));
        }
    }
    let config =
        SnowflakeConfig::from_connection(p.connection.as_deref()).map_err(|e| e.to_string())?;
    let mut source = CsvFiles::new(input.to_vec(), p.columns.clone())
        .with_original_paths(input, &p.files)
        .with_source_names(p.sources.clone())
        .with_added(p.added.clone())
        .with_excel_options(p.excel.clone())
        .with_csv_options(p.csv.clone())
        .with_row_filter(p.row_filter.clone())
        .with_unpivot(p.unpivot.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the async runtime: {e}"))?;
    runtime.block_on(async {
        let connect_started = Instant::now();
        let session = connect(&config)
            .await
            .map_err(|e| format!("cannot connect to Snowflake: {e}"))?;
        let connect_ns = connect_started.elapsed().as_nanos();
        let mut session = hoppin_snowflake::exec::TimedExecutor::new(session);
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
        hoppin_snowflake::check_target_columns(&mut session, &p.table, source.columns()).await?;
        let (data_types, types) = typed_columns(&mut session, p, source.columns()).await?;
        if let Some(stage) = &p.stage {
            check_stage_url(&mut session, stage).await?;
        }
        let mut stage = p.stage.as_ref().map(|s| S3Stage::new(&s.stage, &s.url));
        let files = stage.as_mut().map(|s| s as &mut dyn StageFiles);
        let preflight = std::mem::take(&mut session.timings);
        let plan_started = Instant::now();
        let mut typed_source = TypedRows {
            files: &mut source,
            types,
            format: p.csv.format,
        };
        let mut timed_source = TimedRowSource {
            inner: &mut typed_source,
            enabled: p.profile,
            read_ns: 0,
        };
        let result = run_plan_typed(
            &mut session,
            plan,
            &mut timed_source,
            RunOptions::default(),
            files,
            data_types.as_deref(),
        )
        .await;
        let read_ns = timed_source.read_ns;
        if p.profile {
            let timings = &session.timings;
            let profile = serde_json::json!({"unit": "nanoseconds", "connect": connect_ns,
                "plan_wall": plan_started.elapsed().as_nanos(),
                "preflight_sql": preflight.query_ns + preflight.statement_ns + preflight.copy_ns,
                "copy_calls": timings.copy_ns,
                "query_calls": timings.query_ns, "other_sql_calls": timings.statement_ns,
                "sql_call_count": timings.calls, "source_read_calls": read_ns,
                "upload_wait": stage.as_ref().map(|s| s.wait_ns),
                "upload_worker_calls": stage.as_ref().map(|s| s.upload_ns),
                "compression_worker_calls": stage.as_ref().map(|s| s.compression_ns),
                "uploaded_compressed_bytes": stage.as_ref().map(|s| s.bytes),
                "upload_files": stage.as_ref().map(|s| s.files),
                "success": result.is_ok()});
            let text = serde_json::to_string_pretty(&profile).map_err(|e| e.to_string())?;
            eprintln!("{text}");
            if let Some(path) = &p.profile_output
                && let Err(error) = std::fs::write(path, format!("{text}\n"))
            {
                eprintln!("warning: cannot write profile {path}: {error}");
            }
        }
        diagnostics.rejected_rows = Some(source.rejected);
        result
            .map(|r| {
                if let Some(s) = source.row_filter().summary() {
                    println!("{s}");
                }
                if let Some(s) = source.unpivot_summary() {
                    println!("{s}");
                }
                crate::db_load::print_comparisons(&r.comparisons);
                Outcome {
                    rows: r.rows,
                    unchanged: false,
                }
            })
            .map_err(|e| {
                diagnostics.failed_plan_step = Some(e.step);
                e.to_string()
            })
    })
}

/// The target's column types. Without them (the executor cannot list rows)
/// values are sent as read, which is refused when a number or date format
/// was given.
async fn typed_columns<E: hoppin_snowflake::Executor>(
    session: &mut E,
    p: &Prepared,
    columns: &[String],
) -> Result<(Option<Vec<String>>, Vec<ColumnType>), String> {
    let info = hoppin_snowflake::values::columns_info(session, &p.table, columns).await?;
    let (data_types, types): (Option<Vec<String>>, Option<Vec<ColumnType>>) = match info {
        Some(info) => {
            let (names, types) = info.into_iter().unzip();
            (Some(names), Some(types))
        }
        None => (None, None),
    };
    let format = !p.csv.format.is_default();
    let mut types = match types {
        Some(types) => types,
        None if format => {
            return Err(format!(
                "--decimal / --date-order / --locale ({}) need the column types of {}, \
                 which could not be read",
                p.csv.format, p.table
            ));
        }
        None => vec![ColumnType::Other; columns.len()],
    };
    // A total of a text column still has to read `1.234,56` as a number.
    if format && let Some(plan) = &p.plan {
        for step in &plan.steps {
            if let hoppin_snowflake::Step::ExpectSourceTotal { column, .. } = step
                && let Some(i) = columns.iter().position(|c| c == column)
                && types[i] == ColumnType::Other
            {
                types[i] = ColumnType::Decimal {
                    precision: None,
                    scale: None,
                };
            }
        }
    }
    Ok((data_types, types))
}

/// `--stage-url` must be where the stage points, or the files would be
/// uploaded somewhere Snowflake does not read. Checked before anything is
/// written; a stage name this check cannot read is left to `COPY INTO`.
async fn check_stage_url<E: hoppin_snowflake::Executor>(
    session: &mut E,
    stage: &crate::replace_plan::StageTarget,
) -> Result<(), String> {
    match StageLocation::parse(&stage.stage, &stage.url) {
        Ok(location) => location.check(session).await,
        Err(why) => {
            eprintln!("warning: the stage URL is not checked before the load: {why}");
            Ok(())
        }
    }
}

/// Source rows fitted to the target's column types, so that Snowflake cannot
/// round or truncate a value unnoticed.
struct TypedRows<'a> {
    files: &'a mut CsvFiles,
    types: Vec<ColumnType>,
    format: ValueFormat,
}

impl RowSource for TypedRows<'_> {
    fn columns(&self) -> &[String] {
        self.files.columns()
    }
    fn source_hashes(&self) -> Option<Vec<String>> {
        self.files.source_hashes()
    }
    fn next_row(&mut self) -> Result<Option<Vec<Option<String>>>, String> {
        let Some(mut row) = self.files.next_row()? else {
            return Ok(None);
        };
        // Spreadsheet cells come as plain numbers and ISO dates.
        let format = if self.files.reading_spreadsheet() {
            ValueFormat::default()
        } else {
            self.format
        };
        for (i, (value, ty)) in row.iter_mut().zip(&self.types).enumerate() {
            let Some(text) = value else { continue };
            match hoppin_snowflake::values::fit_text(*ty, &format, text) {
                Ok(fitted) => *value = Some(fitted),
                Err(why) => {
                    self.files.rejected += 1;
                    let column = &self.files.columns()[i];
                    return Err(match self.files.position() {
                        Some((file, line)) => {
                            format!("{file} row {line}, column {column}: {why}")
                        }
                        None => format!("column {column}: {why}"),
                    });
                }
            }
        }
        Ok(Some(row))
    }
}

/// Times row retrieval only when profiling is enabled. It includes decoding,
/// parsing, input hashing, and any source-side transformations.
struct TimedRowSource<'a, S> {
    inner: &'a mut S,
    enabled: bool,
    read_ns: u128,
}

impl<S: RowSource> RowSource for TimedRowSource<'_, S> {
    fn columns(&self) -> &[String] {
        self.inner.columns()
    }
    fn source_hashes(&self) -> Option<Vec<String>> {
        self.inner.source_hashes()
    }
    fn next_row(&mut self) -> Result<Option<Vec<Option<String>>>, String> {
        if !self.enabled {
            return self.inner.next_row();
        }
        let started = Instant::now();
        let result = self.inner.next_row();
        self.read_ns += started.elapsed().as_nanos();
        result
    }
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
    original_paths: std::collections::BTreeMap<String, String>,
    rejected: u64,
    /// File columns (header names) to read.
    read: Vec<String>,
    /// Target names of the `read` columns.
    targets: Vec<String>,
    /// `targets`, then the added columns: what each row holds.
    columns: Vec<String>,
    /// Columns added to every row (`--add-column`).
    added: Vec<crate::load_columns::Resolved>,
    current: Option<Current>,
    /// SHA-256 of each finished file, in order.
    hashes: Vec<String>,
    excel: ExcelOptions,
    csv: CsvOptions,
    /// File and row (CSV line, sheet row) of the last row returned.
    last: Option<(String, u64)>,
    /// Rows to leave out (`--skip-rows`, `--skip-total-rows`).
    filter: RowFilter,
    /// Column of each filter rule in the current file.
    filter_pos: Vec<Option<usize>>,
    /// Month columns turned into rows (`--unpivot`).
    unpivot: Option<Unpivot>,
    /// `unpivot` matched to the current file's header.
    bound: Option<Bound>,
    /// Rows from an unpivoted record not returned yet.
    pending: std::collections::VecDeque<Vec<Option<String>>>,
    /// Empty values left out by the unpivot.
    unpivot_empty: u64,
    /// Columns of other periods left out by the unpivot, per file.
    unpivot_left_out: Vec<String>,
}

/// The file being read.
enum Current {
    Csv {
        path: String,
        physical: String,
        reader: Box<CsvReader>,
        index: Vec<usize>,
        hasher: SharedHasher,
    },
    /// Spreadsheets are read by `hoppin-excel` (which opens the file
    /// itself), so their hash is computed separately.
    Excel {
        path: String,
        reader: Box<ExcelReader>,
        index: Vec<usize>,
        hash: String,
    },
}

/// How replace reads its source files. Changing this changes the load
/// fingerprint (`--skip-unchanged`), so a file read differently is reloaded.
pub fn read_options() -> CsvOptions {
    CsvOptions {
        header: hoppin_csv::HeaderMode::Yes,
        ..CsvOptions::default()
    }
}

/// How the files are read, as text, for the load fingerprint: the CSV
/// settings and the Excel settings (sheet, header rows, ...; a password is
/// never included).
pub fn read_options_label(
    csv: &CsvOptions,
    excel: &ExcelOptions,
    skip: &[Rule],
    unpivot: Option<&Unpivot>,
) -> String {
    let mut s = format!("csv {csv:?}; excel {excel:?}");
    if !skip.is_empty() {
        s.push_str(&format!("; skip {skip:?}"));
    }
    if let Some(u) = unpivot {
        s.push_str(&format!("; unpivot {u:?}"));
    }
    s
}

/// Files `replace` can load: CSV / TSV / TXT (plain or gzip) and
/// spreadsheets (.xlsx, .xlsm, .xlsb, .xls, .ods, ...).
pub fn is_loadable(path: &str) -> bool {
    is_csv(path) || crate::excel_cmd::is_excel_name(path)
}

/// Hash of the bytes read so far, and how many there were.
/// Shared with the reader's decoding thread.
type SharedHasher = std::sync::Arc<std::sync::Mutex<Option<(Sha256Hasher, u64)>>>;

/// Passes bytes through and hashes them (the raw file, before gzip).
struct HashingReader<R> {
    inner: R,
    hasher: SharedHasher,
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if let Some((h, len)) = self
            .hasher
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
        {
            h.update(&buf[..n]);
            *len += n as u64;
        }
        Ok(n)
    }
}

/// Open a CSV / TSV file, plain or gzip (by content, like `inspect`),
/// hashing the file's bytes as they are read.
fn open_hashed(path: &str, options: &CsvOptions) -> std::io::Result<(CsvReader, SharedHasher)> {
    let hasher: SharedHasher =
        std::sync::Arc::new(std::sync::Mutex::new(Some((Sha256Hasher::new(), 0))));
    let raw = HashingReader {
        inner: std::fs::File::open(path)?,
        hasher: hasher.clone(),
    };
    let mut buffered = BufReader::new(raw);
    let gzip = buffered.fill_buf()?.starts_with(&[0x1F, 0x8B]);
    let reader = if gzip {
        CsvReader::from_reader_threaded(
            flate2::bufread::MultiGzDecoder::new(buffered),
            options.clone(),
        )?
    } else {
        CsvReader::from_reader_threaded(buffered, options.clone())?
    };
    Ok((reader, hasher))
}

impl CsvFiles {
    pub fn new(files: Vec<String>, columns: Vec<String>) -> CsvFiles {
        CsvFiles {
            files: files.into_iter(),
            original_paths: Default::default(),
            rejected: 0,
            read: columns.clone(),
            targets: columns.clone(),
            columns,
            added: Vec::new(),
            current: None,
            hashes: Vec::new(),
            excel: crate::excel_cmd::default_options(),
            csv: read_options(),
            last: None,
            filter: RowFilter::default(),
            filter_pos: Vec::new(),
            unpivot: None,
            bound: None,
            pending: std::collections::VecDeque::new(),
            unpivot_empty: 0,
            unpivot_left_out: Vec::new(),
        }
    }

    /// Keep source provenance and path-derived columns when reading a snapshot.
    pub(crate) fn with_original_paths(mut self, paths: &[String], originals: &[String]) -> Self {
        self.original_paths = paths
            .iter()
            .zip(originals)
            .filter(|(path, original)| path != original)
            .map(|(path, original)| (path.clone(), original.clone()))
            .collect();
        self
    }

    /// Turn columns into rows while reading (`--unpivot`).
    pub fn with_unpivot(mut self, unpivot: Option<Unpivot>) -> CsvFiles {
        self.unpivot = unpivot;
        self
    }

    /// What the unpivot left out (empty values, columns of other periods).
    pub fn unpivot_summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.unpivot_empty > 0 {
            parts.push(format!(
                "{} empty value{} not loaded (--unpivot-keep-empty loads them as NULL)",
                self.unpivot_empty,
                if self.unpivot_empty == 1 { "" } else { "s" }
            ));
        }
        if !self.unpivot_left_out.is_empty() {
            parts.push(format!(
                "columns of periods not being loaded left out: {}",
                self.unpivot_left_out.join("; ")
            ));
        }
        (!parts.is_empty()).then(|| format!("unpivot: {}", parts.join("; ")))
    }

    /// The header used to find the columns to load: the file's, or the
    /// one after unpivoting.
    fn bind_header(&mut self, path: &str, headers: &[String]) -> Result<Vec<usize>, String> {
        self.filter_pos = self.filter.bind(path, headers)?;
        self.bound = match &self.unpivot {
            Some(u) => Some(u.bind(path, headers)?),
            None => None,
        };
        if let Some(b) = &self.bound
            && !b.left_out.is_empty()
        {
            self.unpivot_left_out
                .push(format!("{path} ({})", b.left_out.join(", ")));
        }
        let header = self.bound.as_ref().map_or(headers, |b| b.header.as_slice());
        crate::load_columns::column_index(path, header, &self.read)
    }

    /// Unpivot a whole record into `pending`, keeping the loaded columns.
    fn push_unpivoted(
        &mut self,
        full: &[Option<String>],
        index: &[usize],
        extra: &[Option<String>],
    ) {
        let (Some(u), Some(b)) = (&self.unpivot, &self.bound) else {
            return;
        };
        let (rows, empty) = u.expand(b, full);
        self.unpivot_empty += empty;
        for r in rows {
            self.pending.push_back(
                index
                    .iter()
                    .map(|&i| r[i].clone())
                    .chain(extra.iter().cloned())
                    .collect(),
            );
        }
    }

    /// Rows to leave out while reading.
    pub fn with_row_filter(mut self, filter: RowFilter) -> CsvFiles {
        self.filter = filter;
        self
    }

    /// The row filter, with the rows it skipped so far.
    pub fn row_filter(&self) -> &RowFilter {
        &self.filter
    }

    /// Read the columns from file columns with other names
    /// (`--columns sales_no=売上番号`): one header name per column given to
    /// `new`, in the same order.
    pub fn with_source_names(mut self, sources: Vec<String>) -> CsvFiles {
        assert_eq!(sources.len(), self.targets.len(), "one source per column");
        self.read = sources;
        self
    }

    /// Columns added after the file's columns to every row (`--add-column`).
    pub fn with_added(mut self, added: Vec<crate::load_columns::Resolved>) -> CsvFiles {
        self.columns = self
            .targets
            .iter()
            .cloned()
            .chain(added.iter().map(|a| a.name.clone()))
            .collect();
        self.added = added;
        self
    }

    /// How to read CSV / TSV files (`--encoding`, `--null`).
    /// Whether the current row comes from a spreadsheet (whose numbers and
    /// dates are already plain), not from a CSV / TSV file.
    pub fn reading_spreadsheet(&self) -> bool {
        matches!(self.current, Some(Current::Excel { .. }))
    }

    pub fn with_csv_options(mut self, csv: CsvOptions) -> CsvFiles {
        self.csv = csv;
        self
    }

    /// File and row of the last row returned by `next_row`.
    pub fn position(&self) -> Option<(&str, u64)> {
        self.last.as_ref().map(|(f, r)| (f.as_str(), *r))
    }

    pub(crate) fn rejected_rows(&self) -> u64 {
        self.rejected
    }

    /// How to read spreadsheet files (`--sheet`, `--header-row`, ...).
    pub fn with_excel_options(mut self, excel: ExcelOptions) -> CsvFiles {
        self.excel = excel;
        // A code such as `001234` stored as a number keeps the zeros Excel
        // shows. Numeric columns read it as the same number.
        self.excel.zero_padded_text = true;
        self
    }

    fn open_next(&mut self) -> Result<bool, String> {
        let Some(physical) = self.files.next() else {
            return Ok(false);
        };
        let path = self
            .original_paths
            .get(&physical)
            .cloned()
            .unwrap_or_else(|| physical.clone());
        if crate::excel_cmd::is_excel_name(&physical) {
            let hash = crate::replace_plan::sha256_file(Path::new(&physical))
                .map_err(|e| format!("{path}: {e}"))?;
            let reader = ExcelReader::open(&physical, self.excel.clone())
                .map_err(|e| format!("{path}: {e}"))?;
            let index = self.bind_header(&path, reader.headers())?;
            self.current = Some(Current::Excel {
                path,
                reader: Box::new(reader),
                index,
                hash,
            });
        } else {
            let (reader, hasher) =
                open_hashed(&physical, &self.csv).map_err(|e| format!("{path}: {e}"))?;
            let index = self.bind_header(&path, reader.headers())?;
            self.current = Some(Current::Csv {
                path,
                physical,
                reader: Box::new(reader),
                index,
                hasher,
            });
        }
        Ok(true)
    }
}

/// A spreadsheet cell as loaded: `None` for empty, an error cell stops the
/// load with its row and column.
fn excel_value(
    path: &str,
    row: u32,
    header: &str,
    cell: Option<&Cell>,
) -> Result<Option<String>, String> {
    Ok(match cell {
        None => None,
        Some(Cell::Error(e)) => {
            return Err(format!(
                "{path} row {row} column {header}: the cell holds the Excel error {e}"
            ));
        }
        Some(c) if c.is_null() => None,
        // A date cell (midnight) as `YYYY-MM-DD`, which a DATE column and a
        // TIMESTAMP column both accept.
        Some(Cell::Timestamp(t)) if hoppin_excel::cell::is_midnight(t) => Some(t.date.to_string()),
        Some(c) => Some(c.to_text()),
    })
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
            if let Some(r) = self.pending.pop_front() {
                return Ok(Some(r));
            }
            if self.current.is_none() && !self.open_next()? {
                return Ok(None);
            }
            match self.current.as_mut().expect("opened above") {
                Current::Csv {
                    path,
                    physical,
                    reader,
                    index,
                    hasher,
                } => match reader.next() {
                    None => {
                        let hasher = hasher.clone();
                        let path = path.clone();
                        let physical = physical.clone();
                        self.current = None;
                        // The reader is at the end, so its decoding thread
                        // has read (and hashed) the whole file.
                        let (h, len) = hasher
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .take()
                            .expect("hashed once");
                        let hash =
                            finish_hash(&physical, h, len).map_err(|e| format!("{path}: {e}"))?;
                        self.hashes.push(hash);
                    }
                    Some(Err(e)) => return Err(format!("{path}: {e}")),
                    Some(Ok(Row::Bad(bad))) => {
                        self.rejected += 1;
                        return Err(format!("{path} line {}: {}", bad.line, bad.reason));
                    }
                    Some(Ok(Row::Good(rec))) => {
                        let options = reader.options();
                        if !self.filter.is_empty() {
                            let all: Vec<Option<&str>> = rec
                                .fields
                                .iter()
                                .map(|v| (!options.is_null(v)).then_some(v.as_str()))
                                .collect();
                            if self.filter.check(&self.filter_pos, &all, path, rec.line) {
                                continue;
                            }
                        }
                        self.last = Some((path.clone(), rec.line));
                        if self.unpivot.is_some() {
                            let full: Vec<Option<String>> = rec
                                .fields
                                .iter()
                                .map(|v| (!options.is_null(v)).then(|| v.to_string()))
                                .collect();
                            let index = index.clone();
                            let extra: Vec<Option<String>> = self
                                .added
                                .iter()
                                .map(|a| a.value.for_file(path, None))
                                .collect();
                            self.push_unpivoted(&full, &index, &extra);
                            continue;
                        }
                        let mut row: Vec<Option<String>> = index
                            .iter()
                            .map(|&i| {
                                let v = rec.fields.get(i).map(String::as_str).unwrap_or("");
                                (!options.is_null(v)).then(|| v.to_string())
                            })
                            .collect();
                        row.extend(self.added.iter().map(|a| a.value.for_file(path, None)));
                        return Ok(Some(row));
                    }
                },
                Current::Excel {
                    path,
                    reader,
                    index,
                    hash,
                } => match reader.next_row().map_err(|e| format!("{path}: {e}"))? {
                    None => {
                        self.hashes.push(std::mem::take(hash));
                        self.current = None;
                    }
                    Some(row) => {
                        if !self.filter.is_empty() {
                            let texts: Vec<Option<String>> = row
                                .cells
                                .iter()
                                .map(|c| match c {
                                    Cell::Error(_) => None,
                                    c if c.is_null() => None,
                                    c => Some(c.to_text()),
                                })
                                .collect();
                            let all: Vec<Option<&str>> =
                                texts.iter().map(Option::as_deref).collect();
                            if self
                                .filter
                                .check(&self.filter_pos, &all, path, row.row as u64)
                            {
                                continue;
                            }
                        }
                        let headers = reader.headers();
                        let sheet = reader.info().sheet.as_str();
                        let extra: Vec<Option<String>> = self
                            .added
                            .iter()
                            .map(|a| a.value.for_file(path, Some(sheet)))
                            .collect();
                        self.last = Some((path.clone(), row.row as u64));
                        if self.unpivot.is_some() {
                            let full = (0..headers.len())
                                .map(|i| excel_value(path, row.row, &headers[i], row.cells.get(i)))
                                .collect::<Result<Vec<_>, _>>()
                                .inspect_err(|_| self.rejected += 1)?;
                            let index = index.clone();
                            self.push_unpivoted(&full, &index, &extra);
                            continue;
                        }
                        let mut values = index
                            .iter()
                            .map(|&i| excel_value(path, row.row, &headers[i], row.cells.get(i)))
                            .collect::<Result<Vec<_>, _>>()
                            .inspect_err(|_| self.rejected += 1)?;
                        values.extend(extra);
                        return Ok(Some(values));
                    }
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timed_row_source_preserves_rows_and_hashes() {
        let mut rows = hoppin_snowflake::VecSource::new(
            vec!["name".into()],
            vec![vec![Some("日本語".into())]],
        );
        let mut source = TimedRowSource {
            inner: &mut rows,
            enabled: true,
            read_ns: 0,
        };
        assert_eq!(source.columns(), &["name"]);
        assert_eq!(
            source.next_row().unwrap(),
            Some(vec![Some("日本語".into())])
        );
        assert_eq!(source.next_row().unwrap(), None);
        assert_eq!(source.source_hashes(), None);
    }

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

    fn excel_fixture(dir: &Path, fixture: &str, name: &str) -> String {
        let src = format!(
            "{}/../../fixtures/excel/{fixture}",
            env!("CARGO_MANIFEST_DIR")
        );
        let dst = dir.join(name);
        std::fs::copy(src, &dst).unwrap();
        dst.to_string_lossy().into_owned()
    }

    #[test]
    fn reads_excel_and_csv_files_together() {
        let d = tempdir("excel");
        let x = excel_fixture(&d, "ja_basic.xlsx", "売上明細表_202611.xlsx");
        let c = write(
            &d,
            "売上明細表_202612.csv",
            "日付,金額,得意先\n2026-12-01,10,株式会社CSV\n".as_bytes(),
        );
        let mut src = CsvFiles::new(
            vec![x.clone(), c],
            vec!["日付".into(), "得意先".into(), "金額".into()],
        );
        let mut rows = Vec::new();
        while let Some(r) = src.next_row().unwrap() {
            rows.push(r);
        }
        assert_eq!(rows.len(), 6, "{rows:?}");
        assert_eq!(
            rows[0],
            vec![
                Some("2026-11-01".into()),
                Some("株式会社テスト1".into()),
                Some("1000.5".into())
            ]
        );
        assert_eq!(rows[5][1].as_deref(), Some("株式会社CSV"));
        let hashes = src.source_hashes().unwrap();
        assert_eq!(
            hashes[0],
            crate::replace_plan::sha256_file(Path::new(&x)).unwrap()
        );
    }

    #[test]
    fn added_columns_follow_the_file_columns() {
        let d = tempdir("added");
        let x = excel_fixture(&d, "ja_basic.xlsx", "売上明細表_202611.xlsx");
        let c = write(
            &d,
            "売上明細表_202612.csv",
            "日付,金額\n2026-12-01,10\n".as_bytes(),
        );
        let added = vec![
            crate::load_columns::parse("LOADED_AT=text:2026-12-17 07:30:05").unwrap(),
            crate::load_columns::parse("SRC=file").unwrap(),
            crate::load_columns::parse("SHEET=sheet").unwrap(),
        ];
        let added = crate::load_columns::resolve(&added, chrono::Utc::now(), None, "id");
        let mut src =
            CsvFiles::new(vec![x, c], vec!["日付".into(), "金額".into()]).with_added(added);
        assert_eq!(src.columns(), ["日付", "金額", "LOADED_AT", "SRC", "SHEET"]);
        let mut rows = Vec::new();
        while let Some(r) = src.next_row().unwrap() {
            rows.push(r);
        }
        assert_eq!(rows.len(), 6, "{rows:?}");
        let first = &rows[0];
        assert_eq!(first[2].as_deref(), Some("2026-12-17 07:30:05"));
        assert_eq!(first[3].as_deref(), Some("売上明細表_202611.xlsx"));
        assert!(first[4].is_some(), "sheet name: {first:?}");
        let last = &rows[5];
        assert_eq!(
            last,
            &vec![
                Some("2026-12-01".into()),
                Some("10".into()),
                Some("2026-12-17 07:30:05".into()),
                Some("売上明細表_202612.csv".into()),
                None,
            ]
        );
    }

    #[test]
    fn loads_keep_the_leading_zeros_excel_shows() {
        let d = tempdir("zero-padded");
        let x = excel_fixture(&d, "zero_padded.xlsx", "codes.xlsx");
        let cols = vec!["コード".to_string(), "数量".to_string()];
        let mut src =
            CsvFiles::new(vec![x], cols).with_excel_options(crate::excel_cmd::default_options());
        let mut rows = Vec::new();
        while let Some(row) = src.next_row().unwrap() {
            rows.push(row.into_iter().map(Option::unwrap).collect::<Vec<_>>());
        }
        assert_eq!(rows, [["000012", "3"], ["000345", "40"], ["1234567", "5"]]);
    }

    #[test]
    fn excel_options_pick_the_header_row() {
        let d = tempdir("excel-layout");
        let x = excel_fixture(&d, "report_layout.xlsx", "売上明細表_202611.xlsx");
        let cols = vec!["伝票番号".to_string(), "金額（税込）".to_string()];
        let mut opts = crate::excel_cmd::default_options();
        opts.header = "4".parse().unwrap();
        let mut src = CsvFiles::new(vec![x.clone()], cols.clone()).with_excel_options(opts);
        let first = src.next_row().unwrap().unwrap();
        assert!(first.iter().all(Option::is_some), "{first:?}");
        // The same columns are not found when the header row is wrong.
        let mut opts = crate::excel_cmd::default_options();
        opts.header = "1".parse().unwrap();
        let mut wrong = CsvFiles::new(vec![x], cols).with_excel_options(opts);
        assert!(
            wrong
                .next_row()
                .unwrap_err()
                .contains("not found in the header")
        );
    }

    #[test]
    fn excel_options_are_parsed_and_part_of_the_fingerprint() {
        let base: Vec<String> = [
            "--table",
            "DB.S.売上",
            "--date-column",
            "日付",
            "--columns",
            "日付,金額",
            "--period",
            "202611",
            "売上明細表_202611.xlsx",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let p = prepare(&base).unwrap();
        let mut with_sheet = base.clone();
        with_sheet.extend(["--sheet", "売上明細", "--header-row", "1"].map(String::from));
        let q = prepare(&with_sheet).unwrap();
        assert_eq!(
            q.excel.sheet,
            Some(hoppin_excel::SheetRef::Name("売上明細".into()))
        );
        let ro = |p: &Prepared| p.inputs.as_ref().unwrap().meta.read_options.clone();
        assert_ne!(ro(&p), ro(&q));
        let mut bad = base.clone();
        bad.extend(["--header-row", "0"].map(String::from));
        assert!(prepare(&bad).is_err());
    }

    #[test]
    fn loadable_files() {
        assert!(is_loadable("a/売上_202611.xlsx"));
        assert!(is_loadable("a/売上_202611.XLSB"));
        assert!(is_loadable("a/売上_202611.xls"));
        assert!(is_loadable("a/売上_202611.csv.gz"));
        assert!(!is_loadable("a/売上_202611.pdf"));
    }

    #[test]
    fn csv_names() {
        assert!(is_csv("a/売上_202611.CSV"));
        assert!(is_csv("a/売上_202611.csv.gz"));
        assert!(is_csv("a/売上_202611.TSV.GZ"));
        assert!(!is_csv("売上_202611.gz"));
        assert!(!is_csv("売上_202611.xlsx"));
    }

    #[test]
    fn skip_rows_leave_out_total_lines_in_csv_and_excel() {
        let d = tempdir("skip-rows");
        let c = write(
            &d,
            "売上_202611.csv",
            "売上番号,年月,店舗,金額\n1,202611,本店,100\n,202611,【小計】,100\n\
             2,202611,返品センター,-5\n,,合計,95\n"
                .as_bytes(),
        );
        let filter = RowFilter::new(vec![
            Rule::Totals,
            Rule::parse("店舗=返品センター").unwrap(),
        ]);
        let mut src =
            CsvFiles::new(vec![c], vec!["年月".into(), "金額".into()]).with_row_filter(filter);
        let mut rows = Vec::new();
        while let Some(r) = src.next_row().unwrap() {
            rows.push(r);
        }
        assert_eq!(rows, vec![vec![Some("202611".into()), Some("100".into())]]);
        let summary = src.row_filter().summary().unwrap();
        assert!(summary.starts_with("skipped 3 rows: "), "{summary}");
        assert!(
            summary.contains("row 3 (total row (【小計】))"),
            "{summary}"
        );
        assert!(summary.contains("row 4 (店舗=返品センター)"), "{summary}");

        // The report layout fixture ends with a 合計 line under the data.
        let x = excel_fixture(&d, "report_layout.xlsx", "売上明細表_202611.xlsx");
        let mut opts = crate::excel_cmd::default_options();
        opts.header = "4".parse().unwrap();
        let cols = vec!["伝票番号".to_string(), "金額（税込）".to_string()];
        let mut src = CsvFiles::new(vec![x], cols)
            .with_excel_options(opts)
            .with_row_filter(RowFilter::new(vec![Rule::Totals]));
        let mut ids = Vec::new();
        while let Some(r) = src.next_row().unwrap() {
            ids.push(r[0].clone());
        }
        assert!(!ids.contains(&Some("合計".into())), "{ids:?}");
        assert!(ids.contains(&Some("0003".into())), "{ids:?}");
        assert_eq!(src.row_filter().skipped, 1);
    }

    #[test]
    fn unpivot_month_columns_after_skipping_totals() {
        let d = tempdir("unpivot");
        let c = write(
            &d,
            "推移_202611.csv",
            "店舗,2026年10月,2026年11月\n本店,110,120\n新宿,,220\n合計,110,340\n".as_bytes(),
        );
        let mut u = Unpivot::parse("2026年10月..2026年11月", Some("対象月,金額")).unwrap();
        u.labels = hoppin_core::unpivot::LabelFormat::YearMonth;
        let mut src = CsvFiles::new(vec![c], vec!["対象月".into(), "店舗".into(), "金額".into()])
            .with_row_filter(RowFilter::new(vec![Rule::Totals]))
            .with_unpivot(Some(u));
        let mut rows = Vec::new();
        while let Some(r) = src.next_row().unwrap() {
            rows.push(r);
        }
        let s = |v: &[&str]| v.iter().map(|x| Some(x.to_string())).collect::<Vec<_>>();
        assert_eq!(
            rows,
            vec![
                s(&["202610", "本店", "110"]),
                s(&["202611", "本店", "120"]),
                s(&["202611", "新宿", "220"]),
            ]
        );
        assert_eq!(src.row_filter().skipped, 1);
        assert!(src.unpivot_summary().unwrap().contains("1 empty value"));
    }
}
