//! Hermes Agent gateway routes.

use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;

use crate::server::http::raw_json;
use crate::server::ServerState;

/// GET /hermes/v1/models returns the normal permission-filtered catalog with Hermes-safe IDs.
pub async fn list_models(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let scope = if headers.contains_key("x-api-key")
        || headers.contains_key(axum::http::header::AUTHORIZATION)
    {
        match super::model_access::authenticate(&headers, "") {
            Ok(access) => access.scope,
            Err(error) => return error.payload_response(),
        }
    } else {
        None
    };

    let body =
        crate::server::core::providers::catalog::models_response(state.store(), scope.as_ref());
    super::chat::spawn_catalog_refresh(&state);
    raw_json(crate::server::core::hermes_models::hermes_models_view(
        &body,
    ))
}
