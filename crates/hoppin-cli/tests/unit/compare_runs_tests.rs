use super::*;
fn workflow() -> Record {
    Record {
        exit_code: 0,
        explicit_exit: true,
        report: json!({"kind":"workflow","status":"success","ok":true,"actions":[
            {"name":"private-URL-secret","type":"pipeline","depth":0,"ok":true,"missing":false,"data_failure":false,"message":"secret payload","counts":{"read":10,"output_rows":8,"excluded":1,"rejected":1}},
            {"name":"load","type":"sql","depth":0,"ok":true,"missing":false,"data_failure":false,"counts":null}
        ]}),
    }
}
#[test]
fn workflow_trace_checks_ten_independent_properties() {
    let before = workflow();
    assert!(compare(&before, &workflow()).differences.is_empty());
    assert!(compare(&before, &workflow()).unavailable.is_empty());
    let cases: [(&str, &str, Value); 10] = [
        (
            "action name and path",
            "/actions/0/name",
            json!("different"),
        ),
        ("action type", "/actions/0/type", json!("shell")),
        ("nested depth", "/actions/0/depth", json!(1)),
        ("action success", "/actions/0/ok", json!(false)),
        ("missing input", "/actions/0/missing", json!(true)),
        ("data failure", "/actions/0/data_failure", json!(true)),
        ("read count", "/actions/0/counts/read", json!(9)),
        ("output count", "/actions/0/counts/output_rows", json!(7)),
        ("excluded count", "/actions/0/counts/excluded", json!(2)),
        ("rejected count", "/actions/0/counts/rejected", json!(2)),
    ];
    for (label, pointer, value) in cases {
        let mut after = workflow();
        *after.report.pointer_mut(pointer).unwrap() = value;
        let result = compare(&before, &after);
        assert!(!result.differences.is_empty(), "{label}");
        assert!(!format!("{:?}", result.differences).contains("secret"));
    }
    let mut after = workflow();
    after.exit_code = 2;
    assert!(
        compare(&before, &after)
            .differences
            .contains(&"exit_code".into())
    );
    let mut after = workflow();
    after.report["actions"].as_array_mut().unwrap().swap(0, 1);
    assert!(
        compare(&before, &after)
            .differences
            .iter()
            .any(|p| p.contains("name"))
    );
    let mut after = workflow();
    let repeated = after.report["actions"][1].clone();
    after.report["actions"]
        .as_array_mut()
        .unwrap()
        .push(repeated);
    assert!(
        compare(&before, &after)
            .differences
            .contains(&"actions.occurrences".into())
    );
}
#[test]
fn incomplete_reports_never_compare_equal() {
    let before = workflow();
    let mut after = workflow();
    after.report["actions"][0]["counts"] = Value::Null;
    assert!(
        compare(&before, &after)
            .unavailable
            .iter()
            .any(|p| p.ends_with("counts.read"))
    );
    after = workflow();
    after.explicit_exit = false;
    assert!(
        compare(&before, &after)
            .unavailable
            .contains(&"observed_exit_code".into())
    );
    after = workflow();
    after.report["ok"] = json!("true");
    assert!(compare(&before, &after).unavailable.contains(&"ok".into()));
}
#[test]
fn pipeline_totals_and_step_routes_are_compared() {
    let report = json!({"kind":"pipeline","status":"rejected_rows","ok":true,"rows_read":3,"rows_written":1,"rows_left_out":1,"rows_rejected":1,
        "steps":[{"name":"step","type":"filter","rows_in":3,"rows_out":1,"left_out":1,"to_false_route":0,"to_error_route":0,"rejected":1}]});
    let before = Record {
        report: report.clone(),
        exit_code: 2,
        explicit_exit: true,
    };
    let mut after = Record {
        report,
        exit_code: 2,
        explicit_exit: true,
    };
    assert!(compare(&before, &after).unavailable.is_empty());
    for pointer in [
        "/rows_read",
        "/rows_written",
        "/rows_left_out",
        "/rows_rejected",
        "/steps/0/rows_in",
        "/steps/0/rows_out",
        "/steps/0/left_out",
        "/steps/0/to_false_route",
        "/steps/0/to_error_route",
        "/steps/0/rejected",
    ] {
        *after.report.pointer_mut(pointer).unwrap() = json!(999);
        assert!(
            !compare(&before, &after).differences.is_empty(),
            "{pointer}"
        );
        after.report = before.report.clone();
    }
}
