//! `db-output`: writing to a database.

use super::*;

pub(super) fn history_table(table: &str) -> String {
    match table.rsplit_once('.') {
        Some((prefix, _)) => format!("{prefix}.hoppin_load_history"),
        None => "hoppin_load_history".into(),
    }
}

/// `db-output`: adds the rows it is given to `table`, in one transaction
/// that commits only on [`DbWriter::commit`] (with `truncate`, the old rows
/// are deleted in the same transaction). Values are converted to the column
/// types (`12,000`, `▲300`, `令和8年11月4日`); a value that does not fit stops
/// the load and rolls it back, so the table keeps its rows. Dropping the
/// writer without committing rolls back.
/// How `db-output` writes: add rows (optionally after deleting all), or
/// upsert / update / delete by key.
#[derive(Debug, Clone, Default)]
pub struct Write {
    pub sum_columns: Vec<String>,
    pub truncate: bool,
    pub min_rows: u64,
    pub work_table: Option<String>,
    pub mode: Option<MergeMode>,
    pub keys: Vec<String>,
    pub update: Vec<String>,
    pub replace_by: Vec<String>,
    pub skip_unchanged: bool,
    pub stage: Option<String>,
    pub stage_url: Option<String>,
    /// Do not take the turn-taking lock on the table: this run may write it
    /// from elsewhere too, which would wait for itself.
    pub unlocked: bool,
}

pub struct DbWriter {
    pub(super) tx: Option<SyncSender<Msg>>,
    /// Rows not sent yet.
    pub(super) rows: Vec<Row>,
    pub(super) handle: JoinHandle<Result<u64, String>>,
    /// The database side has loaded everything and waits to commit.
    pub(super) ready: Receiver<()>,
    /// Tells the database side to commit (dropped: roll back).
    pub(super) go: Option<SyncSender<()>>,
    pub(super) prepared: bool,
    pub(super) url: String,
}

impl DbWriter {
    pub fn start(url: &str, table: &str, how: Write, source_name: &str) -> DbWriter {
        Self::start_with_marker(url, table, how, source_name, None)
    }

    pub fn start_with_marker(
        url: &str,
        table: &str,
        how: Write,
        source_name: &str,
        marker: Option<String>,
    ) -> DbWriter {
        Self::start_with_identity(
            url,
            table,
            how,
            source_name,
            marker.map(|m| (m, String::new())),
        )
    }

    pub fn start_with_identity(
        url: &str,
        table: &str,
        how: Write,
        source_name: &str,
        marker: Option<(String, String)>,
    ) -> DbWriter {
        let (tx, rx) = sync_channel(QUEUE);
        let (ready_tx, ready) = sync_channel(1);
        let (go, go_rx) = sync_channel(1);
        let (url_, table, source_name) =
            (url.to_string(), table.to_string(), source_name.to_string());
        let handle = thread::spawn(move || {
            let rt = runtime()?;
            let gate = Gate {
                ready: ready_tx,
                go: go_rx,
            };
            rt.block_on(load(url_, table, how, source_name, rx, gate, marker))
        });
        DbWriter {
            tx: Some(tx),
            rows: Vec::with_capacity(BATCH),
            handle,
            ready,
            go: Some(go),
            prepared: false,
            url: url.to_string(),
        }
    }

    /// A SQLite file allows one writer at a time: a second output into the
    /// same file cannot prepare while this one waits to commit.
    pub fn shares_writer_with(&self, other: &DbWriter) -> bool {
        let file = |u: &str| {
            u.strip_prefix("sqlite:").map(|f| {
                f.trim_start_matches("//")
                    .split('?')
                    .next()
                    .unwrap_or("")
                    .to_string()
            })
        };
        matches!((file(&self.url), file(&other.url)), (Some(a), Some(b)) if a == b)
    }

    pub(super) fn send(&mut self, m: Msg) -> Result<(), String> {
        let tx = self.tx.as_ref().ok_or("the load is finished")?;
        if tx.send(m).is_ok() {
            return Ok(());
        }
        // The database side stopped: its reason is the one to report.
        self.tx = None;
        Err("the database side stopped".into())
    }

    pub fn begin(&mut self, schema: &Schema) -> Result<(), String> {
        self.send(Msg::Begin(schema.clone()))
    }

    pub fn write(&mut self, row: Row) -> Result<(), String> {
        self.rows.push(row);
        if self.rows.len() == BATCH {
            let rows = std::mem::replace(&mut self.rows, Vec::with_capacity(BATCH));
            self.send(Msg::Rows(rows))?;
        }
        Ok(())
    }

    /// The reason the database side stopped, after a failed `write`.
    pub fn failure(self) -> String {
        drop(self.tx);
        match self.handle.join() {
            Ok(Err(e)) => e,
            Ok(Ok(_)) => "the database side stopped".into(),
            Err(_) => "the database side crashed".into(),
        }
    }

    /// Ends the rows and waits until the database side has done everything
    /// but the COMMIT (loading, checks, merging), so that a run with
    /// several outputs finds a missing table or a duplicate key before any
    /// output commits.
    pub fn prepare(&mut self) -> Result<(), String> {
        if self.prepared {
            return Ok(());
        }
        let rows = std::mem::take(&mut self.rows);
        if (rows.is_empty() || self.send(Msg::Rows(rows)).is_ok()) && self.send(Msg::End).is_ok() {
            drop(self.tx.take());
            if self.ready.recv().is_ok() {
                self.prepared = true;
                return Ok(());
            }
        }
        // The database side stopped: its reason is the one to report.
        self.tx = None;
        self.go = None;
        Err(String::new())
    }

    /// Ends the rows and commits; returns the rows loaded.
    pub fn commit(mut self) -> Result<u64, String> {
        if self.prepare().is_err() {
            return Err(self.failure());
        }
        if let Some(go) = self.go.take() {
            let _ = go.send(());
        }
        self.handle
            .join()
            .map_err(|_| "the database side crashed".to_string())?
    }

    /// Rolls back (nothing is loaded).
    pub fn abort(mut self) {
        drop(self.tx.take());
        drop(self.go.take());
        let _ = self.handle.join();
    }
}

/// The database side's half of [`DbWriter::prepare`].
pub(super) struct Gate {
    pub(super) ready: SyncSender<()>,
    pub(super) go: Receiver<()>,
}

pub(super) async fn load(
    url: String,
    table: String,
    how: Write,
    source_name: String,
    rx: Receiver<Msg>,
    gate: Gate,
    marker: Option<(String, String)>,
) -> Result<u64, String> {
    if hoppin_snowflake::is_url(&url) {
        if marker.is_some() {
            return Err("recoverable output is not supported for Snowflake".into());
        }
        return load_snowflake(url, table, how, source_name, rx, gate).await;
    }
    if how.work_table.is_some() {
        return Err("`work-table` is only supported for snowflake:// outputs".into());
    }
    if !how.replace_by.is_empty() {
        return Err("`replace-by` is only supported for snowflake:// outputs".into());
    }
    if how.stage.is_some() || how.stage_url.is_some() {
        return Err("`stage` and `stage-url` are only supported for snowflake:// outputs".into());
    }
    let mut db = connect(&url).await?;
    if marker.is_some() {
        recovery_ledger(&mut db).await?;
        if db.dialect() == Dialect::MySql {
            require_innodb(&mut db, &table).await?;
        }
    }
    let types = db
        .column_types(&table)
        .await
        .map_err(|e| format!("cannot read the columns of {table}: {e}"))?;
    if types.is_empty() {
        return Err(format!(
            "table {table} not found; create it first (db-output adds rows to an existing table)"
        ));
    }
    let mut source = RecvSource::open(rx, source_name.clone())?;
    let columns: Vec<String> = source
        .schema
        .fields
        .iter()
        .map(|f| f.name.clone())
        .collect();
    let names: Vec<String> = types.iter().map(|(n, _)| n.clone()).collect();
    let d = db.dialect();
    check_columns(&table, &columns, &names, d == Dialect::Postgres)?;
    source.types = columns
        .iter()
        .map(|c| {
            types
                .iter()
                .find(|(n, _)| n == c)
                .or_else(|| types.iter().find(|(n, _)| n.eq_ignore_ascii_case(c)))
                .map_or(ColumnType::Other, |(_, t)| *t)
        })
        .collect();
    // Validate every configured total before loading or touching the target.
    let _ = super::totals::Totals::new(&columns, &source.types, &how.sum_columns)?;
    source.strict_values = how.skip_unchanged;
    source.sqlite_lossless = how.skip_unchanged && d == Dialect::Sqlite;
    source.postgres = d == Dialect::Postgres;
    if how.skip_unchanged {
        let defs = db
            .column_defs(&table)
            .await
            .map_err(|e| format!("cannot read output column definitions: {e}"))?;
        source.fixed_char_lengths = columns
            .iter()
            .map(|column| {
                let def = defs
                    .iter()
                    .find(|def| {
                        def.name == *column
                            || (d != Dialect::Postgres && def.name.eq_ignore_ascii_case(column))
                    })
                    .ok_or_else(|| format!("cannot determine output type for `{column}`"))?;
                let declared = def.declared.trim().to_ascii_lowercase();
                let base = declared.split([' ', '(']).next().unwrap_or("");
                if (d == Dialect::Postgres
                    && matches!(declared.as_str(), "character" | "char" | "bpchar"))
                    || (d == Dialect::MySql && base == "char")
                {
                    return def.length.map(Some).ok_or_else(|| {
                        format!("cannot determine fixed character length for `{column}`")
                    });
                }
                Ok(None)
            })
            .collect::<Result<Vec<_>, String>>()?;
        source.integer_bounds = columns
            .iter()
            .zip(&source.types)
            .map(|(column, ty)| {
                if *ty != ColumnType::Integer {
                    return Ok(None);
                }
                let def = defs
                    .iter()
                    .find(|def| {
                        def.name == *column
                            || (d != Dialect::Postgres && def.name.eq_ignore_ascii_case(column))
                    })
                    .ok_or_else(|| format!("cannot determine integer type for `{column}`"))?;
                integer_bounds(d, &def.declared)
                    .map(Some)
                    .ok_or_else(|| format!("unsupported integer output type for `{column}`"))
            })
            .collect::<Result<Vec<_>, String>>()?;
        source.float32_columns = columns
            .iter()
            .zip(&source.types)
            .map(|(column, ty)| {
                if *ty != ColumnType::Float {
                    return Ok(false);
                }
                if d == Dialect::Sqlite {
                    return Ok(false);
                }
                let def = defs
                    .iter()
                    .find(|def| {
                        def.name == *column
                            || (d != Dialect::Postgres && def.name.eq_ignore_ascii_case(column))
                    })
                    .ok_or_else(|| {
                        format!("cannot determine floating-point type for `{column}`")
                    })?;
                let declared = def.declared.trim().to_ascii_lowercase();
                let base = declared.split([' ', '(']).next().unwrap_or("");
                match (d, base) {
                    (Dialect::Postgres, "real" | "float4") | (Dialect::MySql, "float") => Ok(true),
                    (Dialect::Postgres, "double" | "float8") | (Dialect::MySql, "double") => {
                        Ok(false)
                    }
                    _ => Err(format!(
                        "unsupported floating-point output type for `{column}`"
                    )),
                }
            })
            .collect::<Result<Vec<_>, String>>()?;
    }
    let target = Target {
        table: table.clone(),
        columns,
        history_table: history_table(&table),
        sum_columns: how.sum_columns.clone(),
        max_change: None,
    };
    let mut meta = LoadMeta::new(load_id());
    meta.source_files = vec![source_name];
    // Adding rows: straight into the table inside the transaction (about
    // twice as fast as staging them first). Replacing every row: stage first,
    // so the old rows are deleted and the new ones copied in one short step
    // (inserting next to a million just-deleted keys is slow in InnoDB).
    let plan = if let Some(mode) = how.mode {
        let keys = if how.keys.is_empty() {
            primary_key(&mut db, &table, &target.columns, mode).await?
        } else {
            how.keys.clone()
        };
        if how.skip_unchanged {
            let numeric_columns = target
                .columns
                .iter()
                .filter(|column| {
                    types.iter().any(|(name, ty)| {
                        (name == *column
                            || (d != Dialect::Postgres && name.eq_ignore_ascii_case(column)))
                            && matches!(
                                ty,
                                ColumnType::Integer
                                    | ColumnType::Decimal { .. }
                                    | ColumnType::Float
                            )
                    })
                })
                .cloned()
                .collect::<Vec<_>>();
            plan_merge_changed(
                d,
                &target,
                &meta,
                mode,
                &keys,
                &how.update,
                &numeric_columns,
            )?
        } else {
            plan_merge(d, &target, &meta, mode, &keys, &how.update).map_err(|e| e.to_string())?
        }
    } else if how.truncate {
        let mut plan = plan_append(d, &target, &meta).map_err(|e| e.to_string())?;
        let at = plan
            .steps
            .iter()
            .position(|s| matches!(s, Step::Begin(_)))
            .expect("an append plan opens a transaction");
        let mut replace = table_lock(d, &table);
        replace.push(Step::Sql(format!("DELETE FROM {}", d.quote_name(&table))));
        plan.steps.splice(at + 1..at + 1, replace);
        plan
    } else if !how.sum_columns.is_empty() {
        plan_append(d, &target, &meta).map_err(|e| e.to_string())?
    } else {
        plan_append_direct(d, &target, &meta, false).map_err(|e| e.to_string())?
    };
    let mut plan = plan;
    if how.truncate && !how.sum_columns.is_empty() {
        let stage = plan
            .steps
            .iter()
            .find_map(|s| {
                if let Step::LoadStage { stage, .. } = s {
                    Some(stage.clone())
                } else {
                    None
                }
            })
            .ok_or("sum-columns requires a staging plan")?;
        let at = plan
            .steps
            .iter()
            .position(|s| matches!(s, Step::Commit))
            .ok_or("sum-columns requires deferred commit")?;
        let mut checks = vec![Step::ExpectZero {
            sql: d.zero_if_equal(
                &format!("(SELECT COUNT(*) FROM {})", d.quote_name(&table)),
                &format!("(SELECT COUNT(*) FROM {stage})"),
            ),
            reason: "published row count differs from staging; output withheld".into(),
        }];
        checks.extend(
            how.sum_columns
                .iter()
                .map(|column| Step::ExpectSourceTotal {
                    column: column.clone(),
                    sum_sql: format!(
                        "SELECT SUM({}) FROM {}",
                        d.quote_ident(column),
                        d.quote_name(&table)
                    ),
                    reason: format!(
                        "published total for {column} differs from source; output withheld"
                    ),
                }),
        );
        plan.steps.splice(at..at, checks);
    }
    if how.unlocked {
        let lock = table_lock(d, &table);
        plan.steps.retain(|s| !lock.contains(s));
    }
    // Everything up to the COMMIT, then wait for the other outputs.
    let mut head = plan.clone();
    let tail = match head.steps.iter().position(|s| matches!(s, Step::Commit)) {
        Some(at) => head.steps.split_off(at),
        None => Vec::new(),
    };
    if let Some((marker, identity)) = marker {
        let begin = head
            .steps
            .iter()
            .position(|step| matches!(step, Step::Begin(_)))
            .ok_or("recoverable output requires a transaction")?;
        head.steps.insert(
            begin + 1,
            Step::Sql(format!(
                "INSERT INTO hoppin_recovery_commits (marker, identity) VALUES ({}, {})",
                d.quote_str(&marker),
                d.quote_str(&identity)
            )),
        );
    }
    let mut loader = db.loader();
    let rows = run_plan(&mut loader, &head, &mut source, RunOptions::default())
        .await
        .map(|r| r.rows)
        .map_err(|e| e.to_string())?;
    let go = gate.ready.send(()).is_ok() && gate.go.recv().is_ok();
    if !go {
        let _ = hoppin_core::sql::Session::execute(&mut loader, d.rollback()).await;
        return Err("another output failed; nothing was loaded".into());
    }
    let tail = hoppin_core::sql::Plan {
        steps: tail,
        ..plan
    };
    run_plan(&mut loader, &tail, &mut source, RunOptions::default())
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows)
}

/// Bounds of a database integer column. SQLite stores INTEGER-affinity values
/// in signed 64-bit slots even when the declaration says SMALLINT.
pub(super) fn integer_bounds(dialect: Dialect, declared: &str) -> Option<(i128, i128)> {
    if dialect == Dialect::Sqlite {
        return Some((i64::MIN as i128, i64::MAX as i128));
    }
    let text = declared.trim().to_ascii_lowercase();
    let base = text.split([' ', '(']).next()?;
    let bits = match (dialect, base) {
        (Dialect::Postgres, "smallint" | "int2") | (Dialect::MySql, "smallint") => 16,
        (Dialect::Postgres, "integer" | "int" | "int4") | (Dialect::MySql, "int" | "integer") => 32,
        (Dialect::Postgres, "bigint" | "int8") | (Dialect::MySql, "bigint") => 64,
        (Dialect::MySql, "tinyint") => 8,
        (Dialect::MySql, "mediumint") => 24,
        _ => return None,
    };
    let unsigned = dialect == Dialect::MySql
        && text
            .split_whitespace()
            .any(|part| part == "unsigned" || part == "zerofill");
    if unsigned {
        Some((0, (1_i128 << bits) - 1))
    } else {
        Some((-(1_i128 << (bits - 1)), (1_i128 << (bits - 1)) - 1))
    }
}
