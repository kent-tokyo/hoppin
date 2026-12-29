#[test]
fn profile_flags_are_parsed() {
    let args = super::parse_args(&["--profile-output".into(), "timings.json".into()])
        .unwrap()
        .unwrap();
    assert!(args.profile);
    assert_eq!(args.profile_output.as_deref(), Some("timings.json"));
    let args = super::parse_args(&["--profile".into()]).unwrap().unwrap();
    assert!(args.profile);
    assert!(args.profile_output.is_none());
    assert!(super::parse_args(&["--profile-output".into()]).is_err());
}
use super::*;

fn args(s: &[&str]) -> Vec<String> {
    s.iter().map(|x| x.to_string()).collect()
}

const BASE: [&str; 6] = [
    "--table",
    "DB.S.売上明細",
    "--month-column",
    "対象月",
    "--columns",
    "対象月,金額",
];

#[test]
fn max_change_compares_each_month_before_the_delete() {
    let mut a = args(&BASE);
    a.extend(args(&[
        "--period",
        "202611",
        "--sum-columns",
        "金額",
        "--max-change",
        "30%",
        "売上明細表_202611.xlsx",
    ]));
    let out = run(&a).unwrap();
    assert!(out.contains("-- [compare] 202611 rows"), "{out}");
    assert!(out.contains("-- [compare] 202611 金額"), "{out}");
    assert!(out.contains("changes by more than 30%"), "{out}");
    let compare = out.find("-- [compare]").unwrap();
    let delete = out.find("DELETE FROM").unwrap();
    assert!(compare < delete);

    let mut bad = args(&BASE);
    bad.extend(args(&[
        "--period",
        "202611",
        "--max-change",
        "三割",
        "a_202611.csv",
    ]));
    let e = run(&bad).unwrap_err();
    assert!(e.contains("--max-change 30"), "{e}");
    assert!(e.contains("三割"), "{e}");
}

#[test]
fn skip_rows_are_shown_in_the_plan_and_bad_rules_explained() {
    let mut a = args(&BASE);
    a.extend(args(&[
        "--period",
        "202611",
        "--skip-total-rows",
        "--skip-rows",
        "売上番号=",
        "売上明細表_202611.xlsx",
    ]));
    let p = prepare(&a).unwrap();
    assert!(
        p.text
            .contains("-- rows skipped while reading: total row; 売上番号 is empty"),
        "{}",
        p.text
    );
    assert_eq!(p.row_filter.rules().len(), 2);
    let mut bad = args(&BASE);
    bad.extend(args(&[
        "--period",
        "202611",
        "--skip-rows",
        "合計",
        "a_202611.csv",
    ]));
    let e = run(&bad).unwrap_err();
    assert!(e.contains("--skip-rows 店舗=合計"), "{e}");
}

#[test]
fn daily_job_this_and_last_month() {
    let mut a = args(&BASE);
    a.extend(args(&[
        "--period",
        "this-month,last-month",
        "--today",
        "202701",
        "売上明細表_202611.xlsx",
        "売上明細表_202612.xlsx",
        "売上明細表_202701.xlsx",
    ]));
    let out = run(&a).unwrap();
    assert!(out.contains("-- months: 202612-202701"));
    assert!(out.contains("-- file: 売上明細表_202612.xlsx"));
    assert!(!out.contains("-- file: 売上明細表_202611.xlsx"));
    assert!(out.contains(r#"WHERE "対象月" IN ('202612', '202701')"#));
}

const DAY_BASE: [&str; 6] = [
    "--table",
    "DB.S.売上明細",
    "--date-column",
    "売上日",
    "--columns",
    "売上日,金額",
];

#[test]
fn daily_files_replace_single_days() {
    let mut a = args(&DAY_BASE);
    a.extend(args(&[
        "--period",
        "today,yesterday",
        "--today",
        "20270101",
        "売上_20261230.csv",
        "売上_20261231.csv",
        "売上_20270101.csv",
    ]));
    let out = run(&a).unwrap();
    assert!(
        out.contains("-- days: 20261231-20270101 (run date 20270101)"),
        "{out}"
    );
    assert!(out.contains("-- file: 売上_20261231.csv (20261231)"));
    assert!(!out.contains("-- file: 売上_20261230.csv"));
    assert!(out.contains(
            r#"DELETE FROM "DB"."S"."売上明細" WHERE "売上日" >= '2026-12-31' AND "売上日" < '2027-01-02'"#
        ), "{out}");
    assert!(out.contains("TO_CHAR(\"売上日\", 'YYYYMMDD')"), "{out}");
}

#[test]
fn missing_day_is_left_unchanged_by_default() {
    let mut a = args(&DAY_BASE);
    a.extend(args(&[
        "--period",
        "today,yesterday",
        "--today",
        "20261216",
        "売上_20261215.csv",
    ]));
    // Today's file is not there yet: today's rows are not touched.
    let out = run(&a).unwrap();
    assert!(
        out.contains("skipped day(s) with no file, left unchanged: 20261216"),
        "{out}"
    );
    assert!(
        out.contains(r#"WHERE "売上日" >= '2026-12-15' AND "売上日" < '2026-12-16'"#),
        "{out}"
    );
    assert!(!out.contains("'2026-12-17'"), "{out}");
    // No file at all: nothing is deleted.
    let mut none = args(&DAY_BASE);
    none.extend(args(&[
        "--period",
        "today",
        "--today",
        "20261216",
        "売上_20261215.csv",
    ]));
    let out = run(&none).unwrap();
    assert!(
        out.contains("nothing to load: no file for any selected day"),
        "{out}"
    );
    assert!(!out.contains("DELETE"), "{out}");
    // --on-missing error stops.
    let mut err = a.clone();
    err.extend(args(&["--on-missing", "error"]));
    assert!(
        run(&err)
            .unwrap_err()
            .contains("no file for day(s) 20261216")
    );
}

#[test]
fn day_file_names_that_cannot_be_read_stop() {
    let mut a = args(&DAY_BASE);
    // A monthly file name has no day: never treat it as a missing day.
    a.extend(args(&[
        "--period",
        "today,yesterday",
        "--today",
        "20261216",
        "売上_20261216.csv",
        "売上_202612.csv",
    ]));
    let e = run(&a).unwrap_err();
    assert!(
        e.contains("cannot read a YYYYMMDD day from file name(s): 売上_202612.csv"),
        "{e}"
    );
    let mut b = args(&DAY_BASE);
    b.extend(args(&[
        "--period",
        "today",
        "--today",
        "20261216",
        "売上_20261215_修正20261216.csv",
    ]));
    let e = run(&b).unwrap_err();
    assert!(e.contains("more than one day"), "{e}");
    assert!(e.contains("{YYYYMMDD}"), "{e}");
}

#[test]
fn day_periods_need_a_date_column_and_a_day() {
    let mut a = args(&BASE);
    a.extend(args(&[
        "--period",
        "yesterday",
        "--today",
        "20261216",
        "売上_20261215.csv",
    ]));
    assert!(run(&a).unwrap_err().contains("needs --date-column"));
    let mut b = args(&DAY_BASE);
    b.extend(args(&[
        "--period",
        "yesterday",
        "--today",
        "202612",
        "売上_20261215.csv",
    ]));
    assert!(run(&b).unwrap_err().contains("--today must be a day"));
    let mut c = args(&DAY_BASE);
    c.extend(args(&["--period", "today,this-month", "売上_20261215.csv"]));
    assert!(run(&c).unwrap_err().contains("cannot be mixed"));
    let mut d = args(&DAY_BASE);
    d.extend(args(&[
        "--period",
        "today",
        "--today",
        "20261216",
        "--period-from-name",
        "pattern:売上_{YYYYMM}*.csv",
        "売上_20261216.csv",
    ]));
    assert!(run(&d).unwrap_err().contains("{YYYYMMDD}"));
    // A month run still accepts a full date for --today.
    let mut m = args(&BASE);
    m.extend(args(&[
        "--period",
        "this-month",
        "--today",
        "20261216",
        "売上明細表_202612.xlsx",
    ]));
    assert!(
        run(&m)
            .unwrap()
            .contains("-- months: 202612 (run month 202612)")
    );
}

#[test]
fn missing_months_skip_error_or_delete() {
    let mut a = args(&BASE);
    a.extend(args(&[
        "--period",
        "this-month,last-month",
        "--today",
        "202612",
        "売上明細表_202611.xlsx",
    ]));
    // Default: skip this month (no file yet), still load last month.
    let out = run(&a).unwrap();
    assert!(out.contains("left unchanged: 202612"), "{out}");
    assert!(out.contains(r#"DELETE FROM "DB"."S"."売上明細" WHERE "対象月" = '202611'"#));
    assert!(!out.contains("'202612')"));

    let mut e = a.clone();
    e.extend(args(&["--on-missing", "error"]));
    assert!(run(&e).unwrap_err().contains("202612"));

    let mut d = a.clone();
    d.push("--allow-missing".into());
    let out = run(&d).unwrap();
    assert!(out.contains("WARNING: no file for 202612"));
    assert!(
        out.contains(r#"DELETE FROM "DB"."S"."売上明細" WHERE "対象月" IN ('202611', '202612')"#)
    );
    // The cleared month is not required in the stage checks.
    assert!(out.contains(r#"NOT ("対象月" = '202611')"#), "{out}");
    assert!(out.contains("(VALUES ('202611'))"));

    // Only a cleared month: refused unless --allow-delete-all.
    let mut only = args(&BASE);
    only.extend(args(&["--period", "202610", "--on-missing", "delete"]));
    assert!(run(&only).unwrap_err().contains("--allow-delete-all"));
    only.push("--allow-delete-all".into());
    let out = run(&only).unwrap();
    assert!(out.contains(r#"WHERE "対象月" = '202610'"#));
    assert!(!out.contains("HOPPIN_STAGE"));
}

#[test]
fn several_files_for_one_month() {
    let mut a = args(&BASE);
    a.extend(args(&[
        "--period",
        "202611",
        "本店_売上_202611.xlsx",
        "支店_売上_202611.xlsx",
    ]));
    let out = run(&a).unwrap();
    assert!(out.contains("202611: 2 files loaded together"));
    assert!(out.contains("支店_売上_202611.xlsx\n本店_売上_202611.xlsx"));
    a.extend(args(&["--same-month", "error"]));
    let err = run(&a).unwrap_err();
    assert!(
        err.contains("支店_売上_202611.xlsx, 本店_売上_202611.xlsx"),
        "{err}"
    );
}

#[test]
fn chinese_names() {
    let a = args(&[
        "--table",
        "数据库.销售.銷售明細",
        "--date-column",
        "销售日期",
        "--columns",
        "销售日期,金額",
        "--period",
        "202611",
        "--load-id",
        "hoppin-202611",
        "销售明细_202611.xlsx",
    ]);
    let out = run(&a).unwrap();
    assert!(out.contains(r#"DELETE FROM "数据库"."销售"."銷售明細" WHERE "销售日期" >= '2026-11-01' AND "销售日期" < '2026-12-01'"#), "{out}");
    assert!(out.contains(r#""数据库"."销售"."HOPPIN_STAGE_銷售明細_hoppin_202611""#));
    assert!(out.contains(r#""数据库"."销售"."HOPPIN_LOAD_HISTORY""#));
}

#[test]
fn unrecognized_file_names_are_not_missing_files() {
    // All inputs unreadable: always stop, even with delete mode.
    let mut a = args(&BASE);
    a.extend(args(&[
        "--period",
        "202610,202611",
        "--on-missing",
        "delete",
        "--allow-delete-all",
        "--skip-unrecognized",
        "売上.xlsx",
    ]));
    let err = run(&a).unwrap_err();
    assert!(err.contains("any input file"), "{err}");

    // Some unreadable: stop unless --skip-unrecognized.
    let mut b = args(&BASE);
    b.extend(args(&[
        "--period",
        "202611",
        "売上_202611.xlsx",
        "売上（最新）.xlsx",
    ]));
    assert!(run(&b).unwrap_err().contains("--skip-unrecognized"));
    b.push("--skip-unrecognized".into());
    assert!(
        run(&b)
            .unwrap()
            .contains("-- skipped (no YYYYMM in name): 売上（最新）.xlsx")
    );
}

#[test]
fn same_file_twice_is_loaded_once() {
    let mut a = args(&BASE);
    a.extend(args(&[
        "--period",
        "202611",
        "data/売上_202611.csv",
        "./data//売上_202611.csv",
        "data\\売上_202611.csv",
    ]));
    let out = run(&a).unwrap();
    assert_eq!(out.matches("-- file: ").count(), 1, "{out}");
    assert_eq!(out.matches("duplicate input ignored").count(), 2);
    assert!(!out.contains("files loaded together"));
}

#[test]
fn period_column_must_be_loaded() {
    let a = args(&[
        "--table",
        "DB.S.売上",
        "--month-column",
        "年月",
        "--columns",
        "金額",
        "--period",
        "202611",
        "売上_202611.xlsx",
    ]);
    assert!(run(&a).unwrap_err().contains("年月"));
}

#[test]
fn run_ids_are_unique() {
    let a = new_run_id("202611");
    let b = new_run_id("202611");
    assert!(a.starts_with("hoppin-202611-"), "{a}");
    assert_ne!(a, b);
    assert_eq!(normalize_path("./a//b/./c.csv"), "a/b/c.csv");
}

#[test]
fn local_offset_is_sane() {
    assert!((-12 * 60..=14 * 60).contains(&local_offset_minutes()));
}

#[test]
fn no_files_at_all_loads_nothing() {
    let mut a = args(&BASE);
    a.extend(args(&["--period", "202611"]));
    let out = run(&a).unwrap();
    assert!(out.contains("nothing to load"));
    assert!(!out.contains("DELETE"));
}

#[test]
fn added_columns_are_loaded_after_the_file_columns() {
    let p = prepare(&args(&[
        "--table",
        "DB.S.売上",
        "--month-column",
        "年月",
        "--columns",
        "年月,amount=金額",
        "--period",
        "202611",
        "--today",
        "202612",
        "--load-id",
        "run-1",
        "--add-column",
        "LOADED_AT=now(北京时间)",
        "--add-column",
        "SRC=file",
        "--add-column",
        "RUN=load-id",
        "売上_202611.csv",
    ]))
    .unwrap();
    assert_eq!(p.columns, ["年月", "amount"]);
    assert_eq!(p.sources, ["年月", "金額"]);
    let t = &p.inputs.as_ref().unwrap().target;
    assert_eq!(t.columns, ["年月", "amount", "LOADED_AT", "SRC", "RUN"]);
    assert!(p.text.contains("-- column: amount <- 金額 (file column)"));
    assert!(
        p.text.contains("-- added column: LOADED_AT = 20"),
        "{}",
        p.text
    );
    assert!(p.text.contains("(now(北京时间))"), "{}", p.text);
    assert!(p.text.contains("-- added column: RUN = run-1 (load-id)"));
    assert!(p.text.contains("\"LOADED_AT\""), "{}", p.text);
    // The definitions are part of the fingerprint, the time is not.
    let meta = &p.inputs.as_ref().unwrap().meta;
    assert!(
        meta.read_options
            .ends_with("; columns amount=金額; add LOADED_AT=now(北京时间), SRC=file, RUN=load-id"),
        "{}",
        meta.read_options
    );
    assert_eq!(p.added.len(), 3);
}

#[test]
fn columns_by_position() {
    let p = prepare(&args(&[
        "--table",
        "DB.S.売上",
        "--month-column",
        "YM",
        "--columns",
        "YM,sales_no=売上番号,AMOUNT",
        "--match-columns",
        "position",
        "--sum-columns",
        "AMOUNT",
        "--period",
        "202611",
        "--today",
        "202612",
        "売上_202611.csv",
    ]))
    .unwrap();
    assert_eq!(p.sources, ["#1", "売上番号", "#3"]);
    assert!(
        p.text.contains("-- column: YM <- #1 (file column)"),
        "{}",
        p.text
    );
    let e = prepare(&args(&["--match-columns", "order"])).err().unwrap();
    assert!(e.contains("name or position"), "{e}");
}

#[test]
fn added_columns_are_checked() {
    let base = [
        "--table",
        "DB.S.売上",
        "--month-column",
        "年月",
        "--columns",
        "年月,金額",
        "--period",
        "202611",
        "--today",
        "202612",
    ];
    for (add, want) in [
        ("金額=now", "also in --columns"),
        ("年月=text:202611", "also in --columns"),
        ("X=now(CST)", "ambiguous"),
        ("X", "NAME=VALUE"),
    ] {
        let mut a = args(&base);
        a.extend(args(&["--add-column", add, "売上_202611.csv"]));
        let e = prepare(&a).err().unwrap();
        assert!(e.contains(want), "{add}: {e}");
    }
}

#[test]
fn time_zone_names() {
    for tz in ["Asia/Tokyo", "JST", "日本時間", "Asia/Shanghai", "+08:00"] {
        let mut a = args(&BASE);
        a.extend(args(&[
            "--period",
            "this-month",
            "--tz",
            tz,
            "売上明細表_202611.xlsx",
        ]));
        assert!(run(&a).is_ok(), "{tz}");
    }
    let mut a = args(&BASE);
    a.extend(args(&[
        "--period",
        "this-month",
        "--tz-offset",
        "CST",
        "売上明細表_202611.xlsx",
    ]));
    let e = run(&a).unwrap_err();
    assert!(e.contains("--tz") && e.contains("ambiguous"), "{e}");
    let mut b = args(&BASE);
    b.extend(args(&[
        "--period",
        "this-month",
        "--tz",
        "+25:00",
        "売上明細表_202611.xlsx",
    ]));
    assert!(run(&b).is_err());
}

#[test]
fn help_and_errors() {
    assert!(run(&args(&["--help"])).unwrap().contains("Period SPEC"));
    assert!(run(&args(&["--table", "T"])).is_err());
}

#[test]
fn duplicate_column_names_are_rejected() {
    let mut a = args(&[
        "--table",
        "DB.S.売上",
        "--month-column",
        "年月",
        "--columns",
        "年月,金額,金額",
        "--period",
        "202611",
        "売上_202611.csv",
    ]);
    assert!(
        run(&a)
            .unwrap_err()
            .contains(r#"column "金額" is listed more than once"#)
    );
    a[5] = "年月,金額".into();
    a.splice(6..6, args(&["--sum-columns", "金額,金額"]));
    assert!(run(&a).unwrap_err().contains("--sum-columns"));
}

#[test]
fn several_months_in_a_name_stop_unless_a_rule_is_given() {
    let mut a = args(&BASE);
    a.extend(args(&[
        "--period",
        "202610,202611",
        "売上_202610_修正202611.csv",
    ]));
    let err = run(&a).unwrap_err();
    assert!(
        err.contains("売上_202610_修正202611.csv (202610, 202611)"),
        "{err}"
    );
    assert!(err.contains("--period-from-name"));

    let mut first = a.clone();
    first.extend(args(&["--period-from-name", "first"]));
    assert!(
        run(&first)
            .unwrap()
            .contains("-- file: 売上_202610_修正202611.csv (202610)")
    );
    let mut last = a.clone();
    last.extend(args(&["--period-from-name", "last"]));
    assert!(run(&last).unwrap().contains("(202611)"));
    let mut pat = a.clone();
    pat.extend(args(&["--period-from-name", "pattern:売上_{YYYYMM}_*.csv"]));
    assert!(run(&pat).unwrap().contains("(202610)"));
    let mut bad = a.clone();
    bad.extend(args(&["--period-from-name", "newest"]));
    assert!(run(&bad).unwrap_err().contains("--period-from-name"));
}

#[test]
fn excluded_files_and_deleted_months_need_a_second_look() {
    let mut a = args(&BASE);
    a.extend(args(&[
        "--period",
        "202610,202611",
        "--skip-unrecognized",
        "--on-missing",
        "delete",
        "売上_202611.csv",
        "不明.csv",
    ]));
    let out = run(&a).unwrap();
    assert!(out.contains("-- CHECK BEFORE RUNNING:"), "{out}");
    assert!(out.contains("excluded (no month in the name): 不明.csv"));
    assert!(out.contains("deleted without new data: 202610"));
    assert!(out.contains("--execute will require --allow-delete-all"));

    let mut exec = a.clone();
    exec.push("--execute".into());
    let err = prepare(&exec).err().unwrap();
    assert!(err.contains("--allow-delete-all"), "{err}");
    exec.push("--allow-delete-all".into());
    assert!(prepare(&exec).is_ok());

    // Without excluded files the existing rules apply unchanged.
    let mut plain = args(&BASE);
    plain.extend(args(&[
        "--period",
        "202610,202611",
        "--on-missing",
        "delete",
        "--execute",
        "売上_202611.csv",
    ]));
    assert!(prepare(&plain).is_ok());
}

#[test]
fn ten_thousand_files_plan_quickly() {
    // Duplicate detection used to be quadratic. A time limit in seconds fails
    // on a slow runner, so compare with a quarter of the files instead: linear
    // planning takes about 4 times as long, quadratic about 16 times.
    let plan =
        |files: u32| {
            let mut a = args(&BASE);
            a.extend(args(&["--period", "2026"]));
            for i in 0..files {
                a.push(format!("in/店{i}_売上_2026{:02}.csv", i % 12 + 1));
            }
            a.push("./in/店0_売上_202601.csv".into());
            let started = std::time::Instant::now();
            let out = run(&a).unwrap();
            let took = started.elapsed();
            assert!(out.contains(
                "duplicate input ignored (same file given twice): ./in/店0_売上_202601.csv"
            ));
            took
        };
    // The fastest of three, so that a pause of the machine does not count.
    let fastest = |files| (0..3).map(|_| plan(files)).min().unwrap();
    let (small, large) = (fastest(2_500), fastest(10_000));
    assert!(
        large < small * 9,
        "2,500 files: {small:?}, 10,000: {large:?}"
    );
}

#[test]
fn stage_options() {
    assert_eq!(stage_target(None, None), Ok(None));
    let t = stage_target(Some("@DB.S.HOPPIN_STAGE/"), Some("s3://b/hoppin/")).unwrap();
    assert_eq!(
        t,
        Some(StageTarget {
            stage: "@DB.S.HOPPIN_STAGE".into(),
            url: "s3://b/hoppin".into()
        })
    );
    for (stage, url, want) in [
        (Some("@S"), None, "go together"),
        (None, Some("s3://b"), "go together"),
        (Some("DB.S.STAGE"), Some("s3://b"), "with @"),
        (Some("@S'; DROP"), Some("s3://b"), "no quotes"),
        (Some("@S"), Some("https://b/x"), "s3://, az:// or gs://"),
    ] {
        let e = stage_target(stage, url).unwrap_err();
        assert!(e.contains(want), "{e}");
    }
}
