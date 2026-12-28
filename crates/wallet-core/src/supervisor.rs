//! Restart/backoff policy and UI-facing status for managed backends.
//!
//! Fail-closed model: when a backend cannot be brought up (binary missing,
//! port held by something we did not start, restart limit reached) the status
//! says so with a stable `code`, network access stays blocked, and nothing
//! falls back to clearnet. A user-triggered retry calls `reset_failures`.

use std::future::Future;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::logutil;

/// How aggressively a crashed backend is restarted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestartPolicy {
    /// Failed start attempts tolerated before giving up (fail closed).
    pub max_restarts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self {
            max_restarts: 4,
            base_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(30),
        }
    }
}

impl RestartPolicy {
    /// No waiting between attempts (tests).
    pub fn immediate(max_restarts: u32) -> Self {
        Self {
            max_restarts,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        }
    }
}

/// Tracks consecutive failures and computes exponential backoff.
#[derive(Debug, Clone, Default)]
pub struct RestartTracker {
    policy: RestartPolicy,
    /// Consecutive failures since the last success / reset.
    consecutive: u32,
    /// Failures over the lifetime of this tracker.
    total_failures: u32,
}

impl RestartTracker {
    pub fn new(policy: RestartPolicy) -> Self {
        Self {
            policy,
            consecutive: 0,
            total_failures: 0,
        }
    }

    pub fn policy(&self) -> RestartPolicy {
        self.policy
    }

    pub fn consecutive_failures(&self) -> u32 {
        self.consecutive
    }

    pub fn total_failures(&self) -> u32 {
        self.total_failures
    }

    /// True once more failures than `max_restarts` have happened in a row.
    pub fn exhausted(&self) -> bool {
        self.consecutive > self.policy.max_restarts
    }

    /// Delay before the retry that follows failure number `n` (1-based).
    pub fn delay_for(&self, n: u32) -> Duration {
        if n == 0 {
            return Duration::ZERO;
        }
        let shift = (n - 1).min(20);
        let factor = 1u32 << shift;
        self.policy
            .base_delay
            .saturating_mul(factor)
            .min(self.policy.max_delay)
    }

    /// Record a failed attempt. `Some(delay)` = retry after waiting; `None` =
    /// restart budget exhausted, stay down.
    pub fn record_failure(&mut self) -> Option<Duration> {
        self.consecutive = self.consecutive.saturating_add(1);
        self.total_failures = self.total_failures.saturating_add(1);
        if self.exhausted() {
            None
        } else {
            Some(self.delay_for(self.consecutive))
        }
    }

    pub fn record_success(&mut self) {
        self.consecutive = 0;
    }

    /// User-initiated retry after a fail-closed stop.
    pub fn reset(&mut self) {
        self.consecutive = 0;
    }
}

/// Errors worth retrying (the backend may simply not be ready / crashed).
pub fn is_retryable(e: &Error) -> bool {
    matches!(
        e,
        Error::Process(_) | Error::BackendUnavailable(_) | Error::Http(_)
    )
}

/// After a failed start: decide whether to retry. Returns `true` when the
/// caller should try again (the backoff delay has already been awaited);
/// `false` when the error is permanent or the restart budget is exhausted.
pub async fn backoff_or_give_up(component: &str, tracker: &mut RestartTracker, e: &Error) -> bool {
    if !is_retryable(e) {
        return false;
    }
    match tracker.record_failure() {
        Some(delay) => {
            logutil::event(
                component,
                &format!(
                    "start failed (attempt {}); retrying in {} ms",
                    tracker.consecutive_failures(),
                    delay.as_millis()
                ),
            );
            tokio::time::sleep(delay).await;
            true
        }
        None => {
            logutil::notice(
                component,
                "restart limit reached — staying down (fail-closed)",
            );
            false
        }
    }
}

/// Run `attempt` until it succeeds, the error is permanent, or the restart
/// budget is exhausted (for callers whose attempt does not borrow `self`).
pub async fn start_with_backoff<F, Fut>(
    component: &str,
    tracker: &mut RestartTracker,
    mut attempt: F,
) -> Result<()>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<()>>,
{
    loop {
        match attempt().await {
            Ok(()) => {
                tracker.record_success();
                return Ok(());
            }
            Err(e) => {
                if !backoff_or_give_up(component, tracker, &e).await {
                    return Err(e);
                }
            }
        }
    }
}

/// Coarse lifecycle state for the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentState {
    /// Not running and nothing wrong.
    Stopped,
    /// Process started, not ready yet.
    Starting,
    /// Running and ready (started by this app).
    Running,
    /// Ready, but provided by something this app did not start (system Tor).
    External,
    /// Failed; a retry is pending or will happen on the next network action.
    Backoff,
    /// Failed and staying down until the user retries (fail-closed).
    Failed,
}

impl ComponentState {
    pub fn is_ready(self) -> bool {
        matches!(self, Self::Running | Self::External)
    }
}

/// A stable machine-readable failure plus a safe human message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub code: String,
    pub message: String,
}

/// Map an error from `component` ("tor", "neutrino", "jmwalletd") to a stable code.
pub fn classify_failure(component: &str, e: &Error, exhausted: bool) -> Failure {
    let (suffix, message) = match e {
        Error::BinaryNotFound(_) => (
            "binary_missing",
            "required program is not installed (run the runtime fetch script)".to_string(),
        ),
        Error::PortInUse(p) => (
            "port_in_use",
            format!("local port {p} is held by another program"),
        ),
        Error::TorRequired => (
            "no_tor_proxy",
            "refusing to run without the Tor proxy (fail-closed)".to_string(),
        ),
        _ if exhausted => (
            "restart_limit",
            "stopped after repeated start failures".to_string(),
        ),
        Error::Config(_) => ("config", "invalid backend configuration".to_string()),
        _ => ("start_failed", "failed to start".to_string()),
    };
    Failure {
        code: format!("{component}_{suffix}"),
        message,
    }
}

/// Status of one managed backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentStatus {
    pub name: String,
    pub state: ComponentState,
    /// Short, secret-free description.
    pub detail: String,
    pub failure: Option<Failure>,
    /// Consecutive failed starts right now.
    pub restart_attempts: u32,
    /// Failed starts since the app launched.
    pub total_failures: u32,
}

impl ComponentStatus {
    pub fn new(name: &str, state: ComponentState, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            state,
            detail: detail.into(),
            failure: None,
            restart_attempts: 0,
            total_failures: 0,
        }
    }

    pub fn with_tracker(mut self, t: &RestartTracker) -> Self {
        self.restart_attempts = t.consecutive_failures();
        self.total_failures = t.total_failures();
        self
    }

    pub fn with_failure(mut self, f: Option<Failure>) -> Self {
        self.failure = f;
        self
    }
}

/// Everything the UI needs to explain connectivity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendStatus {
    pub tor: ComponentStatus,
    pub neutrino: ComponentStatus,
    pub jm: ComponentStatus,
    /// Local orderbook_watcher (loopback). Optional in older snapshots via default.
    #[serde(default = "default_orderbook_status")]
    pub orderbook: ComponentStatus,
    pub tor_required: bool,
    /// True only when Tor is verified ready. There is no clearnet mode:
    /// `tor_required=false` never makes networking allowed (audit C9).
    pub network_allowed: bool,
    /// True when networking is blocked *because* Tor is required but unavailable.
    pub fail_closed: bool,
    /// One-line, user-facing explanation.
    pub summary: String,
    /// Managed Tor bootstrap progress (0-100), when known. Lets the Create
    /// screen show live progress during a first start.
    #[serde(default)]
    pub tor_bootstrap_percent: Option<u8>,
    /// Neutrino block-header / compact-filter heights, when the daemon
    /// answers. Lets the Create screen show live first-sync progress.
    #[serde(default)]
    pub neutrino_block_height: Option<u64>,
    #[serde(default)]
    pub neutrino_filter_height: Option<u64>,
    #[serde(default)]
    pub neutrino_synced: Option<bool>,
}

impl BackendStatus {
    pub fn assemble(
        tor: ComponentStatus,
        neutrino: ComponentStatus,
        jm: ComponentStatus,
        tor_required: bool,
    ) -> Self {
        Self::assemble_with_orderbook(tor, neutrino, jm, default_orderbook_status(), tor_required)
    }

    pub fn assemble_with_orderbook(
        tor: ComponentStatus,
        neutrino: ComponentStatus,
        jm: ComponentStatus,
        orderbook: ComponentStatus,
        tor_required: bool,
    ) -> Self {
        let tor_ok = tor.state.is_ready();
        // Fail closed unconditionally: a Tor policy flag must never turn
        // into clearnet permission (matches TorManager::ensure_running).
        let network_allowed = tor_ok;
        let fail_closed = !tor_ok;
        let summary = if fail_closed {
            match &tor.failure {
                Some(f) => format!(
                    "Network blocked (fail-closed): Tor unavailable — {}.",
                    f.message
                ),
                None => "Network blocked (fail-closed): Tor is not running. \
                         It starts automatically when you sync."
                    .to_string(),
            }
        } else if let Some(f) = &neutrino.failure {
            format!("Tor is ready, but the light client is down — {}.", f.message)
        } else if neutrino.state.is_ready() {
            "Connected through Tor; light client ready.".to_string()
        } else {
            "Tor is ready; light client starts on demand.".to_string()
        };
        Self {
            tor,
            neutrino,
            jm,
            orderbook,
            tor_required,
            network_allowed,
            fail_closed,
            summary,
            tor_bootstrap_percent: None,
            neutrino_block_height: None,
            neutrino_filter_height: None,
            neutrino_synced: None,
        }
    }

    /// Guard for every network-using operation (sync, mix, send, maker,
    /// orderbook browse, tip refresh, unfreeze, recent activity): callers
    /// must check this immediately before the operation, not only at
    /// backend start, so a Tor death between start and use fails closed
    /// (audit C9). Pair with `TorManager::require_socks` for a live
    /// handshake recheck at the same moment.
    pub fn require_network_allowed(&self) -> Result<()> {
        if self.network_allowed && !self.fail_closed {
            Ok(())
        } else {
            Err(Error::TorRequired)
        }
    }
}

fn default_orderbook_status() -> ComponentStatus {
    ComponentStatus::new(
        "orderbook",
        ComponentState::Stopped,
        "order book watcher not reported",
    )
}


#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> RestartPolicy {
        RestartPolicy {
            max_restarts: 3,
            base_delay: Duration::from_millis(100),
            max_delay: Duration::from_millis(500),
        }
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let t = RestartTracker::new(policy());
        assert_eq!(t.delay_for(0), Duration::ZERO);
        assert_eq!(t.delay_for(1), Duration::from_millis(100));
        assert_eq!(t.delay_for(2), Duration::from_millis(200));
        assert_eq!(t.delay_for(3), Duration::from_millis(400));
        assert_eq!(t.delay_for(4), Duration::from_millis(500));
        assert_eq!(t.delay_for(60), Duration::from_millis(500), "no shift overflow");
    }

    #[test]
    fn tracker_exhausts_and_resets() {
        let mut t = RestartTracker::new(policy());
        assert_eq!(t.record_failure(), Some(Duration::from_millis(100)));
        assert_eq!(t.record_failure(), Some(Duration::from_millis(200)));
        assert_eq!(t.record_failure(), Some(Duration::from_millis(400)));
        assert!(!t.exhausted());
        assert_eq!(t.record_failure(), None);
        assert!(t.exhausted());
        assert_eq!(t.total_failures(), 4);
        t.reset();
        assert!(!t.exhausted());
        assert_eq!(t.consecutive_failures(), 0);
        assert_eq!(t.total_failures(), 4, "lifetime count survives reset");
        t.record_failure();
        t.record_success();
        assert_eq!(t.consecutive_failures(), 0);
    }

    #[tokio::test]
    async fn start_with_backoff_retries_then_succeeds() {
        let mut t = RestartTracker::new(RestartPolicy::immediate(5));
        let mut calls = 0;
        start_with_backoff("test", &mut t, || {
            calls += 1;
            let n = calls;
            async move {
                if n < 3 {
                    Err(Error::Process("boom".into()))
                } else {
                    Ok(())
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(calls, 3);
        assert_eq!(t.consecutive_failures(), 0);
        assert_eq!(t.total_failures(), 2);
    }

    #[tokio::test]
    async fn start_with_backoff_gives_up_and_skips_permanent_errors() {
        let mut t = RestartTracker::new(RestartPolicy::immediate(2));
        let mut calls = 0;
        let err = start_with_backoff("test", &mut t, || {
            calls += 1;
            async { Err(Error::Process("always".into())) }
        })
        .await
        .unwrap_err();
        assert!(matches!(err, Error::Process(_)));
        assert_eq!(calls, 3, "initial try + 2 restarts");
        assert!(t.exhausted());

        // Permanent errors are not retried and do not burn the budget.
        let mut t = RestartTracker::new(RestartPolicy::immediate(5));
        let mut calls = 0;
        let err = start_with_backoff("test", &mut t, || {
            calls += 1;
            async { Err(Error::BinaryNotFound("x".into())) }
        })
        .await
        .unwrap_err();
        assert!(matches!(err, Error::BinaryNotFound(_)));
        assert_eq!(calls, 1);
        assert_eq!(t.consecutive_failures(), 0);
    }

    #[test]
    fn failure_codes_are_stable() {
        let f = classify_failure("tor", &Error::BinaryNotFound("/x/tor".into()), false);
        assert_eq!(f.code, "tor_binary_missing");
        assert!(!f.message.contains("/x/tor"), "no paths in UI messages");
        assert_eq!(classify_failure("neutrino", &Error::PortInUse(8334), false).code, "neutrino_port_in_use");
        assert_eq!(classify_failure("neutrino", &Error::TorRequired, false).code, "neutrino_no_tor_proxy");
        assert_eq!(classify_failure("tor", &Error::Process("x".into()), true).code, "tor_restart_limit");
        assert_eq!(classify_failure("tor", &Error::Process("x".into()), false).code, "tor_start_failed");
    }

    fn comp(name: &str, state: ComponentState) -> ComponentStatus {
        ComponentStatus::new(name, state, "")
    }

    #[test]
    fn assemble_is_fail_closed_when_tor_down() {
        let s = BackendStatus::assemble(
            comp("tor", ComponentState::Stopped),
            comp("neutrino", ComponentState::Stopped),
            comp("jmwalletd", ComponentState::Stopped),
            true,
        );
        assert!(s.fail_closed && !s.network_allowed);
        assert!(s.summary.contains("fail-closed"));

        let failed = comp("tor", ComponentState::Failed).with_failure(Some(Failure {
            code: "tor_restart_limit".into(),
            message: "stopped after repeated start failures".into(),
        }));
        let s = BackendStatus::assemble(
            failed,
            comp("neutrino", ComponentState::Stopped),
            comp("jmwalletd", ComponentState::Stopped),
            true,
        );
        assert!(s.fail_closed);
        assert!(s.summary.contains("repeated start failures"));
    }

    #[test]
    fn assemble_ready_and_neutrino_down() {
        let ok = BackendStatus::assemble(
            comp("tor", ComponentState::External),
            comp("neutrino", ComponentState::Running),
            comp("jmwalletd", ComponentState::Stopped),
            true,
        );
        assert!(ok.network_allowed && !ok.fail_closed);
        assert!(ok.summary.contains("Connected through Tor"));

        let nf = comp("neutrino", ComponentState::Failed).with_failure(Some(Failure {
            code: "neutrino_port_in_use".into(),
            message: "local port 8334 is held by another program".into(),
        }));
        let s = BackendStatus::assemble(
            comp("tor", ComponentState::Running),
            nf,
            comp("jmwalletd", ComponentState::Stopped),
            true,
        );
        assert!(s.network_allowed && !s.fail_closed);
        assert!(s.summary.contains("light client is down"));

        // Tor not required is still never clearnet permission (C9).
        let off = BackendStatus::assemble(
            comp("tor", ComponentState::Stopped),
            comp("neutrino", ComponentState::Stopped),
            comp("jmwalletd", ComponentState::Stopped),
            false,
        );
        assert!(!off.network_allowed && off.fail_closed);
        assert!(off.require_network_allowed().is_err());
        let on = BackendStatus::assemble(
            comp("tor", ComponentState::Running),
            comp("neutrino", ComponentState::Running),
            comp("jmwalletd", ComponentState::Stopped),
            false,
        );
        assert!(on.require_network_allowed().is_ok());
    }

    #[test]
    fn status_serializes_for_gui() {
        let s = BackendStatus::assemble(
            comp("tor", ComponentState::Backoff),
            comp("neutrino", ComponentState::Stopped),
            comp("jmwalletd", ComponentState::Stopped),
            true,
        );
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["tor"]["state"], "backoff");
        assert_eq!(v["fail_closed"], true);
    }
}
