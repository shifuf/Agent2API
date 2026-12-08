use std::sync::Arc;

use crate::server::core::protocol::{anthropic_outbound, gemini, responses_outbound};
use crate::server::core::upstream::usage::RequestTelemetry;

use super::OutboundKind;

pub(super) struct ProtocolTranslateStream {
    /// 上游字节流。错误在构造时就描述成文案折进 `io::Error`（与
    /// `ForwardStream::new` 同一手法）：空闲守卫的入参就是这个类型，
    /// 两个消费层（ForwardStream / 聚合器）拿到的也是同一形态。
    inner: futures::stream::BoxStream<'static, Result<bytes::Bytes, std::io::Error>>,
    machine: TranslateMachine,
    /// 已翻译待下发的帧（一个上游 chunk 可能产出多帧）
    pending: std::collections::VecDeque<bytes::Bytes>,
    /// 上游已结束（不再 poll 上游，把 pending 吐完即 None）
    upstream_done: bool,
    telemetry: Arc<RequestTelemetry>,
    capture: Option<Arc<crate::server::core::debug_traffic::TrafficCapture>>,
}

/// 两个翻译状态机的分派壳（转换器接口同形，包一层枚举避免 dyn 分发）
enum TranslateMachine {
    Responses(responses_outbound::ChatFromResponsesStream),
    Anthropic(anthropic_outbound::ChatFromAnthropicStream),
    Gemini(gemini::ChatFromGeminiStream),
}

impl TranslateMachine {
    fn has_upstream_terminal(&self) -> bool {
        match self {
            Self::Responses(machine) => machine.has_upstream_terminal(),
            Self::Anthropic(machine) => machine.has_upstream_terminal(),
            Self::Gemini(machine) => machine.has_upstream_terminal(),
        }
    }

    fn push(&mut self, chunk: &[u8]) -> Vec<bytes::Bytes> {
        match self {
            Self::Responses(machine) => machine.push(chunk),
            Self::Anthropic(machine) => machine.push(chunk),
            Self::Gemini(machine) => machine.push(chunk),
        }
    }

    fn finish(&mut self) -> Vec<bytes::Bytes> {
        match self {
            Self::Responses(machine) => machine.finish(),
            Self::Anthropic(machine) => machine.finish(),
            Self::Gemini(machine) => machine.finish(),
        }
    }

    /// 翻译器到了终态（收到完成事件，或单行超限折出错误帧）：包装层据此停读上游
    fn is_finished(&self) -> bool {
        match self {
            Self::Responses(machine) => machine.is_finished(),
            Self::Anthropic(machine) => machine.is_finished(),
            Self::Gemini(machine) => machine.is_finished(),
        }
    }
}
impl ProtocolTranslateStream {
    pub(super) fn already_captured(mut self) -> Self {
        self.capture = None;
        self
    }

    pub(super) fn new(
        kind: OutboundKind,
        model: &str,
        session: &str,
        response: reqwest::Response,
        telemetry: &Arc<RequestTelemetry>,
    ) -> Self {
        use futures::StreamExt;
        let capture = telemetry.capture();
        if let Some(capture) = &capture {
            capture.attach_response(response.status().as_u16(), response.headers());
        }
        // 上游字节 → io::Error（描述成文案）→ 空闲守卫（设置页「请求超时」
        // 的「流式响应空闲超时」，与 chat 路径同一份口径、同一个实现）
        let described = response.bytes_stream().map(|item| {
            item.map_err(|error| {
                std::io::Error::other(crate::server::core::egress::describe_error_detail(&error))
            })
        });
        let guarded = crate::server::core::upstream::stall::idle_guard(
            crate::server::core::upstream::model_trace::observe(Box::pin(described), telemetry.clone()),
            std::time::Duration::from_millis(
                crate::server::config::timeout_settings().stream_idle_ms(),
            ),
        );
        Self {
            inner: guarded,
            machine: match kind {
                OutboundKind::Responses => TranslateMachine::Responses(
                    responses_outbound::ChatFromResponsesStream::new(model),
                ),
                OutboundKind::Anthropic => TranslateMachine::Anthropic(
                    anthropic_outbound::ChatFromAnthropicStream::new(model),
                ),
                OutboundKind::Gemini => TranslateMachine::Gemini(
                    gemini::ChatFromGeminiStream::new(model, session),
                ),
            },
            pending: std::collections::VecDeque::new(),
            upstream_done: false,
            telemetry: telemetry.clone(),
            capture,
        }
    }
}

impl futures::Stream for ProtocolTranslateStream {
    type Item = Result<bytes::Bytes, std::io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        use futures::StreamExt;
        loop {
            if let Some(frame) = self.pending.pop_front() {
                return std::task::Poll::Ready(Some(Ok(frame)));
            }
            if self.upstream_done {
                return std::task::Poll::Ready(None);
            }
            match self.inner.poll_next_unpin(cx) {
                std::task::Poll::Pending => return std::task::Poll::Pending,
                std::task::Poll::Ready(None) => {
                    self.upstream_done = true;
                    // 上游 EOF：转换器收尾（finish_reason / usage / [DONE]）
                    for frame in self.machine.finish() {
                        self.pending.push_back(frame);
                    }
                    // The parser already owns the complete event buffer. A
                    // bounded model observer cannot decide completion here.
                    self.telemetry.note_upstream_stream_end(self.machine.has_upstream_terminal());
                }
                std::task::Poll::Ready(Some(Ok(bytes))) => {
                    // 调试模式：采上游原始字节（在翻译之前，与 chat 路径同语义）
                    if let Some(capture) = &self.capture {
                        capture.push(&bytes);
                    }
                    for frame in self.machine.push(&bytes[..]) {
                        self.pending.push_back(frame);
                    }
                    // 翻译器到了终态：错误帧与 [DONE] 已经在 pending 里，不必再等上游
                    // 自己结束 —— 继续读只会让上游连接与请求槽位被占着，上游持续发送时
                    // 空闲守卫也不会触发。上游当场放掉，不等包装层被下游放掉（下游停读时
                    // 它会一直活着）；之后把 pending 吐完即返回 None。
                    self.upstream_done = self.machine.is_finished();
                    if self.upstream_done {
                        self.inner = futures::stream::empty::<Result<bytes::Bytes, std::io::Error>>().boxed();
                    }
                }
                std::task::Poll::Ready(Some(Err(error))) => {
                    self.upstream_done = true;
                    // 文案已在构造时描述好（见 inner 字段说明）：reqwest 错误的
                    // 描述、空闲守卫的超时原文，原样上抛
                    return std::task::Poll::Ready(Some(Err(error)));
                }
            }
        }
    }
}

#[cfg(test)]
mod terminal_evidence_tests {
    use super::*;

    #[test]
    fn translated_eof_does_not_invent_an_upstream_terminal() {
        let mut responses = TranslateMachine::Responses(responses_outbound::ChatFromResponsesStream::new("model"));
        responses.push(b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"hello\"}\n\n");
        assert!(!responses.finish().is_empty());
        assert!(!responses.has_upstream_terminal());

        let mut anthropic = TranslateMachine::Anthropic(anthropic_outbound::ChatFromAnthropicStream::new("model"));
        anthropic.push(b"data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg\"}}\n\n");
        assert!(!anthropic.finish().is_empty());
        assert!(!anthropic.has_upstream_terminal());
    }

    #[test]
    fn translated_terminal_survives_a_fragmented_final_event() {
        let mut responses = TranslateMachine::Responses(responses_outbound::ChatFromResponsesStream::new("model"));
        responses.push(b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"hello\"}\n\ndata: {\"type\":\"response.compl");
        assert!(!responses.has_upstream_terminal());
        responses.push(b"eted\"}\n\n");
        responses.finish();
        assert!(responses.has_upstream_terminal());

        let mut anthropic = TranslateMachine::Anthropic(anthropic_outbound::ChatFromAnthropicStream::new("model"));
        anthropic.push(b"data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg\"}}\n\ndata: {\"type\":\"message_st");
        assert!(!anthropic.has_upstream_terminal());
        anthropic.push(b"op\"}\n\n");
        anthropic.finish();
        assert!(anthropic.has_upstream_terminal());
    }
}

#[cfg(test)]
mod tests {
    //! 翻译器进入终态（这里是单行超限）之后，包装层要立刻停读上游并把它放掉：
    //! 错误帧和 `[DONE]` 已经发给客户端，上游连接和请求槽位不该再被占着等它自己结束，
    //! 也不该等到包装层被下游放掉——下游停读时包装层会一直活着。
    use super::*;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::task::{Context, Poll};
    use std::time::Duration;

    /// 吐完 `items` 之后永远挂起的上游流，模拟一个不肯结束的上游；
    /// 记下自己被 poll 了几次、有没有被 drop。
    struct EndlessUpstream {
        items: std::vec::IntoIter<bytes::Bytes>,
        polls: Arc<AtomicUsize>,
        dropped: Arc<AtomicBool>,
    }

    impl futures::Stream for EndlessUpstream {
        type Item = Result<bytes::Bytes, std::io::Error>;
        fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            self.polls.fetch_add(1, Ordering::SeqCst);
            match self.items.next() {
                Some(bytes) => Poll::Ready(Some(Ok(bytes))),
                None => Poll::Pending,
            }
        }
    }

    impl Drop for EndlessUpstream {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    /// 一条该协议的 `text_delta` 事件（`text` 为事件里的增量文字）
    fn delta_event(kind: OutboundKind, text: &str) -> bytes::Bytes {
        let line = match kind {
            OutboundKind::Responses => format!(
                "event: response.output_text.delta\ndata: {{\"type\":\"response.output_text.delta\",\"delta\":\"{text}\"}}\n\n"
            ),
            OutboundKind::Anthropic => format!(
                "data: {{\"type\":\"content_block_delta\",\"delta\":{{\"type\":\"text_delta\",\"text\":\"{text}\"}}}}\n\n"
            ),
            OutboundKind::Gemini => format!(
                "data: {{\"candidates\":[{{\"content\":{{\"role\":\"model\",\"parts\":[{{\"text\":\"{text}\"}}]}},\"index\":0}}]}}\n\n"
            ),
        };
        bytes::Bytes::from(line)
    }

    /// 一个 `ProtocolTranslateStream`：第一个分片里是一条完整事件加一段不带换行的超长
    /// 数据，之后还有一条事件，最后永远挂起。连同上游的 poll 计数与 drop 标记一起返回。
    fn endless(kind: OutboundKind) -> (ProtocolTranslateStream, Arc<AtomicUsize>, Arc<AtomicBool>) {
        use crate::server::core::protocol::MAX_LINE_BYTES;
        let mut first = delta_event(kind, "before").to_vec();
        first.extend(vec![b'a'; MAX_LINE_BYTES + 1]);
        let polls = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicBool::new(false));
        let upstream = EndlessUpstream {
            items: vec![bytes::Bytes::from(first), delta_event(kind, "after")].into_iter(),
            polls: polls.clone(),
            dropped: dropped.clone(),
        };
        let response = reqwest::Response::from(
            axum::http::Response::builder()
                .status(200)
                .header("content-type", "text/event-stream")
                .body(reqwest::Body::wrap_stream(upstream))
                .expect("测试夹具的响应构造不应失败"),
        );
        let telemetry = Arc::new(RequestTelemetry::new());
        (ProtocolTranslateStream::new(kind, "m", "", response, &telemetry), polls, dropped)
    }

    /// 把包装层收干。翻译器到了终态它就该结束；上游永远挂起时若还在读，这里会超时。
    async fn drain(stream: &mut ProtocolTranslateStream) -> String {
        use futures::StreamExt;
        let output = tokio::time::timeout(Duration::from_secs(10), async {
            let mut output = Vec::new();
            while let Some(frame) = stream.next().await {
                output.extend_from_slice(&frame.expect("包装层应正常结束"));
            }
            output
        })
        .await
        .unwrap_or_else(|_| panic!("翻译器已进入终态，包装层不该还在等上游"));
        String::from_utf8(output).expect("下发的是 UTF-8")
    }

    /// Responses 兼容模式：单行超限、折出错误帧之后，包装层随即结束并放掉上游。
    #[tokio::test]
    async fn line_buffer_limit_ends_custom_translate_stream_once_translator_finishes_responses() {
        let (mut stream, polls, dropped) = endless(OutboundKind::Responses);
        let output = drain(&mut stream).await;
        assert!(output.contains("before"), "超限之前已完整的帧照常下发");
        assert!(output.contains(crate::server::core::protocol::LINE_TOO_LONG_MESSAGE), "超限要折出错误帧");
        assert!(output.ends_with("data: [DONE]\n\n"), "错误帧之后以 [DONE] 收尾");
        assert!(!output.contains("after"), "终态之后上游的内容不该再下发");
        assert_eq!(polls.load(Ordering::SeqCst), 1, "翻译器到了终态，上游只该被读这一次");
        // 包装层还被持有（下游停读时它会一直活着）：上游也必须已经放掉
        assert!(dropped.load(Ordering::SeqCst), "翻译器到了终态就该放掉上游，不等包装层被下游放掉");
        assert!(stream.machine.is_finished(), "上游是在翻译器的终态被放掉的");
    }

    /// Anthropic 兼容模式：同上。
    #[tokio::test]
    async fn line_buffer_limit_ends_custom_translate_stream_once_translator_finishes_anthropic() {
        let (mut stream, polls, dropped) = endless(OutboundKind::Anthropic);
        let output = drain(&mut stream).await;
        assert!(output.contains("before"), "超限之前已完整的帧照常下发");
        assert!(output.contains(crate::server::core::protocol::LINE_TOO_LONG_MESSAGE), "超限要折出错误帧");
        assert!(output.ends_with("data: [DONE]\n\n"), "错误帧之后以 [DONE] 收尾");
        assert!(!output.contains("after"), "终态之后上游的内容不该再下发");
        assert_eq!(polls.load(Ordering::SeqCst), 1, "翻译器到了终态，上游只该被读这一次");
        // 包装层还被持有（下游停读时它会一直活着）：上游也必须已经放掉
        assert!(dropped.load(Ordering::SeqCst), "翻译器到了终态就该放掉上游，不等包装层被下游放掉");
        assert!(stream.machine.is_finished(), "上游是在翻译器的终态被放掉的");
    }

    /// Gemini 兼容模式：单行超限、折出错误帧之后，包装层随即结束并放掉上游。
    #[tokio::test]
    async fn line_buffer_limit_ends_custom_translate_stream_once_translator_finishes_gemini() {
        let (mut stream, polls, dropped) = endless(OutboundKind::Gemini);
        let output = drain(&mut stream).await;
        assert!(output.contains("before"), "超限之前已完整的帧照常下发");
        assert!(output.contains(crate::server::core::protocol::LINE_TOO_LONG_MESSAGE), "超限要折出错误帧");
        assert!(output.ends_with("data: [DONE]\n\n"), "错误帧之后以 [DONE] 收尾");
        assert!(!output.contains("after"), "终态之后上游的内容不该再下发");
        assert_eq!(polls.load(Ordering::SeqCst), 1, "翻译器到了终态，上游只该被读这一次");
        assert!(dropped.load(Ordering::SeqCst), "翻译器到了终态就该放掉上游，不等包装层被下游放掉");
        assert!(stream.machine.is_finished(), "上游是在翻译器的终态被放掉的");
    }
}
