//! `db-query` on SQLite: rows per input row, statements with counts, and
//! the messages when the query and the rows do not fit.

use std::path::PathBuf;

use hoppin_db::Db;
use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, run};

fn setup(tag: &str) -> (PathBuf, String) {
    let d = std::env::temp_dir().join(format!("hoppin-dbq-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        d.join("data.db").display().to_string().replace('\\', "/")
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut db = Db::connect(&url).await.unwrap();
        for sql in [
            "CREATE TABLE p (id INTEGER, name TEXT)",
            "INSERT INTO p VALUES (1, 'a'), (1, 'b'), (2, 'c')",
        ] {
            db.execute(sql).await.unwrap();
        }
    });
    std::fs::write(
        d.join("in.csv"),
        "id,sql\n1,DELETE FROM p WHERE id = ?\n9,\n",
    )
    .unwrap();
    (d, url)
}

/// Runs `csv-input -> db-query -> csv-output` and returns the output text.
fn query(tag: &str, body: &str) -> Result<String, String> {
    let (d, url) = setup(tag);
    let src = format!(
        "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
         [[steps]]\nname = \"q\"\ntype = \"db-query\"\nurl = \"{url}\"\n{body}\n\
         [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n\
         [[hops]]\nfrom = \"in\"\nto = \"q\"\n\
         [[hops]]\nfrom = \"q\"\nto = \"out\"\n"
    );
    let def = parse(&src)?;
    let opts = RunOptions {
        base_dir: d.clone(),
        ..RunOptions::default()
    };
    let r = run(&def, &opts)?;
    if let Some(e) = r.report.rejects.first() {
        return Err(format!("{e:?}"));
    }
    Ok(std::fs::read_to_string(d.join("out.csv")).unwrap_or_default())
}

#[track_caller]
fn fails(tag: &str, body: &str, want: &str) {
    match query(tag, body) {
        Ok(o) => panic!("{body}: {o}"),
        Err(e) => assert!(e.contains(want), "{body}: {e}"),
    }
}

#[test]
fn rows_found_and_not_found() {
    let body = "query = \"SELECT name FROM p WHERE id = ? ORDER BY name\"\nparams = [\"id\"]";
    let out = query("found", body).unwrap();
    assert!(
        out.contains("a") && out.contains("b") && !out.contains('9'),
        "{out}"
    );
    let out = query("outer", &format!("{body}\nouter = true")).unwrap();
    assert!(out.contains('9'), "{out}");
    let out = query("drop", &format!("{body}\nkeep-input = false")).unwrap();
    assert!(out.starts_with("name"), "{out}");
}

#[test]
fn execute_and_counts() {
    let out = query(
        "exec",
        "execute = true\nquery = \"DELETE FROM p WHERE id = ?\"\nparams = [\"id\"]\ndeleted = \"n\"",
    )
    .unwrap();
    assert!(out.contains('2'), "{out}");
    let out = query(
        "script",
        "execute = true\nquery-column = \"sql\"\nparams = [\"id\"]\nkeep-input = false\ndeleted = \"n\"",
    )
    .unwrap();
    assert!(out.starts_with('n'), "{out}");
    query(
        "all",
        "execute = true\nquery = \"UPDATE p SET name = ? || ?\"\nparams = [\"*\"]",
    )
    .unwrap();
}

#[test]
fn refusals() {
    fails(
        "unknown-param",
        "query = \"SELECT ?\"\nparams = [\"zz\"]",
        "params",
    );
    fails(
        "few",
        "query = \"SELECT name FROM p WHERE id = ? AND id = ?\"\nparams = [\"id\"]",
        "more `?`",
    );
    fails(
        "many",
        "query = \"SELECT name FROM p WHERE id = 1\"\nparams = [\"id\"]",
        "fewer `?`",
    );
    fails(
        "columns",
        "query = \"SELECT zz FROM p\"",
        "cannot read the columns",
    );
    fails("clash", "query = \"SELECT id FROM p\"", "rows already have");
    fails(
        "count-clash",
        "execute = true\nquery = \"DELETE FROM p\"\ndeleted = \"id\"",
        "already have a column",
    );
    fails(
        "no-column",
        "execute = true\nquery-column = \"zz\"",
        "query-column",
    );
    fails(
        "bad-sql",
        "execute = true\nquery = \"DROP TABLE nope\"",
        "db-query",
    );
    fails(
        "single",
        "execute = true\nquery = \"SELECT 1\"\nsingle-statement = true",
        "single-statement",
    );
    fails(
        "copy",
        "execute = true\nquery = \"SELECT 1\"\ncopy-expected-rows = \"1\"",
        "copy-expected-rows",
    );
}
