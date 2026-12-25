//! OpenAI, over the Responses API, keeping nothing on their side
//! (`store: false`).

use serde_json::{Value, json};

use super::tools::{self, Call, Outcome};
use super::{Events, Failure, Model, http};

pub(super) fn models(base: &str, key: &str) -> Result<Vec<Model>, Failure> {
    let auth = format!("Bearer {key}");
    let v = http::get(&format!("{base}/models"), key, &[("authorization", &auth)])?;
    let mut found: Vec<(i64, String)> = v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            chats(id).then(|| (m["created"].as_i64().unwrap_or(0), id.to_string()))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    Ok(found
        .into_iter()
        .map(|(_, id)| Model {
            name: id.clone(),
            id,
        })
        .collect())
}

/// The list has no capabilities, so the other kinds are left out by name.
fn chats(id: &str) -> bool {
    let family = id.starts_with("gpt-")
        || id
            .strip_prefix('o')
            .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
    family
        && ![
            "audio",
            "realtime",
            "image",
            "tts",
            "transcribe",
            "search",
            "embedding",
            "moderation",
            "instruct",
            "live",
        ]
        .iter()
        .any(|w| id.contains(w))
}

pub(super) fn turn(
    base: &str,
    key: &str,
    model: &str,
    system: &str,
    history: &mut Vec<Value>,
    events: &Events,
) -> Result<Vec<Call>, Failure> {
    let tools: Vec<Value> = tools::definitions()
        .into_iter()
        .map(|t| {
            json!({
                "type": "function",
                "name": t.name,
                "description": t.description,
                "parameters": t.schema,
                "strict": false,
            })
        })
        .collect();
    let body = json!({
        "model": model,
        "instructions": system,
        "tools": tools,
        "input": history,
        "store": false,
        "include": ["reasoning.encrypted_content"],
        "stream": true,
    });
    let auth = format!("Bearer {key}");
    let mut items = Vec::new();
    let mut completed = false;
    let mut refused = false;
    http::stream(
        &format!("{base}/responses"),
        key,
        &[("authorization", &auth)],
        &body,
        events,
        |e| {
            match e["type"].as_str().unwrap_or_default() {
                "response.output_text.delta" => {
                    events.text(e["delta"].as_str().unwrap_or_default());
                }
                "response.refusal.delta" => refused = true,
                "response.output_item.done" => items.push(e["item"].clone()),
                "response.completed" => completed = true,
                "response.incomplete" => {
                    return Err(Failure::new("ai_long", "the answer was too long"));
                }
                "response.failed" => {
                    return Err(Failure::new(
                        "ai_api",
                        e["response"]["error"]["message"]
                            .as_str()
                            .unwrap_or("the request failed")
                            .to_string(),
                    ));
                }
                "error" => {
                    return Err(Failure::new(
                        "ai_down",
                        e["message"].as_str().unwrap_or("error").to_string(),
                    ));
                }
                _ => {}
            }
            Ok(())
        },
    )?;
    if refused {
        return Err(Failure::new("ai_refused", "the model declined to answer"));
    }
    if !completed {
        return Err(Failure::new("ai_network", "the answer was cut off"));
    }
    let calls = items
        .iter()
        .filter(|i| i["type"] == "function_call")
        .map(|i| Call {
            id: i["call_id"].as_str().unwrap_or_default().into(),
            name: i["name"].as_str().unwrap_or_default().into(),
            input: serde_json::from_str::<Value>(i["arguments"].as_str().unwrap_or("{}"))
                .ok()
                .filter(Value::is_object),
        })
        .collect();
    history.append(&mut items);
    Ok(calls)
}

pub(super) fn add_results(history: &mut Vec<Value>, calls: &[Call], results: Vec<Outcome>) {
    history.extend(calls.iter().zip(results).map(|(c, r)| {
        json!({
            "type": "function_call_output",
            "call_id": c.id,
            "output": r.text,
        })
    }));
}
