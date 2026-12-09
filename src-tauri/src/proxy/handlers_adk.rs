//! Accio Work ADK gateway handlers.
//!
//! Bridges Accio's private ADK protocol to CC Switch's provider routing:
//!   Accio generateContent (ADK envelope) -> OpenAI Chat -> configured provider
//!   OpenAI SSE -> Accio ADK SSE frames -> Accio client
//!
//! Uses the same RequestContext / forward_with_retry / failover chain as other
//! apps, so provider switching, retries and usage accounting all apply.

use super::{
    adk::{
        build_openai_body, catalog_response, error_frame, final_frame, parse_request, sse_data,
        text_frame, wrap_signature, AccioFunctionCall, AccioUsage,
    },
    forwarder::{ForwardBody, ForwardResult},
    handler_context::RequestContext,
    server::ProxyState,
    ProxyError,
};
use crate::app_config::AppType;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    extract::Request,
};
use bytes::Bytes;
use futures::StreamExt;
use serde_json::{json, Value};
use std::io;

const MAX_BODY: usize = 200 * 1024 * 1024;

async fn read_body(body: axum::body::Body) -> Result<Bytes, ProxyError> {
    use http_body_util::BodyExt;
    let mut chunks = Vec::new();
    let mut size = 0usize;
    let mut body = body;
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|e| ProxyError::Internal(format!("read body: {e}")))?;
        if let Some(data) = frame.data_ref() {
            size += data.len();
            if size > MAX_BODY {
                return Err(ProxyError::Internal("request body too large".into()));
            }
            chunks.push(data.clone());
        }
    }
    let mut out = bytes::BytesMut::new();
    for c in chunks { out.extend_from_slice(&c); }
    Ok(out.freeze())
}

/// POST /api/adk/llm/generateContent — the main Accio model call.
pub async fn handle_accio_generate(
    State(state): State<ProxyState>,
    request: Request,
) -> Result<Response, ProxyError> {
    let (parts, req_body) = request.into_parts();
    let method = parts.method;
    let headers = parts.headers;
    let extensions = parts.extensions;
    let body_bytes = read_body(req_body).await?;
    let body: Value = if body_bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body_bytes)
            .map_err(|e| ProxyError::Internal(format!("invalid JSON: {e}")))?
    };

    let accio_req = match parse_request(&body) {
        Ok(r) => r,
        Err(e) => {
            let mut h = HeaderMap::new();
            h.insert("content-type", "text/event-stream".parse().unwrap());
            let frame = error_frame(&format!("[CC Switch Accio] invalid ADK request: {e}"), "400");
            let body = axum::body::Body::from_stream(futures::stream::once(async move {
                Ok::<Bytes, io::Error>(Bytes::from(sse_data(&frame)))
            }));
            return Ok((h, body).into_response());
        }
    };

    // Resolve target model: Accio sends a model code from our catalog; the
    // request body's model is the model id we injected. Use it directly.
    let requested_model = accio_req.model.clone();
    let ctx = RequestContext::new(
        &state,
        &body,
        &headers,
        AppType::Accio,
        "Accio",
        "accio",
        None,
    )
    .await?;

    let max_tokens = accio_req.max_output_tokens.unwrap_or(16384);
    let openai_body = build_openai_body(&accio_req, &requested_model, max_tokens);
    let wire_bytes = serde_json::to_vec(&openai_body)
        .map_err(|e| ProxyError::Internal(format!("serialize body: {e}")))?;
    let endpoint = "/v1/chat/completions".to_string();

    let forwarder = ctx.create_forwarder(&state);
    let result: ForwardResult = match forwarder
        .forward_with_retry(
            &AppType::Accio,
            method,
            &endpoint,
            ForwardBody::from_parsed(openai_body, Bytes::from(wire_bytes)),
            headers,
            extensions,
            ctx.get_providers(),
        )
        .await
    {
        Ok(r) => r,
        Err(err) => {
            let mut h = HeaderMap::new();
            h.insert("content-type", "text/event-stream".parse().unwrap());
            let frame = error_frame(
                &format!("[CC Switch Accio] {}", err.error),
                "502",
            );
            let body = axum::body::Body::from_stream(futures::stream::once(async move {
                Ok::<Bytes, io::Error>(Bytes::from(sse_data(&frame)))
            }));
            return Ok((h, body).into_response());
        }
    };

    let stream = result.response.bytes_stream();
    let accio_stream = translate_openai_sse_stream(stream);
    let mut resp_headers = HeaderMap::new();
    resp_headers.insert("content-type", "text/event-stream; charset=utf-8".parse().unwrap());
    resp_headers.insert("cache-control", "no-store".parse().unwrap());
    resp_headers.insert("x-accio-bridge", "cc-switch".parse().unwrap());
    let body = axum::body::Body::from_stream(accio_stream);
    Ok((resp_headers, body).into_response())
}

/// Translate an OpenAI Chat SSE byte stream into Accio ADK SSE frames.
fn translate_openai_sse_stream(
    stream: std::pin::Pin<Box<dyn futures::Stream<Item = Result<Bytes, io::Error>> + Send>>,
) -> impl futures::Stream<Item = Result<Bytes, io::Error>> + Send {
    async_stream::stream! {
        let mut buf = String::new();
        let mut calls: Vec<AccioFunctionCall> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut usage = AccioUsage::default();
        let mut finish: Option<String> = None;
        let mut has_text = false;
        let mut pending_calls: std::collections::BTreeMap<i64, (String, String, String)> = Default::default();

        let mut stream = stream;
        while let Some(chunk) = stream.next().await {
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    let frame = error_frame(&format!("[CC Switch Accio] stream error: {e}"), "502");
                    yield Ok(Bytes::from(sse_data(&frame)));
                    return;
                }
            };
            buf.push_str(&String::from_utf8_lossy(&chunk));
            // Process complete SSE blocks (blank-line delimited).
            loop {
                let cut = if let Some(i) = buf.find("\n\n") { i + 2 }
                          else if let Some(i) = buf.find("\r\n\r\n") { i + 4 }
                          else { break };
                let block: String = buf.drain(..cut).collect();
                for line in block.lines() {
                    let line = line.trim_end_matches('\r');
                    let data = match line.strip_prefix("data:") {
                        Some(d) => d.trim_start(),
                        None => continue,
                    };
                    if data == "[DONE]" { continue; }
                    let evt: Value = match serde_json::from_str(data) { Ok(v) => v, Err(_) => continue };
                    if let Some(u) = evt.get("usage") {
                        usage.input_tokens = u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0);
                        usage.output_tokens = u.get("completion_tokens").and_then(Value::as_u64).unwrap_or(0);
                        usage.cached_tokens = u.get("prompt_tokens_details")
                            .and_then(|d| d.get("cached_tokens")).and_then(Value::as_u64).unwrap_or(0);
                        usage.reasoning_tokens = u.get("completion_tokens_details")
                            .and_then(|d| d.get("reasoning_tokens")).and_then(Value::as_u64).unwrap_or(0);
                    }
                    let choice = match evt.get("choices").and_then(Value::as_array).and_then(|a| a.first()) {
                        Some(c) => c, None => continue,
                    };
                    let delta = choice.get("delta").cloned().unwrap_or_else(|| json!({}));
                    let reasoning = delta.get("reasoning_content").and_then(Value::as_str)
                        .or_else(|| delta.get("reasoning").and_then(Value::as_str));
                    if let Some(t) = reasoning {
                        if !t.is_empty() {
                            has_text = true;
                            let sig = wrap_signature("cc-switch", None);
                            yield Ok(Bytes::from(sse_data(&text_frame(t, true, sig.as_deref()))));
                        }
                    }
                    if let Some(t) = delta.get("content").and_then(Value::as_str) {
                        if !t.is_empty() {
                            has_text = true;
                            let frame = text_frame(t, false, None);
                            yield Ok(Bytes::from(sse_data(&frame)));
                        }
                    }
                    if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
                        for tc in tcs {
                            let idx = tc.get("index").and_then(Value::as_i64).unwrap_or(0);
                            let entry = pending_calls.entry(idx).or_default();
                            if let Some(id) = tc.get("id").and_then(Value::as_str) { entry.0.push_str(id); }
                            if let Some(f) = tc.get("function") {
                                if let Some(n) = f.get("name").and_then(Value::as_str) { entry.1.push_str(n); }
                                if let Some(a) = f.get("arguments").and_then(Value::as_str) { entry.2.push_str(a); }
                            }
                        }
                    }
                    if let Some(fr) = choice.get("finish_reason").and_then(Value::as_str) {
                        finish = Some(fr.to_string());
                    }
                }
            }
        }

        for (_idx, (id, name, args)) in pending_calls {
            if name.is_empty() { continue; }
            let mut id = id;
            let mut suffix = 1;
            while seen.contains(&id) { id = format!("{}_{}", id, suffix); suffix += 1; }
            seen.insert(id.clone());
            calls.push(AccioFunctionCall {
                id, name,
                args_json: if args.is_empty() { "{}".to_string() } else { args },
                thought_signature: None,
            });
        }

        if !has_text && calls.is_empty() {
            let frame = error_frame("[CC Switch Accio] empty response", "502");
            yield Ok(Bytes::from(sse_data(&frame)));
        } else {
            let frame = final_frame(&calls, finish.as_deref(), &usage);
            yield Ok(Bytes::from(sse_data(&frame)));
        }
        yield Ok(Bytes::from("data: [DONE]\n\n"));
    }
}

/// POST /api/llm/config/v2 — synthetic Accio model catalog from CC Switch providers.
pub async fn handle_accio_catalog(
    State(state): State<ProxyState>,
) -> Result<Response, ProxyError> {
    // Collect models from all Accio-routed providers in the DB.
    let models: Vec<(String, String, u64, u64, bool, Vec<String>)> = state
        .db
        .get_all_providers(&AppType::Accio)
        .map_err(|e| ProxyError::DatabaseError(e.to_string()))?
        .into_values()
        .flat_map(|p| {
            let name = p.name.clone();
            let arr = p.settings_config.get("models").and_then(Value::as_array).cloned()
                .unwrap_or_default();
            arr.into_iter().filter_map(move |m| {
                let id = m.get("id").or_else(|| m.get("modelCode")).and_then(Value::as_str)?.to_string();
                let display = m.get("name").or_else(|| m.get("modelDisplayName"))
                    .and_then(Value::as_str).unwrap_or(&id).to_string();
                let ctx = m.get("context").and_then(Value::as_u64).unwrap_or(32768);
                let out = m.get("output").and_then(Value::as_u64)
                    .or_else(|| m.get("maxOutputTokens").and_then(Value::as_u64)).unwrap_or(8192);
                let images = m.get("images").and_then(Value::as_bool).unwrap_or(false);
                let efforts: Vec<String> = m.get("efforts").and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                    .unwrap_or_default();
                Some((id, if display.is_empty() { name.clone() } else { display }, ctx, out, images, efforts))
            }).collect::<Vec<_>>()
        })
        .collect();

    let body = catalog_response(&models);
    Ok((StatusCode::OK, axum::Json(body)).into_response())
}
