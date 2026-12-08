use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use crate::server::core::debug_traffic::TrafficCapture;
use crate::server::core::upstream::usage::RequestTelemetry;

struct TraceEntry {
    telemetry: Weak<RequestTelemetry>,
    capture: Option<Weak<TrafficCapture>>,
    dispatch: Weak<std::sync::atomic::AtomicBool>,
}

fn entries() -> &'static Mutex<HashMap<String, TraceEntry>> {
    static ENTRIES: OnceLock<Mutex<HashMap<String, TraceEntry>>> = OnceLock::new();
    ENTRIES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn register(telemetry: &Arc<RequestTelemetry>) -> Option<String> {
    let mut map = entries().lock().ok()?;
    map.retain(|_, entry| entry.telemetry.strong_count() > 0);
    if map.len() >= 4096 {
        return None;
    }
    let id = crate::server::core::protocol::random_id("script-trace");
    map.insert(
        id.clone(),
        TraceEntry {
            telemetry: Arc::downgrade(telemetry),
            dispatch: Arc::downgrade(&telemetry.dispatch_tracker().0),
            capture: telemetry.capture().map(|capture| Arc::downgrade(&capture)),
        },
    );
    Some(id)
}

pub fn find(id: &str) -> Option<Arc<TrafficCapture>> {
    entries()
        .lock()
        .ok()?
        .get(id)?
        .capture
        .as_ref()?
        .upgrade()
}

pub fn note_upstream_request_id(id: &str, headers: &axum::http::HeaderMap) {
    let telemetry = entries()
        .lock()
        .ok()
        .and_then(|map| map.get(id).and_then(|entry| entry.telemetry.upgrade()));
    if let Some(telemetry) = telemetry {
        telemetry.note_upstream_request_id(headers);
    }
}

pub(super) fn dispatch(id: &str) -> Option<crate::server::core::upstream::usage::DispatchTracker> {
    let map = entries().lock().ok()?;
    let entry = map.get(id)?;
    Some(crate::server::core::upstream::usage::DispatchTracker::with_replay_guard(
        entry.dispatch.upgrade()?, Arc::clone(entry.telemetry.upgrade()?.replay_guard())))
}

pub(super) fn mark_dispatched(params: &serde_json::Value) {
    let Some(id) = params["trace"].as_str() else { return; };
    let dispatch = entries().lock().ok().and_then(|captures| captures.get(id)?.dispatch.upgrade());
    if let Some(dispatch) = dispatch { dispatch.store(true, std::sync::atomic::Ordering::Release); }
}


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn records_upstream_request_id_without_debug_capture() {
        let telemetry = Arc::new(RequestTelemetry::new());
        assert!(telemetry.capture().is_none());
        let id = register(&telemetry).expect("应始终分配 trace id");
        assert!(find(&id).is_none());

        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            axum::http::header::HeaderName::from_static("x-request-id"),
            axum::http::HeaderValue::from_static("wasm-up-1"),
        );
        note_upstream_request_id(&id, &headers);
        assert_eq!(telemetry.snapshot().upstream_request_id, "x-request-id: wasm-up-1");
    }
    #[tokio::test]
    async fn tracked_http_and_ws_mark_only_valid_dispatched_requests() {
        let hits = Arc::new(AtomicUsize::new(0));
        let received = hits.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().fallback(move || {
            received.fetch_add(1, Ordering::SeqCst);
            async { "local fixture" }
        });
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        for websocket in [false, true] {
            let telemetry = Arc::new(RequestTelemetry::new());
            telemetry.note_attempt_started("dispatch-fixture", "local");
            let dispatch = telemetry.dispatch_tracker();
            let mut params = json!({"url":format!("{}://{address}/", if websocket { "ws" } else { "http" }),
                "id":format!("dispatch-fixture-{websocket}"), "headers":{"bad\nheader":"value"},
                "trace":register(&telemetry).unwrap()});
            let before = hits.load(Ordering::SeqCst);
            let result = if websocket { super::super::websocket::open(&params).await }
                else { super::super::transport::open(&params).await };
            assert!(result.is_err());
            assert!(!dispatch.dispatched());
            assert_eq!(hits.load(Ordering::SeqCst), before);
            params["headers"] = json!({});
            let result = if websocket { super::super::websocket::open(&params).await }
                else { super::super::transport::open(&params).await };
            assert!(dispatch.dispatched());
            assert_eq!(hits.load(Ordering::SeqCst), before + 1);
            if websocket { assert!(result.is_err()); }
            else { assert!(result.is_ok()); super::super::transport::close(&params); }
        }
        task.abort();
    }
}
