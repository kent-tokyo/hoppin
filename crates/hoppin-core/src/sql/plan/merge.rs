//! Plans that merge rows by key.

use super::*;

/// How [`plan_merge`] writes the source rows, matched to the target by key
/// columns (compared with `=`, so a row with an empty key matches nothing,
/// as in Apache Hop).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeMode {
    /// Update the rows whose key exists, insert the others.
    Upsert,
    /// Update the rows whose key exists; a source row with no match stops
    /// the load before anything is changed.
    Update,
    /// Delete the rows whose key is in the source.
    Delete,
    /// Insert the rows whose key is not in the table yet and leave the
    /// existing ones as they are (MySQL `INSERT IGNORE`, Hop bulk loader
    /// `IGNORE`).
    InsertNew,
}

impl MergeMode {
    pub fn name(self) -> &'static str {
        match self {
            MergeMode::Upsert => "upsert",
            MergeMode::Update => "update",
            MergeMode::Delete => "delete",
            MergeMode::InsertNew => "insert-new",
        }
    }
}

/// Build an upsert / update / delete plan: load the source into a stage
/// table, check that no key appears twice there, then change the target in
/// one transaction with its history row. `update` lists the columns to
/// overwrite on a match (empty: every loaded column but the keys).
pub fn plan_merge(
    dialect: Dialect,
    target: &Target,
    meta: &LoadMeta,
    mode: MergeMode,
    keys: &[String],
    update: &[String],
) -> Result<Plan, PlanError> {
    plan_merge_inner(dialect, target, meta, mode, keys, update, None)
}

/// Like `plan_merge`, but avoid UPDATE when every loaded non-key value is
/// identical. Used by replaying lookback windows to avoid no-op triggers.
pub fn plan_merge_changed(
    dialect: Dialect,
    target: &Target,
    meta: &LoadMeta,
    mode: MergeMode,
    keys: &[String],
    update: &[String],
    numeric_columns: &[String],
) -> Result<Plan, String> {
    if !matches!(
        dialect,
        Dialect::Sqlite | Dialect::Postgres | Dialect::MySql
    ) {
        return Err("change-only upsert is not supported by this database".into());
    }
    plan_merge_inner(
        dialect,
        target,
        meta,
        mode,
        keys,
        update,
        Some(numeric_columns),
    )
    .map_err(|e| e.to_string())
}

pub(super) fn plan_merge_inner(
    dialect: Dialect,
    target: &Target,
    meta: &LoadMeta,
    mode: MergeMode,
    keys: &[String],
    update: &[String],
    numeric_columns: Option<&[String]>,
) -> Result<Plan, PlanError> {
    let skip_unchanged = numeric_columns.is_some();
    if keys.is_empty() {
        return Err(PlanError::NoKeys);
    }
    for c in keys.iter().chain(update) {
        if !target.columns.contains(c) {
            return Err(PlanError::KeyNotLoaded(c.clone()));
        }
    }
    let mut plan = plan_append(dialect, target, meta)?;
    let d = dialect;
    let c = common(d, target, meta)?;
    let (table, stage) = (&c.table, &c.stage);
    let q = |x: &String| d.quote_ident(x);
    let on = keys
        .iter()
        .map(|k| {
            let name = q(k);
            if numeric_columns.is_some_and(|columns| !columns.contains(k)) {
                match d {
                    Dialect::Sqlite => format!("CAST(t.{name} AS BLOB) = CAST(s.{name} AS BLOB)"),
                    Dialect::Postgres => format!("CAST(t.{name} AS TEXT) COLLATE \"C\" = CAST(s.{name} AS TEXT) COLLATE \"C\""),
                    Dialect::MySql => format!("CAST(t.{name} AS BINARY) = CAST(s.{name} AS BINARY)"),
                    _ => unreachable!("checked change detection dialect"),
                }
            } else { format!("t.{name} = s.{name}") }
        })
        .collect::<Vec<_>>()
        .join(" AND ");
    let key_list = keys
        .iter()
        .map(|key| {
            let name = q(key);
            if numeric_columns.is_some_and(|columns| !columns.contains(key)) {
                match d {
                    Dialect::Sqlite => format!("CAST({name} AS BLOB)"),
                    Dialect::Postgres => format!("CAST({name} AS TEXT) COLLATE \"C\""),
                    Dialect::MySql => format!("CAST({name} AS BINARY)"),
                    _ => unreachable!("checked change detection dialect"),
                }
            } else {
                name
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let set_cols: Vec<&String> = if update.is_empty() {
        target
            .columns
            .iter()
            .filter(|c| !keys.contains(c))
            .collect()
    } else {
        update.iter().collect()
    };
    let difference = if skip_unchanged {
        set_cols.iter().map(|column| {
            let name = q(column);
            let numeric = numeric_columns.is_some_and(|columns| columns.contains(column));
            match d {
                Dialect::Sqlite => format!("(typeof(t.{name}) <> typeof(s.{name}) OR CASE WHEN typeof(t.{name}) IN ('integer','real') THEN t.{name} IS NOT s.{name} ELSE CAST(t.{name} AS BLOB) IS NOT CAST(s.{name} AS BLOB) END)"),
                Dialect::Postgres if numeric => format!("t.{name} IS DISTINCT FROM s.{name}"),
                Dialect::Postgres => format!("CAST(t.{name} AS TEXT) COLLATE \"C\" IS DISTINCT FROM CAST(s.{name} AS TEXT) COLLATE \"C\""),
                Dialect::MySql if numeric => format!("NOT (t.{name} <=> s.{name})"),
                Dialect::MySql => format!("NOT (CAST(t.{name} AS BINARY) <=> CAST(s.{name} AS BINARY))"),
                _ => unreachable!("checked change detection dialect"),
            }
        }).collect::<Vec<_>>().join(" OR ")
    } else {
        String::new()
    };
    let mut writes = Vec::new();
    if matches!(mode, MergeMode::Upsert | MergeMode::Update) && !set_cols.is_empty() {
        writes.push(if d.is_mysql_family() {
            let set = set_cols
                .iter()
                .map(|c| format!("t.{} = s.{}", q(c), q(c)))
                .collect::<Vec<_>>()
                .join(", ");
            let condition = if skip_unchanged { format!(" WHERE ({difference})") } else { String::new() };
            format!("UPDATE {table} t JOIN {stage} s ON {on}\n  SET {set}{condition}")
        } else if d == Dialect::SqlServer {
            let set = set_cols
                .iter()
                .map(|c| format!("t.{} = s.{}", q(c), q(c)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("UPDATE t SET {set}\n  FROM {table} t JOIN {stage} s ON {on}")
        } else if d == Dialect::Oracle {
            let set = set_cols
                .iter()
                .map(|c| format!("t.{} = s.{}", q(c), q(c)))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "MERGE INTO {table} t USING {stage} s ON ({on})\n  WHEN MATCHED THEN UPDATE SET {set}"
            )
        } else {
            let set = set_cols
                .iter()
                .map(|c| format!("{} = s.{}", q(c), q(c)))
                .collect::<Vec<_>>()
                .join(", ");
            // SQLite needs AS for an UPDATE/DELETE alias.
            let condition = if skip_unchanged { format!(" AND ({difference})") } else { String::new() };
            format!("UPDATE {table} AS t SET {set}\n  FROM {stage} AS s WHERE {on}{condition}")
        });
    }
    if matches!(mode, MergeMode::Upsert | MergeMode::InsertNew) {
        let s_cols = target
            .columns
            .iter()
            .map(|c| format!("s.{}", q(c)))
            .collect::<Vec<_>>()
            .join(", ");
        writes.push(format!(
            "INSERT INTO {table} ({})\n  SELECT {s_cols} FROM {stage} s\n  \
             WHERE NOT EXISTS (SELECT 1 FROM {table} t WHERE {on})",
            c.cols
        ));
    }
    if mode == MergeMode::Delete {
        writes.push(if d.is_mysql_family() || d == Dialect::SqlServer {
            format!("DELETE t FROM {table} t JOIN {stage} s ON {on}")
        } else if d == Dialect::Oracle {
            // Oracle rejects AS before a table alias.
            format!("DELETE FROM {table} t\n  WHERE EXISTS (SELECT 1 FROM {stage} s WHERE {on})")
        } else {
            format!(
                "DELETE FROM {table} AS t\n  WHERE EXISTS (SELECT 1 FROM {stage} AS s WHERE {on})"
            )
        });
    }
    let mut checks = vec![Step::ExpectZero {
        sql: format!(
            "SELECT COUNT(*) FROM (SELECT {key_list} FROM {stage}\n  \
             GROUP BY {key_list} HAVING COUNT(*) > 1) dup"
        ),
        reason: format!(
            "the source has the same key ({}) more than once; remove the duplicates \
             (for example with a unique step) so each row changes one target row",
            keys.join(", ")
        ),
    }];
    if mode == MergeMode::Update {
        checks.push(Step::ExpectZero {
            sql: format!(
                "SELECT COUNT(*) FROM {stage} s\n  \
                 WHERE NOT EXISTS (SELECT 1 FROM {table} t WHERE {on})"
            ),
            reason: format!(
                "source rows have no matching key ({}) in {}; use mode = \"upsert\" to add them",
                keys.join(", "),
                target.table
            ),
        });
    }
    // MySQL joins the stage to the target row by row. Without an index on
    // either side that is quadratic (200k rows ran for over 10 minutes), so
    // index the stage's keys after loading it.
    if d.is_mysql_family() {
        let load = plan
            .steps
            .iter()
            .position(|s| matches!(s, Step::LoadStage { .. }))
            .expect("an append plan loads a stage");
        plan.steps.insert(
            load + 1,
            Step::FirstThatWorks(stage_indexes(d, stage, keys)),
        );
    }
    // Swap the append plan's insert for the writes and the checks; its
    // history row says which mode ran.
    let begin = plan
        .steps
        .iter()
        .position(|s| matches!(s, Step::Begin(_)))
        .expect("an append plan opens a transaction");
    let insert = begin + 1;
    plan.steps.remove(insert);
    for (i, w) in writes.into_iter().enumerate() {
        plan.steps.insert(insert + i, Step::Sql(w));
    }
    for (i, check) in checks.into_iter().enumerate() {
        plan.steps.insert(begin + i, check);
    }
    let after_begin = 1 + plan
        .steps
        .iter()
        .position(|s| matches!(s, Step::Begin(_)))
        .expect("an append plan opens a transaction");
    plan.steps
        .splice(after_begin..after_begin, table_lock(d, &target.table));
    let label = format!("'({})'", mode.name());
    for step in &mut plan.steps {
        if let Step::Sql(q) = step
            && q.contains("'(append)'")
        {
            *q = q.replacen("'(append)'", &label, 1);
        }
    }
    plan.failure_record.values = plan.failure_record.values.replacen("'(append)'", &label, 1);
    Ok(plan)
}

/// `ALTER TABLE` statements indexing a stage table's keys, best first: all
/// keys, then one key (TEXT columns need a prefix length, others refuse one).
fn stage_indexes(d: Dialect, stage: &str, keys: &[String]) -> Vec<String> {
    let names: Vec<String> = keys.iter().map(|k| d.quote_ident(k)).collect();
    let add = |columns: String| format!("ALTER TABLE {stage} ADD INDEX ({columns})");
    let mut out = vec![add(names.join(", "))];
    if names.len() > 1 {
        out.extend(names.iter().map(|n| add(n.clone())));
    }
    out.extend(names.iter().map(|n| add(format!("{n}(191)"))));
    out
}

#[cfg(test)]
mod stage_index_tests {
    use super::*;

    #[test]
    fn mysql_stage_keys_are_indexed_with_fallbacks() {
        let sqls = stage_indexes(Dialect::MySql, "`s`", &["id".into(), "code".into()]);
        assert_eq!(sqls[0], "ALTER TABLE `s` ADD INDEX (`id`, `code`)");
        assert_eq!(sqls[1], "ALTER TABLE `s` ADD INDEX (`id`)");
        assert_eq!(sqls[3], "ALTER TABLE `s` ADD INDEX (`id`(191))");
        assert_eq!(sqls.len(), 5);
    }
}
