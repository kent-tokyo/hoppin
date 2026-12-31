use super::*;

const HPL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<pipeline>
  <info>
    <name>売上</name>
    <parameters>
      <parameter><name>INPUT_DIR</name><default_value>/data</default_value><description/></parameter>
    </parameters>
  </info>
  <order>
    <hop><from>読込</from><to>選択</to><enabled>Y</enabled></hop>
    <hop><from>選択</from><to>出力</to><enabled>N</enabled></hop>
  </order>
  <transform>
    <name>読込</name><type>CSVInput</type>
    <filename>${INPUT_DIR}/売上_%%YM%%.csv</filename>
  </transform>
  <transform><name>選択</name><type>SelectValues</type></transform>
  <transform><name>出力</name><type>TableOutput</type><connection>dwh</connection></transform>
  <transform_error_handling>
    <error><source_transform>選択</source_transform><target_transform>出力</target_transform><is_enabled>Y</is_enabled></error>
  </transform_error_handling>
</pipeline>"#;

#[test]
fn pipeline_file() {
    let p = HopFile::parse(HPL.as_bytes()).unwrap();
    assert_eq!(p.kind, Kind::Pipeline);
    assert_eq!(p.name, "売上");
    assert_eq!(p.parameters[0].default.as_deref(), Some("/data"));
    assert_eq!(p.steps.len(), 3);
    let read = p.step("読込").unwrap();
    assert_eq!(read.type_id, "CSVInput");
    assert_eq!(
        read.variables.iter().collect::<Vec<_>>(),
        ["INPUT_DIR", "YM"]
    );
    assert_eq!(p.step("出力").unwrap().connection.as_deref(), Some("dwh"));
    assert_eq!(p.enabled_hops().count(), 1);
    assert_eq!(p.error_routes, [("選択".into(), "出力".into())]);
}

#[test]
fn workflow_file() {
    let w = HopFile::parse(
            br#"<workflow><name>main</name><parameters/>
            <actions>
              <action><name>Start</name><type>SPECIAL</type></action>
              <action><name>load</name><type>PIPELINE</type><filename>${PROJECT_HOME}/load.hpl</filename></action>
              <action><name>vars</name><type>SET_VARIABLES</type><fields><field><variable_name>YM</variable_name></field></fields></action>
            </actions>
            <hops>
              <hop><from>Start</from><to>load</to><enabled>Y</enabled><evaluation>Y</evaluation><unconditional>Y</unconditional></hop>
              <hop><from>load</from><to>vars</to><enabled>Y</enabled><evaluation>N</evaluation><unconditional>N</unconditional></hop>
            </hops></workflow>"#,
        )
        .unwrap();
    assert_eq!(w.kind, Kind::Workflow);
    assert_eq!(w.step("load").unwrap().runs, ["${PROJECT_HOME}/load.hpl"]);
    assert!(w.step("vars").unwrap().sets_variables.contains("YM"));
    assert_eq!(w.hops[0].condition, Condition::Always);
    assert_eq!(w.hops[1].condition, Condition::Failure);
}

#[test]
fn canvas_notes_preserve_text_coordinates_and_hop_settings() {
    let notepads = r#"<notepads><notepad><note>日本語
 二行目 &amp; 続き </note><xloc>12</xloc><yloc>34</yloc><width>120</width><heigth>45</heigth><fontname>日本語フォント</fontname><fontbold>Y</fontbold><unknown attr="v"><nested>kept</nested></unknown></notepad><notepad><note>二つ目</note><height>20</height></notepad></notepads>"#;
    for doc in [
        format!("<pipeline><info><name>p</name></info>{notepads}</pipeline>"),
        format!("<workflow><name>w</name>{notepads}</workflow>"),
    ] {
        let file = HopFile::parse(doc.as_bytes()).unwrap();
        let mut warnings = Vec::new();
        let notes = import_canvas_notes(&file, &mut warnings);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].text, "日本語\n 二行目 & 続き ");
        assert_eq!(
            (notes[0].x, notes[0].y, notes[0].width, notes[0].height),
            (Some(24), Some(51), Some(240), Some(67))
        );
        assert_eq!(notes[1].height, Some(30));
        let original = notes[0].hop_source.as_ref().unwrap();
        assert!(original.contains("日本語フォント"));
        assert!(original.contains("\"text\":\"12\""));
        assert!(original.contains("nested"));
        assert!(warnings.iter().any(|w| w.contains("preserved")));
    }
}

#[test]
fn configured_generated_header_preserves_text_and_warns_for_other_comments() {
    let root = std::env::temp_dir().join(format!("hoppin-header-test-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("header.txt"), "License 日本語\nsecond line\n").unwrap();
    std::fs::write(root.join("project-config.json"), r#"{"config":{"variables":[{"name":"HOP_LICENSE_HEADER_FILE","value":"${PROJECT_HOME}/header.txt"}]}}"#).unwrap();
    let project = crate::project::Project::load(&root);
    let check = |xml: &str, expected: &[bool], warning: bool| {
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let mut warnings = Vec::new();
        let comments = import_source_comments(&file, &project, &root, &mut warnings);
        assert_eq!(
            comments
                .iter()
                .map(|c| c.generated_header)
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(!warnings.is_empty(), warning);
        assert_eq!(
            comments.iter().map(|c| &c.text).collect::<Vec<_>>(),
            file.source_comments
                .iter()
                .map(|c| &c.text)
                .collect::<Vec<_>>()
        );
        let mut encoded = String::new();
        hoppin_engine::definition::write_source_comments(&mut encoded, &comments);
    };
    check(
        "<!--\r\nLicense 日本語\r\nsecond line\r\n--><pipeline/>",
        &[true],
        false,
    );
    check(
        "<!--License 日本語\nsecond line + manual--><pipeline/>",
        &[false],
        true,
    );
    check(
        "<pipeline><!--License 日本語\nsecond line--></pipeline>",
        &[false],
        true,
    );
    check(
        "<!--License 日本語\nsecond line--><!--human--><pipeline/>",
        &[true, false],
        true,
    );
    check(
        "<!--License 日本語\nsecond line--><!--License 日本語\nsecond line--><pipeline/>",
        &[true, false],
        true,
    );
    std::fs::remove_file(root.join("header.txt")).unwrap();
    check(
        "<!--License 日本語\nsecond line--><pipeline/>",
        &[false],
        true,
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn kettle_sources_keep_comments_before_conversion() {
    let transform = HopFile::parse_kettle(
        b"<!-- transform note --><transformation><info><name>x</name></info></transformation>",
    )
    .unwrap();
    assert_eq!(transform.source_comments[0].text, " transform note ");
    let job = HopFile::parse_kettle(b"<job><name>x</name><!-- job note --><entries><entry><name>Start</name><type>SPECIAL</type></entry></entries></job>").unwrap();
    assert_eq!(job.source_comments[0].text, " job note ");
    assert_eq!(job.source_comments[0].parent, "/job[1]");
}

#[test]
fn not_a_hop_file() {
    let e = HopFile::parse(b"<html></html>").unwrap_err();
    assert!(e.contains("<html>"), "{e}");
}

#[test]
fn variable_references() {
    let mut v = BTreeSet::new();
    variables_in("${A}/x/${ B }%%C%% 100% and 50%% ${unclosed", &mut v);
    assert_eq!(v.into_iter().collect::<Vec<_>>(), ["A", "B", "C"]);
}

#[test]
fn kettle_job_folder_variables_are_the_jobs_own_folder() {
    let job = HopFile::parse_kettle(
        b"<job><name>x</name><entries><entry><name>Start</name><type>SPECIAL</type><start>Y</start></entry><entry><name>w</name><type>WRITE_TO_FILE</type><filename>${Internal.Job.Filename.Directory}/a</filename></entry><entry><name>v</name><type>SET_VARIABLES</type><fields><field><variable_value>${Internal.Entry.Current.Directory}/b</variable_value></field></fields></entry></entries></job>",
    )
    .unwrap();
    let text = format!("{job:?}");
    assert!(!text.contains("Internal.Job.Filename.Directory"), "{text}");
    assert!(!text.contains("Internal.Entry.Current.Directory"), "{text}");
    assert!(
        text.contains("${Internal.Entry.Current.Folder}/b"),
        "{text}"
    );
}
