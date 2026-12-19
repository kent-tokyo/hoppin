use std::process::Command;

#[test]
fn analyzes_pentaho_files_without_exposing_credentials() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-inventory-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ktr = dir.join("sample.ktr");
    std::fs::write(&ktr, r#"<transformation><connection><password>secret-value</password></connection><step><name>one</name><type>Dummy</type></step></transformation>"#).unwrap();
    std::fs::write(
        dir.join("job.kjb"),
        r#"<job><entries>
<entry><name>start</name><type>SPECIAL</type></entry>
<entry><name>local</name><type>TRANS</type><specification_method>filename</specification_method><filename>${Internal.Job.Filename.Directory}/sample.ktr</filename></entry>
<entry><name>missing</name><type>TRANS</type><filename>absent.ktr</filename></entry>
<entry><name>variable</name><type>TRANS</type><filename>${ROOT}/x.ktr</filename></entry>
<entry><name>repo</name><type>TRANS</type><specification_method>rep_name</specification_method><filename>sample.ktr</filename></entry>
<entry><name>remote</name><type>TRANS</type><filename>sftp://user:secret@server/data.ktr</filename></entry>
</entries></job>"#,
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
    assert!(!text.contains("user:secret"));
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["assessment"], "not_assessed");
    assert_eq!(report["files"].as_array().unwrap().len(), 3);
    assert_eq!(report["types"]["Dummy"], 1);
    assert_eq!(report["types"]["SPECIAL"], 1);
    let job = report["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "job.kjb")
        .unwrap();
    let statuses: Vec<&str> = job["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        statuses,
        ["available", "missing", "variable", "repository", "remote"]
    );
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

#[test]
fn imports_and_runs_a_pentaho_transformation() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.ktr");
    std::fs::write(&source, r#"<transformation><info><name>sample</name></info>
<order><hop><from>source</from><to>out</to><enabled>Y</enabled></hop></order>
<step><name>source</name><type>DataGrid</type>
<fields><field><name>name</name><type>String</type></field></fields>
<data><line><item>東京</item></line><line><item>大阪</item></line></data></step>
<step><name>out</name><type>TextFileOutput</type><file><name>result</name><extention>csv</extention></file><separator>,</separator><header>Y</header></step>
</transformation>"#).unwrap();
    let binary = env!("CARGO_BIN_EXE_hoppin").to_string();
    let imported = Command::new(&binary)
        .args(["kettle", "import"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let definition = dir.join("source.hoppin.toml");
    let run = Command::new(&binary)
        .arg("run")
        .arg(&definition)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("result.csv")).unwrap(),
        "name\n東京\n大阪\n"
    );
    let repeated = Command::new(&binary)
        .args(["kettle", "import"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(!repeated.status.success());
    std::fs::write(
        &source,
        r#"<transformation><step><name>unsafe</name><type>Unknown</type></step></transformation>"#,
    )
    .unwrap();
    let missing = dir.join("unsupported.toml");
    let unsupported = Command::new(&binary)
        .args(["kettle", "import", "-o"])
        .arg(&missing)
        .arg(&source)
        .output()
        .unwrap();
    assert!(!unsupported.status.success());
    assert!(!missing.exists());
    std::fs::remove_dir_all(dir).unwrap();
}
