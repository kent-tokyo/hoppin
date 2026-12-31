use super::*;
use crate::xml;

#[test]
fn select_timestamp_formats_common_jdbc_errors_and_keeps_other_reasons() {
    use hoppin_core::data::Value;
    use hoppin_engine::runner::{self, Capture, RunOptions};
    use std::sync::Arc;
    let input = r#"<pipeline><info><name>select errors</name></info>
          <order><hop><from>input</from><to>convert</to><enabled>Y</enabled></hop><hop><from>convert</from><to>errors</to><enabled>Y</enabled></hop></order>
          <transform><name>input</name><type>DataGrid</type><fields><field><name>x</name><type>String</type></field></fields><data><line><item>I am not a timestamp</item></line><line><item>null</item></line><line><item>2026-99-99 99:99:99</item></line></data></transform>
          <transform><name>convert</name><type>SelectValues</type><fields><meta><name>x</name><rename>x</rename><type>Timestamp</type><conversion_mask>MM-dd-yyyy HH:mm:ss</conversion_mask></meta></fields></transform>
          <transform><name>errors</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>unused</name><extention>csv</extention></file></transform>
          <transform_error_handling><error><source_transform>convert</source_transform><target_transform>errors</target_transform><is_enabled>Y</is_enabled><nr_valuename>n</nr_valuename><descriptions_valuename>description</descriptions_valuename><fields_valuename>field</fields_valuename><codes_valuename>code</codes_valuename></error></transform_error_handling>
        </pipeline>"#;
    let file = HopFile::parse(input.as_bytes()).unwrap();
    assert!(
        hop_timestamp_error_description(file.step("convert").unwrap(), &file.error_fields[0])
            .is_some()
    );
    let renamed = HopFile::parse(
        input
            .replace("<rename>x</rename>", "<rename>renamed</rename>")
            .as_bytes(),
    )
    .unwrap();
    assert!(
        hop_timestamp_error_description(renamed.step("convert").unwrap(), &renamed.error_fields[0])
            .is_none()
    );
    let collision = HopFile::parse(
        input
            .replace(
                "<nr_valuename>n</nr_valuename>",
                "<nr_valuename>x</nr_valuename>",
            )
            .as_bytes(),
    )
    .unwrap();
    assert!(
        hop_timestamp_error_description(
            collision.step("convert").unwrap(),
            &collision.error_fields[0]
        )
        .is_none()
    );
    let literal_year =
        HopFile::parse(input.replace("MM-dd-yyyy HH:mm:ss", "'yyyy'").as_bytes()).unwrap();
    assert!(
        hop_timestamp_error_description(
            literal_year.step("convert").unwrap(),
            &literal_year.error_fields[0]
        )
        .is_none()
    );
    let trimmed = HopFile::parse(
        input
            .replace(
                "<type>Timestamp</type>",
                "<type>Timestamp</type><trim_type>both</trim_type>",
            )
            .as_bytes(),
    )
    .unwrap();
    assert!(
        hop_timestamp_error_description(trimmed.step("convert").unwrap(), &trimmed.error_fields[0])
            .is_none()
    );
    let folder = std::env::temp_dir();
    let imported = convert(&file, &Project::find(&folder), &folder, &[]).unwrap();
    let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    let capture = Arc::new(Capture::new("errors"));
    runner::run(
        &definition,
        &RunOptions {
            base_dir: folder,
            capture: Some(capture.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    let schema = capture.schema.lock().unwrap().clone().unwrap();
    let rows = capture.rows.lock().unwrap();
    assert_eq!(rows.len(), 3);
    let at = |row: usize, name| rows[row][schema.index_of(name).unwrap()].clone();
    let nl = if cfg!(windows) { "\r\n" } else { "\n" };
    for (i, text) in ["I am not a timestamp", "null"].iter().enumerate() {
        let expected = format!(
            "{nl}{nl}x Timestamp : couldn't convert string [{text}] to a timestamp, expecting format [yyyy-mm-dd hh:mm:ss.ffffff]{nl}Timestamp format must be yyyy-mm-dd hh:mm:ss[.fffffffff]{nl}{nl}"
        );
        assert_eq!(at(i, "description"), Value::Text(expected));
        assert_eq!(at(i, "field"), Value::Text("x".into()));
        assert_eq!(at(i, "code"), Value::Text("SELECT001".into()));
    }
    assert!(
        at(2, "description")
            .to_string()
            .contains("does not match the pattern")
    );
}

#[test]
fn select_values_error_route_preserves_hop_error_code() {
    let input = r#"<pipeline><info><name>select errors</name></info>
          <order><hop><from>input</from><to>convert</to><enabled>Y</enabled></hop><hop><from>convert</from><to>errors</to><enabled>Y</enabled></hop></order>
          <transform><name>input</name><type>DataGrid</type><fields><field><name>x</name><type>String</type></field></fields><data><line><item>bad</item></line></data></transform>
          <transform><name>convert</name><type>SelectValues</type><fields><meta><name>x</name><rename>x</rename><type>Timestamp</type><conversion_mask>MM-dd-yyyy HH:mm:ss</conversion_mask></meta></fields></transform>
          <transform><name>errors</name><type>Dummy</type></transform>
          <transform_error_handling><error><source_transform>convert</source_transform><target_transform>errors</target_transform><is_enabled>Y</is_enabled><codes_valuename>error_codes</codes_valuename></error></transform_error_handling>
        </pipeline>"#;
    let file = HopFile::parse(input.as_bytes()).unwrap();
    let folder = std::env::temp_dir();
    let imported = convert(&file, &Project::find(&folder), &folder, &[]).unwrap();
    let toml = imported.definition.to_toml();
    assert!(toml.contains("SELECT001"), "{toml}");
    assert!(toml.contains("hop_to_timestamp"), "{toml}");
    assert!(
        imported
            .notes
            .iter()
            .any(|n| n.contains("Java overflow normalization"))
    );
    assert!(
        !imported
            .notes
            .iter()
            .any(|n| n.contains("error codes are not known"))
    );
}

#[test]
fn pipeline_import_retains_canvas_notes() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/hop/convert/売上変換.hpl");
    let xml = std::fs::read_to_string(&path).unwrap().replace("<notepads>", "<notepads><notepad><note>確認\n明細</note><xloc>48</xloc><yloc>64</yloc><width>220</width><height>60</height><fontbold>Y</fontbold></notepad>");
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = convert(&file, &Project::find(&path), path.parent().unwrap(), &[]).unwrap();
    assert_eq!(imported.definition.canvas_notes[0].text, "確認\n明細");
    // The web editor shows every setting of this note.
    assert!(!imported.notes.iter().any(|n| n.contains("canvas note")));
    let saved = imported.definition.to_toml();
    let reopened = hoppin_engine::definition::parse(&saved).unwrap();
    assert_eq!(reopened.canvas_notes, imported.definition.canvas_notes);
    assert!(
        reopened.canvas_notes[0]
            .hop_source
            .as_ref()
            .unwrap()
            .contains("fontbold")
    );
}

#[test]
fn hop_step_description_survives_conversion() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/hop/convert/売上変換.hpl");
    let xml = std::fs::read_to_string(&path).unwrap().replacen("<description/>", "<description>全体</description>", 1)
            .replace("<name>売上CSV</name>\n    <type>CSVInput</type>\n    <description/>", "<name>売上CSV</name>\n    <type>CSVInput</type>\n    <description>説明\n二行目 &amp; 注意 </description>");
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let imported = convert(&file, &Project::find(&path), path.parent().unwrap(), &[]).unwrap();
    let result = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    let note = &result
        .steps
        .iter()
        .find(|step| step.name == "売上CSV")
        .unwrap()
        .note;
    assert_eq!(note.as_deref(), Some("説明\n二行目 & 注意 "));
}

#[test]
fn system_info_import_runs_as_source_and_per_input_row() {
    use hoppin_core::data::Value;
    use std::sync::Arc;
    let dir = std::env::temp_dir().join(format!("hoppin-system-info-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("system.hpl");
    let fields = [
        ("day_start", "today start"),
        ("day_end", "today end"),
        ("tomorrow", "tomorrow start"),
        ("month_start", "this month start"),
        ("month_end", "this month end"),
        ("now", "system date (variable)"),
    ]
    .into_iter()
    .map(|(name, kind)| format!("<field><name>{name}</name><type>{kind}</type></field>"))
    .collect::<String>();
    let run = |input: &str, input_hop: &str, fields: &str| {
        let xml = format!(
            r#"<pipeline><info><name>system</name></info><order>{input_hop}
<hop><from>info</from><to>out</to><enabled>Y</enabled></hop></order>{input}
<transform><name>info</name><type>SystemInfo</type><fields>{fields}</fields></transform>
<transform><name>out</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>out</name><extention>csv</extention></file></transform></pipeline>"#
        );
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let imported = convert(&file, &Project::find(&path), &dir, &[]).unwrap();
        let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
        let capture = Arc::new(hoppin_engine::runner::Capture::new("out"));
        let options = hoppin_engine::runner::RunOptions {
            base_dir: dir.clone(),
            capture: Some(capture.clone()),
            ..Default::default()
        };
        hoppin_engine::runner::run(&definition, &options).unwrap();
        let schema = capture.schema.lock().unwrap().clone().unwrap();
        let rows = capture.rows.lock().unwrap().clone();
        (schema, rows)
    };
    let (schema, rows) = run("", "", &fields);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        schema
            .fields
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        [
            "day_start",
            "day_end",
            "tomorrow",
            "month_start",
            "month_end",
            "now"
        ]
    );
    let timestamps: Vec<_> = rows[0]
        .iter()
        .map(|value| match value {
            Value::Timestamp(t) => *t,
            other => panic!("expected timestamp, got {other:?}"),
        })
        .collect();
    assert_eq!(
        (
            timestamps[0].hour,
            timestamps[0].minute,
            timestamps[0].second,
            timestamps[0].nanos
        ),
        (0, 0, 0, 0)
    );
    assert_eq!(timestamps[0].date, timestamps[1].date);
    assert_eq!(
        (
            timestamps[1].hour,
            timestamps[1].minute,
            timestamps[1].second,
            timestamps[1].nanos
        ),
        (23, 59, 59, 999_000_000)
    );
    assert!(timestamps[2].date > timestamps[0].date);
    assert_eq!(timestamps[3].date.day, 1);
    assert_eq!(timestamps[3].date.month, timestamps[4].date.month);
    assert_eq!((timestamps[4].hour, timestamps[4].nanos), (23, 999_000_000));
    assert_eq!(timestamps[5].nanos % 1_000_000, 0);
    let month_fields = [
        "last month start",
        "last month end",
        "this month start",
        "this month end",
        "next month start",
        "next month end",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, kind)| format!("<field><name>m{i}</name><type>{kind}</type></field>"))
    .collect::<String>();
    let (_, month_rows) = run("", "", &month_fields);
    let months: Vec<_> = month_rows[0]
        .iter()
        .map(|value| match value {
            Value::Timestamp(t) => *t,
            other => panic!("expected timestamp, got {other:?}"),
        })
        .collect();
    for pair in months.as_chunks::<2>().0 {
        assert_eq!(pair[0].date.day, 1);
        assert_eq!(
            (pair[0].date.year, pair[0].date.month),
            (pair[1].date.year, pair[1].date.month)
        );
        assert!(pair[0] < pair[1]);
        assert_eq!(
            (pair[1].hour, pair[1].minute, pair[1].second, pair[1].nanos),
            (23, 59, 59, 999_000_000)
        );
    }
    assert!(months[0] < months[2] && months[2] < months[4]);
    let input = r#"<transform><name>grid</name><type>DataGrid</type><fields><field><name>item</name><type>String</type></field></fields><data><line><item>A</item></line><line><item>B</item></line></data></transform>"#;
    let hop = "<hop><from>grid</from><to>info</to><enabled>Y</enabled></hop>";
    let (_, rows) = run(
        input,
        hop,
        "<field><name>date</name><type>today start</type></field>",
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][0], Value::Text("A".into()));
    assert_eq!(rows[1][0], Value::Text("B".into()));
    let empty =
        r#"<transform><name>grid</name><type>RowGenerator</type><limit>1</limit></transform>"#;
    let (schema, rows) = run(
        empty,
        hop,
        "<field><name>row</name><type>today start</type></field>",
    );
    assert_eq!(schema.fields.len(), 1);
    assert_eq!(schema.fields[0].name, "row");
    assert!(matches!(rows[0][0], Value::Timestamp(_)));
    let unsupported = HopFile::parse(b"<pipeline><info><name>x</name></info><transform><name>info</name><type>SystemInfo</type><fields><field><name>t</name><type>end date range</type></field></fields></transform></pipeline>").unwrap();
    assert!(
        convert(&unsupported, &Project::find(&path), &dir, &[])
            .unwrap_err()
            .contains("end date range")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hop_canvas_positions_become_the_layout() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/hop/convert/売上変換.hpl");
    let d = import(&path, &[]).unwrap().definition;
    assert!(!d.layout.is_empty());
    for s in &d.steps {
        assert!(
            d.layout.iter().any(|(n, _)| n == &s.name),
            "{} has no place",
            s.name
        );
    }
    assert!(d.to_toml().contains("[layout]"));
}

#[test]
fn a_crowded_drawing_is_spread_so_that_cards_do_not_cover_each_other() {
    let mut layout = vec![
        ("a".to_string(), (0, 0)),
        ("b".to_string(), (100, 0)),
        ("c".to_string(), (100, 48)),
    ];
    spread(&mut layout, &mut []);
    for (i, (_, a)) in layout.iter().enumerate() {
        for (_, b) in &layout[i + 1..] {
            assert!(
                a.0.abs_diff(b.0) >= 200 || a.1.abs_diff(b.1) >= 96,
                "{layout:?}"
            );
        }
    }
    let mut roomy = vec![("a".to_string(), (0, 0)), ("b".to_string(), (256, 0))];
    spread(&mut roomy, &mut []);
    assert_eq!(roomy[1].1, (256, 0));
}

/// Fixes found when Hop's unit tests were compared by type: fixed
/// decimals in a data grid, an empty mapped value is NULL, a forced
/// enclosure, and rounding with a number-to-text mask.
#[test]
fn hop_value_formats() {
    let dir = std::env::temp_dir().join(format!("hoppin-fmt-imp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("fmt.hpl");
    std::fs::write(
            &hpl,
            r#"<pipeline><info><name>fmt</name></info>
<order><hop><from>grid</from><to>map</to><enabled>Y</enabled></hop>
<hop><from>map</from><to>join</to><enabled>Y</enabled></hop>
<hop><from>join</from><to>mask</to><enabled>Y</enabled></hop>
<hop><from>mask</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>out</name><type>Dummy</type></transform>
<transform><name>grid</name><type>DataGrid</type>
  <fields><field><name>code</name><type>String</type></field>
  <field><name>price</name><type>Number</type><format>0.00</format></field></fields>
  <data><line><item>A</item><item>2.50</item></line></data></transform>
<transform><name>map</name><type>ValueMapper</type>
  <field_to_use>code</field_to_use><target_field>label</target_field>
  <fields><field><source_value>A</source_value><target_value/></field>
  <field><source_value>B</source_value><target_value>b</target_value></field></fields></transform>
<transform><name>join</name><type>ConcatFields</type>
  <ConcatFields><targetFieldName>line</targetFieldName><removeSelectedFields>N</removeSelectedFields></ConcatFields>
  <enclosure>#</enclosure><force_enclosure>Y</force_enclosure><separator>;</separator>
  <fields><field><name>code</name><type>String</type></field></fields></transform>
<transform><name>mask</name><type>SelectValues</type>
  <fields><select_unspecified>Y</select_unspecified>
  <meta><name>price</name><rename>price</rename><type>String</type>
  <conversion_mask>#.0</conversion_mask><roundingType>up</roundingType></meta></fields></transform>
</pipeline>"#,
        )
        .unwrap();
    let toml = import(&hpl, &[]).unwrap().definition.to_toml();
    for want in [
        r#"price = "decimal(38,2)""#,
        r#"label = "null_if(label, '')""#,
        r###"replace(to_text(code), "#", "##")"###,
        r#"price = "to_text(round_up(price, 1), 1)""#,
    ] {
        assert!(toml.contains(want), "{want} missing in\n{toml}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Hop's outputs pass their rows on, and a transform whose rows go
/// nowhere drops them: both import as a pipeline Hoppin runs.
#[test]
fn rows_after_outputs_and_dead_ends() {
    let dir = std::env::temp_dir().join(format!("hoppin-ends-imp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("ends.hpl");
    std::fs::write(
            &hpl,
            r#"<pipeline><info><name>ends</name></info>
<order><hop><from>grid</from><to>out</to><enabled>Y</enabled></hop>
<hop><from>out</from><to>count</to><enabled>Y</enabled></hop>
<hop><from>grid</from><to>keep</to><enabled>Y</enabled></hop></order>
<transform><name>grid</name><type>DataGrid</type><distribute>N</distribute>
  <fields><field><name>code</name><type>String</type></field></fields>
  <data><line><item>A</item></line><line><item>B</item></line></data></transform>
<transform><name>out</name><type>TextFileOutput</type><separator>,</separator>
  <header>Y</header><file><name>out</name><extention>csv</extention></file>
  <fields><field><name>code</name><type>String</type></field></fields></transform>
<transform><name>count</name><type>GroupBy</type><all_rows>N</all_rows>
  <fields><field><aggregate>n</aggregate><subject>code</subject><type>COUNT_ALL</type></field></fields></transform>
<transform><name>keep</name><type>SelectValues</type>
  <fields><field><name>code</name></field></fields></transform>
</pipeline>"#,
        )
        .unwrap();
    let d = import(&hpl, &[]).unwrap().definition;
    d.order().unwrap();
    let hop = |a: &str, b: &str| d.links().iter().any(|h| h.from == a && h.to == b);
    assert!(
        hop("grid", "out (columns)") && hop("grid", "count"),
        "{:?}",
        d.links()
    );
    assert!(!d.links().iter().any(|h| h.from == "out"));
    // Without a group, `count` is followed by the steps that drop its row
    // for no input.
    assert!(
        hop("count (drop row count)", "count (drop row count) (end)") && hop("keep", "keep (end)")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// An input that reads the files a Get file names lists reads them
/// itself; the listing transforms are left out.
#[test]
fn file_names_from_get_file_names() {
    let dir = std::env::temp_dir().join(format!("hoppin-fold-imp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("fold.hpl");
    std::fs::write(
        &hpl,
        r#"<pipeline><info><name>fold</name></info>
<order><hop><from>list</from><to>only name</to><enabled>Y</enabled></hop>
<hop><from>only name</from><to>read</to><enabled>Y</enabled></hop>
<hop><from>read</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>list</name><type>GetFileNames</type><description>一覧の説明</description>
  <file><name>data</name><filemask>.*\.csv</filemask></file></transform>
<transform><name>only name</name><type>SelectValues</type><description>選択の説明</description>
  <fields><field><name>filename</name></field></fields></transform>
<transform><name>read</name><type>TextFileInput2</type><description>読込の説明</description>
  <accept_filenames>Y</accept_filenames><accept_field>filename</accept_field>
  <file_type>CSV</file_type><separator>;</separator><header>Y</header>
  <fields><field><name>a</name><type>String</type></field></fields></transform>
<transform><name>out</name><type>Dummy</type></transform>
</pipeline>"#,
    )
    .unwrap();
    let d = import(&hpl, &[]).unwrap().definition;
    let note = d
        .steps
        .iter()
        .find(|s| s.name == "read")
        .unwrap()
        .note
        .as_deref()
        .unwrap();
    assert!(note.contains("読込の説明"));
    assert!(note.contains("一覧の説明"));
    assert!(note.contains("選択の説明"));
    let toml = d.to_toml();
    assert!(toml.contains(r#"file = "data/*.csv""#), "{toml}");
    assert!(
        !d.steps
            .iter()
            .any(|s| s.name == "list" || s.name == "only name"),
        "{toml}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn join_rows_becomes_cross_join_and_filter() {
    let dir = std::env::temp_dir().join(format!("hoppin-joinrows-imp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("jr.hpl");
    std::fs::write(
            &hpl,
            r#"<pipeline><info><name>jr</name></info>
<order><hop><from>a</from><to>j</to><enabled>Y</enabled></hop>
<hop><from>b</from><to>j</to><enabled>Y</enabled></hop>
<hop><from>j</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>a</name><type>DataGrid</type>
  <fields><field><name>x</name><type>Integer</type></field></fields>
  <data><line><item>1</item></line><line><item>3</item></line></data></transform>
<transform><name>b</name><type>DataGrid</type>
  <fields><field><name>lo</name><type>Integer</type></field></fields>
  <data><line><item>2</item></line></data></transform>
<transform><name>j</name><type>JoinRows</type><main>b</main>
  <compare><condition><negated>N</negated><leftvalue>x</leftvalue><function>&gt;</function><rightvalue>lo</rightvalue><conditions/></condition></compare></transform>
<transform><name>out</name><type>Dummy</type></transform>
</pipeline>"#,
        )
        .unwrap();
    let d = import(&hpl, &[]).unwrap().definition;
    let toml = d.to_toml();
    assert!(toml.contains(r#"how = "cross""#), "{toml}");
    assert!(toml.contains(r#"left = "b (types)""#), "{toml}");
    assert!(
        toml.contains(r#"condition = "(x > lo or (x is not null and lo is null))""#),
        "{toml}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn checksum_and_text_types() {
    let dir = std::env::temp_dir().join(format!("hoppin-checksum-imp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("cs.hpl");
    std::fs::write(
            &hpl,
            r#"<pipeline><info><name>cs</name></info>
<order><hop><from>a</from><to>sum</to><enabled>Y</enabled></hop>
<hop><from>sum</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>a</name><type>DataGrid</type>
  <fields><field><name>id</name><type>UUID</type></field><field><name>doc</name><type>JSON</type></field></fields>
  <data><line><item>6f1c</item><item>{}</item></line></data></transform>
<transform><name>sum</name><type>CheckSum</type><checksumtype>SHA-256</checksumtype>
  <fields><field><name>id</name></field><field><name>doc</name></field></fields>
  <resultType>hexadecimal</resultType><resultfieldName>h</resultfieldName></transform>
<transform><name>out</name><type>Dummy</type></transform>
</pipeline>"#,
        )
        .unwrap();
    let d = import(&hpl, &[]).unwrap().definition;
    let toml = d.to_toml();
    assert!(
        toml.contains(r#"h = "sha256(hop_to_string(id, 'java'), hop_to_string(doc, 'java'))""#),
        "{toml}"
    );
    assert!(!toml.contains("uuid"), "{toml}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn enhanced_json_official_grouping_golden() {
    use hoppin_core::data::{DataType, Field, Row, Schema, Value};
    use hoppin_engine::{Outcome, Transform};
    let project = std::path::PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let source = crate::model::HopFile::read(
        &project.join("0068-enhanced-json-output-grouping-unit-testing.hpl"),
    )
    .unwrap();
    let input =
        std::fs::read_to_string(project.join("datasets/input-enhanced-json-test.csv")).unwrap();
    for (step, golden) in [
        (
            "json array of multiple results",
            "golden-json-grouped-output.csv",
        ),
        (
            "single json result with value array",
            "golden-json-grouped-single-item-output.csv",
        ),
    ] {
        let config = enhanced_json(source.step(step).unwrap()).unwrap();
        let mut t = hoppin_engine::json_group::JsonGroup::new(config);
        t.output_schema(&Schema::new(vec![
            Field::new("group", DataType::String),
            Field::new("value", DataType::Integer),
        ]))
        .unwrap();
        let mut actual = Vec::new();
        for (i, line) in input.lines().skip(1).enumerate() {
            let (group, value) = line.split_once(',').unwrap();
            let row = Row {
                row: i as u64 + 1,
                values: vec![
                    Value::Text(group.into()),
                    Value::Int(value.parse().unwrap()),
                ],
            };
            if let Outcome::Keep(row) = t.apply(row).unwrap() {
                actual.push(row);
            }
        }
        actual.extend(t.finish().unwrap().map(Result::unwrap));
        let expected = std::fs::read_to_string(project.join("datasets").join(golden)).unwrap();
        let expected: Vec<_> = expected
            .lines()
            .skip(1)
            .map(|line| {
                let (group, json) = line.split_once(',').unwrap();
                (
                    group.trim().to_string(),
                    serde_json::from_str::<serde_json::Value>(&json.replace(';', ",")).unwrap(),
                )
            })
            .collect();
        assert_eq!(actual.len(), expected.len(), "{step}");
        for (row, (group, json)) in actual.iter().zip(expected) {
            assert_eq!(row.values[0], Value::Text(group));
            let Value::Text(text) = &row.values[1] else {
                panic!("JSON output is not text")
            };
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(text).unwrap(),
                json,
                "{step}"
            );
        }
    }
}

#[test]
fn enhanced_json_value_import_runs_and_rejects_file_mode() {
    let dir = std::env::temp_dir().join(format!("hoppin-json-group-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("json.hpl");
    let xml = r#"<pipeline><info><name>json</name></info>
<order><hop><from>source</from><to>json</to><enabled>Y</enabled></hop>
<hop><from>json</from><to>output</to><enabled>Y</enabled></hop></order>
<transform><name>source</name><type>DataGrid</type><fields>
<field><name>group</name><type>String</type></field><field><name>value</name><type>String</type></field>
</fields><data><line><item>a</item><item>東京</item></line><line><item>a</item><item>大阪</item></line>
<line><item>b</item><item>札幌</item></line></data></transform>
<transform><name>json</name><type>EnhancedJsonOutput</type><outputValue>result</outputValue>
<jsonBloc>result</jsonBloc><operation_type>outputvalue</operation_type><use_arrays_with_single_instance>N</use_arrays_with_single_instance>
<use_single_item_per_group>N</use_single_item_per_group><json_prittified>N</json_prittified>
<key_fields><key_field><key_field_name>group</key_field_name></key_field></key_fields>
<fields><field><name>value</name><element>value</element><json_fragment>N</json_fragment><remove_if_blank>N</remove_if_blank></field></fields></transform>
<transform><name>output</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file><separator>,</separator><enclosure>"</enclosure><enclosure_fix_disabled>N</enclosure_fix_disabled><header>Y</header></transform>
</pipeline>"#;
    std::fs::write(&path, xml).unwrap();
    let imported = import(&path, &[]).unwrap();
    let toml = imported.definition.to_toml();
    let definition =
        hoppin_engine::definition::parse(&toml).unwrap_or_else(|e| panic!("{e}\n{toml}"));
    let options = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    let result = hoppin_engine::runner::run(&definition, &options).unwrap();
    assert_eq!(result.report.rejected, 0);
    let csv = std::fs::read_to_string(dir.join("out.csv")).unwrap();
    assert!(
        csv.contains(r#"a,"{""result"":[{""value"":""東京""},{""value"":""大阪""}]}""#),
        "{csv}"
    );
    assert!(
        csv.contains(r#"b,"{""result"":{""value"":""札幌""}}""#),
        "{csv}"
    );
    std::fs::write(
        &path,
        xml.replace(
            "<operation_type>outputvalue</operation_type>",
            "<operation_type>both</operation_type>",
        ),
    )
    .unwrap();
    assert!(
        import(&path, &[])
            .unwrap_err()
            .contains("combined output is not supported")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pentaho_group_by_import_runs_sorted_groups() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-group-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xml = br#"<transformation><info><name>groups</name></info>
<order><hop><from>source</from><to>group</to><enabled>Y</enabled></hop>
<hop><from>group</from><to>output</to><enabled>Y</enabled></hop></order>
<step><name>source</name><type>DataGrid</type><fields>
<field><name>city</name><type>String</type></field><field><name>amount</name><type>Integer</type></field>
</fields><data><line><item>Osaka</item><item>2</item></line><line><item>Osaka</item><item>4</item></line>
<line><item>Tokyo</item><item>3</item></line></data></step>
<step><name>group</name><type>GroupBy</type><all_rows>N</all_rows><ignore_aggregate>N</ignore_aggregate>
<add_linenr>N</add_linenr><give_back_row>N</give_back_row><group><field><name>city</name></field></group>
<fields><field><aggregate>total</aggregate><subject>amount</subject><type>SUM</type></field>
<field><aggregate>count</aggregate><type>COUNT_ANY</type></field></fields></step>
<step><name>output</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file>
<separator>,</separator><header>Y</header></step></transformation>"#;
    let file = HopFile::parse_kettle(xml).unwrap();
    let ignored = String::from_utf8(xml.to_vec()).unwrap().replace(
        "<ignore_aggregate>N</ignore_aggregate>",
        "<ignore_aggregate>Y</ignore_aggregate>",
    );
    assert!(
        HopFile::parse_kettle(ignored.as_bytes())
            .unwrap_err()
            .contains("ignore aggregate")
    );
    let project = Project::find(&dir.join("groups.ktr"));
    let imported = convert(&file, &project, &dir, &[]).unwrap();
    let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    let options = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    let result = hoppin_engine::runner::run(&definition, &options).unwrap();
    assert_eq!(result.report.rejected, 0);
    let csv = std::fs::read_to_string(dir.join("out.csv")).unwrap();
    assert!(csv.contains("Osaka,6,2"), "{csv}");
    assert!(csv.contains("Tokyo,3,1"), "{csv}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hop_csv_without_declared_fields_is_partial() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-csv-no-fields-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("csv.hpl");
    for fields in ["", "<fields/>", "<fields></fields>"] {
        std::fs::write(&path, format!(r#"<pipeline><info><name>csv</name></info>
<order><hop><from>in</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>in</name><type>CSVInput</type><filename>input.csv</filename>{fields}</transform>
<transform><name>out</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file></transform></pipeline>"#)).unwrap();
        let imported = import(&path, &[]).unwrap();
        assert!(
            imported
                .notes
                .iter()
                .any(|note| note.contains(UNDECLARED_CSV_FIELDS))
        );
        let report = crate::analyze::analyze(&path, &[]).unwrap();
        assert_eq!(report.files[0].status, crate::analyze::Status::Partial);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hop_csv_maps_headers_and_casts_plain_types() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-csv-types-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("input.csv"),
        "other,code,extra,city\nx,12,y,Tokyo\n",
    )
    .unwrap();
    let path = dir.join("csv.hpl");
    std::fs::write(&path, r#"<pipeline><info><name>csv</name></info>
<order><hop><from>in</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>in</name><type>CSVInput</type><filename>input.csv</filename><separator>,</separator><header>Y</header>
<fields><field><name>city</name><type>String</type></field><field><name>code</name><type>Integer</type></field><field><name>fallback</name><type>String</type></field></fields></transform>
<transform><name>out</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file><separator>,</separator><header>Y</header></transform></pipeline>"#).unwrap();
    let imported = import(&path, &[]).unwrap();
    assert!(imported.notes.iter().any(|n| n.contains("NULL markers")));
    let toml = imported.definition.to_toml();
    let mut definition = hoppin_engine::definition::parse(&toml).unwrap();
    definition
        .steps
        .iter_mut()
        .find(|s| s.name == "out")
        .unwrap()
        .kind = StepKind::JsonOutput {
        file: "out.json".into(),
        format: Some("lines".into()),
    };
    let opts = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    let result = hoppin_engine::runner::run(&definition, &opts).unwrap();
    assert_eq!(result.report.rejected, 0);
    let output = std::fs::read_to_string(dir.join("out.json")).unwrap();
    let row: serde_json::Value = serde_json::from_str(output.trim()).unwrap();
    assert_eq!(
        row,
        serde_json::json!({"city":"Tokyo","code":12,"fallback":"x"})
    );
    let original = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        original.replacen("<header>Y</header>", "<header>N</header>", 1),
    )
    .unwrap();
    std::fs::write(dir.join("input.csv"), "Tokyo,12,x\n").unwrap();
    let no_header = import(&path, &[]).unwrap();
    let mut no_header = hoppin_engine::definition::parse(&no_header.definition.to_toml()).unwrap();
    no_header
        .steps
        .iter_mut()
        .find(|s| s.name == "out")
        .unwrap()
        .kind = StepKind::JsonOutput {
        file: "out.json".into(),
        format: Some("lines".into()),
    };
    let result = hoppin_engine::runner::run(&no_header, &opts).unwrap();
    assert_eq!(result.report.rejected, 0);
    let output = std::fs::read_to_string(dir.join("out.json")).unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(output.trim()).unwrap(),
        serde_json::json!({"city":"Tokyo","code":12,"fallback":"x"})
    );
    std::fs::write(&path, original).unwrap();
    let source = std::fs::read_to_string(&path).unwrap().replace(
        "<type>Integer</type>",
        "<type>Integer</type><format>0000</format>",
    );
    std::fs::write(&path, source).unwrap();
    // The format reads the field; it does not need a note.
    let formatted = import(&path, &[]).unwrap();
    assert!(!formatted.notes.iter().any(|n| n.contains("not applied")));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pentaho_csv_input_maps_types_and_internal_directory() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-csv-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("files")).unwrap();
    std::fs::write(
        dir.join("files/input.csv"),
        "other;id;name\nignored;12;東京\n",
    )
    .unwrap();
    let path = dir.join("source.ktr");
    let xml = r#"<transformation><info><name>csv</name></info>
<order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order>
<step><name>input</name><type>CsvInput</type><filename>${Internal.Transformation.Filename.Directory}/files/input.csv</filename><separator>;</separator><enclosure>"</enclosure><header>Y</header>
<fields><field><name>name</name><type>String</type></field><field><name>id</name><type>Integer</type></field></fields></step>
<step><name>output</name><type>TextFileOutput</type><format>Unix</format><file><name>${Internal.Transformation.Filename.Directory}/result</name><extention>csv</extention></file><separator>,</separator><header>Y</header></step></transformation>"#;
    std::fs::write(&path, xml).unwrap();
    let source = HopFile::parse_kettle(xml.as_bytes()).unwrap();
    let project = Project::find(&path);
    let imported = convert(&source, &project, &dir, &[]).unwrap();
    let toml = imported.definition.to_toml();
    assert!(!toml.contains("Internal.Transformation.Filename.Directory"));
    assert!(toml.contains("${HOPPIN_DIR}"));
    let def = hoppin_engine::definition::parse(&toml).unwrap();
    let opts = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    let result = hoppin_engine::runner::run(&def, &opts).unwrap();
    assert_eq!(result.report.rejected, 0);
    assert_eq!(
        std::fs::read_to_string(dir.join("result.csv")).unwrap(),
        "name,id\n東京,12\n"
    );
    for (bad, expected) in [
        (
            xml.replace(r#"<enclosure>"</enclosure>"#, "<enclosure>'</enclosure>"),
            "double-quote enclosure",
        ),
        (
            xml.replace(
                "<header>Y</header>",
                "<header>Y</header><rownum_field>row</rownum_field>",
            ),
            "rownum_field",
        ),
        (
            xml.replace(
                "<header>Y</header>",
                "<header>Y</header><include_filename>Y</include_filename>",
            ),
            "include_filename",
        ),
    ] {
        assert!(
            HopFile::parse_kettle(bad.as_bytes())
                .unwrap_err()
                .contains(expected)
        );
    }
    let literal = r#"<transformation><step><name>grid</name><type>DataGrid</type><fields><field><name>text</name><type>String</type></field></fields><data><line><item>${Internal.Transformation.Filename.Directory}</item></line></data></step></transformation>"#;
    let parsed = HopFile::parse_kettle(literal.as_bytes()).unwrap();
    assert_eq!(
        parsed.steps[0]
            .element
            .child("data")
            .unwrap()
            .child("line")
            .unwrap()
            .child("item")
            .unwrap()
            .text,
        "${Internal.Transformation.Filename.Directory}"
    );
    // Missing header is false in Pentaho's XML loader.
    let no_header = xml.replacen("<header>Y</header>", "", 1);
    std::fs::write(dir.join("files/input.csv"), "東京;12\n").unwrap();
    let source = HopFile::parse_kettle(no_header.as_bytes()).unwrap();
    let imported = convert(&source, &project, &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    assert_eq!(
        hoppin_engine::runner::run(&def, &opts)
            .unwrap()
            .report
            .rejected,
        0
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("result.csv")).unwrap(),
        "name,id\n東京,12\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_JSON pointing to the pinned Hop JSON integration project"]
fn enhanced_json_official_grouped_file_examples() {
    use hoppin_core::data::{DataType, Field, Row, Schema, Value};
    let project =
        std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_JSON").expect("set HOPPIN_HOP_JSON"));
    let source =
        crate::model::HopFile::read(&project.join("0019-enhanced-json-output-grouped-file.hpl"))
            .unwrap();
    let dir = std::env::temp_dir().join(format!("hoppin-json-file-golden-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let expected = r#"[{"group":"a","rows":[{"id":1,"name":"x1"},{"id":2,"name":"x2"}]},{"group":"b","rows":[{"id":3,"name":"x3"},{"id":4}]},{"group":"c","rows":{"id":5,"name":"x5"}}]"#;
    for (step, wrapped) in [
        ("write to file", false),
        ("write to file with a JSON block", true),
    ] {
        let config = enhanced_json(source.step(step).unwrap()).unwrap();
        let target = dir.join(if wrapped { "block.json" } else { "plain.json" });
        let mut writer = hoppin_engine::json_group::JsonFile::new(
            target.clone(),
            config,
            vec!["group".into()],
            false,
            true,
        )
        .unwrap();
        writer
            .begin(&Schema::new(vec![
                Field::new("grp", DataType::String),
                Field::new("id", DataType::Integer),
                Field::new("name", DataType::String),
            ]))
            .unwrap();
        for (i, (group, name)) in [
            ("a", Some("x1")),
            ("a", Some("x2")),
            ("b", Some("x3")),
            ("b", None),
            ("c", Some("x5")),
        ]
        .into_iter()
        .enumerate()
        {
            writer
                .write(&Row {
                    row: i as u64 + 1,
                    values: vec![
                        Value::Text(group.into()),
                        Value::Int(i as i64 + 1),
                        name.map(|s| Value::Text(s.into())).unwrap_or(Value::Null),
                    ],
                })
                .unwrap();
        }
        writer.finish().unwrap();
        writer.into_file().unwrap().commit().unwrap();
        let result = std::fs::read_to_string(target).unwrap();
        assert_eq!(
            result,
            if wrapped {
                format!(r#"{{"data":{expected}}}"#)
            } else {
                expected.into()
            }
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn enhanced_json_file_import_writes_groups_and_forwards_rows() {
    let dir = std::env::temp_dir().join(format!("hoppin-json-file-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("json.hpl");
    std::fs::write(&path, r#"<pipeline><info><name>json</name></info>
<order><hop><from>source</from><to>json</to><enabled>Y</enabled></hop><hop><from>json</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>source</name><type>DataGrid</type><fields><field><name>group</name><type>String</type></field><field><name>value</name><type>Integer</type></field></fields>
<data><line><item>a</item><item>1</item></line><line><item>a</item><item>2</item></line><line><item>b</item><item>3</item></line></data></transform>
<transform><name>json</name><type>EnhancedJsonOutput</type><outputValue>rows</outputValue><jsonBloc>data</jsonBloc><operation_type>writetofile</operation_type><encoding>UTF-8</encoding>
<file><name>grouped</name><extention>json</extention><split_output_after>0</split_output_after><create_parent_folder>Y</create_parent_folder></file>
<key_fields><key_field><key_field_name>group</key_field_name><key_field_element>category</key_field_element></key_field></key_fields>
<fields><field><name>value</name><element>value</element></field></fields></transform>
<transform><name>out</name><type>TextFileOutput</type><file><name>rows</name><extention>csv</extention></file><separator>,</separator><header>Y</header></transform></pipeline>"#).unwrap();
    let imported = import(&path, &[]).unwrap();
    let toml = imported.definition.to_toml();
    let definition =
        hoppin_engine::definition::parse(&toml).unwrap_or_else(|e| panic!("{e}\n{toml}"));
    let options = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    let result = hoppin_engine::runner::run(&definition, &options).unwrap();
    assert_eq!(result.report.rejected, 0);
    let actual: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("grouped.json")).unwrap()).unwrap();
    let expected = serde_json::json!({"data":[{"category":"a","rows":[{"value":1},{"value":2}]},{"category":"b","rows":{"value":3}}]});
    assert_eq!(actual, expected);
    let csv = std::fs::read_to_string(dir.join("rows.csv")).unwrap();
    assert!(
        csv.contains("a,1") && csv.contains("a,2") && csv.contains("b,3"),
        "{csv}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn detect_last_row_import_runs() {
    let dir = std::env::temp_dir().join(format!("hoppin-last-row-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("last.hpl");
    std::fs::write(&hpl, r#"<pipeline><info><name>last</name></info>
<order><hop><from>source</from><to>last</to><enabled>Y</enabled></hop>
<hop><from>last</from><to>output</to><enabled>Y</enabled></hop></order>
<transform><name>source</name><type>DataGrid</type>
<fields><field><name>name</name><type>String</type></field></fields>
<data><line><item>東京</item></line><line><item>大阪</item></line></data></transform>
<transform><name>last</name><type>DetectLastRow</type><resultfieldname>last</resultfieldname></transform>
<transform><name>output</name><type>TextFileOutput</type>
<file><name>out</name><extention>csv</extention></file><separator>,</separator><header>Y</header></transform>
</pipeline>"#).unwrap();
    let imported = import(&hpl, &[]).unwrap();
    let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    let options = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    let result = hoppin_engine::runner::run(&definition, &options).unwrap();
    assert_eq!(result.report.rejected, 0);
    let csv = std::fs::read_to_string(dir.join("out.csv")).unwrap();
    assert!(csv.contains("東京,N"), "{csv}");
    assert!(csv.contains("大阪,Y"), "{csv}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn calculator_base64_decode_preserves_declared_types_and_dependencies() {
    let dir = std::env::temp_dir().join(format!("hoppin-calculator-types-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("typed.hpl");
    std::fs::write(&hpl, r#"<pipeline><info><name>typed</name></info>
<order><hop><from>source</from><to>calc</to><enabled>Y</enabled></hop><hop><from>calc</from><to>output</to><enabled>Y</enabled></hop></order>
<transform><name>source</name><type>DataGrid</type><fields><field><name>b</name><type>String</type></field><field><name>i</name><type>String</type></field><field><name>n</name><type>String</type></field></fields><data><line><item>ZmFsc2U=</item><item>MTIz</item><item>MTIuMzQ=</item></line></data></transform>
<transform><name>calc</name><type>Calculator</type>
<calculation><calc_type>BASE64_DECODE</calc_type><field_name>flag</field_name><field_a>b</field_a><value_type>Boolean</value_type></calculation>
<calculation><calc_type>BASE64_DECODE</calc_type><field_name>count</field_name><field_a>i</field_a><value_type>Integer</value_type></calculation>
<calculation><calc_type>BASE64_DECODE</calc_type><field_name>amount</field_name><field_a>n</field_a><value_type>Number</value_type></calculation>
<calculation><calc_type>ADD</calc_type><field_name>double</field_name><field_a>count</field_a><field_b>count</field_b><value_type>Integer</value_type></calculation></transform>
<transform><name>output</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file><separator>,</separator><header>Y</header></transform></pipeline>"#).unwrap();
    let imported = import(&hpl, &[]).unwrap();
    let toml = imported.definition.to_toml();
    assert!(toml.contains("to_boolean(base64_decode(b))"));
    assert!(toml.contains("to_integer(base64_decode(i))"));
    assert!(toml.contains("to_float(base64_decode(n))"));
    let definition = hoppin_engine::definition::parse(&toml).unwrap();
    let options = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    let result = hoppin_engine::runner::run(&definition, &options).unwrap();
    assert_eq!(result.report.rejected, 0);
    let csv = std::fs::read_to_string(dir.join("out.csv")).unwrap();
    assert!(csv.contains("N,123,12.34,246"), "{csv}");
    let xml = std::fs::read_to_string(&hpl).unwrap().replace(
        "<value_type>Boolean</value_type>",
        "<value_type>Binary</value_type>",
    );
    std::fs::write(&hpl, xml).unwrap();
    assert!(
        import(&hpl, &[])
            .unwrap_err()
            .contains("decoded type `Binary`")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn clone_row_import_runs_with_flags_and_count() {
    let dir = std::env::temp_dir().join(format!("hoppin-clone-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("clone.hpl");
    std::fs::write(&hpl, r#"<pipeline><info><name>clone</name></info>
<order><hop><from>source</from><to>clone</to><enabled>Y</enabled></hop>
<hop><from>clone</from><to>output</to><enabled>Y</enabled></hop></order>
<transform><name>source</name><type>DataGrid</type>
<fields><field><name>name</name><type>String</type></field></fields>
<data><line><item>東京</item></line></data></transform>
<transform><name>clone</name><type>CloneRow</type><nrcloneinfield>N</nrcloneinfield>
<nrclones>2</nrclones><addcloneflag>Y</addcloneflag><cloneflagfield>is_clone</cloneflagfield>
<addclonenum>Y</addclonenum><clonenumfield>copy_no</clonenumfield></transform>
<transform><name>output</name><type>TextFileOutput</type>
<file><name>out</name><extention>csv</extention></file><separator>,</separator><header>Y</header></transform>
</pipeline>"#).unwrap();
    let imported = import(&hpl, &[]).unwrap();
    let definition = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    let options = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    let result = hoppin_engine::runner::run(&definition, &options).unwrap();
    assert_eq!(result.report.rejected, 0);
    let csv = std::fs::read_to_string(dir.join("out.csv")).unwrap();
    assert!(csv.contains("東京,N,0"), "{csv}");
    assert!(csv.contains("東京,Y,1"), "{csv}");
    assert!(csv.contains("東京,Y,2"), "{csv}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn file_exists_import_runs_and_retains_relative_paths_and_types() {
    let dir = std::env::temp_dir().join(format!("hoppin-file-exists-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("folder")).unwrap();
    std::fs::write(dir.join("日本語.txt"), "ok").unwrap();
    let hpl = dir.join("check.hpl");
    std::fs::write(&hpl, r#"<pipeline><info><name>check</name></info>
<order><hop><from>source</from><to>check</to><enabled>Y</enabled></hop><hop><from>check</from><to>output</to><enabled>Y</enabled></hop></order>
<transform><name>source</name><type>DataGrid</type><fields><field><name>path</name><type>String</type></field></fields>
<data><line><item>日本語.txt</item></line><line><item>folder</item></line><line><item>missing</item></line><line><item></item></line></data></transform>
<transform><name>check</name><type>FileExists</type><filenamefield>path</filenamefield><resultfieldname>exists</resultfieldname><includefiletype>Y</includefiletype><filetypefieldname>kind</filetypefieldname><addresultfilenames>N</addresultfilenames></transform>
<transform><name>output</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file><separator>,</separator><header>Y</header></transform></pipeline>"#).unwrap();
    let imported = import(&hpl, &[]).unwrap();
    assert!(
        imported
            .notes
            .iter()
            .any(|note| note.contains("only local"))
    );
    let toml = imported.definition.to_toml();
    let definition = hoppin_engine::definition::parse(&toml).unwrap();
    assert_eq!(definition.to_toml(), toml);
    let options = hoppin_engine::runner::RunOptions {
        base_dir: dir.clone(),
        ..Default::default()
    };
    let result = hoppin_engine::runner::run(&definition, &options).unwrap();
    assert_eq!(result.report.rejected, 0);
    let csv = std::fs::read_to_string(dir.join("out.csv")).unwrap();
    assert!(csv.contains("日本語.txt,Y,file"), "{csv}");
    assert!(csv.contains("folder,Y,folder"), "{csv}");
    assert!(csv.contains("missing,N,"), "{csv}");
    assert!(csv.contains(",N,"), "{csv}");
    let unsupported = std::fs::read_to_string(&hpl)
        .unwrap()
        .replace("<addresultfilenames>N", "<addresultfilenames>Y");
    std::fs::write(&hpl, unsupported).unwrap();
    assert!(import(&hpl, &[]).unwrap_err().contains("result filenames"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn simple_mapping_recursive_files_return_error() {
    let dir = std::env::temp_dir().join(format!("hoppin-mapping-cycle-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mapping = |child: &str| {
        format!(
            r#"<pipeline><info><name>mapping</name></info>
<order><hop><from>in</from><to>nested</to><enabled>Y</enabled></hop>
<hop><from>nested</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>in</name><type>MappingInput</type></transform>
<transform><name>nested</name><type>SimpleMapping</type><filename>{child}</filename></transform>
<transform><name>out</name><type>MappingOutput</type></transform></pipeline>"#
        )
    };
    let a = dir.join("a.hpl");
    let b = dir.join("b.hpl");
    std::fs::write(&a, mapping("a.hpl")).unwrap();
    let error = import(&a, &[]).unwrap_err();
    assert!(error.contains("recursive Simple mapping"), "{error}");
    std::fs::write(&a, mapping("b.hpl")).unwrap();
    std::fs::write(&b, mapping("a.hpl")).unwrap();
    let error = import(&a, &[]).unwrap_err();
    assert!(error.contains("recursive Simple mapping"), "{error}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn properties_and_load_file_inputs() {
    let dir = std::env::temp_dir().join(format!("hoppin-props-imp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("p.hpl");
    std::fs::write(
            &hpl,
            r#"<pipeline><info><name>p</name></info>
<order><hop><from>props</from><to>out</to><enabled>Y</enabled></hop>
<hop><from>load</from><to>out2</to><enabled>Y</enabled></hop></order>
<transform><name>props</name><type>PropertyInput</type><file_type>property</file_type>
  <file><name>conf/app.properties</name><filemask/><file_required>N</file_required></file>
  <fields><field><name>Key</name><column>key</column><type>String</type></field>
  <field><name>Value</name><column>value</column><type>String</type></field></fields></transform>
<transform><name>load</name><type>LoadFileInput</type><encoding>UTF-8</encoding>
  <include>Y</include><include_field>fn</include_field>
  <files><file><name>mail</name><filemask>name.*\.mail</filemask></file></files>
  <fields><field><name>body</name><type>String</type><element_type>content</element_type></field></fields></transform>
<transform><name>out</name><type>Dummy</type></transform>
<transform><name>out2</name><type>Dummy</type></transform>
</pipeline>"#,
        )
        .unwrap();
    let d = import(&hpl, &[]).unwrap().definition;
    let toml = d.to_toml();
    for want in [
        r#"type = "properties-input""#,
        "required = false",
        r#"columns = { key = "Key", value = "Value" }"#,
        r#"pattern = "name*.mail""#,
        "content = true",
        r#"columns = ["content", "filename"]"#,
        r#"columns = { content = "body", filename = "fn" }"#,
    ] {
        assert!(toml.contains(want), "{want}\n{toml}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn join_rows_with_three_inputs_chain_joins() {
    let dir = std::env::temp_dir().join(format!("hoppin-joinrows3-imp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("j3.hpl");
    let grid = |n: &str, f: &str| {
        format!(
            "<transform><name>{n}</name><type>DataGrid</type><fields><field><name>{f}</name><type>String</type></field></fields><data><line><item>1</item></line></data></transform>"
        )
    };
    std::fs::write(
            &hpl,
            format!(
                r#"<pipeline><info><name>j3</name></info>
<order><hop><from>a</from><to>j</to><enabled>Y</enabled></hop>
<hop><from>b</from><to>j</to><enabled>Y</enabled></hop>
<hop><from>c</from><to>j</to><enabled>Y</enabled></hop>
<hop><from>j</from><to>out</to><enabled>Y</enabled></hop></order>
{}{}{}
<transform><name>j</name><type>JoinRows</type><main/><compare><condition><conditions/></condition></compare></transform>
<transform><name>out</name><type>Dummy</type></transform>
</pipeline>"#,
                grid("a", "x"),
                grid("b", "y"),
                grid("c", "z")
            ),
        )
        .unwrap();
    let d = import(&hpl, &[]).unwrap().definition;
    let toml = d.to_toml();
    assert!(toml.contains("name = \"j (pairs 1)\""), "{toml}");
    assert!(
        toml.contains("left = \"j (pairs 1)\"\nright = \"c\""),
        "{toml}"
    );
    assert!(
        toml.contains("[[hops]]\nfrom = \"c\"\nto = \"j\""),
        "{toml}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_client_and_post_become_http() {
    let dir = std::env::temp_dir().join(format!("hoppin-httpc-imp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("api.hpl");
    std::fs::write(
            &hpl,
            r#"<pipeline><info><name>api</name></info>
<order><hop><from>ids</from><to>get</to><enabled>Y</enabled></hop>
<hop><from>get</from><to>post</to><enabled>Y</enabled></hop></order>
<transform><name>ids</name><type>DataGrid</type>
  <fields><field><name>code</name><type>String</type></field><field><name>token</name><type>String</type></field></fields>
  <data><line><item>A1</item><item>t</item></line></data></transform>
<transform><name>get</name><type>Http</type>
  <url>https://example.com/items</url><urlInField>N</urlInField>
  <lookup><arg><name>code</name><parameter>id</parameter></arg></lookup>
  <result><name>item</name><code>item_status</code><response_time/><response_header/></result>
</transform>
<transform><name>post</name><type>HttpPost</type>
  <url>https://example.com/post</url><urlInField>N</urlInField><postafile>N</postafile>
  <requestEntity>item</requestEntity>
  <lookup><arg><header>Y</header><name>token</name><parameter>X-Token</parameter></arg>
  <query><name>code</name><parameter>code</parameter></query></lookup>
  <result><name>answer</name><code/><response_time/><response_header/></result>
</transform></pipeline>"#,
        )
        .unwrap();
    let imported = import(&hpl, &[]).unwrap();
    let toml = imported.definition.to_toml();
    for want in [
        "url = \"https://example.com/items\"",
        "params = { id = \"code\" }",
        "result = \"item\"",
        "status = \"item_status\"",
        "method = \"POST\"",
        "header-columns = { X-Token = \"token\" }",
        "params = { code = \"code\" }",
        "body-column = \"item\"",
        "result = \"answer\"",
    ] {
        assert!(toml.contains(want), "{want} missing in\n{toml}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rest_client_becomes_http() {
    let dir = std::env::temp_dir().join(format!("hoppin-rest-imp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("api.hpl");
    std::fs::write(
            &hpl,
            r#"<pipeline><info><name>api</name></info>
<order><hop><from>ids</from><to>call</to><enabled>Y</enabled></hop></order>
<transform><name>ids</name><type>DataGrid</type>
  <fields><field><name>url</name><type>String</type></field><field><name>token</name><type>String</type></field></fields>
  <data><line><item>https://example.com/a</item><item>t</item></line></data></transform>
<transform><name>call</name><type>Rest</type>
  <applicationType>TEXT PLAIN</applicationType><method>POST</method>
  <urlInField>Y</urlInField><urlField>url</urlField><dynamicMethod>N</dynamicMethod>
  <bodyField>token</bodyField><httpLogin>me</httpLogin><httpPassword>Encrypted 2be98</httpPassword>
  <headers><header><field>token</field><name>X-Token</name></header></headers>
  <parameters><parameter><field>token</field><name>t</name></parameter></parameters>
  <matrixParameters></matrixParameters>
  <result><name>body</name><code>result_status</code><response_time>ms</response_time><response_header/></result>
</transform></pipeline>"#,
        )
        .unwrap();
    let imported = import(&hpl, &[]).unwrap();
    let toml = imported.definition.to_toml();
    for want in [
        "type = \"http\"",
        "url-column = \"url\"",
        "method = \"POST\"",
        "header-columns = { X-Token = \"token\" }",
        "params = { t = \"token\" }",
        "body-column = \"token\"",
        "content-type = \"text/plain; charset=utf-8\"",
        "result = \"body\"",
        "status = \"result_status\"",
        "time = \"ms\"",
    ] {
        assert!(toml.contains(want), "{want} missing in\n{toml}");
    }
    assert!(
        !toml.contains("2be98") && !toml.contains("\"me\""),
        "{toml}"
    );
    assert!(
        imported.notes.iter().any(|n| n.contains("login")),
        "{:?}",
        imported.notes
    );
    hoppin_engine::definition::parse(&toml).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn synchronize_after_merge_becomes_db_sync() {
    let dir = std::env::temp_dir().join(format!("hoppin-sync-imp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("sync.hpl");
    std::fs::write(
            &hpl,
            r#"<pipeline><info><name>sync</name></info>
<order><hop><from>rows</from><to>sync</to><enabled>Y</enabled></hop></order>
<transform><name>rows</name><type>DataGrid</type>
  <fields><field><name>id</name><type>String</type></field><field><name>v</name><type>String</type></field><field><name>op</name><type>String</type></field></fields>
  <data><line><item>1</item><item>a</item><item>ins</item></line></data></transform>
<transform><name>sync</name><type>SynchronizeAfterMerge</type><connection>dwh</connection>
  <tablename_in_field>N</tablename_in_field><operation_order_field>op</operation_order_field>
  <order_insert>ins</order_insert><order_update>upd</order_update><order_delete>del</order_delete>
  <lookup><schema/><table>t</table>
    <key><name>id</name><field>code</field><condition>=</condition></key>
    <value><name>val</name><rename>v</rename><update>Y</update></value>
  </lookup>
</transform></pipeline>"#,
        )
        .unwrap();
    let toml = import(&hpl, &[]).unwrap().definition.to_toml();
    for want in [
        "type = \"db-sync\"",
        "url = \"${DWH_URL}\"",
        "keys = [\"code\"]",
        "flag = \"op\"",
        "insert-when = \"ins\"",
        "update-when = \"upd\"",
        "delete-when = \"del\"",
        "columns = [\"id\", \"v\", \"op\"]",
        "columns = { id = \"code\", v = \"val\" }",
    ] {
        assert!(toml.contains(want), "{want} missing in\n{toml}");
    }
    crate::import::tests::parse_ok(&toml);
    let _ = std::fs::remove_dir_all(&dir);
}

fn parse_ok(toml: &str) {
    hoppin_engine::definition::parse(toml).unwrap();
}

#[test]
fn execsql_imports_one_trigger_with_a_variable_snowflake_connection() {
    let sql = "EXECUTE IMMEDIATE $$ BEGIN RETURN 1; END; $$";
    let xml = format!(
        r#"<pipeline>
<info><name>execute_once</name></info>
<order><hop><from>trigger</from><to>sql</to><enabled>Y</enabled></hop></order>
<transform><name>trigger</name><type>RowGenerator</type><fields/><limit>1</limit></transform>
<transform><name>sql</name><type>ExecSQL</type><connection>${{CONN}}</connection>
<sql>{sql}</sql><execute_each_row>N</execute_each_row>
<single_statement>Y</single_statement><replace_variables>Y</replace_variables>
</transform></pipeline>"#
    );
    let parsed = HopFile::parse(xml.as_bytes()).unwrap();
    let project = Project {
        connections: vec![crate::project::Connection {
            name: "finance".into(),
            database: "SNOWFLAKE".into(),
            file: "unused.json".into(),
        }],
        ..Project::default()
    };
    let vars = [("CONN".into(), "finance".into())];
    let def = convert(&parsed, &project, Path::new(""), &vars)
        .unwrap()
        .definition;
    let def = hoppin_engine::definition::parse(&def.to_toml()).unwrap();
    assert!(
        def.parameters
            .contains(&("CONN_URL".into(), "snowflake://".into()))
    );
    assert_eq!(def.steps.len(), 2);
    assert!(matches!(&def.steps[1].kind, StepKind::DbQuery(opts)
            if opts.execute && opts.single_statement && opts.query == sql));
    let unsupported = HopFile::parse(xml.replace("<limit>1", "<limit>2").as_bytes()).unwrap();
    assert!(
        convert(&unsupported, &project, Path::new(""), &vars)
            .unwrap_err()
            .contains("limit = 1")
    );
}

#[test]
fn oracle_connections_use_the_service_name() {
    let dir = std::env::temp_dir().join(format!("hoppin-ora-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("erp.json");
    std::fs::write(
            &file,
            r#"{"name":"erp","rdbms":{"ORACLE":{"hostname":"db.example","port":"1521",
               "databaseName":"/ORCLPDB1","username":"scott","password":"Encrypted 2be98afc86aa7f2e4cb79ce10df90acde"}}}"#,
        )
        .unwrap();
    let project = Project {
        connections: vec![crate::project::Connection {
            name: "erp".into(),
            database: "ORACLE".into(),
            file,
        }],
        ..Project::default()
    };
    let mut ctx = DbCtx {
        project: &project,
        folder: Path::new(""),
        urls: vec![],
        connection_variables: Vec::new(),
        fed: Default::default(),
        once_triggers: Default::default(),
        incoming: Default::default(),
        integer_fields: Default::default(),
        graph_feeds: Default::default(),
        pipeline_name: Default::default(),
        bignumber_fields: Default::default(),
        typed_fields: Default::default(),
        declared: Default::default(),
        formats: Default::default(),
        lengths: Default::default(),
        mapping_paths: Vec::new(),
    };
    let mut notes = vec![];
    assert_eq!(ctx.url("erp", &mut notes).unwrap(), "${ERP_URL}");
    assert_eq!(ctx.urls[0].1, "oracle://scott@db.example:1521/ORCLPDB1");
    assert!(
        notes.iter().any(|n| n.contains("service name")),
        "{notes:?}"
    );
    assert!(notes.iter().any(|n| n.contains("password")), "{notes:?}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn generic_connections_follow_their_jdbc_url() {
    let dir = std::env::temp_dir().join(format!("hoppin-generic-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("metadata/rdbms")).unwrap();
    std::fs::write(
            dir.join("metadata/rdbms/g.json"),
            r#"{"name":"g","rdbms":{"GENERIC":{"pluginId":"GENERIC","username":"${DB_USER}",
               "password":"${DB_PASSWORD}","manualUrl":"jdbc:postgresql://${DB_HOST}:5432/sales?ssl=true"}}}"#,
        )
        .unwrap();
    let project = Project::load(&dir);
    assert_eq!(project.connections[0].database, "POSTGRESQL");
    let mut ctx = DbCtx {
        project: &project,
        folder: Path::new(""),
        urls: vec![],
        connection_variables: Vec::new(),
        fed: Default::default(),
        once_triggers: Default::default(),
        incoming: Default::default(),
        integer_fields: Default::default(),
        graph_feeds: Default::default(),
        pipeline_name: Default::default(),
        bignumber_fields: Default::default(),
        typed_fields: Default::default(),
        declared: Default::default(),
        formats: Default::default(),
        lengths: Default::default(),
        mapping_paths: Vec::new(),
    };
    ctx.url("g", &mut vec![]).unwrap();
    assert_eq!(
        ctx.urls[0].1,
        "postgres://${DB_USER}:${DB_PASSWORD}@${DB_HOST}:5432/sales"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn sftp_passwords_stay_out() {
    assert_eq!(
        sftp_password("sftp://etl:p@ss@h:22/in/a.csv").as_deref(),
        Some("sftp://etl@h:22/in/a.csv")
    );
    assert_eq!(sftp_password("sftp://etl@h/a.csv"), None);
    assert_eq!(sftp_password("/data/a.csv"), None);
}

#[test]
fn secrets_stay_out() {
    assert!(is_secret("DWH_PASSWORD") && is_secret("api_token") && is_secret("DB_PWD"));
    assert!(!is_secret("DB_FILE") && !is_secret("PROJECT_HOME"));
}

#[test]
fn conditions() {
    let c = xml::parse(
            r#"<condition><negated>N</negated><conditions>
              <condition><negated>N</negated><leftvalue>count</leftvalue><function>&lt;&gt;</function><rightvalue/><value><type>Integer</type><text>1</text></value></condition>
              <condition><negated>Y</negated><operator>OR</operator><leftvalue>status code</leftvalue><function>IN LIST</function><value><type>String</type><text>200;201</text></value></condition>
              <condition><operator>AND</operator><leftvalue>備考</leftvalue><function>IS NOT NULL</function></condition>
            </conditions></condition>"#
                .as_bytes(),
        )
        .unwrap();
    let text = condition(&c).unwrap();
    assert_eq!(
        text,
        r#"((((count is null or count <> 1)) or (not (`status code` in ("200", "201")))) and (備考 is not null))"#
    );
    hoppin_engine::expr::parse(&text).unwrap();
    let bad = xml::parse(
        b"<condition><leftvalue>a</leftvalue><function>SOUNDS LIKE</function></condition>",
    )
    .unwrap();
    assert!(condition(&bad).unwrap_err().contains("SOUNDS LIKE"));
}
