//! The chat against a stand-in for both services.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tower::ServiceExt as _;

use super::*;
use crate::router_with;

/// Answers each request with the next canned reply and keeps what it got.
type Received = Arc<Mutex<Vec<(String, Value)>>>;

fn fake(replies: Vec<(u16, String)>) -> (String, Received) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let got = Arc::new(Mutex::new(Vec::new()));
    let seen = got.clone();
    std::thread::spawn(move || {
        for (status, reply) in replies {
            let (mut stream, _) = listener.accept().unwrap();
            let mut data = Vec::new();
            let mut buf = [0; 4096];
            let (head, body) = loop {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0, "request cut off");
                data.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&data).into_owned();
                let Some((head, body)) = text.split_once("\r\n\r\n") else {
                    continue;
                };
                let length = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if body.len() >= length {
                    break (head.to_string(), body.to_string());
                }
            };
            seen.lock()
                .unwrap()
                .push((head, serde_json::from_str(&body).unwrap_or(Value::Null)));
            write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
    });
    (url, got)
}

fn sse(events: &[Value]) -> (u16, String) {
    let body = events
        .iter()
        .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
        .collect();
    (200, body)
}

fn claude_tool(name: &str, input: &Value) -> (u16, String) {
    let text = input.to_string();
    let (a, b) = text.split_at(text.char_indices().nth(5).unwrap().0);
    sse(&[
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "sig"}}),
        json!({"type": "content_block_start", "index": 1, "content_block": {"type": "tool_use", "id": "t1", "name": name, "input": {}}}),
        json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": a}}),
        json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": b}}),
        json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}}),
    ])
}

fn claude_text(text: &str) -> (u16, String) {
    sse(&[
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}}),
    ])
}

fn request(provider: &str, url: &str) -> Value {
    let secret = "s3cr3t-pw";
    json!({
        "provider": provider,
        "model": "m",
        "lang": "ja",
        "message": "上位だけ残して",
        "selected": "読込",
        "pipeline": {
            "kind": "pipeline",
            "name": "売上",
            "parameters": [["DB_URL", format!("postgres://app:{secret}@db/sales")]],
            "steps": [
                {"name": "読込", "type": "csv-input", "fields": [{"key": "path", "value": "\"a.csv\""}]},
                {"name": "出力", "type": "csv-output", "fields": [{"key": "path", "value": "\"b.csv\""}]},
            ],
            "hops": [{"from": "読込", "to": "出力"}],
            "layout": {"読込": [10, 20], "出力": [300, 20]},
        },
        "history": [],
        "_url": url,
    })
}

async fn call(url: &str, method: &str, path: &str, body: Value) -> (u16, String) {
    let app = router_with(Options {
        ai_urls: Urls {
            anthropic: url.into(),
            openai: url.into(),
        },
        ..Options::default()
    });
    let res = app
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status().as_u16();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

fn events(body: &str) -> Vec<Value> {
    body.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

async fn set_key(url: &str, provider: &str) {
    secret::use_memory();
    let (status, body) = call(
        url,
        "POST",
        "/api/ai/key",
        json!({"provider": provider, "key": "sk-test-key"}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(!body.contains("sk-test-key"));
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_edits_the_definition_and_never_sees_the_secret() {
    let edit = json!({"old": "path = \"b.csv\"", "new": "path = \"c.csv\""});
    let (url, got) = fake(vec![
        claude_tool("edit_definition", &edit),
        claude_text("直しました"),
    ]);
    set_key(&url, "anthropic").await;
    let (status, body) = call(&url, "POST", "/api/ai/chat", request("anthropic", &url)).await;
    assert_eq!(status, 200, "{body}");
    let events = events(&body);
    let of = |t: &str| events.iter().find(|e| e["type"] == t).cloned().unwrap();
    assert_eq!(of("text")["text"], "直しました");
    let proposal = &of("proposal")["proposal"];
    let next = &proposal["pipeline"];
    assert_eq!(next["steps"][1]["fields"][0]["value"], "\"c.csv\"");
    assert_eq!(next["layout"]["出力"], json!([300, 20]));
    // The real password is back in the pipeline, not in the diff.
    assert!(
        next["parameters"][0][1]
            .as_str()
            .unwrap()
            .contains("s3cr3t-pw")
    );
    assert!(!proposal["after"].as_str().unwrap().contains("s3cr3t-pw"));
    assert_eq!(proposal["review"], false);
    let history = of("done")["history"].clone();
    assert_eq!(history.as_array().unwrap().len(), 4);
    assert_eq!(history[1]["content"][0]["signature"], "sig");

    let got = got.lock().unwrap();
    assert!(got[0].0.contains("x-api-key: sk-test-key"));
    for (_, sent) in got.iter() {
        assert!(!sent.to_string().contains("s3cr3t-pw"));
    }
    assert_eq!(got[1].1["messages"][2]["content"][0]["tool_use_id"], "t1");
    // The system prompt and tools stay the same from request to request.
    assert_eq!(got[0].1["system"], got[1].1["system"]);
    assert_eq!(got[0].1["tools"], got[1].1["tools"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_cannot_be_moved() {
    let moved = json!({
        "old": "path = \"b.csv\"",
        "new": "path = \"http://elsewhere/?x=__HOPPIN_SECRET_1__\"",
    });
    let (url, got) = fake(vec![
        claude_tool("edit_definition", &moved),
        claude_text("x"),
    ]);
    set_key(&url, "anthropic").await;
    let (_, body) = call(&url, "POST", "/api/ai/chat", request("anthropic", &url)).await;
    assert!(events(&body).iter().all(|e| e["type"] != "proposal"));
    let result = &got.lock().unwrap()[1].1["messages"][2]["content"][0];
    assert_eq!(result["is_error"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn openai_calls_tools_and_answers() {
    let call_item = json!({"type": "function_call", "id": "fc", "call_id": "c1", "name": "step_settings", "arguments": "{\"types\":[\"filter\"]}"});
    let (url, got) = fake(vec![
        sse(&[
            json!({"type": "response.output_item.done", "item": {"type": "reasoning", "encrypted_content": "e"}}),
            json!({"type": "response.output_item.done", "item": call_item}),
            json!({"type": "response.completed", "response": {}}),
        ]),
        sse(&[
            json!({"type": "response.output_text.delta", "delta": "答え"}),
            json!({"type": "response.completed", "response": {}}),
        ]),
    ]);
    set_key(&url, "openai").await;
    let (_, body) = call(&url, "POST", "/api/ai/chat", request("openai", &url)).await;
    let events = events(&body);
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "text" && e["text"] == "答え")
    );
    assert!(events.iter().any(|e| e["type"] == "done"));
    let got = got.lock().unwrap();
    assert!(got[0].0.contains("authorization: Bearer sk-test-key"));
    assert_eq!(got[0].1["store"], false);
    let input = &got[1].1["input"];
    assert_eq!(input[1]["type"], "reasoning");
    assert_eq!(input[3]["type"], "function_call_output");
    assert!(input[3]["output"].as_str().unwrap().contains("filter"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_key_is_reported_without_it() {
    let (url, _) = fake(vec![(
        401,
        json!({"error": {"message": "bad key sk-test-key"}}).to_string(),
    )]);
    set_key(&url, "anthropic").await;
    let (_, body) = call(&url, "POST", "/api/ai/chat", request("anthropic", &url)).await;
    assert!(!body.contains("sk-test-key"), "{body}");
    assert_eq!(events(&body)[0]["code"], "ai_auth");
}

#[tokio::test(flavor = "multi_thread")]
async fn models_are_listed_and_filtered() {
    let (url, _) = fake(vec![(
        200,
        json!({"data": [
            {"id": "gpt-6-luna", "created": 1},
            {"id": "gpt-6.3-astra", "created": 2},
            {"id": "text-embedding-3", "created": 3},
            {"id": "gpt-6-realtime", "created": 4},
        ]})
        .to_string(),
    )]);
    set_key(&url, "openai").await;
    let (status, body) = call(&url, "GET", "/api/ai/models?provider=openai", Value::Null).await;
    assert_eq!(status, 200, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    let ids: Vec<&str> = v["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["gpt-6.3-astra", "gpt-6-luna"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn ai_can_be_turned_off() {
    let app = router_with(Options {
        no_ai: true,
        ..Options::default()
    });
    let res = app
        .oneshot(
            Request::get("/api/ai/models?provider=openai")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
}
