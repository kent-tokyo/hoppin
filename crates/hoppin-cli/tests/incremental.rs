//! `db-input` with `incremental`: checkpoints across runs.

use std::process::Command;

fn hoppin(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn sql(url: &str, statements: &[&str]) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = hoppin_db::Db::connect(url).await.unwrap();
            for s in statements {
                db.execute(s).await.unwrap();
            }
        });
}

#[test]
fn checkpoints_across_runs() {
    let dir = std::env::temp_dir().join(format!("hoppin-incr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("shop.db").display());
    sql(
        &url,
        &[
            "CREATE TABLE 注文 (注文番号 INTEGER, 更新日時 TEXT, 金額 INTEGER)",
            "INSERT INTO 注文 VALUES (1, '2026-12-01 09:00:00', 100), \
             (2, '2026-12-01 10:00:00', 200), (3, '2026-12-01 10:00:00', 300)",
            "CREATE TABLE 注文コピー (注文番号 INTEGER, 更新日時 TEXT, 金額 INTEGER)",
        ],
    );
    let def = dir.join("注文同期.hoppin.toml");
    let text = format!(
        r#"
[[steps]]
name = "注文"
type = "db-input"
url = "{url}"
table = "注文"
incremental = "更新日時"
[[steps]]
name = "コピー"
type = "db-output"
url = "{url}"
table = "${{TARGET:-注文コピー}}"
mode = "upsert"
keys = ["注文番号"]

[parameters]
TARGET = ""
"#
    );
    std::fs::write(&def, text).unwrap();
    let def = def.to_str().unwrap();
    let state = dir.join("注文同期.hoppin.state.json");

    let (code, out, err) = hoppin(&["run", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("3 rows read, 3 written"), "{out}");
    assert!(
        out.contains("checkpoint 注文: 更新日時 = 2026-12-01 10:00:00"),
        "{out}"
    );
    assert!(
        std::fs::read_to_string(&state)
            .unwrap()
            .contains("2026-12-01 10:00:00")
    );

    // Nothing new: nothing read, the checkpoint stays.
    let (code, out, err) = hoppin(&["run", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("0 rows read"), "{out}");

    // A changed row and a new one.
    sql(
        &url,
        &[
            "UPDATE 注文 SET 金額 = 250, 更新日時 = '2026-12-02 08:00:00' WHERE 注文番号 = 2",
            "INSERT INTO 注文 VALUES (4, '2026-12-02 09:30:00', 400)",
        ],
    );
    // A failed run (the target table is missing) keeps the old checkpoint.
    let (code, out, err) = hoppin(&["run", "--param", "TARGET=ない", def]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("ない"), "{err}");
    assert!(
        std::fs::read_to_string(&state)
            .unwrap()
            .contains("2026-12-01 10:00:00")
    );

    let (code, out, err) = hoppin(&["run", "--json", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("\"rows_read\": 2"), "{out}");
    assert!(out.contains("\"value\": \"2026-12-02 09:30:00\""), "{out}");

    // --full reads everything again; the upsert keeps one row per order.
    let (code, out, err) = hoppin(&["run", "--full", def]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("4 rows read, 4 written"), "{out}");

    // A typo in the column name gets a hint.
    let t = std::fs::read_to_string(def).unwrap();
    std::fs::write(
        def,
        t.replace("incremental = \"更新日時\"", "incremental = \"更新日\""),
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", "--full", def]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(err.contains("did you mean `更新日時`?"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn copy_between_databases() {
    let dir = std::env::temp_dir().join(format!("hoppin-copy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let from = format!("sqlite://{}?mode=rwc", dir.join("店.db").display());
    let to = format!("sqlite://{}?mode=rwc", dir.join("集計.db").display());
    sql(
        &from,
        &[
            "CREATE TABLE 注文 (注文番号 INTEGER NOT NULL, 顧客 VARCHAR(20), 金額 DECIMAL(14,2), 更新 TEXT)",
            "INSERT INTO 注文 VALUES (1, '山田', 1234.50, '2026-12-01'), (2, '𠮷田', -5.00, '2026-12-02')",
        ],
    );
    let state = dir.join("注文.state.json");
    let args = |extra: &[&str]| -> Vec<String> {
        let mut v: Vec<String> = [
            "db", "copy", "--from", &from, "--table", "注文", "--to", &to,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        v.extend(extra.iter().map(|s| s.to_string()));
        v
    };
    let run = |extra: &[&str]| {
        let a = args(extra);
        hoppin(&a.iter().map(String::as_str).collect::<Vec<_>>())
    };
    let (code, out, err) = run(&["--create", "--keys", "注文番号"]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(
        out.contains("created 注文") && out.contains("2 rows read, 2 written"),
        "{out}"
    );
    // Upsert with a checkpoint: a second copy changes nothing.
    let inc = [
        "--mode",
        "upsert",
        "--keys",
        "注文番号",
        "--incremental",
        "更新",
        "--state",
        state.to_str().unwrap(),
    ];
    let (code, out, err) = run(&inc);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("checkpoint: 更新 = 2026-12-02"), "{out}");
    sql(
        &from,
        &["UPDATE 注文 SET 金額 = 0, 更新 = '2026-12-03' WHERE 注文番号 = 1"],
    );
    let (code, out, err) = run(&inc);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("1 rows read, 1 written"), "{out}");
    // Without a key mode the primary key stops a second plain copy.
    let (code, out, err) = run(&[]);
    assert_eq!(code, Some(1), "{out}{err}");
    let (code, _, err) = run(&["--incremental", "更新"]);
    assert_eq!(code, Some(1));
    assert!(err.contains("--state FILE"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `db copy --create` and an incremental upsert into each server database
/// whose test URL is set (HOPPIN_TEST_POSTGRES_URL, HOPPIN_TEST_MYSQL_URL,
/// HOPPIN_TEST_SQLSERVER_URL), then the rows read back exactly.
#[test]
fn copy_into_server_databases() {
    let dir = std::env::temp_dir().join(format!("hoppin-copy-srv-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let from = format!("sqlite://{}?mode=rwc", dir.join("店.db").display());
    sql(
        &from,
        &[
            "CREATE TABLE 注文 (注文番号 INTEGER NOT NULL, 顧客 VARCHAR(20), 金額 DECIMAL(14,2), 更新 TEXT)",
            "INSERT INTO 注文 VALUES (1, '山田 太郎', 1234.50, '2026-12-01'), (2, '𠮷田', -5.00, '2026-12-02'), (3, '김민준', 0.01, '2026-12-02')",
        ],
    );
    for var in [
        "HOPPIN_TEST_POSTGRES_URL",
        "HOPPIN_TEST_MYSQL_URL",
        "HOPPIN_TEST_SQLSERVER_URL",
        "HOPPIN_TEST_ORACLE_URL",
    ] {
        let Ok(to) = std::env::var(var) else {
            eprintln!("skipping: {var} is not set");
            continue;
        };
        sql(&to, &["DROP TABLE IF EXISTS hoppin_copy_注文"]);
        let state = dir.join(format!("{var}.state.json"));
        let run = |extra: &[&str]| {
            let mut a = vec![
                "db",
                "copy",
                "--from",
                &from,
                "--table",
                "注文",
                "--to",
                &to,
                "--to-table",
                "hoppin_copy_注文",
            ];
            a.extend(extra);
            hoppin(&a)
        };
        let (code, out, err) = run(&["--create", "--keys", "注文番号"]);
        assert_eq!(code, Some(0), "{var}: {out}{err}");
        assert!(out.contains("3 rows read, 3 written"), "{var}: {out}");
        let inc = [
            "--mode",
            "upsert",
            "--keys",
            "注文番号",
            "--incremental",
            "更新",
            "--state",
            state.to_str().unwrap(),
        ];
        let (code, out, err) = run(&inc);
        assert_eq!(code, Some(0), "{var}: {out}{err}");
        // Without --keys: the primary key that --create made. insert-new
        // leaves the existing rows alone, upsert overwrites them.
        sql(
            &to,
            &["UPDATE hoppin_copy_注文 SET 金額 = 9 WHERE 注文番号 = 1"],
        );
        let (code, out, err) = run(&["--mode", "insert-new"]);
        assert_eq!(code, Some(0), "{var}: {out}{err}");
        assert!(out.contains("3 rows read"), "{var}: {out}");
        let amount = || {
            let (_, out, _) = hoppin(&[
                "db",
                "export",
                "--url",
                &to,
                "--query",
                "SELECT 金額 FROM hoppin_copy_注文 WHERE 注文番号 = 1",
            ]);
            out.lines().nth(1).unwrap_or_default().to_string()
        };
        assert_eq!(amount(), "9.00", "{var}");
        let (code, out, err) = run(&["--mode", "upsert"]);
        assert_eq!(code, Some(0), "{var}: {out}{err}");
        assert_eq!(amount(), "1234.50", "{var}");
        let (code, out, err) = hoppin(&[
            "db",
            "export",
            "--url",
            &to,
            "--query",
            "SELECT 注文番号, 顧客, 金額 FROM hoppin_copy_注文 ORDER BY 注文番号",
        ]);
        assert_eq!(code, Some(0), "{var}: {out}{err}");
        assert_eq!(
            out.replace("\r\n", "\n"),
            "注文番号,顧客,金額\n1,山田 太郎,1234.50\n2,𠮷田,-5.00\n3,김민준,0.01\n",
            "{var}"
        );
        sql(&to, &["DROP TABLE hoppin_copy_注文"]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
