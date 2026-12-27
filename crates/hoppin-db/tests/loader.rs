//! [`Db::loader`] writes to a SQLite file exactly what [`Db`] itself writes.

use hoppin_core::data::Value;
use hoppin_core::sql::Session;
use hoppin_db::Db;

const SCHEMA: &str = "
CREATE TABLE p (id INTEGER PRIMARY KEY);
INSERT INTO p VALUES (1);
CREATE TABLE t (
    i INTEGER, s TEXT, r REAL, n NUMERIC, b BLOB, x, v VARCHAR(10), d DATE,
    req TEXT NOT NULL DEFAULT 'd' CHECK (req <> 'bad'), u TEXT UNIQUE,
    f INTEGER REFERENCES p (id)
);";

const COLUMNS: [&str; 8] = ["i", "s", "r", "n", "b", "x", "v", "d"];

fn values() -> Vec<Value> {
    let mut all = vec![
        Value::Null,
        Value::Bool(true),
        Value::Bool(false),
        Value::Int(0),
        Value::Int(-42),
        Value::Int((1 << 53) + 1),
        Value::Int(i64::MIN),
    ];
    for t in [
        "",
        "5",
        "007",
        "1.50",
        "1e3",
        " 7 ",
        "0x41ff",
        "\\x41FF",
        "0x4",
        "𠮷野家",
        "a\0b",
    ] {
        all.push(Value::Text(t.into()));
        all.push(Value::Decimal(t.into()));
    }
    all
}

/// Every value in every column.
fn rows() -> Vec<Vec<Value>> {
    values()
        .into_iter()
        .map(|v| vec![v; COLUMNS.len()])
        .collect()
}

async fn create(dir: &std::path::Path, name: &str) -> (String, std::path::PathBuf) {
    let path = dir.join(name);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(SCHEMA)
        .unwrap();
    (format!("sqlite:{}", path.display()), path)
}

fn dump(path: &std::path::Path) -> Vec<String> {
    let conn = rusqlite::Connection::open(path).unwrap();
    let all = ["i", "s", "r", "n", "b", "x", "v", "d", "req", "u", "f"]
        .map(|c| format!("typeof({c}) || ':' || quote({c}) || ':' || ifnull(hex({c}), '')"))
        .join(" || '|' || ");
    let mut stmt = conn
        .prepare(&format!("SELECT {all} FROM t ORDER BY rowid"))
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Runs a transaction and gives what each statement answered.
async fn script<S: Session>(session: &mut S) -> Vec<String> {
    let columns: Vec<String> = COLUMNS.map(String::from).to_vec();
    let text = |names: &[&str]| -> Vec<String> { names.iter().map(|n| n.to_string()).collect() };
    let one = |v: &str| vec![vec![Value::Text(v.into())]];
    let mut log = Vec::new();
    let mut note = |r: Result<(), String>| log.push(format!("{r:?}"));
    note(session.execute("BEGIN IMMEDIATE").await);
    note(
        session
            .execute("CREATE TEMP TABLE stage AS SELECT * FROM t WHERE 0")
            .await,
    );
    note(session.insert_rows("\"stage\"", &columns, &rows()).await);
    // A second batch of the same shape, then a shorter one.
    note(session.insert_rows("\"stage\"", &columns, &rows()).await);
    note(
        session
            .insert_rows("\"stage\"", &columns, &rows()[..3])
            .await,
    );
    note(
        session
            .execute("INSERT INTO t (i, s, r, n, b, x, v, d) SELECT i, s, r, n, b, x, v, d FROM stage; DROP TABLE stage")
            .await,
    );
    note(session.insert_rows("\"t\"", &columns, &rows()).await);
    note(
        session
            .insert_rows("\"t\"", &text(&["req"]), &one("bad"))
            .await,
    );
    note(
        session
            .insert_rows("\"t\"", &text(&["req"]), &[vec![Value::Null]])
            .await,
    );
    note(session.insert_rows("\"t\"", &text(&["f"]), &one("9")).await);
    note(
        session
            .insert_rows("\"t\"", &text(&["u"]), &[one("k"), one("k")].concat())
            .await,
    );
    note(
        session
            .insert_rows("\"t\"", &text(&["nope"]), &one("1"))
            .await,
    );
    note(
        session
            .insert_rows("\"nope\"", &text(&["u"]), &one("1"))
            .await,
    );
    note(session.execute("SELEC 1").await);
    note(session.execute("DELETE FROM nope").await);
    for sql in [
        "SELECT COUNT(*) FROM t",
        "SELECT '3.000'",
        "SELECT 3.0",
        "SELECT 'x'",
        "SELECT NULL",
        "SELECT 1 WHERE 0",
        "SELECT * FROM nope",
    ] {
        log.push(format!("{:?}", session.query_i64(sql).await));
    }
    log.push(format!("{:?}", session.execute("COMMIT").await));
    log
}

#[tokio::test]
async fn writes_and_answers_as_the_driver_does() {
    let dir = tempfile::tempdir().unwrap();
    let (driver_url, driver) = create(dir.path(), "driver.db").await;
    let (loader_url, loader) = create(dir.path(), "loader.db").await;
    let mut a = Db::connect(&driver_url).await.unwrap();
    let mut b = Db::connect(&loader_url).await.unwrap();
    let expected = script(&mut a).await;
    let got = script(&mut b.loader()).await;
    assert_eq!(got, expected);
    let written = dump(&driver);
    assert!(written.len() > 80, "{}", written.len());
    assert_eq!(dump(&loader), written);
}

#[tokio::test]
async fn dropping_an_open_transaction_rolls_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let (url, path) = create(dir.path(), "a.db").await;
    let mut db = Db::connect(&url).await.unwrap();
    {
        let mut loader = db.loader();
        loader.execute("BEGIN IMMEDIATE").await.unwrap();
        loader
            .execute("INSERT INTO t (s) VALUES ('x')")
            .await
            .unwrap();
    }
    assert!(dump(&path).is_empty());
    // The lock is gone too.
    Session::execute(&mut db, "INSERT INTO t (s) VALUES ('y')")
        .await
        .unwrap();
    assert_eq!(dump(&path).len(), 1);
}
