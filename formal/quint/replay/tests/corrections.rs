//! Replays traces of `corrections.qnt`: two `hoppin rejects replay` processes
//! that correct the same rejected row, each with a value of its own.

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

use anyhow::ensure;
use hoppin_quint_replay::{At, Processes, Seen};
use quint_connect::{Driver, Result, State, Step, quint_run, switch};
use serde::Deserialize;

const PROCESSES: [&str; 2] = ["r1", "r2"];

/// The variables of the model that the program shows.
#[derive(Debug, PartialEq, Eq, Deserialize)]
struct Corrections {
    #[serde(rename = "corrections_ok::corrections::rows")]
    rows: BTreeSet<i64>,
    #[serde(rename = "corrections_ok::corrections::marker")]
    marker: i64,
    #[serde(rename = "corrections_ok::corrections::at")]
    at: BTreeMap<String, At>,
    #[serde(rename = "corrections_ok::corrections::ended")]
    ended: BTreeMap<String, String>,
}

impl State<Replay> for Corrections {
    fn from_driver(driver: &Replay) -> Result<Self> {
        let db = rusqlite::Connection::open(driver.processes.db())?;
        // Row 0 is from the run itself.
        let mut query = db.prepare("SELECT id FROM result WHERE id <> 0")?;
        let rows = query
            .query_map([], |r| r.get(0))?
            .collect::<std::result::Result<BTreeSet<i64>, _>>()?;
        let markers: i64 = db.query_row(
            "SELECT COUNT(*) FROM hoppin_recovery_commits WHERE marker LIKE '%:reject:1'",
            [],
            |r| r.get(0),
        )?;
        ensure!(markers <= 1, "{markers} markers");
        // With one marker there is one row, and the marker is for it. -1: a
        // marker without a row, which the model never has.
        let marker = match (markers, rows.first()) {
            (1, Some(&row)) => row,
            (1, None) => -1,
            _ => 0,
        };
        Ok(Corrections {
            rows,
            marker,
            at: driver.processes.at.clone(),
            ended: driver.processes.ended.clone(),
        })
    }
}

struct Replay {
    processes: Processes,
    seen: Seen,
    holder: Option<String>,
    blocked: Option<String>,
}

impl Replay {
    fn new() -> Self {
        Replay {
            processes: Processes::new(&PROCESSES),
            seen: Seen::default(),
            holder: None,
            blocked: None,
        }
    }

    /// A run that wrote row 0 and rejected the row "bad".
    fn init(&mut self) -> Result {
        self.seen.trace();
        self.processes = Processes::new(&PROCESSES);
        self.holder = None;
        self.blocked = None;
        let dir = self.processes.dir();
        rusqlite::Connection::open(self.processes.db())?
            .execute_batch("CREATE TABLE result (id INTEGER PRIMARY KEY)")?;
        std::fs::write(dir.join("in.csv"), "id\n0\nbad\n")?;
        std::fs::write(
            dir.join("corrections.toml"),
            format!(
                "name = \"corrections\"\n\
                 [[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
                 [[steps]]\nname = \"cast\"\ntype = \"cast\"\ncolumns = {{ id = \"integer\" }}\n\
                 [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = '{}'\ntable = \"result\"\n",
                self.processes.url()
            ),
        )?;
        let status = Command::new(std::env::var_os("HOPPIN_BIN").expect("HOPPIN_BIN"))
            .args(["run", "--recoverable", "captured", "corrections.toml"])
            .current_dir(dir)
            .output()?;
        // 2: done, with rejected rows.
        ensure!(status.status.code() == Some(2), "the run: {status:?}");
        Ok(())
    }

    fn correct(&mut self, process: &str, value: i64) -> Result {
        let set = format!("id={value}");
        let args = [
            "rejects",
            "replay",
            "--run",
            "captured",
            "--id",
            "1",
            "--pipeline",
            "corrections.toml",
            "--set",
            &set,
            "--execute",
        ]
        .map(String::from);
        self.processes.start_command(process, &args, "failed")?;
        if self.processes.at[process].doing == "idle" {
            self.seen.saw("answered by the marker");
        }
        Ok(())
    }

    fn write(&mut self, process: &str) -> Result {
        if self.holder.is_some() {
            self.seen.saw("blocked");
            self.blocked = Some(process.into());
            return self.processes.block(process);
        }
        self.processes.go_on(process)?;
        if self.processes.at[process].doing == "transaction" {
            self.holder = Some(process.into());
        }
        Ok(())
    }

    /// The holder of the transaction is gone: the one that waits goes on.
    fn release(&mut self) -> Result {
        self.holder = None;
        if let Some(waiting) = self.blocked.take() {
            self.processes.unblock(&waiting)?;
            match self.processes.at[&waiting].doing.as_str() {
                "transaction" => self.holder = Some(waiting),
                _ => self.seen.saw("refused after waiting"),
            }
        }
        Ok(())
    }

    fn kill(&mut self, process: &str) -> Result {
        self.processes.kill(process)?;
        if self.blocked.as_deref() == Some(process) {
            self.blocked = None;
        }
        if self.holder.as_deref() == Some(process) {
            if self.blocked.is_some() {
                self.seen.saw("holder killed while another waits");
            }
            self.release()?;
        }
        Ok(())
    }
}

impl Driver for Replay {
    type State = Corrections;

    fn step(&mut self, step: &Step) -> Result {
        switch!(step {
            init => self.init()?,
            correct(p: String, v: i64) => {
                self.seen.saw("correct");
                self.correct(&p, v)?
            },
            write(p: String) => {
                self.seen.saw("write");
                self.write(&p)?
            },
            commit(p: String) => {
                self.seen.saw("commit");
                self.processes.go_on(&p)?;
                self.release()?
            },
            kill(p: String) => {
                self.seen.saw("kill");
                self.kill(&p)?
            },
        })
    }
}

impl Drop for Replay {
    fn drop(&mut self) {
        let expected = [
            "correct",
            "write",
            "commit",
            "kill",
            "answered by the marker",
            "blocked",
            "refused after waiting",
            "holder killed while another waits",
        ];
        self.seen.check(60, &expected);
    }
}

#[quint_run(
    spec = "../corrections.qnt",
    main = "corrections_ok",
    max_samples = 60,
    max_steps = 30
)]
fn corrections() -> impl Driver {
    Replay::new()
}
