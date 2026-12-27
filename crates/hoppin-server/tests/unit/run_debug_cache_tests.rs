use super::*;
use crate::pipeline::parse_text;

fn parsed(src: &str) -> Pipeline {
    let answer = parse_text(src);
    assert_eq!(answer.problem, None);
    answer.pipeline.unwrap()
}

#[test]
fn cached_preview_reuses_all_rows_and_invalidates_upstream_changes() {
    clear_cache();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.csv");
    let input = format!(
        "name,n\n{}",
        (0..160)
            .map(|i| format!("item{i},{i}\n"))
            .collect::<String>()
    );
    std::fs::write(&file, input).unwrap();
    let mut p = parsed(
        r#"format = 1
[[steps]]
name = "source"
type = "csv-input"
file = "source.csv"
[[steps]]
name = "calc"
type = "calc"
columns = { "result" = "to_integer(n) * 2" }
[[steps]]
name = "output"
type = "csv-output"
file = "result.csv"
"#,
    );
    let snapshot = cache_inputs(&p, "calc", &[], dir.path()).unwrap();
    assert_eq!(snapshot.inputs[0].rows, 160);
    assert!(!dir.path().join("result.csv").exists());
    // Changing the source file does not change the explicitly cached rows.
    std::fs::write(&file, "name,n\nnew,1\n").unwrap();
    p.steps
        .iter_mut()
        .find(|s| s.name == "calc")
        .unwrap()
        .fields[0]
        .value = "{ result = \"to_integer(n) * 3\" }".into();
    let a = replay_cached(&p, "calc", snapshot.cache_id, &[], dir.path()).unwrap();
    assert_eq!(a.routes[0].total, 160);
    assert_eq!(a.routes[0].rows.len(), 100);
    assert_eq!(a.routes[0].rows[0], ["item0", "0", "0"]);
    assert_eq!(a.routes[0].rows[99], ["item99", "99", "297"]);
    assert!(!dir.path().join("result.csv").exists());
    // Re-run the changed step and a later filter from the same snapshot.
    let downstream = parsed(
        r#"format = 1
[[steps]]
name = "source"
type = "csv-input"
file = "source.csv"
[[steps]]
name = "calc"
type = "calc"
columns = { "result" = "to_integer(n) * 3" }
[[steps]]
name = "filter"
type = "filter"
condition = "result >= 300"
[[steps]]
name = "output"
type = "csv-output"
file = "result.csv"
"#,
    );
    let later = replay_to(
        &downstream,
        "calc",
        "output",
        snapshot.cache_id,
        &[],
        dir.path(),
    )
    .unwrap();
    assert_eq!(later.step, "output");
    assert_eq!(later.routes[0].total, 60);
    assert_eq!(later.routes[0].rows[0], ["item100", "100", "300"]);
    assert!(later.counts.iter().any(|c| c.step == "calc"));
    assert!(later.counts.iter().any(|c| c.step == "filter"));
    assert!(!dir.path().join("result.csv").exists());
    let mut extra = downstream.clone();
    extra.steps.push(Step {
        name: "foreign".into(),
        ty: "csv-input".into(),
        fields: vec![Field {
            key: "file".into(),
            value: "\"must-not-read.csv\"".into(),
        }],
    });
    extra.hops.push(Hop {
        from: "foreign".into(),
        to: "filter".into(),
        when: "rows".into(),
    });
    let error =
        replay_to(&extra, "calc", "output", snapshot.cache_id, &[], dir.path()).unwrap_err();
    assert!(error.contains("outside the cache"), "{error}");
    assert!(
        replay_to(
            &downstream,
            "calc",
            "source",
            snapshot.cache_id,
            &[],
            dir.path()
        )
        .is_err()
    );
    // Stop on matching input rows, resume for the next hit, then cancel.
    let debug = super::super::start_debug(
        p.clone(),
        "calc".into(),
        snapshot.cache_id,
        "to_integer(n) >= 2".into(),
        vec![],
        dir.path().to_path_buf(),
    )
    .unwrap();
    let wait = |state: &str, hits: u64| {
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let result = super::super::debug_status(debug.id).unwrap();
            if result.state == state && result.hits == hits {
                break result;
            }
            assert!(
                Instant::now() < deadline,
                "debug session did not reach {state}: {result:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let hit = wait("paused", 1);
    assert_eq!(
        hit.row
            .unwrap()
            .cells
            .iter()
            .find(|c| c.name == "n")
            .unwrap()
            .value
            .as_deref(),
        Some("2")
    );
    super::super::resume_debug(debug.id).unwrap();
    let hit = wait("paused", 2);
    assert_eq!(
        hit.row
            .unwrap()
            .cells
            .iter()
            .find(|c| c.name == "n")
            .unwrap()
            .value
            .as_deref(),
        Some("3")
    );
    super::super::cancel_debug(debug.id).unwrap();
    wait("cancelled", 2);
    assert!(
        safe_definition(&p, dir.path())
            .unwrap_err()
            .contains("user output")
    );
    // Upstream settings and parameters are part of the cache identity.
    let mut changed = p.clone();
    changed
        .steps
        .iter_mut()
        .find(|s| s.name == "source")
        .unwrap()
        .fields[0]
        .value = "\"other.csv\"".into();
    assert!(
        replay_cached(&changed, "calc", snapshot.cache_id, &[], dir.path())
            .unwrap_err()
            .contains("changed")
    );
    assert!(replay_cached(&p, "calc", snapshot.cache_id + 1, &[], dir.path()).is_err());
    clear_cache();
    assert!(replay_cached(&p, "calc", snapshot.cache_id, &[], dir.path()).is_err());

    // Both inputs of a join are replayed as typed cached inputs.
    let join = parsed(
        r#"format = 1
[[steps]]
name = "a"
type = "data-grid"
columns = ["a"]
rows = [["1"], ["2"]]
[[steps]]
name = "b"
type = "data-grid"
columns = ["b"]
rows = [["x"], ["y"]]
[[steps]]
name = "join"
type = "join"
left = "a"
right = "b"
how = "cross"
[[steps]]
name = "out"
type = "csv-output"
file = "join.csv"
[[hops]]
from = "a"
to = "join"
[[hops]]
from = "b"
to = "join"
[[hops]]
from = "join"
to = "out"
"#,
    );
    let snapshot = cache_inputs(&join, "join", &[], dir.path()).unwrap();
    assert_eq!(snapshot.inputs.len(), 2);
    let a = replay_cached(&join, "join", snapshot.cache_id, &[], dir.path()).unwrap();
    assert_eq!(a.routes[0].total, 4);
    assert!(!dir.path().join("join.csv").exists());
    clear_cache();

    // A false branch must cache only rows actually sent along that route.
    let branch = parsed(
        r#"format = 1
[[steps]]
name = "source"
type = "data-grid"
columns = ["city"]
rows = [["Tokyo"], ["Osaka"]]
[[steps]]
name = "filter"
type = "filter"
condition = "city = 'Tokyo'"
[[steps]]
name = "calc"
type = "calc"
columns = { label = "city || '!'" }
[[steps]]
name = "yes"
type = "csv-output"
file = "yes.csv"
[[steps]]
name = "out"
type = "csv-output"
file = "no.csv"
[[hops]]
from = "source"
to = "filter"
[[hops]]
from = "filter"
to = "yes"
when = "true"
[[hops]]
from = "filter"
to = "calc"
when = "false"
[[hops]]
from = "calc"
to = "out"
"#,
    );
    let snapshot = cache_inputs(&branch, "calc", &[], dir.path()).unwrap();
    assert_eq!(snapshot.inputs[0].when, "false");
    assert_eq!(snapshot.inputs[0].rows, 1);
    let a = replay_cached(&branch, "calc", snapshot.cache_id, &[], dir.path()).unwrap();
    assert_eq!(a.routes[0].rows[0], ["Osaka", "Osaka!"]);
    assert!(!dir.path().join("yes.csv").exists());
    assert!(!dir.path().join("no.csv").exists());
    clear_cache();

    // Exercise the actual JSON routes using in-memory input data.
    use axum::{
        body::Body,
        http::{Request, StatusCode, header},
    };
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
            async fn send(method: &str, path: &str, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
                let request = Request::builder()
                    .method(method)
                    .uri(path)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap();
                let response = crate::router().oneshot(request).await.unwrap();
                let status = response.status();
                let bytes = response.into_body().collect().await.unwrap().to_bytes();
                let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
                (status, json)
            }
            let (status, answer) = send(
                "POST",
                "/api/pipeline/cache",
                serde_json::json!({"pipeline": join, "step": "join"}),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            let id = answer["cache_id"].as_u64().unwrap();
            let (status, answer) = send(
                "POST",
                "/api/pipeline/preview-cached",
                serde_json::json!({"pipeline": join, "step": "join", "cache_id": id}),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            assert_eq!(answer["routes"][0]["total"], 4);
            let (status, _) = send("DELETE", "/api/pipeline/cache", serde_json::json!({})).await;
            assert_eq!(status, StatusCode::NO_CONTENT);
            let (status, _) = send(
                "POST",
                "/api/pipeline/preview-cached",
                serde_json::json!({"pipeline": join, "step": "join", "cache_id": id}),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);

            let (status, answer) = send("POST", "/api/pipeline/cache", serde_json::json!({"pipeline": branch, "step": "calc"})).await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            let cache_id = answer["cache_id"].as_u64().unwrap();
            let (status, answer) = send("POST", "/api/pipeline/debug", serde_json::json!({"pipeline": branch, "step": "calc", "cache_id": cache_id, "condition": "city = 'Osaka'"})).await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            let debug_id = answer["id"].as_u64().unwrap();
            let url = format!("/api/pipeline/debug/{debug_id}");
            let deadline = Instant::now() + std::time::Duration::from_secs(5);
            loop {
                let (status, result) = send("GET", &url, serde_json::json!({})).await;
                assert_eq!(status, StatusCode::OK);
                if result["state"] == "paused" {
                    assert_eq!(result["row"]["cells"][0]["value"], "Osaka");
                    break;
                }
                assert!(Instant::now() < deadline, "debug session did not pause: {result}");
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let (status, _) = send("POST", &format!("{url}/resume"), serde_json::json!({})).await;
            assert_eq!(status, StatusCode::NO_CONTENT);
            loop {
                let (status, result) = send("GET", &url, serde_json::json!({})).await;
                assert_eq!(status, StatusCode::OK);
                if result["state"] == "finished" {
                    assert_eq!(result["answer"]["routes"][0]["total"], 1);
                    break;
                }
                assert!(Instant::now() < deadline, "debug session did not finish: {result}");
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let (status, _) = send("DELETE", "/api/pipeline/cache", serde_json::json!({})).await;
            assert_eq!(status, StatusCode::NO_CONTENT);
            let (status, _) = send("GET", &url, serde_json::json!({})).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
        });
}
