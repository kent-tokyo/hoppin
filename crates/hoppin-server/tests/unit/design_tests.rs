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
