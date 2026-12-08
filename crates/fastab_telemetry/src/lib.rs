//! Telemetry reporting is permanently disabled in Fastab.
//!
//! Public entry points are retained as zero-cost no-ops until the crate is
//! removed from the workspace lockfile.

use serde_json::Value;

pub fn init(_endpoint: impl Into<String>, _api_key: impl Into<String>) {}

pub fn is_configured() -> bool {
    false
}

pub fn track(_event: &'static str) {}

pub fn track_with_props(_event: &'static str, _extra_props: Value) {}

#[allow(clippy::unused_async)]
pub async fn track_blocking(_event: &str, _extra_props: Value) {}

#[allow(clippy::unused_async)]
pub async fn flush_queue() {}

pub fn count(_event: &str) {}

#[allow(clippy::unused_async)]
pub async fn maybe_send_daily_heartbeat() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_is_disabled() {
        init("https://example.invalid", "key");
        assert!(!is_configured());
        count("autocomplete_shown");
    }
}
