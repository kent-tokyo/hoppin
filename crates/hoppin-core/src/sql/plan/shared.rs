//! Parts every load plan is built from.

use super::*;

/// The load fingerprint (`--skip-unchanged`), when every file hash is known.
pub(super) fn fingerprint(
    target: &Target,
    strategy: &str,
    period_column: String,
    loaded: &MonthSet,
    deleted: &MonthSet,
    meta: &LoadMeta,
) -> Option<String> {
    if !meta.source_files.is_empty() && meta.source_hashes.len() != meta.source_files.len() {
        return None;
    }
    let key = |m: &MonthSet| m.months().iter().map(|p| p.key()).collect::<Vec<_>>();
    Some(
        LoadFingerprint {
            table: target.table.clone(),
            strategy: strategy.into(),
            period_column,
            columns: target.columns.clone(),
            sum_columns: target.sum_columns.clone(),
            loaded: key(loaded),
            deleted: key(deleted),
            files: meta
                .source_files
                .iter()
                .cloned()
                .zip(meta.source_hashes.iter().cloned())
                .collect(),
            read_options: meta.read_options.clone(),
        }
        .digest(),
    )
}

pub(super) const HISTORY_COLS: &str = "load_id, target_table, periods, skipped_periods, cleared_periods, source_files, source_hashes, \
     fingerprint, row_count";

/// A load plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub dialect: Dialect,
    pub load_id: String,
    /// Months loaded from the source (empty for append).
    pub months: MonthSet,
    /// Months deleted from the target (empty for append).
    pub deleted: MonthSet,
    pub steps: Vec<Step>,
    /// Records a failed run in the load history.
    pub failure_record: FailureRecord,
    /// `CREATE TABLE IF NOT EXISTS` for the history table.
    pub history_ddl: String,
    /// Period replace with file hashes: returns 1 when the newest successful
    /// load into the target replaced the same months from files with the
    /// same contents (`--skip-unchanged`).
    pub unchanged_check: Option<String>,
}

pub(super) fn or_none(m: &MonthSet) -> String {
    if m.is_empty() {
        "(none)".into()
    } else {
        m.label()
    }
}

/// Shared parts of both plans.
pub(super) struct Common {
    pub(super) table: String,
    pub(super) stage: String,
    pub(super) history: String,
    pub(super) cols: String,
    pub(super) table_lit: String,
    pub(super) load_id_lit: String,
    pub(super) files: String,
}

pub(super) fn common(d: Dialect, target: &Target, meta: &LoadMeta) -> Result<Common, PlanError> {
    if target.columns.is_empty() {
        return Err(PlanError::NoColumns);
    }
    for name in target
        .columns
        .iter()
        .chain(target.sum_columns.iter())
        .chain([&target.table, &target.history_table])
    {
        if name.is_empty() || name.contains('\0') {
            return Err(PlanError::BadName(name.clone()));
        }
    }
    for list in [&target.columns, &target.sum_columns] {
        if let Some((_, c)) = list
            .iter()
            .enumerate()
            .find(|(i, c)| list[..*i].contains(c))
        {
            return Err(PlanError::DuplicateColumn(c.clone()));
        }
    }
    if let Some(c) = target
        .sum_columns
        .iter()
        .find(|c| !target.columns.contains(c))
    {
        return Err(PlanError::SumColumnNotLoaded(c.clone()));
    }
    Ok(Common {
        table: d.quote_name(&target.table),
        stage: stage_table_name(d, &target.table, &meta.load_id),
        history: d.quote_name(&target.history_table),
        cols: target
            .columns
            .iter()
            .map(|c| d.quote_ident(c))
            .collect::<Vec<_>>()
            .join(", "),
        table_lit: d.quote_str(&target.table),
        load_id_lit: d.quote_str(&meta.load_id),
        // Two values: file names, then their hashes (NULL when unknown).
        files: format!(
            "{}, {}",
            d.quote_str(&meta.source_files.join("\n")),
            if meta.source_hashes.is_empty() {
                "NULL".to_string()
            } else {
                d.quote_str(&meta.source_hashes.join("\n"))
            }
        ),
    })
}

/// Source total checks for the stage, one per sum column.
pub(super) fn source_total_checks(d: Dialect, target: &Target, stage: &str) -> Vec<Step> {
    target
        .sum_columns
        .iter()
        .map(|c| Step::ExpectSourceTotal {
            column: c.clone(),
            sum_sql: format!("SELECT SUM({}) FROM {stage}", d.quote_ident(c)),
            reason: format!("total of {c} in the stage does not match the source files"),
        })
        .collect()
}

/// Checks that only MySQL / MariaDB need: the target must be InnoDB, or
/// `ROLLBACK` would not undo the delete.
pub(super) fn engine_check(d: Dialect, table: &str) -> Option<Step> {
    if !d.is_mysql_family() {
        return None;
    }
    let (schema, name) = match table.rsplit_once('.') {
        Some((db, t)) => (d.quote_str(db), d.quote_str(t)),
        None => ("DATABASE()".to_string(), d.quote_str(table)),
    };
    Some(Step::ExpectZero {
        sql: format!(
            "SELECT COUNT(*) FROM information_schema.TABLES\n  \
             WHERE TABLE_SCHEMA = {schema} AND TABLE_NAME = {name}\n  \
             AND ENGINE IS NOT NULL AND ENGINE <> 'InnoDB'"
        ),
        reason: "the target table is not InnoDB, so a failed load could not be rolled back".into(),
    })
}

/// Steps, run first in the transaction, that make loads which replace rows of
/// one table take turns. Without them two such loads on PostgreSQL do not see
/// each other's new rows and both keep theirs (duplicates); on MySQL they end
/// in deadlocks. Only Hoppin takes this lock, so readers and other programs
/// are not held up. It is released when the transaction (PostgreSQL) or the
/// connection (MySQL) ends.
pub fn table_lock(d: Dialect, table: &str) -> Vec<Step> {
    if d == Dialect::Postgres {
        // The table's own id, so `t` and `public.t` are one lock.
        return vec![Step::Sql(format!(
            "SELECT pg_advisory_xact_lock(1752134768, {}::regclass::oid::int4)",
            d.quote_str(&d.quote_name(table))
        ))];
    }
    if d == Dialect::Oracle {
        // Readers go on; unlike the other databases, other programs' changes
        // to the table wait too (Oracle's DBMS_LOCK needs a grant).
        return vec![Step::Sql(format!(
            "LOCK TABLE {} IN SHARE ROW EXCLUSIVE MODE WAIT 3600",
            d.quote_name(table)
        ))];
    }
    if d == Dialect::SqlServer {
        let object = d.quote_str(&d.quote_name(table));
        return vec![Step::ExpectZero {
            sql: format!(
                "DECLARE @name nvarchar(64) = CONCAT('hoppin:', OBJECT_ID({object}));\n\
                 DECLARE @got int;\n\
                 EXEC @got = sp_getapplock @Resource = @name, @LockMode = 'Exclusive',\n  \
                 @LockOwner = 'Transaction', @LockTimeout = 3600000;\n\
                 SELECT CASE WHEN @got >= 0 THEN 0 ELSE 1 END"
            ),
            reason: "another load into the table did not end within an hour".into(),
        }];
    }
    if !d.is_mysql_family() {
        return Vec::new();
    }
    let name = match table.rsplit_once('.') {
        Some(_) => d.quote_str(table),
        None => format!("CONCAT(DATABASE(), '.', {})", d.quote_str(table)),
    };
    vec![Step::ExpectZero {
        sql: format!("SELECT CASE WHEN GET_LOCK(MD5({name}), 3600) = 1 THEN 0 ELSE 1 END"),
        reason: "another load into the table did not end within an hour".into(),
    }]
}

/// `WHERE` predicate matching the selected months.
pub(super) fn months_predicate(
    d: Dialect,
    kind: &PeriodColumn,
    col: &str,
    months: &MonthSet,
) -> String {
    match kind {
        PeriodColumn::YearMonthText(_) => {
            let list: Vec<String> = months
                .months()
                .iter()
                .map(|m| d.quote_str(&m.to_string()))
                .collect();
            if list.len() == 1 {
                format!("{col} = {}", list[0])
            } else {
                format!("{col} IN ({})", list.join(", "))
            }
        }
        PeriodColumn::Date(_) => {
            // Half-open date ranges keep index use and partition pruning.
            let parts: Vec<String> = months
                .ranges()
                .iter()
                .map(|(first, last)| {
                    let (y0, m0, d0) = first.start_date();
                    let (y1, m1, d1) = last.end_exclusive_date();
                    format!(
                        "({col} >= '{y0:04}-{m0:02}-{d0:02}' AND {col} < '{y1:04}-{m1:02}-{d1:02}')"
                    )
                })
                .collect();
            if parts.len() == 1 {
                parts[0][1..parts[0].len() - 1].to_string()
            } else {
                parts.join(" OR ")
            }
        }
    }
}

/// Stage table name (quoted).
///
/// PostgreSQL keeps temporary tables in their own schema, so the name is not
/// qualified; MySQL / MariaDB put it in the target's database. Identifier
/// length limits are small (63 bytes / 64 characters) and Japanese names
/// take 3 bytes per character, so the name is a short hash of the target
/// and the run id.
pub(super) fn stage_table_name(d: Dialect, table: &str, load_id: &str) -> String {
    if d == Dialect::Snowflake {
        let safe: String = load_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        return d.quote_name(&match table.rsplit_once('.') {
            Some((prefix, name)) => format!("{prefix}.HOPPIN_STAGE_{name}_{safe}"),
            None => format!("HOPPIN_STAGE_{table}_{safe}"),
        });
    }
    let name = format!(
        "hoppin_stage_{:016x}",
        fnv1a(&format!("{table}\0{load_id}"))
    );
    match (d, table.rsplit_once('.')) {
        (Dialect::MySql | Dialect::MariaDb, Some((db, _))) => {
            format!("{}.{}", d.quote_name(db), d.quote_ident(&name))
        }
        // A `#` name is a temporary table, dropped with the session.
        (Dialect::SqlServer, _) => d.quote_ident(&format!("#{name}")),
        _ => d.quote_ident(&name),
    }
}

pub(super) fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}
