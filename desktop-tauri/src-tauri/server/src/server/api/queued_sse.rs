//! Delayed HTTP responses after the SSE headers have been sent. Adapted from
//! Lucas, upstream 114daa33 and 459ed06e. The handler already owns accounting,
//! CatPaw verification, safeguards and native error redaction on both paths.
use std::io;

use axum::body::{Body, Bytes, HttpBody};
use axum::http::{header, HeaderMap};
use axum::response::Response;
use futures::{stream, StreamExt};
use serde_json::{json, Value};

use crate::server::core::protocol::{self, anthropic, native::WireProtocol, responses};
use crate::server::errors::GatewayError;
use crate::server::logging;

pub(super) type Source = stream::BoxStream<'static, Result<Bytes, io::Error>>;
const DONE: Bytes = Bytes::from_static(b"data: [DONE]\n\n");
const MAX_SUCCESS_JSON_BYTES: usize = 8 * 1024 * 1024;
const MAX_ERROR_JSON_BYTES: usize = 1024 * 1024;
const MAX_PUBLIC_HEADER_VALUE_BYTES: usize = 4096;
const MAX_PUBLIC_HEADERS_BYTES: usize = 16 * 1024;

#[derive(Clone)]
struct PublicError(Value);

/// Protocol-specific HTTP errors can omit public gateway fields. Carry only
/// the redacted payload across the handoff, never the private retry state.
pub(super) fn with_gateway_error(
    mut response: Response,
    error: &GatewayError,
    protocol: WireProtocol,
) -> Response {
    let mut public = error.payload();
    let status = response.status().as_u16();
    if protocol == WireProtocol::Anthropic {
        public["error"]["type"] = json!(anthropic::error_kind_for_status(status));
    } else if protocol == WireProtocol::Responses && public["error"].get("code").is_none() {
        public["error"]["code"] = json!(anthropic::responses_error_code(status));
    }
    response.extensions_mut().insert(PublicError(public));
    response
}

pub(super) async fn into_stream(response: Response, protocol: WireProtocol, model: &str) -> Source {
    into_stream_with_limit(
        response,
        protocol,
        model,
        MAX_SUCCESS_JSON_BYTES,
        MAX_ERROR_JSON_BYTES,
    )
    .await
}

async fn into_stream_with_limit(
    mut response: Response,
    protocol: WireProtocol,
    model: &str,
    success_limit: usize,
    error_limit: usize,
) -> Source {
    let headers = public_response_headers(response.headers());
    let status = response.status();
    if let Some(PublicError(public)) = response.extensions_mut().remove::<PublicError>() {
        let headers = merge_public_response_headers(&headers, &public);
        return stream::iter(
            error_frames(protocol, model, public, &headers, status.as_u16())
                .into_iter()
                .map(Ok),
        )
        .boxed();
    }
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    // Forward existing SSE directly, including its own KeepaliveStream. Never
    // buffer a live stream or add a second timer between its byte fragments.
    if content_type.starts_with("text/event-stream")
        || (status.is_success() && !content_type.starts_with("application/json"))
    {
        return response
            .into_body()
            .into_data_stream()
            .map(|chunk| chunk.map_err(io::Error::other))
            .boxed();
    }
    // Native and gateway responses use materialized JSON bodies. Bound both
    // known and unknown lengths before allocating the parsed value.
    let limit = if status.is_success() {
        success_limit
    } else {
        response
            .body()
            .size_hint()
            .exact()
            .and_then(|size| usize::try_from(size).ok())
            .map_or(error_limit, |size| size.min(error_limit))
    };
    let parsed = read_json(response.into_body(), limit).await;
    let frames = match parsed {
        Ok(body)
            if !status.is_success() || body.get("error").is_some_and(|error| !error.is_null()) =>
        {
            error_frames(protocol, model, body, &headers, status.as_u16())
        }
        Ok(mut body) if protocol == WireProtocol::Chat && body["choices"].is_array() => {
            attach_public_headers(&mut body, &headers);
            chat_completion_events(body)
        }
        Ok(body) if protocol == WireProtocol::Anthropic && body["content"].is_array() => {
            anthropic_completion_events(&body, &headers)
        }
        Ok(mut body) if protocol == WireProtocol::Responses && body.is_object() => {
            attach_public_headers(&mut body, &headers);
            responses::completion_events(&body)
        }
        Err(BodyReadError::TooLarge) => error_frames(
            protocol,
            model,
            json!({
                "error": {
                    "message": "延迟上游响应超过网关流式缓冲上限",
                    "type": "server_error",
                    "code": "delayed_response_too_large"
                }
            }),
            &headers,
            502,
        ),
        Err(BodyReadError::ReadFailure) => error_frames(
            protocol,
            model,
            json!({"error":{"message":"上游响应无法读取","type":"server_error"}}),
            &headers,
            502,
        ),
        _ => error_frames(
            protocol,
            model,
            json!({"error":{"message":"上游响应无法读取","type":"server_error"}}),
            &headers,
            502,
        ),
    };
    stream::iter(frames.into_iter().map(Ok)).boxed()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BodyReadError {
    TooLarge,
    InvalidJson,
    ReadFailure,
}

async fn read_json(body: Body, limit: usize) -> Result<Value, BodyReadError> {
    let mut stream = body.into_data_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| BodyReadError::ReadFailure)?;
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(BodyReadError::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| BodyReadError::InvalidJson)
}

fn public_response_headers(headers: &HeaderMap) -> Value {
    let mut public = serde_json::Map::new();
    let mut remaining = MAX_PUBLIC_HEADERS_BYTES;
    for (name, value) in headers {
        let name = name.as_str();
        if !is_public_response_header(name) {
            continue;
        }
        let Ok(value) = value.to_str() else {
            continue;
        };
        let value_bytes = value.len();
        let entry_bytes = name.len().saturating_add(value_bytes).saturating_add(4);
        if name.len() > 128
            || value_bytes > MAX_PUBLIC_HEADER_VALUE_BYTES
            || entry_bytes > remaining
        {
            continue;
        }
        remaining -= entry_bytes;
        match public.entry(name.to_owned()) {
            serde_json::map::Entry::Vacant(entry) => {
                entry.insert(json!(value));
            }
            serde_json::map::Entry::Occupied(mut entry) => {
                if let Some(values) = entry.get_mut().as_array_mut() {
                    values.push(json!(value));
                } else {
                    let first = entry.get().clone();
                    entry.insert(json!([first, value]));
                }
            }
        }
    }
    Value::Object(public)
}

fn merge_public_response_headers(base: &Value, payload: &Value) -> Value {
    let mut merged = base.as_object().cloned().unwrap_or_default();
    for (name, value) in payload
        .get("error")
        .and_then(Value::as_object)
        .and_then(|error| error.get("headers"))
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|items| items.iter())
    {
        if is_public_response_header(name) && !merged.contains_key(name) {
            merged.insert(name.to_string(), value.clone());
        }
    }
    Value::Object(merged)
}

fn is_public_response_header(name: &str) -> bool {
    matches!(
        name,
        "request-id" | "x-request-id" | "retry-after" | "openai-processing-ms"
    ) || name == "cf-ray"
        || name == "retry-after-ms"
        || name.starts_with("anthropic-ratelimit-")
        || name.starts_with("ratelimit-")
        || name.starts_with("x-ratelimit-")
}

fn attach_public_headers(body: &mut Value, headers: &Value) {
    if headers.as_object().is_some_and(|items| !items.is_empty()) {
        if let Some(object) = body.as_object_mut() {
            object.insert("gateway_headers".into(), headers.clone());
        }
    }
}

fn error_frames(
    protocol: WireProtocol,
    model: &str,
    mut body: Value,
    headers: &Value,
    status: u16,
) -> Vec<Bytes> {
    if body.get("error").is_none() {
        body = json!({"error":body});
    }
    if !body["error"].is_object() {
        let error = body["error"].clone();
        body["error"] = json!({"message":error});
    }
    if headers.as_object().is_some_and(|items| !items.is_empty()) {
        body["error"]["gateway_headers"] = headers.clone();
    }
    match protocol {
        WireProtocol::Chat => vec![protocol::chat_frame(&body), DONE],
        WireProtocol::Anthropic => {
            body["type"] = json!("error");
            vec![protocol::event_frame("error", &body)]
        }
        WireProtocol::Responses => {
            // The Chat converter reduces errors to code/message. Build the same
            // Responses lifecycle with the public error object intact instead.
            let mut sequence = 0;
            let mut response = responses::response_envelope(
                &protocol::random_id("resp"),
                model,
                "in_progress",
                Vec::new(),
                Value::Null,
                &Value::Null,
                logging::now_ms() / 1000,
                None,
            );
            let created = responses::response_event(
                &mut sequence,
                "response.created",
                json!({"response":response}),
            );
            response["status"] = json!("failed");
            response["error"] = body["error"].clone();
            let request_id = body.get("request_id").cloned();
            if let Some(request_id) = &request_id {
                response["request_id"] = request_id.clone();
            }
            if headers.as_object().is_some_and(|items| !items.is_empty()) {
                response["gateway_headers"] = headers.clone();
            }
            for key in ["code", "message", "param"] {
                if body.get(key).is_none() {
                    body[key] = body["error"][key].clone();
                }
            }
            if !body["message"].is_string() {
                body["message"] = json!(body["error"].as_str().unwrap_or("上游请求失败"));
            }
            let mut error_event = json!({
                "type": "error",
                "code": body["error"]
                    .get("code")
                    .cloned()
                    .unwrap_or_else(|| json!(responses_error_code(status))),
                "message": body["message"],
                "param": body["param"],
                "gateway_headers": headers,
                "error": body["error"]
            });
            if let Some(request_id) = request_id {
                error_event["request_id"] = request_id;
            }
            vec![
                created,
                responses::response_event(&mut sequence, "error", error_event),
                responses::response_event(
                    &mut sequence,
                    "response.failed",
                    json!({"response":response}),
                ),
            ]
        }
        WireProtocol::Gemini => vec![protocol::chat_frame(&body)],
    }
}

fn responses_error_code(status: u16) -> &'static str {
    match status {
        400 | 413 | 422 => "invalid_request_error",
        401 | 403 => "authentication_error",
        404 => "not_found",
        408 | 504 => "timeout",
        429 => "rate_limit_exceeded",
        500..=599 => "server_error",
        _ => "upstream_error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::StatusCode;
    use futures::TryStreamExt;

    async fn stream_text(response: Response, protocol: WireProtocol) -> String {
        into_stream(response, protocol, "fixture")
            .await
            .try_fold(Vec::new(), |mut bytes, chunk| async move {
                bytes.extend_from_slice(&chunk);
                Ok(bytes)
            })
            .await
            .map(|bytes| String::from_utf8(bytes).unwrap())
            .unwrap()
    }

    fn response_with_headers(body: Value, status: StatusCode) -> Response {
        let mut response = Response::new(Body::from(body.to_string()));
        *response.status_mut() = status;
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, "23".parse().unwrap());
        response
            .headers_mut()
            .insert("request-id", "upstream-fixture".parse().unwrap());
        response
            .headers_mut()
            .insert("x-ratelimit-remaining-requests", "7".parse().unwrap());
        response
            .headers_mut()
            .insert("retry-after-ms", "23000".parse().unwrap());
        response
            .headers_mut()
            .insert(header::AUTHORIZATION, "secret-fixture".parse().unwrap());
        response.headers_mut().insert(
            header::SET_COOKIE,
            "session=secret-fixture".parse().unwrap(),
        );
        response
            .headers_mut()
            .insert(header::CONNECTION, "keep-alive".parse().unwrap());
        response
    }

    #[test]
    fn public_header_projection_keeps_only_bounded_request_and_rate_limit_fields() {
        let headers = public_response_headers(
            &response_with_headers(json!({}), StatusCode::OK)
                .headers()
                .clone(),
        );
        assert_eq!(headers["retry-after"], "23");
        assert_eq!(headers["request-id"], "upstream-fixture");
        assert_eq!(headers["x-ratelimit-remaining-requests"], "7");
        assert_eq!(headers["retry-after-ms"], "23000");
        assert!(headers.get("authorization").is_none());
        assert!(headers.get("set-cookie").is_none());
        assert!(headers.get("connection").is_none());
        assert!(!is_public_response_header("x-api-key"));
        assert!(!is_public_response_header("content-length"));
        assert!(!is_public_response_header("transfer-encoding"));
    }

    #[test]
    fn public_header_projection_drops_oversized_values_and_names() {
        let mut source = HeaderMap::new();
        source.insert("x-ratelimit-remaining-requests", "7".parse().unwrap());
        source.insert(
            "x-ratelimit-reset-requests",
            ("x".repeat(MAX_PUBLIC_HEADER_VALUE_BYTES + 1))
                .parse()
                .unwrap(),
        );
        let oversized_name = format!("x-ratelimit-{}", "n".repeat(120));
        source.insert(
            oversized_name.parse::<header::HeaderName>().unwrap(),
            "1".parse().unwrap(),
        );

        let projected = public_response_headers(&source);
        assert_eq!(projected.as_object().unwrap().len(), 1);
        assert_eq!(projected["x-ratelimit-remaining-requests"], "7");
    }

    #[tokio::test]
    async fn delayed_success_preserves_public_headers_for_each_stream_protocol() {
        let cases = [
            (WireProtocol::Chat, json!({"choices":[]})),
            (
                WireProtocol::Anthropic,
                json!({"type":"message","content":[]}),
            ),
            (
                WireProtocol::Responses,
                json!({"id":"resp_fixture","status":"completed","output":[]}),
            ),
        ];
        for (protocol, body) in cases {
            let text = stream_text(response_with_headers(body, StatusCode::OK), protocol).await;
            assert!(
                text.contains("\"retry-after\":\"23\""),
                "{protocol:?}: {text}"
            );
            assert!(
                text.contains("\"request-id\":\"upstream-fixture\""),
                "{protocol:?}: {text}"
            );
            assert!(
                text.contains("\"x-ratelimit-remaining-requests\":\"7\""),
                "{protocol:?}: {text}"
            );
            assert!(!text.contains("secret-fixture"), "{protocol:?}: {text}");
            assert!(!text.contains("keep-alive"), "{protocol:?}: {text}");
        }
    }

    #[tokio::test]
    async fn delayed_error_preserves_public_headers_without_private_retry_state() {
        let error = GatewayError::with_status(429, "busy")
            .with_retry_after_seconds(23)
            .with_code("rate_limit_exceeded");
        let response = with_gateway_error(
            response_with_headers(error.payload(), StatusCode::TOO_MANY_REQUESTS),
            &error,
            WireProtocol::Responses,
        );
        let text = stream_text(response, WireProtocol::Responses).await;
        assert!(text.contains("\"retry-after\":\"23\""));
        assert!(text.contains("\"request-id\":\"upstream-fixture\""));
        assert!(text.contains("\"x-ratelimit-remaining-requests\":\"7\""));
        assert!(text.contains("rate_limit_exceeded"));
        assert!(!text.contains("retry_forbidden"));
        assert!(!text.contains("secret-fixture"));
        assert!(!text.contains("keep-alive"));
    }

    #[tokio::test]
    async fn delayed_error_metadata_is_available_for_each_stream_protocol() {
        for protocol in [
            WireProtocol::Chat,
            WireProtocol::Anthropic,
            WireProtocol::Responses,
        ] {
            let mut error = GatewayError::with_status(429, "busy")
                .with_retry_after_seconds(23)
                .with_code("rate_limit_exceeded");
            error.retry_forbidden = true;
            let response = with_gateway_error(
                response_with_headers(error.payload(), StatusCode::TOO_MANY_REQUESTS),
                &error,
                protocol,
            );
            let text = stream_text(response, protocol).await;
            assert!(
                text.contains("\"retry-after\":\"23\""),
                "{protocol:?}: {text}"
            );
            assert!(
                text.contains("\"request-id\":\"upstream-fixture\""),
                "{protocol:?}: {text}"
            );
            assert!(
                text.contains("\"x-ratelimit-remaining-requests\":\"7\""),
                "{protocol:?}: {text}"
            );
            assert!(!text.contains("retry_forbidden"), "{protocol:?}: {text}");
            assert!(!text.contains("secret-fixture"), "{protocol:?}: {text}");
            assert!(!text.contains("keep-alive"), "{protocol:?}: {text}");
        }
    }

    #[tokio::test]
    async fn delayed_json_read_has_an_inclusive_limit_and_returns_protocol_errors_over_it() {
        let exact = Body::from("{}");
        assert_eq!(read_json(exact, 2).await.unwrap(), json!({}));
        assert_eq!(
            read_json(Body::from("{}"), 1).await.unwrap_err(),
            BodyReadError::TooLarge
        );

        for protocol in [
            WireProtocol::Chat,
            WireProtocol::Anthropic,
            WireProtocol::Responses,
        ] {
            let response = Response::new(Body::from("{\"choices\":[],\"padding\":\"0123456789\"}"));
            let text = stream_text_with_limit(response, protocol, 8).await;
            match protocol {
                WireProtocol::Chat => {
                    assert!(text.contains("delayed_response_too_large"));
                    assert!(text.ends_with("data: [DONE]\n\n"));
                }
                WireProtocol::Anthropic => {
                    assert!(text.starts_with("event: error\n"));
                    assert!(text.contains("delayed_response_too_large"));
                }
                WireProtocol::Responses => {
                    assert!(text.contains("event: error\n"));
                    assert!(text.contains("delayed_response_too_large"));
                    assert!(text.contains("event: response.failed\n"));
                }
                WireProtocol::Gemini => unreachable!(),
            }
        }
    }

    async fn stream_text_with_limit(
        response: Response,
        protocol: WireProtocol,
        success_limit: usize,
    ) -> String {
        let mut response = response;
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        into_stream_with_limit(response, protocol, "fixture", success_limit, 1024)
            .await
            .try_fold(Vec::new(), |mut bytes, chunk| async move {
                bytes.extend_from_slice(&chunk);
                Ok(bytes)
            })
            .await
            .map(|bytes| String::from_utf8(bytes).unwrap())
            .unwrap()
    }

    #[tokio::test]
    async fn delayed_typed_errors_keep_gateway_fields_after_http_mapping() {
        let mut error = GatewayError::with_status(429, "busy")
            .with_code("typed_quota")
            .with_reason("concurrency_limit")
            .upstream_code(6010)
            .with_retry_after_seconds(17);
        error.retry_forbidden = true;
        error.plugin_metadata = Some(crate::server::errors::PluginErrorMetadata {
            reset_at: None,
            credential_scope: Some("account".into()),
            provider_code: Some("quota".into()),
        });
        for protocol in [WireProtocol::Responses, WireProtocol::Anthropic] {
            let mapped = GatewayError::with_status(429, "busy").payload_response();
            let response = with_gateway_error(mapped, &error, protocol);
            let mut stream = into_stream(response, protocol, "fixture").await;
            let bytes = stream.next().await.unwrap().unwrap();
            let bytes = if protocol == WireProtocol::Responses {
                assert!(bytes.starts_with(b"event: response.created"));
                stream.next().await.unwrap().unwrap()
            } else {
                bytes
            };
            let data = std::str::from_utf8(&bytes)
                .unwrap()
                .strip_prefix("event: error\ndata: ")
                .unwrap();
            let event: Value = serde_json::from_str(data).unwrap();
            let detail = &event["error"];
            assert_eq!(detail["code"], "typed_quota");
            assert_eq!(detail["upstream_code"], 6010);
            assert_eq!(detail["retry_after"], 17);
            assert_eq!(detail["provider_code"], "quota");
            assert_eq!(detail["credential_scope"], "account");
            assert!(detail["reset_at"].is_number());
            assert!(detail.get("retry_forbidden").is_none());
            if protocol == WireProtocol::Anthropic {
                assert_eq!(detail["type"], "rate_limit_error");
            }
        }
    }
}

fn chat_completion_events(mut body: Value) -> Vec<Bytes> {
    body["object"] = json!("chat.completion.chunk");
    if let Some(choices) = body["choices"].as_array_mut() {
        for (index, choice) in choices.iter_mut().enumerate() {
            let Some(choice) = choice.as_object_mut() else {
                continue;
            };
            choice.entry("index").or_insert(json!(index));
            if let Some(mut message) = choice.remove("message") {
                if let Some(tools) = message.get_mut("tool_calls").and_then(Value::as_array_mut) {
                    for (index, tool) in tools.iter_mut().enumerate() {
                        if let Some(tool) = tool.as_object_mut() {
                            tool.entry("index").or_insert(json!(index));
                        }
                    }
                }
                choice.insert("delta".into(), message);
            }
        }
    }
    vec![protocol::chat_frame(&body), DONE]
}

fn anthropic_completion_events(body: &Value, headers: &Value) -> Vec<Bytes> {
    let mut frames = Vec::new();
    let mut start_msg = body.as_object().cloned().unwrap_or_default();
    start_msg.remove("safeguard_results");
    start_msg.insert("content".to_string(), Value::Array(Vec::new()));
    start_msg.insert("stop_reason".to_string(), Value::Null);
    start_msg.insert("stop_sequence".to_string(), Value::Null);
    frames.push(protocol::event_frame(
        "message_start",
        &json!({ "type": "message_start", "message": Value::Object(start_msg) }),
    ));

    if let Some(blocks) = body.get("content").and_then(Value::as_array) {
        for (index, block) in blocks.iter().enumerate() {
            push_anthropic_block_events(&mut frames, index, block);
        }
    }

    let mut delta = json!({
        "stop_reason": body.get("stop_reason").cloned().unwrap_or_else(|| json!("end_turn")),
        "stop_sequence": body.get("stop_sequence").cloned().unwrap_or(Value::Null),
    });
    if let Some(safeguard) = body.get("safeguard_results") {
        delta["safeguard_results"] = safeguard.clone();
    }
    let mut msg_delta = json!({ "type": "message_delta", "delta": delta });
    if headers.as_object().is_some_and(|items| !items.is_empty()) {
        msg_delta["gateway_headers"] = headers.clone();
    }
    if let Some(usage) = body.get("usage").filter(|v| !v.is_null()) {
        msg_delta["usage"] = usage.clone();
    }
    frames.push(protocol::event_frame("message_delta", &msg_delta));
    frames.push(protocol::event_frame(
        "message_stop",
        &json!({ "type": "message_stop" }),
    ));
    frames
}

fn push_anthropic_block_events(frames: &mut Vec<Bytes>, index: usize, block: &Value) {
    let emit_delta = |frames: &mut Vec<Bytes>, delta: Value| {
        frames.push(protocol::event_frame(
            "content_block_delta",
            &json!({ "type": "content_block_delta", "index": index, "delta": delta }),
        ));
    };
    let kind = block.get("type").and_then(Value::as_str).unwrap_or("");
    let start_block = match kind {
        "thinking" | "text" => {
            let mut start = block.clone();
            start[kind] = json!("");
            if kind == "thinking" {
                if let Some(fields) = start.as_object_mut() {
                    fields.remove("signature");
                }
            }
            start
        }
        "tool_use" => {
            let mut obj = block.as_object().cloned().unwrap_or_default();
            obj.insert("input".to_string(), json!({}));
            Value::Object(obj)
        }
        _ => block.clone(),
    };
    frames.push(protocol::event_frame(
        "content_block_start",
        &json!({ "type": "content_block_start", "index": index, "content_block": start_block }),
    ));
    match kind {
        "thinking" => {
            if let Some(t) = block
                .get("thinking")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                emit_delta(frames, json!({ "type": "thinking_delta", "thinking": t }));
            }
            if let Some(sig) = block
                .get("signature")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                emit_delta(
                    frames,
                    json!({ "type": "signature_delta", "signature": sig }),
                );
            }
        }
        "text" => {
            if let Some(t) = block
                .get("text")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                emit_delta(frames, json!({ "type": "text_delta", "text": t }));
            }
        }
        "tool_use" => {
            let partial = block
                .get("input")
                .filter(|v| !v.is_null())
                .and_then(|v| serde_json::to_string(v).ok())
                .unwrap_or_else(|| "{}".to_string());
            emit_delta(
                frames,
                json!({ "type": "input_json_delta", "partial_json": partial }),
            );
        }
        _ => {}
    }
    frames.push(protocol::event_frame(
        "content_block_stop",
        &json!({ "type": "content_block_stop", "index": index }),
    ));
}
