use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

fn xml(settings: &str, file_settings: &str, field_settings: &str, header: &str) -> String {
    format!(
        r#"<pipeline><info><name>input</name></info><order>
    <hop><from>read</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>read</name><type>TextFileInput2</type><separator>,</separator>
    <enclosure>"</enclosure><header>{header}</header>{settings}
    <file><name>input.csv</name>{file_settings}</file><fields>
    <field><name>code</name><type>String</type>{field_settings}</field>
    <field><name>number</name><type>String</type></field>
    <field><name>label</name><type>String</type></field>
    <field><name>space</name><type>String</type></field>
    </fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
    <file><name>output.csv</name><extention/></file></transform></pipeline>"#
    )
}

#[test]
fn declared_text_fields_use_positions_and_preserve_string_values() {
    let dir = std::env::temp_dir().join(format!("hoppin-text-input-safety-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("input.csv");
    for (header, contents) in [
        (
            "Y",
            "wrong,header,names,ignored\n00123,1234567890123456,NULL,  Tokyo  \n",
        ),
        ("N", "00123,1234567890123456,NULL,  Tokyo  \n"),
    ] {
        std::fs::write(&input, contents).unwrap();
        let source = xml(
            "<nr_headerlines>1</nr_headerlines>",
            "<file_required>Y</file_required>",
            "<trim_type>none</trim_type>",
            header,
        );
        let file = HopFile::parse(source.as_bytes()).unwrap();
        let converted = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let toml = converted.definition.to_toml();
        assert!(toml.contains("null-values = []"), "{toml}");
        let def = hoppin_engine::definition::parse(&toml).unwrap();
        let capture = Arc::new(Capture::new("output"));
        runner::run(
            &def,
            &RunOptions {
                base_dir: dir.clone(),
                capture: Some(capture.clone()),
                fail_on_rejected: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            *capture.rows.lock().unwrap(),
            vec![vec![
                Value::Text("00123".into()),
                Value::Text("1234567890123456".into()),
                Value::Text("NULL".into()),
                Value::Text("  Tokyo  ".into())
            ]]
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unsupported_row_and_failure_settings_fail_with_actionable_diagnostics() {
    for (settings, file_settings, field_settings, expected) in [
        (
            "<accept_filenames>Y</accept_filenames>",
            "",
            "",
            "previous rows",
        ),
        (
            "<filters><filter><filter_string>skip</filter_string></filter></filters>",
            "",
            "",
            "filters",
        ),
        ("<line_wrapped>Y</line_wrapped>", "", "", "wrapped"),
        ("<layout_paged>Y</layout_paged>", "", "", "paged"),
        ("<include>Y</include>", "", "", "file name column"),
        ("<sizeFieldName>size</sizeFieldName>", "", "", "filename"),
        (
            "<error_ignored>Y</error_ignored>",
            "",
            "",
            "error suppression",
        ),
        (
            "<skip_bad_files>Y</skip_bad_files>",
            "",
            "",
            "error suppression",
        ),
        ("", "<file_required>${REQ}</file_required>", "", "dynamic"),
        (
            "",
            "<exclude_filemask>private.*</exclude_filemask>",
            "",
            "exclusion",
        ),
        ("", "<type>Fixed</type>", "", "non-CSV"),
        ("", "<compression>Zip</compression>", "", "compression"),
        ("", "", "<nullif>Ä</nullif>", "supported case"),
        ("", "", "<ifnull>${SECRET}</ifnull>", "variable default"),
        ("", "", "<format>0000</format>", "formatted string"),
    ] {
        let source = xml(settings, file_settings, field_settings, "Y");
        let file = HopFile::parse(source.as_bytes()).unwrap();
        let error = import::convert(
            &file,
            &Project::find(std::path::Path::new(".")),
            std::path::Path::new("."),
            &[],
        )
        .unwrap_err();
        assert!(error.contains(expected), "{expected}: {error}");
        assert!(!error.contains("secret-marker"));
    }
}

#[test]
fn missing_header_and_enclosure_use_hop_defaults_and_tab_is_preserved() {
    let dir = std::env::temp_dir().join(format!("hoppin-text-defaults-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("input.csv"),
        "00123\t1234567890123456\t\"NULL\"\t  Tokyo  \n",
    )
    .unwrap();
    let source = xml("", "<file_required>Y</file_required>", "", "N")
        .replacen("<separator>,</separator>", "<separator>\t</separator>", 1)
        .replacen("<enclosure>\"</enclosure>", "", 1)
        .replacen("<header>N</header>", "", 1);
    let file = HopFile::parse(source.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    let capture = Arc::new(Capture::new("output"));
    runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            capture: Some(capture.clone()),
            fail_on_rejected: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        *capture.rows.lock().unwrap(),
        vec![vec![
            Value::Text("00123".into()),
            Value::Text("1234567890123456".into()),
            Value::Text("\"NULL\"".into()),
            Value::Text("  Tokyo  ".into())
        ]]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn malformed_width_cannot_replace_existing_output_when_rejections_are_strict() {
    let dir = std::env::temp_dir().join(format!("hoppin-text-reject-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("input.csv"),
        "a,b,c,d\n00123,1234567890123456,NULL,valid\nshort,row\n",
    )
    .unwrap();
    std::fs::write(dir.join("output.csv"), "previous\n").unwrap();
    let file =
        HopFile::parse(xml("", "<file_required>Y</file_required>", "", "Y").as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    let result = runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            fail_on_rejected: true,
            ..Default::default()
        },
    );
    assert!(result.is_err());
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "previous\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn invalid_separator_and_unresolved_field_definitions_do_not_import() {
    let base = xml("", "<file_required>Y</file_required>", "", "Y");
    for (source, expected) in [
        (
            base.replace("<separator>,</separator>", "<separator/>")
                .replace("<separator>,</separator>", "<separator/>"),
            "explicit separator",
        ),
        (
            base.replacen(
                "<separator>,</separator>",
                "<separator>${SEP}</separator>",
                1,
            ),
            "fixed text",
        ),
        (
            base.replacen("<separator>,</separator>", "<separator>|\"</separator>", 1),
            "cannot contain the enclosure",
        ),
        (
            base.replacen("<separator>,</separator>", "<separator>\"</separator>", 1),
            "same character",
        ),
        (
            base.replacen(
                "<fields>",
                "<fields><field><name>bad</name><type>Binary</type></field>",
                1,
            ),
            "type Binary is not supported",
        ),
    ] {
        let file = HopFile::parse(source.as_bytes()).unwrap();
        let error = import::convert(
            &file,
            &Project::find(std::path::Path::new(".")),
            std::path::Path::new("."),
            &[],
        )
        .unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn field_nullif_defaults_repeats_and_hop_trim_round_trip() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-text-field-options-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("input.csv"),
        concat!(
            "code,memo,left,right,both,blank\n",
            "00123,,  L  ,  R  ,  B  ,  \n",
            "NA,ERR,  L  ,  R  ,  B  ,x\n",
            "na  ,err  ,  L  ,  R  ,  B  ,x\n",
            ",keep,  L  ,  R  ,  B  ,x\n",
            "00234,keep,  L  ,  R  ,  B  ,x\n",
        ),
    )
    .unwrap();
    let source = r#"<pipeline><info><name>fields</name></info><order>
      <hop><from>read</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>read</name><type>TextFileInput2</type><separator>,</separator><header>Y</header><encoding>UTF-8</encoding>
      <file><name>input.csv</name><file_required>Y</file_required></file><fields>
      <field><name>code</name><type>String</type><nullif>NA</nullif><repeat>Y</repeat></field>
      <field><name>memo</name><type>String</type><nullif>ERR</nullif><ifnull>未設定</ifnull></field>
      <field><name>left</name><type>String</type><trim_type>left</trim_type></field>
      <field><name>right</name><type>String</type><trim_type>right</trim_type></field>
      <field><name>both</name><type>String</type><trim_type>both</trim_type></field>
      <field><name>blank</name><type>String</type><trim_type>none</trim_type></field>
      </fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
      <file><name>output.csv</name><extention/></file></transform></pipeline>"#;
    let file = HopFile::parse(source.as_bytes()).unwrap();
    let converted = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let toml = converted.definition.to_toml();
    assert!(
        toml.contains("hop_text_input_string") && toml.contains("type = \"repeat\""),
        "{toml}"
    );
    let def = hoppin_engine::definition::parse(&toml).unwrap();
    let capture = Arc::new(Capture::new("output"));
    runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            capture: Some(capture.clone()),
            fail_on_rejected: true,
            ..Default::default()
        },
    )
    .unwrap();
    let txt = |s: &str| Value::Text(s.to_owned());
    let expected = [
        vec![
            txt("00123"),
            txt("未設定"),
            txt("L  "),
            txt("  R"),
            txt("B"),
            txt(""),
        ],
        vec![
            txt("00123"),
            txt("未設定"),
            txt("L  "),
            txt("  R"),
            txt("B"),
            txt("x"),
        ],
        vec![
            txt(""),
            txt("未設定"),
            txt("L  "),
            txt("  R"),
            txt("B"),
            txt("x"),
        ],
        vec![
            txt(""),
            txt("keep"),
            txt("L  "),
            txt("  R"),
            txt("B"),
            txt("x"),
        ],
        vec![
            txt("00234"),
            txt("keep"),
            txt("L  "),
            txt("  R"),
            txt("B"),
            txt("x"),
        ],
    ];
    assert_eq!(*capture.rows.lock().unwrap(), expected);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn optional_files_and_masks_skip_only_missing_matches() {
    let dir = std::env::temp_dir().join(format!("hoppin-text-optional-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("arrivals")).unwrap();
    let base = xml("", "<file_required>N</file_required>", "", "Y");
    for source in [
        base.clone(),
        base.replace(
            "<name>input.csv</name>",
            "<name>arrivals</name><filemask>.*\\.csv</filemask>",
        ),
    ] {
        let file = HopFile::parse(source.as_bytes()).unwrap();
        let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let toml = imported.definition.to_toml();
        assert!(toml.contains("missing-columns"), "{toml}");
        let def = hoppin_engine::definition::parse(&toml).unwrap();
        let capture = Arc::new(Capture::new("output"));
        runner::run(
            &def,
            &RunOptions {
                base_dir: dir.clone(),
                capture: Some(capture.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(capture.rows.lock().unwrap().is_empty());
    }
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    let file = HopFile::parse(base.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let guarded = imported.definition.to_toml().replace(
        "type = \"csv-output\"",
        "type = \"csv-output\"\nmin-rows = 1",
    );
    let def = hoppin_engine::definition::parse(&guarded).unwrap();
    assert!(
        runner::run(
            &def,
            &RunOptions {
                base_dir: dir.clone(),
                fail_on_rejected: true,
                ..Default::default()
            }
        )
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old\n"
    );
    let remote = base.replace(
        "<name>input.csv</name>",
        "<name>s3://example.invalid/input.csv</name>",
    );
    let file = HopFile::parse(remote.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    let error = runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(error.contains("local paths only"));
    let unavailable = base.replace(
        "<name>input.csv</name>",
        "<name>missing_share/input.csv</name>",
    );
    let file = HopFile::parse(unavailable.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    assert!(
        runner::run(
            &def,
            &RunOptions {
                base_dir: dir.clone(),
                ..Default::default()
            }
        )
        .is_err()
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("missing-target", dir.join("input.csv")).unwrap();
        let file = HopFile::parse(base.as_bytes()).unwrap();
        let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
        assert!(
            runner::run(
                &def,
                &RunOptions {
                    base_dir: dir.clone(),
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn japanese_null_marker_and_default_are_preserved_on_import() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-text-japanese-null-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("input.csv"),
        "code,number,label,space\n秘密,123,abc,x\n秘密  ,456,def,y\n",
    )
    .unwrap();
    let source = xml(
        "",
        "<file_required>Y</file_required>",
        "<nullif>秘密</nullif><ifnull>未設定</ifnull>",
        "Y",
    );
    let file = HopFile::parse(source.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    let capture = Arc::new(Capture::new("output"));
    runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            capture: Some(capture.clone()),
            fail_on_rejected: true,
            ..Default::default()
        },
    )
    .unwrap();
    let rows = capture.rows.lock().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][0], Value::Text("未設定".into()));
    assert_eq!(rows[1][0], Value::Text("未設定".into()));
    drop(rows);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn typed_fields_are_converted_with_their_separators_and_patterns() {
    let dir = std::env::temp_dir().join(format!("hoppin-text-typed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("input.csv"), "1.234,5;007;2026/12/22;-\n").unwrap();
    let source = r#"<pipeline><info><name>typed</name></info><order>
    <hop><from>read</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>read</name><type>TextFileInput2</type><separator>;</separator>
    <enclosure>"</enclosure><header>N</header><file><name>input.csv</name></file><fields>
    <field><name>amount</name><type>Number</type><format>#.#</format><decimal>,</decimal><group>.</group></field>
    <field><name>count</name><type>Integer</type><format>#</format></field>
    <field><name>day</name><type>Date</type><format>yyyy/MM/dd</format></field>
    <field><name>missing</name><type>Integer</type><nullif>-</nullif></field>
    </fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
    <file><name>output.csv</name><extention/></file></transform></pipeline>"#;
    let file = HopFile::parse(source.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    let capture = Arc::new(Capture::new("output"));
    runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            capture: Some(capture.clone()),
            fail_on_rejected: true,
            ..Default::default()
        },
    )
    .unwrap();
    let rows = capture.rows.lock().unwrap();
    assert_eq!(rows.len(), 1);
    let text: Vec<String> = rows[0]
        .iter()
        .map(|v| {
            if v.is_null() {
                "NULL".into()
            } else {
                v.to_string()
            }
        })
        .collect();
    assert_eq!(text, ["1234.5", "7", "2026/12/22", "NULL"]);
    drop(rows);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn row_numbers_and_row_limit_follow_hop() {
    let dir = std::env::temp_dir().join(format!("hoppin-text-rownum-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("input.csv"), "a,1,x,y\nb,2,x,y\nc,3,x,y\n").unwrap();
    let source = xml(
        "<rownum>Y</rownum><rownum_field>nr</rownum_field><limit>2</limit>",
        "<file_required>Y</file_required>",
        "",
        "N",
    );
    let file = HopFile::parse(source.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    let capture = Arc::new(Capture::new("output"));
    runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            capture: Some(capture.clone()),
            fail_on_rejected: true,
            ..Default::default()
        },
    )
    .unwrap();
    let rows = capture.rows.lock().unwrap();
    let text: Vec<String> = rows.iter().map(|r| format!("{}:{}", r[0], r[4])).collect();
    assert_eq!(text, ["a:1", "b:2"]);
    drop(rows);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn long_separators_blank_lines_per_file_numbers_and_gzip_output_follow_hop() {
    let dir = std::env::temp_dir().join(format!("hoppin-text-0811-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("parts")).unwrap();
    std::fs::write(dir.join("parts/1.csv"), "a||1\n\nb||2\n").unwrap();
    std::fs::write(dir.join("parts/2.csv"), "c||3\n").unwrap();
    let source = r#"<pipeline><info><name>t</name></info>
<transform><name>input</name><type>TextFileInput2</type><separator>||</separator><header>N</header>
<noempty>N</noempty><rownum>Y</rownum><rownumByFile>Y</rownumByFile><rownum_field>nr</rownum_field>
<encoding>UTF-8</encoding><file><name>parts/*.csv</name><file_required>Y</file_required></file>
<fields><field><name>k</name><type>String</type></field><field><name>v</name><type>Integer</type></field></fields></transform>
<transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
<compression>GZip</compression><format>UNIX</format><file><name>out</name><extention>csv</extention></file></transform>
<order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order></pipeline>"#;
    let file = HopFile::parse(source.as_bytes()).unwrap();
    let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
    let def = hoppin_engine::definition::parse(&imported.definition.to_toml()).unwrap();
    runner::run(
        &def,
        &RunOptions {
            base_dir: dir.clone(),
            fail_on_rejected: true,
            ..Default::default()
        },
    )
    .unwrap();
    let gz = std::fs::read(dir.join("out.csv.gz")).unwrap();
    assert!(gz.starts_with(&[0x1f, 0x8b]));
    let mut text = String::new();
    std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&gz[..]), &mut text).unwrap();
    assert_eq!(text, "k,v,nr\na,1,1\n,,2\nb,2,3\nc,3,1\n");
    std::fs::remove_dir_all(dir).unwrap();
}
