//! Users who sign in and what their roles let them do. One test: the
//! folder is the process's working directory.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hoppin_server::history::Store;
use hoppin_server::users::{Users, default_path};
use hoppin_server::{Options, router_with};
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tower::ServiceExt as _;

const FIRST: &str = "first password";

#[derive(Clone)]
struct Browser {
    app: Router,
    cookie: String,
}

impl Browser {
    async fn send(&mut self, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "localhost:4580")
            .header(header::COOKIE, &self.cookie);
        let body = if body.is_null() {
            Body::empty()
        } else {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        };
        let response = self
            .app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        if let Some(c) = response.headers().get(header::SET_COOKIE) {
            let c = c.to_str().unwrap();
            assert!(c.contains("HttpOnly; SameSite=Strict"), "{c}");
            self.cookie = c.split(';').next().unwrap().to_string();
        }
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    async fn get(&mut self, uri: &str) -> (StatusCode, Value) {
        self.send("GET", uri, Value::Null).await
    }

    async fn post(&mut self, uri: &str, body: Value) -> (StatusCode, Value) {
        self.send("POST", uri, body).await
    }

    async fn sign_in(app: &Router, name: &str) -> Browser {
        let mut b = Browser {
            app: app.clone(),
            cookie: String::new(),
        };
        let (status, _) = b
            .post("/api/sign-in", json!({"name": name, "password": FIRST}))
            .await;
        assert_eq!(status, StatusCode::OK);
        // The first password opens nothing until it is changed.
        let (status, _) = b.get("/api/allowed/workflows").await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = b
            .post(
                "/api/password",
                json!({"old": FIRST, "new": "second password"}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        b
    }

    async fn run(&mut self, path: &str, parameters: Value) -> (StatusCode, Value) {
        let (status, answer) = self
            .post(
                "/api/allowed/run",
                json!({"path": path, "parameters": parameters}),
            )
            .await;
        if status != StatusCode::OK {
            return (status, answer);
        }
        let uri = format!("/api/allowed/runs/{}", answer["id"]);
        for _ in 0..500 {
            let (status, run) = self.get(&uri).await;
            assert_eq!(status, StatusCode::OK);
            if run["done"] == true {
                return (status, run);
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the run does not end");
    }
}

const DEF: &str = r#"
name = "Sales"
[parameters]
MONTH = "202611"
PATH_OUT = "out"
DB_PASSWORD = "s3cret-value"
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "keep"
type = "filter"
condition = "amount > 1"
[[steps]]
name = "out"
type = "csv-output"
file = "${PATH_OUT}-${MONTH}.csv"
"#;

#[tokio::test]
async fn roles_decide_what_a_user_may_do() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_current_dir(dir.path()).unwrap();
    std::fs::write("in.csv", "amount\n1\n2\n3\n").unwrap();
    // Approvals are kept with the run history.
    let history = Store::open(std::path::Path::new(".hoppin/history.sqlite"), 30)
        .await
        .unwrap();
    hoppin_server::history::install(history).unwrap();
    for name in ["view", "run", "edit", "all", "none", "broken"] {
        std::fs::write(format!("{name}.toml"), DEF).unwrap();
    }
    std::fs::write("broken.toml", DEF.replace("in.csv", "missing-secret.csv")).unwrap();

    // In a folder open to them: a settings file, and a definition with its
    // secret in other places too.
    std::fs::create_dir("shared").unwrap();
    std::fs::write("shared/settings.toml", "[server]\nkey = \"k3y\"\n").unwrap();
    std::fs::write(
        "shared/told.toml",
        DEF.replace(
            "name = \"Sales\"",
            "name = \"Sales\"\ndescription = \"log in with s3cret-value\"\ntags = [\"monthly\", \"s3cret-value\"]",
        )
        .replace("\"out\"\nDB", "\"s3cret-value\"\nDB")
        .replace("amount > 1", "amount > 's3cret-value"),
    )
    .unwrap();

    let users = Users::open(&default_path(dir.path())).await.unwrap();
    users.add("boss", true, &[], FIRST).await.unwrap();
    let app = router_with(Options {
        users: Some(Arc::new(users)),
        // Not accepted once there are users.
        token: Some("0123456789abcdef0123".into()),
        ..Options::default()
    });

    let mut nobody = Browser {
        app: app.clone(),
        cookie: "hoppin_token_4580=0123456789abcdef0123".into(),
    };
    for uri in ["/api/pipeline/runs", "/api/allowed/workflows", "/metrics"] {
        assert_eq!(nobody.get(uri).await.0, StatusCode::UNAUTHORIZED, "{uri}");
    }
    let (status, me) = nobody.get("/api/me").await;
    assert_eq!((status, &me["users"]), (StatusCode::OK, &json!(true)));
    assert_eq!((&me["name"], &me["admin"]), (&Value::Null, &json!(false)));
    let wrong = json!({"name": "boss", "password": "wrong password"});
    let (status, e) = nobody.post("/api/sign-in", wrong).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(e["code"], "wrong_password");

    // The administrator makes a role and a user.
    let mut boss = Browser::sign_in(&app, "boss").await;
    let grant = |w: &str, view: bool, run: bool, edit: bool| json!({"workflow": w, "view": view, "run": run, "edit": edit});
    let role = json!({
        "name": "sales",
        "grants": [
            grant("view.toml", true, false, false),
            grant("run.toml", false, true, false),
            grant("broken.toml", false, true, false),
            grant("edit.toml", false, false, true),
            grant("all.toml", true, true, true),
            grant("shared/**", true, true, true),
        ],
        "parameters": ["MONTH", "DB_PASSWORD"],
    });
    assert_eq!(boss.post("/api/roles", role).await.0, StatusCode::OK);
    let new = json!({"name": "tanaka", "roles": ["sales"], "new": true});
    let (status, given) = boss.post("/api/users", new).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(given["password"].as_str().unwrap().len(), 16);
    let users = Users::open(&default_path(dir.path())).await.unwrap();
    users.set_password("tanaka", FIRST, true).await.unwrap();
    let mut t = Browser::sign_in(&app, "tanaka").await;

    // Everything that is not listed for them is closed.
    let def = json!({"pipeline": {"steps": []}, "step": "x"});
    for (method, uri) in [
        ("POST", "/api/pipeline/run"),
        ("POST", "/api/pipeline/preview"),
        ("GET", "/api/pipeline/files"),
        ("GET", "/api/pipeline/file?path=none.toml"),
        ("GET", "/api/pipeline/runs"),
        ("GET", "/api/schedules"),
        ("POST", "/api/schedules"),
        ("GET", "/api/connections"),
        ("POST", "/api/ai/chat"),
        ("GET", "/api/users"),
        ("POST", "/api/users"),
        ("POST", "/api/roles"),
        ("GET", "/metrics"),
        ("GET", "/api/a-route-of-tomorrow"),
        ("POST", "/api/users/boss/password"),
    ] {
        let (status, _) = t.send(method, uri, def.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }

    let (_, list) = t.get("/api/allowed/workflows").await;
    let paths: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        paths,
        [
            "all.toml",
            "broken.toml",
            "edit.toml",
            "run.toml",
            "shared/told.toml",
            "view.toml"
        ]
    );
    // Parameters only where they may run, and never a password.
    assert_eq!(list[0]["parameters"], json!([["MONTH", "202611"]]));
    assert_eq!(list[5]["parameters"], json!([]));
    assert_eq!(list[4]["description"], "log in with __HIDDEN__");
    assert_eq!(list[4]["tags"], json!(["monthly", "__HIDDEN__"]));
    assert!(list[4].get("steps").is_none());
    assert!(!list.to_string().contains("s3cret-value"), "{list}");
    // Organizing the folder is for administrators.
    for (url, body) in [
        ("tags", json!({"path": "all.toml", "tags": ["x"]})),
        (
            "move",
            json!({"path": "all.toml", "folder": "shared", "confirm": true}),
        ),
    ] {
        let (status, _) = t.post(&format!("/api/pipeline/files/{url}"), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let (status, _) = t.get("/api/library").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // A file that is no definition is closed, whatever the folder.
    let (status, _) = t.get("/api/allowed/file?path=shared/settings.toml").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let over = json!({"path": "shared/settings.toml", "version": "", "pipeline": {"steps": []}});
    let (status, _) = t.post("/api/allowed/file", over).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, told) = t.get("/api/allowed/file?path=shared/told.toml").await;
    assert!(
        !told["problem"].is_null() && !told.to_string().contains("s3cret-value"),
        "{told}"
    );

    // Seeing.
    for (path, seen) in [
        ("view", true),
        ("run", false),
        ("edit", true),
        ("all", true),
        ("none", false),
        ("../in", false),
    ] {
        let (status, d) = t.get(&format!("/api/allowed/file?path={path}.toml")).await;
        assert_eq!(status == StatusCode::OK, seen, "{path}");
        assert!(!d.to_string().contains("s3cret-value"));
    }

    // Running, as saved.
    for (path, runs) in [("view", false), ("edit", false), ("none", false)] {
        let (status, _) = t.run(&format!("{path}.toml"), json!([])).await;
        assert_eq!(status == StatusCode::OK, runs, "{path}");
    }
    let (status, run) = t.run("run.toml", json!([["MONTH", "202612"]])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((&run["ok"], &run["written"]), (&json!(true), &json!(2)));
    assert_eq!(run["started_by"], "tanaka");
    assert!(std::fs::exists("out-202612.csv").unwrap());
    for bad in [
        json!([["PATH_OUT", "x"]]),
        json!([["DB_PASSWORD", "x"]]),
        json!([["MONTH", "../x"]]),
        json!([["MONTH", "${HOME}"]]),
    ] {
        let (status, _) = t.run("run.toml", bad.clone()).await;
        assert_ne!(status, StatusCode::OK, "{bad}");
    }
    // An error that could quote the definition is kept from who only runs.
    let (_, run) = t.run("broken.toml", json!([])).await;
    assert_eq!((&run["ok"], &run["problem"]), (&json!(false), &Value::Null));

    // Changing.
    let (_, opened) = t.get("/api/allowed/file?path=edit.toml").await;
    let version = opened["version"].clone();
    let save = |version: &Value, pipeline: &Value| json!({"path": "edit.toml", "version": version, "pipeline": pipeline});
    let set = |step: usize, key: &str, value: &str| {
        let mut p = opened["pipeline"].clone();
        let fields = p["steps"][step]["fields"].as_array_mut().unwrap();
        fields.iter_mut().find(|f| f["key"] == key).unwrap()["value"] = value.into();
        p
    };
    for (what, p) in [
        ("a file", set(2, "file", "\"/tmp/x.csv\"")),
        (
            "the environment",
            set(1, "condition", "\"a = '\\u0024{HOME}'\""),
        ),
        (
            "a step inside a setting",
            set(
                1,
                "condition",
                "\"amount > 1\"\n[[steps]]\nname = \"x\"\ntype = \"db-input\"\nurl = \"sqlite://x\"\ntable = \"t\"",
            ),
        ),
    ] {
        let (status, e) = t.post("/api/allowed/file", save(&version, &p)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{what}: {e}");
    }
    let p = set(1, "condition", "\"amount > 2\"");
    let (status, saved) = t.post("/api/allowed/file", save(&version, &p)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let text = std::fs::read_to_string("edit.toml").unwrap();
    assert!(text.contains("amount > 2") && text.contains("s3cret-value"));
    let (status, e) = t.post("/api/allowed/file", save(&version, &p)).await;
    assert_eq!(
        (status, &e["code"]),
        (StatusCode::CONFLICT, &json!("changed"))
    );
    // Two saves made from the same version at once: one wins, the other is
    // told the file changed, and nothing is silently overwritten.
    for round in 0..5 {
        let (_, now) = t.get("/api/allowed/file?path=edit.toml").await;
        let version = now["version"].clone();
        let with = |n: u32| {
            let condition = format!("\"amount > {n}\"");
            save(&version, &set(1, "condition", &condition))
        };
        let (mut a, mut b) = (t.clone(), t.clone());
        let (a, b) = tokio::join!(
            a.post("/api/allowed/file", with(100 + round)),
            b.post("/api/allowed/file", with(200 + round)),
        );
        let mut statuses = [a.0, b.0];
        statuses.sort();
        assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
        let kept = std::fs::read_to_string("edit.toml").unwrap();
        let winner = if a.0 == StatusCode::OK { 100 } else { 200 } + round;
        assert!(kept.contains(&format!("amount > {winner}")), "{kept}");
    }
    let mut other = save(&version, &p);
    other["path"] = "view.toml".into();
    let (status, _) = t.post("/api/allowed/file", other).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // A preview reads the inputs: it takes both rights.
    let look = |path: &str| json!({"path": path, "pipeline": p, "step": "keep"});
    let (status, _) = t.post("/api/allowed/preview", look("edit.toml")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, rows) = t.post("/api/allowed/preview", look("all.toml")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rows["routes"][0]["rows"], json!([["3"]]), "{rows}");

    // Rights taken away hold at once, and so does removing the user.
    let role = json!({"name": "sales", "grants": [grant("view.toml", true, false, false)]});
    boss.post("/api/roles", role).await;
    let (status, _) = t.run("run.toml", json!([])).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, runs) = t.get("/api/allowed/runs").await;
    assert_eq!(runs, json!([]));
    boss.send("DELETE", "/api/users/tanaka", Value::Null).await;
    let (status, _) = t.get("/api/allowed/workflows").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // The administrator sees everything and who ran it.
    let (_, runs) = boss.get("/api/pipeline/runs").await;
    assert_eq!(runs["runs"][0]["started_by"], "tanaka");

    // A folder that needs approval: a change waits for another administrator.
    std::fs::create_dir("prod").unwrap();
    let folders = json!({"folders": ["prod"]});
    assert_eq!(
        boss.post("/api/approvals/folders", folders).await.0,
        StatusCode::OK
    );
    let users = Users::open(&default_path(dir.path())).await.unwrap();
    users.add("second", true, &[], FIRST).await.unwrap();
    let mut second = Browser::sign_in(&app, "second").await;
    let new = json!({"path": "prod/new", "pipeline": {"name": "n", "steps": [
        {"name": "in", "type": "data-grid", "fields": [
            {"key": "columns", "value": "[\"a\"]"}, {"key": "rows", "value": "[[\"1\"]]"}]},
        {"name": "out", "type": "csv-output", "fields": [{"key": "file", "value": "\"o.csv\""}]},
    ], "hops": [{"from": "in", "to": "out"}]}});
    let (status, waits) = boss.post("/api/pipeline/files/new", new).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{waits}");
    assert!(!std::path::Path::new("prod/new.hoppin.toml").exists());
    let approve = format!("/api/approvals/{}/approve", waits["proposed"]);
    let (status, _) = boss.post(&approve, json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "not one's own");
    let (status, done) = second.post(&approve, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(std::path::Path::new("prod/new.hoppin.toml").exists());
    assert_eq!(
        second.post(&approve, json!({})).await.0,
        StatusCode::CONFLICT
    );
    let tags = json!({"path": "prod/new.hoppin.toml", "tags": ["x"]});
    let (status, waits) = boss.post("/api/pipeline/files/tags", tags).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{waits}");
    let moved = json!({"path": "prod/new.hoppin.toml", "folder": "", "confirm": true});
    let (status, _) = boss.post("/api/pipeline/files/move", moved).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // Changed in the meantime: approving would lose it.
    std::fs::write("prod/new.hoppin.toml", DEF).unwrap();
    let approve = format!("/api/approvals/{}/approve", waits["proposed"]);
    let (status, _) = second.post(&approve, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let reject = format!("/api/approvals/{}/reject", waits["proposed"]);
    assert_eq!(second.post(&reject, json!({})).await.0, StatusCode::OK);
    let (_, all) = second.get("/api/approvals").await;
    assert_eq!(all["proposals"].as_array().unwrap().len(), 2);
    boss.send("POST", "/api/sign-out", Value::Null).await;
    assert_eq!(boss.get("/api/users").await.0, StatusCode::UNAUTHORIZED);
}
