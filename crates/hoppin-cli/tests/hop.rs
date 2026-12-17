//! `hoppin hop analyze` on the sample Hop project in `fixtures/hop`.

use std::path::PathBuf;
use std::process::Command;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/sales-project")
}

fn hoppin(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn analyze_text() {
    let dir = fixture();
    let (ok, out, err) = hoppin(&["hop", "analyze", dir.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(out.contains("Pipelines            2"), "{out}");
    assert!(out.contains("with a Hoppin equivalent  8 (80.0%)"), "{out}");
    assert!(
        out.contains("pipelines/01-load-sales.hpl  [ready after Phase 1]"),
        "{out}"
    );
    assert!(
        out.contains("Phase 3: 商品マスター照合 (MergeJoin), 月次集計 (GroupBy)"),
        "{out}"
    );
    assert!(out.contains("connection \"legacy\" (ORACLE)"), "{out}");
    assert!(
        out.contains("03-inventory.hpl, which does not exist"),
        "{out}"
    );
    assert!(out.contains("${OUTPUT_DIR}"), "{out}");
}

#[test]
fn analyze_json_and_env_file() {
    let dir = fixture();
    let env = std::env::temp_dir().join(format!("hoppin-hop-env-{}.json", std::process::id()));
    std::fs::write(
        &env,
        r#"{"variables":[{"name":"OUTPUT_DIR","value":"/out"}]}"#,
    )
    .unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "analyze",
        "--json",
        "--env",
        env.to_str().unwrap(),
        dir.join("pipelines/02-monthly-summary.hpl")
            .to_str()
            .unwrap(),
    ]);
    let _ = std::fs::remove_file(&env);
    assert!(ok, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["summary"]["pipelines"], 1);
    assert_eq!(v["files"][0]["ready_after"], 5);
    assert_eq!(
        v["files"][0]["warnings"].as_array().unwrap().len(),
        0,
        "{out}"
    );
    assert_eq!(v["project"]["has_config"], true);
}

#[test]
fn friendly_errors() {
    let (ok, _, err) = hoppin(&["hop", "analyze"]);
    assert!(
        !ok && err.contains("hoppin hop analyze ./hop-project"),
        "{err}"
    );
    let (ok, _, err) = hoppin(&["hop", "analyze", "/no/such/folder"]);
    assert!(!ok && err.contains("does not exist"), "{err}");
    let (ok, _, err) = hoppin(&["hop", "import", "x.hpl"]);
    assert!(!ok && err.contains("not available yet"), "{err}");
    let (ok, out, _) = hoppin(&["hop", "--help"]);
    assert!(ok && out.contains("hoppin hop analyze"));
}
