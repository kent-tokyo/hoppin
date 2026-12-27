#[tokio::test]
async fn a_server_that_never_answers_is_given_up() {
    let never = std::future::pending::<Result<(), super::DbError>>();
    let e = super::answered_within(std::time::Duration::from_millis(20), never)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("did not answer"), "{e}");
}

use super::*;

#[test]
fn deadlock_victims_are_recognised() {
    let e = DbError(
        "Transaction (Process ID 69) was deadlocked on lock resources with another process \
             and has been chosen as the deadlock victim. Rerun the transaction."
            .into(),
    );
    assert!(is_deadlock_victim(&e));
    assert!(!is_deadlock_victim(&DbError(
        "Invalid object name 'x'.".into()
    )));
}

#[test]
fn urls() {
    assert_eq!(dialect_of_url("postgresql://h/db"), Some(Dialect::Postgres));
    assert_eq!(dialect_of_url("MARIADB://h/db"), Some(Dialect::MariaDb));
    assert_eq!(dialect_of_url("sqlserver://h"), Some(Dialect::SqlServer));
    assert_eq!(dialect_of_url("oracle://h"), Some(Dialect::Oracle));
    assert_eq!(dialect_of_url("db2://h"), None);
    assert_eq!(
        dialect_of_url("cockroachdb://h/db"),
        Some(Dialect::Postgres)
    );
    assert_eq!(dialect_of_url("yugabytedb://h/db"), Some(Dialect::Postgres));
    assert_eq!(dialect_of_url("tidb://h/db"), Some(Dialect::MySql));
    assert_eq!(dialect_of_url("sqlite::memory:"), Some(Dialect::Sqlite));
    assert_eq!(dialect_of_url("sqlite://売上.db"), Some(Dialect::Sqlite));
    assert_eq!(
        redact_url("mysql://root:p@ss:w@rd@db:3306/売上"),
        "mysql://root:***@db:3306/売上"
    );
    assert_eq!(redact_url("postgres://h/db"), "postgres://h/db");
}

#[derive(Default)]
struct Collect(Vec<String>);

impl RecordSink for Collect {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0.push(format!("{:?}", schema.fields));
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0.push(format!("{} {:?}", row.row, row.values));
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        Ok(())
    }
}

/// Reading a SQLite file directly gives what the driver gives.
#[tokio::test(flavor = "current_thread")]
async fn sqlite_file_read_matches_driver() {
    let file = std::env::temp_dir().join(format!(
        "hoppin-lite-{}-{:?}.db",
        std::process::id(),
        std::time::SystemTime::now()
    ));
    let url = format!("sqlite://{}?mode=rwc", file.display());
    let mut db = Db::connect(&url).await.unwrap();
    db.execute(
        "CREATE TABLE \"売上\" (id INTEGER PRIMARY KEY, n BIGINT, r REAL, \
             d DECIMAL(14,2), dt DATE, ts DATETIME, b BOOLEAN, s TEXT, x)",
    )
    .await
    .unwrap();
    let reals = [
        "0.1",
        "0.3",
        "49.47",
        "1e15",
        "1e16",
        "1e17",
        "123456789012345678",
        "5e-324",
        "1.7976931348623157e308",
        "-0.0",
        "1.0/3",
        "2.0/3*1e-7",
        "7639.725",
        "-1e300",
    ];
    for (i, r) in reals.iter().enumerate() {
        db.execute(&format!(
            "INSERT INTO \"売上\" VALUES ({i}, {}, {r}, {r}, '2026-01-31', \
                 '2026-01-31 12:34:56', {}, '漢字 {i}', {})",
            i64::MAX - i as i64,
            i % 2,
            ["NULL", "1", "2.5", "'t'", "x'41'"][i % 5]
        ))
        .await
        .unwrap();
    }
    let queries = [
        "SELECT * FROM \"売上\"",
        "SELECT r * 3, n - 1, d || '!', typeof(x) FROM \"売上\" ORDER BY r DESC",
        "SELECT 1; SELECT 2",
    ];
    for sql in queries {
        let mut direct = Collect::default();
        let mut driver = Collect::default();
        assert!(db.lite.is_some());
        db.copy_query(sql, &mut direct).await.unwrap();
        let lite = db.lite.take();
        db.copy_query(sql, &mut driver).await.unwrap();
        db.lite = lite;
        assert_eq!(direct.0, driver.0, "{sql}");
    }
    // Bytes that are not UTF-8 come as hex (the driver stops there).
    let mut direct = Collect::default();
    db.copy_query("SELECT x'FF00'", &mut direct).await.unwrap();
    assert!(direct.0[1].contains("0xFF00"), "{:?}", direct.0);
    drop(db);
    let _ = std::fs::remove_file(&file);
}
