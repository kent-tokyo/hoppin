//! Approval proofs bind complete data, schema and resolved pipeline settings.
use hoppin_engine::{
    definition::{PipelineDef, parse},
    reliability::{QualityReview, ReviewProof},
    runner::{RunOptions, run},
};
use std::sync::Arc;
const PIPELINE: &str = r#"
[[steps]]
name='input'
type='csv-input'
file='input.csv'
[[steps]]
name='gate'
type='quality-gate'
memory='1'
rules=[{name='volume',metric='row-count',max='1',action='hold'}]
[[steps]]
name='output'
type='csv-output'
file='output.csv'
"#;
fn approved(previous: &QualityReview) -> Arc<QualityReview> {
    let mut proofs = std::collections::BTreeMap::new();
    for p in previous
        .approvals()
        .into_iter()
        .chain(previous.pending().into_iter().map(|r| r.proof))
    {
        proofs.insert(p.step, p.digest);
    }
    Arc::new(
        QualityReview::new(
            previous.nonce().into(),
            proofs
                .into_iter()
                .map(|(step, digest)| ReviewProof { step, digest })
                .collect(),
        )
        .unwrap(),
    )
}
fn options(dir: &std::path::Path, review: Arc<QualityReview>) -> RunOptions {
    RunOptions {
        base_dir: dir.into(),
        quality_review: Some(review),
        ..Default::default()
    }
}
fn source(dir: &std::path::Path) {
    std::fs::write(dir.join("input.csv"), "id\nA\nB\n").unwrap();
    std::fs::write(dir.join("output.csv"), "published\n").unwrap();
}
fn hold(def: &PipelineDef, dir: &std::path::Path) -> Arc<QualityReview> {
    let review = Arc::new(QualityReview::fresh());
    let e = run(def, &options(dir, review.clone())).unwrap_err();
    assert!(e.contains("approval required"), "{e}");
    assert!(!review.pending().is_empty());
    review
}
#[test]
fn approval_rechecks_spilled_data_and_is_single_use() {
    let d = tempfile::tempdir().unwrap();
    source(d.path());
    let def = parse(PIPELINE).unwrap();
    let review = hold(&def, d.path());
    assert_eq!(review.pending()[0].rows, 2);
    assert_eq!(review.pending()[0].rules[0].value, "2");
    assert_eq!(
        std::fs::read_to_string(d.path().join("output.csv")).unwrap(),
        "published\n"
    );
    let next = approved(&review);
    let r = run(&def, &options(d.path(), next.clone())).unwrap();
    assert_eq!(r.report.written, 2);
    let text = std::fs::read_to_string(d.path().join("output.csv")).unwrap();
    assert!(text.contains("approved"));
    assert!(
        run(&def, &options(d.path(), next))
            .unwrap_err()
            .contains("one run only")
    );
}
#[test]
fn unchanged_metrics_do_not_authorize_changed_rows_schema_or_outputs() {
    for change in ["data", "schema", "output", "rule"] {
        let d = tempfile::tempdir().unwrap();
        source(d.path());
        let def = parse(PIPELINE).unwrap();
        let review = hold(&def, d.path());
        let mut changed = def.clone();
        match change {
            "data" => std::fs::write(d.path().join("input.csv"), "id\nC\nD\n").unwrap(),
            "schema" => std::fs::write(d.path().join("input.csv"), "id,note\nA,x\nB,y\n").unwrap(),
            "output" => {
                changed =
                    parse(&PIPELINE.replace("file='output.csv'", "file='different.csv'")).unwrap()
            }
            _ => {
                changed = parse(&PIPELINE.replace("name='volume'", "name='changed rule'")).unwrap()
            }
        }
        let next = approved(&review);
        let e = run(&changed, &options(d.path(), next.clone())).unwrap_err();
        assert!(e.contains("approval required"), "{change}: {e}");
        assert_eq!(next.pending()[0].rules[0].value, "2");
        assert_ne!(
            next.pending()[0].proof.digest,
            review.pending()[0].proof.digest
        );
        assert_eq!(
            std::fs::read_to_string(d.path().join("output.csv")).unwrap(),
            "published\n"
        );
        assert!(!d.path().join("different.csv").exists());
    }
}
#[test]
fn multiple_gates_require_separate_decisions_and_never_bypass_errors() {
    let d = tempfile::tempdir().unwrap();
    source(d.path());
    let text=PIPELINE.replace("[[steps]]\nname='output'", "[[steps]]\nname='second'\ntype='quality-gate'\nreport-column='second_report'\nrules=[{name='second volume',metric='row-count',max='1',action='hold'}]\n[[steps]]\nname='output'");
    let def = parse(&text).unwrap();
    let first = hold(&def, d.path());
    let second = approved(&first);
    assert!(run(&def, &options(d.path(), second.clone())).is_err());
    assert_eq!(second.pending()[0].proof.step, "second");
    let third = approved(&second);
    assert_eq!(
        run(&def, &options(d.path(), third)).unwrap().report.written,
        2
    );
    source(d.path());
    let def = parse(&PIPELINE.replace(
        "max='1',action='hold'}]",
        "max='1',action='hold'},{name='hard rule',metric='row-count',max='0',action='error'}]",
    ))
    .unwrap();
    let ctx = Arc::new(QualityReview::fresh());
    let e = run(&def, &options(d.path(), ctx.clone())).unwrap_err();
    assert!(e.contains("hard rule"));
    assert!(ctx.pending().is_empty());
    assert_eq!(
        std::fs::read_to_string(d.path().join("output.csv")).unwrap(),
        "published\n"
    );
}
#[test]
fn no_row_values_are_stored_in_review_requests() {
    let d = tempfile::tempdir().unwrap();
    source(d.path());
    std::fs::write(
        d.path().join("input.csv"),
        "id\nprivate-first\nprivate-second\n",
    )
    .unwrap();
    let review = hold(&parse(PIPELINE).unwrap(), d.path());
    let json = serde_json::to_string(&review.pending()).unwrap();
    assert!(!json.contains("private-first"));
    assert!(!json.contains("private-second"));
    assert_eq!(review.pending()[0].proof.digest.len(), 64);
}

#[test]
fn approval_keeps_database_rows_unpublished_until_the_decision_is_verified() {
    let d = tempfile::tempdir().unwrap();
    source(d.path());
    let path = d.path().join("output.sqlite");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE target(id TEXT,quality_report TEXT)")
        .unwrap();
    let text = PIPELINE.replace(
        "type='csv-output'\nfile='output.csv'",
        &format!(
            "type='db-output'\nurl='sqlite:{}'\ntable='target'",
            path.display()
        ),
    );
    let def = parse(&text).unwrap();
    let review = hold(&def, d.path());
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM target", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    let next = approved(&review);
    run(&def, &options(d.path(), next.clone())).unwrap();
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM target", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert!(run(&def, &options(d.path(), next)).is_err());
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM target", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
}

#[test]
fn an_approval_cannot_be_retargeted_by_changing_the_base_directory() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    source(a.path());
    source(b.path());
    let def = parse(PIPELINE).unwrap();
    let original = hold(&def, a.path());
    let reviewed = approved(&original);
    let e = run(&def, &options(b.path(), reviewed.clone())).unwrap_err();
    assert!(e.contains("approval required"));
    assert_eq!(
        std::fs::read_to_string(b.path().join("output.csv")).unwrap(),
        "published\n"
    );
}
