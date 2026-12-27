//! Plans that only add rows.

use super::*;

/// Build an append plan: insert every source row, in one transaction with
/// its history row. Nothing is deleted.
pub fn plan_append(dialect: Dialect, target: &Target, meta: &LoadMeta) -> Result<Plan, PlanError> {
    let c = common(dialect, target, meta)?;
    let d = dialect;
    let Common {
        table,
        stage,
        history,
        cols,
        table_lit,
        load_id_lit,
        files,
        ..
    } = &c;
    let empty = MonthSet::new([]);
    let fp = fingerprint(target, "append", String::new(), &empty, &empty, meta);
    let files = &format!(
        "{files}, {}",
        fp.as_ref().map_or("NULL".into(), |f| d.quote_str(f))
    );
    let mut steps = vec![Step::Sql(d.create_history(history))];
    steps.extend(engine_check(d, &target.table));
    steps.extend([
        Step::Sql(d.drop_stage(stage)),
        Step::Sql(d.create_stage(stage, table)),
        Step::LoadStage {
            stage: stage.clone(),
            columns: target.columns.clone(),
        },
    ]);
    steps.extend(source_total_checks(d, target, stage));
    steps.extend([
        Step::Begin(d.begin().to_string()),
        Step::Sql(format!(
            "INSERT INTO {table} ({cols})\n  SELECT {cols} FROM {stage}"
        )),
        Step::Sql(format!(
            "INSERT INTO {history} ({HISTORY_COLS})\n  \
             SELECT {load_id_lit}, {table_lit}, '(append)', NULL, NULL, {files}, COUNT(*) FROM {stage}"
        )),
        Step::Commit,
        Step::Sql(d.drop_stage(stage)),
    ]);
    let failure_record = FailureRecord {
        dialect: d,
        history: history.clone(),
        values: format!("{load_id_lit}, {table_lit}, '(append)', NULL, NULL, {files}"),
    };
    Ok(Plan {
        dialect: d,
        load_id: meta.load_id.clone(),
        months: MonthSet::new([]),
        deleted: MonthSet::new([]),
        steps,
        failure_record,
        history_ddl: d.create_history(history),
        unchanged_check: None,
    })
}

/// Build a direct append plan: open the transaction, then insert the
/// source rows straight into the target (no stage table) and record the
/// history row. A failure rolls back, so the target keeps its rows; the
/// target is locked for the length of the load instead of only for the
/// final copy. About twice as fast as [`plan_append`] for large loads.
/// Source total checks need a stage, so `target.sum_columns` must be empty.
pub fn plan_append_direct(
    dialect: Dialect,
    target: &Target,
    meta: &LoadMeta,
    truncate: bool,
) -> Result<Plan, PlanError> {
    if let Some(c) = target.sum_columns.first() {
        return Err(PlanError::SumColumnNeedsStage(c.clone()));
    }
    let mut plan = plan_append(dialect, target, meta)?;
    let d = dialect;
    let table = d.quote_name(&target.table);
    let history_head = plan
        .steps
        .iter()
        .find_map(|s| match s {
            Step::Sql(q) if q.contains("'(append)'") => q.split_once(", COUNT(*) FROM "),
            _ => None,
        })
        .map(|(head, _)| format!("{head}, "))
        .expect("the append plan records a history row");
    let mut steps = vec![Step::Sql(plan.history_ddl.clone())];
    steps.extend(engine_check(d, &target.table));
    steps.push(Step::Begin(d.begin().to_string()));
    if truncate {
        steps.extend(table_lock(d, &target.table));
        steps.push(Step::Sql(format!("DELETE FROM {table}")));
    }
    steps.extend([
        Step::LoadStage {
            stage: table,
            columns: target.columns.clone(),
        },
        Step::SqlWithRows(history_head),
        Step::Commit,
    ]);
    plan.steps = steps;
    Ok(plan)
}
