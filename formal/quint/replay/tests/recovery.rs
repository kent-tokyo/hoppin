//! Replays traces of `recovery.qnt` on real `hoppin` processes: every action
//! of the model lets one process go on to its next point, or kills it, and
//! after every action the files, the database and the processes must be in
//! the state the model says.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::ensure;
use hoppin_quint_replay::{At, Processes, Seen, number_of};
use quint_connect::{Driver, Result, State, Step, quint_run, switch};
use serde::Deserialize;

const ROWS: i64 = 3;
const TABLES: [&str; 2] = ["a", "b"];
const FIRST: &str = "run";
const PROCESSES: [&str; 3] = [FIRST, "r1", "r2"];

/// The variables of the model; `kills` only bounds the traces.
#[derive(Debug, PartialEq, Eq, Deserialize)]
struct Recovery {
    #[serde(rename = "recovery_ok::recovery::saved")]
    saved: bool,
    #[serde(rename = "recovery_ok::recovery::ready")]
    ready: bool,
    #[serde(rename = "recovery_ok::recovery::written")]
    written: BTreeMap<i64, i64>,
    #[serde(rename = "recovery_ok::recovery::markers")]
    markers: BTreeSet<i64>,
    #[serde(rename = "recovery_ok::recovery::at")]
    at: BTreeMap<String, At>,
    #[serde(rename = "recovery_ok::recovery::ended")]
    ended: BTreeMap<String, String>,
}

impl State<Replay> for Recovery {
    fn from_driver(driver: &Replay) -> Result<Self> {
        let captured = driver.processes.dir().join("captured");
        let db = rusqlite::Connection::open(driver.processes.db())?;
        let mut written = BTreeMap::new();
        for (output, table) in (0..).zip(TABLES) {
            let count: i64 =
                db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?;
            ensure!(count % ROWS == 0, "table {table} has {count} rows");
            written.insert(output, count / ROWS);
        }
        let mut markers = BTreeSet::new();
        // The table is made by the first process that looks for a marker.
        if db.table_exists(None, "hoppin_recovery_commits")? {
            let mut query = db.prepare("SELECT marker FROM hoppin_recovery_commits")?;
            for marker in query.query_map([], |r| r.get::<_, String>(0))? {
                markers.insert(number_of(&marker?)?);
            }
        }
        Ok(Recovery {
            saved: (0..TABLES.len()).all(|i| captured.join(format!("output-{i}.rows")).exists()),
            ready: captured.join("ready.json").exists(),
            written,
            markers,
            at: driver.processes.at.clone(),
            ended: driver.processes.ended.clone(),
        })
    }
}

struct Replay {
    processes: Processes,
    seen: Seen,
}

impl Replay {
    fn init(&mut self) -> Result {
        self.seen.trace();
        self.processes = Processes::new(&PROCESSES);
        let dir = self.processes.dir();
        let db = rusqlite::Connection::open(self.processes.db())?;
        let mut rows = String::from("id\n");
        (0..ROWS).for_each(|i| rows += &format!("{i}\n"));
        std::fs::write(dir.join("in.csv"), rows)?;
        let mut definition = String::from(
            "name = \"recovery\"\n[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n",
        );
        for table in TABLES {
            db.execute_batch(&format!("CREATE TABLE {table} (id TEXT)"))?;
            definition += &format!(
                "[[steps]]\nname = \"{table}\"\ntype = \"db-output\"\nurl = '{}'\ntable = \"{table}\"\n\
                 [[hops]]\nfrom = \"in\"\nto = \"{table}\"\n",
                self.processes.url()
            );
        }
        std::fs::write(dir.join("recovery.toml"), definition)?;
        Ok(())
    }

    fn save_rows(&mut self) -> Result {
        let args = ["--recoverable", "captured", "recovery.toml"].map(String::from);
        self.processes.start(FIRST, &args, "refused")
    }

    fn resume(&mut self, process: &str) -> Result {
        let mut args = ["--resume", "captured"].map(String::from).to_vec();
        for table in TABLES {
            args.push("--connection".into());
            args.push(format!("{table}={}", self.processes.url()));
        }
        self.processes.start(process, &args, "refused")
    }
}

impl Driver for Replay {
    type State = Recovery;

    fn step(&mut self, step: &Step) -> Result {
        switch!(step {
            init => self.init()?,
            save_rows => {
                self.seen.saw("save_rows");
                self.save_rows()?
            },
            save_ready => {
                self.seen.saw("save_ready");
                self.processes.go_on(FIRST)?
            },
            resume(p: String) => {
                self.seen.saw("resume");
                self.resume(&p)?
            },
            look(p: String) => {
                self.seen.saw("look");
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
        let expected = [
            "save_rows",
            "save_ready",
            "resume",
            "look",
            "write",
            "write refused by the marker",
            "kill",
            "kill_in_transaction",
        ];
        self.seen.check(60, &expected);
    }
}

#[quint_run(
    spec = "../recovery.qnt",
    main = "recovery_ok",
    max_samples = 60,
    max_steps = 30
)]
fn recovery() -> impl Driver {
    Replay {
        processes: Processes::new(&PROCESSES),
        seen: Seen::default(),
    }
}
