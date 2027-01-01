//! Adapted from upstream v3.5.1 (33f5e797836ac91d958022e9f4ca53c30d0432ec), Lucas.
//! The original host output observer and replay guard remain authoritative.
//! 只消费插件逐模型声明的文本工具契约，不替换原生工具协议。

mod parser;
mod request;
mod stream;
#[cfg(test)]
mod tests;


pub use request::{Context, Prepared};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::server::config;
use crate::server::errors::GatewayError;

pub(super) const OPEN: &str = "<agent2api_tool_calls>";
pub(super) const CLOSE: &str = "</agent2api_tool_calls>";
pub(super) const MAX_TOOLS: usize = 1024;
pub(super) const MAX_CALLS: usize = 64;
pub(super) const MAX_ARGUMENT_BYTES: usize = 1024 * 1024;
pub(super) const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    protocol: String,
    max_prompt_chars: usize,
}

impl Profile {
    pub fn from_model(model: &Value) -> Option<Self> {
        if crate::server::core::providers::images::model_is_image(model)
            || crate::server::core::providers::embeddings::model_is_embedding(model)
            || crate::server::core::providers::rerank::model_is_rerank(model)
            || crate::server::core::providers::decisions::model_is_decision(model)
        {
            return None;
        }
        let profile: Self = serde_json::from_value(model.get("toolEmulation")?.clone()).ok()?;
        (profile.protocol == "tagged_json_v1"
            && (1024..=1_000_000).contains(&profile.max_prompt_chars))
        .then_some(profile)
    }

    pub fn max_prompt_chars(&self) -> usize {
        self.max_prompt_chars
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestChars {
    pub tool_chars: usize,
    pub prompt_chars: Option<usize>,
}

/// Estimate the normalized tool definitions and prompt sent by web-tool emulation.
pub fn estimate_request_chars(body: &Value) -> Option<RequestChars> {
    request::estimate_chars(body)
}

/// The current handshake owns the contract. Cached model rows cannot grant it.
#[derive(Clone, Default)]
pub(crate) struct DeclaredModels {
    models: Vec<Value>,
}

impl DeclaredModels {
    pub(crate) fn from_defaults(models: &[Value]) -> Self {
        Self {
            models: models.to_vec(),
        }
    }

    pub(crate) fn apply(&self, models: &mut [Value]) {
        for model in models {
            let id = crate::server::core::models::model_id(model);
            let declared = self.models.iter().find(|known| {
                crate::server::core::models::model_id(known).eq_ignore_ascii_case(&id)
            }).filter(|_| !crate::server::core::providers::images::model_is_image(model));
            let Some(fields) = model.as_object_mut() else { continue };
            fields.remove("toolEmulation");
            if fields.get("toolCallingMode").and_then(Value::as_str)
                .is_some_and(|mode| matches!(mode, "emulated" | "disabled")) {
                fields.remove("toolCallingMode");
            }
            if let Some(profile) = declared.and_then(|model| model.get("toolEmulation")) {
                fields.insert("toolEmulation".into(), profile.clone());
            }
        }
    }

    pub(crate) fn prepare(&self, body: &Value) -> Result<Option<Prepared>, GatewayError> {
        prepare(body, &self.models, None)
    }
}

pub fn advertise(model: &mut Value) {
    if Profile::from_model(model).is_none() {
        return;
    }
    let enabled = config::web_tools::enabled();
    let Some(fields) = model.as_object_mut() else {
        return;
    };
    fields.insert("supportsToolCall".into(), json!(enabled));
    fields.insert(
        "toolCallingMode".into(),
        json!(if enabled { "emulated" } else { "disabled" }),
    );
    let sources = fields.entry("capSources").or_insert_with(|| json!({}));
    if !sources.is_object() {
        *sources = json!({});
    }
    sources["supportsToolCall"] = json!("gateway");
}

pub fn prepare(
    body: &Value,
    models: &[Value],
    fallback: Option<&Profile>,
) -> Result<Option<Prepared>, GatewayError> {
    if !config::web_tools::enabled() {
        return Ok(None);
    }
    let wanted = body.get("model").and_then(Value::as_str).unwrap_or("");
    let matched = if wanted.is_empty() {
        models
            .iter()
            .find(|model| model["isDefault"] == true)
            .or_else(|| models.first())
    } else {
        models.iter().find(|model| {
            ["id", "name", "upstreamModel"].iter().any(|key| {
                model
                    .get(*key)
                    .and_then(Value::as_str)
                    .is_some_and(|id| id.eq_ignore_ascii_case(wanted))
            })
        })
    };
    let profile = match matched {
        // 命中已知模型条目时严格以该条目的声明为准（例如生图/向量模型不能误套工具模拟）。
        Some(model) => Profile::from_model(model),
        // 目录尚未刷新或用户点名新模型（如 glm5.4）时，回落到插件默认声明的文本工具模拟契约。
        None => models
            .iter()
            .find(|model| model["isDefault"] == true)
            .and_then(Profile::from_model)
            .or_else(|| models.iter().find_map(Profile::from_model))
            .or_else(|| fallback.cloned()),
    };
    let Some(profile) = profile else {
        return Ok(None);
    };
    request::prepare(body, &profile)
}

pub fn wrap(
    source: futures::stream::BoxStream<'static, Result<bytes::Bytes, std::io::Error>>,
    context: Context,
    telemetry: std::sync::Arc<super::usage::RequestTelemetry>,
    failure: std::sync::Arc<std::sync::Mutex<Option<GatewayError>>>,
) -> futures::stream::BoxStream<'static, Result<bytes::Bytes, std::io::Error>> {
    stream::wrap(source, context, telemetry, failure)
}

pub(super) fn invalid(message: impl Into<String>) -> GatewayError {
    let mut error = GatewayError::bad_request(message).with_code("web_tools_invalid_request");
    error.retry_forbidden = true; // A local request defect must not rotate accounts or channels.
    error
}

pub(super) fn budget_exceeded(message: impl Into<String>) -> GatewayError {
    GatewayError::bad_request(message).with_code("web_tools_budget_exceeded")
}

pub(super) fn unsupported(message: impl Into<String>) -> GatewayError {
    GatewayError::bad_request(message).with_code("web_tools_unsupported")
}

pub(super) fn failed(message: impl Into<String>) -> GatewayError {
    let mut error = GatewayError::with_status(502, message).with_code("web_tools_invalid_response");
    error.retry_forbidden = true;
    error
}
