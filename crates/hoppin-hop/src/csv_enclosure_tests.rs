//! Hop CSV Input enclosure import, including disabled quoting.
use crate::{HopFile, Project, import};
use hoppin_core::data::Value;
use hoppin_engine::runner::{self, Capture, RunOptions};
use std::sync::Arc;

fn pipeline(enclosure: &str) -> String {
    format!(
        r#"<pipeline><info><name>csv</name></info><order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>input</name><type>CsvInput</type><filename>input.csv</filename><separator>,</separator>{enclosure}<header>Y</header><fields><field><name>entity</name><type>String</type></field><field><name>amount</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><file><name>out</name><extention>csv</extention></file></transform></pipeline>"#
    )
}

#[test]
fn imported_csv_enclosures_and_disabled_quoting_execute() {
    let dir = std::env::temp_dir().join(format!("hoppin-csv-enclosure-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (enclosure, input, expected) in [
        (
            "<enclosure>&apos;</enclosure>",
            "entity,amount\n'ACME, Japan',15\n",
            "ACME, Japan",
        ),
        (
            "<enclosure>&apos;</enclosure>",
            "entity,amount\n'ACME''s, Japan',15\n",
            "ACME's, Japan",
        ),
        (
            "<enclosure>${QUOTE}</enclosure>",
            "entity,amount\n'ACME, Japan',15\n",
            "ACME, Japan",
        ),
        ("<enclosure/>", "entity,amount\n\"ACME\",15\n", "\"ACME\""),
        ("", "entity,amount\n\"ACME, Japan\",15\n", "ACME, Japan"),
    ] {
        std::fs::write(dir.join("input.csv"), input).unwrap();
        let file = HopFile::parse(pipeline(enclosure).as_bytes()).unwrap();
        let imported = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        let toml = imported.definition.to_toml();
        if enclosure == "<enclosure/>" {
            assert!(toml.contains("enclosure = \"\""), "{toml}");
        }
        let definition = hoppin_engine::definition::parse(&toml).unwrap();
        let capture = Arc::new(Capture::new("output"));
        runner::run(
            &definition,
            &RunOptions {
                base_dir: dir.clone(),
                params: if enclosure.contains("${QUOTE}") {
                    vec![("QUOTE".into(), "'".into())]
                } else {
                    Vec::new()
                },
                capture: Some(capture.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let schema = capture.schema.lock().unwrap().clone().unwrap();
        let rows = capture.rows.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0][schema.index_of("entity").unwrap()],
            Value::Text(expected.into())
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unsupported_multibyte_or_multiple_enclosure_is_rejected() {
    let dir = std::env::temp_dir();
    for enclosure in ["<enclosure>##</enclosure>", "<enclosure>「</enclosure>"] {
        let file = HopFile::parse(pipeline(enclosure).as_bytes()).unwrap();
        let error = import::convert(&file, &Project::find(&dir), &dir, &[]).unwrap_err();
        assert!(error.contains("ASCII"), "{error}");
    }
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to a writable copy of the pinned Hop transforms project"]
fn official_csv_bom_golden() {
    let project = std::path::PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let source = project.join("0039-csv-input-utf-bom.hpl");
    let test_path = project.join("metadata/unit-test/0039-csv-input-utf-bom UNIT.json");
    let imported_test = crate::import_test::import_test(&test_path).unwrap();
    let imported = import::import(&source, &[]).unwrap();
    std::fs::write(
        crate::import_wf::imported_name(&source.to_string_lossy()),
        imported.definition.to_toml(),
    )
    .unwrap();
    let params = vec![(
        "PROJECT_HOME".into(),
        project.to_string_lossy().into_owned(),
    )];
    let failures =
        hoppin_engine::unit_test::run(&imported_test.test, &test_path, &params, &[]).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
}
