//! The design check for the web UI: a definition open in the editor, and
//! what only the schedules together with past runs can show.

use std::collections::HashMap;
use std::path::Path;

use hoppin_engine::design::{Definition, Finding, Footprint, Level};
use hoppin_engine::runner::RunOptions;
use sqlx::Row;

use crate::history::Store;
use crate::pipeline::{Pipeline, compose};
use crate::run::RunAnswer;
use crate::schedule::{self, Schedule};

fn options(base_dir: &Path) -> RunOptions {
    RunOptions {
        base_dir: base_dir.to_path_buf(),
        use_env: true,
        ..RunOptions::default()
    }
}

fn definition(p: &Pipeline) -> Option<Definition> {
    let a = compose(p);
    a.problem
        .is_none()
        .then(|| Definition::parse(&a.toml).ok())
        .flatten()
}

/// Nothing for a definition that is not valid (yet).
pub fn check(p: &Pipeline, base_dir: &Path) -> Vec<Finding> {
    definition(p)
        .map(|d| {
            let mut found = d.check(&options(base_dir));
            found.retain(|f| !f.accepted);
            found
        })
        .unwrap_or_default()
}

/// How many past runs of schedules are looked at.
const RUNS: i64 = 500;

/// How long the finished runs of each schedule took, newest first.
pub(crate) async fn past_times(s: &Store) -> HashMap<String, Vec<u64>> {
    let rows = sqlx::query(
        "SELECT trigger, answer FROM runs WHERE trigger IS NOT NULL AND answer IS NOT NULL \
         ORDER BY id DESC LIMIT ?",
    )
    .bind(RUNS)
    .fetch_all(&s.pool)
    .await
    .unwrap_or_default();
    let mut all: HashMap<String, Vec<u64>> = HashMap::new();
    for r in rows {
        if let Ok(a) = serde_json::from_str::<RunAnswer>(&r.get::<String, _>("answer"))
            && a.problem.is_none()
        {
            all.entry(r.get("trigger")).or_default().push(a.millis);
        }
    }
    all
}

/// The middle of `times`; 0 when there are none.
pub(crate) fn median(times: &[u64]) -> u64 {
    let mut t = times.to_vec();
    t.sort_unstable();
    t.get(t.len() / 2).copied().unwrap_or(0)
}

/// The usual time a run of each schedule takes.
pub(crate) fn usual_times(past: &HashMap<String, Vec<u64>>) -> HashMap<String, u64> {
    past.iter()
        .map(|(name, t)| (name.clone(), median(t)))
        .collect()
}

/// How many starts of a schedule are looked at.
const STARTS: usize = 100;

/// Without past runs, a run is taken to last this long.
const USUAL_MS: u64 = 60_000;

fn minutes(ms: u64) -> String {
    ms.div_ceil(60_000).to_string()
}

/// What to look at in the schedules that are on, by schedule id: runs that
/// take longer than the time to the next start, and two schedules that
/// write the same place at the same time.
pub fn schedules(
    all: &[(Schedule, Pipeline)],
    took: &HashMap<String, u64>,
    base_dir: &Path,
    now: u64,
) -> HashMap<u64, Vec<Finding>> {
    let mut out: HashMap<u64, Vec<Finding>> = HashMap::new();
    let mut seen: Vec<(&Schedule, Vec<u64>, u64, Footprint)> = Vec::new();
    for (s, p) in all.iter().filter(|(s, _)| s.enabled) {
        let starts = schedule::preview(&s.when, now, STARTS).unwrap_or_default();
        let usual = took.get(&s.name).copied();
        let gap = starts.windows(2).map(|w| w[1] - w[0]).min();
        if let (Some(run), Some(gap)) = (usual, gap)
            && run >= gap
        {
            let (run, gap) = (minutes(run), minutes(gap));
            out.entry(s.id).or_default().push(Finding::new(
                Level::Warning,
                "turns-skipped",
                &s.name,
                &[("run", &run), ("gap", &gap)],
                format!(
                    "a run usually takes {run} min, but the next start can come after {gap} min: \
                     a start is skipped while the run before it is still going"
                ),
            ));
        }
        let Some(d) = definition(p) else { continue };
        let print = d.footprint(&options(base_dir));
        let run = usual.unwrap_or(USUAL_MS).max(1);
        for (other, starts2, run2, print2) in &seen {
            let together = starts
                .iter()
                .any(|&a| starts2.iter().any(|&b| a < b + run2 && b < a + run));
            if let (true, Some(target)) = (together, print2.clash(&print)) {
                for (me, you) in [(s, *other), (*other, s)] {
                    out.entry(me.id).or_default().push(Finding::new(
                        Level::Warning,
                        "schedules-overlap",
                        &me.name,
                        &[("other", &you.name), ("target", target)],
                        format!(
                            "it can run at the same time as the schedule `{}`, and both use \
                             `{target}`, which one of them replaces or deletes. Start them at \
                             different times, or run both from one workflow",
                            you.name
                        ),
                    ));
                }
            }
        }
        seen.push((s, starts, run, print));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::parse_text;
    use crate::schedule::{At, CatchUp, When};

    fn at(id: u64, time: &str, output: &str) -> (Schedule, Pipeline) {
        let p = parse_text(&format!(
            "name = \"p{id}\"\n[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"a.csv\"\n\
             [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = \"${{DWH_URL}}\"\n\
             table = \"SALES\"\n{output}\n"
        ))
        .pipeline
        .unwrap();
        let s = Schedule {
            id,
            name: format!("s{id}"),
            enabled: true,
            when: When::Day {
                at: At::Time { time: time.into() },
            },
            next_at: None,
            last_run: None,
            catch_up: CatchUp::Once,
            missed: None,
            skipped: None,
            stopped: false,
            limit: Default::default(),
            overdue: None,
            forecast: None,
            pipeline: p.name.clone(),
            kind: "pipeline".into(),
            needs_env: Vec::new(),
            findings: Vec::new(),
        };
        (s, p)
    }

    fn found(all: &[(Schedule, Pipeline)], took: &[(&str, u64)]) -> Vec<(u64, Vec<&'static str>)> {
        let took = took.iter().map(|(n, ms)| (n.to_string(), *ms)).collect();
        let mut out: Vec<_> = schedules(all, &took, Path::new("/x"), 1_800_000_000_000)
            .into_iter()
            .map(|(id, f)| (id, f.iter().map(|f| f.code).collect()))
            .collect();
        out.sort();
        out
    }

    #[test]
    fn two_schedules_on_one_table_at_the_same_time_are_found() {
        let replace = at(1, "07:00", "truncate = true");
        let both = |b| [replace.clone(), b];
        let add = at(2, "07:00", "");
        assert_eq!(
            found(&both(add.clone()), &[]),
            [
                (1, vec!["schedules-overlap"]),
                (2, vec!["schedules-overlap"])
            ]
        );
        assert_eq!(found(&[at(1, "07:00", ""), add.clone()], &[]), []);
        let later = at(2, "07:30", "");
        assert_eq!(found(&both(later.clone()), &[]), []);
        // The first usually takes 40 minutes.
        assert_eq!(found(&both(later), &[("s1", 40 * 60_000)]).len(), 2);
        let mut off = both(add);
        off[1].0.enabled = false;
        assert_eq!(found(&off, &[]), []);
    }

    #[test]
    fn runs_longer_than_the_time_between_starts_are_found() {
        let mut s = at(1, "07:00", "");
        s.0.when = When::Minutes { minutes: 5 };
        let all = [s];
        assert_eq!(found(&all, &[]), []);
        assert_eq!(found(&all, &[("s1", 4 * 60_000)]), []);
        assert_eq!(
            found(&all, &[("s1", 9 * 60_000)]),
            [(1, vec!["turns-skipped"])]
        );
    }

    #[tokio::test]
    async fn the_usual_time_of_a_schedule_comes_from_its_good_runs() {
        let dir = tempfile::tempdir().unwrap();
        let st = Store::open(&dir.path().join("h.sqlite"), 30).await.unwrap();
        let (_, p) = at(1, "07:00", "");
        let now = crate::history::now_millis();
        let origin = crate::history::Origin {
            trigger: Some("s1".into()),
            ..Default::default()
        };
        for (millis, failed) in [(10, false), (30, false), (20, false), (900, true)] {
            let id = st.begin(&p, now, &origin).await.unwrap();
            let answer = RunAnswer {
                millis,
                problem: failed.then(|| crate::pipeline::Problem {
                    message: "x".into(),
                    step: None,
                    key: None,
                    hop: None,
                }),
                ..RunAnswer::default()
            };
            st.finish(id, &answer).await.unwrap();
        }
        assert_eq!(
            usual_times(&past_times(&st).await),
            HashMap::from([("s1".into(), 20)])
        );
    }
}
