//! What an atomic incremental run refuses before it reads anything.

use hoppin_engine::runner::RunOptions;
use hoppin_engine::{definition, incremental};

fn input(extra: &str) -> String {
    format!(
        "[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = \"sqlite:a.db\"\ntable = \"t\"\n{extra}\n"
    )
}

fn output(url: &str, table: &str, extra: &str) -> String {
    format!(
        "[[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = \"{url}\"\ntable = \"{table}\"\n{extra}\n"
    )
}

#[test]
fn jobs_that_cannot_be_atomic_say_why() {
    let key = "incremental = \"id\"\nincremental-key = [\"id\"]";
    let upsert = "mode = \"upsert\"\nkeys = [\"id\"]";
    let plain = output("sqlite:b.db", "copy", upsert);
    let run = |toml: &str, batch: usize| {
        let def = definition::parse(toml).unwrap_or_else(|e| panic!("{e}\n{toml}"));
        match incremental::run(&def, &RunOptions::default(), "job", batch) {
            Ok(_) => panic!("ran:\n{toml}"),
            Err(e) => e,
        }
    };
    let good = input(key) + &plain;
    assert!(run(&good, 0).contains("batch size"));
    for (toml, why) in [
        (
            input(key) + "[[steps]]\nname = \"end\"\ntype = \"pass\"\n",
            "without truncate",
        ),
        (input("") + &plain, "with incremental set"),
        (
            input(&format!("{key}\nlookback = \"5\"")) + &plain,
            "lookback",
        ),
        (
            input(key) + &output("sqlite:b.db", "copy", "truncate = true"),
            "without truncate",
        ),
        (
            input(&format!("{key}\nlookback = \"2d\"")) + &output("sqlite:b.db", "copy", ""),
            "upsert",
        ),
        (
            input(key) + &output("sqlserver://u:p@h/d", "copy", upsert),
            "PostgreSQL, SQLite or MySQL",
        ),
        (
            input(key) + &output("sqlite:a.db", "T", upsert),
            "distinct source and output",
        ),
        (
            input(key) + &output("sqlite:b.db", "main.hoppin_recovery_commits", upsert),
            "recovery ledger",
        ),
    ] {
        let e = run(&toml, 10);
        assert!(e.contains(why), "{toml}\n{e}");
    }
}
