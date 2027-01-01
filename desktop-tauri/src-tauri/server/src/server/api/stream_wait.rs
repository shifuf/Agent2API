//! HTTP keepalive must not commit a route or outlive the caller's response body.
use std::time::Duration;

use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use futures::{future::BoxFuture, stream, FutureExt, StreamExt};

use super::{
    pipeline,
    queued_sse::{self, Source},
};
use crate::server::core::{protocol::native::WireProtocol, runtime_capacity, upstream::usage};

// The custom gateway must send its first byte before short routing deadlines.
const FIRST_WAIT: Duration = Duration::from_millis(500);
const HEARTBEAT: Bytes = Bytes::from_static(b": keep-alive\n\n");

/// Bind the request ID inside the handler as well as the HTTP middleware. The
/// middleware scope ends at header handoff, potentially before record_started.
pub(super) fn http_response<F>(
    headers: HeaderMap,
    body: Bytes,
    protocol: WireProtocol,
    handler: impl FnOnce(HeaderMap, Bytes) -> F,
) -> impl std::future::Future<Output = Response> + Send
where
    F: std::future::Future<Output = Response> + Send + 'static,
{
    let request = serde_json::from_slice::<serde_json::Value>(&body).unwrap_or_default();
    let streaming = request["stream"].as_bool().unwrap_or(false);
    let model = request["model"].as_str().unwrap_or_default().to_owned();
    drop(request);
    let interval = streaming
        .then(crate::server::config::stream_keepalive_interval)
        .flatten();
    let trace_headers = interval.map(|_| headers.clone());
    // Box the large handler before entering the async state machine (459ed06e).
    let pending = handler(headers, body).boxed();
    let scoped = async move {
        match trace_headers {
            Some(headers) => {
                usage::scope_downstream_request_id_from_headers(&headers, pending).await
            }
            None => pending.await,
        }
    };
    respond_or_queue(scoped.boxed(), interval, protocol, model)
}

async fn respond_or_queue(
    mut pending: BoxFuture<'static, Response>,
    interval: Option<Duration>,
    protocol: WireProtocol,
    client_model: String,
) -> Response {
    let Some(interval) = interval else {
        return pending.await;
    };
    tokio::select! {
        biased;
        result = &mut pending => return result,
        _ = tokio::time::sleep(FIRST_WAIT) => {}
    }
    let caller = runtime_capacity::caller();
    let prepare = async move {
        let response = runtime_capacity::caller_scope(caller, pending).await;
        queued_sse::into_stream(response, protocol, &client_model).await
    };
    let source = wait_for_stream(prepare.boxed(), interval);
    pipeline::sse_response_with_keepalive(StatusCode::OK, Box::new(source), false)
}

/// The body owns the only pending future, so disconnect drops its guard and
/// leases immediately. Once ready, the original stream owns all further ticks.
fn wait_for_stream(prepare: BoxFuture<'static, Source>, interval: Duration) -> Source {
    enum Phase {
        Waiting(BoxFuture<'static, Source>),
        Streaming(Source),
    }
    let after_first = stream::unfold(Phase::Waiting(prepare), move |phase| async move {
        let mut source = match phase {
            Phase::Waiting(mut pending) => tokio::select! {
                biased;
                ready = &mut pending => ready,
                _ = tokio::time::sleep(interval) => return Some((Ok(HEARTBEAT), Phase::Waiting(pending))),
            },
            Phase::Streaming(source) => source,
        };
        source
            .next()
            .await
            .map(|item| (item, Phase::Streaming(source)))
    });
    stream::once(std::future::ready(Ok(HEARTBEAT)))
        .chain(after_first)
        .boxed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::errors::GatewayError;
    use serde_json::Value;

    fn response(
        future: impl std::future::Future<Output = Response> + Send + 'static,
        streaming: bool,
        protocol: WireProtocol,
        client_model: String,
    ) -> impl std::future::Future<Output = Response> + Send {
        let body = serde_json::json!({"stream": streaming, "model": client_model});
        http_response(
            HeaderMap::new(),
            Bytes::from(body.to_string()),
            protocol,
            |_, _| future,
        )
    }

    #[tokio::test]
    async fn delayed_http_handler_keeps_the_inbound_request_id() {
        let mut headers = HeaderMap::new();
        headers.insert("x-request-id", "trace-fixture".parse().unwrap());
        let reply = http_response(
            headers,
            Bytes::from_static(br#"{"stream":true}"#),
            WireProtocol::Chat,
            |_, _| async {
                tokio::time::sleep(Duration::from_millis(600)).await;
                assert_eq!(
                    usage::current_downstream_request_id(),
                    "x-request-id: trace-fixture"
                );
                GatewayError::bad_request("fixture").payload_response()
            },
        )
        .await;
        assert_eq!(reply.status(), 200);
        let bytes = axum::body::to_bytes(reply.into_body(), 4096).await.unwrap();
        assert!(bytes.starts_with(&HEARTBEAT));
        assert!(bytes.ends_with(b"data: [DONE]\n\n"));
    }

    #[tokio::test]
    async fn delayed_native_errors_preserve_the_full_public_envelope() {
        for protocol in [
            WireProtocol::Chat,
            WireProtocol::Responses,
            WireProtocol::Anthropic,
        ] {
            let payload = serde_json::json!({
                "request_id":"req_fixture", "error":{
                    "type":"rate_limit_error", "code":"fixture", "message":"busy",
                    "upstream_code":6010, "retry_after":17, "reason":"concurrency_limit",
                    "param":"model", "details":{"reset_at":123456789}
                }
            });
            let mut failure = super::super::pipeline::json_response(payload.clone());
            *failure.status_mut() = axum::http::StatusCode::TOO_MANY_REQUESTS;
            let reply = response(
                async move {
                    tokio::time::sleep(Duration::from_millis(600)).await;
                    failure
                },
                true,
                protocol,
                "Fixture/Model".into(),
            )
            .await;
            let bytes = axum::body::to_bytes(reply.into_body(), 1024 * 1024)
                .await
                .unwrap();
            let events: Vec<Value> = std::str::from_utf8(&bytes)
                .unwrap()
                .lines()
                .filter_map(|line| line.strip_prefix("data: ").filter(|data| *data != "[DONE]"))
                .map(|data| serde_json::from_str(data).unwrap())
                .collect();
            let event = events
                .iter()
                .find(|event| event["error"].is_object())
                .unwrap();
            assert_eq!(event["request_id"], payload["request_id"]);
            assert_eq!(event["error"], payload["error"]);
            if protocol == WireProtocol::Responses {
                assert_eq!(event["param"], "model");
                assert_eq!(
                    events.last().unwrap()["response"]["error"],
                    payload["error"]
                );
            }
        }
    }

    #[tokio::test]
    async fn delayed_anthropic_completion_includes_signatures_tools_and_safeguards() {
        let reply = response(
            async {
                tokio::time::sleep(Duration::from_millis(600)).await;
                super::super::pipeline::json_response(serde_json::json!({
                    "type":"message", "role":"assistant", "content":[
                        {"type":"thinking", "thinking":"plan", "signature":"sig"},
                        {"type":"text", "text":"answer"},
                        {"type":"tool_use", "id":"tool_1", "name":"search", "input":{"q":"foo"}}
                    ], "stop_reason":"tool_use", "safeguard_results":[{"status":"ok"}],
                    "usage":{"input_tokens":9,"output_tokens":4}
                }))
            },
            true,
            WireProtocol::Anthropic,
            String::new(),
        )
        .await;
        let bytes = axum::body::to_bytes(reply.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let events: Vec<Value> = std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(|data| serde_json::from_str(data).unwrap())
            .collect();
        assert_eq!(events[0]["type"], "message_start");
        assert!(events[0]["message"].get("safeguard_results").is_none());
        assert!(events
            .iter()
            .any(|event| event["delta"]["signature"] == "sig"));
        assert!(events
            .iter()
            .any(|event| event["delta"]["text"] == "answer"));
        assert!(events
            .iter()
            .any(|event| event["delta"]["partial_json"] == r#"{"q":"foo"}"#));
        let delta = &events[events.len() - 2];
        assert_eq!(delta["delta"]["safeguard_results"][0]["status"], "ok");
        assert_eq!(delta["delta"]["stop_reason"], "tool_use");
        assert_eq!(delta["usage"]["output_tokens"], 4);
        assert_eq!(events.last().unwrap()["type"], "message_stop");
    }

    #[tokio::test]
    async fn delayed_chat_failure_preserves_error_fields_and_chat_terminal_after_heartbeat() {
        let reply = response(
            async {
                tokio::time::sleep(Duration::from_millis(600)).await;
                GatewayError::with_status(429, "fixture quota failure")
                    .with_code("fixture_code")
                    .upstream_code(6010)
                    .with_reason("concurrency_limit")
                    .with_retry_after_seconds(17)
                    .payload_response()
            },
            true,
            WireProtocol::Chat,
            "Fixture/Chat".into(),
        )
        .await;
        assert_eq!(reply.status(), 200);
        let bytes = axum::body::to_bytes(reply.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(text.starts_with(": keep-alive\n\n"));
        assert!(text.ends_with("data: [DONE]\n\n"));
        assert!(!text.contains("event:"));
        let frame = text
            .lines()
            .find_map(|line| line.strip_prefix("data: ").filter(|data| *data != "[DONE]"))
            .unwrap();
        let error: Value = serde_json::from_str(frame).unwrap();
        assert_eq!(error["error"]["message"], "fixture quota failure");
        assert_eq!(error["error"]["code"], "fixture_code");
        assert_eq!(error["error"]["upstream_code"], 6010);
        assert_eq!(error["error"]["reason"], "concurrency_limit");
        assert_eq!(error["error"]["retry_after"], 17);
        assert!(
            !text.contains("choices"),
            "a final failure must not fabricate a completed Chat reply"
        );
    }

    #[tokio::test]
    async fn delayed_completed_chat_body_remains_a_valid_chat_stream() {
        let reply = response(async {
            tokio::time::sleep(Duration::from_millis(600)).await;
            super::super::pipeline::json_response(serde_json::json!({
                "model":"Fixture/Chat","choices":[
                    {"message":{"role":"assistant","content":"genuine completed answer"},"finish_reason":"stop"},
                    {"message":{"role":"assistant","tool_calls":[{"id":"call1"},{"id":"call2"}]},"finish_reason":"tool_calls"}
                ], "usage":{"total_tokens":24}
            }))
        }, true, WireProtocol::Chat, "Fixture/Chat".into()).await;
        let bytes = axum::body::to_bytes(reply.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(text.starts_with(": keep-alive\n\n"));
        assert!(text.ends_with("data: [DONE]\n\n"));
        let frame = text
            .lines()
            .find_map(|line| line.strip_prefix("data: ").filter(|data| *data != "[DONE]"))
            .unwrap();
        let body: Value = serde_json::from_str(frame).unwrap();
        assert_eq!(
            body["choices"][0]["delta"]["content"],
            "genuine completed answer"
        );
        assert!(body["choices"][0].get("message").is_none());
        assert_eq!(body["object"], "chat.completion.chunk");
        assert_eq!(body["choices"][1]["delta"]["tool_calls"][1]["index"], 1);
        assert_eq!(body["usage"]["total_tokens"], 24);
    }

    #[tokio::test]
    async fn native_wait_preserves_fast_failure_status() {
        let reply = response(
            async { GatewayError::with_status(429, "fixture").payload_response() },
            true,
            WireProtocol::Anthropic,
            "Fixture/Chat".into(),
        )
        .await;
        assert_eq!(reply.status(), 429);
    }

    #[tokio::test]
    async fn native_wait_preserves_opaque_stream_bytes_after_heartbeat() {
        let original = b"event: content_block_delta\ndata: {\"signature\":\"opaque-fixture\"}\n\n";
        let reply = response(
            async move {
                tokio::time::sleep(Duration::from_millis(600)).await;
                super::super::pipeline::sse_response(
                    axum::http::StatusCode::OK,
                    Box::new(futures::stream::iter([Ok(Bytes::from_static(original))])),
                )
            },
            true,
            WireProtocol::Anthropic,
            "Fixture/Chat".into(),
        )
        .await;
        assert_eq!(reply.status(), 200);
        let mut body = reply.into_body().into_data_stream();
        assert_eq!(body.next().await.unwrap().unwrap(), ": keep-alive\n\n");
        let bytes = body
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .map(Result::unwrap)
            .fold(Vec::new(), |mut output, chunk| {
                output.extend_from_slice(&chunk);
                output
            });
        assert!(bytes.ends_with(original));
    }

    #[tokio::test]
    async fn delayed_responses_error_finishes_failed_without_fabricated_completion() {
        let reply = response(
            async {
                tokio::time::sleep(Duration::from_millis(600)).await;
                GatewayError::with_status(503, "temporarily overloaded").payload_response()
            },
            true,
            WireProtocol::Responses,
            "Fixture/Chat".into(),
        )
        .await;
        let bytes = axum::body::to_bytes(reply.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("event: error\n"));
        assert!(text.contains("temporarily overloaded"));
        assert!(text.contains("event: response.failed\n"));
        assert!(!text.contains("response.completed"));
        let events = text
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>();
        for (sequence, event) in events.iter().enumerate() {
            assert_eq!(event["sequence_number"], sequence as i64);
        }
        assert_eq!(events.last().unwrap()["response"]["model"], "Fixture/Chat");
        assert_eq!(events.last().unwrap()["response"]["status"], "failed");
    }

    #[tokio::test]
    async fn native_wait_body_drop_cancels_the_pending_handler() {
        use crate::server::api::disconnect_guard::{DisconnectGuard, DISCONNECTED};
        use crate::server::core::upstream::{cancellation, usage::RequestTelemetry};
        use crate::server::db::Db;
        use crate::server::request_stats::{RequestQuery, RequestStats, Retention};
        use std::sync::Arc;

        // Pin the startup cutoff before inserting the first in-flight request.
        crate::server::logging::process_started_at();
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("agent2api.db")).unwrap();
        let stats = Arc::new(RequestStats::with_db(Some(db), Retention::default));
        let telemetry = Arc::new(RequestTelemetry::with_id());
        let id = telemetry.id();
        let started = crate::server::logging::now_ms();
        stats.record_started(
            &id,
            started,
            "fixture",
            "fixture",
            "",
            "responses",
            &Default::default(),
            false,
        );
        telemetry.set_cancel_token(cancellation::register(&id).unwrap());
        let guard = DisconnectGuard::new(stats.clone(), telemetry, started);
        let reply = response(
            async move {
                let _guard = guard;
                std::future::pending::<Response>().await
            },
            true,
            WireProtocol::Responses,
            "fixture".into(),
        )
        .await;
        let mut body = reply.into_body().into_data_stream();
        assert_eq!(body.next().await.unwrap().unwrap(), HEARTBEAT);
        assert_eq!(
            stats.query_requests(&RequestQuery::default())["entries"][0]["status"],
            0
        );
        drop(body);
        assert!(!cancellation::cancel(&id));
        let page = stats.query_requests(&RequestQuery::default());
        assert_eq!(page["total"], 1);
        assert_eq!(page["entries"][0]["status"], 408);
        assert_eq!(page["entries"][0]["error"], DISCONNECTED);
        assert_eq!(page["entries"][0]["totalTokens"], 0);
    }

    #[tokio::test]
    async fn heartbeat_waits_for_a_fragmented_frame_boundary_and_does_not_hide_eof() {
        let source = futures::stream::iter([Ok(Bytes::from_static(b"data: {\"choices\":"))]).chain(
            futures::stream::once(async {
                tokio::time::sleep(Duration::from_millis(40)).await;
                Ok(Bytes::from_static(b"[]}\n\n"))
            }),
        );
        let mut output = wait_for_stream(
            std::future::ready(source.boxed()).boxed(),
            Duration::from_millis(10),
        );
        assert_eq!(output.next().await.unwrap().unwrap(), ": keep-alive\n\n");
        assert_eq!(output.next().await.unwrap().unwrap(), "data: {\"choices\":");
        assert_eq!(
            output.next().await.unwrap().unwrap(),
            "[]}\n\n",
            "a comment must not split the JSON line"
        );
        assert!(
            output.next().await.is_none(),
            "the ready EOF wins over a pending keepalive tick"
        );
    }

    #[tokio::test]
    async fn queued_heartbeat_repeats_until_handoff_and_preserves_capacity_caller() {
        let (send, receive) = tokio::sync::oneshot::channel();
        let pending = async move {
            receive.await.unwrap();
            assert_eq!(runtime_capacity::caller(), "fixture-caller");
            pipeline::json_response(serde_json::json!({"choices":[]}))
        };
        let reply = runtime_capacity::caller_scope(
            "fixture-caller".into(),
            respond_or_queue(
                pending.boxed(),
                Some(Duration::from_millis(10)),
                WireProtocol::Chat,
                String::new(),
            ),
        )
        .await;
        let mut body = reply.into_body().into_data_stream();
        for _ in 0..2 {
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(1), body.next())
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap(),
                HEARTBEAT
            );
        }
        send.send(()).unwrap();
        assert!(body.next().await.unwrap().unwrap().starts_with(b"data: "));
        assert_eq!(body.next().await.unwrap().unwrap(), "data: [DONE]\n\n");
        assert!(body.next().await.is_none());
    }

    #[tokio::test]
    async fn disabled_heartbeat_waits_for_the_real_http_error() {
        let pending = async {
            tokio::time::sleep(FIRST_WAIT + Duration::from_millis(10)).await;
            GatewayError::with_status(429, "busy")
                .with_retry_after_seconds(12)
                .payload_response()
        };
        let reply =
            respond_or_queue(pending.boxed(), None, WireProtocol::Chat, String::new()).await;
        assert_eq!(reply.status(), 429);
        assert_eq!(reply.headers()["retry-after"], "12");
    }
}
