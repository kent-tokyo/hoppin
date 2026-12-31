//! `--threads` and `--step-memory` change how a run works, not what it writes.

use std::path::Path;
use std::process::Command;

fn run(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .current_dir(dir)
        .arg("run")
        .args(args)
        .arg("p.toml")
        .env_remove("HOPPIN_THREADS")
        .env_remove("HOPPIN_STEP_MEMORY")
        .env_remove("HOPPIN_MEMORY")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn the_output_does_not_depend_on_threads_or_memory() {
    let dir = std::env::temp_dir().join(format!("hoppin-run-limits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut csv = String::from("id,group,amount\n");
    for i in 0..20_000u32 {
        csv += &format!("{i},g{},{}.{:02}\n", i * 7919 % 997, i % 5000, i % 100);
    }
    std::fs::write(dir.join("in.csv"), csv).unwrap();
    std::fs::write(
        dir.join("p.toml"),
        r#"format = 1
name = "limits"
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"
header = true
[[steps]]
name = "s"
type = "sort"
columns = ["group", "amount"]
[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
[[hops]]
from = "in"
to = "s"
[[hops]]
from = "s"
to = "out"
"#,
    )
    .unwrap();

    let (ok, err) = run(&dir, &[], &[]);
    assert!(ok, "{err}");
    let expected = std::fs::read(dir.join("out.csv")).unwrap();
    for args in [
        &["--threads", "1"][..],
        &["--threads", "3"],
        &["--threads", "16"],
        // Small enough that the sort writes temporary files.
        &["--step-memory", "200k"],
        &["--step-memory", "200k", "--threads", "1"],
        &["--memory", "200k"],
    ] {
        std::fs::remove_file(dir.join("out.csv")).unwrap();
        let (ok, err) = run(&dir, args, &[]);
        assert!(ok, "{args:?}: {err}");
        assert!(
            std::fs::read(dir.join("out.csv")).unwrap() == expected,
            "{args:?}"
        );
    }

    for (args, env, names) in [
        (&["--threads", "0"][..], &[][..], "--threads"),
        (&["--step-memory", "lots"], &[], "--step-memory"),
        (&["--memory", "0"], &[], "--memory"),
        (&[], &[("HOPPIN_THREADS", "many")], "HOPPIN_THREADS"),
    ] {
        let (ok, err) = run(&dir, args, env);
        assert!(!ok && err.contains(names), "{args:?} {env:?}: {err}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
