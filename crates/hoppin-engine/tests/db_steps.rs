//! db-input / db-output on SQLite (the other databases run in db.yml).

use hoppin_db::Db;
use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, run};

fn block<T>(f: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(f)
}

fn query(url: &str, sql: &str) -> Vec<Vec<Option<String>>> {
    block(async {
        let mut db = Db::connect(url).await.unwrap();
        db.query_text(sql).await.unwrap()
    })
}

#[test]
fn file_to_table_and_back() {
    let dir = std::env::temp_dir().join(format!("hoppin-db-steps-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("売上.db").display());
    block(async {
        let mut db = Db::connect(&url).await.unwrap();
        db.execute("DROP TABLE IF EXISTS sales").await.unwrap();
        db.execute("CREATE TABLE sales (sales_no TEXT, amount INTEGER)")
            .await
            .unwrap();
        db.execute("INSERT INTO sales VALUES ('OLD', 1)")
            .await
            .unwrap();
    });
    std::fs::write(
        dir.join("in.csv"),
        "伝票番号,金額\nA001,\"12,000\"\nA002,▲300\n",
    )
    .unwrap();
    let load = |csv: &str| {
        std::fs::write(dir.join("in.csv"), csv).unwrap();
        let def = parse(
            r#"
name = "load"
[parameters]
DB = ""
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "names"
type = "rename"
columns = { "伝票番号" = "sales_no", "金額" = "amount" }
[[steps]]
name = "out"
type = "db-output"
url = "${DB}"
table = "sales"
truncate = true
"#,
        )
        .unwrap();
        let opts = RunOptions {
            base_dir: dir.clone(),
            params: vec![("DB".into(), url.clone())],
            use_env: false,
            env_file: Vec::new(),
            ..RunOptions::default()
        };
        run(&def, &opts)
    };

    let r = load("伝票番号,金額\nA001,\"12,000\"\nA002,▲300\n").unwrap();
    assert_eq!(r.report.written, 2);
    let rows = query(&url, "SELECT sales_no, amount FROM sales ORDER BY sales_no");
    assert_eq!(
        rows,
        [
            [Some("A001".to_string()), Some("12000".to_string())],
            [Some("A002".to_string()), Some("-300".to_string())]
        ]
    );

    // A value that does not fit: nothing changes (the truncate is rolled back).
    let e = load("伝票番号,金額\nB001,1\nB002,abc\n").unwrap_err();
    assert!(e.contains("not a number"), "{e}");
    assert_eq!(
        query(&url, "SELECT COUNT(*) FROM sales")[0][0].as_deref(),
        Some("2")
    );

    // A column the table does not have.
    let def = parse(&format!(
        "[[steps]]\nname='in'\ntype='csv-input'\nfile='in.csv'\n[[steps]]\nname='out'\ntype='db-output'\nurl='{url}'\ntable='sales'\n"
    ))
    .unwrap();
    let opts = RunOptions {
        base_dir: dir.clone(),
        ..RunOptions::default()
    };
    let e = run(&def, &opts).unwrap_err();
    assert!(e.contains("not found in table sales"), "{e}");
    let e = run(
        &parse(&format!(
            "[[steps]]\nname='in'\ntype='csv-input'\nfile='in.csv'\n[[steps]]\nname='out'\ntype='db-output'\nurl='{url}'\ntable='salse'\n"
        ))
        .unwrap(),
        &opts,
    )
    .unwrap_err();
    assert!(e.contains("table salse not found"), "{e}");

    // Back out with a query and a filter.
    let def = parse(&format!(
        "[[steps]]\nname='in'\ntype='db-input'\nurl='{url}'\nquery='SELECT sales_no, amount FROM sales ORDER BY sales_no'\n\
         [[steps]]\nname='f'\ntype='filter'\ncondition='amount > 0'\n\
         [[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'\n"
    ))
    .unwrap();
    let r = run(&def, &opts).unwrap();
    assert_eq!((r.report.read, r.report.written), (2, 1));
    assert!(r.inputs[0].1.display().contains("query at sqlite:"));
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "sales_no,amount\nA001,12000\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn db_lookup() {
    let dir = std::env::temp_dir().join(format!("hoppin-db-lookup-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("master.db").display());
    block(async {
        let mut db = Db::connect(&url).await.unwrap();
        db.execute("DROP TABLE IF EXISTS products").await.unwrap();
        db.execute("CREATE TABLE products (code TEXT, name TEXT, price INTEGER)")
            .await
            .unwrap();
        db.execute("INSERT INTO products VALUES ('P1', 'りんご', 120), ('P2', 'みかん', 80)")
            .await
            .unwrap();
    });
    std::fs::write(dir.join("in.csv"), "伝票,商品\nS1,P2\nS2,P9\nS3,P1\n").unwrap();
    let def = parse(
        r#"
[parameters]
DB = ""
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "商品"
type = "db-lookup"
url = "${DB}"
table = "products"
keys = { "商品" = "code" }
values = { "name" = "商品名", "price" = "単価" }
defaults = { "商品名" = "不明" }
[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    assert_eq!(parse(&def.to_toml()).unwrap().steps, def.steps);
    let opts = RunOptions {
        base_dir: dir.clone(),
        params: vec![("DB".into(), url.clone())],
        use_env: false,
        env_file: Vec::new(),
        ..RunOptions::default()
    };
    run(&def, &opts).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "伝票,商品,商品名,単価\nS1,P2,みかん,80\nS2,P9,不明,\nS3,P1,りんご,120\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dimension_versions() {
    let dir = std::env::temp_dir().join(format!("hoppin-dimension-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("dwh.db").display());
    block(async {
        let mut db = Db::connect(&url).await.unwrap();
        db.execute("DROP TABLE IF EXISTS dim_customer")
            .await
            .unwrap();
        db.execute(
            "CREATE TABLE dim_customer (customer_tk INTEGER, version INTEGER, date_from TEXT, date_to TEXT, code TEXT, city TEXT, phone TEXT)",
        )
        .await
        .unwrap();
        db.execute(
            "INSERT INTO dim_customer VALUES \
             (1, 1, '1900-01-01 00:00:00', '2199-12-31 23:59:59', 'C1', '東京', '03-1111'), \
             (2, 1, '1900-01-01 00:00:00', '2199-12-31 23:59:59', 'C2', '大阪', '06-2222')",
        )
        .await
        .unwrap();
    });
    let def = parse(
        r#"
[parameters]
DB = ""
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "顧客"
type = "dimension"
url = "${DB}"
table = "dim_customer"
keys = { "顧客" = "code" }
fields = { "市" = "city" }
update = { "電話" = "phone" }
key = "customer_tk"
output = "顧客キー"
version = "version"
date = "日付"
[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#,
    )
    .unwrap();
    assert_eq!(parse(&def.to_toml()).unwrap().steps, def.steps);
    let opts = RunOptions {
        base_dir: dir.clone(),
        params: vec![("DB".into(), url.clone())],
        use_env: false,
        env_file: Vec::new(),
        ..RunOptions::default()
    };
    // C1 moves (new version), C2 changes phone (overwritten), C3 is new and
    // moves within the same run.
    std::fs::write(
        dir.join("in.csv"),
        "顧客,市,電話,日付\n\
         C1,横浜,03-1111,2026-04-01\n\
         C2,大阪,06-9999,2026-04-01\n\
         C3,名古屋,052-3333,2026-04-01\n\
         C3,京都,052-3333,2026-05-01\n\
         C1,横浜,03-1111,2026-05-01\n",
    )
    .unwrap();
    run(&def, &opts).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "顧客,市,電話,日付,顧客キー\nC1,横浜,03-1111,2026-04-01,3\nC2,大阪,06-9999,2026-04-01,2\nC3,名古屋,052-3333,2026-04-01,4\nC3,京都,052-3333,2026-05-01,5\nC1,横浜,03-1111,2026-05-01,3\n"
    );
    let rows = query(
        &url,
        "SELECT customer_tk, version, date_from, date_to, code, city, phone FROM dim_customer ORDER BY customer_tk",
    );
    let text: Vec<String> = rows
        .iter()
        .map(|r| {
            r.iter()
                .map(|v| v.clone().unwrap_or_default())
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect();
    assert_eq!(
        text,
        [
            "1|1|1900-01-01 00:00:00|2026-04-01|C1|東京|03-1111",
            "2|1|1900-01-01 00:00:00|2199-12-31 23:59:59|C2|大阪|06-9999",
            "3|2|2026-04-01|2199-12-31 23:59:59|C1|横浜|03-1111",
            "4|1|1900-01-01 00:00:00|2026-05-01|C3|名古屋|052-3333",
            "5|2|2026-05-01|2199-12-31 23:59:59|C3|京都|052-3333",
        ]
    );
    // The same file again changes nothing.
    run(&def, &opts).unwrap();
    assert_eq!(
        query(&url, "SELECT COUNT(*) FROM dim_customer")[0][0].as_deref(),
        Some("5")
    );
    let _ = std::fs::remove_dir_all(&dir);
}
