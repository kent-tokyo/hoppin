//! Incremental loads in pieces: whatever the source gains between runs, in
//! the database's own order, arrives exactly once. This is where the SQL
//! condition has to agree with how Hoppin picks the last row
//! (CP02, CP03, CP09 and CP10 of `formal/checkpoint/`).

use std::path::Path;

mod common;
use common::hoppin;

fn sql(url: &str, statements: &[String]) {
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

fn export(url: &str, query: &str) -> Vec<String> {
    let (code, out, err) = hoppin(&["db", "export", "--url", url, "--query", query]);
    assert_eq!(code, Some(0), "{out}{err}");
    out.lines().skip(1).map(str::to_string).collect()
}

/// A small deterministic generator (xorshift).
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// A column type and the values it takes, written as SQL literals.
struct Column {
    name: &'static str,
    sql: &'static str,
    values: &'static [&'static str],
    /// How the source gains rows: by the value, oldest first.
    order: &'static str,
}

const COLUMNS: &[Column] = &[
    Column {
        name: "integer",
        sql: "INTEGER",
        values: &[
            "-5",
            "0",
            "9",
            "10",
            "100",
            "9007199254740992",
            "9007199254740993",
        ],
        order: "at, id",
    },
    Column {
        name: "real",
        sql: "REAL",
        values: &[
            "-1.5",
            "0.1",
            "0.30000000000000004",
            "0.3",
            "2.0",
            "10.0",
            "1e20",
        ],
        order: "at, id",
    },
    Column {
        name: "text",
        sql: "TEXT",
        values: &[
            "''",
            "'10'",
            "'9'",
            "'A'",
            "'a'",
            "'Ａ'",
            "'あ'",
            "'\u{ff5e}'",
            "'😀'",
            "'a '",
            "'a'''",
        ],
        order: "at, id",
    },
    Column {
        name: "timestamp text",
        sql: "TEXT",
        values: &[
            "'2026-01-01 09:59:59'",
            "'2026-01-01 10:00:00'",
            "'2026-01-01 10:00:00.000'",
            "'2026-01-01 10:00:00.5'",
            "'2026-01-01 10:00:01'",
        ],
        order: "at, id",
    },
    Column {
        name: "datetime",
        sql: "DATETIME",
        values: &[
            "'2026-01-01 10:00:00'",
            "'2026-01-01 10:00:00.000'",
            "'2026-01-01 10:00:00.500'",
            "'2026-01-01T09:00:00'",
            "'2026-01-01T11:00:00'",
            "'2026-01-01 11:00'",
            "'2026-01-02 00:00:00'",
        ],
        order: "julianday(at), id",
    },
    Column {
        name: "date",
        sql: "DATE",
        values: &[
            "'2025-12-31'",
            "'2026-01-01'",
            "'2026-01-02'",
            "'2026-10-01'",
        ],
        order: "at, id",
    },
];

/// Loads rows in the database's order, a few at a time, and returns what
/// went wrong.
fn load_in_pieces(d: &Path, column: &Column, seed: u64) -> Option<String> {
    let url = format!("sqlite://{}?mode=rwc", d.join("db.sqlite").display());
    let mut random = Random(seed * 2654435761 + 1);
    let kind = column.sql;
    sql(
        &url,
        &[
            "DROP TABLE IF EXISTS pool".into(),
            "DROP TABLE IF EXISTS src".into(),
            "DROP TABLE IF EXISTS out".into(),
            format!("CREATE TABLE pool (at {kind}, id INTEGER PRIMARY KEY)"),
            format!("CREATE TABLE src (at {kind}, id INTEGER PRIMARY KEY)"),
            format!("CREATE TABLE out (at {kind}, id INTEGER)"),
        ],
    );
    let rows: Vec<String> = (0..24)
        .map(|id| {
            let v = column.values[random.below(column.values.len())];
            format!("INSERT INTO pool VALUES ({v}, {id})")
        })
        .collect();
    sql(&url, &rows);
    let file = d.join("load.toml");
    std::fs::write(
        &file,
        format!(
            "name = \"load\"\n[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = '{url}'\n\
             table = \"src\"\nincremental = \"at\"\n\
             [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = '{url}'\ntable = \"out\"\n\
             [[hops]]\nfrom = \"in\"\nto = \"out\"\n"
        ),
    )
    .unwrap();
    let _ = std::fs::remove_file(d.join("load.state.json"));
    let mut done = 0;
    while done < 24 {
        let take = 1 + random.below(5);
        sql(
            &url,
            &[format!(
                "INSERT INTO src SELECT at, id FROM pool ORDER BY {} LIMIT {take} OFFSET {done}",
                column.order
            )],
        );
        done += take;
        let (code, out, err) = hoppin(&["run", file.to_str().unwrap()]);
        if code != Some(0) {
            return Some(format!("seed {seed}: run failed: {out}{err}"));
        }
    }
    let query = |t: &str| format!("SELECT quote(at), id FROM {t} ORDER BY id");
    let (want, got) = (export(&url, &query("src")), export(&url, &query("out")));
    // What matters is which rows arrived, not how a value was written back.
    let ids = |rows: &[String]| -> Vec<String> {
        let mut ids: Vec<String> = rows
            .iter()
            .map(|r| r.rsplit(',').next().unwrap().to_string())
            .collect();
        ids.sort();
        ids
    };
    (ids(&want) != ids(&got)).then(|| {
        let state = std::fs::read_to_string(d.join("load.state.json")).unwrap_or_default();
        format!(
            "seed {seed}: {} rows in the source, {} arrived\nsource {want:?}\noutput {got:?}\n{state}",
            want.len(),
            got.len()
        )
    })
}

#[test]
fn every_row_arrives_exactly_once_whatever_its_type() {
    let d = std::env::temp_dir().join(format!("hoppin-cp-matrix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let seeds: u64 = std::env::var("HOPPIN_CHECKPOINT_SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(6);
    let mut wrong = Vec::new();
    for column in COLUMNS {
        let found: Vec<String> = (0..seeds)
            .filter_map(|seed| load_in_pieces(&d, column, seed))
            .collect();
        if let Some(first) = found.first() {
            wrong.push(format!(
                "== {}: {} of {seeds}\n{first}",
                column.name,
                found.len()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    std::fs::remove_dir_all(d).unwrap();
}

/// Two key columns that may be NULL: rows told apart by them still arrive.
#[test]
fn a_null_in_the_key_hides_no_later_row() {
    let d = std::env::temp_dir().join(format!("hoppin-cp-null-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let url = format!("sqlite://{}?mode=rwc", d.join("db.sqlite").display());
    sql(
        &url,
        &[
            "CREATE TABLE src (at INTEGER, a INTEGER, b INTEGER)".into(),
            "CREATE TABLE out (at INTEGER, a INTEGER, b INTEGER)".into(),
        ],
    );
    let file = d.join("load.toml");
    std::fs::write(
        &file,
        format!(
            "name = \"load\"\n[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = '{url}'\n\
             table = \"src\"\nincremental = \"at\"\nincremental-key = [\"a\", \"b\"]\n\
             [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = '{url}'\ntable = \"out\"\n\
             [[hops]]\nfrom = \"in\"\nto = \"out\"\n"
        ),
    )
    .unwrap();
    // Each row comes after the one before, NULL first.
    for row in [
        "1, NULL, NULL",
        "1, NULL, 1",
        "1, NULL, 2",
        "1, 1, NULL",
        "1, 1, 1",
        "1, 2, NULL",
        "1, 2, 0",
        "2, NULL, NULL",
    ] {
        sql(&url, &[format!("INSERT INTO src VALUES ({row})")]);
        let (code, out, err) = hoppin(&["run", file.to_str().unwrap()]);
        assert_eq!(code, Some(0), "{row}: {out}{err}");
        let query = |t: &str| format!("SELECT at, quote(a), quote(b) FROM {t} ORDER BY at, a, b");
        assert_eq!(
            export(&url, &query("out")),
            export(&url, &query("src")),
            "after {row}"
        );
    }
    std::fs::remove_dir_all(d).unwrap();
}
