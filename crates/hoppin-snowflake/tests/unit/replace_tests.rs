use super::*;
use hoppin_core::PeriodSpec;

fn target(col: PeriodColumn) -> ReplaceTarget {
    ReplaceTarget {
        table: "SALES.PUBLIC.売上明細".into(),
        period_column: col,
        columns: vec!["対象月".into(), "売上日".into(), "金額".into()],
        history_table: "SALES.PUBLIC.HOPPIN_LOAD_HISTORY".into(),
        sum_columns: vec!["金額".into()],
        max_change: None,
    }
}

fn sql_steps(plan: &ReplacePlan) -> Vec<&str> {
    plan.steps
        .iter()
        .filter_map(|s| match s {
            Step::Sql(q) => Some(q.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn existing_table_plan_uses_no_ddl_and_cleans_work_before_commit() {
    let plan = plan_replace_existing(
        &target(PeriodColumn::YearMonthText("対象月".into())),
        &MonthSet::new([Period::month(2026, 12).unwrap()]),
        &LoadMeta::new("trial"),
        "DB.S.WORK",
    )
    .unwrap();
    let sql = sql_steps(&plan);
    assert!(
        sql.iter()
            .all(|s| !s.starts_with("CREATE") && !s.starts_with("ALTER") && !s.starts_with("DROP"))
    );
    assert!(plan.history_setup[0].starts_with("SELECT load_id"));
    let begin = plan
        .steps
        .iter()
        .position(|step| matches!(step, Step::Sql(sql) if sql == "BEGIN TRANSACTION"))
        .unwrap();
    let copy = plan
        .steps
        .iter()
        .position(|step| matches!(step, Step::LoadStage { .. }))
        .unwrap();
    let deletion = plan
        .steps
        .iter()
        .position(|step| matches!(step, Step::Sql(sql) if sql.starts_with("DELETE FROM")))
        .unwrap();
    assert!(begin < copy && copy < deletion);
    assert_eq!(sql[sql.len() - 2], "DELETE FROM \"DB\".\"S\".\"WORK\"");
    assert_eq!(sql[sql.len() - 1], "COMMIT");
}

#[test]
fn single_month_text_column() {
    let t = target(PeriodColumn::YearMonthText("対象月".into()));
    let p = Period::parse("202611").unwrap();
    let plan = plan_replace_period(
        &t,
        p,
        &LoadMeta {
            load_id: "run-1".into(),
            source_files: vec!["売上明細表_202611.xlsx".into()],
            source_hashes: vec!["sha256:ab12".into()],
            skipped: vec![],
            cleared: vec![],
            read_options: String::new(),
        },
    )
    .unwrap();
    let sql = sql_steps(&plan);
    assert!(sql.contains(&r#"DELETE FROM "SALES"."PUBLIC"."売上明細" WHERE "対象月" = '202611'"#));
    // Delete and insert are inside one transaction.
    let begin = sql.iter().position(|s| *s == "BEGIN TRANSACTION").unwrap();
    let commit = sql.iter().position(|s| *s == "COMMIT").unwrap();
    let delete = sql.iter().position(|s| s.starts_with("DELETE")).unwrap();
    let insert = sql
        .iter()
        .position(|s| s.starts_with("INSERT INTO \"SALES\".\"PUBLIC\".\"売上明細\""))
        .unwrap();
    assert!(begin < delete && delete < insert && insert < commit);
    // Checks and the stage load come before the transaction.
    let load = plan
        .steps
        .iter()
        .position(|s| matches!(s, Step::LoadStage { .. }))
        .unwrap();
    let checks: Vec<usize> = plan
        .steps
        .iter()
        .enumerate()
        .filter(|(_, s)| matches!(s, Step::ExpectZero { .. }))
        .map(|(i, _)| i)
        .collect();
    let begin_step = plan
        .steps
        .iter()
        .position(|s| *s == Step::Sql("BEGIN TRANSACTION".into()))
        .unwrap();
    let commit_step = plan
        .steps
        .iter()
        .position(|s| *s == Step::Sql("COMMIT".into()))
        .unwrap();
    // Two stage checks before the transaction, then count + sum
    // reconciliation inside it.
    assert_eq!(checks.len(), 4);
    assert!(checks[..2].iter().all(|&i| load < i && i < begin_step));
    assert!(
        checks[2..]
            .iter()
            .all(|&i| begin_step < i && i < commit_step)
    );
}

#[test]
fn year_and_relative_months() {
    let t = target(PeriodColumn::YearMonthText("対象月".into()));
    let year = plan_replace_period(&t, Period::Year(2026), &LoadMeta::new("r")).unwrap();
    assert!(year.to_sql_script().contains("'202601', '202602'"));
    assert!(year.to_sql_script().contains("'202612')"));

    let months = PeriodSpec::parse("this-month,last-month")
        .unwrap()
        .resolve((2027, 1));
    let plan = plan_replace(&t, &months, &LoadMeta::new("r")).unwrap();
    assert!(
        sql_steps(&plan)
            .iter()
            .any(|s| s.ends_with(r#"WHERE "対象月" IN ('202612', '202701')"#))
    );
}

#[test]
fn date_column_uses_ranges() {
    let t = target(PeriodColumn::Date("売上日".into()));
    let months = PeriodSpec::parse("202611,202612,202603")
        .unwrap()
        .resolve((2026, 1));
    let plan = plan_replace(&t, &months, &LoadMeta::new("r")).unwrap();
    let script = plan.to_sql_script();
    assert!(script.contains(
            r#"("売上日" >= '2026-03-01' AND "売上日" < '2026-04-01') OR ("売上日" >= '2026-11-01' AND "売上日" < '2027-01-01')"#
        ));
    assert!(script.contains(r#"TO_CHAR("売上日", 'YYYYMM')"#));

    let one = plan_replace_period(&t, Period::Year(2026), &LoadMeta::new("r")).unwrap();
    assert!(
        sql_steps(&one)
            .iter()
            .any(|s| s.ends_with(r#"WHERE "売上日" >= '2026-01-01' AND "売上日" < '2027-01-01'"#))
    );
}

#[test]
fn quoting() {
    assert_eq!(quote_ident(r#"a"b"#), r#""a""b""#);
    assert_eq!(quote_name("db.sch.表"), r#""db"."sch"."表""#);
    assert_eq!(quote_str("O'Brien\\x"), r"'O''Brien\\x'");
    assert_eq!(
        stage_table_name("db.s.t", "2026-12-16T00:00"),
        "db.s.HOPPIN_STAGE_t_2026_12_16T00_00"
    );
}

#[test]
fn single_days_on_a_date_column() {
    let t = target(PeriodColumn::Date("売上日".into()));
    let days = PeriodSpec::parse("20261216,20261214")
        .unwrap()
        .resolve_on((2000, 1, 1));
    let plan = plan_replace(&t, &days, &LoadMeta::new("r")).unwrap();
    let sql = plan.to_sql_script();
    assert!(sql.contains(
            r#"WHERE ("売上日" >= '2026-12-14' AND "売上日" < '2026-12-15') OR ("売上日" >= '2026-12-16' AND "売上日" < '2026-12-17')"#
        ), "{sql}");
    assert!(sql.contains(r#"TO_CHAR("売上日", 'YYYYMMDD')"#), "{sql}");
    assert!(sql.contains("('20261214'), ('20261216')"), "{sql}");
    let text = target(PeriodColumn::YearMonthText("対象月".into()));
    let e = plan_replace(&text, &days, &LoadMeta::new("r")).unwrap_err();
    assert!(matches!(e, PlanError::DaysNeedDateColumn(_)));
}

#[test]
fn records_skipped_months() {
    let t = target(PeriodColumn::YearMonthText("対象月".into()));
    let meta = LoadMeta {
        load_id: "r".into(),
        source_files: vec!["売上明細表_202611.xlsx".into()],
        source_hashes: vec![],
        skipped: vec![Period::month(2026, 12).unwrap()],
        cleared: vec![],
        read_options: String::new(),
    };
    let plan = plan_replace_period(&t, Period::month(2026, 11).unwrap(), &meta).unwrap();
    let script = plan.to_sql_script();
    assert!(
        script.contains("'202611', '202612', NULL, '売上明細表_202611.xlsx'"),
        "{script}"
    );
    // Skipped months are never deleted.
    assert!(script.contains(r#"WHERE "対象月" = '202611'"#));
    assert!(!script.contains(r#"DELETE FROM "SALES"."PUBLIC"."売上明細" WHERE "対象月" IN"#));
    let none = plan_replace_period(&t, Period::Year(2026), &LoadMeta::new("r")).unwrap();
    assert!(
        none.to_sql_script()
            .contains("'202601-202612', NULL, NULL, ''")
    );
}

/// `--on-missing delete`: a month with no file is deleted but must not be
/// required in the stage checks (regression for the 0.0.1 plan).
#[test]
fn cleared_months_are_deleted_but_not_required() {
    let t = target(PeriodColumn::YearMonthText("対象月".into()));
    let meta = LoadMeta {
        load_id: "r".into(),
        source_files: vec!["売上明細表_202611.xlsx".into()],
        source_hashes: vec![],
        skipped: vec![],
        cleared: vec![Period::month(2026, 10).unwrap()],
        read_options: String::new(),
    };
    let plan = plan_replace_period(&t, Period::month(2026, 11).unwrap(), &meta).unwrap();
    assert_eq!(plan.deleted.label(), "202610-202611");
    let script = plan.to_sql_script();
    assert!(script.contains(
        r#"DELETE FROM "SALES"."PUBLIC"."売上明細" WHERE "対象月" IN ('202610', '202611')"#
    ));
    for step in &plan.steps {
        if let Step::ExpectZero { sql, .. } = step {
            assert!(
                !sql.contains("202610"),
                "cleared month required by check: {sql}"
            );
            assert!(sql.contains("202611"));
        }
    }
    assert!(script.contains("'202611', NULL, '202610', '売上明細表_202611.xlsx'"));
}

#[test]
fn only_cleared_months_skip_the_stage() {
    let t = target(PeriodColumn::Date("売上日".into()));
    let meta = LoadMeta {
        cleared: vec![Period::month(2026, 10).unwrap()],
        ..LoadMeta::new("r")
    };
    let plan = plan_replace(&t, &MonthSet::new([]), &meta).unwrap();
    assert!(
        !plan
            .steps
            .iter()
            .any(|s| matches!(s, Step::LoadStage { .. } | Step::ExpectZero { .. }))
    );
    let script = plan.to_sql_script();
    assert!(!script.contains("HOPPIN_STAGE"));
    assert!(script.contains(r#"WHERE "売上日" >= '2026-10-01' AND "売上日" < '2026-11-01'"#));
    assert!(script.contains("'(none)', NULL, '202610', '', '', 'sha256:"));
}

#[test]
fn rejects_empty_input() {
    let t = target(PeriodColumn::YearMonthText("対象月".into()));
    assert_eq!(
        plan_replace(&t, &MonthSet::new([]), &LoadMeta::new("r")),
        Err(PlanError::NoMonths)
    );
    let mut t4 = t.clone();
    t4.sum_columns = vec!["数量".into()];
    assert_eq!(
        plan_replace_period(&t4, Period::Year(2026), &LoadMeta::new("r")),
        Err(PlanError::SumColumnNotLoaded("数量".into()))
    );
    let mut t3 = t.clone();
    t3.columns = vec!["金額".into()];
    assert_eq!(
        plan_replace_period(&t3, Period::Year(2026), &LoadMeta::new("r")),
        Err(PlanError::PeriodColumnNotLoaded("対象月".into()))
    );
    let mut t2 = t.clone();
    t2.columns.clear();
    assert_eq!(
        plan_replace_period(&t2, Period::Year(2026), &LoadMeta::new("r")),
        Err(PlanError::NoColumns)
    );
}

#[test]
fn duplicate_columns_are_rejected() {
    let mut t = target(PeriodColumn::YearMonthText("対象月".into()));
    t.columns.push("金額".into());
    assert_eq!(
        plan_replace_period(&t, Period::Year(2026), &LoadMeta::new("r")),
        Err(PlanError::DuplicateColumn("金額".into()))
    );
    let mut t = target(PeriodColumn::YearMonthText("対象月".into()));
    t.sum_columns = vec!["金額".into(), "金額".into()];
    assert_eq!(
        plan_replace_period(&t, Period::Year(2026), &LoadMeta::new("r")),
        Err(PlanError::DuplicateSumColumn("金額".into()))
    );
}

#[test]
fn fingerprint_covers_months_deleted_without_files() {
    // Review 0.1.0 P0-2: the same November file, first with October
    // skipped, then with October deleted (--on-missing delete). The
    // second run must not be skipped as "unchanged".
    let t = target(PeriodColumn::YearMonthText("対象月".into()));
    let nov: MonthSet = Period::month(2026, 11).unwrap().into();
    let meta = |cleared: Vec<Period>| LoadMeta {
        source_files: vec!["売上_202611.csv".into()],
        source_hashes: vec!["sha256:ab".into()],
        cleared,
        ..LoadMeta::new("r")
    };
    let skip = plan_replace(&t, &nov, &meta(vec![])).unwrap();
    let delete = plan_replace(&t, &nov, &meta(vec![Period::month(2026, 10).unwrap()])).unwrap();
    assert_ne!(skip.unchanged_check, delete.unchanged_check);
    assert_ne!(
        skip.record.fingerprint(None),
        delete.record.fingerprint(None)
    );
    // Same inputs → same fingerprint, whatever the run id.
    let again = plan_replace(
        &t,
        &nov,
        &LoadMeta {
            load_id: "other".into(),
            ..meta(vec![])
        },
    )
    .unwrap();
    assert_eq!(skip.unchanged_check, again.unchanged_check);
    // Read settings and columns count too.
    let opts = plan_replace(
        &t,
        &nov,
        &LoadMeta {
            read_options: "encoding=cp932".into(),
            ..meta(vec![])
        },
    )
    .unwrap();
    assert_ne!(skip.unchanged_check, opts.unchanged_check);
    let mut t2 = t.clone();
    t2.columns.push("得意先".into());
    let cols = plan_replace(&t2, &nov, &meta(vec![])).unwrap();
    assert_ne!(skip.unchanged_check, cols.unchanged_check);
}
