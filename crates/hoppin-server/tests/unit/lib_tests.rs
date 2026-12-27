use super::*;
use axum::http::Request;
use tower::ServiceExt as _;

#[test]
fn file_names_stay_in_the_folder() {
    assert_eq!(safe_file_name(Some("../../etc/passwd")), "passwd");
    assert_eq!(
        safe_file_name(Some("C:\\data\\売上_202611.csv")),
        "売上_202611.csv"
    );
    assert_eq!(safe_file_name(Some("..")), "upload.csv");
    assert_eq!(safe_file_name(None), "upload.csv");
    assert_eq!(safe_file_name(Some("a<b>.csv")), "ab.csv");
}

#[test]
fn query_options() {
    let q = InspectQuery {
        encoding: Some("cp932".into()),
        lang: Some("ja".into()),
        delimiter: Some("tab".into()),
        ..Default::default()
    };
    let o = options_from_query(&q).unwrap();
    assert_eq!(o.encoding, Some(TextEncoding::ShiftJis));
    assert_eq!(o.lang, Some(LangHint::Ja));
    assert_eq!(o.delimiter, Some(b'\t'));

    let auto = InspectQuery {
        encoding: Some("auto".into()),
        lang: Some("en".into()),
        ..Default::default()
    };
    let o = options_from_query(&auto).unwrap();
    assert_eq!(o.encoding, None);
    assert_eq!(o.lang, None);

    let bad = InspectQuery {
        encoding: Some("koi8-r".into()),
        ..Default::default()
    };
    assert!(options_from_query(&bad).is_err());
}

async fn call(req: Request<Body>) -> (StatusCode, serde_json::Value) {
    let res = router().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

#[tokio::test]
async fn prometheus_metrics_endpoint_is_text_and_obeys_host_policy() {
    let response = router()
        .oneshot(
            Request::get("/metrics")
                .header(header::HOST, "localhost:8080")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/plain; version=0.0.4; charset=utf-8"
    );
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert!(
        std::str::from_utf8(&body)
            .unwrap()
            .contains("# TYPE hoppin_runs_active gauge\n")
    );
    let forbidden = router()
        .oneshot(
            Request::get("/metrics")
                .header(header::HOST, "evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn health_reports_version() {
    let (status, v) = call(Request::get("/api/health").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(v["version"], hoppin_core::VERSION);
}

#[tokio::test]
async fn inspect_shift_jis_upload() {
    // 「店舗,売上\n渋谷,1200\n新宿,980\n」 in Shift_JIS.
    let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode("店舗,売上\n渋谷,1200\n新宿,980\n");
    let req = Request::post("/api/inspect?name=%E5%A3%B2%E4%B8%8A_202611.csv&lang=ja")
        .body(Body::from(bytes.into_owned()))
        .unwrap();
    let (status, v) = call(req).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(v["file"], "売上_202611.csv");
    assert_eq!(v["encoding"], "cp932");
    assert_eq!(v["delimiter_char"], ",");
    assert_eq!(v["period"], "202611");
    assert_eq!(v["rows"], 2);
    assert_eq!(v["headers"], serde_json::json!(["店舗", "売上"]));
    assert_eq!(
        v["sample"][0]["fields"],
        serde_json::json!(["渋谷", "1200"])
    );
    assert_eq!(v["columns"][1]["type"], "integer");
}

#[tokio::test]
async fn inspect_rejects_unknown_encoding() {
    let req = Request::post("/api/inspect?name=a.csv&encoding=nope")
        .body(Body::from("a,b\n1,2\n"))
        .unwrap();
    let (status, v) = call(req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap().contains("unknown encoding"));
}

#[tokio::test]
async fn excel_upload() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/excel/report_layout.xlsx");
    let bytes = std::fs::read(path).unwrap();
    let req = Request::post("/api/excel?name=report_layout.xlsx&range=B4:C&lang=ja")
        .body(Body::from(bytes.clone()))
        .unwrap();
    let (status, v) = call(req).await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(v["format"], "xlsx");
    assert_eq!(v["range"], "B4:C");
    assert_eq!(v["headers"], serde_json::json!(["日付", "得意先名"]));
    assert!(v["grid"]["rows"].as_array().unwrap().len() > 3);

    let req = Request::post("/api/excel?name=report_layout.xlsx&range=Z1:A1")
        .body(Body::from(bytes))
        .unwrap();
    let (status, v) = call(req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(v["code"], "excel_bad_range");
    assert_eq!(v["params"]["value"], "Z1:A1");
}

#[test]
fn local_hosts() {
    for h in [
        "localhost",
        "localhost:4580",
        "127.0.0.1:4580",
        "192.168.1.5",
        "[::1]:4580",
    ] {
        assert!(is_local_host(h), "{h}");
    }
    for h in [
        "evil.example",
        "evil.example:4580",
        "localhost.evil.example",
        "[evil]:1",
    ] {
        assert!(!is_local_host(h), "{h}");
    }
}

#[tokio::test]
async fn other_host_names_are_refused() {
    let res = router()
        .oneshot(
            Request::get("/api/health")
                .header(header::HOST, "rebind.example:4580")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = router()
        .oneshot(
            Request::get("/api/health")
                .header(header::HOST, "127.0.0.1:4580")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn replace_api_and_loopback_policy() {
    let res = router()
        .oneshot(
            Request::get("/api/health")
                .header(header::HOST, "192.168.1.5:4580")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = router_with(Options {
        token: None,
        planner: None,
        runner: None,
        any_host: true,
        verifier: None,
        ..Options::default()
    })
    .oneshot(
        Request::get("/api/health")
            .header(header::HOST, "192.168.1.5:4580")
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let res = router()
        .oneshot(
            Request::post("/api/replace/plan")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_IMPLEMENTED);
}

#[tokio::test]
async fn a_replace_runs_only_what_was_reviewed() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("sales_202611.csv"), "YM,AMOUNT\n202611,1\n").unwrap();
    let runner: replace::Runner = std::sync::Arc::new(|args: &[String], digest: &str| {
        assert!(args.contains(&"--table".to_string()));
        match digest {
            "reviewed" => Ok(replace::RunView {
                rows: 1,
                unchanged: false,
                load_id: "load-1".into(),
            }),
            _ => Err(replace::RunError::Changed),
        }
    });
    let options = Options {
        runner: Some(runner),
        ..Options::default()
    };
    let send = |digest: &str, options: Options| {
        let body = serde_json::json!({
            "form": {
                "folder": dir.path(), "pattern": "*.csv", "table": "DB.S.T",
                "period_column": "YM", "columns": ["YM", "AMOUNT"], "period": "202611",
            },
            "digest": digest,
        });
        router_with(options).oneshot(
            Request::post("/api/replace/run")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
    };
    let res = send("reviewed", options.clone()).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let res = send("stale", options.clone()).await.unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let body = axum::body::to_bytes(res.into_body(), 4096).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("\"code\":\"changed\""));
    let res = send("", options).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let res = send("reviewed", Options::default()).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_IMPLEMENTED);
}

#[tokio::test]
async fn pipeline_api() {
    let (status, v) = call(
        Request::get("/api/pipeline/steps")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(v.as_array().unwrap().len() > 30);

    let src = "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"a.csv\"\n[[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"b.csv\"\n";
    let (status, v) = call(
        Request::post("/api/pipeline/parse")
            .body(Body::from(src))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(v["problem"], serde_json::Value::Null);
    assert_eq!(v["pipeline"]["hops"][0]["from"], "in");

    let req = Request::post("/api/pipeline/compose")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(v["pipeline"].to_string()))
        .unwrap();
    let (status, c) = call(req).await;
    assert_eq!(status, StatusCode::OK, "{c}");
    assert!(c["toml"].as_str().unwrap().contains("name = \"out\""));
}

#[tokio::test]
async fn hop_workflow_upload_preserves_kind_and_warns_about_children() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/hop/convert/月次処理.hwf");
    let body = std::fs::read(file).unwrap();
    let (status, result) = call(
        Request::post("/api/pipeline/import-hop?name=monthly.HWF")
            .body(Body::from(body))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["problem"], serde_json::Value::Null, "{result}");
    assert_eq!(result["pipeline"]["kind"], "workflow");
    assert_eq!(
        result["pipeline"]["layout"]["売上変換"],
        serde_json::json!([500, 75])
    );
    assert!(
        result["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().is_some_and(|s| s.contains("child pipelines")))
    );
}

#[tokio::test]
async fn unknown_api_path_is_json_404() {
    let (status, _) = call(Request::get("/api/nope").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn root_serves_html() {
    let res = router()
        .oneshot(Request::get("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let ct = res.headers()[header::CONTENT_TYPE].to_str().unwrap();
    assert!(ct.starts_with("text/html"), "{ct}");
}

#[tokio::test]
async fn whole_input_profiling_has_reproducible_sampling_and_a_bounded_preview() {
    let csv = format!(
        "id,value\n{}",
        (0..2000)
            .map(|n| format!("{n},{}\n", if n < 1000 { "first" } else { "last" }))
            .collect::<String>()
    );
    let sample = |query: &str| {
        Request::post(format!("/api/inspect?name=sample.csv&{query}"))
            .body(Body::from(csv.clone()))
            .unwrap()
    };
    let (status, first) = call(sample("profile_size=40")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["sample"].as_array().unwrap().len(), PREVIEW_ROWS);
    assert_eq!(first["profile"]["columns"][0]["max"], 39.0);
    let (_, a) = call(sample(
        "profile_sampling=reservoir&profile_size=40&profile_seed=18446744073709551615",
    ))
    .await;
    let (_, b) = call(sample(
        "profile_sampling=reservoir&profile_size=40&profile_seed=18446744073709551615",
    ))
    .await;
    assert_eq!(a["profile"], b["profile"]);
    assert_eq!(a["profile"]["seed"], "18446744073709551615");
    assert_eq!(a["profile"]["rows_seen"], 2000);
    assert_eq!(a["profile"]["sampled_rows"], 40);
    assert_eq!(a["profile"]["complete"], false);
    assert!(a["profile"]["columns"][0]["max"].as_f64().unwrap() > 1500.0);
    assert_eq!(a["sample"], first["sample"]);
    for q in [
        "profile_sampling=bogus",
        "profile_size=0",
        "profile_size=10001",
        "profile_seed=-1",
        "profile_seed=18446744073709551616",
    ] {
        let (status, _) = call(sample(q)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{q}");
    }
}
