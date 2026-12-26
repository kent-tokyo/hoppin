use super::*;

fn write(dir: &Path, name: &str, text: &str) {
    let p = dir.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn pipeline(transforms: &[(&str, &str)], hops: &[(&str, &str)], extra: &str) -> String {
    let mut s = String::from("<pipeline><info><name>p</name></info><order>");
    for (a, b) in hops {
        s += &format!("<hop><from>{a}</from><to>{b}</to><enabled>Y</enabled></hop>");
    }
    s += "</order>";
    for (n, t) in transforms {
        s += &format!("<transform><name>{n}</name><type>{t}</type>{extra}</transform>");
    }
    s + "</pipeline>"
}

#[test]
fn warning_classification_does_not_guess_unknown_impact() {
    let note = classify_warning(
        "Hop canvas note styles are approximated; other display settings are preserved but not displayed",
    );
    assert_eq!((note.code, note.impact), ("hop_note_style", "display"));
    let xml = classify_warning(
        "XML comments are saved as metadata; exact XML layout cannot be restored. Keep the original file",
    );
    assert_eq!(
        (xml.code, xml.impact),
        ("hop_xml_comment_layout", "information_loss")
    );
    assert_eq!(
        classify_warning("potential data conversion difference").impact,
        "review"
    );
    let text = classify_warning(
        "read: TextFileInput applies declared String fields in order using Hop's default empty-string setting. Short or long rows are rejected; verify other Hop settings and Unicode NULL marker case behavior",
    );
    assert_eq!((text.code, text.impact), ("text_input_semantics", "data"));
    let encoding = classify_warning(
        "read: TextFileInput encoding was not specified; Hoppin detects it while Hop uses its runtime default, so verify the file encoding",
    );
    assert_eq!(
        (encoding.code, encoding.impact),
        ("text_input_encoding", "data")
    );
    let trim = classify_warning(
        "read: TextFileInput trim uses Hoppin whitespace rules; compare non-ASCII whitespace with Hop",
    );
    assert_eq!((trim.code, trim.impact), ("text_input_trim", "data"));
    let csv = classify_warning(
        "input: CSV NULL markers, duplicate headers, invalid rows and locale-specific conversions may differ from Hop; verify the input",
    );
    assert_eq!((csv.code, csv.impact), ("csv_semantics", "data"));
    let format = classify_warning(
        "input: field types or formats for id are not applied; verify them and add conversions",
    );
    assert_eq!(
        (format.code, format.impact),
        ("field_formats_not_applied", "data")
    );
}

#[test]
fn project_report() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-analyze-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write(
        &dir,
        "project-config.json",
        r#"{"metadataBaseFolder":"${PROJECT_HOME}/metadata","config":{"variables":[{"name":"DATA_DIR","value":"/d"}]}}"#,
    );
    write(
        &dir,
        "metadata/rdbms/dwh.json",
        r#"{"name":"dwh","rdbms":{"POSTGRESQL":{"pluginId":"POSTGRESQL"}}}"#,
    );
    write(
        &dir,
        "linear.hpl",
        &pipeline(
            &[
                ("in", "CSVInput"),
                ("sel", "SelectValues"),
                ("out", "TableOutput"),
            ],
            &[("in", "sel"), ("sel", "out")],
            "<connection>dwh</connection><filename>${DATA_DIR}/a.csv</filename>",
        ),
    );
    write(
        &dir,
        "sub/branch.hpl",
        &pipeline(
            &[
                ("in", "CSVInput"),
                ("a", "Dummy"),
                ("b", "MultiwayMergeJoin"),
            ],
            &[("in", "a"), ("in", "b")],
            "<filename>${MISSING}/x.csv</filename>",
        ),
    );
    write(
        &dir,
        "js.hpl",
        &pipeline(
            &[("inject", "MetaInject")],
            &[],
            "<connection>nowhere</connection>",
        ),
    );
    write(
        &dir,
        "main.hwf",
        r#"<workflow><name>main</name><actions>
              <action><name>Start</name><type>SPECIAL</type></action>
              <action><name>run</name><type>PIPELINE</type><filename>${PROJECT_HOME}/linear.hpl</filename></action>
              <action><name>gone</name><type>PIPELINE</type><filename>${PROJECT_HOME}/gone.hpl</filename></action>
            </actions><hops/></workflow>"#,
    );
    write(&dir, "broken.hpl", "<pipeline><info>");

    let r = analyze(&dir, &[]).unwrap();
    let s = &r.summary;
    assert!(r.project.has_config);
    assert_eq!((s.pipelines, s.workflows, r.unreadable.len()), (3, 1, 1));
    assert_eq!((r.coverage.total, r.coverage.parsed), (5, 4));
    assert_eq!(
        r.coverage.all_files_rate,
        Some(r.coverage.ready as f64 / 5.0)
    );
    assert_eq!(
        r.coverage.parsed_files_rate,
        Some(r.coverage.ready as f64 / 4.0)
    );
    assert_eq!((s.transforms, s.transforms_with_equivalent), (7, 5));
    assert_eq!(s.pipelines_ready_after, [1, 1, 2, 2, 2, 2, 2]);
    assert_eq!(s.workflows_ready_after, [0, 0, 0, 1, 1, 1, 1]);
    assert_eq!(s.pipelines_not_covered, 1);

    let file = |name: &str| r.files.iter().find(|f| f.path == Path::new(name)).unwrap();
    let linear = file("linear.hpl");
    assert_eq!(linear.ready_after, Some(1));
    assert!(
        linear.needs.is_empty() && linear.warnings.is_empty(),
        "{linear:?}"
    );
    let branch = file("sub/branch.hpl");
    assert_eq!(branch.ready_after, Some(3));
    // Phases 2 and 3 are released: nothing left to wait for.
    assert!(branch.needs.is_empty(), "{branch:?}");
    assert!(branch.status <= Status::Partial, "{branch:?}");
    assert!(branch.warnings[0].contains("${MISSING}"), "{branch:?}");
    let js = file("js.hpl");
    assert_eq!(js.ready_after, None);
    assert_eq!(js.status, Status::Unsupported);
    let counted: usize =
        s.pipelines_by_status.iter().sum::<usize>() + s.workflows_by_status.iter().sum::<usize>();
    assert_eq!(counted, 4);
    assert!(js.warnings[0].contains("\"nowhere\""), "{js:?}");
    let main = file("main.hwf");
    assert!(
        main.warnings.iter().any(|w| w.contains("gone.hpl")),
        "{main:?}"
    );

    let pg = r.connections.iter().find(|c| c.name == "dwh").unwrap();
    assert_eq!(pg.database.as_deref(), Some("POSTGRESQL"));
    let text = r.to_text();
    assert!(
        text.contains("with a Hoppin equivalent  5 (71.4%)"),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn workflow(runs: &[(&str, &str)]) -> String {
    let mut s = String::from(
        "<workflow><name>w</name><actions><action><name>Start</name><type>SPECIAL</type><start>Y</start></action>",
    );
    for (kind, file) in runs {
        s += &format!(
            "<action><name>{file}</name><type>{kind}</type><filename>${{PROJECT_HOME}}/{file}</filename><wait_until_finished>Y</wait_until_finished></action>"
        );
    }
    s += "</actions><hops>";
    let mut from = "Start";
    for (_, file) in runs {
        s += &format!(
            "<hop><from>{from}</from><to>{file}</to><enabled>Y</enabled><evaluation>Y</evaluation><unconditional>Y</unconditional></hop>"
        );
        from = file;
    }
    s + "</hops></workflow>"
}

#[test]
fn child_wait_modes_and_timeouts_are_not_reported_equivalent() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-child-wait-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write(
        &dir,
        "project-config.json",
        r#"{"config":{"variables":[]}}"#,
    );
    write(
        &dir,
        "child.hpl",
        &pipeline(
            &[("in", "CSVInput"), ("out", "TextFileOutput")],
            &[("in", "out")],
            "<filename>input.csv</filename><fields><field><name>value</name><type>String</type></field></fields><file><name>output</name><extention>csv</extention></file>",
        ),
    );
    let base = workflow(&[("PIPELINE", "child.hpl")]);
    for (setting, partial, code) in [
        ("", true, Some("child_async_mismatch")),
        (
            "<wait_until_finished>N</wait_until_finished>",
            true,
            Some("child_async_mismatch"),
        ),
        ("<wait_until_finished>Y</wait_until_finished>", false, None),
        (
            "<wait_until_finished>Y</wait_until_finished><wait_timeout>0</wait_timeout>",
            false,
            None,
        ),
        (
            "<wait_until_finished>Y</wait_until_finished><wait_timeout>500</wait_timeout>",
            true,
            Some("child_timeout_mismatch"),
        ),
        (
            "<wait_until_finished>Y</wait_until_finished><wait_timeout>${TIMEOUT}</wait_timeout>",
            true,
            Some("child_timeout_mismatch"),
        ),
    ] {
        write(
            &dir,
            "parent.hwf",
            &base.replace("<wait_until_finished>Y</wait_until_finished>", setting),
        );
        let report = analyze(&dir, &[]).unwrap();
        let parent = report
            .files
            .iter()
            .find(|f| f.path == Path::new("parent.hwf"))
            .unwrap();
        assert_eq!(
            parent.status == Status::Partial,
            partial,
            "{setting}: {parent:?}"
        );
        if let Some(code) = code {
            assert!(
                parent
                    .warning_details
                    .iter()
                    .any(|w| w.code == code && w.impact == "data"),
                "{parent:?}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn undeclared_csv_fields_make_parent_workflows_partial() {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-hop-undeclared-parent-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    write(
        &dir,
        "project-config.json",
        r#"{"config":{"variables":[]}}"#,
    );
    write(
        &dir,
        "child.hpl",
        &pipeline(
            &[("in", "CSVInput"), ("out", "TextFileOutput")],
            &[("in", "out")],
            "<filename>input.csv</filename><file><name>output</name><extention>csv</extention></file>",
        ),
    );
    let parent_workflow = workflow(&[("PIPELINE", "child.hpl")])
        .replace("<wait_until_finished>Y</wait_until_finished>", "");
    write(&dir, "parent.hwf", &parent_workflow);
    let report = analyze(&dir, &[]).unwrap();
    let child = report
        .files
        .iter()
        .find(|f| f.path == Path::new("child.hpl"))
        .unwrap();
    let parent = report
        .files
        .iter()
        .find(|f| f.path == Path::new("parent.hwf"))
        .unwrap();
    assert_eq!(child.status, Status::Partial);
    assert!(
        child
            .warning_details
            .iter()
            .any(|w| w.code == "csv_undeclared_fields" && w.impact == "data")
    );
    assert_eq!(parent.status, Status::Partial);
    assert!(
        parent
            .status_notes
            .iter()
            .any(|note| note.ends_with(crate::import_wf::ASYNC_CHILD_NOTE))
    );
    assert!(
        parent
            .status_notes
            .iter()
            .any(|note| note.contains("child.hpl") && note.contains("partial"))
    );
    assert_eq!(report.coverage.ready, 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn nested_workflow_status_propagates() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-nested-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write(
        &dir,
        "project-config.json",
        r#"{"config":{"variables":[]}}"#,
    );
    // a → b → c (unsupported): a sorts before b, so b's new status must
    // reach a in a later round.
    write(&dir, "a.hwf", &workflow(&[("WORKFLOW", "b.hwf")]));
    write(&dir, "b.hwf", &workflow(&[("PIPELINE", "c.hpl")]));
    write(
        &dir,
        "c.hpl",
        &pipeline(&[("inject", "MetaInject")], &[], ""),
    );
    // x ⇄ y run each other and z is fine: the loop ends, both stay ready.
    write(
        &dir,
        "x.hwf",
        &workflow(&[("WORKFLOW", "y.hwf"), ("PIPELINE", "z.hpl")]),
    );
    write(&dir, "y.hwf", &workflow(&[("WORKFLOW", "x.hwf")]));
    write(
        &dir,
        "z.hpl",
        &pipeline(
            &[("in", "CSVInput"), ("out", "TextFileOutput")],
            &[("in", "out")],
            "<filename>/d/a.csv</filename><fields><field><name>value</name><type>String</type></field></fields><file><name>/d/b</name><extention>csv</extention></file>",
        ),
    );
    // p ⇄ q run each other and q also runs c: both end partial.
    write(&dir, "p.hwf", &workflow(&[("WORKFLOW", "q.hwf")]));
    write(
        &dir,
        "q.hwf",
        &workflow(&[("WORKFLOW", "p.hwf"), ("PIPELINE", "c.hpl")]),
    );

    // An independently unsupported workflow still reports its child edge.
    write(
        &dir,
        "d.hwf",
        &workflow(&[("PIPELINE", "c.hpl"), ("EVAL", "unused")]),
    );

    let r = analyze(&dir, &[]).unwrap();
    let file = |name: &str| r.files.iter().find(|f| f.path == Path::new(name)).unwrap();
    assert!(
        file("z.hpl").status <= Status::ReadyWithWarnings,
        "{:?}",
        file("z.hpl")
    );
    assert_eq!(file("c.hpl").status, Status::Unsupported);
    let d = file("d.hwf");
    assert!(d.status > Status::ReadyWithWarnings);
    assert_eq!(d.dependencies.len(), 1);
    assert_eq!(d.dependencies[0].path, Path::new("c.hpl"));
    assert_eq!(d.dependencies[0].status, Status::Unsupported);
    let b = file("b.hwf");
    assert_eq!(b.status, Status::Partial, "{b:?}");
    assert!(
        b.status_notes
            .iter()
            .any(|n| n.contains("c.hpl") && n.contains("unsupported")),
        "{b:?}"
    );
    assert_eq!(b.dependencies[0].path, Path::new("c.hpl"));
    assert_eq!(b.dependencies[0].status, Status::Unsupported);
    let a = file("a.hwf");
    assert_eq!(a.dependencies[0].path, Path::new("b.hwf"));
    assert_eq!(a.dependencies[0].status, Status::Partial);
    assert_eq!(a.status, Status::Partial, "{a:?}");
    assert!(
        a.status_notes
            .iter()
            .any(|n| n.contains("b.hwf") && n.contains("partial")),
        "{a:?}"
    );
    for name in ["x.hwf", "y.hwf"] {
        assert!(
            file(name).status <= Status::ReadyWithWarnings,
            "{:?}",
            file(name)
        );
    }
    for name in ["p.hwf", "q.hwf"] {
        let f = file(name);
        assert_eq!(f.status, Status::Partial, "{f:?}");
        let notes: Vec<_> = f
            .status_notes
            .iter()
            .filter(|n| n.starts_with("runs "))
            .collect();
        let unique: BTreeSet<_> = notes.iter().collect();
        assert_eq!(notes.len(), unique.len(), "notes are not repeated: {f:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nothing_to_analyze() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-empty-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert!(analyze(&dir, &[]).unwrap_err().contains("no .hpl or .hwf"));
    assert!(
        analyze(&dir.join("nope"), &[])
            .unwrap_err()
            .contains("does not exist")
    );
    let _ = std::fs::remove_dir_all(&dir);
}
