use crate::state::{now_secs, AppState, DomStreamEvent};
use crate::stream::{parse_openai_messages, StreamInterceptor};
use axum::{extract::{Query, State}, http::{HeaderMap, StatusCode}, response::{sse::{Event, KeepAlive, Sse}, IntoResponse, Response}, Json};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use super::{check_auth, check_origin, json_error, reject_non_base64_images};
use std::convert::Infallible;
use std::sync::{atomic::Ordering, Arc};
use tokio::sync::mpsc;
use tokio_stream::wrappers::UnboundedReceiverStream;
use super::supervisor::{commit_session, dispatch_browser_turn};

#[derive(Deserialize)]
pub(super) struct ModelsQuery {
    refresh: Option<bool>,
}

type ImageJob = (String, tokio::sync::oneshot::Receiver<Result<crate::images::GeneratedImage, String>>);

/// Sends `RUN_IMAGE` to the extension. Fails at once (503) when no extension is connected, so a
/// streamed request still gets a plain HTTP error instead of an empty stream.
fn start_image_job(state: &Arc<AppState>, req: &crate::images::ValidRequest) -> Result<ImageJob, (StatusCode, String)> {
    let mut id_bytes = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut id_bytes);
    let job_id = format!("img_{}", hex::encode(id_bytes));
    let (tx, rx) = tokio::sync::oneshot::channel();
    state.pending_images.lock().insert(job_id.clone(), tx);
    let cmd = json!({ "type": "RUN_IMAGE", "jobId": job_id, "prompt": req.prompt, "aspect": req.aspect, "deleteChat": req.delete_chat });
    if let Err(err) = state.send_to_extension(&cmd) {
        state.pending_images.lock().remove(&job_id);
        return Err((StatusCode::SERVICE_UNAVAILABLE, err));
    }
    state.log(
        "info",
        format!("Dispatched {job_id} [image, aspect={}, {}]", req.aspect.unwrap_or("auto"), if req.delete_chat { "delete chat" } else { "keep chat" }),
    );
    Ok((job_id, rx))
}

/// Waits for the extension's `IMAGE_DONE` and keeps the picture for the OpenMausBot folder copy.
async fn finish_image_job(state: &Arc<AppState>, (job_id, rx): ImageJob, prompt: &str) -> Result<crate::images::GeneratedImage, (StatusCode, String)> {
    let outcome = tokio::time::timeout(std::time::Duration::from_secs(crate::images::IMAGE_TIMEOUT_SECS), rx).await;
    state.pending_images.lock().remove(&job_id);
    match outcome {
        Ok(Ok(Ok(img))) => {
            state.log(
                "info",
                format!("{job_id} done ({}, {} base64 chars, chat {})", img.mime, img.b64.len(), if img.chat_deleted { "deleted" } else { "kept" }),
            );
            let mut recent = state.recent_images.lock();
            if recent.len() >= crate::omb::disk::RECENT_IMAGES_MAX {
                recent.pop_front();
            }
            recent.push_back(crate::omb::disk::RecentImage { prompt: prompt.to_string(), mime: img.mime.clone(), b64: img.b64.clone(), at: now_secs() });
            Ok(img)
        }
        Ok(Ok(Err(err))) => {
            state.log("warn", format!("{job_id} failed: {err}"));
            Err((StatusCode::BAD_GATEWAY, format!("Gemini image generation failed: {err}")))
        }
        Ok(Err(_)) => Err((StatusCode::BAD_GATEWAY, "Extension disconnected before the image was ready".into())),
        Err(_) => {
            state.log("warn", format!("{job_id} timed out"));
            Err((StatusCode::GATEWAY_TIMEOUT, "Image generation timed out".into()))
        }
    }
}

/// Server-sent events with a keep-alive comment every 10 s, so a harness does not drop a stream
/// while Gemini draws (10 to 60 s).
fn sse_response(rx: mpsc::UnboundedReceiver<Result<Event, Infallible>>) -> Response {
    (
        [("Access-Control-Allow-Origin", "*")],
        Sse::new(UnboundedReceiverStream::new(rx)).keep_alive(KeepAlive::new().interval(std::time::Duration::from_secs(10))),
    )
        .into_response()
}

/// OpenAI-compatible `POST /v1/images/generations` (OpenMausBot's "custom" image provider and others).
/// `stream: true` answers with OpenAI's `image_generation.completed` event.
pub(super) async fn openai_image_generations(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    let reject = |status: StatusCode, msg: &str| {
        state.log("warn", format!("Image request rejected ({}): {msg}", status.as_u16()));
        json_error(status, msg)
    };
    if !check_origin(&headers, state.prefs.read().port) {
        return reject(StatusCode::FORBIDDEN, "Origin rejected");
    }
    if !check_auth(&headers, &state.token) {
        return reject(StatusCode::UNAUTHORIZED, "Unauthorized");
    }
    let parsed: crate::images::ImageRequest = match serde_json::from_value(body) {
        Ok(r) => r,
        Err(e) => return reject(StatusCode::BAD_REQUEST, &format!("Invalid request: {e}")),
    };
    let req = match crate::images::validate(&parsed) {
        Ok(r) => r,
        Err(e) => return reject(StatusCode::BAD_REQUEST, &e),
    };
    let job = match start_image_job(&state, &req) {
        Ok(j) => j,
        Err((status, msg)) => return reject(status, &msg),
    };

    if req.stream {
        let (sse_tx, sse_rx) = mpsc::unbounded_channel::<Result<Event, Infallible>>();
        tokio::spawn(async move {
            let ev = match finish_image_job(&state, job, &req.prompt).await {
                Ok(img) => Event::default().event("image_generation.completed").data(crate::images::completed_event(&img, now_secs()).to_string()),
                Err((_, msg)) => Event::default().event("error").data(json!({ "type": "error", "error": { "message": msg } }).to_string()),
            };
            let _ = sse_tx.send(Ok(ev));
        });
        return sse_response(sse_rx);
    }

    match finish_image_job(&state, job, &req.prompt).await {
        Ok(img) => (
            StatusCode::OK,
            [("Access-Control-Allow-Origin", "*")],
            Json(crate::images::response_body(&img, req.as_url, now_secs())),
        )
            .into_response(),
        Err((status, msg)) => json_error(status, &msg),
    }
}

/// `/v1/chat/completions` with `"modalities": ["image", ...]`: the last user message becomes an image
/// prompt, Gemini draws it in a chat of its own (deleted afterwards), and the picture comes back in
/// OpenRouter's `message.images` (streamed: one `delta.images` chunk).
async fn chat_image_completion(state: Arc<AppState>, body: &Value, messages: &[crate::stream::NormalizedMessage]) -> Response {
    let req = match crate::images::chat_image_request(body, messages) {
        Ok(r) => r,
        Err(e) => return json_error(StatusCode::BAD_REQUEST, &e),
    };
    let job = match start_image_job(&state, &req) {
        Ok(j) => j,
        Err((status, msg)) => return json_error(status, &msg),
    };
    let cmpl_id = format!("chatcmpl_{}", &job.0[4..]);
    let created = now_secs();
    let model = body.get("model").and_then(Value::as_str).unwrap_or("gemini-image").to_string();
    let (id, name) = (cmpl_id.clone(), model.clone());
    let chunk = move |delta: Value, finish: Value| {
        json!({
            "id": id, "object": "chat.completion.chunk", "created": created, "model": name,
            "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }]
        })
        .to_string()
    };

    if !req.stream {
        return match finish_image_job(&state, job, &req.prompt).await {
            Ok(img) => (
                    StatusCode::OK,
                    [("Access-Control-Allow-Origin", "*")],
                    Json(json!({
                        "id": cmpl_id,
                        "object": "chat.completion",
                        "created": created,
                        "model": model,
                        "choices": [{ "index": 0, "message": crate::images::chat_image_message(&img), "finish_reason": "stop" }]
                    })),
                )
                    .into_response(),
            Err((status, msg)) => json_error(status, &msg),
        };
    }

    let (sse_tx, sse_rx) = mpsc::unbounded_channel::<Result<Event, Infallible>>();
    let send = move |data: String| {
        let _ = sse_tx.send(Ok(Event::default().data(data)));
    };
    send(chunk(json!({ "role": "assistant" }), Value::Null));
    tokio::spawn(async move {
        match finish_image_job(&state, job, &req.prompt).await {
            Ok(img) => {
                let mut delta = crate::images::chat_image_message(&img);
                delta.as_object_mut().map(|d| d.remove("role"));
                send(chunk(delta, Value::Null));
                send(chunk(json!({}), json!("stop")));
            }
            Err((_, msg)) => send(json!({ "error": { "message": msg } }).to_string()),
        }
        send("[DONE]".into());
    });
    sse_response(sse_rx)
}

/// Standard OpenAI `GET /v1/models` returning live discovered Gemini Enterprise models
pub(super) async fn openai_list_models(
    headers: HeaderMap,
    Query(q): Query<ModelsQuery>,
    State(state): State<Arc<AppState>>,
) -> Response {
    if !check_origin(&headers, state.prefs.read().port) {
        return json_error(StatusCode::FORBIDDEN, "Origin rejected");
    }
    if !check_auth(&headers, &state.token) {
        return json_error(StatusCode::UNAUTHORIZED, "Unauthorized");
    }
    // Harnesses may ask for ?refresh=true on every picker open; that only rescans a stale (24 h) cache
    if q.refresh == Some(true) && state.request_models_sync(false, "GET /v1/models?refresh=true") {
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    }

    let models: Vec<Value> = state
        .models
        .read()
        .iter()
        .filter(|m| m.available)
        .map(|m| {
            json!({
                "id": m.id,
                "object": "model",
                "created": 1760000000,
                "owned_by": "gemini-enterprise-bridge",
                // OpenMausBot (and OpenRouter-style clients) label the picker entry with `name`
                "name": m.display_name,
                "metadata": {
                    "display_name": m.display_name,
                    "supports_thinking": m.supports_thinking,
                    "reasoning_efforts": m.efforts
                }
            })
        })
        .collect();

    (
        StatusCode::OK,
        [("Access-Control-Allow-Origin", "*")],
        Json(json!({ "object": "list", "data": models })),
    )
        .into_response()
}

/// Primary OpenAI `/v1/chat/completions` handler (OpenMausBot, Hermes, Cursor, Cline)
pub(super) async fn openai_chat_completions(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    Json(body): Json<Value>,
) -> Response {
    if !check_origin(&headers, state.prefs.read().port) {
        return json_error(StatusCode::FORBIDDEN, "Origin rejected");
    }
    if !check_auth(&headers, &state.token) {
        return json_error(StatusCode::UNAUTHORIZED, "Unauthorized");
    }

    let raw_msgs = body.get("messages").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let messages = parse_openai_messages(&raw_msgs);
    if let Some(r) = reject_non_base64_images(&messages) {
        return r;
    }
    if crate::images::chat_wants_image(&body) {
        return chat_image_completion(state, &body, &messages).await;
    }
    let tools = body.get("tools").and_then(|v| v.as_array()).cloned();
    let req_model = body.get("model").and_then(|v| v.as_str());
    let req_effort = body.get("reasoning_effort").and_then(|v| v.as_str());
    let is_stream = body.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);

    let mut job = match dispatch_browser_turn(&state, messages, tools, req_model, req_effort).await {
        Ok(j) => j,
        Err(err) => return json_error(StatusCode::BAD_GATEWAY, &err),
    };

    let cmpl_id = format!("chatcmpl_{}", &job.job_id[4..]);
    let created = now_secs();
    let model_name = job.target_model.clone();

    if !is_stream {
        let mut interceptor = StreamInterceptor::new(job.has_tools);
        let mut final_err = None;
        let mut reported_model = None;

        while let Some(ev) = job.rx.recv().await {
            match ev {
                DomStreamEvent::Chunk { thought_delta, text_delta } => {
                    interceptor.push_chunk(thought_delta.as_deref(), &text_delta);
                }
                DomStreamEvent::Done { full_text, active_model } => {
                    interceptor.finalize(&full_text);
                    reported_model = active_model;
                    break;
                }
                DomStreamEvent::Error(e) => {
                    final_err = Some(e);
                    break;
                }
            }
        }
        let _ = reported_model;

        if let Some(err) = final_err {
            return json_error(StatusCode::BAD_GATEWAY, &err);
        }

        commit_session(
            &state,
            job.messages,
            &interceptor.full_clean_text,
            &interceptor.tool_calls,
            &model_name,
            job.tools_hash,
            job.tab_id.load(Ordering::Relaxed),
        );

        let tc_json: Vec<Value> = interceptor
            .tool_calls
            .iter()
            .map(|tc| {
                json!({
                    "id": tc.id,
                    "type": "function",
                    "function": { "name": tc.name, "arguments": tc.arguments_json }
                })
            })
            .collect();

        let mut msg_obj = json!({
            "role": "assistant",
            "content": if interceptor.full_clean_text.is_empty() && !tc_json.is_empty() {
                Value::Null
            } else {
                Value::String(interceptor.full_clean_text)
            }
        });
        if !interceptor.full_reasoning.is_empty() {
            msg_obj["reasoning_content"] = Value::String(interceptor.full_reasoning);
        }
        if !tc_json.is_empty() {
            msg_obj["tool_calls"] = Value::Array(tc_json.clone());
        }

        return (
            StatusCode::OK,
            [("Access-Control-Allow-Origin", "*")],
            Json(json!({
                "id": cmpl_id,
                "object": "chat.completion",
                "created": created,
                "model": model_name,
                "choices": [{
                    "index": 0,
                    "message": msg_obj,
                    "finish_reason": if tc_json.is_empty() { "stop" } else { "tool_calls" }
                }]
            })),
        )
            .into_response();
    }

    // Real-time OpenAI SSE Streaming
    let (sse_tx, sse_rx) = mpsc::unbounded_channel::<Result<Event, Infallible>>();
    let state_clone = state.clone();

    tokio::spawn(async move {
        let mut interceptor = StreamInterceptor::new(job.has_tools);
        let mut reported_model = None;

        let role_chunk = json!({
            "id": cmpl_id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": model_name,
            "choices": [{ "index": 0, "delta": { "role": "assistant" }, "finish_reason": Value::Null }]
        });
        let _ = sse_tx.send(Ok(Event::default().data(role_chunk.to_string())));

        while let Some(ev) = job.rx.recv().await {
            match ev {
                DomStreamEvent::Chunk { thought_delta, text_delta } => {
                    let (cot, txt) = interceptor.push_chunk(thought_delta.as_deref(), &text_delta);
                    if let Some(r) = cot {
                        let c = json!({
                            "id": cmpl_id,
                            "object": "chat.completion.chunk",
                            "created": created,
                            "model": model_name,
                            "choices": [{ "index": 0, "delta": { "reasoning_content": r }, "finish_reason": Value::Null }]
                        });
                        let _ = sse_tx.send(Ok(Event::default().data(c.to_string())));
                    }
                    if let Some(t) = txt {
                        let c = json!({
                            "id": cmpl_id,
                            "object": "chat.completion.chunk",
                            "created": created,
                            "model": model_name,
                            "choices": [{ "index": 0, "delta": { "content": t }, "finish_reason": Value::Null }]
                        });
                        let _ = sse_tx.send(Ok(Event::default().data(c.to_string())));
                    }
                }
                DomStreamEvent::Done { full_text, active_model } => {
                    reported_model = active_model;
                    if let Some(tail) = interceptor.finalize(&full_text) {
                        let c = json!({
                            "id": cmpl_id,
                            "object": "chat.completion.chunk",
                            "created": created,
                            "model": model_name,
                            "choices": [{ "index": 0, "delta": { "content": tail }, "finish_reason": Value::Null }]
                        });
                        let _ = sse_tx.send(Ok(Event::default().data(c.to_string())));
                    }

                    for (idx, tc) in interceptor.tool_calls.iter().enumerate() {
                        let c = json!({
                            "id": cmpl_id,
                            "object": "chat.completion.chunk",
                            "created": created,
                            "model": model_name,
                            "choices": [{
                                "index": 0,
                                "delta": {
                                    "tool_calls": [{
                                        "index": idx,
                                        "id": tc.id,
                                        "type": "function",
                                        "function": { "name": tc.name, "arguments": tc.arguments_json }
                                    }]
                                },
                                "finish_reason": Value::Null
                            }]
                        });
                        let _ = sse_tx.send(Ok(Event::default().data(c.to_string())));
                    }

                    commit_session(
                        &state_clone,
                        job.messages,
                        &interceptor.full_clean_text,
                        &interceptor.tool_calls,
                        &model_name,
                        job.tools_hash,
                        job.tab_id.load(Ordering::Relaxed),
                    );

                    let done_chunk = json!({
                        "id": cmpl_id,
                        "object": "chat.completion.chunk",
                        "created": created,
                        "model": model_name,
                        "choices": [{
                            "index": 0,
                            "delta": {},
                            "finish_reason": if interceptor.tool_calls.is_empty() { "stop" } else { "tool_calls" }
                        }]
                    });
                    let _ = sse_tx.send(Ok(Event::default().data(done_chunk.to_string())));
                    let _ = sse_tx.send(Ok(Event::default().data("[DONE]")));
                    break;
                }
                DomStreamEvent::Error(err) => {
                    let e = json!({ "error": { "message": err } });
                    let _ = sse_tx.send(Ok(Event::default().data(e.to_string())));
                    let _ = sse_tx.send(Ok(Event::default().data("[DONE]")));
                    break;
                }
            }
        }
        let _ = reported_model;
    });

    (
        [("Access-Control-Allow-Origin", "*")],
        Sse::new(UnboundedReceiverStream::new(sse_rx)).keep_alive(KeepAlive::default()),
    )
        .into_response()
}
