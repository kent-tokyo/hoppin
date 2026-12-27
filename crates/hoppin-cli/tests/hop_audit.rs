//! `hop audit` and `hop reimport`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-audit-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn hop(dir: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out: Output = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .arg("hop")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
    )
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap()
}

/// A definition of 0.8.16, with what its owner added: it has no mark, so it
/// is rewritten only with a backup.
#[test]
fn an_old_conversion_is_named_and_rewritten_with_a_backup() {
    let dir = temp("old");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/brackets");
    std::fs::copy(fixtures.join("script.hpl"), dir.join("p.hpl")).unwrap();
    let old = read(&fixtures, "script-0.8.16.hoppin.toml")
        .replace("format = 1\n", "format = 1\ntags = [\"monthly\"]\n");
    std::fs::write(dir.join("p.hoppin.toml"), &old).unwrap();
    let (code, out) = hop(&dir, &["audit", "."]);
    assert_eq!(code, Some(2), "{out}");
    assert!(out.contains("p.hoppin.toml: unverified"), "{out}");
    assert!(out.contains("brackets of JavaScript arithmetic"), "{out}");
    assert!(out.contains("converted from JavaScript"), "{out}");
    let (code, out) = hop(&dir, &["reimport", "."]);
    assert_eq!(code, Some(2), "{out}");
    let (code, out) = hop(&dir, &["reimport", ".", "--backup", "--dry-run"]);
    assert_eq!(code, Some(2), "{out}");
    assert_eq!(read(&dir, "p.hoppin.toml"), old);
    let (code, out) = hop(&dir, &["reimport", ".", "--backup"]);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(read(&dir, "p.hoppin.toml.bak"), old);
    let new = read(&dir, "p.hoppin.toml");
    assert!(new.starts_with("# Hoppin import: version="), "{new}");
    assert!(new.contains("tags = [\"monthly\"]"), "{new}");
    assert_eq!(hop(&dir, &["audit", "."]).0, Some(0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// With the mark of the import, an edit by hand is told from a change of the
/// converter or of the Hop file.
#[test]
fn edits_by_hand_are_not_overwritten_without_force() {
    let dir = temp("edited");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/brackets");
    let source = read(&fixtures, "script.hpl");
    std::fs::write(dir.join("p.hpl"), &source).unwrap();
    assert_eq!(hop(&dir, &["import", "p.hpl"]).0, Some(0));
    assert_eq!(hop(&dir, &["audit", "."]).0, Some(0));
    // The Hop file changes: nobody touched the definition, so it is
    // rewritten.
    std::fs::write(
        dir.join("p.hpl"),
        source
            .replace("<name>出力</name>", "<name>out</name>")
            .replace("<to>出力</to>", "<to>out</to>"),
    )
    .unwrap();
    let (code, out) = hop(&dir, &["reimport", "."]);
    assert_eq!(code, Some(0), "{out}");
    assert!(!dir.join("p.hoppin.toml.bak").exists());
    // Now it is edited, and the Hop file changes again.
    let edited = read(&dir, "p.hoppin.toml").replace("out/スクリプト.csv", "mine.csv");
    std::fs::write(dir.join("p.hoppin.toml"), &edited).unwrap();
    let (code, out) = hop(&dir, &["reimport", ".", "--backup"]);
    assert_eq!(code, Some(2), "{out}");
    assert!(out.contains("edited"), "{out}");
    assert_eq!(read(&dir, "p.hoppin.toml"), edited);
    let (code, out) = hop(&dir, &["reimport", ".", "--force"]);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(read(&dir, "p.hoppin.toml.bak"), edited);
    let _ = std::fs::remove_dir_all(&dir);
}
