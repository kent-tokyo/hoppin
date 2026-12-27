use super::*;

#[test]
fn reports_failure_fanout_even_when_hops_overlap() {
    let xml = r#"<workflow><name>w</name><actions>
          <action><name>input</name><type>PIPELINE</type></action>
          <action><name>fallback</name><type>PIPELINE</type></action>
          <action><name>notify</name><type>PIPELINE</type></action>
          </actions><hops>
          <hop><from>input</from><to>fallback</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
          <hop><from>input</from><to>fallback</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
          <hop><from>input</from><to>fallback</to><enabled>Y</enabled><evaluation>N</evaluation></hop>
          <hop><from>input</from><to>notify</to><enabled>Y</enabled><evaluation>N</evaluation></hop>
          </hops></workflow>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let folder = std::env::temp_dir();
    let err = convert(&file, &Project::find(&folder), &folder, &[]).unwrap_err();
    assert!(err.contains("hops 1 and 2 overlap"));
    assert!(err.contains("multiple failure hops"));
    assert!(err.contains("fallback, notify"));
}

const HWF: &str = r#"<workflow><name>w</name>
<actions>
<action><name>Start</name><type>SPECIAL</type></action>
<action><name>copy</name><type>COPY_FILES</type>
<overwrite_files>N</overwrite_files><include_subfolders>Y</include_subfolders>
<fields>
<field><source_filefolder>in/a</source_filefolder><destination_filefolder>out/a</destination_filefolder><wildcard>.*\.csv</wildcard></field>
<field><source_filefolder>in/b</source_filefolder><destination_filefolder>out/b</destination_filefolder></field>
</fields></action>
<action><name>move</name><type>MOVE_FILES</type><if_file_exists>unique_name</if_file_exists>
<fields><field><source_filefolder>out/a/x.csv</source_filefolder><destination_filefolder>done/x.csv</destination_filefolder></field></fields>
<destination_is_a_file>Y</destination_is_a_file></action>
<action><name>ng</name><type>ABORT</type></action>
</actions>
<hops>
<hop><from>Start</from><to>copy</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
<hop><from>copy</from><to>move</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
<hop><from>copy</from><to>ng</to><enabled>Y</enabled><evaluation>N</evaluation></hop>
</hops></workflow>"#;

#[test]
#[ignore = "requires isolated local SFTP server configured through HOPPIN_SFTP_TEST_* variables"]
fn imported_sftp_workflow_roundtrip() {
    let root = std::path::PathBuf::from(std::env::var_os("HOPPIN_SFTP_TEST_DIR").unwrap());
    let port = std::env::var("HOPPIN_SFTP_TEST_PORT").unwrap();
    let user = std::env::var("HOPPIN_SFTP_TEST_USER").unwrap();
    let upload = root.join("hop-upload");
    let download = root.join("hop-download");
    let remote = root.join("hop-remote");
    std::fs::create_dir_all(&upload).unwrap();
    std::fs::write(upload.join("sales.csv"), "Tokyo,12\n").unwrap();
    let path = root.join("sftp.hwf");
    let xml = format!(
        r#"<workflow><name>transfer</name><actions>
<action><name>Start</name><type>SPECIAL</type></action>
<action><name>send</name><type>SFTPPUT</type><servername>127.0.0.1</servername><serverport>{port}</serverport><username>{user}</username><sftpdirectory>{remote}</sftpdirectory><localdirectory>{upload}</localdirectory><wildcard>.*[.]csv</wildcard><createRemoteFolder>Y</createRemoteFolder><successWhenNoFile>N</successWhenNoFile><preserveTargetFileTimestamp>Y</preserveTargetFileTimestamp></action>
<action><name>receive</name><type>SFTP</type><servername>127.0.0.1</servername><serverport>{port}</serverport><username>{user}</username><sftpdirectory>{remote}</sftpdirectory><targetdirectory>{download}</targetdirectory><wildcard>.*[.]csv</wildcard><createtargetfolder>Y</createtargetfolder><preserveTargetFileTimestamp>Y</preserveTargetFileTimestamp></action>
</actions><hops><hop><from>Start</from><to>send</to><enabled>Y</enabled><unconditional>Y</unconditional></hop><hop><from>send</from><to>receive</to><enabled>Y</enabled><evaluation>Y</evaluation></hop></hops></workflow>"#,
        remote = remote.display(),
        upload = upload.display(),
        download = download.display()
    );
    std::fs::write(&path, xml).unwrap();
    let imported = import_workflow(&path, &[]).unwrap();
    let workflow = hoppin_engine::workflow::parse(&imported.definition.to_toml()).unwrap();
    let result = hoppin_engine::workflow::run(
        &workflow,
        &hoppin_engine::runner::RunOptions {
            base_dir: root,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(result.ok, "{:?}", result.actions);
    assert_eq!(
        std::fs::read_to_string(download.join("sales.csv")).unwrap(),
        "Tokyo,12\n"
    );
}

#[test]
#[ignore = "requires HOPPIN_HOP_SFTP pointing to the pinned Hop SFTP project"]
fn imports_official_sftp_connection_actions() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_SFTP").unwrap());
    let result = import_workflow(
        &project.join("main-004-sftp-actions-with-connection.hwf"),
        &[],
    )
    .unwrap();
    assert!(
        result
            .definition
            .actions
            .iter()
            .any(|a| matches!(a.kind, ActionKind::SftpPut(_)))
    );
    assert!(
        result
            .definition
            .actions
            .iter()
            .any(|a| matches!(a.kind, ActionKind::SftpGet(_)))
    );
    assert_eq!(
        hoppin_engine::workflow::parse(&result.definition.to_toml()).unwrap(),
        result.definition
    );
}

#[test]
fn imports_sftp_metadata_without_persisting_passwords() {
    let dir = std::env::temp_dir().join(format!("hoppin-sftp-import-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("metadata/sftp-connection")).unwrap();
    std::fs::write(dir.join("project-config.json"), r#"{"config":{"variables":[{"name":"AUTH","value":"do-not-write-this"},{"name":"SFTP_HOST","value":"127.0.0.1"}]}}"#).unwrap();
    std::fs::write(dir.join("metadata/sftp-connection/example.json"), r#"{"serverName":"${SFTP_HOST}","serverPort":"22","username":"user","password":"${AUTH}","compression":"none","strictHostKeyChecking":"no"}"#).unwrap();
    let path = dir.join("test.hwf");
    let xml = r#"<workflow><name>sftp</name><parameters><parameter><name>SFTP_PASSWORD</name><default_value>parameter-secret</default_value></parameter></parameters><actions>
<action><name>Start</name><type>SPECIAL</type></action>
<action><name>send</name><type>SFTPPUT</type><connection>example</connection><sftpdirectory>/upload</sftpdirectory><localdirectory>in</localdirectory><wildcard>.*\.csv</wildcard><createRemoteFolder>Y</createRemoteFolder><preserveTargetFileTimestamp>Y</preserveTargetFileTimestamp><successWhenNoFile>N</successWhenNoFile></action>
<action><name>receive</name><type>SFTP</type><connection>example</connection><sftpdirectory>/upload</sftpdirectory><targetdirectory>out</targetdirectory><wildcard>.*\.csv</wildcard><createtargetfolder>Y</createtargetfolder><isaddresult>Y</isaddresult></action>
</actions><hops><hop><from>Start</from><to>send</to><enabled>Y</enabled><unconditional>Y</unconditional></hop><hop><from>send</from><to>receive</to><enabled>Y</enabled><evaluation>Y</evaluation></hop></hops></workflow>"#;
    std::fs::write(&path, xml).unwrap();
    let imported = import_workflow(&path, &[]).unwrap();
    let toml = imported.definition.to_toml();
    assert!(!toml.contains("do-not-write-this"));
    assert!(!toml.contains("parameter-secret"));
    assert!(toml.contains("${AUTH}"));
    assert!(toml.contains("SFTP_HOST = \"127.0.0.1\""));
    assert!(
        imported
            .notes
            .iter()
            .any(|n| n.contains("not added to the workflow result"))
    );
    assert_eq!(
        hoppin_engine::workflow::parse(&toml).unwrap(),
        imported.definition
    );
    let unsafe_xml = xml.replace(
        "<connection>example</connection>",
        "<servername>host</servername><username>user</username><password>plain-secret</password>",
    );
    std::fs::write(&path, unsafe_xml).unwrap();
    let imported = import_workflow(&path, &[]).unwrap();
    assert!(!imported.definition.to_toml().contains("plain-secret"));
    assert!(
        imported
            .notes
            .iter()
            .any(|n| n.contains("password is not copied"))
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hop_action_description_survives_split_and_roundtrip() {
    let source = HWF.replace("<action><name>copy</name><type>COPY_FILES</type>", "<action><name>copy</name><type>COPY_FILES</type><description>移動前\n確認 &amp; 記録 </description>");
    let file = HopFile::parse(source.as_bytes()).unwrap();
    let path = Path::new("/tmp/hoppin-description-test/workflow.hwf");
    let imported = convert(&file, &Project::find(path), path.parent().unwrap(), &[]).unwrap();
    let saved = imported.definition.to_toml();
    let reopened = hoppin_engine::workflow::parse(&saved).unwrap();
    assert_eq!(
        reopened
            .actions
            .iter()
            .find(|a| a.name == "copy")
            .unwrap()
            .note
            .as_deref(),
        Some("移動前\n確認 & 記録 ")
    );
    assert!(
        reopened
            .actions
            .iter()
            .find(|a| a.name == "copy (2)")
            .unwrap()
            .note
            .is_none()
    );
}

#[test]
fn a_note_setting_that_is_not_shown_is_reported() {
    let source = HWF.replace("</workflow>", "<notepads><notepad><note>x</note><fontstrikeout>Y</fontstrikeout></notepad></notepads></workflow>");
    let file = HopFile::parse(source.as_bytes()).unwrap();
    let path = std::path::Path::new("/tmp/hoppin-notes-test/workflow.hwf");
    let imported = convert(&file, &Project::find(path), path.parent().unwrap(), &[]).unwrap();
    assert!(imported.notes.iter().any(|n| n.contains("canvas note")));
}

#[test]
fn workflow_import_retains_canvas_notes() {
    let source = HWF.replace("</workflow>", "<notepads><notepad><note>工程\n確認</note><xloc>7</xloc><heigth>33</heigth><fontitalic>Y</fontitalic></notepad></notepads></workflow>");
    let file = HopFile::parse(source.as_bytes()).unwrap();
    let path = std::path::Path::new("/tmp/hoppin-notes-test/workflow.hwf");
    let imported = convert(&file, &Project::find(path), path.parent().unwrap(), &[]).unwrap();
    assert_eq!(imported.definition.canvas_notes[0].text, "工程\n確認");
    assert_eq!(imported.definition.canvas_notes[0].height, Some(49));
    assert!(!imported.notes.iter().any(|n| n.contains("canvas note")));
    let saved = imported.definition.to_toml();
    let reopened = hoppin_engine::workflow::parse(&saved).unwrap();
    assert_eq!(reopened.canvas_notes, imported.definition.canvas_notes);
    assert!(
        reopened.canvas_notes[0]
            .hop_source
            .as_ref()
            .unwrap()
            .contains("fontitalic")
    );
}

#[test]
fn imports_and_runs_folder_empty_with_regex() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-folder-empty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data/sub")).unwrap();
    std::fs::write(dir.join("data/sub/ab.csv"), "x").unwrap();
    let xml = r#"<workflow><name>w</name><actions><action><name>Start</name><type>SPECIAL</type></action><action><name>check</name><type>FOLDER_IS_EMPTY</type>
        <foldername>data</foldername><include_subfolders>Y</include_subfolders><specify_wildcard>Y</specify_wildcard>
        <wildcard>a|ab.csv</wildcard></action></actions><hops><hop><from>Start</from><to>check</to><enabled>Y</enabled><unconditional>Y</unconditional></hop></hops></workflow>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = convert(&file, &Project::find(&dir.join("w.hwf")), &dir, &[]).unwrap();
    let toml = imported.definition.to_toml();
    assert!(toml.contains("folder-empty"), "{toml}");
    assert!(imported.notes.iter().any(|n| n.contains("symbolic links")));
    let def = hoppin_engine::workflow::parse(&toml).unwrap();
    let options = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    assert!(!hoppin_engine::workflow::run(&def, &options).unwrap().ok);
    std::fs::remove_file(dir.join("data/sub/ab.csv")).unwrap();
    assert!(hoppin_engine::workflow::run(&def, &options).unwrap().ok);
    let remote = xml.replace(
        "<foldername>data</foldername>",
        "<foldername>azure://bucket/</foldername>",
    );
    let remote = HopFile::parse(remote.as_bytes()).unwrap();
    assert!(convert(&remote, &Project::find(&dir.join("w.hwf")), &dir, &[]).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_ACTIONS pointing to the pinned Hop actions project"]
fn official_file_metric_action_counts_matching_files() {
    let source = std::path::PathBuf::from(
        std::env::var_os("HOPPIN_HOP_ACTIONS").expect("set HOPPIN_HOP_ACTIONS"),
    );
    let mut file = HopFile::read(&source.join("main-0013-evaluate-files-metrics.hwf")).unwrap();
    file.steps
        .retain(|s| s.name == "Start" || s.name == "2 files");
    assert_eq!(file.steps.len(), 2);
    let action = file.steps.iter_mut().find(|s| s.name == "2 files").unwrap();
    assert_eq!(action.type_id, "EVAL_FILES_METRICS");
    let field = action
        .element
        .children
        .iter_mut()
        .find(|e| e.name == "fields")
        .unwrap()
        .children
        .iter_mut()
        .find(|e| e.name == "field")
        .unwrap();
    let path = field
        .children
        .iter_mut()
        .find(|e| e.name == "source_filefolder")
        .unwrap();
    assert_eq!(path.text, "${PROJECT_HOME}/files-0013/");
    path.text = "data".into();
    action.variables.clear();
    file.hops = vec![crate::model::Hop {
        from: "Start".into(),
        to: "2 files".into(),
        enabled: true,
        condition: crate::model::Condition::Always,
    }];
    let dir = std::env::temp_dir().join(format!(
        "hoppin-official-file-metric-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    for name in ["empty.txt", "10-bytes.txt"] {
        std::fs::copy(
            source.join("files-0013").join(name),
            dir.join("data").join(name),
        )
        .unwrap();
    }
    let imported = convert(&file, &Project::find(&dir.join("w.hwf")), &dir, &[]).unwrap();
    let def = hoppin_engine::workflow::parse(&imported.definition.to_toml()).unwrap();
    let options = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    assert!(hoppin_engine::workflow::run(&def, &options).unwrap().ok);
    std::fs::remove_file(dir.join("data/empty.txt")).unwrap();
    assert!(!hoppin_engine::workflow::run(&def, &options).unwrap().ok);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn imports_and_runs_explicit_file_metrics() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-file-metrics-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("data/one.txt"), b"abc").unwrap();
    let xml = r#"<workflow><name>w</name><actions><action><name>Start</name><type>SPECIAL</type></action>
        <action><name>check</name><type>EVAL_FILES_METRICS</type><fields><field><source_filefolder>data</source_filefolder>
        <wildcard>.*[.]txt</wildcard><include_subFolders>N</include_subFolders></field></fields>
        <source_files>files</source_files><evaluation_type>size</evaluation_type><scale>bytes</scale>
        <successnumbercondition>equal</successnumbercondition><comparevalue>3</comparevalue></action></actions>
        <hops><hop><from>Start</from><to>check</to><enabled>Y</enabled><unconditional>Y</unconditional></hop></hops></workflow>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = convert(&file, &Project::find(&dir.join("w.hwf")), &dir, &[]).unwrap();
    assert!(imported.notes.iter().any(|n| n.contains("symbolic links")));
    let text = imported.definition.to_toml();
    let def = hoppin_engine::workflow::parse(&text).unwrap();
    assert_eq!(def.to_toml(), text);
    let options = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    assert!(hoppin_engine::workflow::run(&def, &options).unwrap().ok);
    std::fs::write(dir.join("data/two.txt"), b"x").unwrap();
    assert!(!hoppin_engine::workflow::run(&def, &options).unwrap().ok);
    let unsupported = xml.replace(
        "<source_files>files</source_files>",
        "<source_files>filenamesresult</source_files>",
    );
    let unsupported = HopFile::parse(unsupported.as_bytes()).unwrap();
    assert!(convert(&unsupported, &Project::find(&dir.join("w.hwf")), &dir, &[]).is_err());
    for modified in [
        xml.replace(
            "</field></fields>",
            "</field><field><source_filefolder>data</source_filefolder></field></fields>",
        ),
        xml.replace(
            "<successnumbercondition>equal</successnumbercondition>",
            "<successnumbercondition>between</successnumbercondition>",
        ),
    ] {
        let unsupported = HopFile::parse(modified.as_bytes()).unwrap();
        assert!(convert(&unsupported, &Project::find(&dir.join("w.hwf")), &dir, &[]).is_err());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn file_actions() {
    let dir = std::env::temp_dir().join(format!("hoppin-wfimp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = HopFile::parse(HWF.as_bytes()).unwrap();
    let project = Project::find(&dir.join("w.hwf"));
    let r = convert(&file, &project, &dir, &[]).unwrap();
    let d = &r.definition;
    let names: Vec<&str> = d.actions.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["copy", "copy (2)", "move", "ng"]);
    assert!(matches!(
        &d.actions[0].kind,
        ActionKind::CopyFiles { files, if_exists: IfExists::Skip, subfolders: true, .. } if files == "in/a/*.csv"
    ));
    assert!(matches!(
        &d.actions[2].kind,
        ActionKind::MoveFiles {
            if_exists: IfExists::Rename,
            to_file: true,
            ..
        }
    ));
    let hops: Vec<(&str, &str, When)> = d
        .hops
        .iter()
        .map(|h| (h.from.as_str(), h.to.as_str(), h.when))
        .collect();
    for want in [
        ("copy (2)", "move", When::Success),
        ("copy", "ng", When::Failure),
        ("copy (2)", "ng", When::Failure),
        ("copy", "copy (2)", When::Success),
    ] {
        assert!(hops.contains(&want), "{want:?} in {hops:?}");
    }
    assert!(!hops.contains(&("copy", "move", When::Success)));
}

#[test]
fn check_keeps_spaces_and_refuses_day_first_dates() {
    let action = |xml: &str| crate::xml::parse(xml.as_bytes()).unwrap();
    let spaced = action(
        "<action><variablename>V</variablename><fieldtype>string</fieldtype><successcondition>equal</successcondition><comparevalue> a </comparevalue></action>",
    );
    let ActionKind::Check { to, .. } = &super::action::simple_eval(&spaced).unwrap()[0] else {
        panic!("a check");
    };
    assert_eq!(to.as_deref(), Some(" a "));
    let day_first = |condition: &str| {
        super::action::simple_eval(&action(&format!(
            "<action><variablename>V</variablename><fieldtype>datetime</fieldtype><mask>dd/MM/yyyy</mask><successnumbercondition>{condition}</successnumbercondition></action>"
        )))
    };
    assert!(day_first("smaller").unwrap_err().contains("year first"));
    assert!(day_first("equal").is_ok());
}

#[test]
fn checks_variables_and_shell() {
    const W: &str = r#"<workflow><name>w</name>
<actions>
<action><name>Start</name><type>SPECIAL</type></action>
<action><name>vars</name><type>SET_VARIABLES</type><replacevars>Y</replacevars>
<fields><field><variable_name>N</variable_name><variable_value>5</variable_value><variable_type>ROOT_WORKFLOW</variable_type></field></fields></action>
<action><name>range</name><type>SIMPLE_EVAL</type><valuetype>variable</valuetype><variablename>N</variablename>
<fieldtype>number</fieldtype><minvalue>1</minvalue><maxvalue>9</maxvalue><successnumbercondition>between</successnumbercondition></action>
<action><name>dirs</name><type>DELETE_FOLDERS</type><arg_from_previous>N</arg_from_previous>
<fields><field><name>tmp/a</name></field><field><name>tmp/b</name></field></fields><success_condition>success_if_no_errors</success_condition></action>
<action><name>sh</name><type>SHELL</type><insertScript>Y</insertScript><script>echo ${N} $HOME</script><work_directory/></action>
</actions>
<hops>
<hop><from>Start</from><to>vars</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
<hop><from>vars</from><to>range</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
<hop><from>range</from><to>dirs</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
<hop><from>dirs</from><to>sh</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
</hops></workflow>"#;
    let dir = std::env::temp_dir().join(format!("hoppin-wfimp2-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = HopFile::parse(W.as_bytes()).unwrap();
    let project = Project::find(&dir.join("w.hwf"));
    let r = convert(&file, &project, &dir, &[]).unwrap();
    let toml = r.definition.to_toml();
    for want in [
        "type = \"set-variables\"\nvalues = { N = \"5\" }",
        "value = \"${N}\"\nis = \"greater-or-equal\"\nto = \"1\"\nas = \"number\"",
        "is = \"less-or-equal\"\nto = \"9\"",
        "folder = \"tmp/a\"",
        "folder = \"tmp/b\"",
        "command = \"echo ${N} $HOME\"",
    ] {
        assert!(toml.contains(want), "{want} missing in\n{toml}");
    }
    assert!(
        r.notes
            .iter()
            .any(|n| n.contains("not for the workflows that run it")),
        "{:?}",
        r.notes
    );
    hoppin_engine::workflow::parse(&toml).unwrap();
}
