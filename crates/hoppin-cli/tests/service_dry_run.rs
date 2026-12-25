//! `hoppin service --dry-run` shows what would be written and run, and
//! changes nothing.
#![cfg(target_os = "linux")]

use std::process::Command;

fn service(args: &[&str]) -> (Option<i32>, String, String) {
    let home = std::env::temp_dir().join(format!("hoppin-svc-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .arg("service")
        .args(args)
        .env("HOME", &home)
        .current_dir(&home)
        .output()
        .unwrap();
    assert!(!home.join(".config").exists(), "{args:?} wrote a file");
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn help() {
    for args in [&[][..], &["--help"], &["install", "-h"]] {
        let (code, out, _) = service(args);
        assert_eq!(code, Some(0), "{args:?}");
        assert!(out.contains("service"), "{out}");
    }
}

#[test]
fn dry_runs() {
    let (code, out, err) = service(&[
        "install",
        "--dry-run",
        "--name",
        "demo",
        "--port",
        "4999",
        "--folder",
        ".",
    ]);
    assert_eq!(code, Some(0), "{err}");
    assert!(
        out.contains("demo.service") && out.contains("--port 4999"),
        "{out}"
    );
    assert!(
        out.contains("systemctl --user enable --now demo.service"),
        "{out}"
    );
    let (code, out, _) = service(&["uninstall", "--dry-run"]);
    assert_eq!(code, Some(0));
    assert!(out.contains("# delete") && out.contains("disable"), "{out}");
    let (code, out, _) = service(&["status", "--dry-run"]);
    assert_eq!(code, Some(0));
    assert!(out.contains("status --no-pager hoppin.service"), "{out}");
}

#[test]
fn refusals() {
    for (args, want) in [
        (&["install", "--nope"][..], "unknown option"),
        (&["install", "--port", "x"], "invalid port"),
        (&["install", "--name"], "needs a value"),
        (&["install", "--name", "a b"], "invalid service name"),
        (&["restart"], "unknown action"),
        (&["install", "--folder", "none"], "no such folder"),
        (&["install", "--", "--bogus"], "after --"),
    ] {
        let (code, _, err) = service(args);
        assert_ne!(code, Some(0), "{args:?}");
        assert!(err.contains(want), "{args:?}: {err}");
    }
}
