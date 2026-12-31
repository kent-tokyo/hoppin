//! Replays traces of `atomic.qnt` on real `hoppin run --atomic-incremental`
//! processes. After every action the output rows, the ledger records and the
//! processes must be in the state the model says.

use std::collections::BTreeMap;

use anyhow::{Context, ensure};
use hoppin_quint_replay::{At, Processes, Seen, number_of};
use quint_connect::{Driver, Result, State, Step, quint_run, switch};
use serde::Deserialize;

const PROCESSES: [&str; 2] = ["p1", "p2"];
const ROWS: i64 = 4;

/// A ledger record without the model's `seen`.
#[derive(Debug, PartialEq, Eq, Deserialize)]
struct Record {
    mark: i64,
    open: bool,
    started: bool,
    prev: i64,
    upper: i64,
}

/// The variables of the model that exist outside a process.
#[derive(Debug, PartialEq, Eq, Deserialize)]
struct Atomic {
    #[serde(
        rename = "atomic_ok::atomic::written",
        alias = "lookback_ok::atomic::written"
    )]
    written: BTreeMap<i64, i64>,
    #[serde(
        rename = "atomic_ok::atomic::ledger",
        alias = "lookback_ok::atomic::ledger",
        deserialize_with = "stored"
    )]
    ledger: Vec<Record>,
    #[serde(rename = "atomic_ok::atomic::at", alias = "lookback_ok::atomic::at")]
    at: BTreeMap<String, At>,
    #[serde(
        rename = "atomic_ok::atomic::ended",
        alias = "lookback_ok::atomic::ended"
    )]
    ended: BTreeMap<String, String>,
}

/// Hoppin forgets the window when it closes it; the model keeps it for its
/// property.
fn stored<'de, D: serde::Deserializer<'de>>(
    records: D,
) -> std::result::Result<Vec<Record>, D::Error> {
    let mut records = Vec::<Record>::deserialize(records)?;
    for record in records.iter_mut().filter(|r| !r.open) {
        (record.prev, record.upper) = (0, 0);
    }
    Ok(records)
}

/// Rows 1 and 2 share a value of the incremental column, and 3 and 4: only
/// the key tells them apart. With a lookback a row is an hour.
fn stamp(row: i64, lookback: bool) -> String {
    if lookback {
        format!("2026-01-01 {row:02}:00:00")
    } else {
        format!("2026-01-01 {:02}:00:00", (row + 1) / 2)
    }
}

/// The row a saved position is at.
fn row_of(mark: &serde_json::Value, lookback: bool) -> Result<i64> {
    if mark.is_null() {
        return Ok(0);
    }
    let row = mark["key"][0]["value"]
        .as_str()
        .context("no key in the position")?
        .parse()?;
    let expected = stamp(row, lookback);
    ensure!(
        mark["value"] == expected.as_str(),
        "row {row} is saved with {}",
        mark["value"]
    );
    Ok(row)
}

impl State<Replay> for Atomic {
    fn from_driver(driver: &Replay) -> Result<Self> {
        let db = rusqlite::Connection::open(driver.processes.db())?;
        let mut written: BTreeMap<i64, i64> = (1..=ROWS).map(|row| (row, 0)).collect();
        let mut query = db.prepare("SELECT id, stamp FROM target")?;
        let rows = query.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        for found in rows {
            let (row, value) = found?;
            ensure!(value == stamp(row, driver.lookback), "row {row}: {value}");
            *written.get_mut(&row).context("a row nobody wrote")? += 1;
        }
        let mut ledger = Vec::new();
        // The table is made by the first process that reads it.
        if db.table_exists(None, "hoppin_recovery_commits")? {
            let mut query =
                db.prepare("SELECT marker, identity FROM hoppin_recovery_commits ORDER BY marker")?;
            let records =
                query.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for record in records {
                let (marker, identity) = record?;
                ensure!(
                    number_of(&marker)? == ledger.len() as i64 + 1,
                    "record {marker} is out of order"
                );
                let batch: serde_json::Value = serde_json::from_str(&identity)?;
                let window = &batch["window"];
                ledger.push(Record {
                    mark: row_of(&batch["mark"], driver.lookback)?,
                    open: !window.is_null(),
                    started: !window.is_null() && window["start_only"] != true,
                    prev: row_of(&window["previous"], driver.lookback)?,
                    upper: row_of(&window["upper"], driver.lookback)?,
                });
            }
        }
        Ok(Atomic {
            written,
            ledger,
            at: driver.processes.at.clone(),
            ended: driver.processes.ended.clone(),
        })
    }
}

struct Replay {
    lookback: bool,
    processes: Processes,
    seen: Seen,
}

impl Replay {
    fn new(lookback: bool) -> Self {
        Replay {
            lookback,
            processes: Processes::new(&PROCESSES),
            seen: Seen::default(),
        }
    }

    fn init(&mut self) -> Result {
        self.seen.trace();
        self.processes = Processes::new(&PROCESSES);
        let (key, input, output) = if self.lookback {
            (
                "PRIMARY KEY",
                "lookback = \"2h\"\n",
                "mode = \"upsert\"\nkeys = [\"id\"]\n",
            )
        } else {
            ("", "", "")
        };
        rusqlite::Connection::open(self.processes.db())?.execute_batch(&format!(
            "CREATE TABLE source (id INTEGER PRIMARY KEY, stamp TEXT NOT NULL);
             CREATE TABLE target (id INTEGER {key}, stamp TEXT NOT NULL);"
        ))?;
        let url = self.processes.url();
        std::fs::write(
            self.processes.dir().join("atomic.toml"),
            format!(
                "name = \"atomic\"\n\
                 [[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = '{url}'\ntable = \"source\"\n\
                 incremental = \"stamp\"\n{input}\
                 [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = '{url}'\ntable = \"target\"\n{output}"
            ),
        )?;
        Ok(())
    }

    fn arrive(&mut self, row: i64) -> Result {
        let db = rusqlite::Connection::open(self.processes.db())?;
        let newest: Option<i64> = db.query_row("SELECT MAX(id) FROM source", [], |r| r.get(0))?;
        if newest.is_some_and(|newest| newest > row) {
            self.seen.saw("late row");
        }
        db.execute(
            "INSERT INTO source VALUES (?1, ?2)",
            (row, stamp(row, self.lookback)),
        )?;
        Ok(())
    }

    fn start(&mut self, process: &str) -> Result {
        let args = [
            "--atomic-incremental",
            "job",
            "--batch-size",
            "2",
            "atomic.toml",
        ];
        self.processes
            .start(process, &args.map(String::from), "failed")
    }
}

impl Driver for Replay {
    type State = Atomic;

    fn step(&mut self, step: &Step) -> Result {
        switch!(step {
            init => self.init()?,
            arrive(row: i64) => self.arrive(row)?,
            start(p: String) => {
                self.seen.saw("start");
                self.start(&p)?
            },
            fix_window(p: String) => {
                self.seen.saw("fix_window");
                self.processes.go_on(&p)?
            },
            read_page(p: String) => {
                self.seen.saw("read_page");
                self.processes.go_on(&p)?
            },
            write(p: String) => {
                self.seen.saw("write");
                if !self.processes.write(&p)? {
                    self.seen.saw("write refused by the marker");
                }
            },
            kill(p: String) => {
                self.seen.saw("kill");
                self.processes.kill(&p)?
            },
            kill_in_transaction(p: String) => {
                self.seen.saw("kill_in_transaction");
                self.processes.kill_in_transaction(&p)?
            },
        })
    }
}

impl Drop for Replay {
    fn drop(&mut self) {
        let mut expected = vec![
            "start",
            "read_page",
            "write",
            "write refused by the marker",
            "kill",
            "kill_in_transaction",
        ];
        if self.lookback {
            expected.extend(["fix_window", "late row"]);
        }
        self.seen.check(60, &expected);
    }
}

#[quint_run(
    spec = "../atomic.qnt",
    main = "atomic_ok",
    max_samples = 60,
    max_steps = 30
)]
fn atomic() -> impl Driver {
    Replay::new(false)
}

#[quint_run(
    spec = "../atomic.qnt",
    main = "lookback_ok",
    max_samples = 60,
    max_steps = 30
)]
fn lookback() -> impl Driver {
    Replay::new(true)
}
