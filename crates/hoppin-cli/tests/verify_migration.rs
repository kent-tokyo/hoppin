use serde_json::{Value, json};
use std::process::Command;

#[test]
fn equal_row_counts_with_different_values_fail_the_verification() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
    let record = json!({"exit_code": 0, "report": {
        "ok": true, "kind": "pipeline", "status": "success",
        "rows_read": 1, "rows_written": 1, "rows_left_out": 0, "rows_rejected": 0, "steps": []
    }})
    .to_string();
    write("before.json", &record);
    write("after.json", &record);
    write("before.csv", "id,city\n1,東京\n");
    write("after.csv", "id,city\n1,京都\n");
    write(
        "checks.toml",
        "[runs]\nbefore = \"before.json\"\nafter = \"after.json\"\n\
         [[csv]]\nbefore = \"before.csv\"\nafter = \"after.csv\"\noptions = [\"--key\", \"id\"]\n",
    );
    let run = |file: &str| {
        Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(["verify-migration", "--json"])
            .arg(dir.path().join(file))
            .output()
            .unwrap()
    };
    let out = run("checks.toml");
    assert_eq!(
        out.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains("京都"), "{text}");
    let report: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["checks"][0]["verdict"], "passed");
    assert_eq!(report["checks"][1]["verdict"], "different");

    write("after.csv", "id,city\n1,東京\n");
    assert_eq!(run("checks.toml").status.code(), Some(0));

    write(
        "none.toml",
        "[runs]\nbefore = \"before.json\"\nafter = \"after.json\"\n",
    );
    assert_eq!(run("none.toml").status.code(), Some(1));
}
