use super::*;
use crate::replace::{LoadMeta, PeriodColumn, ReplaceTarget, plan_replace_period};
use hoppin_core::Period;

/// Records statements; answers checks from a script.
#[derive(Default)]
struct Mock {
    log: Vec<String>,
    binds: Vec<Vec<Option<String>>>,
    /// Value returned by the n-th check (default 0).
    check_values: Vec<i64>,
    checks_seen: usize,
    /// Fail any statement containing this text.
    fail_on: Option<String>,
    /// Answer to `SELECT COUNT(*) FROM <stage>` (rows copied in).
    copied: Option<i64>,
}

impl Executor for Mock {
    async fn execute(&mut self, sql: &str) -> Result<(), ExecError> {
        self.log.push(sql.to_string());
        match &self.fail_on {
            Some(f) if sql.contains(f.as_str()) => Err(ExecError(format!("boom: {f}"))),
            _ => Ok(()),
        }
    }
    async fn execute_bound(
        &mut self,
        sql: &str,
        binds: Vec<Option<String>>,
    ) -> Result<(), ExecError> {
        self.binds.push(binds);
        self.execute(sql).await
    }
    async fn query_i64(&mut self, sql: &str) -> Result<i64, ExecError> {
        self.log.push(sql.to_string());
        if let Some(n) = self.copied
            && sql.starts_with("SELECT COUNT(*) FROM")
            && !sql.contains("WHERE")
        {
            return Ok(n);
        }
        let v = self
            .check_values
            .get(self.checks_seen)
            .copied()
            .unwrap_or(0);
        self.checks_seen += 1;
        Ok(v)
    }
}

#[test]
fn timed_executor_preserves_results_and_counts_failures() {
    let inner = Mock {
        fail_on: Some("bad".into()),
        ..Mock::default()
    };
    let mut timed = TimedExecutor::new(inner);
    block_on(async {
        timed.execute("COPY INTO stage").await.unwrap();
        assert!(timed.execute("bad statement").await.is_err());
        assert_eq!(timed.query_i64("SELECT 0").await.unwrap(), 0);
        timed
            .execute_bound("INSERT", vec![Some("sensitive".into())])
            .await
            .unwrap();
    });
    assert_eq!(timed.timings.calls, 4);
    assert_eq!(timed.inner.binds.len(), 1);
}

fn plan() -> ReplacePlan {
    plan_with(LoadMeta {
        source_files: vec!["売上_202611.csv".into()],
        ..LoadMeta::new("run-1")
    })
}

fn plan_with(meta: LoadMeta) -> ReplacePlan {
    let t = ReplaceTarget {
        table: "DB.S.売上".into(),
        period_column: PeriodColumn::YearMonthText("年月".into()),
        columns: vec!["年月".into(), "金額".into()],
        history_table: "DB.S.HOPPIN_LOAD_HISTORY".into(),
        sum_columns: vec!["金額".into()],
        max_change: None,
    };
    plan_replace_period(&t, Period::parse("202611").unwrap(), &meta).unwrap()
}

/// A source that reports file hashes computed while reading.
struct HashedSource(VecSource, Vec<String>);

impl RowSource for HashedSource {
    fn columns(&self) -> &[String] {
        self.0.columns()
    }
    fn next_row(&mut self) -> Result<Option<Vec<Option<String>>>, String> {
        self.0.next_row()
    }
    fn source_hashes(&self) -> Option<Vec<String>> {
        Some(self.1.clone())
    }
}

fn source(n: usize) -> VecSource {
    VecSource::new(
        vec!["年月".into(), "金額".into()],
        (0..n)
            .map(|i| vec![Some("202611".into()), Some(i.to_string())])
            .collect(),
    )
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(f)
}

#[test]
fn json_and_binary_columns_are_parsed_on_the_way_into_the_stage_table() {
    let types = vec!["VARIANT".to_string(), "BINARY".to_string()];
    let mut m = Mock::default();
    let mut rows = VecSource::new(
        vec!["年月".into(), "金額".into()],
        vec![vec![Some(r#"{"a":1}"#.into()), Some("10".into())]],
    );
    block_on(run_plan_typed(
        &mut m,
        &plan(),
        &mut rows,
        RunOptions::default(),
        None,
        Some(&types),
    ))
    .unwrap();
    let insert = m.log.iter().find(|s| s.contains("FROM VALUES")).unwrap();
    assert!(insert.contains("SELECT PARSE_JSON(column1), TO_BINARY(column2, 'HEX') FROM VALUES"));

    let mut bad = VecSource::new(
        vec!["年月".into(), "金額".into()],
        vec![vec![Some("{".into()), None]],
    );
    let error = block_on(run_plan_typed(
        &mut Mock::default(),
        &plan(),
        &mut bad,
        RunOptions::default(),
        None,
        Some(&types),
    ))
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("row 1, column 年月: invalid JSON"),
        "{error}"
    );
}

/// Lists fixed column names for `query_strings`.
struct Columns(Option<Vec<String>>, Vec<String>);

impl Executor for Columns {
    async fn execute(&mut self, _: &str) -> Result<(), ExecError> {
        Ok(())
    }
    async fn execute_bound(&mut self, _: &str, _: Vec<Option<String>>) -> Result<(), ExecError> {
        Ok(())
    }
    async fn query_i64(&mut self, _: &str) -> Result<i64, ExecError> {
        Ok(0)
    }
    async fn query_strings(&mut self, sql: &str) -> Result<Option<Vec<String>>, ExecError> {
        self.1.push(sql.to_string());
        Ok(self.0.clone())
    }
}

#[test]
fn complex_values_reject_wrong_json_containers() {
    assert!(validate_json_value("VARIANT", "123456789012345678901234567890").is_ok());
    assert!(validate_json_value("VARIANT", "null").is_ok());
    assert!(validate_json_value("OBJECT", r#"{"x":1}"#).is_ok());
    assert!(validate_json_value("ARRAY", "[1,null]").is_ok());
    assert!(validate_json_value("OBJECT", "[]").is_err());
    assert!(validate_json_value("ARRAY", "{}").is_err());
    assert!(validate_json_value("ARRAY", "null").is_err());
    assert!(validate_json_value("VARIANT", "not json").is_err());
}

#[test]
fn target_columns_are_checked_with_case() {
    let cols = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let mut e = Columns(Some(cols(&["SALES_NO", "売上日", "LOADED_AT"])), Vec::new());
    block_on(check_target_columns(
        &mut e,
        "DB.S.売上",
        &cols(&["SALES_NO", "売上日"]),
    ))
    .unwrap();
    assert_eq!(
        e.1[0],
        "SELECT COLUMN_NAME FROM \"DB\".INFORMATION_SCHEMA.COLUMNS WHERE TABLE_SCHEMA = 'S' \
             AND TABLE_NAME = '売上' ORDER BY ORDINAL_POSITION"
    );
    let err = block_on(check_target_columns(
        &mut e,
        "DB.S.売上",
        &cols(&["sales_no", "loaded_at"]),
    ))
    .unwrap_err();
    assert!(err.contains("did you mean SALES_NO?"), "{err}");
    assert!(
        err.contains("sales_no → SALES_NO, loaded_at → LOADED_AT"),
        "{err}"
    );
    // A table that is not found (wrong case, no access).
    let mut empty = Columns(Some(Vec::new()), Vec::new());
    let err = block_on(check_target_columns(&mut empty, "s.t", &cols(&["A"]))).unwrap_err();
    assert!(err.contains("table s.t not found"), "{err}");
    // Executors that cannot list rows skip the check.
    let mut none = Columns(None, Vec::new());
    block_on(check_target_columns(&mut none, "T", &cols(&["x"]))).unwrap();
    assert!(columns_query("T").contains("CURRENT_SCHEMA()"));
    assert!(columns_query("S.T").starts_with("SELECT COLUMN_NAME FROM INFORMATION_SCHEMA"));
}

#[test]
fn unchanged_check_reads_history_only() {
    let mut m = Mock {
        check_values: vec![1],
        ..Mock::default()
    };
    let p = plan_with(LoadMeta {
        source_files: vec!["売上_202611.csv".into()],
        source_hashes: vec!["sha256:ab".into()],
        ..LoadMeta::new("run-1")
    });
    assert!(block_on(is_unchanged(&mut m, &p)).unwrap());
    assert_eq!(m.log.len(), 3);
    assert!(m.log[0].starts_with("CREATE TABLE IF NOT EXISTS"));
    assert!(m.log[1].contains("ADD COLUMN IF NOT EXISTS fingerprint"));
    assert!(m.log[2].contains("WHERE fingerprint = 'sha256:"));
    let mut m = Mock::default();
    assert!(!block_on(is_unchanged(&mut m, &p)).unwrap());
    // Hashes not known before the run: never unchanged, nothing queried.
    let mut m = Mock::default();
    assert!(!block_on(is_unchanged(&mut m, &plan())).unwrap());
    assert!(m.log.is_empty());
}

#[test]
fn hashes_read_while_loading_are_recorded() {
    let mut m = Mock::default();
    let p = plan();
    let mut src = HashedSource(source(2), vec!["sha256:ab".into()]);
    block_on(run_plan(&mut m, &p, &mut src, RunOptions::default())).unwrap();
    let rec = m
        .log
        .iter()
        .find(|s| s.contains("HOPPIN_LOAD_HISTORY\" (load_id"))
        .unwrap();
    let fp = p
        .record
        .fingerprint(Some(&["sha256:ab".to_string()]))
        .unwrap();
    assert!(
        rec.contains(&format!("'sha256:ab', '{fp}', COUNT(*)")),
        "{rec}"
    );
    // The same fingerprint as a plan made with the hash known up front,
    // so a later --skip-unchanged run recognizes this load.
    let pre = plan_with(LoadMeta {
        source_files: vec!["売上_202611.csv".into()],
        source_hashes: vec!["sha256:ab".into()],
        ..LoadMeta::new("run-2")
    });
    assert!(pre.unchanged_check.unwrap().contains(&fp));
}

#[test]
fn successful_run_commits() {
    let mut m = Mock::default();
    let opts = RunOptions {
        batch_rows: 2,
        batch_values: 100,
        ..RunOptions::default()
    };
    let r = block_on(run_plan(&mut m, &plan(), &mut source(5), opts)).unwrap();
    assert_eq!(r.rows, 5);
    // 5 rows in batches of 2 → 3 inserts.
    let inserts: Vec<_> = m
        .log
        .iter()
        .filter(|s| s.starts_with(r#"INSERT INTO "DB"."S"."HOPPIN_STAGE"#))
        .collect();
    assert_eq!(inserts.len(), 3);
    assert!(
        inserts[0].ends_with("VALUES (?, ?), (?, ?)"),
        "{}",
        inserts[0]
    );
    assert!(inserts[2].ends_with("VALUES (?, ?)"));
    assert_eq!(m.binds[2], vec![Some("202611".into()), Some("4".into())]);
    assert!(m.log.contains(&"COMMIT".to_string()));
    assert!(!m.log.contains(&"ROLLBACK".to_string()));
    assert!(!m.log.iter().any(|s| s.contains("'failed'")));
}

#[test]
fn stage_check_failure_stops_before_touching_target() {
    // First check (rows outside the months) returns 3.
    let mut m = Mock {
        check_values: vec![3],
        ..Mock::default()
    };
    let err = block_on(run_plan(
        &mut m,
        &plan(),
        &mut source(1),
        RunOptions::default(),
    ))
    .unwrap_err();
    assert!(matches!(err.kind, RunErrorKind::Check { value: 3, .. }));
    assert!(!err.rolled_back);
    assert!(!m.log.iter().any(|s| s.starts_with("DELETE")));
    assert!(!m.log.contains(&"BEGIN TRANSACTION".to_string()));
    assert!(m.log.last().unwrap().contains("'failed'"));
    assert!(err.to_string().contains("not changed"));
}

fn guarded_plan(max_percent: u32) -> ReplacePlan {
    let t = ReplaceTarget {
        table: "DB.S.売上".into(),
        period_column: PeriodColumn::YearMonthText("年月".into()),
        columns: vec!["年月".into(), "金額".into()],
        history_table: "DB.S.HOPPIN_LOAD_HISTORY".into(),
        sum_columns: vec!["金額".into()],
        max_change: Some(max_percent),
    };
    let meta = LoadMeta {
        source_files: vec!["売上_202611.csv".into()],
        ..LoadMeta::new("run-1")
    };
    plan_replace_period(&t, Period::parse("202611").unwrap(), &meta).unwrap()
}

#[test]
fn max_change_stops_before_the_transaction() {
    // Stage checks (2) and the source total pass; then rows 100 → 10,
    // 金額 5,000 → 500 (-90.00%).
    let mut m = Mock {
        check_values: vec![0, 0, 0, 100, 10, 5000, 500, -9000],
        ..Mock::default()
    };
    let err = block_on(run_plan(
        &mut m,
        &guarded_plan(30),
        &mut source(10),
        RunOptions::default(),
    ))
    .unwrap_err();
    assert!(matches!(err.kind, RunErrorKind::TooMuchChange(_)), "{err}");
    let msg = err.to_string();
    assert!(msg.contains("202611  rows  100 → 10  (-90.0%)"), "{msg}");
    assert!(msg.contains("202611  金額  5,000 → 500  (-90.0%)"), "{msg}");
    assert!(msg.contains("Nothing was deleted or loaded"), "{msg}");
    assert!(!m.log.contains(&"BEGIN TRANSACTION".to_string()));
    assert!(m.log.last().unwrap().contains("'failed'"));
}

#[test]
fn max_change_within_the_limit_commits_and_reports() {
    let mut m = Mock {
        check_values: vec![0, 0, 0, 100, 110, 5000, 5500, 1000],
        ..Mock::default()
    };
    let report = block_on(run_plan(
        &mut m,
        &guarded_plan(30),
        &mut source(10),
        RunOptions::default(),
    ))
    .unwrap();
    assert_eq!(report.comparisons.len(), 2);
    assert_eq!(report.comparisons[1].change_bp, Some(1000));
    assert!(m.log.contains(&"COMMIT".to_string()));
    let compare = m
        .log
        .iter()
        .position(|s| s.starts_with("SELECT COUNT(*) FROM \"DB\".\"S\".\"売上\" WHERE"))
        .unwrap();
    let begin = m.log.iter().position(|s| s == "BEGIN TRANSACTION").unwrap();
    assert!(compare < begin);
}

#[test]
fn reconciliation_failure_rolls_back() {
    // Stage checks pass, row-count reconciliation is off by 2.
    let mut m = Mock {
        check_values: vec![0, 0, 0, 2],
        ..Mock::default()
    };
    let err = block_on(run_plan(
        &mut m,
        &plan(),
        &mut source(1),
        RunOptions::default(),
    ))
    .unwrap_err();
    assert!(err.rolled_back);
    let rb = m.log.iter().position(|s| s == "ROLLBACK").unwrap();
    assert!(m.log.iter().position(|s| s.starts_with("DELETE")).unwrap() < rb);
    assert!(!m.log.contains(&"COMMIT".to_string()));
    assert!(m.log[rb + 1].contains("'failed'"));
    assert!(err.to_string().contains("rolled back"));
}

fn amounts(values: &[&str]) -> VecSource {
    VecSource::new(
        vec!["年月".into(), "金額".into()],
        values
            .iter()
            .map(|v| vec![Some("202611".into()), Some(v.to_string())])
            .collect(),
    )
}

#[test]
fn formatted_amounts_load_as_numbers_and_match_the_source_total() {
    let mut m = Mock::default();
    block_on(run_plan(
        &mut m,
        &plan(),
        &mut amounts(&["1,234.00", "▲234"]),
        RunOptions::default(),
    ))
    .unwrap();
    assert_eq!(
        m.binds[0],
        [
            Some("202611".into()),
            Some("1234.00".into()),
            Some("202611".into()),
            Some("-234".into())
        ]
    );
    let check = m
        .log
        .iter()
        .find(|s| s.contains("EQUAL_NULL((SELECT SUM(\"金額\")"))
        .unwrap();
    assert!(check.ends_with("1000), 0, 1)"), "{check}");

    // The stage total differs from the source: stop before the delete.
    let mut m = Mock {
        check_values: vec![0, 0, 1],
        ..Mock::default()
    };
    let err = block_on(run_plan(
        &mut m,
        &plan(),
        &mut amounts(&["1.005"]),
        RunOptions::default(),
    ))
    .unwrap_err();
    assert!(!err.rolled_back);
    assert!(err.to_string().contains("(source total 1.005)"), "{err}");
    assert!(!m.log.iter().any(|s| s.starts_with("DELETE")));

    let err = block_on(run_plan(
        &mut Mock::default(),
        &plan(),
        &mut amounts(&["1", "12円"]),
        RunOptions::default(),
    ))
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("row 2, column 金額: \"12円\" is not a number"),
        "{err}"
    );
}

#[test]
fn sql_error_inside_transaction_rolls_back() {
    let mut m = Mock {
        fail_on: Some("DELETE FROM".into()),
        ..Mock::default()
    };
    let err = block_on(run_plan(
        &mut m,
        &plan(),
        &mut source(1),
        RunOptions::default(),
    ))
    .unwrap_err();
    assert!(matches!(err.kind, RunErrorKind::Sql(_)));
    assert!(err.rolled_back);
}

#[test]
fn bad_row_width_is_reported() {
    let mut m = Mock::default();
    let mut src = VecSource::new(
        vec!["年月".into(), "金額".into()],
        vec![vec![Some("202611".into())]],
    );
    let err = block_on(run_plan(&mut m, &plan(), &mut src, RunOptions::default())).unwrap_err();
    assert!(matches!(err.kind, RunErrorKind::BadSource(_)));
    assert!(!m.log.iter().any(|s| s.starts_with("DELETE")));
}

#[test]
fn batch_size_respects_value_limit() {
    let mut m = Mock::default();
    let opts = RunOptions {
        batch_rows: 1_000,
        batch_values: 6,
        ..RunOptions::default()
    };
    // 2 columns, 6 values → 3 rows per insert.
    block_on(run_plan(&mut m, &plan(), &mut source(7), opts)).unwrap();
    let sizes: Vec<usize> = m.binds.iter().map(Vec::len).collect();
    assert_eq!(sizes, [6, 6, 2]);
}

/// Keeps the uploaded files' text (gunzipped) and what was removed.
#[derive(Default)]
struct FakeStage {
    uploaded: Vec<(String, String)>,
    removed: Vec<String>,
    fail_upload: bool,
    /// Refuse uploads after this many files.
    fail_upload_after: Option<usize>,
    fail_remove: bool,
    fail_finish: bool,
    finish_calls: usize,
    compression_files: usize,
}

impl StageFiles for FakeStage {
    fn location(&self) -> &str {
        "@DB.S.HOPPIN_STAGE/load-1/"
    }
    fn record_compression_ns(&mut self, _ns: u128) {
        self.compression_files += 1;
    }
    fn upload(&mut self, name: &str, path: &Path) -> Result<(), String> {
        if self.fail_upload || self.fail_upload_after == Some(self.uploaded.len()) {
            return Err("access denied".into());
        }
        let mut text = String::new();
        std::io::Read::read_to_string(
            &mut flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap()),
            &mut text,
        )
        .unwrap();
        self.uploaded.push((name.to_string(), text));
        Ok(())
    }
    fn finish_uploads(&mut self) -> Result<(), String> {
        self.finish_calls += 1;
        if self.fail_finish {
            return Err("upload failed".into());
        }
        Ok(())
    }
    fn remove(&mut self, names: &[String]) -> Result<(), String> {
        assert!(self.finish_calls > 0, "uploads must finish before cleanup");
        if self.fail_remove {
            return Err("access denied".into());
        }
        self.removed.extend(names.iter().cloned());
        Ok(())
    }
}

fn staged(
    m: &mut Mock,
    stage: &mut FakeStage,
    src: &mut VecSource,
    file_rows: usize,
) -> Result<RunReport, RunError> {
    let opts = RunOptions {
        file_rows,
        ..RunOptions::default()
    };
    block_on(run_plan_staged(m, &plan(), src, opts, Some(stage)))
}

#[test]
fn copy_into_from_stage_files() {
    let mut m = Mock {
        copied: Some(5),
        ..Mock::default()
    };
    let mut stage = FakeStage::default();
    let r = staged(&mut m, &mut stage, &mut source(5), 2).unwrap();
    assert_eq!(r.rows, 5);
    // No INSERT: 3 files of at most 2 rows, one COPY naming them all.
    assert!(m.binds.is_empty());
    let names: Vec<&str> = stage.uploaded.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "part-00001.csv.gz",
            "part-00002.csv.gz",
            "part-00003.csv.gz"
        ]
    );
    assert_eq!(stage.uploaded[2].1, "\"202611\",\"4\"\n");
    let copy = m.log.iter().find(|l| l.starts_with("COPY INTO")).unwrap();
    assert!(
        copy.contains("FROM @DB.S.HOPPIN_STAGE/load-1/")
            && copy.contains(
                "FILES = ('part-00001.csv.gz', 'part-00002.csv.gz', 'part-00003.csv.gz')"
            )
            && copy.contains("ON_ERROR = ABORT_STATEMENT")
            && copy.contains("EMPTY_FIELD_AS_NULL = TRUE"),
        "{copy}"
    );
    assert_eq!(stage.removed.len(), 3);
    // The exact total is still checked after the copy.
    assert!(
        m.log.iter().any(|l| l.contains("EQUAL_NULL")),
        "{:?}",
        m.log
    );
}

#[test]
fn asynchronous_upload_failure_prevents_copy_and_cleans_up() {
    let mut executor = Mock::default();
    let mut stage = FakeStage {
        fail_finish: true,
        ..FakeStage::default()
    };
    let error = staged(&mut executor, &mut stage, &mut source(5), 2).unwrap_err();
    assert!(error.to_string().contains("upload failed"));
    assert!(!executor.log.iter().any(|sql| sql.starts_with("COPY INTO")));
    assert_eq!(stage.removed.len(), 3);
    assert!(stage.finish_calls >= 1);
}

#[test]
fn compression_preserves_rows_larger_than_a_chunk() {
    let mut writer = StageWriter::new().unwrap();
    let mut stage = FakeStage::default();
    let row = format!("{}\n", "日本語\"".repeat(STAGE_CHUNK_BYTES / 4));
    writer.write(row.as_bytes()).unwrap();
    writer.finish_file(&mut stage).unwrap();
    writer.finish_compression(&mut stage).unwrap();
    assert_eq!(stage.uploaded[0].1, row);
    assert_eq!(stage.compression_files, 1);
}

#[test]
fn compression_file_error_stops_before_upload() {
    let mut writer = StageWriter::new().unwrap();
    std::fs::remove_dir(&writer.dir).unwrap();
    let mut stage = FakeStage::default();
    writer.write(b"row\n").unwrap();
    let error = writer
        .finish_file(&mut stage)
        .and_then(|()| writer.finish_compression(&mut stage))
        .unwrap_err();
    assert!(!error.is_empty());
    assert!(stage.uploaded.is_empty());
}

#[test]
fn source_failure_waits_for_uploads_before_cleanup() {
    let mut executor = Mock::default();
    let mut stage = FakeStage::default();
    let mut rows = VecSource::new(
        vec!["年月".into(), "金額".into()],
        vec![
            vec![Some("202611".into()), Some("1".into())],
            vec![Some("202611".into()), Some("2".into())],
            vec![Some("202611".into()), Some("3".into())],
            vec![Some("202611".into()), Some("4".into())],
            vec![Some("202611".into()), Some("5".into())],
            vec![Some("202611".into()), Some("6".into())],
            vec![Some("202611".into()), Some("7".into())],
            vec![Some("202611".into()), Some("8".into())],
            vec![Some("202611".into())],
        ],
    );
    let error = staged(&mut executor, &mut stage, &mut rows, 2).unwrap_err();
    assert!(matches!(error.kind, RunErrorKind::BadSource(_)));
    assert_eq!(stage.finish_calls, 1);
    assert_eq!(stage.removed, vec!["part-00001.csv.gz"]);
    assert!(!executor.log.iter().any(|sql| sql.starts_with("COPY INTO")));
}

#[test]
fn stage_files_keep_every_value() {
    let mut m = Mock {
        copied: Some(1),
        ..Mock::default()
    };
    let mut stage = FakeStage::default();
    let mut src = VecSource::new(
        vec!["年月".into(), "金額".into(), "備考".into(), "空".into()],
        vec![vec![
            Some("202611".into()),
            Some("1,234.50".into()),
            Some("𠮷野家 \"特盛\"\n2行目".into()),
            Some(String::new()),
        ]],
    );
    let opts = RunOptions::default();
    block_on(run_plan_staged(
        &mut m,
        &plan(),
        &mut src,
        opts,
        Some(&mut stage),
    ))
    .unwrap();
    // Amounts become plain numbers; quotes doubled; "" is an empty
    // string, an empty field would be NULL.
    assert_eq!(
        stage.uploaded[0].1,
        "\"202611\",\"1234.50\",\"𠮷野家 \"\"特盛\"\"\n2行目\",\"\"\n"
    );
    let mut line = Vec::new();
    csv_line(&[None, Some("a".into())], &mut line);
    assert_eq!(line, b",\"a\"\n");
    line.clear();
    csv_line(
        &[Some("\"a\"\"".into()), Some("日本語,\n".into()), None],
        &mut line,
    );
    assert_eq!(
        line,
        concat!("\"\"\"a", "\"\"\"\"\"", ",\"日本語,\n\",\n").as_bytes()
    );
}

#[test]
fn copy_failures_stop_and_keep_the_files() {
    // Fewer rows arrived than were written.
    let mut m = Mock {
        copied: Some(4),
        ..Mock::default()
    };
    let mut stage = FakeStage::default();
    let e = staged(&mut m, &mut stage, &mut source(5), 2).unwrap_err();
    assert!(
        e.to_string()
            .contains("COPY INTO loaded 4 rows from 3 files, but 5 were written"),
        "{e}"
    );
    // Kept to look at.
    assert!(stage.removed.is_empty());
    // COPY rejected by Snowflake.
    let mut m = Mock {
        fail_on: Some("COPY INTO".into()),
        ..Mock::default()
    };
    let mut stage = FakeStage::default();
    let e = staged(&mut m, &mut stage, &mut source(3), 10).unwrap_err();
    assert!(e.to_string().starts_with("Snowflake error: boom"), "{e}");
    assert!(stage.removed.is_empty());
    // Upload refused: nothing copied.
    let mut m = Mock::default();
    let mut stage = FakeStage {
        fail_upload: true,
        ..FakeStage::default()
    };
    let e = staged(&mut m, &mut stage, &mut source(3), 10).unwrap_err();
    assert!(
        e.to_string()
            .contains("uploading to @DB.S.HOPPIN_STAGE/load-1/: access denied"),
        "{e}"
    );
    assert!(!m.log.iter().any(|l| l.starts_with("COPY INTO")));
}

#[test]
fn stage_failures_before_copy_clean_up() {
    // The second upload is refused: the first file is deleted, nothing
    // is copied, the target is not touched.
    let mut m = Mock::default();
    let mut stage = FakeStage {
        fail_upload_after: Some(1),
        ..FakeStage::default()
    };
    let e = staged(&mut m, &mut stage, &mut source(5), 2).unwrap_err();
    assert!(e.to_string().contains("access denied"), "{e}");
    assert_eq!(stage.removed, ["part-00001.csv.gz"]);
    assert!(!m.log.iter().any(|l| l.starts_with("COPY INTO")));
    assert!(!m.log.iter().any(|l| l.starts_with("DELETE")));
    assert!(!m.log.contains(&"BEGIN TRANSACTION".to_string()));

    // A bad row after two files went up: same.
    let mut m = Mock::default();
    let mut stage = FakeStage::default();
    let mut rows: Vec<Vec<Option<String>>> = (0..11)
        .map(|i| vec![Some("202611".into()), Some(i.to_string())])
        .collect();
    rows[10].pop();
    let mut src = VecSource::new(vec!["年月".into(), "金額".into()], rows);
    let e = staged(&mut m, &mut stage, &mut src, 2).unwrap_err();
    assert!(matches!(e.kind, RunErrorKind::BadSource(_)), "{e}");
    assert_eq!(stage.removed.len(), 2);
    assert!(!m.log.iter().any(|l| l.starts_with("COPY INTO")));

    // No rows: nothing uploaded or copied.
    let mut m = Mock::default();
    let mut stage = FakeStage::default();
    let mut src = VecSource::new(vec!["年月".into(), "金額".into()], vec![]);
    let r = staged(&mut m, &mut stage, &mut src, 2).unwrap();
    assert_eq!(r.rows, 0);
    assert!(stage.uploaded.is_empty());
    assert!(!m.log.iter().any(|l| l.starts_with("COPY INTO")));
}

#[test]
fn copy_in_chunks_and_failures_after_copy() {
    // 1,001 files: two COPY statements (Snowflake takes at most 1,000
    // names in FILES).
    let mut m = Mock {
        copied: Some(1001),
        ..Mock::default()
    };
    let mut stage = FakeStage::default();
    let r = staged(&mut m, &mut stage, &mut source(1001), 1).unwrap();
    assert_eq!(r.rows, 1001);
    let copies: Vec<&String> = m
        .log
        .iter()
        .filter(|l| l.starts_with("COPY INTO"))
        .collect();
    assert_eq!(copies.len(), 2);
    assert!(copies[1].contains("FILES = ('part-01001.csv.gz')"));
    assert_eq!(stage.removed.len(), 1001);

    // The second COPY fails: the run stops before the target changes
    // and every file is kept to look at.
    let mut m = Mock {
        fail_on: Some("part-01001".into()),
        ..Mock::default()
    };
    let mut stage = FakeStage::default();
    let e = staged(&mut m, &mut stage, &mut source(1001), 1).unwrap_err();
    assert!(e.to_string().contains("boom"), "{e}");
    assert!(stage.removed.is_empty());
    assert!(!m.log.iter().any(|l| l.starts_with("DELETE")));
    assert!(m.log.last().unwrap().contains("'failed'"));

    // The rows are in but the files cannot be deleted: only a warning.
    let mut m = Mock {
        copied: Some(3),
        ..Mock::default()
    };
    let mut stage = FakeStage {
        fail_remove: true,
        ..FakeStage::default()
    };
    assert_eq!(
        staged(&mut m, &mut stage, &mut source(3), 2).unwrap().rows,
        3
    );
    assert!(m.log.contains(&"COMMIT".to_string()));

    // Replacing the month fails inside the transaction: rolled back.
    let mut m = Mock {
        copied: Some(3),
        fail_on: Some("DELETE FROM".into()),
        ..Mock::default()
    };
    let mut stage = FakeStage::default();
    let e = staged(&mut m, &mut stage, &mut source(3), 2).unwrap_err();
    assert!(e.rolled_back, "{e}");
    assert!(!m.log.contains(&"COMMIT".to_string()));
}
