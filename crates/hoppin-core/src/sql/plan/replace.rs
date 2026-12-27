//! The plan that replaces periods.

use super::*;

/// Build a period replace plan: load `months` from the source and delete
/// `months` plus `meta.cleared` from the target, in one transaction.
///
/// Only `months` must have rows in the source; cleared months are deleted
/// without replacement.
pub fn plan_replace(
    dialect: Dialect,
    target: &Target,
    period_column: &PeriodColumn,
    months: &MonthSet,
    meta: &LoadMeta,
) -> Result<Plan, PlanError> {
    let deleted = MonthSet::new(
        months
            .months()
            .iter()
            .copied()
            .chain(meta.cleared.iter().copied()),
    );
    if deleted.is_empty() {
        return Err(PlanError::NoMonths);
    }
    let c = common(dialect, target, meta)?;
    let d = dialect;
    if !target.columns.iter().any(|x| x == period_column.name()) {
        return Err(PlanError::PeriodColumnNotLoaded(
            period_column.name().to_string(),
        ));
    }
    let days = deleted.granularity() == Some(Granularity::Day);
    if days && let PeriodColumn::YearMonthText(c) = period_column {
        return Err(PlanError::DaysNeedDateColumn(c.clone()));
    }
    let col = d.quote_ident(period_column.name());
    let month_expr = match period_column {
        PeriodColumn::YearMonthText(_) => d.year_month_of_text(&col),
        PeriodColumn::Date(_) if days => d.date_text_of_date(&col),
        PeriodColumn::Date(_) => d.year_month_of_date(&col),
    };
    let in_months = months_predicate(d, period_column, &col, months);
    let in_deleted = months_predicate(d, period_column, &col, &deleted);
    let label_set = |ps: &[Period]| {
        if ps.is_empty() {
            "NULL".to_string()
        } else {
            d.quote_str(&MonthSet::new(ps.iter().copied()).label())
        }
    };
    let label = d.quote_str(&or_none(months));
    let skipped = label_set(&meta.skipped);
    let cleared = label_set(&meta.cleared);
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

    let has_input = !months.is_empty();
    let fp = fingerprint(
        target,
        "period-replace",
        match period_column {
            PeriodColumn::YearMonthText(c) => format!("month-text:{c}"),
            PeriodColumn::Date(c) => format!("date:{c}"),
        },
        months,
        &deleted,
        meta,
    );
    // Any other load since (even of other months) changes the newest row, so
    // a needed run is never skipped.
    let unchanged_check = fp
        .as_ref()
        .filter(|_| !meta.source_files.is_empty())
        .map(|fp| {
            format!(
                "SELECT COUNT(*) FROM (\n  {}\n) last_load \
             WHERE fingerprint = {}",
                d.select_first(
                    "fingerprint",
                    &format!(
                        "FROM {history}\n  \
                         WHERE target_table = {table_lit} AND status = 'success'\n  \
                         ORDER BY loaded_at DESC"
                    )
                ),
                d.quote_str(fp)
            )
        });
    let files = &format!(
        "{files}, {}",
        fp.as_ref().map_or("NULL".into(), |f| d.quote_str(f))
    );
    let mut steps = vec![Step::Sql(d.create_history(history))];
    steps.extend(engine_check(d, &target.table));
    if has_input {
        let month_list: Vec<String> = months.months().iter().map(|m| m.to_string()).collect();
        steps.extend([
            Step::Sql(d.drop_stage(stage)),
            Step::Sql(d.create_stage(stage, table)),
            Step::LoadStage {
                stage: stage.clone(),
                columns: target.columns.clone(),
            },
            Step::ExpectZero {
                sql: format!(
                    "SELECT COUNT(*) FROM {stage} WHERE {col} IS NULL OR NOT ({in_months})"
                ),
                reason: "stage has rows outside the months being loaded, or with an empty period column \
                         (total lines of reports often have one: --skip-total-rows or \
                         --skip-rows leaves them out)"
                    .into(),
            },
            Step::ExpectZero {
                sql: format!(
                    "SELECT COUNT(*) FROM {}\n  \
                     WHERE m.ym NOT IN (SELECT DISTINCT {month_expr} FROM {stage} WHERE {col} IS NOT NULL)",
                    d.text_list_table(&month_list)
                ),
                reason: "a month being loaded has no rows in the source".into(),
            },
        ]);
        steps.extend(source_total_checks(d, target, stage));
        if let Some(max_percent) = target.max_change {
            let checks = change_checks(
                d,
                table,
                stage,
                months,
                &target.sum_columns,
                |c| d.quote_ident(c),
                |m| months_predicate(d, period_column, &col, m),
            );
            steps.extend(checks.into_iter().map(Step::CompareExisting));
            steps.push(Step::EnforceMaxChange { max_percent });
        }
    }
    steps.push(Step::Begin(d.begin().to_string()));
    steps.extend(table_lock(d, &target.table));
    steps.push(Step::Sql(format!("DELETE FROM {table} WHERE {in_deleted}")));
    if has_input {
        steps.push(Step::Sql(format!(
            "INSERT INTO {table} ({cols})\n  SELECT {cols} FROM {stage}"
        )));
        // Reconcile inside the transaction, so a mismatch rolls back.
        steps.push(Step::ExpectZero {
            sql: format!(
                "SELECT (SELECT COUNT(*) FROM {table} WHERE {in_months})\n  \
                 - (SELECT COUNT(*) FROM {stage}){}",
                d.from_dual()
            ),
            reason: "row count in the target does not match the source".into(),
        });
        for s in &target.sum_columns {
            let q = d.quote_ident(s);
            steps.push(Step::ExpectZero {
                sql: d.zero_if_equal(
                    &format!("(SELECT SUM({q}) FROM {table} WHERE {in_months})"),
                    &format!("(SELECT SUM({q}) FROM {stage})"),
                ),
                reason: format!("total of {s} in the target does not match the source"),
            });
        }
        steps.push(Step::Sql(format!(
            "INSERT INTO {history} ({HISTORY_COLS})\n  \
             SELECT {load_id_lit}, {table_lit}, {label}, {skipped}, {cleared}, {files}, COUNT(*) FROM {stage}"
        )));
    } else {
        steps.push(Step::Sql(format!(
            "INSERT INTO {history} ({HISTORY_COLS})\n  \
             VALUES ({load_id_lit}, {table_lit}, {label}, {skipped}, {cleared}, {files}, 0)"
        )));
    }
    steps.push(Step::Commit);
    if has_input {
        steps.push(Step::Sql(d.drop_stage(stage)));
    }
    let failure_record = FailureRecord {
        dialect: d,
        history: history.clone(),
        values: format!("{load_id_lit}, {table_lit}, {label}, {skipped}, {cleared}, {files}"),
    };
    Ok(Plan {
        dialect: d,
        load_id: meta.load_id.clone(),
        months: months.clone(),
        deleted,
        steps,
        failure_record,
        history_ddl: d.create_history(history),
        unchanged_check,
    })
}
