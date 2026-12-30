//! Replays traces of `recovery.qnt` on real `hoppin` processes: every action
//! of the model lets one process go on to its next point, or kills it, and
//! after every action the files, the database and the processes must be in
//! the state the model says.
//!
//! The processes stop at the `hold` points of
//! `crates/hoppin-engine/src/recovery.rs` (feature `fault-injection`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail, ensure};
use quint_connect::{Driver, Result, State, Step, quint_run, switch};
use serde::Deserialize;

const TRACES: usize = 60;
const ROWS: i64 = 3;
const TABLES: [&str; 2] = ["a", "b"];
const FIRST: &str = "run";
const PROCESSES: [&str; 3] = [FIRST, "r1", "r2"];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct At {
    doing: String,
    output: i64,
}

impl At {
    fn idle() -> Self {
        At {
            doing: "idle".into(),
            output: 0,
        }
    }
}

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
        let captured = driver.captured();
        let db = rusqlite::Connection::open(driver.db())?;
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
                markers.insert(output_of(&marker?)?);
            }
        }
        Ok(Recovery {
            saved: (0..TABLES.len()).all(|i| captured.join(format!("output-{i}.rows")).exists()),
            ready: captured.join("ready.json").exists(),
            written,
            markers,
            at: driver.at.clone(),
            ended: driver.ended.clone(),
        })
    }
}

/// `<run id>:<output>`
fn output_of(marker: &str) -> Result<i64> {
    let (_, output) = marker.rsplit_once(':').context("not a marker")?;
    Ok(output.parse()?)
}

/// A running `hoppin` and the directory it reports its points in.
struct Process {
    child: Child,
    steps: PathBuf,
    next: u64,
}

enum Reached {
    Point(At),
    End(bool),
}

impl Process {
    /// Waits for the next point, or the end.
    fn wait(&mut self) -> Result<Reached> {
        let point = self.steps.join(self.next.to_string());
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            // Before looking for the file: it may be written just before the end.
            let ended = self.child.try_wait()?;
            if let Ok(text) = std::fs::read_to_string(&point) {
                let (doing, output) = text.split_once(' ').context("not a point")?;
                return Ok(Reached::Point(At {
                    doing: doing.into(),
                    output: output.parse()?,
                }));
            }
            if let Some(status) = ended {
                return Ok(Reached::End(status.success()));
            }
            ensure!(Instant::now() < deadline, "hoppin reached no point in 30 s");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn go_on(&mut self) -> Result<Reached> {
        std::fs::write(self.steps.join(format!("{}.go", self.next)), "")?;
        self.next += 1;
        self.wait()
    }

    fn kill(&mut self) -> Result {
        self.child.kill()?;
        self.child.wait()?;
        Ok(())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

struct Replay {
    hoppin: PathBuf,
    dir: tempfile::TempDir,
    started: usize,
    running: BTreeMap<String, Process>,
    at: BTreeMap<String, At>,
    ended: BTreeMap<String, String>,
    traces: usize,
    seen: BTreeMap<&'static str, usize>,
}

impl Replay {
    fn new() -> Self {
        Replay {
            hoppin: std::env::var_os("HOPPIN_BIN")
                .expect("HOPPIN_BIN: a hoppin built with --features fault-injection")
                .into(),
            dir: tempfile::tempdir().unwrap(),
            started: 0,
            running: BTreeMap::new(),
            at: BTreeMap::new(),
            ended: BTreeMap::new(),
            traces: 0,
            seen: BTreeMap::new(),
        }
    }

    fn db(&self) -> PathBuf {
        self.dir.path().join("out.db")
    }

    fn url(&self) -> String {
        format!("sqlite://{}?mode=rwc", self.db().display())
    }

    fn captured(&self) -> PathBuf {
        self.dir.path().join("captured")
    }

    fn saw(&mut self, what: &'static str) {
        *self.seen.entry(what).or_default() += 1;
    }

    fn init(&mut self) -> Result {
        self.running.clear();
        self.dir = tempfile::tempdir()?;
        self.traces += 1;
        self.at = PROCESSES.map(|p| (p.to_string(), At::idle())).into();
        self.ended = PROCESSES.map(|p| (p.to_string(), "none".into())).into();
        let db = rusqlite::Connection::open(self.db())?;
        let mut rows = String::from("id\n");
        (0..ROWS).for_each(|i| rows += &format!("{i}\n"));
        std::fs::write(self.dir.path().join("in.csv"), rows)?;
        let mut definition = String::from(
            "name = \"recovery\"\n[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n",
        );
        for table in TABLES {
            db.execute_batch(&format!("CREATE TABLE {table} (id TEXT)"))?;
            definition += &format!(
                "[[steps]]\nname = \"{table}\"\ntype = \"db-output\"\nurl = '{}'\ntable = \"{table}\"\n\
                 [[hops]]\nfrom = \"in\"\nto = \"{table}\"\n",
                self.url()
            );
        }
        std::fs::write(self.dir.path().join("recovery.toml"), definition)?;
        Ok(())
    }

    fn start(&mut self, process: &str, args: &[&Path]) -> Result {
        let steps = self.dir.path().join(format!("steps-{}", self.started));
        self.started += 1;
        std::fs::create_dir(&steps)?;
        let mut command = Command::new(&self.hoppin);
        command
            .arg("run")
            .args(args)
            .current_dir(self.dir.path())
            .env("HOPPIN_TEST_RECOVERY_STEPS", &steps)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if process != FIRST {
            for table in TABLES {
                command.args(["--connection", &format!("{table}={}", self.url())]);
            }
        }
        let mut running = Process {
            child: command.spawn()?,
            steps,
            next: 0,
        };
        let reached = running.wait()?;
        self.running.insert(process.into(), running);
        self.reached(process, reached, "refused")
    }

    fn reached(&mut self, process: &str, reached: Reached, failure: &str) -> Result {
        let (at, ended) = match reached {
            Reached::Point(at) => (at, None),
            Reached::End(true) => (At::idle(), Some("ok")),
            Reached::End(false) => (At::idle(), Some(failure)),
        };
        self.at.insert(process.into(), at);
        if let Some(ended) = ended {
            self.running.remove(process);
            self.ended.insert(process.into(), ended.into());
        }
        Ok(())
    }

    fn process(&mut self, name: &str) -> Result<&mut Process> {
        self.running
            .get_mut(name)
            .ok_or_else(|| anyhow!("{name} is not running"))
    }

    fn go_on(&mut self, process: &str) -> Result {
        let reached = self.process(process)?.go_on()?;
        self.reached(process, reached, "failed")
    }

    fn write(&mut self, process: &str) -> Result {
        let mut reached = self.process(process)?.go_on()?;
        // Rows and marker are sent, COMMIT is not.
        if matches!(&reached, Reached::Point(at) if at.doing == "transaction") {
            reached = self.process(process)?.go_on()?;
        } else {
            self.saw("write refused by the marker");
        }
        self.reached(process, reached, "failed")
    }

    fn killed(&mut self, process: &str) -> Result {
        self.process(process)?.kill()?;
        self.running.remove(process);
        self.at.insert(process.into(), At::idle());
        self.ended.insert(process.into(), "killed".into());
        Ok(())
    }

    fn kill_in_transaction(&mut self, process: &str) -> Result {
        match self.process(process)?.go_on()? {
            Reached::Point(at) if at.doing == "transaction" => self.killed(process),
            _ => bail!("{process} did not stop before COMMIT"),
        }
    }
}

impl Driver for Replay {
    type State = Recovery;

    fn step(&mut self, step: &Step) -> Result {
        switch!(step {
            init => self.init()?,
            save_rows => {
                self.saw("save_rows");
                self.start(FIRST, &[
                    Path::new("--recoverable"),
                    Path::new("captured"),
                    Path::new("recovery.toml"),
                ])?
            },
            save_ready => {
                self.saw("save_ready");
                self.go_on(FIRST)?
            },
            resume(p: String) => {
                self.saw("resume");
                self.start(&p, &[Path::new("--resume"), Path::new("captured")])?
            },
            look(p: String) => {
                self.saw("look");
                self.go_on(&p)?
            },
            write(p: String) => {
                self.saw("write");
                self.write(&p)?
            },
            kill(p: String) => {
                self.saw("kill");
                self.killed(&p)?
            },
            kill_in_transaction(p: String) => {
                self.saw("kill_in_transaction");
                self.kill_in_transaction(&p)?
            },
        })
    }
}

/// Traces that never reach a situation say nothing about it.
impl Drop for Replay {
    fn drop(&mut self) {
        println!("replayed {} traces: {:?}", self.traces, self.seen);
        if self.traces < TRACES || std::thread::panicking() {
            return;
        }
        for what in [
            "save_rows",
            "save_ready",
            "resume",
            "look",
            "write",
            "write refused by the marker",
            "kill",
            "kill_in_transaction",
        ] {
            assert!(self.seen.contains_key(what), "no trace had: {what}");
        }
    }
}

#[quint_run(
    spec = "../recovery.qnt",
    main = "recovery_ok",
    max_samples = 60,
    max_steps = 30
)]
fn recovery() -> impl Driver {
    Replay::new()
}
