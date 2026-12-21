use std::path::Path;
use std::process::{Command, Output};

// Hop RowGenerator stores the Value field as <nullif>.
const SAMPLE: &str = r#"
<pipeline><info><name>sample</name></info><order>
<hop><from>source</from><to>month_start</to><enabled>Y</enabled></hop>
<hop><from>month_start</from><to>columns</to><enabled>Y</enabled></hop>
<hop><from>columns</from><to>output</to><enabled>Y</enabled></hop>
</order>
<transform><name>source</name><type>RowGenerator</type><limit>1</limit><never_ending>N</never_ending>
<fields><field><name>code</name><type>String</type><nullif>00123</nullif></field>
<field><name>ym</name><type>String</type><nullif>2026/04</nullif></field>
<field><name>memo</name><type>String</type><nullif>test</nullif></field></fields></transform>
<transform><name>month_start</name><type>ScriptValueMod</type>
<jsScripts><jsScript><jsScript_type>0</jsScript_type><jsScript_name>month</jsScript_name>
<jsScript_script><![CDATA[
ym = (ym != null && ym != "" && String(ym).match(/^\d{4}\/\d{2}$/)) ? String(ym) + "/01" : ym;
]]></jsScript_script></jsScript></jsScripts>
<fields><field><name>ym</name><rename>ym</rename><type>String</type><replace>Y</replace></field></fields>
</transform>
<transform><name>columns</name><type>SelectValues</type><fields>
<field><name>code</name><rename>CODE</rename></field>
<field><name>ym</name><rename>MONTH_START</rename></field><select_unspecified>N</select_unspecified>
</fields></transform>
<transform><name>output</name><type>TextFileOutput</type>
<separator>,</separator><enclosure>"</enclosure><enclosure_forced>Y</enclosure_forced>
<header>Y</header><format>Unix</format><encoding>UTF-8</encoding>
<file><name>sample-output.csv</name><extention/><append>N</append><split>N</split></file>
<fields/></transform></pipeline>"#;

const FLOW: &str = r#"
<workflow><name>sample_workflow</name><actions>
<action><name>Start</name><type>SPECIAL</type><start>Y</start><repeat>N</repeat></action>
<action><name>ready</name><type>FILES_EXIST</type><fields><field><name>${PROJECT_HOME}/ready.flag</name></field></fields></action>
<action><name>convert</name><type>PIPELINE</type><filename>${PROJECT_HOME}/sample.hpl</filename>
<run_configuration>local</run_configuration><wait_until_finished>Y</wait_until_finished></action>
<action><name>done</name><type>SUCCESS</type></action>
<action><name>failed</name><type>ABORT</type><message>Conversion failed</message><loglevel>Error</loglevel></action>
</actions><hops>
<hop><from>Start</from><to>ready</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
<hop><from>ready</from><to>convert</to><enabled>Y</enabled><unconditional>N</unconditional><evaluation>Y</evaluation></hop>
<hop><from>ready</from><to>done</to><enabled>Y</enabled><unconditional>N</unconditional><evaluation>N</evaluation></hop>
<hop><from>convert</from><to>done</to><enabled>Y</enabled><unconditional>N</unconditional><evaluation>Y</evaluation></hop>
<hop><from>convert</from><to>failed</to><enabled>Y</enabled><unconditional>N</unconditional><evaluation>N</evaluation></hop>
</hops></workflow>"#;

fn cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn read_json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{error}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn invalid_workflow_hops_are_reported_without_writing_outputs() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("project-config.json"), "{}").unwrap();
    let invalid = FLOW.replace("<to>convert</to><enabled>Y</enabled><unconditional>N</unconditional><evaluation>Y</evaluation>", "<to>missing</to><enabled>Y</enabled><unconditional>N</unconditional><evaluation>Y</evaluation>");
    std::fs::write(dir.join("sample_workflow.hwf"), invalid).unwrap();
    std::fs::write(dir.join("sample.hpl"), SAMPLE).unwrap();
    let analysis = cli(dir, &["hop", "analyze", "--json", "."]);
    let analysis = read_json(&analysis);
    assert!(
        analysis.to_string().contains("unknown destination"),
        "{analysis}"
    );
    assert!(!dir.join("sample_workflow.hoppin.toml").exists());
    for args in [
        vec!["hop", "import", "--dry-run", "--json", "."],
        vec!["hop", "import", "--json", "."],
    ] {
        let output = cli(dir, &args);
        let report = read_json(&output);
        assert!(!output.status.success(), "{report}");
        assert!(
            report.to_string().contains("unknown destination"),
            "{report}"
        );
        assert!(!dir.join("sample_workflow.hoppin.toml").exists());
    }
}

#[test]
fn reviewed_year_policy_checks_dates_and_propagates_failures() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("project-config.json"), "{}").unwrap();
    std::fs::write(dir.join("ready.flag"), "").unwrap();
    std::fs::write(dir.join("sample_workflow.hwf"), FLOW).unwrap();
    // The reviewed source may contain unsupported Java calls. It is replaced
    // only because the user selected this exact row script and behavior.
    let script = "  var old = java.lang.System.currentTimeMillis();\n";
    let xml = r#"<pipeline><info><name>sample</name></info><order>
    <hop><from>source</from><to>check</to><enabled>Y</enabled></hop><hop><from>check</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>CSVInput</type><filename>input.csv</filename><header>Y</header><separator>,</separator><encoding>UTF-8</encoding>
      <fields><field><name>label</name><type>String</type></field><field><name>ymd</name><type>String</type></field></fields></transform>
    <transform><name>check</name><type>ScriptValueMod</type><jsScripts><jsScript><jsScript_type>0</jsScript_type><jsScript_script><![CDATA[SCRIPT]]></jsScript_script></jsScript></jsScripts><fields/></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>sample-output.csv</name><extention/></file></transform></pipeline>"#.replace("SCRIPT", script);
    std::fs::write(dir.join("sample.hpl"), &xml).unwrap();
    let hash: String = Sha256::digest(script.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let fingerprint = cli(
        dir,
        &[
            "hop",
            "script-fingerprint",
            "--step",
            "check",
            "--json",
            "sample.hpl",
        ],
    );
    assert!(
        fingerprint.status.success(),
        "{}",
        String::from_utf8_lossy(&fingerprint.stderr)
    );
    let fingerprint = read_json(&fingerprint);
    assert_eq!(fingerprint["script_sha256"], hash);
    assert!(!fingerprint.to_string().contains(script));
    let policy = serde_json::json!({"overrides":[{"pipeline":"sample.hpl","step":"check","script_sha256":hash,"field":"ymd","year":"${TARGET_YEAR}","footer_values":["合計"],"confirm_behavior_change":true}]});
    std::fs::write(dir.join("year-policy.json"), policy.to_string()).unwrap();
    let dry = cli(
        dir,
        &[
            "hop",
            "import",
            "--year-guard-policy",
            "year-policy.json",
            "--dry-run",
            "--json",
            ".",
        ],
    );
    let dry_json = read_json(&dry);
    assert!(dry.status.success(), "{dry_json}");
    assert!(dry_json.to_string().contains("selected strict year guard"));
    assert!(dry_json.to_string().contains("field `ymd`"));
    assert!(dry_json.to_string().contains("1 footer markers"));
    assert!(!dry_json.to_string().contains("合計"));
    assert!(!dry_json.to_string().contains(script));
    assert!(!dir.join("sample.hoppin.toml").exists());
    let imported = cli(
        dir,
        &[
            "hop",
            "import",
            "--year-guard-policy",
            "year-policy.json",
            "--json",
            ".",
        ],
    );
    assert!(imported.status.success(), "{}", read_json(&imported));
    let text = std::fs::read_to_string(dir.join("sample.hoppin.toml")).unwrap();
    assert!(
        text.contains("hop-year-guard") && text.contains("${TARGET_YEAR}"),
        "{text}"
    );
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .current_dir(dir)
            .args(["run", "--json", "sample_workflow.hoppin.toml"])
            .env("TARGET_YEAR", "2024")
            .output()
            .unwrap()
    };
    std::fs::write(
        dir.join("input.csv"),
        "label,ymd\n正常,2024/02/29\n前年,2023-12-31\n合計,\n",
    )
    .unwrap();
    let ok = run();
    assert!(ok.status.success(), "{}", read_json(&ok));
    let report = read_json(&ok);
    let convert = report["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["name"] == "convert")
        .unwrap();
    assert_eq!(convert["counts"]["excluded"], 2);
    assert_eq!(convert["counts"]["rejected"], 0);
    assert_eq!(
        std::fs::read_to_string(dir.join("sample-output.csv")).unwrap(),
        "label,ymd\n正常,2024/02/29\n"
    );
    let other_year = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .current_dir(dir)
        .args(["run", "--json", "sample_workflow.hoppin.toml"])
        .env("TARGET_YEAR", "2023")
        .output()
        .unwrap();
    assert!(other_year.status.success(), "{}", read_json(&other_year));
    assert_eq!(
        std::fs::read_to_string(dir.join("sample-output.csv")).unwrap(),
        "label,ymd\n前年,2023-12-31\n"
    );
    std::fs::write(dir.join("sample-output.csv"), "old\n").unwrap();
    let invalid_year = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .current_dir(dir)
        .args(["run", "--json", "sample_workflow.hoppin.toml"])
        .env("TARGET_YEAR", "2024x")
        .output()
        .unwrap();
    assert!(!invalid_year.status.success());
    assert_eq!(
        std::fs::read_to_string(dir.join("sample-output.csv")).unwrap(),
        "old\n"
    );
    for bad in [
        "明細,2024/02/30",
        "明細,",
        "別のフッター,",
        "合計,2024/02/30",
        "明細,2024/2/29",
    ] {
        std::fs::write(dir.join("sample-output.csv"), "old\n").unwrap();
        std::fs::write(
            dir.join("input.csv"),
            format!("label,ymd\n{}\n{bad}\n", "正常,2024/02/29\n".repeat(99)),
        )
        .unwrap();
        let failed = run();
        let report = read_json(&failed).to_string();
        assert!(!failed.status.success(), "{bad}: {report}");
        assert!(report.contains("failed"), "{report}");
        assert!(!report.contains("\"name\":\"done\""), "{report}");
        assert_eq!(
            std::fs::read_to_string(dir.join("sample-output.csv")).unwrap(),
            "old\n"
        );
    }
    std::fs::write(dir.join("sample-output.csv"), "old\n").unwrap();
    for empty in ["label,ymd\n", "label,ymd\n前年,2023-12-31\n合計,\n"] {
        std::fs::write(dir.join("input.csv"), empty).unwrap();
        assert!(!run().status.success());
        assert_eq!(
            std::fs::read_to_string(dir.join("sample-output.csv")).unwrap(),
            "old\n"
        );
    }
    // A changed script no longer matches the reviewed fingerprint; the
    // guarded project import must not rewrite any definitions.
    std::fs::write(
        dir.join("sample.hpl"),
        xml.replace("currentTimeMillis", "nanoTime"),
    )
    .unwrap();
    let before = std::fs::read_to_string(dir.join("sample.hoppin.toml")).unwrap();
    let changed = cli(
        dir,
        &[
            "hop",
            "import",
            "--force",
            "--year-guard-policy",
            "year-policy.json",
            "--json",
            ".",
        ],
    );
    assert!(!changed.status.success(), "{}", read_json(&changed));
    assert!(
        read_json(&changed)
            .to_string()
            .contains("fingerprint does not match")
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("sample.hoppin.toml")).unwrap(),
        before
    );
}

#[test]
fn year_policy_and_fallback_policy_import_together_and_stop_when_both_fail() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let script = "var t = java.lang.System.currentTimeMillis();";
    let primary = r#"<pipeline><info><name>primary</name></info><order>
    <hop><from>input</from><to>check</to><enabled>Y</enabled></hop><hop><from>check</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>CSVInput</type><filename>primary.csv</filename><header>Y</header><separator>,</separator><encoding>UTF-8</encoding><fields><field><name>ymd</name><type>String</type></field></fields></transform>
    <transform><name>check</name><type>ScriptValueMod</type><jsScripts><jsScript><jsScript_type>0</jsScript_type><jsScript_script><![CDATA[SCRIPT]]></jsScript_script></jsScript></jsScripts><fields/></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>s3://example-bucket/old.csv</name><extention/></file></transform></pipeline>"#.replace("SCRIPT", script);
    let fallback = r#"<pipeline><info><name>fallback</name></info><order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>CSVInput</type><filename>fallback.csv</filename><header>Y</header><separator>,</separator><encoding>UTF-8</encoding><fields><field><name>ymd</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>s3://example-bucket/old.csv</name><extention/></file></transform></pipeline>"#;
    std::fs::write(dir.join("primary.hpl"), primary).unwrap();
    std::fs::write(dir.join("fallback.hpl"), fallback).unwrap();
    std::fs::write(dir.join("copy.hpl"), r#"<pipeline><info><name>copy</name></info><order><hop><from>trigger</from><to>sql</to><enabled>Y</enabled></hop></order>
    <transform><name>trigger</name><type>RowGenerator</type><fields/><limit>1</limit></transform>
    <transform><name>sql</name><type>ExecSQL</type><connection>DEMO</connection><sql>COPY INTO T FROM 's3://example-bucket/old.csv'</sql><execute_each_row>N</execute_each_row><single_statement>Y</single_statement><replace_variables>Y</replace_variables></transform></pipeline>"#).unwrap();
    std::fs::write(dir.join("main.hwf"), r#"<workflow><name>main</name><actions>
    <action><name>Start</name><type>SPECIAL</type><start>Y</start></action>
    <action><name>primary</name><type>PIPELINE</type><filename>primary.hpl</filename><wait_until_finished>Y</wait_until_finished></action>
    <action><name>fallback</name><type>PIPELINE</type><filename>fallback.hpl</filename><wait_until_finished>Y</wait_until_finished></action>
    <action><name>copy</name><type>PIPELINE</type><filename>copy.hpl</filename><wait_until_finished>Y</wait_until_finished></action>
    <action><name>failed</name><type>ABORT</type></action></actions><hops>
    <hop><from>Start</from><to>primary</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
    <hop><from>primary</from><to>copy</to><enabled>Y</enabled><evaluation>Y</evaluation></hop><hop><from>primary</from><to>fallback</to><enabled>Y</enabled><evaluation>N</evaluation></hop>
    <hop><from>fallback</from><to>copy</to><enabled>Y</enabled><evaluation>Y</evaluation></hop><hop><from>fallback</from><to>failed</to><enabled>Y</enabled><evaluation>N</evaluation></hop></hops></workflow>"#).unwrap();
    std::fs::write(
        dir.join("env.json"),
        r#"{"variables":[{"name":"DEMO_URL","value":"snowflake://"}]}"#,
    )
    .unwrap();
    std::fs::write(dir.join("fallback-policy.json"), r#"{"pairs":[{"workflow":"main.hwf","primary":"primary","fallback":"fallback","primary_pipeline":"primary.hpl","fallback_pipeline":"fallback.hpl","sql_action":"copy","sql_pipeline":"copy.hpl","published_uri":"s3://example-bucket/runs/${HOPPIN_WORKFLOW_RUN_ID}/data.csv"}]}"#).unwrap();
    let hash: String = Sha256::digest(script.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let year = serde_json::json!({"overrides":[{"pipeline":"primary.hpl","step":"check","script_sha256":hash,"field":"ymd","year":"2024","confirm_behavior_change":true}]});
    std::fs::write(dir.join("year-policy.json"), year.to_string()).unwrap();
    let digest = |text: &str| -> String {
        Sha256::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let files = serde_json::json!({"inputs":[
        {"pipeline":"primary.hpl","step":"input","files":{"primary.csv":{"rows":1,"sha256":digest("ymd\n2024/02/30\n")}}},
        {"pipeline":"fallback.hpl","step":"input","files":{"fallback.csv":{"rows":1,"sha256":digest("ymd\n2024/02/29\n")}}}
    ]});
    std::fs::write(dir.join("csv-manifest.json"), files.to_string()).unwrap();
    let args = [
        "hop",
        "import",
        "--year-guard-policy",
        "year-policy.json",
        "--fallback-policy",
        "fallback-policy.json",
        "--csv-manifest",
        "csv-manifest.json",
        "--env",
        "env.json",
        "--json",
        ".",
    ];
    let imported = cli(dir, &args);
    assert!(imported.status.success(), "{}", read_json(&imported));
    assert!(read_json(&imported).to_string().contains("verify SHA-256"));
    assert!(
        std::fs::read_to_string(dir.join("primary.hoppin.toml"))
            .unwrap()
            .contains("hop-year-guard")
    );
    std::fs::write(dir.join("primary.csv"), "ymd\n2024/02/30\n").unwrap();
    std::fs::write(dir.join("fallback.csv"), "ymd\n").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .current_dir(dir)
        .args(["run", "--json", "main.hoppin.toml"])
        .env("AWS_ENDPOINT_URL", "http://127.0.0.1:0")
        .env("AWS_ACCESS_KEY_ID", "test")
        .env("AWS_SECRET_ACCESS_KEY", "test")
        .env("AWS_REGION", "us-east-1")
        .output()
        .unwrap();
    let report = read_json(&result).to_string();
    assert!(!result.status.success(), "{report}");
    assert!(
        report.contains("primary") && report.contains("fallback") && report.contains("failed"),
        "{report}"
    );
    assert!(
        !report.contains("__hoppin_publish_0_primary")
            && !report.contains("__hoppin_publish_0_fallback"),
        "{report}"
    );

    // A valid fallback may publish once after the primary date error.
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let receiver = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream
                        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                        .unwrap();
                    let mut request = Vec::new();
                    let mut buffer = [0u8; 4096];
                    loop {
                        let n = stream.read(&mut buffer).unwrap();
                        if n == 0 {
                            break;
                        }
                        request.extend_from_slice(&buffer[..n]);
                        if let Some(end) =
                            request.windows(4).position(|window| window == b"\r\n\r\n")
                        {
                            let headers = String::from_utf8_lossy(&request[..end]);
                            let len = headers
                                .lines()
                                .find_map(|line| {
                                    let (name, value) = line.split_once(':')?;
                                    name.eq_ignore_ascii_case("content-length")
                                        .then(|| value.trim().parse::<usize>().ok())
                                        .flatten()
                                })
                                .unwrap_or(0);
                            if request.len() >= end + 4 + len {
                                break;
                            }
                        }
                    }
                    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nETag: \"test\"\r\nConnection: close\r\n\r\n").unwrap();
                    return String::from_utf8(request).unwrap();
                }
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
                Err(error) => panic!("fallback S3 mock did not receive a request: {error}"),
            }
        }
    });
    std::fs::write(dir.join("fallback.csv"), "ymd\n2024/02/29\n").unwrap();
    let fallback_run = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .current_dir(dir)
        .args(["run", "--json", "main.hoppin.toml"])
        .env("AWS_ENDPOINT_URL", endpoint)
        .env_remove("AWS_ENDPOINT_URL_S3")
        .env("AWS_ACCESS_KEY_ID", "test")
        .env("AWS_SECRET_ACCESS_KEY", "test")
        .env("AWS_REGION", "us-east-1")
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("no_proxy", "127.0.0.1,localhost")
        .env_remove("HOPPIN_SNOWFLAKE_ACCOUNT")
        .env_remove("HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH")
        .env_remove("HOPPIN_SNOWFLAKE_OAUTH_TOKEN")
        .env_remove("HOPPIN_SNOWFLAKE_PASSWORD")
        .output()
        .unwrap();
    let request = receiver.join().unwrap();
    let fallback_report = read_json(&fallback_run);
    let text = fallback_report.to_string();
    assert!(
        request.starts_with("PUT /example-bucket/runs/") && request.contains("2024/02/29"),
        "{request}"
    );
    assert!(
        text.contains("__hoppin_publish_0_fallback") && text.contains("copy"),
        "{text}"
    );
    assert!(!text.contains("__hoppin_publish_0_primary"), "{text}");
    if let Some(id) = fallback_report["run_id"].as_str() {
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join("hoppin-fallback").join(id));
    }
}

#[test]
fn ordered_row_status_failure_stops_parent_workflow_and_preserves_output() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("project-config.json"), "{}").unwrap();
    std::fs::write(dir.join("ready.flag"), "").unwrap();
    std::fs::write(dir.join("sample_workflow.hwf"), FLOW).unwrap();
    std::fs::write(dir.join("sample.hpl"), r#"<pipeline><info><name>sample</name></info><order>
    <hop><from>source</from><to>check</to><enabled>Y</enabled></hop>
    <hop><from>check</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>CSVInput</type><filename>input.csv</filename><header>Y</header><separator>,</separator><encoding>UTF-8</encoding>
      <fields><field><name>ym</name><type>String</type></field><field><name>code</name><type>String</type></field></fields></transform>
    <transform><name>check</name><type>ScriptValueMod</type><jsScripts><jsScript><jsScript_type>0</jsScript_type><jsScript_script><![CDATA[
      var i = rowMeta.indexOfValue('ym');
      if (row[i] == null || row[i] == '') pipeline_Status = ERROR_PIPELINE;
      else if (row[i] == 'footer') pipeline_Status = SKIP_PIPELINE;
      else pipeline_Status = CONTINUE_PIPELINE;
    ]]></jsScript_script></jsScript></jsScripts><fields/></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
      <file><name>sample-output.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    let imported = cli(dir, &["hop", "import", "--guard-csv", "--json", "."]);
    assert!(imported.status.success(), "{}", read_json(&imported));
    let good = format!("ym,code\n{}footer,last\n", "2024/02/29,00123\n".repeat(99));
    std::fs::write(dir.join("input.csv"), &good).unwrap();
    let passed = cli(dir, &["run", "--json", "sample_workflow.hoppin.toml"]);
    assert!(passed.status.success(), "{}", read_json(&passed));
    assert!(read_json(&passed).to_string().contains("done"));
    std::fs::write(dir.join("sample-output.csv"), "old\n").unwrap();
    std::fs::write(dir.join("input.csv"), format!("{good},bad\n")).unwrap();
    let failed = cli(dir, &["run", "--json", "sample_workflow.hoppin.toml"]);
    assert!(!failed.status.success(), "{}", read_json(&failed));
    let report = read_json(&failed).to_string();
    assert!(report.contains("failed"), "{report}");
    assert!(!report.contains("\"name\":\"done\""), "{report}");
    assert_eq!(
        std::fs::read_to_string(dir.join("sample-output.csv")).unwrap(),
        "old\n"
    );
}

#[test]
fn appendix_imports_and_runs_both_selection_modes_and_workflow_outcomes() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("project-config.json"), "{}").unwrap();
    std::fs::write(dir.join("sample.hpl"), SAMPLE).unwrap();
    let workflow = FLOW.replace("</actions>", r#"
        <action><name>unconnected</name><type>FILES_EXIST</type><filename>unused</filename></action>
        <action><name>must not run</name><type>ABORT</type></action>
        </actions>"#).replace("</hops>", r#"
        <hop><from>unconnected</from><to>must not run</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
        </hops>"#);
    std::fs::write(dir.join("sample_workflow.hwf"), workflow).unwrap();
    // This independent definition has no callers and must still be imported.
    let standalone = SAMPLE.replace("<name>sample</name>", "<name>単独 実行</name>");
    std::fs::write(dir.join("単独 実行.hpl"), standalone).unwrap();
    let dry = cli(dir, &["hop", "import", "--dry-run", "--json", "."]);
    assert!(dry.status.success(), "{}", read_json(&dry));
    assert_eq!(read_json(&dry)["dry_run"], true);
    assert!(!dir.join("sample.hoppin.toml").exists());
    let import = cli(dir, &["hop", "import", "--json", "."]);
    let result = read_json(&import);
    assert!(import.status.success(), "{result}");
    assert_eq!(result["files"].as_array().unwrap().len(), 3, "{result}");
    assert!(dir.join("単独 実行.hoppin.toml").exists());
    assert!(!dir.join("sample-output.csv").exists());

    let run = || cli(dir, &["run", "--json", "sample_workflow.hoppin.toml"]);
    let missing = run();
    assert!(missing.status.success(), "{}", read_json(&missing));
    assert_eq!(read_json(&missing)["actions"].as_array().unwrap().len(), 2);
    assert!(!dir.join("sample-output.csv").exists());

    std::fs::write(dir.join("ready.flag"), "").unwrap();
    for keep in [false, true] {
        if keep {
            let source = SAMPLE.replace("<select_unspecified>N", "<select_unspecified>Y");
            std::fs::write(dir.join("sample.hpl"), source).unwrap();
            let import = cli(dir, &["hop", "import", "--force", "sample.hpl"]);
            assert!(import.status.success(), "{import:?}");
        }
        let success = run();
        let report = read_json(&success);
        assert!(success.status.success(), "{report}");
        assert_eq!(report["actions"][1]["name"], "convert");
        assert_eq!(report["actions"][2]["name"], "done");
        let csv = std::fs::read_to_string(dir.join("sample-output.csv")).unwrap();
        let expected = if keep {
            "\"CODE\",\"MONTH_START\",\"memo\"\n\"00123\",\"2026/04/01\",\"test\"\n"
        } else {
            "\"CODE\",\"MONTH_START\"\n\"00123\",\"2026/04/01\"\n"
        };
        assert_eq!(csv, expected);
    }

    std::fs::write(dir.join("sample.hoppin.toml"), "invalid").unwrap();
    let failed = run();
    let report = read_json(&failed);
    assert!(!failed.status.success());
    assert_eq!(report["actions"][1]["name"], "convert");
    assert_eq!(report["actions"][1]["ok"], false);
    assert_eq!(report["actions"][2]["name"], "failed");
}

#[test]
fn duplicate_enabled_hops_are_in_analysis_and_block_import() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("sample.hpl"), SAMPLE).unwrap();
    let duplicate = FLOW.replace(
        "</hops>",
        "<hop><from>ready</from><to>convert</to><enabled>Y</enabled><evaluation>Y</evaluation></hop></hops>",
    );
    std::fs::write(dir.join("sample_workflow.hwf"), duplicate).unwrap();
    let analysis = cli(dir, &["hop", "analyze", "--json", "."]);
    let analysis = read_json(&analysis).to_string();
    assert!(analysis.contains("hops 2 and 6 overlap"), "{analysis}");
    let import = cli(dir, &["hop", "import", "--json", "."]);
    assert!(!import.status.success());
    let report = read_json(&import);
    assert!(
        report.to_string().contains("hops 2 and 6 overlap"),
        "{report}"
    );
    assert!(!dir.join("sample_workflow.hoppin.toml").exists());
    assert!(dir.join("sample.hoppin.toml").exists());
}

#[cfg(unix)]
#[test]
fn hop_external_program_preserves_empty_arguments_and_working_directory() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("project-config.json"), "{}").unwrap();
    let executable = dir.join("確認 プログラム");
    std::fs::write(&executable, "#!/bin/sh\n[ \"$#\" -eq 3 ] && [ \"$1\" = '  店舗 A  ' ] && [ -z \"$2\" ] && [ \"$3\" = 'a\"b' ] && [ -e ./ready.flag ]\n").unwrap();
    std::fs::set_permissions(executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(dir.join("ready.flag"), "").unwrap();
    let wf = r#"<workflow><name>shell</name><actions>
<action><name>start</name><type>SPECIAL</type><start>Y</start></action>
<action><name>check</name><type>SHELL</type><filename>${PROJECT_HOME}/確認 プログラム</filename>
<work_directory>${PROJECT_HOME}</work_directory>
<arguments><argument>  店舗 A  </argument><argument/><argument>a"b</argument></arguments>
</action></actions><hops><hop><from>start</from><to>check</to><enabled>Y</enabled><unconditional>Y</unconditional></hop></hops></workflow>"#;
    std::fs::write(dir.join("shell.hwf"), wf).unwrap();
    let import = cli(dir, &["hop", "import", "shell.hwf"]);
    assert!(import.status.success(), "{import:?}");
    let run = cli(dir, &["run", "--json", "shell.hoppin.toml"]);
    assert!(run.status.success(), "{}", read_json(&run));
    std::fs::remove_file(dir.join("ready.flag")).unwrap();
    let run = cli(dir, &["run", "--json", "shell.hoppin.toml"]);
    assert!(!run.status.success());
}

#[test]
fn rest_import_keeps_timeout_and_result_names_without_expanding_webhook() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let xml = r#"<pipeline><info><name>notification</name></info><order>
 <hop><from>row</from><to>send</to><enabled>Y</enabled></hop></order>
 <transform><name>row</name><type>RowGenerator</type><limit>1</limit><fields>
 <field><name>payload</name><type>String</type><nullif>{}</nullif></field>
 </fields></transform>
 <transform><name>send</name><type>Rest</type><url>${WEBHOOK_URL}</url>
 <method>POST</method><bodyField>payload</bodyField><applicationType>JSON</applicationType>
 <connectionTimeout>10000</connectionTimeout><readTimeout>10000</readTimeout>
 <result><fieldname>response</fieldname><code>status</code><response_time>elapsed</response_time></result>
 </transform></pipeline>"#;
    std::fs::write(dir.join("notification.hpl"), xml).unwrap();
    std::fs::write(
        dir.join("env.json"),
        r#"{"variables":[{"name":"WEBHOOK_URL","value":"https://example.invalid/private-path"}]}"#,
    )
    .unwrap();
    let out = cli(
        dir,
        &[
            "hop",
            "import",
            "--json",
            "--env",
            "env.json",
            "notification.hpl",
        ],
    );
    assert!(out.status.success(), "{}", read_json(&out));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("private-path"));
    let def = std::fs::read_to_string(dir.join("notification.hoppin.toml")).unwrap();
    assert!(!def.contains("private-path"));
    for expected in [
        "connect-timeout-ms = 10000",
        "read-timeout-ms = 10000",
        "no-retry = true",
        "hide-endpoint = true",
        "result = \"response\"",
        "status = \"status\"",
        "time = \"elapsed\"",
    ] {
        assert!(def.contains(expected), "{def}");
    }
}

#[test]
fn sql_import_preserves_script_and_supports_explicit_snowflake_connection() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let script = "EXECUTE IMMEDIATE $$ BEGIN RETURN '${YYYYMM}; $1'; END; $$";
    let source = format!(
        r#"<pipeline><info><name>execute_once</name></info><order>
 <hop><from>trigger</from><to>sql</to><enabled>Y</enabled></hop></order>
 <transform><name>trigger</name><type>RowGenerator</type><fields/><limit>1</limit></transform>
 <transform><name>sql</name><type>ExecSQL</type><connection>DEMO</connection>
 <sql><![CDATA[{script}]]></sql><execute_each_row>N</execute_each_row>
 <single_statement>N</single_statement><variable_substitution>Y</variable_substitution>
 </transform></pipeline>"#
    );
    std::fs::write(dir.join("sql.hpl"), source).unwrap();
    std::fs::write(
        dir.join("env.json"),
        r#"{"variables":[{"name":"DEMO_URL","value":"snowflake://"}]}"#,
    )
    .unwrap();
    let result = cli(
        dir,
        &["hop", "import", "--json", "--env", "env.json", "sql.hpl"],
    );
    assert!(result.status.success(), "{}", read_json(&result));
    let text = std::fs::read_to_string(dir.join("sql.hoppin.toml")).unwrap();
    assert!(text.contains(script), "{text}");
    assert!(text.contains("DEMO_URL = \"snowflake://\""), "{text}");
    assert!(!text.contains("literal-sql = true"), "{text}");
    assert!(!text.contains("single-statement = true"), "{text}");
    assert_eq!(text.matches("type = \"db-query\"").count(), 1);
}

#[test]
fn text_file_input_keeps_data_between_headers_and_footers() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(
        dir.join("input.csv"),
        "\u{feff}Report title\r\nid;value\r\n1;\"first\r\nsecond\"\r\n2;last\r\ntotal;2\r\nEnd of report\r\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("report.hpl"),
        r#"
<pipeline><info><name>report</name></info>
<order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order>
<transform><name>input</name><type>TextFileInput2</type>
<file_type>CSV</file_type><separator>;</separator><enclosure>"</enclosure><encoding>UTF-8</encoding>
<header>Y</header><nr_headerlines>2</nr_headerlines><footer>Y</footer><nr_footerlines>2</nr_footerlines>
<file><name>input.csv</name></file><fields><field><name>id</name><type>String</type></field><field><name>value</name><type>String</type></field></fields></transform>
<transform><name>output</name><type>TextFileOutput</type>
<separator>,</separator><enclosure>"</enclosure><header>Y</header><format>Unix</format>
<file><name>output.csv</name><extention/><append>N</append><split>N</split></file>
<fields/></transform></pipeline>"#,
    )
    .unwrap();

    let import = cli(dir, &["hop", "import", "report.hpl"]);
    assert!(import.status.success(), "{import:?}");
    let run = cli(dir, &["run", "report.hoppin.toml"]);
    assert!(run.status.success(), "{run:?}");
    let actual = std::fs::read_to_string(dir.join("output.csv"))
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(actual, "id,value\n1,\"first\nsecond\"\n2,last\n");
}

#[test]
fn text_input_unsupported_filter_blocks_dry_run_without_writing() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("output.csv"), "old-data\n").unwrap();
    std::fs::write(dir.join("input.hpl"), r#"<pipeline><info><name>check</name></info>
      <order><hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>TextFileInput2</type><separator>,</separator><header>Y</header>
        <file><name>unavailable.csv</name><file_required>Y</file_required></file>
        <filters><filter><filter_string>secret-filter</filter_string></filter></filters>
        <fields><field><name>code</name><type>String</type></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
        <file><name>output.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    let result = cli(dir, &["hop", "import", "--dry-run", "--json", "input.hpl"]);
    assert!(!result.status.success());
    let text = String::from_utf8_lossy(&result.stdout);
    assert!(
        text.contains("not_imported") && text.contains("filters"),
        "{text}"
    );
    assert!(!text.contains("secret-filter"));
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old-data\n"
    );
    assert!(!dir.join("input.hoppin.toml").exists());
}

#[test]
fn guarded_multifile_input_requires_each_file_to_have_a_data_row() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir(dir.join("arrivals")).unwrap();
    std::fs::write(dir.join("arrivals/a.csv"), "code\n00123\n").unwrap();
    std::fs::write(dir.join("arrivals/b.csv"), "code\n").unwrap();
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    std::fs::write(dir.join("input.hpl"), r#"<pipeline><info><name>check</name></info><order>
    <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>TextFileInput2</type><separator>,</separator><header>Y</header><encoding>UTF-8</encoding>
    <file><name>arrivals</name><filemask>.*\.csv</filemask><file_required>Y</file_required></file>
    <fields><field><name>code</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
    <file><name>output.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    let dry = cli(
        dir,
        &[
            "hop",
            "import",
            "--guard-csv",
            "--dry-run",
            "--json",
            "input.hpl",
        ],
    );
    assert!(dry.status.success(), "{:?}", read_json(&dry));
    assert!(read_json(&dry).to_string().contains("per input CSV file"));
    assert!(!dir.join("input.hoppin.toml").exists());
    let imported = cli(dir, &["hop", "import", "--guard-csv", "input.hpl"]);
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    assert!(
        std::fs::read_to_string(dir.join("input.hoppin.toml"))
            .unwrap()
            .contains("min-file-rows = 1")
    );
    for contents in ["code\n", ""] {
        std::fs::write(dir.join("arrivals/b.csv"), contents).unwrap();
        let failed = cli(dir, &["run", "input.hoppin.toml"]);
        assert!(
            !failed.status.success(),
            "{}",
            String::from_utf8_lossy(&failed.stdout)
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("output.csv")).unwrap(),
            "old\n"
        );
    }
    std::fs::write(dir.join("arrivals/b.csv"), "code\n00456\n").unwrap();
    let success = cli(dir, &["run", "input.hoppin.toml"]);
    assert!(
        success.status.success(),
        "{}",
        String::from_utf8_lossy(&success.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "code\n00123\n00456\n"
    );
}

#[test]
fn manifest_import_checks_file_set_and_each_exact_count_before_publication() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir(dir.join("arrivals")).unwrap();
    std::fs::write(dir.join("project-config.json"), "{}").unwrap();
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    std::fs::write(dir.join("input.hpl"), r#"<pipeline><info><name>check</name></info><order>
    <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>TextFileInput2</type><separator>,</separator><header>Y</header><encoding>UTF-8</encoding>
    <file><name>arrivals</name><filemask>.*\.csv</filemask><file_required>Y</file_required></file>
    <fields><field><name>code</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
    <file><name>output.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    std::fs::write(
        dir.join("manifest.json"),
        r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a.csv":1,"b.csv":2}}]}"#,
    )
    .unwrap();
    let dry = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--dry-run",
            "--json",
            ".",
        ],
    );
    assert!(dry.status.success(), "{}", read_json(&dry));
    assert!(
        read_json(&dry)
            .to_string()
            .contains("exact input row counts")
    );
    assert!(!dir.join("input.hoppin.toml").exists());
    let imported = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--json",
            ".",
        ],
    );
    assert!(imported.status.success(), "{}", read_json(&imported));
    assert!(
        std::fs::read_to_string(dir.join("input.hoppin.toml"))
            .unwrap()
            .contains("expected-files")
    );
    let a = dir.join("arrivals/a.csv");
    let b = dir.join("arrivals/b.csv");
    let extra = dir.join("arrivals/c.csv");
    std::fs::write(&a, "code\n00123\n").unwrap();
    for (a_text, b_text, extra_text) in [
        ("code\n00123\n", None, None),
        ("code\n00123\n", Some("code\n"), None),
        ("code\n00123\n", Some(""), None),
        ("code\n00123\n", Some("code\n1\n"), None),
        ("code\n1\n2\n", Some("code\n3\n"), None), // same total, wrong file counts
        ("code\n00123\n", Some("code\n1\n2\n3\n"), None),
        ("code\n00123\n", Some("code\n1\n2\n"), Some("code\n3\n")),
        ("code\n00123\n", Some("code\n1\n2,extra\n"), None),
    ] {
        std::fs::write(&a, a_text).unwrap();
        if let Some(text) = b_text {
            std::fs::write(&b, text).unwrap();
        } else {
            let _ = std::fs::remove_file(&b);
        }
        if let Some(text) = extra_text {
            std::fs::write(&extra, text).unwrap();
        } else {
            let _ = std::fs::remove_file(&extra);
        }
        let failed = cli(dir, &["run", "input.hoppin.toml"]);
        assert!(
            !failed.status.success(),
            "{}",
            String::from_utf8_lossy(&failed.stdout)
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("output.csv")).unwrap(),
            "old\n"
        );
    }
    std::fs::write(&a, "code\n00123\n").unwrap();
    std::fs::write(&b, "code\n00456\n00789\n").unwrap();
    let ok = cli(dir, &["run", "input.hoppin.toml"]);
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "code\n00123\n00456\n00789\n"
    );
    let source = std::fs::read_to_string(dir.join("input.hpl"))
        .unwrap()
        .replace(
            "<name>arrivals</name>",
            "<name>s3://example-bucket/arrivals</name>",
        );
    std::fs::write(dir.join("input.hpl"), source).unwrap();
    let remote = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--dry-run",
            "--json",
            ".",
        ],
    );
    assert!(!remote.status.success(), "{}", read_json(&remote));
    assert!(read_json(&remote).to_string().contains("local inputs only"));
}

#[test]
fn manifest_policy_rejects_invalid_targets_and_counts_without_writing() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("input.hpl"), SAMPLE).unwrap();
    for spec in [
        r#"{"inputs":[]}"#,
        r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a.csv":1,"a.csv":2}}]}"#,
        r#"{"inputs":[{"pipeline":"missing.hpl","step":"source","files":{"a.csv":1}}]}"#,
        r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{}}]}"#,
        r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a.csv":0}}]}"#,
        r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"../a.csv":1}}]}"#,
        r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a.csv":1}}]}"#,
    ] {
        std::fs::write(dir.join("manifest.json"), spec).unwrap();
        let failed = cli(
            dir,
            &[
                "hop",
                "import",
                "--csv-manifest",
                "manifest.json",
                "--json",
                ".",
            ],
        );
        assert!(!failed.status.success(), "{}", read_json(&failed));
        assert!(!dir.join("input.hoppin.toml").exists());
    }
}

#[test]
fn manifest_expands_file_names_and_rejects_stale_files_before_output() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir(dir.join("arrivals")).unwrap();
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    std::fs::write(dir.join("arrivals/a_202612.csv"), "code\n00123\n").unwrap();
    std::fs::write(dir.join("input.hpl"), r#"<pipeline><info><name>check</name></info><order>
    <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>TextFileInput2</type><separator>,</separator><header>Y</header><encoding>UTF-8</encoding>
    <file><name>arrivals</name><filemask>.*\.csv</filemask><file_required>Y</file_required></file>
    <fields><field><name>code</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
    <file><name>output.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    std::fs::write(dir.join("manifest.json"), r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a_${BATCH}.csv":1},"modified_after_unix":"${CUTOFF}"}]}"#).unwrap();
    let imported = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--json",
            ".",
        ],
    );
    assert!(imported.status.success(), "{}", read_json(&imported));
    for args in [
        vec!["--param", "BATCH=202612", "--param", "CUTOFF=4102444800"],
        vec!["--param", "BATCH=202612", "--param", "CUTOFF=bad"],
        vec!["--param", "BATCH=../bad", "--param", "CUTOFF=1"],
        vec!["--param", "BATCH=202611", "--param", "CUTOFF=1"],
        vec!["--param", "BATCH=202612"],
    ] {
        let mut command = vec!["run"];
        command.extend(args);
        command.push("input.hoppin.toml");
        let failed = cli(dir, &command);
        assert!(
            !failed.status.success(),
            "{}",
            String::from_utf8_lossy(&failed.stdout)
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("output.csv")).unwrap(),
            "old\n"
        );
    }
    let ok = cli(
        dir,
        &[
            "run",
            "--param",
            "BATCH=202612",
            "--param",
            "CUTOFF=1",
            "input.hoppin.toml",
        ],
    );
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "code\n00123\n"
    );
}

#[test]
fn exact_file_set_rejects_recursive_duplicate_names_and_empty_files() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir_all(dir.join("inputs/one")).unwrap();
    std::fs::create_dir_all(dir.join("inputs/two")).unwrap();
    std::fs::write(dir.join("inputs/one/a.csv"), "code\n1\n").unwrap();
    std::fs::write(dir.join("inputs/two/a.csv"), "code\n2\n").unwrap();
    std::fs::write(dir.join("out.csv"), "old\n").unwrap();
    let pipeline = r#"name = "manifest"
fail-on-rejected = true
[[steps]]
name = "input"
type = "csv-input"
file = "inputs/**/*.csv"
header = true
expected-files = { "a.csv" = 1 }
[[steps]]
name = "output"
type = "csv-output"
file = "out.csv"
min-rows = 1
"#;
    std::fs::write(dir.join("run.toml"), pipeline).unwrap();
    let duplicate = cli(dir, &["run", "run.toml"]);
    assert!(!duplicate.status.success());
    assert!(String::from_utf8_lossy(&duplicate.stderr).contains("duplicate basenames"));
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "old\n"
    );
    std::fs::remove_file(dir.join("inputs/two/a.csv")).unwrap();
    std::fs::write(dir.join("inputs/one/a.csv"), "").unwrap();
    let empty = cli(dir, &["run", "run.toml"]);
    assert!(!empty.status.success());
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "old\n"
    );
}

#[test]
fn manifest_does_not_silently_skip_an_excluded_project_directory() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir(dir.join(".archive")).unwrap();
    std::fs::write(dir.join("other.hpl"), SAMPLE).unwrap();
    std::fs::write(dir.join(".archive/input.hpl"), r#"<pipeline><info><name>hidden</name></info><transform><name>source</name><type>TextFileInput2</type></transform></pipeline>"#).unwrap();
    std::fs::write(
        dir.join("manifest.json"),
        r#"{"inputs":[{"pipeline":".archive/input.hpl","step":"source","files":{"a.csv":1}}]}"#,
    )
    .unwrap();
    let failed = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--json",
            ".",
        ],
    );
    assert!(!failed.status.success(), "{}", read_json(&failed));
    assert!(read_json(&failed).to_string().contains("not selected"));
    assert!(!dir.join("other.hoppin.toml").exists());
}

#[test]
fn manifest_verified_bytes_block_same_count_changes_and_preserve_output() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("input.hpl"), r#"<pipeline><info><name>check</name></info><order>
    <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>TextFileInput2</type><separator>,</separator><header>Y</header><encoding>UTF-8</encoding>
    <file><name>input.csv</name><file_required>Y</file_required></file>
    <fields><field><name>code</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
    <file><name>output.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    // Exceeds the reader's detection sample, so integrity errors also occur
    // after rows have entered the deferred output.
    let contents = format!("code\n{}", "00123456789\n".repeat(10000));
    let hash: String = Sha256::digest(contents.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    std::fs::write(dir.join("input.csv"), &contents).unwrap();
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    let policy = serde_json::json!({"inputs":[{"pipeline":"input.hpl","step":"source","files":{"input.csv":{"rows":10000,"sha256":"${DIGEST}","bytes":contents.len()}}}]});
    std::fs::write(dir.join("manifest.json"), policy.to_string()).unwrap();
    let dry = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--dry-run",
            "--json",
            ".",
        ],
    );
    assert!(dry.status.success(), "{}", read_json(&dry));
    assert!(read_json(&dry).to_string().contains("verify SHA-256"));
    let imported = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--json",
            ".",
        ],
    );
    assert!(imported.status.success(), "{}", read_json(&imported));
    let toml = std::fs::read_to_string(dir.join("input.hoppin.toml")).unwrap();
    assert!(
        toml.contains("expected-sha256") && toml.contains("expected-bytes"),
        "{toml}"
    );
    let run = |digest: &str| {
        cli(
            dir,
            &[
                "run",
                "--param",
                &format!("DIGEST={digest}"),
                "input.hoppin.toml",
            ],
        )
    };
    let wrong = run(&"0".repeat(64));
    assert!(
        !wrong.status.success(),
        "{}",
        String::from_utf8_lossy(&wrong.stdout)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old\n"
    );
    std::fs::write(
        dir.join("input.csv"),
        contents.replacen("00123456789", "90123456789", 1),
    )
    .unwrap();
    let changed = run(&hash);
    assert!(
        !changed.status.success(),
        "{}",
        String::from_utf8_lossy(&changed.stdout)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old\n"
    );
    std::fs::write(dir.join("input.csv"), &contents).unwrap();
    let invalid = run("not-a-digest");
    assert!(!invalid.status.success());
    assert!(!String::from_utf8_lossy(&invalid.stderr).contains("not-a-digest"));
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old\n"
    );
    let ok = run(&hash.to_uppercase());
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        contents
    );
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    let bad_size = toml.replace(
        &format!("\"input.csv\" = {}", contents.len()),
        &format!("\"input.csv\" = {}", contents.len() + 1),
    );
    assert_ne!(toml, bad_size);
    std::fs::write(dir.join("input.hoppin.toml"), bad_size).unwrap();
    let mismatch = run(&hash);
    assert!(!mismatch.status.success());
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old\n"
    );
}

#[test]
fn verified_manifest_rejects_late_second_file_mismatch_and_gzip() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir(dir.join("arrivals")).unwrap();
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    let a = "code\n00001\n";
    let b = format!("code\n{}", "00123456789\n".repeat(10000));
    let hash = |bytes: &[u8]| -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|n| format!("{n:02x}"))
            .collect()
    };
    std::fs::write(dir.join("arrivals/a.csv"), a).unwrap();
    std::fs::write(
        dir.join("arrivals/b.csv"),
        b.replacen("00123456789", "90123456789", 1),
    )
    .unwrap();
    let toml = format!(
        r#"name = "manifest"
fail-on-rejected = true
[[steps]]
name = "input"
type = "csv-input"
file = "arrivals/*.csv"
header = true
expected-files = {{ "a.csv" = 1, "b.csv" = 10000 }}
expected-sha256 = {{ "a.csv" = "{}", "b.csv" = "{}" }}
[[steps]]
name = "output"
type = "csv-output"
file = "output.csv"
min-rows = 1
"#,
        hash(a.as_bytes()),
        hash(b.as_bytes())
    );
    std::fs::write(dir.join("run.toml"), &toml).unwrap();
    let mismatch = cli(dir, &["run", "run.toml"]);
    assert!(!mismatch.status.success());
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old\n"
    );
    // Content verification rejects compressed input rather than interpreting
    // the expected hash as a hash of decompressed bytes.
    std::fs::remove_file(dir.join("arrivals/b.csv")).unwrap();
    let gzip = [0x1f, 0x8b, 0x08, 0x00];
    std::fs::write(dir.join("arrivals/a.csv"), gzip).unwrap();
    let only_a = format!(
        r#"name = "gzip"
fail-on-rejected = true
[[steps]]
name = "input"
type = "csv-input"
file = "arrivals/a.csv"
header = true
expected-files = {{ "a.csv" = 1 }}
expected-sha256 = {{ "a.csv" = "{}" }}
[[steps]]
name = "output"
type = "csv-output"
file = "output.csv"
min-rows = 1
"#,
        hash(&gzip)
    );
    std::fs::write(dir.join("run.toml"), only_a).unwrap();
    let compressed = cli(dir, &["run", "run.toml"]);
    assert!(!compressed.status.success());
    assert!(String::from_utf8_lossy(&compressed.stderr).contains("does not support gzip"));
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old\n"
    );
}

#[test]
fn verified_input_rejects_incomplete_or_inconsistent_integrity_configuration() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("input.csv"), "code\n1\n").unwrap();
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    let hash = "a".repeat(64);
    for settings in [
        format!(r#"expected-sha256 = {{ "input.csv" = "{hash}" }}"#),
        r#"expected-files = { "input.csv" = 1 }
expected-bytes = { "input.csv" = 7 }"#
            .into(),
        format!(
            "expected-files = {{ \"input.csv\" = 1 }}\nexpected-sha256 = {{ \"other.csv\" = \"{hash}\" }}"
        ),
        format!(
            "expected-files = {{ \"input.csv\" = 1 }}\nexpected-sha256 = {{ \"input.csv\" = \"{hash}\" }}\nexpected-bytes = {{ \"other.csv\" = 7 }}"
        ),
        "expected-files = { \"input.csv\" = 1 }\nexpected-sha256 = { \"input.csv\" = \"broken\" }"
            .into(),
    ] {
        let toml = format!(
            r#"name = "manifest"
fail-on-rejected = true
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
header = true
{settings}
[[steps]]
name = "output"
type = "csv-output"
file = "output.csv"
min-rows = 1
"#
        );
        std::fs::write(dir.join("run.toml"), toml).unwrap();
        let result = cli(dir, &["run", "run.toml"]);
        assert!(
            !result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("output.csv")).unwrap(),
            "old\n"
        );
    }
}

#[test]
fn verified_manifest_hashes_original_windows_31j_bytes_before_decoding() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let bytes: &[u8] = b"\x93\xfa\x96\x7b\n"; // 日本 in Windows-31J
    let hash: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    std::fs::write(dir.join("input.csv"), bytes).unwrap();
    std::fs::write(dir.join("input.hpl"), r#"<pipeline><info><name>check</name></info><order>
    <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>TextFileInput2</type><separator>,</separator><enclosure>"</enclosure>
    <escapechar>␛</escapechar><header>N</header><nr_headerlines>1</nr_headerlines><encoding>Windows-31J</encoding>
    <file><name>input.csv</name><file_required>Y</file_required></file>
    <fields><field><name>name</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><encoding>UTF-8</encoding>
    <file><name>output.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    let policy = serde_json::json!({"inputs":[{"pipeline":"input.hpl","step":"source","files":{"input.csv":{"rows":1,"sha256":hash,"bytes":bytes.len()}}}]});
    std::fs::write(dir.join("manifest.json"), policy.to_string()).unwrap();
    let imported = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--json",
            ".",
        ],
    );
    assert!(imported.status.success(), "{}", read_json(&imported));
    let result = cli(dir, &["run", "input.hoppin.toml"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "name\n日本\n"
    );
}
