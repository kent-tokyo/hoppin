//! The `db-query` step: a query or statements run once per row (SQLite).

use std::path::PathBuf;
use std::process::Command;

fn hoppin(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn db_query_per_row() {
    let dir: PathBuf = std::env::temp_dir().join(format!("hoppin-db-query-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.join("t.db").display());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let sql = |statement: &str| -> Vec<Vec<Option<String>>> {
        rt.block_on(async {
            let mut db = hoppin_db::Db::connect(&url).await.unwrap();
            db.query_text(statement).await.unwrap()
        })
    };
    sql("CREATE TABLE price (code TEXT, yen INTEGER)");
    sql("INSERT INTO price VALUES ('A', 110), ('A', 100), ('B', 200), ('C''D', 300)");
    sql("CREATE TABLE seen (code TEXT)");
    let run = |name: &str, steps: &str| -> String {
        let def = dir.join(format!("{name}.hoppin.toml"));
        let out = dir.join(format!("{name}.csv"));
        std::fs::write(
            &def,
            format!(
                r#"[[steps]]
name = "codes"
type = "data-grid"
columns = ["code"]
rows = [["A"], ["B"], ["X"], ["C'D"]]
{steps}
[[steps]]
name = "out"
type = "csv-output"
file = '{}'
"#,
                out.display()
            ),
        )
        .unwrap();
        let (ok, o, err) = hoppin(&["run", def.to_str().unwrap()]);
        assert!(ok, "{o}{err}");
        std::fs::read_to_string(out).unwrap()
    };
    let q = |extra: &str, query: &str| {
        format!(
            "[[steps]]\nname = \"q\"\ntype = \"db-query\"\nurl = '{url}'\nquery = \"{query}\"\n{extra}\n"
        )
    };
    // Outer join: a code with no price keeps its row; a quote in a value
    // stays a value.
    let text = run(
        "outer",
        &q(
            "params = [\"code\"]\nouter = true",
            "SELECT yen FROM price WHERE code = ? ORDER BY yen",
        ),
    );
    assert_eq!(text, "code,yen\nA,100\nA,110\nB,200\nX,\nC'D,300\n");
    // Inner join, only the query's columns.
    let text = run(
        "only",
        &q(
            "params = [\"*\"]\nkeep-input = false",
            "SELECT code AS c, yen FROM price WHERE code = ? ORDER BY yen",
        ),
    );
    assert_eq!(text, "c,yen\nA,100\nA,110\nB,200\nC'D,300\n");
    // Statements for their effect: each gets the values from the first on.
    let text = run(
        "exec",
        &q(
            "params = [\"code\"]\nexecute = true",
            "INSERT INTO seen VALUES (?); INSERT INTO seen VALUES (? || '!')",
        ),
    );
    assert_eq!(text, "code\nA\nB\nX\nC'D\n");
    let rows = sql("SELECT COUNT(*), SUM(code LIKE '%!') FROM seen");
    assert_eq!(rows[0], vec![Some("8".into()), Some("4".into())]);
    // Row counts per statement kind (Hop's Execute SQL script fields).
    let text = run(
        "counts",
        &q(
            "params = [\"code\"]\nexecute = true\nkeep-input = false\ninserted = \"ins\"\ndeleted = \"del\"\nupdated = \"upd\"",
            "-- the copies; then the plain ones\\nDELETE FROM seen WHERE code = ? || '!'; INSERT INTO seen SELECT code FROM price WHERE code = ?",
        ),
    );
    assert_eq!(text, "ins,upd,del\n2,0,1\n1,0,1\n0,0,1\n1,0,1\n");
    // The SQL from each row (Hop's Execute row SQL script).
    let text = run(
        "column",
        &format!(
            r#"[[steps]]
name = "sql"
type = "calc"
columns = {{ sql = "'DELETE FROM seen WHERE length(code) = ' || length(code)" }}
[[steps]]
name = "q"
type = "db-query"
url = '{url}'
query-column = "sql"
execute = true
keep-input = false
deleted = "n"
"#
        ),
    );
    assert_eq!(text, "n\n6\n0\n0\n2\n");
    let _ = std::fs::remove_dir_all(&dir);
}
