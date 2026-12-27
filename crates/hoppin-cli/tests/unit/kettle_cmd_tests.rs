use super::*;

#[test]
fn pentaho_group_by_reports_semantic_differences() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-kettle-group-notes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("group.ktr");
    std::fs::write(&input, r#"<transformation><info><name>groups</name></info>
<order><hop><from>source</from><to>group</to><enabled>Y</enabled></hop></order>
<step><name>source</name><type>DataGrid</type><fields><field><name>n</name><type>Integer</type></field></fields><data><line><item>1</item></line></data></step>
<step><name>group</name><type>GroupBy</type><group/><fields><field><aggregate>total</aggregate><subject>n</subject><type>SUM</type></field></fields></step>
</transformation>"#).unwrap();
    let mut planned = Vec::new();
    plan_import(
        &input,
        &dir.join("group.hoppin.toml"),
        &mut Vec::new(),
        &mut planned,
        &mut Vec::new(),
        None,
        false,
    )
    .unwrap();
    assert!(planned[0].1.contains("Pentaho groups consecutive rows"));
    assert!(planned[0].1.contains("verify empty-input behavior"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn job_dependencies_resolve_local_paths_with_either_separator() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-deps-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("nested")).unwrap();
    let job = dir.join("job.kjb");
    std::fs::write(&job, "<job/>").unwrap();
    std::fs::write(dir.join("nested/child.ktr"), "<transformation/>").unwrap();
    let xml = r#"<job><entries>
<entry><name>slash</name><type>TRANS</type><filename>${Internal.Job.Filename.Directory}/nested/child.ktr</filename></entry>
<entry><name>backslash</name><type>TRANS</type><filename>${Internal.Job.Filename.Directory}\nested\child.ktr</filename></entry>
</entries></job>"#;
    let root = xml::parse(xml.as_bytes()).unwrap();
    let values = dependencies(&root, &job);
    assert_eq!(
        values
            .iter()
            .map(|v| v["status"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["available", "available"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn shared_sqlite_defaults_exclude_ambiguous_or_sensitive_settings() {
    let parse =
        |inner: &str| xml::parse(format!("<connection>{inner}</connection>").as_bytes()).unwrap();
    let valid = "<type>SQLITE</type><access>Native</access><database>/tmp/source.db</database>";
    if cfg!(unix) {
        assert_eq!(
            sqlite_default(&parse(valid)).as_deref(),
            Some("sqlite:///tmp/source.db")
        );
    } else {
        assert!(sqlite_default(&parse(valid)).is_none());
    }
    for extra in [
        "<password>secret</password>",
        "<username>user</username>",
        "<read_only>true</read_only>",
        "<attributes><attribute/></attributes>",
    ] {
        assert!(sqlite_default(&parse(&format!("{valid}{extra}"))).is_none());
    }
    for database in [
        "relative.db",
        "/tmp/file?mode=rwc",
        "/tmp/日本語.db",
        ":memory:",
        "/tmp/${DB}",
    ] {
        assert!(
            sqlite_default(&parse(&format!(
                "<type>SQLITE</type><database>{database}</database>"
            )))
            .is_none()
        );
    }
    assert!(
        sqlite_default(&parse(
            "<type>SQLITE</type><access>JNDI</access><database>/tmp/x.db</database>"
        ))
        .is_none()
    );
}

#[test]
fn recognizes_pentaho_xml_roots() {
    let ktr = xml::parse(
        br#"<transformation><step><name>x</name><type>Dummy</type></step></transformation>"#,
    )
    .unwrap();
    assert_eq!(
        inventory(&ktr).unwrap(),
        ("transformation", vec!["Dummy".into()])
    );
    let kjb = xml::parse(
        br#"<job><entries><entry><name>s</name><type>SPECIAL</type></entry></entries></job>"#,
    )
    .unwrap();
    assert_eq!(inventory(&kjb).unwrap(), ("job", vec!["SPECIAL".into()]));
    let malformed = xml::parse(b"<transformation><step/></transformation>").unwrap();
    assert!(inventory(&malformed).is_err());
}
