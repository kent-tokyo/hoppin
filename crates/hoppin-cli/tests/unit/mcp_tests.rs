use super::*;

fn server(roots: Vec<PathBuf>, allow_execute: bool) -> Server {
    Server {
        config: Config {
            roots,
            allow_execute,
            reviews: None,
        },
        exe: PathBuf::from("hoppin"),
        cwd: std::env::temp_dir(),
    }
}

fn tool(name: &str) -> &'static Tool {
    TOOLS.iter().find(|t| t.name == name).unwrap()
}

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-mcp-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    canonicalize(&d).unwrap()
}

/// An absolute path on this OS (`/tmp/a.csv`, `C:/tmp/a.csv` on Windows).
fn abs(p: &str) -> String {
    if cfg!(windows) {
        format!("C:{p}")
    } else {
        p.to_string()
    }
}

#[test]
fn initialize_and_list() {
    let s = server(vec![], false);
    let r = s
        .handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize",
                "params":{"protocolVersion":"2025-06-18","capabilities":{},
                "clientInfo":{"name":"t","version":"1"}}}))
        .unwrap();
    assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(r["result"]["serverInfo"]["name"], "hoppin");
    // Unknown versions get ours.
    let r = s
        .handle(&json!({"jsonrpc":"2.0","id":2,"method":"initialize",
                "params":{"protocolVersion":"1999-01-01"}}))
        .unwrap();
    assert_eq!(r["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);
    assert!(
        s.handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .is_none()
    );
    let r = s
        .handle(&json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}))
        .unwrap();
    let names: Vec<&str> = r["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "doctor",
            "inspect",
            "convert",
            "replace_plan",
            "db_check",
            "db_load_plan",
            "pipeline_check",
            "pipeline_preview",
            "hop_analyze",
            "hop_import",
            "pipeline_steps",
            "pipeline_validate"
        ]
    );
    let r = s
        .handle(&json!({"jsonrpc":"2.0","id":4,"method":"nope"}))
        .unwrap();
    assert_eq!(r["error"]["code"], -32601);
    assert!(s.handle_line("{oops").unwrap().contains("-32700"));
}

#[test]
fn execute_tools_need_the_flag() {
    let s = server(vec![], false);
    let r = s
        .handle(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":"replace_execute","arguments":{}}}))
        .unwrap();
    assert_eq!(r["error"]["code"], -32602);
    let s = server(vec![], true);
    let names: Vec<String> = s
        .tools()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert!(!names.contains(&"load_execute".to_string()));
    assert!(names.contains(&"run_execute".to_string()));
    assert!(names.contains(&"test_execute".to_string()));
    let s = server(vec![], false);
    let r = s
        .handle(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":"run_execute","arguments":{"definition":"p.toml"}}}))
        .unwrap();
    assert_eq!(r["error"]["code"], -32602);
    let mut s = server(vec![], true);
    s.config.reviews = Some(PathBuf::from("reviews"));
    let tools = s.tools();
    let t = tools.iter().find(|t| t["name"] == "load_execute").unwrap();
    assert_eq!(t["annotations"]["destructiveHint"], true);
    assert!(
        tools
            .iter()
            .all(|t| t["name"] != "run_execute" && t["name"] != "test_execute")
    );
    s.config.allow_execute = false;
    assert!(s.tools().iter().all(|t| t["name"] != "load_execute"));
}

#[test]
fn options_are_checked() {
    let s = server(vec![], false);
    let args =
        json!({"files": [abs("/tmp/a.csv")], "options": ["--encoding", "cp932", "--lang=ja"]});
    let argv = s.command_line(tool("inspect"), &args).unwrap();
    assert_eq!(
        argv,
        [
            "inspect",
            "--encoding",
            "cp932",
            "--lang",
            "ja",
            "--json",
            &abs("/tmp/a.csv")
        ]
    );
    for bad in [
        json!(["--execute"]),
        json!(["--url", "postgres://x"]),
        json!(["--notify", "https://x"]),
        json!(["extra.csv"]),
        json!(["--encoding"]),
        json!(["--encoding", "--execute"]),
        json!(["--crlf=1"]),
    ] {
        let args = json!({"files": [abs("/tmp/a.csv")], "options": bad});
        assert!(s.command_line(tool("inspect"), &args).is_err(), "{bad}");
    }
    // The plan tool never gets --execute, even as a value.
    let args = json!({"files": [abs("/tmp/a.csv")], "table": "DB.S.T", "columns": ["A", "B"],
            "period": "202611", "month_column": "YM", "options": ["--execute"]});
    assert!(s.command_line(tool("replace_plan"), &args).is_err());
    let args = json!({"files": [abs("/tmp/a.csv")], "table": "--execute", "columns": ["A"],
            "period": "202611", "month_column": "YM"});
    assert!(s.command_line(tool("replace_plan"), &args).is_err());
    // Unknown arguments and missing ones.
    assert!(
        s.command_line(tool("inspect"), &json!({"files": ["a"], "url": "x"}))
            .is_err()
    );
    assert!(s.command_line(tool("inspect"), &json!({})).is_err());
    assert!(
        s.command_line(tool("inspect"), &json!({"files": ["-rf"]}))
            .is_ok_and(|a| a.last().unwrap().ends_with("-rf"))
    );
}

#[test]
fn replace_plan_command() {
    let s = server(vec![], false);
    let args = json!({"files": [abs("/d/売上_202611.xlsx")], "table": "DB.S.SALES",
            "columns": ["YM", "STORE", "AMOUNT"], "period": "last-2-months",
            "month_column": "YM", "options": ["--sum-columns", "AMOUNT", "--today", "202612"]});
    let argv = s.command_line(tool("replace_plan"), &args).unwrap();
    assert_eq!(
        argv,
        [
            "replace-plan",
            "--table",
            "DB.S.SALES",
            "--columns",
            "YM,STORE,AMOUNT",
            "--period",
            "last-2-months",
            "--month-column",
            "YM",
            "--sum-columns",
            "AMOUNT",
            "--today",
            "202612",
            &abs("/d/売上_202611.xlsx")
        ]
    );
    let both = json!({"files": [abs("/d/a.csv")], "table": "T", "columns": ["A"], "period": "2026",
            "month_column": "YM", "date_column": "D"});
    assert!(s.command_line(tool("replace_plan"), &both).is_err());
}

#[test]
fn roots_and_new_files() {
    let root = tmpdir("root");
    let other = tmpdir("other");
    std::fs::write(root.join("a.csv"), "x\n1\n").unwrap();
    std::fs::write(other.join("b.csv"), "x\n1\n").unwrap();
    let s = server(vec![root.clone()], false);
    assert_eq!(
        s.path("a.csv", false).unwrap(),
        root.join("a.csv").to_string_lossy()
    );
    assert!(s.path("data/*.csv", false).is_ok());
    assert_eq!(
        s.files("*.csv").unwrap(),
        [root.join("a.csv").to_string_lossy()]
    );
    assert!(s.files("*.tsv").is_err());
    assert!(
        s.path(&other.join("b.csv").to_string_lossy(), false)
            .is_err()
    );
    assert!(s.path("../x.csv", false).is_err());
    assert!(
        s.path(&format!("{}/*.csv", other.display()), false)
            .is_err()
    );
    // Output files must be new.
    assert!(s.path("a.csv", true).is_err());
    assert!(s.path("new/out.csv", true).is_ok());
    assert!(s.path("out*.csv", true).is_err());
    let args = json!({"input": "a.csv", "output": "b.csv", "options": ["--reject", "a.csv"]});
    assert!(s.command_line(tool("convert"), &args).is_err());
    let args = json!({"input": "a.csv", "output": "b.csv", "options": ["--reject", "r.csv", "--to", "cp932"]});
    let argv = s.command_line(tool("convert"), &args).unwrap();
    assert_eq!(argv[0], "convert");
    assert!(argv.last().unwrap().ends_with("b.csv"));
    #[cfg(unix)]
    {
        // A link inside the root that points outside it.
        std::os::unix::fs::symlink(&other, root.join("link")).unwrap();
        assert!(s.path("link/b.csv", false).is_err());
    }
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&other);
}

const PIPELINE: &str = "name = \"p\"
[parameters]
YM = \"202611\"
[[steps]]
name = \"in\"
type = \"csv-input\"
file = \"sales_${YM}.csv\"
[[steps]]
name = \"out\"
type = \"csv-output\"
file = \"${OUT:-out}/sales.csv\"
[[hops]]
from = \"in\"
to = \"out\"
";

#[test]
fn run_and_test_commands() {
    let root = tmpdir("run");
    let other = tmpdir("run-other");
    std::fs::write(root.join("p.hoppin.toml"), PIPELINE).unwrap();
    std::fs::write(root.join("vars.env"), "YM=202612\n").unwrap();
    let s = server(vec![root.clone()], true);
    let def = root.join("p.hoppin.toml").to_string_lossy().into_owned();
    let env = root.join("vars.env").to_string_lossy().into_owned();
    let args = json!({"definition": "p.hoppin.toml", "params": {"YM": "202611"},
            "env_file": "vars.env"});
    let argv = s.command_line(tool("pipeline_check"), &args).unwrap();
    assert_eq!(
        argv,
        [
            "run",
            "--check",
            "--param",
            "YM=202611",
            "--env-file",
            env.as_str(),
            def.as_str()
        ]
    );
    let args = json!({"definition": "p.hoppin.toml", "params": ["YM=202611"],
            "options": ["--full"]});
    let argv = s.command_line(tool("run_execute"), &args).unwrap();
    assert_eq!(
        argv,
        [
            "run",
            "--json",
            "--param",
            "YM=202611",
            "--full",
            def.as_str()
        ]
    );
    // Parameter names cannot smuggle options.
    for bad in [
        json!({"--execute": "1"}),
        json!(["=x"]),
        json!({"A B": "1"}),
    ] {
        let args = json!({"definition": "p.hoppin.toml", "params": bad});
        assert!(s.command_line(tool("run_execute"), &args).is_err(), "{bad}");
    }
    // A value that sends an output outside the root.
    let out = other.to_string_lossy().into_owned();
    let args = json!({"definition": "p.hoppin.toml", "params": {"OUT": out}});
    let e = s.command_line(tool("pipeline_check"), &args).unwrap_err();
    assert!(e.contains("outside the allowed folders"), "{e}");
    // A path only known at run time cannot be checked.
    std::fs::write(
        root.join("q.hoppin.toml"),
        "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"${HOPPIN_MCP_TEST_NOPE}\"\n",
    )
    .unwrap();
    let e = s
        .command_line(tool("run_execute"), &json!({"definition": "q.hoppin.toml"}))
        .unwrap_err();
    assert!(e.contains("cannot be checked"), "{e}");
    // Workflows with shell actions are refused, with or without --root.
    std::fs::write(
        root.join("wf.toml"),
        "[[actions]]\nname = \"sh\"\ntype = \"shell\"\ncommand = \"echo hi\"\n",
    )
    .unwrap();
    let e = s
        .command_line(tool("run_execute"), &json!({"definition": "wf.toml"}))
        .unwrap_err();
    assert!(e.contains("shell"), "{e}");
    let open = server(vec![], true);
    let wf = root.join("wf.toml").to_string_lossy().into_owned();
    assert!(
        open.command_line(tool("pipeline_check"), &json!({"definition": wf}))
            .is_err()
    );
    // Tests: a folder of *.test.toml files.
    std::fs::create_dir_all(root.join("tests")).unwrap();
    std::fs::write(
        root.join("tests/p.test.toml"),
        format!(
            "pipeline = \"../p.hoppin.toml\"\n[[expect]]\nstep = \"in\"\nfile = \"{}/x.csv\"\n",
            // `/` also on Windows: `\` starts an escape in a TOML string.
            other.display().to_string().replace('\\', "/")
        ),
    )
    .unwrap();
    let e = s
        .command_line(tool("test_execute"), &json!({"tests": ["tests"]}))
        .unwrap_err();
    assert!(e.contains("outside the allowed folders"), "{e}");
    std::fs::write(
        root.join("tests/p.test.toml"),
        "pipeline = \"../p.hoppin.toml\"\n[[expect]]\nstep = \"in\"\nfile = \"x.csv\"\n",
    )
    .unwrap();
    let argv = s
        .command_line(tool("test_execute"), &json!({"tests": ["tests"]}))
        .unwrap();
    assert_eq!(argv[..2], ["test", "--json"]);
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&other);
}

#[test]
fn hop_commands() {
    let root = tmpdir("hop");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/convert");
    for f in ["月次処理.hwf", "売上変換.hpl"] {
        std::fs::copy(fixtures.join(f), root.join(f)).unwrap();
    }
    let s = server(vec![root.clone()], false);
    let argv = s
        .command_line(
            tool("hop_analyze"),
            &json!({"path": ".", "env": ["dev.json"]}),
        )
        .unwrap();
    assert_eq!(
        argv[..5],
        [
            "hop",
            "analyze",
            "--json",
            "--env",
            &root.join("dev.json").to_string_lossy()
        ]
    );
    let argv = s
        .command_line(tool("hop_import"), &json!({"file": "月次処理.hwf"}))
        .unwrap();
    assert_eq!(
        argv,
        [
            "hop",
            "import",
            &root.join("月次処理.hwf").to_string_lossy()
        ]
    );
    let args = json!({"file": "月次処理.hwf", "output": "月次処理.hwf"});
    assert!(s.command_line(tool("hop_import"), &args).is_err());
    assert!(
        s.command_line(tool("hop_import"), &json!({"file": "x.hwf", "force": true}))
            .is_err()
    );
    #[cfg(unix)]
    {
        // The workflow runs a pipeline that is really outside the root.
        let other = tmpdir("hop-other");
        std::fs::rename(root.join("売上変換.hpl"), other.join("売上変換.hpl")).unwrap();
        std::os::unix::fs::symlink(other.join("売上変換.hpl"), root.join("売上変換.hpl")).unwrap();
        let e = s
            .command_line(tool("hop_import"), &json!({"file": "月次処理.hwf"}))
            .unwrap_err();
        assert!(e.contains("outside the allowed folders"), "{e}");
        let _ = std::fs::remove_dir_all(&other);
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn clip_long_output() {
    let s = "あ".repeat(MAX_OUTPUT);
    let c = clip(&s);
    assert!(c.len() < s.len());
    assert!(c.ends_with("bytes)"));
}

#[test]
fn folder_options_joined_with_an_equals_sign() {
    let root = tmpdir("joined-root");
    let config = |args: &[String]| super::parse(args);
    let dir = root.to_string_lossy();
    let joined = config(&[format!("--root={dir}")]).unwrap();
    assert_eq!(joined, config(&["--root".into(), dir.to_string()]).unwrap());
    assert_eq!(joined.unwrap().roots.len(), 1);
    for bad in ["--root=", "--root", "--allow-execute=1", "--other=x"] {
        assert!(config(&[bad.into()]).is_err(), "{bad}");
    }
}
