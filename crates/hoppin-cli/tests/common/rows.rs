//! Rows that show what a count cannot: a column moved, cut or changed.

use super::common::hoppin;

pub fn sql(url: &str, statement: &str) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = hoppin_db::Db::connect(url).await.unwrap();
            db.execute(statement).await.unwrap();
        });
}

/// A CSV of `rows` rows: several writing systems, a comma, a quote, an empty
/// value, a long decimal and a date.
pub fn input(rows: usize) -> String {
    let mut text = String::from("id,name,amount,day,note\n");
    for i in 0..rows {
        let note = match i % 4 {
            0 => String::new(),
            1 => format!("\"a,{i}\""),
            2 => format!("\"say \"\"{i}\"\"\""),
            _ => format!("한글 中文 {i}"),
        };
        text += &format!(
            "{i},名前{i},{}.{:04},2026-{:02}-{:02},{note}\n",
            1_234_567_890_123_u64 + i as u64,
            i % 10_000,
            i % 12 + 1,
            i % 28 + 1
        );
    }
    text
}

/// A new table for [`input`]. It has no key: a row loaded twice stays visible.
pub fn create(url: &str, table: &str) {
    // SQLite has no decimal type: its text column keeps the digits.
    let amount = if url.starts_with("sqlite") {
        "TEXT"
    } else {
        "DECIMAL(20,4)"
    };
    sql(url, &format!("DROP TABLE IF EXISTS {table}"));
    sql(
        url,
        &format!(
            "CREATE TABLE {table} (id INTEGER, name VARCHAR(100), amount {amount}, \
             day DATE, note VARCHAR(100))"
        ),
    );
}

/// The table holds the rows of `data`, each once, every column as written.
pub fn assert_loaded(url: &str, table: &str, data: &str) {
    let query = format!("SELECT * FROM {table} ORDER BY id");
    let (code, loaded, err) = hoppin(&["db", "export", "--url", url, "--query", &query]);
    assert_eq!(code, Some(0), "{loaded}{err}");
    for (got, want) in loaded.lines().zip(data.lines()) {
        assert_eq!(got, want);
    }
    assert_eq!(loaded.lines().count(), data.lines().count());
}
