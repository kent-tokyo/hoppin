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
fn prepare_captured_run_does_not_write_database_outputs() {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-prepare-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("data.db").display());
    block(async {
        let mut db = Db::connect(&url).await.unwrap();
        db.execute("CREATE TABLE a (id INTEGER)").await.unwrap();
        db.execute("CREATE TABLE b (id INTEGER)").await.unwrap();
    });
    std::fs::write(dir.join("input.csv"), "id\n1\n2\n").unwrap();
    let def = parse(
        r#"
name = "prepare"
[parameters]
DB = ""
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "a"
type = "db-output"
url = "${DB}"
table = "a"
[[steps]]
name = "b"
type = "db-output"
url = "${DB}"
table = "b"
[[hops]]
from = "input"
to = "a"
[[hops]]
from = "input"
to = "b"
"#,
    )
    .unwrap();
    let opts = RunOptions {
        base_dir: dir.clone(),
        params: vec![("DB".into(), url.clone())],
        ..RunOptions::default()
    };
    let prepared =
        hoppin_engine::recovery::prepare_captured_run(&def, &opts, &dir.join("run")).unwrap();
    assert_eq!(prepared.outputs.len(), 2);
    assert!(prepared.outputs.iter().all(|output| output.rows == 2));
    assert!(dir.join("run/ready.json").exists());
    assert_eq!(
        query(
            &url,
            "SELECT (SELECT COUNT(*) FROM a), (SELECT COUNT(*) FROM b)"
        )[0],
        vec![Some("0".into()), Some("0".into())]
    );
    std::fs::remove_file(dir.join("input.csv")).unwrap();
    let connections = std::collections::HashMap::from([
        ("a".to_string(), url.clone()),
        ("b".to_string(), url.clone()),
    ]);
    assert_eq!(
        hoppin_engine::recovery::apply_captured_run(&dir.join("run"), &connections).unwrap(),
        vec![2, 2]
    );
    assert_eq!(
        hoppin_engine::recovery::apply_captured_run(&dir.join("run"), &connections).unwrap(),
        vec![2, 2]
    );
    assert_eq!(
        query(
            &url,
            "SELECT (SELECT COUNT(*) FROM a), (SELECT COUNT(*) FROM b)"
        )[0],
        vec![Some("2".into()), Some("2".into())]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn corrupt_reject_journal_prevents_database_output() {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-corrupt-reject-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("data.db").display());
    block(async {
        Db::connect(&url)
            .await
            .unwrap()
            .execute("CREATE TABLE result (id INTEGER)")
            .await
            .unwrap();
    });
    std::fs::write(dir.join("input.csv"), "id\n1\nbad\n").unwrap();
    let def = parse(
        r#"
name = "recovery"
[parameters]
DB = ""
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = { id = "integer" }
[[steps]]
name = "output"
type = "db-output"
url = "${DB}"
table = "result"
"#,
    )
    .unwrap();
    let options = RunOptions {
        base_dir: dir.clone(),
        params: vec![("DB".into(), url.clone())],
        ..RunOptions::default()
    };
    let run_dir = dir.join("run");
    let prepared = hoppin_engine::recovery::prepare_captured_run(&def, &options, &run_dir).unwrap();
    assert_eq!(prepared.rejected, 1);
    std::fs::write(run_dir.join("rejects.jsonl"), "").unwrap();
    let connections = std::collections::HashMap::from([("output".to_string(), url.clone())]);
    assert!(hoppin_engine::recovery::apply_captured_run(&run_dir, &connections).is_err());
    assert_eq!(
        query(&url, "SELECT COUNT(*) FROM result")[0][0].as_deref(),
        Some("0")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn captured_rows_replay_once_into_sqlite() {
    use hoppin_core::data::{DataType, Field, Row, Schema, Value};
    let dir = std::env::temp_dir().join(format!(
        "hoppin-replay-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("data.db").display());
    block(async {
        Db::connect(&url)
            .await
            .unwrap()
            .execute("CREATE TABLE result (id INTEGER, name TEXT)")
            .await
            .unwrap();
    });
    let path = dir.join("rows");
    let schema = Schema::new(vec![
        Field::new("id", DataType::Integer),
        Field::new("name", DataType::String),
    ]);
    let mut capture = hoppin_engine::spill::DurableRowsWriter::create(&path, &schema).unwrap();
    for (id, name) in [(1, "東京"), (2, "大阪")] {
        capture
            .write_row(&Row {
                row: id,
                values: vec![Value::Int(id as i64), Value::Text(name.into())],
            })
            .unwrap();
    }
    capture.finish().unwrap();
    assert_eq!(
        hoppin_engine::recovery::append_captured_rows(&path, &url, "result", "run-1/output")
            .unwrap(),
        2
    );
    assert_eq!(
        hoppin_engine::recovery::append_captured_rows(&path, &url, "result", "run-1/output")
            .unwrap(),
        2
    );
    assert_eq!(
        query(&url, "SELECT id, name FROM result ORDER BY id"),
        vec![
            vec![Some("1".into()), Some("東京".into())],
            vec![Some("2".into()), Some("大阪".into())]
        ]
    );
    let changed_path = dir.join("changed");
    let mut changed =
        hoppin_engine::spill::DurableRowsWriter::create(&changed_path, &schema).unwrap();
    changed
        .write_row(&Row {
            row: 1,
            values: vec![Value::Int(7), Value::Text("変更".into())],
        })
        .unwrap();
    changed.finish().unwrap();
    let error = hoppin_engine::recovery::append_captured_rows(
        &changed_path,
        &url,
        "result",
        "run-1/output",
    )
    .unwrap_err();
    assert!(error.contains("different output"), "{error}");
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
    assert!(
        hoppin_engine::recovery::append_captured_rows(&path, &url, "result", "run-2/output")
            .is_err()
    );
    assert_eq!(
        query(&url, "SELECT COUNT(*) FROM result")[0][0].as_deref(),
        Some("2")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn captured_many_rows_can_be_resumed_without_duplicates() {
    use hoppin_core::data::{DataType, Field, Row, Schema, Value};
    let dir = std::env::temp_dir().join(format!(
        "hoppin-large-replay-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("data.db").display());
    block(async {
        Db::connect(&url)
            .await
            .unwrap()
            .execute("CREATE TABLE result (id INTEGER)")
            .await
            .unwrap();
    });
    let path = dir.join("rows");
    let schema = Schema::new(vec![Field::new("id", DataType::Integer)]);
    let mut capture = hoppin_engine::spill::DurableRowsWriter::create(&path, &schema).unwrap();
    for id in 0..2000 {
        capture
            .write_row(&Row {
                row: id,
                values: vec![Value::Int(id as i64)],
            })
            .unwrap();
    }
    capture.finish().unwrap();
    for _ in 0..2 {
        assert_eq!(
            hoppin_engine::recovery::append_captured_rows(&path, &url, "result", "large-run")
                .unwrap(),
            2000
        );
    }
    assert_eq!(
        query(&url, "SELECT COUNT(*), COUNT(DISTINCT id) FROM result")[0],
        vec![Some("2000".into()), Some("2000".into())]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn simultaneous_replays_do_not_duplicate_rows() {
    use hoppin_core::data::{DataType, Field, Row, Schema, Value};
    let dir = std::env::temp_dir().join(format!(
        "hoppin-concurrent-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("data.db").display());
    block(async {
        Db::connect(&url)
            .await
            .unwrap()
            .execute("CREATE TABLE result (id INTEGER)")
            .await
            .unwrap();
    });
    let path = dir.join("rows");
    let schema = Schema::new(vec![Field::new("id", DataType::Integer)]);
    let mut capture = hoppin_engine::spill::DurableRowsWriter::create(&path, &schema).unwrap();
    for id in 0..2000 {
        capture
            .write_row(&Row {
                row: id,
                values: vec![Value::Int(id as i64)],
            })
            .unwrap();
    }
    capture.finish().unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let barrier = barrier.clone();
            let path = path.clone();
            let url = url.clone();
            std::thread::spawn(move || {
                barrier.wait();
                hoppin_engine::recovery::append_captured_rows(&path, &url, "result", "same-run")
            })
        })
        .collect();
    barrier.wait();
    let results: Vec<_> = handles
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect();
    assert!(results.iter().any(Result::is_ok), "{results:?}");
    assert_eq!(
        hoppin_engine::recovery::append_captured_rows(&path, &url, "result", "same-run").unwrap(),
        2000
    );
    assert_eq!(
        query(&url, "SELECT COUNT(*), COUNT(DISTINCT id) FROM result")[0],
        vec![Some("2000".into()), Some("2000".into())]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn simultaneous_postgres_replays_do_not_duplicate_rows() {
    use hoppin_core::data::{DataType, Field, Row, Schema, Value};
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        return;
    };
    let suffix = fastrand::u64(..);
    let dir = std::env::temp_dir().join(format!("hoppin-pg-concurrent-{suffix}"));
    std::fs::create_dir_all(&dir).unwrap();
    let table = format!("hoppin_concurrent_{suffix}");
    let marker = format!("concurrent-{suffix}");
    block(async {
        Db::connect(&url)
            .await
            .unwrap()
            .execute(&format!("CREATE TABLE {table} (id INTEGER)"))
            .await
            .unwrap();
    });
    let path = dir.join("rows");
    let schema = Schema::new(vec![Field::new("id", DataType::Integer)]);
    let mut capture = hoppin_engine::spill::DurableRowsWriter::create(&path, &schema).unwrap();
    for id in 0..2000 {
        capture
            .write_row(&Row {
                row: id,
                values: vec![Value::Int(id as i64)],
            })
            .unwrap();
    }
    capture.finish().unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let (barrier, path, url, table, marker) = (
                barrier.clone(),
                path.clone(),
                url.clone(),
                table.clone(),
                marker.clone(),
            );
            std::thread::spawn(move || {
                barrier.wait();
                hoppin_engine::recovery::append_captured_rows(&path, &url, &table, &marker)
            })
        })
        .collect();
    barrier.wait();
    let results: Vec<_> = handles
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect();
    assert!(results.iter().any(Result::is_ok), "{results:?}");
    assert_eq!(
        hoppin_engine::recovery::append_captured_rows(&path, &url, &table, &marker).unwrap(),
        2000
    );
    assert_eq!(
        query(
            &url,
            &format!("SELECT COUNT(*), COUNT(DISTINCT id) FROM {table}")
        )[0],
        vec![Some("2000".into()), Some("2000".into())]
    );
    block(async {
        let mut db = Db::connect(&url).await.unwrap();
        db.execute(&format!(
            "DELETE FROM hoppin_recovery_commits WHERE marker = '{}'",
            marker
        ))
        .await
        .unwrap();
        db.execute(&format!("DROP TABLE {table}")).await.unwrap();
    });
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn captured_rows_replay_once_into_postgres() {
    use hoppin_core::data::{DataType, Field, Row, Schema, Value};
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        return;
    };
    let suffix = fastrand::u64(..);
    let dir = std::env::temp_dir().join(format!("hoppin-pg-replay-{suffix}"));
    std::fs::create_dir_all(&dir).unwrap();
    let table = format!("hoppin_replay_test_{suffix}");
    let marker = format!("run-{suffix}/output");
    block(async {
        Db::connect(&url)
            .await
            .unwrap()
            .execute(&format!("CREATE TABLE {table} (id INTEGER, name TEXT)"))
            .await
            .unwrap();
    });
    let path = dir.join("rows");
    let schema = Schema::new(vec![
        Field::new("id", DataType::Integer),
        Field::new("name", DataType::String),
    ]);
    let mut capture = hoppin_engine::spill::DurableRowsWriter::create(&path, &schema).unwrap();
    for (id, name) in [(1, "東京"), (2, "大阪")] {
        capture
            .write_row(&Row {
                row: id,
                values: vec![Value::Int(id as i64), Value::Text(name.into())],
            })
            .unwrap();
    }
    capture.finish().unwrap();
    assert_eq!(
        hoppin_engine::recovery::append_captured_rows(&path, &url, &table, &marker).unwrap(),
        2
    );
    assert_eq!(
        hoppin_engine::recovery::append_captured_rows(&path, &url, &table, &marker).unwrap(),
        2
    );
    assert_eq!(
        query(&url, &format!("SELECT id, name FROM {table} ORDER BY id")),
        vec![
            vec![Some("1".into()), Some("東京".into())],
            vec![Some("2".into()), Some("大阪".into())]
        ]
    );
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
    assert!(
        hoppin_engine::recovery::append_captured_rows(
            &path,
            &url,
            &table,
            &format!("{marker}-other")
        )
        .is_err()
    );
    assert_eq!(
        query(&url, &format!("SELECT COUNT(*) FROM {table}"))[0][0].as_deref(),
        Some("2")
    );
    block(async {
        let mut db = Db::connect(&url).await.unwrap();
        db.execute(&format!(
            "DELETE FROM hoppin_recovery_commits WHERE marker = '{}'",
            marker
        ))
        .await
        .unwrap();
        db.execute(&format!("DROP TABLE {table}")).await.unwrap();
    });
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_reject_log_rolls_back_sqlite_output() {
    let dir = std::env::temp_dir().join(format!("hoppin-reject-db-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("data.db").display());
    block(async {
        let mut db = Db::connect(&url).await.unwrap();
        db.execute("CREATE TABLE IF NOT EXISTS result (id INTEGER, quantity INTEGER)")
            .await
            .unwrap();
        db.execute("DELETE FROM result").await.unwrap();
        db.execute("INSERT INTO result VALUES (99, 99)")
            .await
            .unwrap();
    });
    std::fs::write(dir.join("input.csv"), "id,quantity\n1,12\n2,bad\n").unwrap();
    let def = parse(
        r#"
name = "reject failure"
[parameters]
DB = ""
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = { id = "integer", quantity = "integer" }
[[steps]]
name = "output"
type = "db-output"
url = "${DB}"
table = "result"
"#,
    )
    .unwrap();
    let opts = RunOptions {
        base_dir: dir.clone(),
        params: vec![("DB".into(), url.clone())],
        reject_file: Some(dir.clone()),
        ..RunOptions::default()
    };
    let error = run(&def, &opts).unwrap_err();
    assert!(error.contains("cannot write rejected rows"), "{error}");
    assert_eq!(
        query(&url, "SELECT id, quantity FROM result"),
        vec![vec![Some("99".into()), Some("99".into())]]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_reject_log_rolls_back_postgres_output() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("hoppin-reject-pg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let table = format!("hoppin_reject_test_{}", std::process::id());
    block(async {
        let mut db = Db::connect(&url).await.unwrap();
        db.execute(&format!(
            "CREATE TABLE {table} (id INTEGER, quantity INTEGER)"
        ))
        .await
        .unwrap();
        db.execute(&format!("INSERT INTO {table} VALUES (99, 99)"))
            .await
            .unwrap();
    });
    std::fs::write(dir.join("input.csv"), "id,quantity\n1,12\n2,bad\n").unwrap();
    let def = parse(&format!(
        r#"
name = "reject failure"
[parameters]
DB = ""
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "cast"
type = "cast"
columns = {{ id = "integer", quantity = "integer" }}
[[steps]]
name = "output"
type = "db-output"
url = "${{DB}}"
table = "{table}"
"#
    ))
    .unwrap();
    let opts = RunOptions {
        base_dir: dir.clone(),
        params: vec![("DB".into(), url.clone())],
        reject_file: Some(dir.clone()),
        ..RunOptions::default()
    };
    let error = run(&def, &opts).unwrap_err();
    assert!(error.contains("cannot write rejected rows"), "{error}");
    assert_eq!(
        query(&url, &format!("SELECT id, quantity FROM {table}")),
        vec![vec![Some("99".into()), Some("99".into())]]
    );
    block(async {
        Db::connect(&url)
            .await
            .unwrap()
            .execute(&format!("DROP TABLE {table}"))
            .await
            .unwrap();
    });
    std::fs::remove_dir_all(dir).unwrap();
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

/// Without validity columns a `dimension` step is Hop's combination lookup:
/// known keys (an empty one too) keep their technical key, new ones are added.
#[test]
fn dimension_without_history() {
    let dir = std::env::temp_dir().join(format!("hoppin-combination-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("dwh.db").display());
    block(async {
        let mut db = Db::connect(&url).await.unwrap();
        db.execute("DROP TABLE IF EXISTS junk").await.unwrap();
        db.execute("CREATE TABLE junk (tk INTEGER, a TEXT, b TEXT)")
            .await
            .unwrap();
        db.execute("INSERT INTO junk VALUES (5, 'x', NULL)")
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
name = "combination"
type = "dimension"
url = "${DB}"
table = "junk"
keys = { a = "a", b = "b" }
key = "tk"
valid-from = ""
valid-to = ""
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
        params: vec![("DB".into(), url)],
        use_env: false,
        ..RunOptions::default()
    };
    std::fs::write(dir.join("in.csv"), "a,b\nx,\ny,1\ny,1\n").unwrap();
    for _ in 0..2 {
        run(&def, &opts).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("out.csv")).unwrap(),
            "a,b,tk\nx,,5\ny,1,6\ny,1,6\n"
        );
    }
}

#[test]
fn staged_output_totals_and_failed_reconciliation_preserve_published_rows() {
    let dir = tempfile::tempdir().unwrap();
    let mut urls = vec![(
        "sqlite",
        format!(
            "sqlite://{}?mode=rwc",
            dir.path().join("totals.db").display()
        ),
    )];
    for (name, key) in [
        ("postgres", "HOPPIN_TEST_POSTGRES_URL"),
        ("mysql", "HOPPIN_TEST_MYSQL_URL"),
        ("mariadb", "HOPPIN_TEST_MARIADB_URL"),
        ("sqlserver", "HOPPIN_TEST_SQLSERVER_URL"),
        ("oracle", "HOPPIN_TEST_ORACLE_URL"),
    ] {
        if let Ok(url) = std::env::var(key)
            && !url.is_empty()
        {
            urls.push((name, url));
        }
    }
    for (backend, url) in urls {
        let table = format!("hoppin_totals_{:x}", fastrand::u64(..));
        let (quoted, id, amount) = block(async {
            let mut db = Db::connect(&url).await.unwrap();
            let d = db.dialect();
            let q = d.quote_name(&table);
            let id = d.quote_ident("id");
            let amount = d.quote_ident("amount");
            db.execute(&format!(
                "CREATE TABLE {q} ({id} INTEGER, {amount} DECIMAL(12,2))"
            ))
            .await
            .unwrap();
            db.execute(&format!("INSERT INTO {q} ({id},{amount}) VALUES (99,7)"))
                .await
                .unwrap();
            (q, id, amount)
        });
        let text = format!(
            r#"
name='staged totals'
[[steps]]
name='in'
type='data-grid'
columns=['id','amount']
rows=[['1','10.25'],['2','-2.00']]
[[steps]]
name='out'
type='db-output'
url='${{DB}}'
table='{table}'
truncate=true
sum-columns=['${{TOTAL}}']
"#
        );
        let options = RunOptions {
            base_dir: dir.path().into(),
            params: vec![
                ("DB".into(), url.clone()),
                ("TOTAL".into(), "amount".into()),
            ],
            ..Default::default()
        };
        let definition = parse(&text).unwrap();
        let saved = definition.to_toml();
        let definition = parse(&saved).unwrap();
        run(&definition, &options).unwrap_or_else(|e| panic!("{backend}: {e}"));
        let totals = || {
            query(
                &url,
                &format!("SELECT COUNT(*),SUM({amount}),MIN({id}) FROM {quoted}"),
            )
        };
        let expected = totals();
        assert_eq!(expected[0][0], Some("2".into()), "{backend}");
        assert_eq!(
            expected[0][1].as_deref().unwrap().parse::<f64>().unwrap(),
            8.25,
            "{backend}"
        );
        for bad in [
            text.replace("'-2.00'", "'bad'"),
            text.replace("sum-columns=['${TOTAL}']", "sum-columns=['missing']"),
            text.replace(
                "sum-columns=['${TOTAL}']",
                "sum-columns=['amount','amount']",
            ),
        ] {
            let definition = parse(&bad).unwrap();
            assert!(run(&definition, &options).is_err(), "{backend}");
            assert_eq!(totals(), expected, "{backend}");
        }
        let append = parse(&text.replace("truncate=true", "truncate=false")).unwrap();
        run(&append, &options).unwrap();
        assert_eq!(totals()[0][0], Some("4".into()), "{backend}");
        block(async {
            let mut db = Db::connect(&url).await.unwrap();
            db.execute(&format!("DROP TABLE {quoted}")).await.unwrap();
        });
    }
}

#[test]
fn final_replacement_checks_rollback_trigger_changes_before_commit() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("checks.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());
    for action in [
        "UPDATE result SET amount=amount+1 WHERE id=NEW.id",
        "DELETE FROM result WHERE id=NEW.id",
    ] {
        let connection = rusqlite::Connection::open(&file).unwrap();
        connection.execute_batch("DROP TABLE IF EXISTS result; CREATE TABLE result(id INTEGER,amount DECIMAL(12,2)); INSERT INTO result VALUES (99,7);").unwrap();
        connection
            .execute_batch(&format!(
                "CREATE TRIGGER change_after_insert AFTER INSERT ON result BEGIN {action}; END;"
            ))
            .unwrap();
        drop(connection);
        let text = r#"
[[steps]]
name='in'
type='data-grid'
columns=['id','amount']
rows=[['1','10.25'],['2','-2.00']]
[[steps]]
name='out'
type='db-output'
url='${DB}'
table='result'
truncate=true
sum-columns=['amount']
"#;
        let result = run(
            &parse(text).unwrap(),
            &RunOptions {
                base_dir: d.path().into(),
                params: vec![("DB".into(), url.clone())],
                ..Default::default()
            },
        );
        assert!(result.unwrap_err().contains("published"));
        assert_eq!(
            query(&url, "SELECT id,amount FROM result")[0],
            vec![Some("99".into()), Some("7".into())]
        );
    }
}

#[test]
fn a_mysql_db_query_transaction_writes_all_rows_or_none() {
    for var in ["HOPPIN_TEST_MYSQL_URL", "HOPPIN_TEST_MARIADB_URL"] {
        let Ok(url) = std::env::var(var) else {
            continue;
        };
        let dir = std::env::temp_dir().join(format!("hoppin-my-tx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let table = format!("hoppin_tx_{}", std::process::id());
        block(async {
            let mut db = Db::connect(&url).await.unwrap();
            db.execute(&format!("DROP TABLE IF EXISTS {table}"))
                .await
                .unwrap();
            db.execute(&format!("CREATE TABLE {table} (id INT PRIMARY KEY)"))
                .await
                .unwrap();
        });
        let def = |sql: &str| {
            parse(&format!(
                r#"
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
[[steps]]
name = "write"
type = "db-query"
url = '{url}'
execute = true
transaction = true
params = ["id"]
query = "{sql}"
"#
            ))
            .unwrap()
        };
        let opts = RunOptions {
            base_dir: dir.clone(),
            ..RunOptions::default()
        };
        let count = || query(&url, &format!("SELECT COUNT(*) FROM {table}"));
        let insert = format!("INSERT INTO {table} VALUES (?)");
        // The last row repeats a key: nothing stays.
        std::fs::write(dir.join("input.csv"), "id\n1\n2\n3\n1\n").unwrap();
        assert!(run(&def(&insert), &opts).is_err(), "{var}");
        assert_eq!(count(), vec![vec![Some("0".into())]], "{var}");
        std::fs::write(dir.join("input.csv"), "id\n1\n2\n3\n").unwrap();
        run(&def(&insert), &opts).unwrap();
        assert_eq!(count(), vec![vec![Some("3".into())]], "{var}");
        // A statement that would commit is refused before it runs.
        let error = run(&def(&format!("TRUNCATE TABLE {table}")), &opts).unwrap_err();
        assert!(error.contains("can commit by itself"), "{error}");
        assert_eq!(count(), vec![vec![Some("3".into())]], "{var}");
        // A table that cannot roll back is refused before anything is written.
        let myisam = format!("{table}_myisam");
        block(async {
            let mut db = Db::connect(&url).await.unwrap();
            db.execute(&format!("DROP TABLE IF EXISTS {myisam}"))
                .await
                .unwrap();
            db.execute(&format!("CREATE TABLE {myisam} (id INT) ENGINE=MyISAM"))
                .await
                .unwrap();
        });
        let both = format!("INSERT INTO {table} VALUES (? + 10); INSERT INTO {myisam} VALUES (1)");
        let error = run(&def(&both), &opts).unwrap_err();
        assert!(error.contains("cannot roll back"), "{error}");
        assert_eq!(count(), vec![vec![Some("3".into())]], "{var}");
        assert_eq!(
            query(&url, &format!("SELECT COUNT(*) FROM {myisam}")),
            vec![vec![Some("0".into())]],
            "{var}"
        );
        // Nor is a view over it, even through another view. A view over a
        // table that can roll back is written.
        let (inner, outer, good) = (
            format!("{table}_v1"),
            format!("{table}_v2"),
            format!("{table}_good"),
        );
        block(async {
            let mut db = Db::connect(&url).await.unwrap();
            for sql in [
                format!("CREATE OR REPLACE VIEW {inner} AS SELECT id FROM {myisam}"),
                format!("CREATE OR REPLACE VIEW {outer} AS SELECT id FROM {inner}"),
                format!("CREATE OR REPLACE VIEW {good} AS SELECT id FROM {table}"),
            ] {
                db.execute(&sql).await.unwrap();
            }
        });
        for view in [&inner, &outer] {
            let error = run(&def(&format!("INSERT INTO {view} VALUES (1)")), &opts).unwrap_err();
            assert!(error.contains("cannot roll back"), "{error}");
            assert!(error.contains(&format!("view `{view}`")), "{error}");
        }
        assert_eq!(
            query(&url, &format!("SELECT COUNT(*) FROM {myisam}")),
            vec![vec![Some("0".into())]],
            "{var}"
        );
        run(&def(&format!("INSERT INTO {good} VALUES (? + 20)")), &opts).unwrap();
        assert_eq!(count(), vec![vec![Some("6".into())]], "{var}");
        block(async {
            let mut db = Db::connect(&url).await.unwrap();
            for view in [&good, &outer, &inner] {
                db.execute(&format!("DROP VIEW {view}")).await.unwrap();
            }
        });
        block(async {
            let mut db = Db::connect(&url).await.unwrap();
            db.execute(&format!("DROP TABLE {table}")).await.unwrap();
            db.execute(&format!("DROP TABLE {myisam}")).await.unwrap();
        });
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn postgres_batched_db_query_writes_the_rows_and_names_the_failing_one() {
    let Ok(url) = std::env::var("HOPPIN_TEST_POSTGRES_URL") else {
        return;
    };
    let table = format!("hoppin_batch_test_{}", std::process::id());
    let pipeline = |rows: &str| {
        parse(&format!(
            r#"
name = "batch"
[[steps]]
name = "g"
type = "data-grid"
columns = ["a"]
rows = [{rows}]
[[steps]]
name = "w"
type = "db-query"
url = "{url}"
execute = true
transaction = true
batch-size = 2
params = ["a"]
query = "CREATE TABLE IF NOT EXISTS {table} (a int PRIMARY KEY); INSERT INTO {table} SELECT CAST(? AS int) -- a"
"#
        ))
        .unwrap()
    };
    let opts = RunOptions::default();
    let count = format!("SELECT count(*) FROM {table}");
    run(&pipeline("['1'], ['2'], ['3'], ['4'], ['5']"), &opts).unwrap();
    assert_eq!(query(&url, &count), vec![vec![Some("5".into())]]);
    // The fourth row repeats a key: the error names it and nothing of this
    // run stays.
    let error = run(&pipeline("['6'], ['7'], ['8'], ['1'], ['9']"), &opts).unwrap_err();
    assert!(
        error.contains("row 4: step `w` (db-query)") && error.contains("duplicate key"),
        "{error}"
    );
    assert_eq!(query(&url, &count), vec![vec![Some("5".into())]]);
    block(async {
        Db::connect(&url)
            .await
            .unwrap()
            .execute(&format!("DROP TABLE {table}"))
            .await
            .unwrap();
    });
}

/// Decimals of 38 digits go into a table and come back with every digit.
#[test]
fn decimals_of_38_digits_go_to_a_server_and_back() {
    let wide = "id,a\n\
                1,123456789012345678901234567890.12345678\n\
                2,-999999999999999999999999999999.99999999\n\
                3,0.00000001\n";
    for var in [
        "HOPPIN_TEST_POSTGRES_URL",
        "HOPPIN_TEST_MYSQL_URL",
        "HOPPIN_TEST_MARIADB_URL",
        "HOPPIN_TEST_SQLSERVER_URL",
        "HOPPIN_TEST_ORACLE_URL",
    ] {
        let Ok(url) = std::env::var(var) else {
            continue;
        };
        let dir = std::env::temp_dir().join(format!("hoppin-wide-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let table = format!("hoppin_wide_{}", std::process::id());
        // Oracle would write names without quotes in capitals.
        let (quoted, id, a) = block(async {
            let db = Db::connect(&url).await.unwrap();
            let d = db.dialect();
            (
                d.quote_name(&table),
                d.quote_ident("id"),
                d.quote_ident("a"),
            )
        });
        block(async {
            let mut db = Db::connect(&url).await.unwrap();
            db.execute(&format!("DROP TABLE IF EXISTS {quoted}"))
                .await
                .unwrap();
            db.execute(&format!(
                "CREATE TABLE {quoted} ({id} INT PRIMARY KEY, {a} DECIMAL(38,8))"
            ))
            .await
            .unwrap();
        });
        std::fs::write(dir.join("in.csv"), wide).unwrap();
        let opts = RunOptions {
            base_dir: dir.clone(),
            ..RunOptions::default()
        };
        for pipeline in [
            format!(
                "[[steps]]\nname='in'\ntype='csv-input'\nfile='in.csv'\n\
                 [[steps]]\nname='out'\ntype='db-output'\nurl='{url}'\ntable='{table}'\n"
            ),
            format!(
                "[[steps]]\nname='in'\ntype='db-input'\nurl='{url}'\n\
                 query='SELECT {id}, {a} FROM {quoted} ORDER BY {id}'\n\
                 [[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'\n"
            ),
        ] {
            run(&parse(&pipeline).unwrap(), &opts).unwrap();
        }
        // Every digit of every value; Oracle writes the names in capitals.
        let back = std::fs::read_to_string(dir.join("out.csv")).unwrap();
        assert_eq!(back.to_lowercase(), wide, "{var}");
        block(async {
            let mut db = Db::connect(&url).await.unwrap();
            db.execute(&format!("DROP TABLE {quoted}")).await.unwrap();
        });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
