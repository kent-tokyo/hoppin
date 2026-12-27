use super::*;

#[test]
fn rejects_malformed_workflow_graphs_before_conversion() {
    let start = "<action><name>Start</name><type>SPECIAL</type><start>Y</start></action>";
    let end = "<action><name>end</name><type>SUCCESS</type></action>";
    let hop = "<hop><from>Start</from><to>end</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>";
    let xml = |actions: &str, hops: &str| {
        format!(
            "<workflow><name>w</name><actions>{actions}</actions><hops>{hops}</hops></workflow>"
        )
    };
    let convert_xml = |xml: String| {
        let file = HopFile::parse(xml.as_bytes())?;
        let folder = std::env::temp_dir();
        convert(&file, &Project::find(&folder), &folder, &[]).map(|_| ())
    };
    assert!(convert_xml(xml(&format!("{start}{end}"), hop)).is_ok());
    let cases = [
        (xml(end, ""), "exactly one SPECIAL"),
        (
            xml(&format!("{start}{start}{end}"), hop),
            "duplicate action name",
        ),
        (
            xml(
                &format!("{start}<action><name>Other</name><type>SPECIAL</type></action>{end}"),
                hop,
            ),
            "exactly one SPECIAL",
        ),
        (
            xml(
                &format!(
                    "{}{end}",
                    start.replace("<start>Y</start>", "<start>N</start><dummy>Y</dummy>")
                ),
                hop,
            ),
            "not a start action",
        ),
        (
            xml(
                &format!(
                    "{}{end}",
                    start.replace("<start>Y</start>", "<start>Y</start><repeat>Y</repeat>")
                ),
                hop,
            ),
            "repeating schedule",
        ),
        (
            xml(
                &format!("{start}{end}"),
                "<hop><from>ghost</from><to>end</to></hop>",
            ),
            "unknown source",
        ),
        (
            xml(
                &format!("{start}{end}"),
                "<hop><from>Start</from><to>ghost</to></hop>",
            ),
            "unknown destination",
        ),
        (
            xml(
                &format!("{start}{end}"),
                "<hop><from>end</from><to>Start</to></hop>",
            ),
            "enters start action",
        ),
        (
            xml(
                &format!("{start}{end}"),
                "<hop><from>Start</from><to>end</to><evaluation>N</evaluation></hop>",
            ),
            "leaves start action",
        ),
        (
            xml(
                &format!("{start}{end}"),
                "<hop><from>end</from><to>end</to></hop>",
            ),
            "to itself",
        ),
        (
            xml(
                &format!("{start}<action><type>SUCCESS</type></action>{end}"),
                hop,
            ),
            "has no name",
        ),
        (
            xml(&format!("{start}{end}"), "<hop><from>Start</from></hop>"),
            "has no to",
        ),
        (
            xml(&format!("{start}{end}"), "<hop><to>end</to></hop>"),
            "has no from",
        ),
        (
            xml(
                &format!("{start}{end}"),
                "<hop><from>Start</from><to>end</to><enabled>maybe</enabled></hop>",
            ),
            "unsupported enabled value",
        ),
        (
            xml(
                &format!("{start}{end}"),
                "<hop><from>Start</from><to>end</to><enabled/></hop>",
            ),
            "unsupported enabled value",
        ),
        (
            xml(
                &format!("{start}{end}"),
                "<hop><from>Start</from><to>end</to><evaluation>maybe</evaluation></hop>",
            ),
            "unsupported evaluation value",
        ),
        (
            xml(
                &format!("{start}{end}"),
                "<hop><from>Start</from><to>end</to><unconditional>maybe</unconditional></hop>",
            ),
            "unsupported unconditional value",
        ),
    ];
    for (xml, expected) in cases {
        let error = convert_xml(xml).unwrap_err();
        assert!(error.contains(expected), "expected {expected:?}: {error}");
    }
    let multiple = xml(
        &format!("{start}{end}"),
        "<hop><from>missing-a</from><to>missing-b</to></hop><hop><from>end</from><to>missing-c</to></hop>",
    );
    let error = convert_xml(multiple).unwrap_err();
    for expected in [
        "hop 1 has unknown source",
        "hop 1 has unknown destination",
        "hop 2 has unknown destination",
    ] {
        assert!(error.contains(expected), "{error}");
    }
    let disabled = format!("{hop}<hop><from>ghost</from><to>other</to><enabled>N</enabled></hop>");
    assert!(convert_xml(xml(&format!("{start}{end}"), &disabled)).is_ok());
}

#[test]
fn rejects_collisions_with_generated_split_action_names() {
    let xml = r#"<workflow><name>w</name><actions>
        <action><name>Start</name><type>SPECIAL</type></action>
        <action><name>check</name><type>FILES_EXIST</type><fields><field><name>a</name></field><field><name>b</name></field></fields></action>
        <action><name>check (2)</name><type>SUCCESS</type></action>
        </actions><hops><hop><from>Start</from><to>check</to><unconditional>Y</unconditional></hop></hops></workflow>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let folder = std::env::temp_dir();
    let error = convert(&file, &Project::find(&folder), &folder, &[]).unwrap_err();
    assert!(
        error.contains("generated action name") && error.contains("check (2)"),
        "{error}"
    );
}

#[test]
fn overlapping_hops_keep_original_pair_order() {
    let xml = r#"<workflow><name>w</name><actions>
          <action><name>a</name><type>SUCCESS</type></action>
          <action><name>b</name><type>SUCCESS</type></action>
          <action><name>x</name><type>SUCCESS</type></action>
          <action><name>y</name><type>SUCCESS</type></action></actions><hops>
          <hop><from>a</from><to>b</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
          <hop><from>x</from><to>y</to><enabled>Y</enabled><evaluation>N</evaluation></hop>
          <hop><from>x</from><to>y</to><enabled>Y</enabled><evaluation>N</evaluation></hop>
          <hop><from>a</from><to>b</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
          <hop><from>a</from><to>b</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
          </hops></workflow>"#;
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let folder = std::env::temp_dir();
    let error = convert(&file, &Project::find(&folder), &folder, &[]).unwrap_err();
    let pairs: Vec<_> = error
        .lines()
        .filter(|line| line.contains("overlap"))
        .collect();
    assert_eq!(pairs.len(), 4, "{error}");
    for (line, expected) in pairs
        .iter()
        .zip(["1 and 4", "1 and 5", "2 and 3", "4 and 5"])
    {
        assert!(line.contains(expected), "{error}");
    }
}

#[test]
fn wildcards_from_regexes() {
    assert_eq!(regex_to_glob(".*\\.csv").as_deref(), Some("*.csv"));
    assert_eq!(
        regex_to_glob("^売上_.*\\.xlsx$").as_deref(),
        Some("売上_*.xlsx")
    );
    assert_eq!(regex_to_glob("a.b").as_deref(), Some("a?b"));
    assert_eq!(regex_to_glob("(a|b)\\.csv"), None);
    assert_eq!(
        imported_name("${PROJECT_HOME}/x.hpl"),
        "${PROJECT_HOME}/x.hoppin.toml"
    );
}
