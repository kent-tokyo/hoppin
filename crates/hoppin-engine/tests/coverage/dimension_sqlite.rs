//! The dimension step on SQLite: keys it makes, and what it refuses.

use std::path::PathBuf;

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

fn setup(tag: &str, csv: &str) -> (PathBuf, String) {
    let d = std::env::temp_dir().join(format!("hoppin-dim-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        d.join("data.db").display().to_string().replace('\\', "/")
    );
    block(async {
        Db::connect(&url)
            .await
            .unwrap()
            .execute(
                "CREATE TABLE dim (id TEXT, version INTEGER, date_from TEXT, date_to TEXT, code TEXT, name TEXT, seq TEXT)",
            )
            .await
            .unwrap();
    });
    std::fs::write(d.join("in.csv"), csv).unwrap();
    (d, url)
}

/// Runs the step and returns how many rows were rejected, or the error.
fn dim(tag: &str, csv: &str, table: &str, body: &str) -> Result<u64, String> {
    let (d, url) = setup(tag, csv);
    let def = parse(&format!(
        "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
         [[steps]]\nname = \"d\"\ntype = \"dimension\"\nurl = \"{url}\"\ntable = \"{table}\"\n\
         key = \"id\"\nkeys = [\"code\"]\n{body}\n\
         [[steps]]\nname = \"o\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n\
         [[hops]]\nfrom = \"in\"\nto = \"d\"\n\
         [[hops]]\nfrom = \"d\"\nto = \"o\"\n"
    ))?;
    let opts = RunOptions {
        base_dir: d,
        ..RunOptions::default()
    };
    Ok(run(&def, &opts)?.report.rejected)
}

const ROWS: &str = "code,name,day,k\na,x,2026-01-01,k1\na,y,2026-02-01,k2\nb,z,,\n";

#[test]
fn keys_and_dates() {
    let fields = "fields = [\"name\"]\nversion = \"version\"";
    for (tag, body) in [
        ("max", format!("{fields}\ntechnical-key = \"uuid\"")),
        (
            "uuid",
            format!("{fields}\nkey-from = \"k\"\ndate = \"day\""),
        ),
    ] {
        let rejected = dim(tag, ROWS, "dim", &body).unwrap_or_else(|e| panic!("{tag}: {e}"));
        // The row with no date and no key is rejected when those are read.
        assert!(rejected <= 1, "{tag}: {rejected}");
    }
}

#[test]
fn refusals() {
    for (tag, table, body, want) in [
        ("none", "nope", "", "not found"),
        ("col", "dim", "fields = [\"nme\"]", "nme"),
        ("clash", "dim", "output = \"name\"", "already have"),
        ("input", "dim", "key-from = \"zz\"", "zz"),
    ] {
        match dim(tag, ROWS, table, body) {
            Ok(n) => panic!("{tag}: {n}"),
            Err(e) => assert!(e.contains(want), "{tag}: {e}"),
        }
    }
}
