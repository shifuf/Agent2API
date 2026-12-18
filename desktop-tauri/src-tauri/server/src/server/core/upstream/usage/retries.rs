//! Request-private retry accounting and verified automatic protocol attempts.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use crate::server::errors::GatewayError;
use super::RequestTelemetry;

#[derive(Clone, Debug, Default)]
pub(crate) struct RetryUsage {
    pub(crate) used_count: usize,
    pub(crate) wait_used_ms: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::config::error_policy::ErrorPolicySnapshot;
    use crate::server::core::upstream::RetryBudget;

    #[test]
    fn concurrent_protocol_retries_and_rebuilt_budgets_share_one_allowance() {
        let mut policy = ErrorPolicySnapshot::default();
        policy.settings.resends = 1;
        policy.settings.interval_seconds = 0;
        let policy = Arc::new(policy);
        let telemetry = Arc::new(RequestTelemetry::new());
        let error = GatewayError::with_status(503, "No available channel for model wire");
        telemetry.record_protocol_error("provider", "account", "wire", "chat_completions", &error, true);
        let barrier = Arc::new(std::sync::Barrier::new(16));
        let workers: Vec<_> = (0..16).map(|_| {
            let telemetry = Arc::clone(&telemetry);
            let policy = Arc::clone(&policy);
            let barrier = Arc::clone(&barrier);
            let error = error.clone();
            std::thread::spawn(move || {
                let mut budget = RetryBudget::from_snapshot(policy);
                budget.bind_usage(telemetry.retry_usage());
                barrier.wait();
                telemetry.reserve_protocol_retry("provider", "account", "wire", "responses", &error, &mut budget).is_some()
            })
        }).collect();
        assert_eq!(workers.into_iter().map(|worker| worker.join().unwrap()).filter(|success| *success).count(), 1);
        let mut rebuilt = RetryBudget::from_snapshot(policy);
        rebuilt.bind_usage(telemetry.retry_usage());
        assert_eq!(rebuilt.used(), 1);
        assert_eq!(rebuilt.remaining, 0);
        assert!(!rebuilt.take_recovery(0));
        assert_eq!(telemetry.previous_protocol_error("provider", "account", "wire").unwrap().message, error.message);
        assert!(telemetry.previous_protocol_error("provider", "other-account", "wire").is_none());
    }

    #[test]
    fn ordinary_resends_and_protocol_retries_use_the_same_request_counter() {
        let mut policy = ErrorPolicySnapshot::default();
        policy.settings.resends = 1;
        policy.settings.interval_seconds = 0;
        let policy = Arc::new(policy);
        let telemetry = RequestTelemetry::new();
        let mut ordinary = RetryBudget::from_snapshot(Arc::clone(&policy));
        ordinary.bind_usage(telemetry.retry_usage());
        assert!(ordinary.take_retry(0));
        let mut protocol = RetryBudget::from_snapshot(policy);
        protocol.bind_usage(telemetry.retry_usage());
        let error = GatewayError::with_status(503, "No available channel for model wire");
        assert!(protocol.take_protocol_retry("provider", &error, None).is_none());
        assert_eq!(protocol.used(), 1);
        assert_eq!(protocol.remaining, 0);
    }
}

type ProtocolKey = (String, String, String);

pub(super) struct ProtocolAttempts {
    protocols: HashSet<String>,
    error: GatewayError,
}

pub(super) type ProtocolFailures = HashMap<ProtocolKey, ProtocolAttempts>;

impl RequestTelemetry {
    pub(crate) fn retry_usage(&self) -> Arc<Mutex<RetryUsage>> {
        self.mirror_target().map_or_else(|| Arc::clone(&self.request_retries), |parent| parent.retry_usage())
    }

    pub(crate) fn previous_protocol_error(&self, provider: &str, account: &str, model: &str) -> Option<GatewayError> {
        if let Some(parent) = self.mirror_target() { return parent.previous_protocol_error(provider, account, model); }
        self.protocol_failures.lock().ok()?.get(&(provider.to_string(), account.to_string(), model.to_string()))
            .map(|attempt| attempt.error.clone())
    }

    pub(crate) fn record_protocol_error(&self, provider: &str, account: &str, model: &str, protocol: &str,
        error: &GatewayError, rejected: bool) {
        if let Some(parent) = self.mirror_target() { parent.record_protocol_error(provider, account, model, protocol, error, rejected); return; }
        let Ok(mut failures) = self.protocol_failures.lock() else { return; };
        let key = (provider.to_string(), account.to_string(), model.to_string());
        if rejected {
            let attempt = failures.entry(key).or_insert_with(|| ProtocolAttempts { protocols: HashSet::new(), error: error.clone() });
            attempt.protocols.insert(protocol.to_string());
            attempt.error = error.clone();
        } else if let Some(attempt) = failures.get_mut(&key) {
            attempt.error = error.clone();
        }
    }

    pub(crate) fn reserve_protocol_retry(&self, provider: &str, account: &str, model: &str, protocol: &str,
        error: &GatewayError, budget: &mut crate::server::core::upstream::RetryBudget) -> Option<u64> {
        if let Some(parent) = self.mirror_target() { return parent.reserve_protocol_retry(provider, account, model, protocol, error, budget); }
        let mut failures = self.protocol_failures.lock().ok()?;
        let attempt = failures.get_mut(&(provider.to_string(), account.to_string(), model.to_string()))?;
        if attempt.protocols.contains(protocol) { return None; }
        let delay = budget.take_protocol_retry(provider, error, None)?;
        attempt.protocols.insert(protocol.to_string());
        Some(delay)
    }
}
