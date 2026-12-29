use super::*;

const SRC: &str = r#"
name = "売上"

[parameters]
YM = "202611"

[[steps]]
name = "明細"
type = "csv-input"
file = "売上_${YM}.csv"

[[steps]]
name = "列"
type = "rename"
columns = { "金額" = "売上金額" }

[[steps]]
name = "出力"
type = "csv-output"
file = "out.csv"
"#;

#[test]
fn parse_gives_every_link_and_inline_values() {
    let a = parse_text(SRC);
    assert_eq!(a.problem, None);
    let p = a.pipeline.unwrap();
    assert_eq!(p.parameters, [("YM".to_string(), "202611".to_string())]);
    assert_eq!(p.steps[0].fields[0].value, "\"売上_${YM}.csv\"");
    assert_eq!(p.steps[1].fields[0].key, "columns");
    assert_eq!(p.steps[1].fields[0].value, "{ \"金額\" = \"売上金額\" }");
    // The order written becomes explicit hops.
    assert_eq!(p.hops.len(), 2);
    assert_eq!(
        (p.hops[1].from.as_str(), p.hops[1].to.as_str()),
        ("列", "出力")
    );
}

#[test]
fn settings_of_the_whole_file_are_kept() {
    let wf = "keep-failures = true\n[[actions]]\nname = \"a\"\ntype = \"success\"\n";
    for (src, line) in [
        (
            format!("fail-on-rejected = true\n{SRC}"),
            "fail-on-rejected = true",
        ),
        (wf.to_string(), "keep-failures = true"),
    ] {
        let p = parse_text(&src).pipeline.unwrap();
        // As it goes to the page and back.
        let p: Pipeline = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        let saved = compose(&p);
        assert_eq!(saved.problem, None);
        assert!(saved.toml.contains(line), "{}", saved.toml);
    }
}

#[test]
fn importing_hop_then_editor_save_retains_annotations() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/hop/convert/売上変換.hpl");
    let xml = std::fs::read_to_string(fixture).unwrap().replace("<notepads>", "<notepads><notepad><note>注釈\n改行</note><xloc>14</xloc><yloc>20</yloc><fontname>日本語</fontname></notepad>");
    let path = std::env::temp_dir().join(format!("hoppin-notes-api-{}.hpl", std::process::id()));
    std::fs::write(&path, xml).unwrap();
    let answer = import_hop(&path);
    std::fs::remove_file(path).unwrap();
    assert!(answer.problem.is_none(), "{:?}", answer.problem);
    assert!(!answer.notes.iter().any(|n| n.contains("canvas note")));
    let pipeline = answer.pipeline.unwrap();
    let saved = compose(&pipeline);
    assert!(saved.problem.is_none(), "{:?}", saved.problem);
    let reopened = parse_text(&saved.toml).pipeline.unwrap();
    assert_eq!(reopened.canvas_notes, pipeline.canvas_notes);
    assert_eq!(reopened.canvas_notes[0].text, "注釈\n改行");
    assert!(
        reopened.canvas_notes[0]
            .hop_source
            .as_ref()
            .unwrap()
            .contains("日本語")
    );
}

#[test]
fn source_comments_round_trip_without_changing_line_endings() {
    for src in [
        "[[steps]]\nname='input'\ntype='csv-input'\nfile='in.csv'\n",
        "[[actions]]\nname='done'\ntype='success'\n",
    ] {
        let mut pipeline = parse_text(src).pipeline.unwrap();
        pipeline.source_comments.push(definition::SourceComment {
            parent: "/pipeline[1]/transform[2]".into(),
            before_child: 2,
            text_offset: 5,
            text: "日本語\r\n2行目 & <説明>".into(),
            generated_header: true,
        });
        let saved = compose(&pipeline);
        assert!(saved.problem.is_none(), "{:?}", saved.problem);
        let again = parse_text(&saved.toml);
        assert!(again.problem.is_none(), "{:?}", again.problem);
        assert_eq!(
            again.pipeline.unwrap().source_comments,
            pipeline.source_comments
        );
        let invalid = format!(
            "{src}\n[[source_comments]]\nparent='/'\nbefore_child=-1\ntext_offset=0\ntext='x'\n"
        );
        assert!(parse_text(&invalid).pipeline.is_none());
    }
}

#[test]
fn setting_descriptions_round_trip_and_invalid_data_is_not_discarded() {
    for src in [
        "[[steps]]\nname='入力'\ntype='csv-input'\nfile='in.csv'\n",
        "[[actions]]\nname='入力'\ntype='log'\ntext='x'\n",
    ] {
        let mut model = parse_text(src).pipeline.unwrap();
        model.setting_notes.push(definition::SettingNote {
            step: "入力".into(),
            key: "file".into(),
            text: "一行目\n二行目 ".into(),
        });
        model.setting_notes.push(definition::SettingNote {
            step: "後で追加".into(),
            key: "unknown".into(),
            text: "保存する".into(),
        });
        let saved = compose(&model);
        assert!(saved.problem.is_none(), "{:?}", saved.problem);
        let reopened = parse_text(&saved.toml);
        assert!(reopened.problem.is_none(), "{:?}", reopened.problem);
        assert_eq!(
            reopened.pipeline.unwrap().setting_notes,
            model.setting_notes
        );
        let duplicate = format!(
            "{src}\n[[setting_notes]]\nstep='入力'\nkey='file'\ntext='a'\n[[setting_notes]]\nstep='入力'\nkey='file'\ntext='b'\n"
        );
        let invalid = parse_text(&duplicate);
        assert!(invalid.pipeline.is_none());
        assert!(invalid.problem.unwrap().message.contains("duplicate"));
    }
}

#[test]
fn canvas_notes_survive_editor_roundtrip_for_both_kinds() {
    for src in [
        "[[steps]]\nname='input'\ntype='csv-input'\nfile='in.csv'\n",
        "[[actions]]\nname='done'\ntype='success'\n",
    ] {
        let note = definition::CanvasNote {
            text: "一行目\n二行目 ".into(),
            x: Some(80),
            y: Some(30),
            width: Some(200),
            height: Some(42),
            hop_source: Some("{\"fontname\":\"Noto Sans\"}".into()),
        };
        let mut pipeline = parse_text(src).pipeline.unwrap();
        pipeline.canvas_notes.push(note.clone());
        pipeline.canvas_notes.push(definition::CanvasNote {
            text: "もう一つ".into(),
            ..Default::default()
        });
        let written = compose(&pipeline);
        assert!(
            written.problem.is_none(),
            "{:?} {}",
            written.problem,
            written.toml
        );
        let reopened = parse_text(&written.toml);
        assert!(reopened.problem.is_none(), "{:?}", reopened.problem);
        let notes = reopened.pipeline.unwrap().canvas_notes;
        assert_eq!(notes, pipeline.canvas_notes);
        assert_eq!(notes[0], note);
    }
    let invalid = format!("{SRC}\n[[canvas_notes]]\ntext='x'\nwidth='invalid'\n");
    let answer = parse_text(&invalid);
    assert!(answer.pipeline.is_none());
    assert!(answer.problem.unwrap().message.contains("canvas_notes"));
}

#[test]
fn multiline_action_description_is_editable_and_round_trips() {
    let src = "[[actions]]\nname='取込'\ntype='success'\nnote=\"行1\\n行2\\t注意\"\n";
    let first = parse_text(src);
    assert!(first.problem.is_none());
    let model = first.pipeline.unwrap();
    let note = model.steps[0]
        .fields
        .iter()
        .find(|f| f.key == "note")
        .unwrap();
    assert_eq!(note.value, "\"行1\\n行2\\t注意\"");
    let saved = compose(&model);
    assert!(saved.problem.is_none(), "{:?}", saved.problem);
    let again = parse_text(&saved.toml).pipeline.unwrap();
    assert_eq!(again.steps[0].fields, model.steps[0].fields);
}

#[test]
fn compose_round_trips() {
    let mut p = parse_text(SRC).pipeline.unwrap();
    p.layout.insert("明細".into(), [40, 80]);
    let a = compose(&p);
    assert_eq!(a.problem, None, "{}", a.toml);
    assert!(a.toml.contains("[layout]"), "{}", a.toml);
    let again = parse_text(&a.toml).pipeline.unwrap();
    assert_eq!(again.steps, p.steps);
    assert_eq!(again.hops, p.hops);
    assert_eq!(again.layout["明細"], [40, 80]);
}

#[test]
fn problems_name_the_step_and_key() {
    let mut p = parse_text(SRC).pipeline.unwrap();
    p.steps[1].fields[0].value = "{ \"金額\" = ".into();
    let pr = compose(&p).problem.unwrap();
    assert_eq!(pr.step.as_deref(), Some("列"));
    assert_eq!(pr.key.as_deref(), Some("columns"));

    let mut p = parse_text(SRC).pipeline.unwrap();
    p.steps[2].fields.clear();
    let pr = compose(&p).problem.unwrap();
    assert_eq!(pr.step.as_deref(), Some("出力"), "{}", pr.message);
    assert!(pr.message.contains("needs `file`"), "{}", pr.message);

    let mut p = parse_text(SRC).pipeline.unwrap();
    p.hops[1].to = "無い".into();
    let pr = compose(&p).problem.unwrap();
    assert_eq!(pr.hop, Some(1), "{}", pr.message);
}

#[test]
fn invalid_files_still_open() {
    let a = parse_text(&SRC.replace("csv-output", "csv-outptu"));
    let pr = a.problem.unwrap();
    assert!(
        pr.message.contains("did you mean `csv-output`"),
        "{}",
        pr.message
    );
    assert_eq!(pr.step.as_deref(), Some("出力"));
    assert_eq!(a.pipeline.unwrap().steps.len(), 3);
    assert!(parse_text("name = ").pipeline.is_none());
}

#[test]
fn hop_pipeline_imports_with_positions() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/convert/売上変換.hpl");
    let a = import_hop(&path);
    assert_eq!(a.problem, None);
    let p = a.pipeline.unwrap();
    assert!(!p.steps.is_empty());
    assert!(p.steps.iter().all(|s| p.layout.contains_key(&s.name)));
}

#[test]
fn hop_import_with_an_unknown_step_opens_as_a_drawing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("draft.hpl");
    std::fs::write(
        &path,
        "<pipeline><info><name>draft</name></info>\
         <order><hop><from>a</from><to>b</to><enabled>Y</enabled></hop></order>\
         <transform><name>a</name><type>NoSuchThing</type><GUI><xloc>50</xloc><yloc>50</yloc></GUI></transform>\
         <transform><name>b</name><type>Dummy</type><GUI><xloc>200</xloc><yloc>50</yloc></GUI></transform>\
         </pipeline>",
    )
    .unwrap();
    let a = import_hop(&path);
    assert!(a.problem.is_some());
    let p = a.pipeline.unwrap();
    assert!(p.steps.iter().any(|s| s.name == "a" && s.ty == "todo"));
    assert!(p.layout.contains_key("a"));
}

#[test]
fn every_setting_has_a_name_in_the_web_ui() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../web/src/lib/editor/settingLabels.ts"
    );
    // Not part of the published crate.
    let Ok(labels) = std::fs::read_to_string(path) else {
        return;
    };
    let missing: Vec<String> = step_types()
        .iter()
        .flat_map(|s| s.keys.iter().map(move |k| (s.ty, *k)))
        .filter(|(ty, k)| {
            !labels.contains(&format!("  '{k}': ["))
                && !labels.contains(&format!("  '{ty}.{k}': ["))
        })
        .map(|(ty, k)| format!("{ty}.{k}"))
        .collect();
    assert!(
        missing.is_empty(),
        "add these to settingLabels.ts: {missing:?}"
    );
}

#[test]
fn step_types_have_keys() {
    let t = step_types();
    let excel = t.iter().find(|t| t.ty == "excel-input").unwrap();
    assert_eq!(excel.role, "input");
    assert!(excel.keys.contains(&"range"));
    assert_eq!(
        t.iter().find(|t| t.ty == "filter").unwrap().role,
        "transform"
    );
    assert_eq!(t.iter().find(|t| t.ty == "db-sync").unwrap().role, "output");
    let grid = t.iter().find(|t| t.ty == "data-grid").unwrap();
    assert_eq!(grid.role, "input");
    assert!(grid.keys.contains(&"rows"));
}

/// Every Hop pipeline and workflow in `fixtures/hop`, imported.
fn fixture_definitions() -> Vec<(std::path::PathBuf, String)> {
    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if matches!(p.extension().and_then(|e| e.to_str()), Some("hpl" | "hwf")) {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop"),
        &mut files,
    );
    files.sort();
    assert!(files.len() > 20, "{files:?}");
    files
        .into_iter()
        .filter_map(|f| {
            let toml = if f.extension().is_some_and(|e| e == "hwf") {
                hoppin_hop::import_wf::import_workflow(&f, &[])
                    .ok()?
                    .definition
                    .to_toml()
            } else {
                hoppin_hop::import::import(&f, &[])
                    .ok()?
                    .definition
                    .to_toml()
            };
            Some((f, toml))
        })
        .collect()
}

/// The steps in the order written, as explicit hops.
fn explicit(
    mut d: hoppin_engine::definition::PipelineDef,
) -> hoppin_engine::definition::PipelineDef {
    if d.hops.is_empty() {
        d.hops = d
            .steps
            .windows(2)
            .map(|w| hoppin_engine::definition::HopDef {
                from: w[0].name.clone(),
                to: w[1].name.clone(),
                when: Default::default(),
            })
            .collect();
    }
    d
}

#[test]
fn opening_and_saving_keeps_the_meaning() {
    // Open in the editor, save, open the saved file and save again: the
    // definition the engine reads stays the same and the second save
    // writes the same text as the first.
    let defs = fixture_definitions();
    assert!(defs.len() >= 20, "{}", defs.len());
    assert!(defs.iter().any(|(_, t)| t.contains("[[actions]]")));
    for (file, toml) in defs {
        let opened = parse_text(&toml);
        assert_eq!(opened.problem, None, "{}", file.display());
        let saved = compose(&opened.pipeline.unwrap());
        assert_eq!(saved.problem, None, "{}", file.display());
        let again = compose(&parse_text(&saved.toml).pipeline.unwrap());
        assert_eq!(again.toml, saved.toml, "{}", file.display());
        if toml.contains("[[actions]]") {
            let before = hoppin_engine::workflow::parse(&toml).unwrap();
            let after = hoppin_engine::workflow::parse(&saved.toml).unwrap();
            assert_eq!(after, before, "{}", file.display());
        } else {
            let before = explicit(hoppin_engine::definition::parse(&toml).unwrap());
            let after = explicit(hoppin_engine::definition::parse(&saved.toml).unwrap());
            assert_eq!(after, before, "{}", file.display());
        }
    }
}

#[test]
fn functions_and_their_files_round_trip() {
    let src = r#"
function-files = ["../common/functions.toml"]
[functions]
"税込(金額)" = "round(金額 * 1.1)"
[[steps]]
name = "in"
type = "csv-input"
file = "a.csv"
[[steps]]
name = "query"
type = "sql"
sql = """
SELECT 税込(金額) AS a
FROM input"""
[[steps]]
name = "out"
type = "csv-output"
file = "b.csv"
"#;
    let a = parse_text(src);
    assert!(a.problem.is_none(), "{:?}", a.problem);
    let p = a.pipeline.unwrap();
    assert_eq!(p.function_files, ["../common/functions.toml"]);
    let b = compose(&p);
    assert!(b.problem.is_none(), "{:?}", b.problem);
    let q = parse_text(&b.toml).pipeline.unwrap();
    assert_eq!((q.functions, q.steps), (p.functions, p.steps));
}
