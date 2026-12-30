use super::*;

fn args(s: &[&str]) -> Vec<String> {
    s.iter().map(|x| x.to_string()).collect()
}

#[test]
fn replace_dry_run_uses_the_database_dialect() {
    let raw = args(&[
        "--table",
        "sales.売上明細",
        "--month-column",
        "対象月",
        "--columns",
        "対象月,金額",
        "--period",
        "202611",
        "--today",
        "202612",
        "--load-id",
        "r1",
        "売上明細表_202611.csv",
    ]);
    let job = replace_job("mysql://h/db".into(), Dialect::MySql, &raw)
        .unwrap()
        .unwrap();
    let sql = job.plan.unwrap().to_sql_script();
    assert!(sql.contains("DELETE FROM `sales`.`売上明細` WHERE `対象月` = '202611'"));
    assert!(sql.contains("`sales`.`hoppin_load_history`"));
    assert!(
        job.header
            .contains("-- file: 売上明細表_202611.csv (202611)")
    );
}

#[test]
fn append_and_args() {
    let (url, append, rest) = own_args(&args(&[
        "--url",
        "sqlite::memory:",
        "--mode",
        "append",
        "--table",
        "t",
    ]))
    .unwrap();
    assert_eq!(url.as_deref(), Some("sqlite::memory:"));
    assert!(append);
    assert_eq!(rest, ["--table", "t"]);
    assert!(own_args(&args(&["--mode", "upsert"])).is_err());

    let job = append_job(
        "postgres://h/db".into(),
        Dialect::Postgres,
        &args(&["--table", "s.t", "--columns", "a,b", "x.csv"]),
    )
    .unwrap()
    .unwrap();
    let sql = job.plan.unwrap().to_sql_script();
    assert!(sql.starts_with("-- Hoppin append (PostgreSQL)"));
    assert!(sql.contains(r#""s"."hoppin_load_history""#));
    assert!(append_job("x".into(), Dialect::Postgres, &args(&["--table", "t"])).is_err());
}

fn sqlite_rows(url: &str, sql: &str) -> Vec<Vec<Option<String>>> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = Db::connect(url).await.unwrap();
            db.query_text(sql).await.unwrap()
        })
}

/// The amounts of the 0.1.1 review: SQLite used to store `1,234.00`
/// and `▲234` as text and sum them as 1, and the load still succeeded.
#[test]
fn added_columns_are_loaded_on_sqlite() {
    let dir = std::env::temp_dir().join(format!("hoppin-dbadd-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("売上.db");
    let _ = std::fs::remove_file(&db_path);
    let url = format!("sqlite://{}?mode=rwc", db_path.display());
    sqlite_rows(
        &url,
        "CREATE TABLE \"売上\" (\"店舗\" TEXT, \"SRC\" TEXT, \"年月\" TEXT, \
             \"amount\" DECIMAL(16,2), \"LOADED_AT\" TIMESTAMP)",
    );
    // The file's columns are in another order than the table's, and
    // 金額 is loaded into amount.
    let csv = dir.join("売上明細表_202611.csv");
    std::fs::write(&csv, "メモ,金額,年月\nx,100,202611\ny,200,202611\n").unwrap();
    let csv2 = dir.join("追加.csv");
    std::fs::write(&csv2, "年月,金額\n202611,1\n").unwrap();
    let common = [
        "--url",
        &url,
        "--table",
        "売上",
        "--columns",
        "年月,amount=金額",
        "--sum-columns",
        "amount",
        "--add-column",
        "LOADED_AT=now(Asia/Shanghai)",
        "--add-column",
        "SRC=file",
        "--add-column",
        "店舗=text:北京店",
        "--execute",
    ];
    let mut replace = args(&common);
    replace.extend(args(&[
        "--month-column",
        "年月",
        "--period",
        "202611",
        "--today",
        "202612",
        csv.to_str().unwrap(),
    ]));
    assert_eq!(run(&replace).unwrap(), 0);
    let mut append = args(&["--mode", "append"]);
    append.extend(args(&common));
    append.push(csv2.to_str().unwrap().into());
    assert_eq!(run(&append).unwrap(), 0);
    let rows = sqlite_rows(
        &url,
        "SELECT COUNT(*), COUNT(DISTINCT \"LOADED_AT\"), MAX(\"SRC\"), MIN(\"店舗\"), \
             MIN(length(\"LOADED_AT\")), SUM(\"amount\") FROM \"売上\"",
    );
    assert_eq!(rows[0][0].as_deref(), Some("3"));
    assert_eq!(rows[0][5].as_deref(), Some("301"), "{rows:?}");
    // One time per run (two runs, unless they fell in the same second).
    assert!(matches!(rows[0][1].as_deref(), Some("1" | "2")), "{rows:?}");
    assert_eq!(rows[0][2].as_deref(), Some("追加.csv"));
    assert_eq!(rows[0][3].as_deref(), Some("北京店"));
    assert_eq!(rows[0][4].as_deref(), Some("19"), "{rows:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn amounts_and_dates_are_converted_on_sqlite() {
    let dir = std::env::temp_dir().join(format!("hoppin-dbload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("売上.db");
    let _ = std::fs::remove_file(&db_path);
    let url = format!("sqlite://{}?mode=rwc", db_path.display());
    sqlite_rows(
        &url,
        "CREATE TABLE \"売上\" (\"年月\" TEXT, \"店舗\" TEXT, \"金額\" DECIMAL(16,2), \
             \"番号\" TEXT, \"売上日\" DATE)",
    );
    let csv = dir.join("売上明細表_202611.csv");
    let load = |body: &str| {
        std::fs::write(&csv, body).unwrap();
        run(&args(&[
            "--url",
            &url,
            "--table",
            "売上",
            "--month-column",
            "年月",
            "--columns",
            "年月,店舗,金額,番号,売上日",
            "--sum-columns",
            "金額",
            "--period",
            "202611",
            "--today",
            "202612",
            "--encoding",
            "utf-8",
            "--null",
            "-",
            "--execute",
            csv.to_str().unwrap(),
        ]))
        .unwrap()
    };
    let total =
        || sqlite_rows(&url, "SELECT printf('%.2f', SUM(\"金額\")) FROM \"売上\"")[0][0].clone();
    for amounts in [
        ("1234.00", "-234"),
        ("\"1,234.00\"", "-234"),
        ("1234.00", "▲234"),
        ("\"1,234.00\"", "▲234"),
    ] {
        let body = format!(
            "年月,店舗,金額,番号,売上日\n\
                 202611,𠮷野家,{},0001,令和8年11月4日\n\
                 202611,서울,{},0002,2026/11/05\n\
                 202611,臺北,-,0003,-\n",
            amounts.0, amounts.1
        );
        assert_eq!(load(&body), 0, "{amounts:?}");
        assert_eq!(total().as_deref(), Some("1000.00"), "{amounts:?}");
    }
    let rows = sqlite_rows(
        &url,
        "SELECT \"番号\", \"売上日\", typeof(\"金額\") FROM \"売上\" ORDER BY 1",
    );
    assert_eq!(
        rows,
        [
            [
                Some("0001".into()),
                Some("2026-11-04".into()),
                Some("integer".into())
            ],
            [
                Some("0002".into()),
                Some("2026-11-05".into()),
                Some("integer".into())
            ],
            [Some("0003".into()), None, Some("null".into())],
        ]
    );
    // Not a number, rounded away, a bad date: the load stops and the
    // table keeps its rows.
    for bad in ["12円", "1.005", "1,23"] {
        let body = format!("年月,店舗,金額,番号,売上日\n202611,本店,{bad},0009,2026-11-01\n");
        assert_eq!(load(&body), 1, "{bad}");
        assert_eq!(total().as_deref(), Some("1000.00"), "{bad}");
    }
    assert_eq!(
        load("年月,店舗,金額,番号,売上日\n202611,本店,1,0009,11月1日\n"),
        1
    );
    assert_eq!(total().as_deref(), Some("1000.00"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The 0.1.2 review: high-precision amounts were rounded to 15
/// significant digits when they had a trailing zero or an extra digit
/// (`12345678901234.560` was stored as `12345678901234.6`), and the
/// load still succeeded with --sum-columns.
#[test]
fn high_precision_amounts_are_exact_or_refused() {
    let dir = std::env::temp_dir().join(format!("hoppin-dbload-hp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("amounts.db");
    let _ = std::fs::remove_file(&db_path);
    let url = format!("sqlite://{}?mode=rwc", db_path.display());
    sqlite_rows(
        &url,
        "CREATE TABLE t (\"年月\" TEXT, \"金額\" DECIMAL(16,2))",
    );
    let csv = dir.join("t_202611.csv");
    let load = |amount: &str| {
        std::fs::write(&csv, format!("年月,金額\n202611,{amount}\n")).unwrap();
        run(&args(&[
            "--url",
            &url,
            "--table",
            "t",
            "--month-column",
            "年月",
            "--columns",
            "年月,金額",
            "--sum-columns",
            "金額",
            "--period",
            "202611",
            "--today",
            "202612",
            "--encoding",
            "utf-8",
            "--execute",
            csv.to_str().unwrap(),
        ]))
        .unwrap()
    };
    let stored = || {
        sqlite_rows(&url, "SELECT printf('%.2f', \"金額\") FROM t")[0][0]
            .clone()
            .unwrap()
    };
    for (amount, want) in [
        ("12345678901234.56", "12345678901234.56"),
        ("12345678901234.560", "12345678901234.56"),
        ("10000000000000.01", "10000000000000.01"),
        ("10000000000000.010", "10000000000000.01"),
        ("\"1,234.50\"", "1234.50"),
    ] {
        assert_eq!(load(amount), 0, "{amount}");
        assert_eq!(stored(), want, "{amount}");
    }
    // An extra significant digit, CSV float noise, and a value SQLite's
    // REAL cannot hold exactly: refused, the table keeps its row.
    for bad in [
        "12345678901234.567",
        "0.30000000000000004",
        "99999999999999.99",
    ] {
        assert_eq!(load(bad), 1, "{bad}");
        assert_eq!(stored(), "1234.50", "{bad}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn patterns_are_expanded_in_replace_and_append() {
    let dir = std::env::temp_dir().join(format!("hoppin-dbglob-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["sales_202610.csv", "sales_202611.csv"] {
        std::fs::write(dir.join(f), "m,a\n202611,1\n").unwrap();
    }
    let pattern = dir.join("sales_*.csv").to_string_lossy().into_owned();
    let common = ["--table", "t", "--columns", "m,a"];

    let mut raw = args(&common);
    raw.extend(args(&[
        "--month-column",
        "m",
        "--period",
        "202611",
        "--today",
        "202612",
    ]));
    raw.push(pattern.clone());
    let job = replace_job("mysql://h/db".into(), Dialect::MySql, &raw)
        .unwrap()
        .unwrap();
    assert_eq!(job.files.len(), 1);
    assert!(job.files[0].ends_with("sales_202611.csv"));

    let mut raw = args(&common);
    raw.push(pattern);
    let job = append_job("postgres://h/db".into(), Dialect::Postgres, &raw)
        .unwrap()
        .unwrap();
    assert_eq!(job.files.len(), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}
