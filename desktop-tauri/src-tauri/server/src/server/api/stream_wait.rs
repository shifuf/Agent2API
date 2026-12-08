//! HTTP keepalive must not commit a route or outlive the caller's response body.
use std::time::Duration;

use bytes::Bytes;
use futures::{StreamExt, stream::BoxStream};
use serde_json::Value;

use crate::server::core::upstream::sse;

type Source = BoxStream<'static, Result<Bytes, std::io::Error>>;

/// Fast results keep their HTTP status. A slower streaming handler stays owned
/// by the response body, including its original disconnect guard and inference
/// leases. Dropping that body drops the handler rather than scheduling a retry.
pub(super) async fn response<F>(future: F, streaming: bool, protocol: crate::server::core::protocol::native::WireProtocol, client_model: String) -> axum::response::Response
where F: std::future::Future<Output = axum::response::Response> + Send + 'static {
    if !streaming { return future.await; }
    let mut pending = Box::pin(future);
    tokio::select! {
        biased;
        result = &mut pending => return result,
        _ = tokio::time::sleep(Duration::from_millis(500)) => {}
    }
    let source = futures::stream::once(async move {
        let response = pending.await;
        if response.status().is_success() {
            let chat_json = protocol == crate::server::core::protocol::native::WireProtocol::Chat
                && response.headers().get(axum::http::header::CONTENT_TYPE).and_then(|value| value.to_str().ok())
                    .is_some_and(|value| value.starts_with("application/json"));
            if chat_json {
                // A genuine completed Chat body may arrive after streaming headers
                // were handed off. Keep the former deferred-forward normalization.
                let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap_or_default();
                let mut body: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| serde_json::json!({
                    "error":{"message":"上游 Chat 响应无法读取","type":"server_error"}
                }));
                if let Some(choices) = body.get_mut("choices").and_then(Value::as_array_mut) {
                    for choice in choices {
                        if let Some(object) = choice.as_object_mut() {
                            if let Some(message) = object.remove("message") { object.insert("delta".into(), message); }
                        }
                    }
                }
                return futures::stream::iter([Ok(sse::sse_frame(&body)), Ok(Bytes::from_static(b"data: [DONE]\n\n"))]).boxed();
            }
            return response.into_body().into_data_stream().map(|chunk| chunk.map_err(std::io::Error::other)).boxed();
        }
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.unwrap_or_default();
        let body: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| serde_json::json!({"error":{"message":"上游请求失败","type":"server_error"}}));
        let error = body.get("error").cloned().unwrap_or(body);
        if protocol == crate::server::core::protocol::native::WireProtocol::Chat {
            return futures::stream::iter([
                Ok(sse::sse_frame(&serde_json::json!({"error":error}))),
                Ok(Bytes::from_static(b"data: [DONE]\n\n")),
            ]).boxed();
        }
        if protocol == crate::server::core::protocol::native::WireProtocol::Responses {
            // No upstream stream was returned. Use the upstream converter's
            // error lifecycle, including a failed response and event sequence.
            let mut converter = crate::server::core::protocol::responses::ResponsesStream::new(&client_model, &serde_json::json!({}), false);
            return futures::stream::iter(converter.push(&sse::sse_frame(&serde_json::json!({"error":error}))).into_iter().map(Ok)).boxed();
        }
        let event = serde_json::json!({"type":"error","error":error});
        futures::stream::once(async move { Ok(Bytes::from(format!("event: error\ndata: {event}\n\n"))) }).boxed()
    }).flatten().boxed();
    super::pipeline::sse_response_with_keepalive(axum::http::StatusCode::OK, Box::new(keepalive(source)), false)
}

/// Apply after protocol conversion and accounting. Comments carry no model
/// content or usage. Never insert one into a fragmented SSE data/event line.
pub(super) fn keepalive(source: Source) -> Source {
    let interval = tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_secs(5), Duration::from_secs(5));
    futures::stream::unfold((source, interval, true, Vec::<u8>::new()), |(mut source, mut interval, first, mut suffix)| async move {
        let comment = || Ok(Bytes::from_static(b": keep-alive\n\n"));
        if first { return Some((comment(), (source, interval, false, suffix))); }
        let boundary = suffix.is_empty() || suffix.ends_with(b"\n\n") || suffix.ends_with(b"\r\n\r\n");
        tokio::select! {
            biased;
            item = source.next() => {
                let item = item?;
                if let Ok(bytes) = &item {
                    if bytes.len() >= 4 {
                        suffix.clear();
                        suffix.extend_from_slice(&bytes[bytes.len() - 4..]);
                    } else {
                        suffix.extend_from_slice(bytes);
                        if suffix.len() > 4 { suffix.drain(..suffix.len() - 4); }
                    }
                }
                Some((item, (source, interval, false, suffix)))
            }
            _ = interval.tick(), if boundary => Some((comment(), (source, interval, false, suffix))),
        }
    }).boxed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::errors::GatewayError;

    #[tokio::test]
    async fn delayed_chat_failure_preserves_error_fields_and_chat_terminal_after_heartbeat() {
        let reply = response(async {
            tokio::time::sleep(Duration::from_millis(600)).await;
            GatewayError::with_status(429, "fixture quota failure").with_code("fixture_code")
                .upstream_code(6010).with_retry_after_seconds(17).payload_response()
        }, true, crate::server::core::protocol::native::WireProtocol::Chat, "Fixture/Chat".into()).await;
        assert_eq!(reply.status(), 200);
        let bytes = axum::body::to_bytes(reply.into_body(), 1024 * 1024).await.unwrap();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(text.starts_with(": keep-alive\n\n"));
        assert!(text.ends_with("data: [DONE]\n\n"));
        assert!(!text.contains("event:"));
        let frame = text.lines().find_map(|line| line.strip_prefix("data: ").filter(|data| *data != "[DONE]")).unwrap();
        let error: Value = serde_json::from_str(frame).unwrap();
        assert_eq!(error["error"]["message"], "fixture quota failure");
        assert_eq!(error["error"]["code"], "fixture_code");
        assert_eq!(error["error"]["upstream_code"], 6010);
        assert!(!text.contains("choices"), "a final failure must not fabricate a completed Chat reply");
    }

    #[tokio::test]
    async fn delayed_completed_chat_body_remains_a_valid_chat_stream() {
        let reply = response(async {
            tokio::time::sleep(Duration::from_millis(600)).await;
            super::super::pipeline::json_response(serde_json::json!({
                "model":"Fixture/Chat","choices":[{"message":{"role":"assistant","content":"genuine completed answer"},"finish_reason":"stop"}]
            }))
        }, true, crate::server::core::protocol::native::WireProtocol::Chat, "Fixture/Chat".into()).await;
        let bytes = axum::body::to_bytes(reply.into_body(), 1024 * 1024).await.unwrap();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(text.starts_with(": keep-alive\n\n"));
        assert!(text.ends_with("data: [DONE]\n\n"));
        let frame = text.lines().find_map(|line| line.strip_prefix("data: ").filter(|data| *data != "[DONE]")).unwrap();
        let body: Value = serde_json::from_str(frame).unwrap();
        assert_eq!(body["choices"][0]["delta"]["content"], "genuine completed answer");
        assert!(body["choices"][0].get("message").is_none());
    }

    #[tokio::test]
    async fn native_wait_preserves_fast_failure_status() {
        let reply = response(async { GatewayError::with_status(429, "fixture").payload_response() }, true, crate::server::core::protocol::native::WireProtocol::Anthropic, "Fixture/Chat".into()).await;
        assert_eq!(reply.status(), 429);
    }

    #[tokio::test]
    async fn native_wait_preserves_opaque_stream_bytes_after_heartbeat() {
        let original = b"event: content_block_delta\ndata: {\"signature\":\"opaque-fixture\"}\n\n";
        let reply = response(async move {
            tokio::time::sleep(Duration::from_millis(600)).await;
            super::super::pipeline::sse_response(axum::http::StatusCode::OK, Box::new(futures::stream::iter([Ok(Bytes::from_static(original))])))
        }, true, crate::server::core::protocol::native::WireProtocol::Anthropic, "Fixture/Chat".into()).await;
        assert_eq!(reply.status(), 200);
        let mut body = reply.into_body().into_data_stream();
        assert_eq!(body.next().await.unwrap().unwrap(), ": keep-alive\n\n");
        let bytes = body.collect::<Vec<_>>().await.into_iter().map(Result::unwrap).fold(Vec::new(), |mut output, chunk| { output.extend_from_slice(&chunk); output });
        assert!(bytes.ends_with(original));
    }

    #[tokio::test]
    async fn delayed_responses_error_finishes_failed_without_fabricated_completion() {
        let reply = response(async {
            tokio::time::sleep(Duration::from_millis(600)).await;
            GatewayError::with_status(503, "temporarily overloaded").payload_response()
        }, true, crate::server::core::protocol::native::WireProtocol::Responses, "Fixture/Chat".into()).await;
        let bytes = axum::body::to_bytes(reply.into_body(), 1024 * 1024).await.unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("event: error\n"));
        assert!(text.contains("temporarily overloaded"));
        assert!(text.contains("event: response.failed\n"));
        assert!(!text.contains("response.completed"));
        let events = text.lines().filter_map(|line| line.strip_prefix("data: ")).map(|line| serde_json::from_str::<Value>(line).unwrap()).collect::<Vec<_>>();
        for (sequence, event) in events.iter().enumerate() { assert_eq!(event["sequence_number"], sequence as i64); }
        assert_eq!(events.last().unwrap()["response"]["model"], "Fixture/Chat");
        assert_eq!(events.last().unwrap()["response"]["status"], "failed");
    }

    #[tokio::test]
    async fn native_wait_body_drop_cancels_the_pending_handler() {
        struct Pending(std::sync::Arc<std::sync::atomic::AtomicBool>);
        impl Drop for Pending {
            fn drop(&mut self) { self.0.store(true, std::sync::atomic::Ordering::SeqCst); }
        }
        let dropped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let guard = Pending(dropped.clone());
        let reply = response(async move { let _guard = guard; std::future::pending::<axum::response::Response>().await }, true, crate::server::core::protocol::native::WireProtocol::Responses, "Fixture/Chat".into()).await;
        assert!(!dropped.load(std::sync::atomic::Ordering::SeqCst));
        drop(reply);
        assert!(dropped.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[tokio::test]
    async fn heartbeat_waits_for_a_fragmented_frame_boundary_and_does_not_hide_eof() {
        let source = futures::stream::iter([Ok(Bytes::from_static(b"data: {\"choices\":"))])
            .chain(futures::stream::once(async {
                tokio::time::sleep(Duration::from_millis(5100)).await;
                Ok(Bytes::from_static(b"[]}\n\n"))
            }));
        let mut output = keepalive(source.boxed());
        assert_eq!(output.next().await.unwrap().unwrap(), ": keep-alive\n\n");
        assert_eq!(output.next().await.unwrap().unwrap(), "data: {\"choices\":");
        assert_eq!(output.next().await.unwrap().unwrap(), "[]}\n\n", "a comment must not split the JSON line");
        assert!(output.next().await.is_none(), "the ready EOF wins over a pending keepalive tick");
    }
}
