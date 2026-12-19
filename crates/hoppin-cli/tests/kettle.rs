use std::process::Command;

#[test]
fn analyzes_pentaho_files_without_exposing_credentials() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-inventory-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ktr = dir.join("sample.ktr");
    std::fs::write(&ktr, r#"<transformation><connection><password>secret-value</password></connection><step><name>one</name><type>Dummy</type></step></transformation>"#).unwrap();
    std::fs::write(
        dir.join("job.kjb"),
        r#"<job><entries><entry><name>start</name><type>SPECIAL</type></entry></entries></job>"#,
    )
    .unwrap();
    std::fs::write(dir.join("broken.ktr"), "<transformation>").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(["kettle", "analyze", "--json"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains("secret-value"));
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["assessment"], "not_assessed");
    assert_eq!(report["files"].as_array().unwrap().len(), 3);
    assert_eq!(report["types"]["Dummy"], 1);
    assert_eq!(report["types"]["SPECIAL"], 1);
    assert!(
        report["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f.get("error").is_some())
    );
    let single = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(["kettle", "analyze", "--json"])
        .arg(&ktr)
        .output()
        .unwrap();
    assert!(single.status.success());
    let report: serde_json::Value = serde_json::from_slice(&single.stdout).unwrap();
    assert_eq!(report["files"][0]["path"], "sample.ktr");
    std::fs::remove_dir_all(dir).unwrap();
}
