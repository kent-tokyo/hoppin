//! Claude, over the Messages API.

use serde_json::{Value, json};

use super::tools::{self, Call, Outcome};
use super::{Events, Failure, Model, http};

const VERSION: &str = "2023-06-01";

fn headers(key: &str) -> [(&str, &str); 2] {
    [("x-api-key", key), ("anthropic-version", VERSION)]
}

pub(super) fn models(base: &str, key: &str) -> Result<Vec<Model>, Failure> {
    let v = http::get(&format!("{base}/v1/models?limit=1000"), key, &headers(key))?;
    Ok(v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            Some(Model {
                id: id.into(),
                name: m["display_name"].as_str().unwrap_or(id).into(),
            })
        })
        .collect())
}

/// One request: adds the reply to `history` and returns the tools it calls.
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
                "name": t.name,
                "description": t.description,
                "input_schema": t.schema,
                "eager_input_streaming": true,
            })
        })
        .collect();
    let body = json!({
        "model": model,
        "max_tokens": 32000,
        "system": system,
        "tools": tools,
        "messages": history,
        "stream": true,
        "cache_control": {"type": "ephemeral"},
    });
    let mut blocks: Vec<Value> = Vec::new();
    // The raw JSON of the tool input being received, by block.
    let mut inputs: Vec<String> = Vec::new();
    let mut stop = String::new();
    http::stream(
        &format!("{base}/v1/messages"),
        key,
        &headers(key),
        &body,
        events,
        |e| {
            let index = e["index"].as_u64().unwrap_or(0) as usize;
            match e["type"].as_str().unwrap_or_default() {
                "content_block_start" => {
                    blocks.push(e["content_block"].clone());
                    inputs.push(String::new());
                }
                "content_block_delta" => {
                    let d = &e["delta"];
                    let Some(block) = blocks.get_mut(index) else {
                        return Ok(());
                    };
                    let append = |block: &mut Value, field: &str| {
                        let more = d[field].as_str().unwrap_or_default();
                        let was = block[field].as_str().unwrap_or_default();
                        block[field] = Value::String(format!("{was}{more}"));
                    };
                    match d["type"].as_str().unwrap_or_default() {
                        "text_delta" => {
                            append(block, "text");
                            events.text(d["text"].as_str().unwrap_or_default());
                        }
                        "thinking_delta" => append(block, "thinking"),
                        "signature_delta" => append(block, "signature"),
                        "input_json_delta" => {
                            inputs[index].push_str(d["partial_json"].as_str().unwrap_or_default());
                        }
                        _ => {}
                    }
                }
                "message_delta" => {
                    if let Some(s) = e["delta"]["stop_reason"].as_str() {
                        stop = s.into();
                    }
                }
                "error" => {
                    return Err(Failure::new(
                        "ai_down",
                        e["error"]["message"]
                            .as_str()
                            .unwrap_or("error")
                            .to_string(),
                    ));
                }
                _ => {}
            }
            Ok(())
        },
    )?;
    match stop.as_str() {
        "end_turn" | "stop_sequence" | "tool_use" => {}
        "refusal" => return Err(Failure::new("ai_refused", "the model declined to answer")),
        "max_tokens" | "model_context_window_exceeded" => {
            return Err(Failure::new("ai_long", "the answer was too long"));
        }
        _ => return Err(Failure::new("ai_network", "the answer was cut off")),
    }
    let mut calls = Vec::new();
    for (block, raw) in blocks.iter_mut().zip(&inputs) {
        if block["type"] == "tool_use" {
            let parsed = if raw.trim().is_empty() {
                Some(json!({}))
            } else {
                serde_json::from_str::<Value>(raw)
                    .ok()
                    .filter(Value::is_object)
            };
            // The history must hold an object even when the call was broken.
            block["input"] = parsed.clone().unwrap_or_else(|| json!({}));
            calls.push(Call {
                id: block["id"].as_str().unwrap_or_default().into(),
                name: block["name"].as_str().unwrap_or_default().into(),
                input: parsed,
            });
        }
    }
    history.push(json!({"role": "assistant", "content": blocks}));
    if stop != "tool_use" {
        calls.clear();
    }
    Ok(calls)
}

pub(super) fn add_results(history: &mut Vec<Value>, calls: &[Call], results: Vec<Outcome>) {
    let content: Vec<Value> = calls
        .iter()
        .zip(results)
        .map(|(c, r)| {
            json!({
                "type": "tool_result",
                "tool_use_id": c.id,
                "content": r.text,
                "is_error": r.error,
            })
        })
        .collect();
    history.push(json!({"role": "user", "content": content}));
}
