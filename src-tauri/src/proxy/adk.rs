//! Accio ADK gateway protocol — reverse-engineered from Accio 0.33 (gateway-worker.js).
//!
//! Request:  POST /api/adk/llm/generateContent  (JSON, keys may be snake_case)
//! Response: text/event-stream, one `data: {json}` frame per event. The client only
//!           treats an event as a model frame when at least two of content /
//!           turnComplete / finishReason / usageMetadata are present.
//!
//! Adapted from the verified TypeScript implementation in magpie-accio-bridge
//! (which itself derives from accio-byok, MIT). Kept free of cc-switch types so
//! the translation can be unit-tested in isolation.

use serde_json::{json, Map, Value};

#[derive(Debug, Clone, Default)]
pub struct AccioFunctionCall {
    pub id: String,
    pub name: String,
    pub args_json: String,
    pub thought_signature: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AccioPart {
    pub text: Option<String>,
    pub thought: bool,
    pub thought_signature: Option<String>,
    pub function_call: Option<AccioFunctionCall>,
    pub function_response: Option<(String, String, String)>, // id, name, responseJson
    pub inline_data: Option<(String, String)>,              // mimeType, base64 data
    pub file_uri: Option<(String, String)>,                 // mimeType, uri
}

#[derive(Debug, Clone, Default)]
pub struct AccioContent {
    pub role: String,
    pub parts: Vec<AccioPart>,
}

#[derive(Debug, Clone, Default)]
pub struct AccioRequest {
    pub model: String,
    pub contents: Vec<AccioContent>,
    pub system_instruction: String,
    pub tool_defs: Vec<(String, String, Value)>, // name, description, parameters
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub max_output_tokens: Option<u64>,
    pub stop_sequences: Vec<String>,
    pub include_thoughts: Option<bool>,
    pub reasoning_effort: Option<String>,
    pub tool_choice: Option<String>,
    pub response_format: Option<String>,
}

fn as_str(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::to_string)
}
fn pick<'a>(o: &'a Map<String, Value>, camel: &str) -> Option<&'a Value> {
    if let Some(v) = o.get(camel) {
        if !v.is_null() { return Some(v); }
    }
    let snake = camel
        .chars()
        .enumerate()
        .flat_map(|(i, c)| {
            if c.is_uppercase() {
                let low = c.to_ascii_lowercase();
                if i == 0 { vec![low] } else { vec!['_', low] }
            } else {
                vec![c]
            }
        })
        .collect::<String>();
    o.get(&snake)
}
fn num(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) if !s.is_empty() => s.parse::<f64>().ok(),
        _ => None,
    }
}
fn parse_json_object(text: &str) -> Value {
    if text.trim().is_empty() { return json!({ "type": "object", "properties": {} }); }
    serde_json::from_str(text)
        .ok()
        .filter(|v: &Value| v.is_object())
        .unwrap_or_else(|| json!({ "type": "object", "properties": {} }))
}

fn parse_part(raw: &Map<String, Value>) -> AccioPart {
    let mut p = AccioPart::default();
    p.text = as_str(pick(raw, "text"));
    p.thought = pick(raw, "thought").and_then(Value::as_bool).unwrap_or(false);
    p.thought_signature = as_str(pick(raw, "thoughtSignature"));
    if let Some(fc) = pick(raw, "functionCall").and_then(Value::as_object) {
        p.function_call = Some(AccioFunctionCall {
            id: as_str(pick(fc, "id")).unwrap_or_default(),
            name: as_str(pick(fc, "name")).unwrap_or_default(),
            args_json: as_str(pick(fc, "argsJson")).unwrap_or_default(),
            thought_signature: as_str(pick(fc, "thoughtSignature")).or_else(|| p.thought_signature.clone()),
        });
    }
    if let Some(fr) = pick(raw, "functionResponse").and_then(Value::as_object) {
        p.function_response = Some((
            as_str(pick(fr, "id")).unwrap_or_default(),
            as_str(pick(fr, "name")).unwrap_or_default(),
            as_str(pick(fr, "responseJson")).unwrap_or_default(),
        ));
    }
    if let Some(inl) = pick(raw, "inlineData").and_then(Value::as_object) {
        p.inline_data = Some((
            as_str(pick(inl, "mimeType")).unwrap_or_default(),
            as_str(pick(inl, "data")).unwrap_or_default(),
        ));
    }
    if let Some(fd) = pick(raw, "fileData").and_then(Value::as_object) {
        p.file_uri = Some((
            as_str(pick(fd, "mimeType")).unwrap_or_default(),
            as_str(pick(fd, "fileUri")).unwrap_or_default(),
        ));
    }
    p
}

/// Parse an Accio generateContent request body.
pub fn parse_request(body: &Value) -> Result<AccioRequest, String> {
    let raw = body.as_object().ok_or_else(|| "request body is not a JSON object".to_string())?;
    let props = pick(raw, "properties").and_then(Value::as_object);
    let contents = raw
        .get("contents")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|c| {
                    let co = c.as_object().cloned().unwrap_or_default();
                    let parts = co
                        .get("parts")
                        .and_then(Value::as_array)
                        .map(|ps| ps.iter().map(|p| parse_part(p.as_object().unwrap_or(&Map::new()))).collect())
                        .unwrap_or_default();
                    AccioContent {
                        role: as_str(co.get("role")).unwrap_or_else(|| "user".to_string()),
                        parts,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let tool_defs = raw
        .get("tools")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|t| {
                    let to = t.as_object()?;
                    let name = as_str(pick(to, "name"))?;
                    if name.is_empty() { return None; }
                    let desc = as_str(pick(to, "description")).unwrap_or_default();
                    let params = as_str(pick(to, "parametersJson"))
                        .map(|s| parse_json_object(&s))
                        .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
                    Some((name, desc, params))
                })
                .collect()
        })
        .unwrap_or_default();
    let stops = pick(raw, "stopSequences")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let reasoning = as_str(pick(raw, "reasoningEffort"))
        .or_else(|| props.and_then(|p| as_str(p.get("reasoning_effort"))));

    Ok(AccioRequest {
        model: as_str(raw.get("model")).unwrap_or_default(),
        contents,
        system_instruction: as_str(pick(raw, "systemInstruction")).unwrap_or_default(),
        tool_defs,
        temperature: num(raw.get("temperature")),
        top_p: num(pick(raw, "topP")),
        max_output_tokens: num(pick(raw, "maxOutputTokens")).map(|n| n as u64),
        stop_sequences: stops,
        include_thoughts: pick(raw, "includeThoughts").and_then(Value::as_bool),
        reasoning_effort: reasoning,
        tool_choice: as_str(pick(raw, "toolChoice")),
        response_format: as_str(pick(raw, "responseFormat")),
    })
}

fn safe_tool_id(id: &str) -> String {
    let cleaned: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    if cleaned.is_empty() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        format!("call_{:x}", t & 0xffff_ffff)
    } else { cleaned }
}

fn tool_result_text(s: &str) -> String {
    if s.trim().is_empty() { return String::new(); }
    match serde_json::from_str::<Value>(s) {
        Ok(v) => {
            if let Some(o) = v.as_object() {
                let keys: Vec<&String> = o.keys().filter(|k| k.as_str() != "__accio_store_context").collect();
                if keys.len() == 1 && keys[0] == "result" {
                    return match &o["result"] {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                }
            }
            match v { Value::String(s) => s, other => other.to_string() }
        }
        Err(_) => s.to_string(),
    }
}

/// Convert parsed Accio contents to OpenAI chat messages, repairing tool-call pairs.
pub fn to_openai_messages(req: &AccioRequest, send_reasoning: bool) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    if !req.system_instruction.is_empty() {
        out.push(json!({ "role": "system", "content": req.system_instruction }));
    }
    for c in &req.contents {
        if c.role == "model" || c.role == "assistant" {
            let mut text = String::new();
            let mut reasoning = String::new();
            let mut tool_calls: Vec<Value> = Vec::new();
            for p in &c.parts {
                if let Some(fc) = &p.function_call {
                    tool_calls.push(json!({
                        "id": safe_tool_id(&fc.id),
                        "type": "function",
                        "function": { "name": fc.name, "arguments": if fc.args_json.is_empty() { "{}" } else { &fc.args_json } },
                    }));
                } else if let Some(t) = &p.text {
                    if p.thought { reasoning.push_str(t); } else { text.push_str(t); }
                }
            }
            if text.is_empty() && tool_calls.is_empty() && reasoning.is_empty() { continue; }
            let content = if !text.is_empty() {
                json!(text)
            } else if tool_calls.is_empty() {
                json!("")
            } else {
                Value::Null
            };
            let mut m = json!({ "role": "assistant", "content": content });
            if !tool_calls.is_empty() {
                m["tool_calls"] = json!(tool_calls);
            }
            if !reasoning.is_empty() && send_reasoning {
                m["reasoning_content"] = json!(reasoning);
            }
            out.push(m);
            continue;
        }
        let mut tool_msgs: Vec<Value> = Vec::new();
        let mut items: Vec<Value> = Vec::new();
        for p in &c.parts {
            if let Some((id, _name, resp)) = &p.function_response {
                let text = tool_result_text(resp);
                tool_msgs.push(json!({ "role": "tool", "tool_call_id": safe_tool_id(id), "content": if text.is_empty() { "(empty result)" } else { &text } }));
            } else if let Some((mime, data)) = &p.inline_data {
                let ml = mime.to_ascii_lowercase();
                if ["image/png", "image/jpeg", "image/jpg", "image/webp", "image/gif"].contains(&ml.as_str()) {
                    items.push(json!({ "type": "image_url", "image_url": { "url": format!("data:{};base64,{}", ml, data) } }));
                } else {
                    items.push(json!({ "type": "text", "text": format!("[附件 {}，当前模型接口不支持该类型]", mime) }));
                }
            } else if let Some((_mime, uri)) = &p.file_uri {
                let looks_image = uri.starts_with("data:") || uri.starts_with("http://") || uri.starts_with("https://");
                if looks_image {
                    items.push(json!({ "type": "image_url", "image_url": { "url": uri } }));
                } else {
                    items.push(json!({ "type": "text", "text": format!("[文件] {}", uri) }));
                }
            } else if let Some(t) = &p.text {
                if !p.thought { items.push(json!({ "type": "text", "text": t })); }
            }
        }
        out.extend(tool_msgs);
        if !items.is_empty() {
            let all_text = items.iter().all(|i| i.get("type").and_then(Value::as_str) == Some("text"));
            let content = if all_text {
                json!(items.iter().filter_map(|i| i.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"))
            } else {
                json!(items)
            };
            out.push(json!({ "role": "user", "content": content }));
        }
    }
    repair_tool_pairs(out)
}

fn repair_tool_pairs(messages: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    let flush = |out: &mut Vec<Value>, pending: &mut Vec<String>| {
        for id in pending.drain(..) {
            out.push(json!({ "role": "tool", "tool_call_id": id, "content": "(no result)" }));
        }
    };
    for m in messages {
        if m.get("role").and_then(Value::as_str) == Some("tool") {
            let id = m.get("tool_call_id").and_then(Value::as_str).unwrap_or("").to_string();
            if let Some(i) = pending.iter().position(|x| *x == id) {
                pending.remove(i);
                out.push(m);
            } else {
                let content = m.get("content").and_then(Value::as_str).unwrap_or("");
                out.push(json!({ "role": "user", "content": format!("[工具结果 {}]\n{}", id, content) }));
            }
            continue;
        }
        flush(&mut out, &mut pending);
        let is_assistant = m.get("role").and_then(Value::as_str) == Some("assistant");
        out.push(m.clone());
        if is_assistant {
            if let Some(tcs) = m.get("tool_calls").and_then(Value::as_array) {
                pending = tcs.iter().filter_map(|t| t.get("id").and_then(Value::as_str).map(str::to_string)).collect();
            }
        }
    }
    flush(&mut out, &mut pending);
    out
}

/// Build an OpenAI Chat Completions request body from an Accio request.
pub fn build_openai_body(req: &AccioRequest, model: &str, max_tokens: u64) -> Value {
    let mut body = json!({
        "model": model,
        "messages": to_openai_messages(req, true),
        "stream": true,
        "stream_options": { "include_usage": true },
        "max_tokens": max_tokens.max(1),
    });
    if !req.tool_defs.is_empty() {
        let tools: Vec<Value> = req.tool_defs.iter().map(|(name, desc, params)| {
            json!({ "type": "function", "function": { "name": name, "description": desc, "parameters": params } })
        }).collect();
        body["tools"] = json!(tools);
        if let Some(tc) = &req.tool_choice {
            let lower = tc.trim().to_ascii_lowercase();
            let choice = if lower == "auto" || lower == "none" {
                json!(lower)
            } else if lower == "required" || lower == "any" {
                json!("required")
            } else if tc.trim().starts_with('{') {
                serde_json::from_str(tc).unwrap_or_else(|_| json!({ "type": "function", "function": { "name": tc } }))
            } else {
                json!({ "type": "function", "function": { "name": tc } })
            };
            body["tool_choice"] = choice;
        }
    }
    if let Some(t) = req.temperature { body["temperature"] = json!(t); }
    if let Some(tp) = req.top_p { body["top_p"] = json!(tp); }
    if !req.stop_sequences.is_empty() {
        body["stop"] = json!(req.stop_sequences.iter().take(4).collect::<Vec<_>>());
    }
    if let Some(effort) = &req.reasoning_effort {
        let e = effort.to_ascii_lowercase();
        if ["minimal", "low", "medium", "high", "xhigh", "max"].contains(&e.as_str()) {
            body["reasoning_effort"] = json!(e);
        }
    }
    if let Some(fmt) = &req.response_format {
        let f = fmt.trim().to_ascii_lowercase();
        if f == "json" || f == "json_object" || f == "application/json" {
            body["response_format"] = json!({ "type": "json_object" });
        } else if fmt.trim().starts_with('{') {
            if let Ok(v) = serde_json::from_str::<Value>(fmt) {
                if v.get("type").is_some() { body["response_format"] = v; }
            }
        }
    }
    body
}

// ---- Accio ADK frame construction --------------------------------------------------

pub fn text_frame(text: &str, thought: bool, signature: Option<&str>) -> Value {
    let mut part = json!({ "text": text });
    if thought { part["thought"] = json!(true); }
    if let Some(s) = signature { part["thoughtSignature"] = json!(s); }
    json!({
        "content": { "role": "model", "parts": [part] },
        "partial": true,
        "turnComplete": false,
    })
}

fn normalize_finish(reason: Option<&str>) -> String {
    match reason.unwrap_or("").to_ascii_lowercase().as_str() {
        "" | "stop" | "end_turn" | "tool_calls" | "tool_use" | "function_call" | "stop_sequence" | "pause_turn" => "STOP".to_string(),
        "length" | "max_tokens" => "MAX_TOKENS".to_string(),
        "content_filter" | "safety" | "refusal" => "SAFETY".to_string(),
        other => other.to_ascii_uppercase(),
    }
}

#[derive(Debug, Clone, Default)]
pub struct AccioUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    pub reasoning_tokens: u64,
}

pub fn final_frame(calls: &[AccioFunctionCall], finish: Option<&str>, usage: &AccioUsage) -> Value {
    let parts: Vec<Value> = calls.iter().map(|c| {
        let mut fc = json!({ "id": c.id, "name": c.name, "argsJson": if c.args_json.is_empty() { "{}" } else { &c.args_json } });
        if let Some(s) = &c.thought_signature { fc["thoughtSignature"] = json!(s); }
        let mut part = json!({ "functionCall": fc });
        if let Some(s) = &c.thought_signature { part["thoughtSignature"] = json!(s); }
        part
    }).collect();
    let mut usage_meta = json!({
        "promptTokenCount": usage.input_tokens,
        "candidatesTokenCount": usage.output_tokens,
        "totalTokenCount": usage.input_tokens + usage.output_tokens,
    });
    if usage.cached_tokens > 0 { usage_meta["cachedContentTokenCount"] = json!(usage.cached_tokens); }
    if usage.reasoning_tokens > 0 { usage_meta["thoughtsTokenCount"] = json!(usage.reasoning_tokens); }
    json!({
        "content": { "role": "model", "parts": parts },
        "partial": false,
        "turnComplete": true,
        "finishReason": normalize_finish(finish),
        "usageMetadata": usage_meta,
    })
}

pub fn error_frame(message: &str, code: &str) -> Value {
    json!({
        "content": { "role": "model", "parts": [] },
        "partial": false,
        "turnComplete": true,
        "finishReason": "OTHER",
        "errorCode": code,
        "errorMessage": message,
    })
}

pub fn sse_data(frame: &Value) -> String {
    format!("data: {}\n\n", frame)
}

// ---- thought-signature namespacing --------------------------------------------------

const SIG_PREFIX: &str = "mab1:";

pub fn wrap_signature(provider_id: &str, signature: Option<&str>) -> Option<String> {
    signature.map(|s| format!("{}{}:{}", SIG_PREFIX, provider_id, s))
}
pub fn unwrap_signature(provider_id: &str, value: Option<&str>) -> Option<String> {
    let v = value?;
    let rest = v.strip_prefix(SIG_PREFIX)?;
    let (owner, sig) = rest.split_once(':')?;
    if owner == provider_id { Some(sig.to_string()) } else { None }
}
pub fn contains_wrapped_signature(text: &str) -> bool {
    text.contains(SIG_PREFIX)
}

/// Recursively strip our namespaced signatures before forwarding to the official gateway.
pub fn strip_wrapped_signatures(value: &Value) -> Value {
    match value {
        Value::Array(a) => Value::Array(a.iter().map(strip_wrapped_signatures).collect()),
        Value::Object(o) => {
            let mut out = o.clone();
            out.retain(|k, v| {
                !(k == "thought_signature" || k == "thoughtSignature")
                    || !v.as_str().map(|s| s.starts_with(SIG_PREFIX)).unwrap_or(false)
            });
            for (_, v) in out.iter_mut() { *v = strip_wrapped_signatures(v); }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// Build the synthetic Accio model catalog from a list of (id, name, context, output, images, efforts).
pub fn catalog_response(models: &[(String, String, u64, u64, bool, Vec<String>)]) -> Value {
    let model_list: Vec<Value> = models.iter().map(|(id, name, ctx, out, images, efforts)| {
        json!({
            "modelDisplayName": name,
            "modelCode": id,
            "modelName": id,
            "multimodal": *images,
            "visible": true,
            "reasoningEfforts": if efforts.is_empty() { Value::Null } else { json!(efforts) },
            "defaultReasoningEffort": efforts.first().cloned().map(Value::String).unwrap_or(Value::Null),
            "contextWindow": ctx,
            "isDefault": false,
            "modelDesc": "由 CC Switch 网关提供",
            "hoverDesc": null,
            "usageLevel": 0,
            "usageDesc": "按配置的供应商计费",
            "freeUse": true,
            "usageMultiple": null,
            "effectiveMultiple": null,
            "discountList": null,
            "locked": null,
        })
    }).collect();
    json!({
        "success": true,
        "code": "200",
        "message": "0",
        "data": [{ "provider": "cc-switch", "providerDisplayName": "CC Switch", "modelList": model_list }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_snake_case_request() {
        let body = json!({
            "model": "auto/glm-5.4",
            "system_instruction": "sys",
            "contents": [{ "role": "user", "parts": [{ "text": "hi" }, { "inline_data": { "mime_type": "image/png", "data": "AAA" } }] }],
            "tools": [{ "name": "t", "description": "d", "parameters_json": "{"type":"object"}" }],
            "properties": { "reasoning_effort": "high" },
        });
        let req = parse_request(&body).unwrap();
        assert_eq!(req.model, "auto/glm-5.4");
        assert_eq!(req.system_instruction, "sys");
        assert_eq!(req.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(req.contents[0].parts.len(), 2);
        assert_eq!(req.tool_defs.len(), 1);
    }

    #[test]
    fn converts_messages_with_tools() {
        let body = json!({
            "model": "m",
            "contents": [
                { "role": "model", "parts": [{ "function_call": { "id": "c1", "name": "f", "args_json": "{}" } }, { "text": "thinking", "thought": true }] },
                { "role": "user", "parts": [{ "function_response": { "id": "c1", "name": "f", "response_json": "{"result":"ok"}" } }] },
            ],
        });
        let req = parse_request(&body).unwrap();
        let msgs = to_openai_messages(&req, true);
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0].get("role").and_then(Value::as_str), Some("assistant"));
        assert!(msgs[0].get("tool_calls").is_some());
        assert_eq!(msgs[0].get("reasoning_content").and_then(Value::as_str), Some("thinking"));
        assert_eq!(msgs[1].get("role").and_then(Value::as_str), Some("tool"));
        assert_eq!(msgs[1].get("content").and_then(Value::as_str), Some("ok"));
    }

    #[test]
    fn builds_openai_body_shape() {
        let req = parse_request(&json!({
            "model": "m",
            "contents": [{ "role": "user", "parts": [{ "text": "q" }] }],
            "tools": [{ "name": "f", "description": "d", "parametersJson": "{"type":"object"}" }],
            "reasoningEffort": "medium",
            "temperature": 0.2,
        })).unwrap();
        let body = build_openai_body(&req, "target/model", 8192);
        assert_eq!(body.get("model").and_then(Value::as_str), Some("target/model"));
        assert_eq!(body.get("stream").and_then(Value::as_bool), Some(true));
        assert_eq!(body.get("max_tokens").and_then(|v| v.as_u64()), Some(8192));
        assert_eq!(body.get("reasoning_effort").and_then(Value::as_str), Some("medium"));
        assert!(body.get("tools").is_some());
    }

    #[test]
    fn frames_have_required_keys() {
        let t = text_frame("hello", true, Some("sig"));
        assert_eq!(t.get("turnComplete").and_then(Value::as_bool), Some(false));
        assert_eq!(t["content"]["parts"][0].get("thought").and_then(Value::as_bool), Some(true));
        let usage = AccioUsage { input_tokens: 10, output_tokens: 5, ..Default::default() };
        let f = final_frame(&[], Some("tool_calls"), &usage);
        assert_eq!(f.get("turnComplete").and_then(Value::as_bool), Some(true));
        assert_eq!(f.get("finishReason").and_then(Value::as_str), Some("STOP"));
        assert_eq!(f["usageMetadata"].get("totalTokenCount").and_then(|v| v.as_u64()), Some(15));
        let e = error_frame("bad", "502");
        assert_eq!(e.get("errorCode").and_then(Value::as_str), Some("502"));
    }

    #[test]
    fn signature_namespace_round_trip() {
        let sig = wrap_signature("magpie", Some("abc")).unwrap();
        assert!(contains_wrapped_signature(&sig));
        assert_eq!(unwrap_signature("magpie", Some(&sig)), Some("abc".to_string()));
        assert_eq!(unwrap_signature("other", Some(&sig)), None);
        let cleaned = strip_wrapped_signatures(&json!({ "thought_signature": sig, "keep": 1 }));
        assert!(cleaned.get("thought_signature").is_none());
        assert_eq!(cleaned.get("keep").and_then(|v| v.as_u64()), Some(1));
    }

    #[test]
    fn catalog_shape() {
        let cat = catalog_response(&[("a".into(), "A".into(), 32768, 8192, true, vec!["low".into()])]);
        assert_eq!(cat.get("code").and_then(Value::as_str), Some("200"));
        assert_eq!(cat["data"][0]["modelList"][0].get("modelCode").and_then(Value::as_str), Some("a"));
    }
}
