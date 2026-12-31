//! `hoppin` processes that stop at the `hold` points of
//! `crates/hoppin-engine/src/recovery.rs` (feature `fault-injection`), for
//! replaying the traces of a Quint model.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Deserialize;

/// What a process is about to do, as in the models.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct At {
    pub doing: String,
    /// The output or the ledger record it is about.
    #[serde(alias = "output")]
    pub number: i64,
}

impl At {
    fn idle() -> Self {
        At {
            doing: "idle".into(),
            number: 0,
        }
    }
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
                    number: output.parse()?,
                }));
            }
            if let Some(status) = ended {
                return Ok(Reached::End(status.success()));
            }
            ensure!(Instant::now() < deadline, "hoppin reached no point in 30 s");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Lets the process leave its point, without waiting for the next one.
    fn release(&mut self) -> Result<()> {
        std::fs::write(self.steps.join(format!("{}.go", self.next)), "")?;
        self.next += 1;
        Ok(())
    }

    fn go_on(&mut self) -> Result<Reached> {
        self.release()?;
        self.wait()
    }

    fn kill(&mut self) -> Result<()> {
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

/// The processes of one trace.
pub struct Processes {
    hoppin: PathBuf,
    dir: tempfile::TempDir,
    started: usize,
    running: BTreeMap<String, Process>,
    pub at: BTreeMap<String, At>,
    /// How each last ended: "none", "ok", "killed", or the failure's name.
    pub ended: BTreeMap<String, String>,
}

impl Processes {
    pub fn new(names: &[&str]) -> Self {
        Processes {
            hoppin: std::env::var_os("HOPPIN_BIN")
                .expect("HOPPIN_BIN: a hoppin built with --features fault-injection")
                .into(),
            dir: tempfile::tempdir().unwrap(),
            started: 0,
            running: BTreeMap::new(),
            at: names.iter().map(|p| (p.to_string(), At::idle())).collect(),
            ended: names
                .iter()
                .map(|p| (p.to_string(), "none".into()))
                .collect(),
        }
    }

    /// The directory the processes run in.
    pub fn dir(&self) -> &std::path::Path {
        self.dir.path()
    }

    pub fn db(&self) -> PathBuf {
        self.dir().join("hoppin.db")
    }

    pub fn url(&self) -> String {
        format!("sqlite://{}?mode=rwc", self.db().display())
    }

    /// Starts `hoppin run` and waits for its first point.
    pub fn start(&mut self, process: &str, args: &[String], failure: &str) -> Result<()> {
        let mut command = vec!["run".to_string()];
        command.extend_from_slice(args);
        self.start_command(process, &command, failure)
    }

    /// Starts `hoppin` and waits for its first point, or its end.
    pub fn start_command(&mut self, process: &str, args: &[String], failure: &str) -> Result<()> {
        let steps = self.dir().join(format!("steps-{}", self.started));
        self.started += 1;
        std::fs::create_dir(&steps)?;
        let mut running = Process {
            child: Command::new(&self.hoppin)
                .args(args)
                .current_dir(self.dir())
                .env("HOPPIN_TEST_STEPS", &steps)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?,
            steps,
            next: 0,
        };
        let reached = running.wait()?;
        self.running.insert(process.into(), running);
        self.reached(process, reached, failure)
    }

    fn reached(&mut self, process: &str, reached: Reached, failure: &str) -> Result<()> {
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

    /// Lets a process go on to its next point.
    pub fn go_on(&mut self, process: &str) -> Result<()> {
        let reached = self.process(process)?.go_on()?;
        self.reached(process, reached, "failed")
    }

    /// Lets a process go on into a wait for another one's transaction. It is
    /// given time to get there, and must not end.
    pub fn block(&mut self, process: &str) -> Result<()> {
        let running = self.process(process)?;
        running.release()?;
        std::thread::sleep(Duration::from_millis(100));
        ensure!(
            running.child.try_wait()?.is_none(),
            "{process} did not wait for the other transaction"
        );
        self.at.get_mut(process).context("unknown process")?.doing = "blocked".into();
        Ok(())
    }

    /// Waits for where a blocked process gets to.
    pub fn unblock(&mut self, process: &str) -> Result<()> {
        let reached = self.process(process)?.wait()?;
        self.reached(process, reached, "failed")
    }

    /// Lets a process write and commit. False when its transaction was
    /// refused before it was complete.
    pub fn write(&mut self, process: &str) -> Result<bool> {
        let mut reached = self.process(process)?.go_on()?;
        let complete = matches!(&reached, Reached::Point(at) if at.doing == "transaction");
        if complete {
            reached = self.process(process)?.go_on()?;
        }
        self.reached(process, reached, "failed")?;
        Ok(complete)
    }

    pub fn kill(&mut self, process: &str) -> Result<()> {
        self.process(process)?.kill()?;
        self.running.remove(process);
        self.at.insert(process.into(), At::idle());
        self.ended.insert(process.into(), "killed".into());
        Ok(())
    }

    /// Kills a process when everything but the COMMIT is done.
    pub fn kill_in_transaction(&mut self, process: &str) -> Result<()> {
        match self.process(process)?.go_on()? {
            Reached::Point(at) if at.doing == "transaction" => self.kill(process),
            _ => bail!("{process} did not stop before COMMIT"),
        }
    }
}

/// `<run or job>:<number>`
pub fn number_of(marker: &str) -> Result<i64> {
    let (_, number) = marker.rsplit_once(':').context("not a marker")?;
    Ok(number.parse()?)
}

/// Counts what the traces had: a trace that never reaches a situation says
/// nothing about it.
#[derive(Default)]
pub struct Seen {
    traces: usize,
    counts: BTreeMap<&'static str, usize>,
}

impl Seen {
    pub fn trace(&mut self) {
        self.traces += 1;
    }

    pub fn saw(&mut self, what: &'static str) {
        *self.counts.entry(what).or_default() += 1;
    }

    /// For the end of a test. Fewer traces mean that the replay has failed.
    pub fn check(&self, traces: usize, expected: &[&str]) {
        println!("replayed {} traces: {:?}", self.traces, self.counts);
        if self.traces < traces || std::thread::panicking() {
            return;
        }
        for what in expected {
            assert!(self.counts.contains_key(what), "no trace had: {what}");
        }
    }
}
