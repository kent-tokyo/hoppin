//! `hoppin run` refuses options that are incomplete or cannot go together.

use std::process::Command;

#[test]
fn refusals_say_why() {
    let dir = std::env::temp_dir().join(format!("hoppin-run-args-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("w.toml"),
        "[[actions]]\nname = \"a\"\ntype = \"success\"\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .arg("run")
            .args(args)
            .current_dir(&dir)
            .output()
            .unwrap();
        (
            out.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    let (ok, text) = run(&["--help"]);
    assert!(ok && text.contains("--resume"), "{text}");
    for (args, want) in [
        (&["--batch-size"][..], "needs a row count"),
        (&["--batch-size", "x"], "invalid --batch-size"),
        (
            &["--batch-size", "5", "w.toml"],
            "requires --atomic-incremental",
        ),
        (&["--recoverable"], "needs a new directory"),
        (&["--resume-from"], "needs an action name"),
        (&["--resume"], "needs a run directory"),
        (&["--connection"], "needs STEP=URL"),
        (
            &["--connection", "a=1", "--connection", "a=2"],
            "duplicate --connection",
        ),
        (&["--connection", "a=1", "w.toml"], "requires --resume"),
        (&["--env-file"], "needs a file"),
        (&["--param"], "needs NAME=VALUE"),
        (&["--param=novalue"], "NAME=VALUE"),
        (&["--missing-keys"], "needs a new file"),
        (&["--nope"], "unknown option"),
        (&["w.toml", "w.toml"], "one definition file"),
        (&["--reconcile", "w.toml"], "requires --atomic-incremental"),
        (
            &["--missing-keys", "m.csv", "w.toml"],
            "require --reconcile",
        ),
        (&["--resume", "d", "w.toml"], "accepts only"),
        (
            &["--recoverable", "d", "--check", "w.toml"],
            "cannot be used with",
        ),
        (&["--recoverable", "d", "w.toml"], "require a pipeline"),
        (&[], "give a pipeline definition"),
        (&["none.toml"], "cannot read"),
    ] {
        let (ok, text) = run(args);
        assert!(!ok && text.contains(want), "{args:?}: {text}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
