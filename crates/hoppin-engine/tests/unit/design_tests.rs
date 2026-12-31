use std::path::{Path, PathBuf};

use super::explore::{Graph, Outcome, simulate};
use super::*;
use crate::workflow::{self, parse};

fn opts(base: &Path) -> RunOptions {
    RunOptions {
        base_dir: base.to_path_buf(),
        ..RunOptions::default()
    }
}

fn codes(found: &[Finding]) -> Vec<(&str, &str)> {
    found.iter().map(|f| (f.code, f.at.as_str())).collect()
}

/// `name type extra-toml` lines, then `from to when` lines.
fn flow(actions: &[&str], hops: &[&str]) -> WorkflowDef {
    let mut src = String::new();
    for a in actions {
        let mut parts = a.splitn(3, ' ');
        let (name, ty) = (parts.next().unwrap(), parts.next().unwrap());
        let needs = match ty {
            "sql" => "url = \"u\"\n",
            "notify" => "url = \"http://x\"\ntext = \"t\"\n",
            "log" => "text = \"t\"\n",
            "wait" => "seconds = 1\n",
            "file-exists" => "file = \"in.csv\"\n",
            _ => "",
        };
        src.push_str(&format!(
            "[[actions]]\nname = \"{name}\"\ntype = \"{ty}\"\n{needs}{}\n",
            parts.next().unwrap_or(if ty == "sql" {
                "sql = \"SELECT 1\""
            } else {
                ""
            })
        ));
    }
    for h in hops {
        let p: Vec<&str> = h.split(' ').collect();
        src.push_str(&format!(
            "[[hops]]\nfrom = \"{}\"\nto = \"{}\"\nwhen = \"{}\"\n",
            p[0],
            p[1],
            p.get(2).unwrap_or(&"success")
        ));
    }
    parse(&src).unwrap_or_else(|e| panic!("{e}\n{src}"))
}

fn check(actions: &[&str], hops: &[&str]) -> Vec<Finding> {
    check_workflow(&flow(actions, hops), &opts(Path::new("/x")))
}

/// A small generator, so that a failing case can be repeated by its seed.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

/// The check follows workflows by its own copy of the rules; this keeps it
/// the same as what really runs.
#[test]
fn simulated_runs_match_real_runs() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("there.csv"), "x").unwrap();
    let mut compared = 0;
    let mut kinds = BTreeSet::new();
    for seed in 0..4_000u64 {
        let mut r = Rng(seed);
        let n = 3 + r.below(6) as usize;
        let mut src = String::new();
        if r.below(8) == 0 {
            src.push_str("keep-failures = true\n");
        }
        let mut outcomes = Vec::new();
        for i in 0..n {
            let (ty, keys, outcome) = match r.below(12) {
                0..=4 => (
                    "check",
                    "value = \"1\"\nis = \"equal\"\nto = \"1\"",
                    Outcome::Ok,
                ),
                5..=7 => (
                    "check",
                    "value = \"1\"\nis = \"equal\"\nto = \"2\"",
                    Outcome::Failed,
                ),
                8 => (
                    "file-exists",
                    "file = \"gone.csv\"\nallow-missing = true",
                    Outcome::Missing,
                ),
                9 | 10 if i > 0 => ("join", "", Outcome::Ok),
                11 if i > 0 && r.below(2) == 0 => ("success", "", Outcome::Ok),
                11 if i > 0 => ("fail", "", Outcome::Failed),
                _ => ("file-exists", "file = \"there.csv\"", Outcome::Ok),
            };
            outcomes.push(outcome);
            src.push_str(&format!(
                "[[actions]]\nname = \"a{i}\"\ntype = \"{ty}\"\n{keys}\n"
            ));
            if r.below(3) == 0 {
                src.push_str("parallel = true\n");
            }
        }
        for _ in 0..n + r.below(5) as usize {
            let (a, b) = (r.below(n as u64), r.below(n as u64));
            // Mostly forwards, sometimes back.
            let (from, to) = if a <= b || r.below(12) == 0 {
                (a, b)
            } else {
                (b, a)
            };
            let when = ["success", "success", "always", "failure", "missing"][r.below(5) as usize];
            if from != to {
                src.push_str(&format!(
                    "[[hops]]\nfrom = \"a{from}\"\nto = \"a{to}\"\nwhen = \"{when}\"\n"
                ));
            }
        }
        // Without a start, or with a hop that makes no sense.
        let Ok(def) = parse(&src) else { continue };
        let run = simulate(&Graph::new(&def), &mut |i| outcomes[i]);
        if run.cut {
            continue;
        }
        let real = workflow::run(&def, &opts(dir.path())).unwrap();
        let mine: Vec<_> = run
            .ran
            .iter()
            .map(|r| {
                kinds.insert((def.actions[r.action].kind.type_name(), r.outcome.ok()));
                (
                    def.actions[r.action].name.as_str(),
                    r.outcome.ok(),
                    r.outcome == Outcome::Missing,
                )
            })
            .collect();
        let theirs: Vec<_> = real
            .actions
            .iter()
            .map(|a| (a.name.as_str(), a.ok, a.missing))
            .collect();
        assert_eq!((mine, run.ok), (theirs, real.ok), "seed {seed}:\n{src}");
        compared += 1;
    }
    assert!(compared > 2_000, "only {compared} workflows compared");
    assert!(kinds.contains(&("join", true)) && kinds.contains(&("join", false)));
}

#[test]
fn an_ordinary_workflow_has_no_findings() {
    assert_eq!(
        check(
            &[
                "there file-exists",
                "load sql",
                "archive move-files files = \"in/*.csv\"\nto = \"done\"",
                "missing fail",
                "tell notify",
                "failed fail",
            ],
            &[
                "there load",
                "there missing failure",
                "load archive",
                "load tell failure",
                "archive tell failure",
                "tell failed",
            ],
        ),
        []
    );
    // Watching: a check that fails is an answer, not a hidden failure.
    assert_eq!(
        check(&["old file-exists", "tell notify"], &["old tell failure"]),
        []
    );
}

#[test]
fn failures_the_result_hides_are_found() {
    // Two hops in a row: the last one decides.
    let f = check(&["a sql", "b sql", "c sql"], &["a b", "a c"]);
    assert_eq!(codes(&f), [("failure-hidden", "b")]);
    // At the same time, every branch counts.
    let f = check(
        &[
            "a sql parallel = true\nsql = \"SELECT 1\"",
            "b sql",
            "c sql",
        ],
        &["a b", "a c"],
    );
    assert_eq!(codes(&f), []);
    // A join outside parallel branches never goes on after a failure.
    let f = check(
        &["a sql", "b sql", "c sql", "j join", "d sql"],
        &["a b", "a c", "b j", "c j", "j d"],
    );
    assert_eq!(codes(&f), [("failure-hidden", "b")]);
    let f = check(&["a sql", "tell notify"], &["a tell failure"]);
    assert_eq!(codes(&f), [("failure-ends-ok", "a")]);
    assert_eq!(f[0].params["after"], "tell");
    // Said on purpose.
    let f = check(
        &["a sql", "tell notify", "ok success"],
        &["a tell failure", "tell ok"],
    );
    assert_eq!(codes(&f), []);
    // Another way to get the data is a repair, not a hidden failure.
    let f = check(&["a sql", "b sql"], &["a b failure"]);
    assert_eq!(codes(&f), []);
    let f = check(&["a sql", "b sql"], &["a b always"]);
    assert_eq!(codes(&f), [("failure-ignored", "a")]);
}

#[test]
fn a_notification_only_for_success_is_noted() {
    let f = check(&["a sql", "b sql", "tell notify"], &["a b", "b tell"]);
    assert_eq!(codes(&f), [("failure-not-told", "a")]);
    assert_eq!(f[0].params["actions"], "`a`, `b`");
}

#[test]
fn shapes_that_cannot_work_are_found() {
    let f = check(
        &["a sql", "b sql", "c sql", "end fail", "d log"],
        &["b c", "c b", "a end failure", "end d always"],
    );
    assert_eq!(codes(&f), [("never-runs", "b"), ("never-runs", "d")]);
    let f = check(&["a sql", "b wait", "c sql"], &["a b", "b c", "c b"]);
    assert_eq!(codes(&f), [("endless-loop", "b")]);
    // Waiting for a file ends.
    let f = check(
        &["s log", "f file-exists", "w wait", "a sql"],
        &["s f", "f w failure", "w f", "f a"],
    );
    assert_eq!(codes(&f), []);
    // Two ways that exclude each other never both reach the join.
    let f = check(
        &["f file-exists", "a sql", "b sql", "j join", "c sql"],
        &["f a", "f b failure", "a j", "b j", "j c"],
    );
    assert!(codes(&f).contains(&("join-never-runs", "j")), "{f:?}");
}

#[test]
fn an_action_several_hops_reach_runs_more_than_once() {
    let actions = ["a sql", "b sql", "c sql", "d sql"];
    let hops = ["a b", "a c", "b d", "c d"];
    let f = check(&actions, &hops);
    assert!(codes(&f).contains(&("runs-twice", "d")), "{f:?}");
    let f = check(
        &["f file-exists", "b sql", "c sql", "d sql"],
        &["f b", "f c failure", "b d", "c d"],
    );
    assert_eq!(codes(&f), [], "only one of the two ways is taken");
}

fn files(all: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in all {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    let path = dir.path().to_path_buf();
    (dir, path)
}

fn load(input: &str, output: &str) -> String {
    format!(
        "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"{input}\"\n\
         [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = \"${{DWH_URL}}\"\n{output}\n"
    )
}

#[test]
fn rows_added_twice_are_found() {
    let append = load("in_${YM}.csv", "table = \"SALES\"");
    let (_dir, base) = files(&[
        ("load.toml", &append),
        (
            "upsert.toml",
            &load(
                "in.csv",
                "table = \"SALES\"\nmode = \"upsert\"\nkeys = [\"ID\"]",
            ),
        ),
        (
            "child.toml",
            "[[actions]]\nname = \"l\"\ntype = \"pipeline\"\nfile = \"load.toml\"\n\
             [[actions]]\nname = \"after\"\ntype = \"shell\"\ncommand = \"x\"\n\
             [[hops]]\nfrom = \"l\"\nto = \"after\"\n",
        ),
    ]);
    let o = opts(&base);
    let f = Definition::parse(&append).unwrap().check(&o);
    assert_eq!(codes(&f), [("adds-again", "out")]);
    assert_eq!(f[0].level, Level::Note);
    let pipeline = "pipeline file = \"load.toml\"\nparams = { YM = \"202611\" }";
    let of = |actions: &[&str], hops: &[&str]| check_workflow(&flow(actions, hops), &o);
    let load = format!("load {pipeline}");

    let f = of(&[&load, "later sql"], &["load later"]);
    assert_eq!(codes(&f), [("rerun-adds-again", "load")]);
    assert_eq!(f[0].params["table"], "SALES");
    // On its own, a failed load leaves nothing behind.
    assert_eq!(codes(&of(&[&load], &[])), []);
    assert_eq!(codes(&of(&[&format!("{load}\nretries = 3")], &[])), []);
    // The rows are deleted first, or the file is moved away.
    let mut def = flow(
        &[
            "clear sql sql = \"DELETE FROM sales WHERE YM = 1\"",
            &load,
            "later sql",
        ],
        &["clear load", "load later"],
    );
    if let ActionKind::Sql { url, .. } = &mut def.actions[0].kind {
        *url = "${DWH_URL}".into();
    }
    assert_eq!(codes(&check_workflow(&def, &o)), []);
    let f = of(
        &[
            &load,
            "archive move-files files = \"in_*.csv\"\nto = \"done\"",
            "later sql",
        ],
        &["load archive", "archive later"],
    );
    assert_eq!(codes(&f), []);
    let f = of(
        &["load pipeline file = \"upsert.toml\"", "later sql"],
        &["load later"],
    );
    assert_eq!(codes(&f), []);

    // A child workflow that is tried again after half of it is done.
    let f = of(&["all workflow file = \"child.toml\"\nretries = 2"], &[]);
    assert_eq!(codes(&f), [("retry-adds-again", "all")]);
    let f = of(&["all workflow file = \"child.toml\""], &[]);
    assert_eq!(codes(&f), []);
    // One run for each result row: the rows before the failed one are in.
    let each = load.replace(" pipeline ", " pipeline-each-row ");
    let f = of(&[&format!("{each}\nretries = 2")], &[]);
    assert_eq!(codes(&f), [("retry-adds-again", "load")]);
    let f = of(&[&format!("{load}\nretries = 2")], &[]);
    assert_eq!(codes(&f), []);
    // A loop that loads again after a later failure.
    let f = of(
        &["s log", &load, "later sql", "w wait"],
        &["s load", "load later", "later w failure", "w load"],
    );
    assert!(codes(&f).contains(&("retry-adds-again", "load")), "{f:?}");
}

#[test]
fn incremental_and_looked_up_rows_are_not_added_twice() {
    let out = "[[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = \"u\"\ntable = \"t\"\n";
    // Incremental rows are added again only after a stop before the save.
    let src = format!(
        "[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = \"u\"\ntable = \"s\"\n\
         incremental = \"id\"\n{out}"
    );
    let f = Definition::parse(&src)
        .unwrap()
        .check(&opts(Path::new("/x")));
    assert_eq!(codes(&f), [("incremental-adds-again", "out")]);
    for input in [
        "type = \"db-input\"\nurl = \"u\"\nquery = \"SELECT * FROM s WHERE id NOT IN (SELECT id FROM T)\"",
        "type = \"data-grid\"\ncolumns = [\"a\"]\nrows = [[\"1\"]]",
    ] {
        let src = format!("[[steps]]\nname = \"in\"\n{input}\n{out}");
        let f = Definition::parse(&src)
            .unwrap()
            .check(&opts(Path::new("/x")));
        assert_eq!(codes(&f), [], "{input}");
    }
}

#[test]
fn parallel_actions_on_the_same_place_are_found() {
    let truncate = load("a.csv", "table = \"SALES\"\ntruncate = true");
    let append = load("b.csv", "table = \"sales\"");
    let reader = "[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = \"${DWH_URL}\"\n\
                  query = \"SELECT * FROM SALES\"\n\
                  [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"out/${NAME}.csv\"\n";
    let (_dir, base) = files(&[
        ("truncate.toml", &truncate),
        ("append.toml", &append),
        ("reader.toml", reader),
    ]);
    let o = opts(&base);
    let of = |a: &str, b: &str| {
        let start = "s log parallel = true";
        let f = check_workflow(
            &flow(
                &[start, &format!("a {a}"), &format!("b {b}")],
                &["s a", "s b"],
            ),
            &o,
        );
        f.into_iter()
            .map(|f| f.code)
            .filter(|c| c.starts_with("parallel"))
            .collect::<Vec<_>>()
    };
    let (truncate, append) = (
        "pipeline file = \"truncate.toml\"",
        "pipeline file = \"append.toml\"",
    );
    let reader =
        |n: &str| format!("pipeline file = \"reader.toml\"\nparams = {{ NAME = \"{n}\" }}");
    assert_eq!(of(truncate, append), ["parallel-write"]);
    // Two months side by side.
    assert_eq!(of(append, append), Vec::<&str>::new());
    assert_eq!(of(append, &reader("x")), ["parallel-read"]);
    assert_eq!(of(&reader("x"), &reader("x")), ["parallel-write"]);
    assert_eq!(of(&reader("x"), &reader("y")), Vec::<&str>::new());
    assert_eq!(
        of(&reader("x"), "delete-files files = \"./out/*.csv\""),
        ["parallel-write"]
    );
    assert_eq!(
        of(&reader("x"), "delete-folder folder = \"out\""),
        ["parallel-write"]
    );
    // One after the other.
    let f = check_workflow(
        &flow(
            &["s log", &format!("a {truncate}"), &format!("b {append}")],
            &["s a", "a b"],
        ),
        &o,
    );
    assert_eq!(codes(&f), []);
}

#[test]
fn outputs_of_one_pipeline_that_replace_each_other_are_found() {
    let src = "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"a.csv\"\n\
               [[steps]]\nname = \"x\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n\
               [[steps]]\nname = \"y\"\ntype = \"csv-output\"\nfile = \"./out.csv\"\n\
               [[hops]]\nfrom = \"in\"\nto = \"x\"\n[[hops]]\nfrom = \"in\"\nto = \"y\"\n";
    let f = Definition::parse(src)
        .unwrap()
        .check(&opts(Path::new("/x")));
    assert_eq!(codes(&f), [("same-output", "x")]);
}

#[test]
fn values_set_on_the_way_are_not_guessed() {
    // Which file is written is not known before the run.
    let f = check(
        &[
            "v set-variables values = { N = \"1\" }\nparallel = true",
            "a write-file file = \"${N}.txt\"\ntext = \"x\"",
            "b write-file file = \"${N}.txt\"\ntext = \"x\"",
        ],
        &["v a", "v b"],
    );
    assert_eq!(codes(&f), []);
}

#[test]
fn a_large_workflow_is_checked_quickly() {
    // 60 checks in a row, each with its own way out: more ways than the
    // limit, which must not take long or give wrong findings.
    let mut actions: Vec<String> = Vec::new();
    let mut hops: Vec<String> = Vec::new();
    for i in 0..60 {
        actions.push(format!("f{i} file-exists"));
        actions.push(format!("a{i} sql"));
        hops.push(format!("f{i} a{i}"));
        if i > 0 {
            hops.push(format!("a{} f{i}", i - 1));
            hops.push(format!("f{} f{i} failure", i - 1));
        }
    }
    let actions: Vec<&str> = actions.iter().map(String::as_str).collect();
    let hops: Vec<&str> = hops.iter().map(String::as_str).collect();
    let started = std::time::Instant::now();
    assert_eq!(codes(&check(&actions, &hops)), []);
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

/// The rows of a single `INSERT ... VALUES` are told as a note, unless it is
/// accepted or it records an earlier failure.
#[test]
fn single_inserts_that_can_repeat_are_noted() {
    let ins = "ins sql sql = \"INSERT INTO sales VALUES (1)\"";
    // One row, then a later action fails and everything runs again.
    let f = check(&[ins, "later sql"], &["ins later"]);
    assert_eq!(codes(&f), [("rerun-adds-again", "ins")]);
    assert_eq!(f[0].level, Level::Note);
    // Retried as a whole with the statements after it.
    let two = "s sql sql = \"INSERT INTO sales VALUES (1); UPDATE t SET a = 1\"\nretries = 2";
    let f = check(&[two], &[]);
    assert_eq!(codes(&f), [("retry-adds-again", "s")]);
    assert_eq!(f[0].level, Level::Note);
    // A row added from a query is still a warning.
    let many =
        "s sql sql = \"INSERT INTO sales SELECT * FROM stg; UPDATE t SET a = 1\"\nretries = 2";
    assert_eq!(check(&[many], &[])[0].level, Level::Warning);
    // On its own nothing is left behind.
    assert_eq!(codes(&check(&[&format!("{ins}\nretries = 2")], &[])), []);
    // A log written because something failed.
    let f = check(
        &["work sql", ins, "end fail"],
        &["work ins failure", "ins end"],
    );
    assert_eq!(codes(&f), []);
}

#[test]
fn accepted_findings_are_marked() {
    let mut def = flow(
        &["ins sql sql = \"INSERT INTO log VALUES (1)\"", "later sql"],
        &["ins later"],
    );
    def.accept_findings = vec!["rerun-adds-again@ins".into()];
    let f = check_workflow(&def, &opts(Path::new("/x")));
    assert!(f.iter().all(|f| f.accepted), "{f:?}");
    assert_eq!(f.len(), 1);
    // Kept in the file.
    assert!(
        def.to_toml()
            .contains("accept-findings = [\"rerun-adds-again@ins\"]")
    );
    assert_eq!(
        parse(&def.to_toml()).unwrap().accept_findings,
        def.accept_findings
    );
    let bad = workflow::parse(
        "accept-findings = [\"rerun-adds-again\"]\n[[actions]]\nname = \"a\"\ntype = \"success\"\n",
    );
    assert!(bad.unwrap_err().contains("code@name"));
}

/// An entry with a mark approves what the action does now: another table
/// or other processing asks again.
#[test]
fn approval_ends_when_the_content_changes() {
    let dir = tempfile::tempdir().unwrap();
    let write = |table: &str, note: &str| {
        std::fs::write(
            dir.path().join("load.sql"),
            format!("{note}\nINSERT INTO {table} SELECT * FROM staging;\nDELETE FROM staging;\n"),
        )
        .unwrap();
    };
    let found = |accept: &[String], extra: &str| {
        let mut def = flow(&[&format!("load sql file = \"load.sql\"\n{extra}")], &[]);
        def.accept_findings = accept.to_vec();
        let f = check_workflow(&def, &opts(dir.path()));
        f.into_iter()
            .find(|f| f.code == "retry-adds-again")
            .unwrap()
    };
    write("sales", "");
    let first = found(&[], "retries = 2");
    assert!(
        first.entry.starts_with("retry-adds-again@load#"),
        "{first:?}"
    );
    let accept = vec![first.entry.clone()];
    let f = found(&accept, "retries = 2");
    assert!(f.accepted && !f.changed && !f.unmarked, "{f:?}");
    // A note or a layout changes nothing.
    assert!(found(&accept, "retries = 2\nnote = \"monthly\"").accepted);
    // More retries, then another table in the file the action runs.
    let f = found(&accept, "retries = 3");
    assert!(!f.accepted && f.changed, "{f:?}");
    write("payments", "");
    let f = found(&accept, "retries = 2");
    assert!(!f.accepted && f.changed, "{f:?}");
    // The old form of entry still accepts, and says that it has no mark,
    // but not beside a mark that no longer matches.
    let old = vec!["retry-adds-again@load".to_string()];
    let f = found(&old, "retries = 2");
    assert!(f.accepted && f.unmarked, "{f:?}");
    let f = found(&[old[0].clone(), accept[0].clone()], "retries = 2");
    assert!(!f.accepted && f.changed, "{f:?}");
}

#[test]
fn approval_of_a_pipeline_and_its_parameters() {
    let found = |table: &str, other: &str, accept: &[String]| {
        let mut def = crate::definition::parse(&format!(
            "[parameters]\nTABLE = \"{table}\"\nOTHER = \"{other}\"\n\n\
             [[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\n\
             [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = \"sqlite://x.db\"\n\
             table = \"${{TABLE}}\"\n"
        ))
        .unwrap();
        def.accept_findings = accept.to_vec();
        check_pipeline(&def, &opts(Path::new("/x"))).remove(0)
    };
    let accept = vec![found("sales", "a", &[]).entry];
    assert!(found("sales", "a", &accept).accepted);
    // A parameter the steps do not use changes nothing.
    assert!(found("sales", "b", &accept).accepted);
    assert!(found("payments", "a", &accept).changed);
}

/// Two runs of one pipeline side by side: replacing and changing are
/// reported; adding and upserting rows is not.
#[test]
fn every_kind_of_output_is_seen_when_two_run_at_once() {
    let outputs: [(&str, &str, bool); 14] = [
        ("csv-output", "file = \"o.csv\"", true),
        ("excel-output", "file = \"o.xlsx\"", true),
        ("json-output", "file = \"o.json\"", true),
        ("parquet-output", "file = \"o.parquet\"", true),
        ("avro-output", "file = \"o.avro\"", true),
        ("db-output", "url = \"u\"\ntable = \"a\"", false),
        (
            "db-output",
            "url = \"u\"\ntable = \"b\"\ntruncate = true",
            true,
        ),
        (
            "db-output",
            "url = \"u\"\ntable = \"c\"\nmode = \"upsert\"\nkeys = [\"a\"]",
            false,
        ),
        (
            "clickhouse-output",
            "url = \"clickhouse://h/d\"\ntable = \"d\"",
            false,
        ),
        (
            "firebird-output",
            "url = \"firebird://h/d\"\ntable = \"e\"",
            false,
        ),
        (
            "cassandra-output",
            "url = \"cassandra://h/k\"\ntable = \"f\"",
            false,
        ),
        (
            "dynamodb-output",
            "url = \"dynamodb+http://h\"\ntable = \"g\"",
            false,
        ),
        (
            "elasticsearch-output",
            "url = \"http://h\"\nindex = \"i\"",
            false,
        ),
        (
            "elasticsearch-output",
            "url = \"http://h\"\nindex = \"j\"\nid-column = \"a\"",
            false,
        ),
    ];
    for (ty, body, conflicts) in outputs {
        let pipeline = format!(
            "[[steps]]\nname = \"in\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\nrows = [[\"1\"]]\n\
             [[steps]]\nname = \"out\"\ntype = \"{ty}\"\n{body}\n"
        );
        crate::definition::parse(&pipeline).unwrap_or_else(|e| panic!("{ty}: {e}"));
        let (_dir, base) = files(&[("p.toml", &pipeline)]);
        let def = flow(
            &[
                "s log parallel = true",
                "one pipeline file = \"p.toml\"",
                "two pipeline file = \"p.toml\"",
            ],
            &["s one", "s two"],
        );
        let found = check_workflow(&def, &opts(&base));
        assert_eq!(
            codes(&found).iter().any(|c| c.0 == "parallel-write"),
            conflicts,
            "{ty} {body}: {found:?}"
        );
    }
}

/// A table read by one branch while the other empties it.
#[test]
fn every_kind_of_table_input_is_seen_beside_a_truncate() {
    let inputs = [
        ("clickhouse-input", "clickhouse://h/d"),
        ("firebird-input", "firebird://h/d"),
        ("cassandra-input", "cassandra://h/k"),
        ("dynamodb-input", "dynamodb+http://h"),
    ];
    for (ty, url) in inputs {
        let read =
            format!("[[steps]]\nname = \"in\"\ntype = \"{ty}\"\nurl = \"{url}\"\ntable = \"t\"\n");
        let wipe = format!(
            "[[steps]]\nname = \"in\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\nrows = [[\"1\"]]\n\
             [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = \"{url}\"\ntable = \"t\"\ntruncate = true\n"
        );
        let (_dir, base) = files(&[("read.toml", &read), ("wipe.toml", &wipe)]);
        let def = flow(
            &[
                "s log parallel = true",
                "one pipeline file = \"read.toml\"",
                "two pipeline file = \"wipe.toml\"",
            ],
            &["s one", "s two"],
        );
        let found = check_workflow(&def, &opts(&base));
        assert!(
            codes(&found).iter().any(|c| c.0.starts_with("parallel")),
            "{ty}: {found:?}"
        );
    }
}

/// File actions that replace or remove the same files at once.
#[test]
fn file_actions_that_meet_are_found() {
    let pairs = [
        "write-file file = \"out/a\"\ntext = \"x\"",
        "delete-files files = \"out/*\"",
        "delete-folder folder = \"out\"",
        "copy-files files = \"in/a\"\nto = \"out\"",
        "move-files files = \"in/a\"\nto = \"out\"",
        "download url = \"https://x/y\"\nfile = \"out/a\"",
    ];
    let (_dir, base) = files(&[]);
    for action in pairs {
        let def = flow(
            &[
                "s log parallel = true",
                &format!("one {action}"),
                "two write-file file = \"out/a\"\ntext = \"y\"",
            ],
            &["s one", "s two"],
        );
        let found = check_workflow(&def, &opts(&base));
        assert!(
            codes(&found).iter().any(|c| c.0.starts_with("parallel")),
            "{action}: {found:?}"
        );
    }
}
