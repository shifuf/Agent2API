use super::*;
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
use crate::server::core::upstream::{cancellation::CancelToken, usage::RequestTelemetry};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpListener, sync::{Barrier, Notify}};

#[tokio::test]
async fn stopped_parallel_request_keeps_existing_response_but_refuses_internal_resend() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let arrived = Arc::new(Barrier::new(3));
    let release_b = Arc::new(Notify::new());
    let count = Arc::new(AtomicUsize::new(0));
    let server = {
        let arrived = arrived.clone(); let release_b = release_b.clone(); let count = count.clone();
        tokio::spawn(async move {
            let mut handlers = Vec::new();
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let arrived = arrived.clone(); let release_b = release_b.clone(); let count = count.clone();
                handlers.push(tokio::spawn(async move {
                    let mut bytes = Vec::new();
                    loop {
                        let mut chunk = [0; 1024];
                        let read = socket.read(&mut chunk).await.unwrap();
                        assert!(read > 0); bytes.extend_from_slice(&chunk[..read]);
                        if bytes.windows(4).any(|window| window == b"\r\n\r\n") { break; }
                    }
                    let is_b = bytes.starts_with(b"POST /b ");
                    count.fetch_add(1, Ordering::AcqRel);
                    arrived.wait().await;
                    if is_b { release_b.notified().await; }
                    let (status, body) = if is_b { ("400 Bad Request", "session_turn_limit_exceeded") }
                        else { ("502 Bad Gateway", "unsafe preparation") };
                    let response = format!("HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    socket.write_all(response.as_bytes()).await.unwrap();
                }));
            }
            for handler in handlers { handler.await.unwrap(); }
        })
    };
    let parent = Arc::new(RequestTelemetry::new());
    let branch_a = parent.for_parallel_branch(Arc::new(CancelToken::new()));
    let branch_b = parent.for_parallel_branch(Arc::new(CancelToken::new()));
    let plan = |name| TransportRequest { url: format!("{base}/{name}"), headers: vec![], payload: String::new(), proxy: None, system_proxy_when_unset: false };
    let send_a = { let telemetry = branch_a.clone(); let plan = plan("a"); tokio::spawn(async move { send_chat_request_tracked(&plan, Some(&telemetry.dispatch_tracker())).await }) };
    let send_b = { let telemetry = branch_b.clone(); let plan = plan("b"); tokio::spawn(async move { send_chat_request_tracked(&plan, Some(&telemetry.dispatch_tracker())).await }) };
    tokio::time::timeout(Duration::from_secs(5), arrived.wait()).await.unwrap();
    assert_eq!(send_a.await.unwrap().unwrap().status(), 502);
    let call = branch_a.replay_guard().open_call().unwrap();
    let preparation = call.preparation(); preparation.freeze().unwrap(); preparation.lock_permanent_replay_block(); call.close();
    parent.replay_guard().stop_new_dispatches();
    assert!(branch_b.replay_guard().blocked());
    assert!(branch_b.child_with_id().replay_guard().blocked());
    release_b.notify_one();
    let existing = send_b.await.unwrap().unwrap();
    assert_eq!(existing.status(), 400);
    assert_eq!(existing.text().await.unwrap(), "session_turn_limit_exceeded");
    let error = send_chat_request_tracked(&plan("b"), Some(&branch_b.dispatch_tracker())).await.unwrap_err().to_gateway_error();
    assert_eq!(error.code.as_deref(), Some("request_replay_blocked"));
    assert!(error.retry_forbidden);
    assert_eq!(count.load(Ordering::Acquire), 2, "no new upstream send after the logical request barrier");
    server.await.unwrap();
}
