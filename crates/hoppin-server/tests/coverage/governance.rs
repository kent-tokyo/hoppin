//! Versions, approvals, promotion, reference data and quality reviews over
//! the Web API. One test: the history file and the folder are process-wide.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hoppin_server::history::{self, Store};
use hoppin_server::users::{Users, default_path};
use hoppin_server::{Options, router_with};
use serde_json::{Value, json};
use tower::ServiceExt as _;

struct Client {
    app: Router,
    cookie: String,
}

impl Client {
    async fn raw(
        &self,
        method: &str,
        uri: &str,
        body: Vec<u8>,
        json: bool,
    ) -> (StatusCode, Vec<u8>, Option<String>) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "localhost:4580")
            .header(header::COOKIE, &self.cookie);
        if json {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        let response = self
            .app
            .clone()
            .oneshot(request.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let set = response
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|c| c.to_str().ok())
            .map(|c| c.split(';').next().unwrap().to_string());
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, bytes.to_vec(), set)
    }

    async fn call(&self, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
        let (body, json) = if body.is_null() {
            (Vec::new(), false)
        } else {
            (body.to_string().into_bytes(), true)
        };
        let (status, bytes, _) = self.raw(method, uri, body, json).await;
        let value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        (status, value)
    }

    async fn ok(&self, method: &str, uri: &str, body: Value) -> Value {
        let (status, value) = self.call(method, uri, body.clone()).await;
        assert!(
            status.is_success(),
            "{method} {uri} {body}: {status} {value}"
        );
        value
    }

    async fn status(&self, method: &str, uri: &str, body: Value, want: StatusCode) -> Value {
        let (status, value) = self.call(method, uri, body.clone()).await;
        assert_eq!(status, want, "{method} {uri} {body}: {value}");
        value
    }
}

async fn sign_in(app: &Router, name: &str) -> Client {
    let mut client = Client {
        app: app.clone(),
        cookie: String::new(),
    };
    let body = json!({"name": name, "password": "a long password"}).to_string();
    let (status, _, cookie) = client
        .raw("POST", "/api/sign-in", body.into_bytes(), true)
        .await;
    assert_eq!(status, StatusCode::OK);
    client.cookie = cookie.unwrap();
    // The first password has to be changed before anything else.
    let body = json!({"old": "a long password", "new": "another long password"});
    let (status, _, cookie) = client
        .raw("POST", "/api/password", body.to_string().into_bytes(), true)
        .await;
    assert_eq!(status, StatusCode::OK);
    client.cookie = cookie.unwrap();
    client
}

const PIPELINE: &str = r#"
name = "job"

[[steps]]
name = "input"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "output"
type = "csv-output"
file = "out.csv"
"#;

const HELD: &str = r#"
name = "held"

[[steps]]
name = "input"
type = "data-grid"
columns = ["id"]
rows = [["A"], ["B"]]

[[steps]]
name = "gate"
type = "quality-gate"
rules = [{name = "volume", metric = "row-count", max = "1", action = "hold"}]

[[steps]]
name = "end"
type = "pass"
"#;

async fn pipeline_json(c: &Client, text: &str) -> Value {
    let (_, bytes, _) = c
        .raw(
            "POST",
            "/api/pipeline/parse",
            text.as_bytes().to_vec(),
            false,
        )
        .await;
    let answer: Value = serde_json::from_slice(&bytes).unwrap();
    answer["pipeline"].clone()
}

async fn held_run(c: &Client) -> u64 {
    let pipeline = pipeline_json(c, HELD).await;
    let started = c
        .ok("POST", "/api/pipeline/run", json!({"pipeline": pipeline}))
        .await;
    let id = started["id"].as_u64().unwrap();
    for _ in 0..600 {
        let list = c.ok("GET", "/api/quality-reviews", Value::Null).await;
        if list.as_array().unwrap().iter().any(|e| e["run_id"] == id) {
            return id;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("run {id} never waited for review");
}

#[tokio::test(flavor = "multi_thread")]
async fn governance_api() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_current_dir(dir.path()).unwrap();
    std::fs::write("in.csv", "a\n1\n").unwrap();
    history::install(
        Store::open(&history::default_path(dir.path()), 30)
            .await
            .unwrap(),
    )
    .unwrap();
    let users = Users::open(&default_path(dir.path())).await.unwrap();
    for (name, admin) in [("boss", true), ("chief", true), ("staff", false)] {
        users
            .add(name, admin, &[], "a long password")
            .await
            .unwrap();
    }
    let app = router_with(Options {
        users: Some(Arc::new(users)),
        ..Options::default()
    });
    let boss = sign_in(&app, "boss").await;
    let chief = sign_in(&app, "chief").await;
    let staff = sign_in(&app, "staff").await;

    versions(&boss).await;
    approvals(&boss, &chief, &staff).await;
    promotion(&boss, &chief).await;
    reference_data(&boss, &staff).await;
    quality(&boss, &chief, &staff).await;
    past_runs(&boss).await;
}

async fn past_runs(boss: &Client) {
    std::fs::write("in.csv", "a\n1\nx\n").unwrap();
    let pipeline = pipeline_json(boss, PIPELINE).await;
    let started = boss
        .ok("POST", "/api/pipeline/run", json!({ "pipeline": pipeline }))
        .await;
    let id = started["id"].as_u64().unwrap();
    for _ in 0..600 {
        let state = boss
            .ok("GET", &format!("/api/pipeline/run/{id}"), Value::Null)
            .await;
        if state["done"] == true {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    for query in ["", "?format=json", "?format=csv"] {
        let uri = format!("/api/pipeline/runs/export{query}");
        boss.ok("GET", &uri, Value::Null).await;
    }
    boss.status(
        "GET",
        "/api/pipeline/runs/export?format=xml",
        Value::Null,
        StatusCode::BAD_REQUEST,
    )
    .await;
    boss.ok("GET", "/api/pipeline/runs", Value::Null).await;
    let run = format!("/api/pipeline/runs/{id}");
    boss.ok("GET", &run, Value::Null).await;
    boss.ok("GET", &format!("{run}/repeats"), Value::Null).await;
    let (status, _) = boss
        .call("GET", &format!("{run}/rejected"), Value::Null)
        .await;
    assert!(!status.is_server_error());
    boss.ok("POST", &format!("{run}/again"), json!({})).await;
    let (status, _) = boss.call("POST", &format!("{run}/resume"), json!({})).await;
    assert!(!status.is_server_error());
    for path in ["", "/repeats", "/rejected"] {
        let uri = format!("/api/pipeline/runs/999999{path}");
        boss.status("GET", &uri, Value::Null, StatusCode::NOT_FOUND)
            .await;
    }
    for path in ["again", "resume"] {
        let uri = format!("/api/pipeline/runs/999999/{path}");
        let (status, _) = boss.call("POST", &uri, json!({})).await;
        assert!(status.is_client_error(), "{path}: {status}");
    }
}

async fn create(c: &Client, path: &str, want: StatusCode) -> Value {
    let pipeline = pipeline_json(c, PIPELINE).await;
    let body = json!({"path": path, "pipeline": pipeline});
    c.status("POST", "/api/pipeline/files/new", body, want)
        .await
}

async fn tags(c: &Client, path: &str, tag: &str, want: StatusCode) -> Value {
    let body = json!({"path": path, "tags": [tag]});
    c.status("POST", "/api/pipeline/files/tags", body, want)
        .await
}

async fn versions(boss: &Client) {
    create(boss, "jobs/a.toml", StatusCode::OK).await;
    tags(boss, "jobs/a.toml", "one", StatusCode::OK).await;
    let list_uri = "/api/versions?path=jobs/a.toml";
    let text = std::fs::read_to_string("jobs/a.toml").unwrap();
    std::fs::write("jobs/a.toml", format!("# changed by hand\n{text}")).unwrap();
    let list = boss.ok("GET", list_uri, Value::Null).await;
    assert_eq!(list["kept"], true);
    let versions = list["versions"].as_array().unwrap();
    assert_eq!(versions[0]["how"], "outside");
    let first = versions.last().unwrap()["id"].as_i64().unwrap();
    let newest = versions[0]["id"].as_i64().unwrap();
    for id in [first, newest] {
        let shown = boss
            .ok("GET", &format!("/api/versions/{id}"), Value::Null)
            .await;
        assert!(shown["text"].as_str().unwrap().contains("csv-input"));
    }
    boss.status(
        "GET",
        "/api/versions/99999",
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    boss.status(
        "GET",
        "/api/versions?path=jobs/none.toml",
        Value::Null,
        StatusCode::BAD_REQUEST,
    )
    .await;
    let restore = format!("/api/versions/{first}/restore");
    boss.status(
        "POST",
        &restore,
        json!({"current": "stale"}),
        StatusCode::CONFLICT,
    )
    .await;
    boss.status(
        "POST",
        "/api/versions/99999/restore",
        json!({"current": "x"}),
        StatusCode::NOT_FOUND,
    )
    .await;
    boss.ok("POST", &restore, json!({"current": list["current"]}))
        .await;
}

async fn approvals(boss: &Client, chief: &Client, staff: &Client) {
    let folders = "/api/approvals/folders";
    staff
        .status(
            "POST",
            folders,
            json!({"folders": ["jobs"]}),
            StatusCode::FORBIDDEN,
        )
        .await;
    boss.status(
        "POST",
        folders,
        json!({"folders": ["../x"]}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let many: Vec<String> = (0..101).map(|n| format!("f{n}")).collect();
    boss.status(
        "POST",
        folders,
        json!({ "folders": many }),
        StatusCode::BAD_REQUEST,
    )
    .await;
    boss.ok("POST", folders, json!({"folders": ["jobs", " ", "jobs"]}))
        .await;

    let waiting = tags(boss, "jobs/a.toml", "two", StatusCode::ACCEPTED).await;
    let id = waiting["proposed"].as_i64().unwrap();
    let list = boss.ok("GET", "/api/approvals", Value::Null).await;
    assert_eq!(list["on"], true);
    assert_eq!(list["folders"], json!(["jobs"]));
    let one = format!("/api/approvals/{id}");
    let shown = boss.ok("GET", &one, Value::Null).await;
    assert_eq!(shown["stale"], false);
    boss.status(
        "GET",
        "/api/approvals/999",
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let approve = format!("{one}/approve");
    boss.status("POST", &approve, Value::Null, StatusCode::FORBIDDEN)
        .await;
    staff
        .status("POST", &approve, Value::Null, StatusCode::FORBIDDEN)
        .await;
    chief.ok("POST", &approve, Value::Null).await;
    chief
        .status("POST", &approve, Value::Null, StatusCode::CONFLICT)
        .await;
    chief
        .status(
            "POST",
            "/api/approvals/999/approve",
            Value::Null,
            StatusCode::NOT_FOUND,
        )
        .await;

    // A file changed after it was proposed is not written over.
    let waiting = tags(boss, "jobs/a.toml", "three", StatusCode::ACCEPTED).await;
    let id = waiting["proposed"].as_i64().unwrap();
    let one = format!("/api/approvals/{id}");
    let text = std::fs::read_to_string("jobs/a.toml").unwrap();
    std::fs::write("jobs/a.toml", format!("{text}\n# later\n")).unwrap();
    let shown = boss.ok("GET", &one, Value::Null).await;
    assert_eq!(shown["stale"], true);
    chief
        .status(
            "POST",
            &format!("{one}/approve"),
            Value::Null,
            StatusCode::CONFLICT,
        )
        .await;
    let reject = format!("{one}/reject");
    boss.ok("POST", &reject, Value::Null).await;
    boss.status("POST", &reject, Value::Null, StatusCode::CONFLICT)
        .await;
    boss.status(
        "POST",
        "/api/approvals/999/reject",
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;

    // A new file and a restore wait too.
    let waiting = create(boss, "jobs/b.toml", StatusCode::ACCEPTED).await;
    let id = waiting["proposed"].as_i64().unwrap();
    assert!(!std::path::Path::new("jobs/b.toml").exists());
    chief
        .ok("POST", &format!("/api/approvals/{id}/approve"), Value::Null)
        .await;
    assert!(std::path::Path::new("jobs/b.toml").exists());
    let list = boss
        .ok("GET", "/api/versions?path=jobs/a.toml", Value::Null)
        .await;
    let first = list["versions"].as_array().unwrap().last().unwrap()["id"].clone();
    boss.status(
        "POST",
        &format!("/api/versions/{first}/restore"),
        json!({"current": list["current"]}),
        StatusCode::ACCEPTED,
    )
    .await;
}

async fn promotion(boss: &Client, chief: &Client) {
    let export = "/api/promote/export";
    let out = boss
        .ok(
            "POST",
            export,
            json!({"paths": ["jobs/a.toml", "jobs/b.toml"]}),
        )
        .await;
    boss.status(
        "POST",
        export,
        json!({"paths": ["jobs/none.toml"]}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let mut bundle = out["bundle"].clone();
    for file in bundle["files"].as_array_mut().unwrap() {
        let text = file["text"].as_str().unwrap().replace("out.csv", "new.csv");
        file["text"] = json!(text);
    }
    let check = "/api/promote/check";
    let mut wrong = bundle.clone();
    wrong["format"] = json!("other");
    boss.status(
        "POST",
        check,
        json!({"bundle": wrong}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    let mut odd = bundle.clone();
    let first = odd["files"][0].clone();
    let files = odd["files"].as_array_mut().unwrap();
    files.push(first);
    files.push(json!({"path": "../up.toml", "text": "name = 'x'"}));
    files.push(json!({"path": "c.toml", "text": "not toml ["}));
    let planned = boss.ok("POST", check, json!({ "bundle": odd })).await;
    assert!(
        planned["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["problem"].is_string())
    );

    let planned = boss.ok("POST", check, json!({ "bundle": bundle })).await;
    let base: serde_json::Map<String, Value> = planned["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["path"].as_str().unwrap().to_string(), f["base"].clone()))
        .collect();
    let apply = "/api/promote/apply";
    boss.status(
        "POST",
        apply,
        json!({"bundle": bundle, "base": {}}),
        StatusCode::CONFLICT,
    )
    .await;

    // Both files are under approval: the whole bundle waits.
    for decision in ["reject", "approve"] {
        let done = boss
            .ok("POST", apply, json!({"bundle": bundle, "base": base}))
            .await;
        assert_eq!(done["proposed"].as_array().unwrap().len(), 2, "{done}");
        let list = boss.ok("GET", "/api/approvals", Value::Null).await;
        let open = list["proposals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["status"] == "open" && p["batch"].is_number())
            .unwrap()["id"]
            .clone();
        chief
            .ok(
                "POST",
                &format!("/api/approvals/{open}/{decision}"),
                Value::Null,
            )
            .await;
    }
    assert!(
        std::fs::read_to_string("jobs/b.toml")
            .unwrap()
            .contains("new.csv")
    );

    boss.ok("POST", "/api/approvals/folders", json!({"folders": []}))
        .await;
    let new = json!({
        "format": bundle["format"],
        "version": 1,
        "files": [{"path": "fresh/c.toml", "text": PIPELINE}],
    });
    let done = boss
        .ok(
            "POST",
            apply,
            json!({"bundle": new, "base": {"fresh/c.toml": ""}}),
        )
        .await;
    assert_eq!(done["written"], json!(["fresh/c.toml"]));
}

async fn reference_data(boss: &Client, staff: &Client) {
    let import = "/api/reference-data/import?reference=codes&version=1&name=codes.csv";
    let csv = b"code,name\n1,one\n2,\n".to_vec();
    let (status, bytes, _) = boss.raw("POST", import, csv.clone(), false).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let (status, _, _) = boss.raw("POST", import, csv.clone(), false).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = boss.raw("POST", import, b"code\n9\n".to_vec(), false).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _, _) = staff.raw("POST", import, csv.clone(), false).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for query in [
        "reference=codes&version=2&header=maybe",
        "reference=codes&version=2&encoding=nope",
        "reference=&version=2",
        "reference=codes&version=2&delimiter=ab",
    ] {
        let uri = format!("/api/reference-data/import?{query}");
        let (status, bytes, _) = boss.raw("POST", &uri, csv.clone(), false).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "{query}: {}",
            String::from_utf8_lossy(&bytes)
        );
    }
    let long = format!(
        "/api/reference-data/import?reference=codes&version=2&note={}",
        "n".repeat(5000)
    );
    let (status, _, _) = boss.raw("POST", &long, csv.clone(), false).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let list = boss.ok("GET", "/api/reference-data", Value::Null).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    let at = "reference=codes&version=1";
    let shown = boss
        .ok(
            "GET",
            &format!("/api/reference-data/version?{at}"),
            Value::Null,
        )
        .await;
    assert_eq!(shown["rows"], 2);
    let preview = boss
        .ok(
            "GET",
            &format!("/api/reference-data/preview?{at}"),
            Value::Null,
        )
        .await;
    assert_eq!(preview["truncated"], false);
    let (status, snapshot, _) = boss
        .raw(
            "GET",
            &format!("/api/reference-data/download?{at}"),
            Vec::new(),
            false,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let again = "/api/reference-data/import?reference=codes&version=1&name=codes.hoppin-ref";
    let (status, bytes, _) = boss.raw("POST", again, snapshot, false).await;
    assert!(
        status == StatusCode::OK || status == StatusCode::CONFLICT,
        "{}",
        String::from_utf8_lossy(&bytes)
    );

    for path in ["version", "preview", "download"] {
        let uri = format!("/api/reference-data/{path}?reference=codes&version=7");
        boss.status("GET", &uri, Value::Null, StatusCode::NOT_FOUND)
            .await;
        let uri = format!("/api/reference-data/{path}?reference=codes");
        boss.status("GET", &uri, Value::Null, StatusCode::BAD_REQUEST)
            .await;
        staff
            .status("GET", &uri, Value::Null, StatusCode::FORBIDDEN)
            .await;
    }
    staff
        .status(
            "GET",
            "/api/reference-data",
            Value::Null,
            StatusCode::FORBIDDEN,
        )
        .await;
}

async fn quality(boss: &Client, chief: &Client, staff: &Client) {
    let rejected = held_run(boss).await;
    let approved = held_run(boss).await;
    staff
        .status(
            "GET",
            "/api/quality-reviews",
            Value::Null,
            StatusCode::FORBIDDEN,
        )
        .await;
    let decide = |id: u64| format!("/api/quality-reviews/{id}");
    let body = |decision: &str| json!({"decision": decision, "reason": "checked"});
    staff
        .status(
            "POST",
            &decide(rejected),
            body("approve"),
            StatusCode::FORBIDDEN,
        )
        .await;
    chief
        .status(
            "POST",
            &decide(rejected),
            body("maybe"),
            StatusCode::BAD_REQUEST,
        )
        .await;
    chief
        .status(
            "POST",
            &decide(99999),
            body("approve"),
            StatusCode::NOT_FOUND,
        )
        .await;
    boss.status(
        "POST",
        &decide(rejected),
        body("approve"),
        StatusCode::FORBIDDEN,
    )
    .await;
    for _ in 0..2 {
        chief.ok("POST", &decide(rejected), body("reject")).await;
    }
    chief
        .status(
            "POST",
            &decide(rejected),
            body("approve"),
            StatusCode::CONFLICT,
        )
        .await;
    let first = chief.ok("POST", &decide(approved), body("approve")).await;
    assert!(first["id"].is_number(), "{first}");
    let second = chief.ok("POST", &decide(approved), body("approve")).await;
    assert_eq!(first["id"], second["id"]);
}
