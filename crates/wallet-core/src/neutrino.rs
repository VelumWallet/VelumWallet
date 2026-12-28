//! Neutrino backend process management.
//!
//! JoinMarket NG's preferred light-client backend is a local `neutrino-api`
//! process (REST over HTTPS on loopback, typically port 8334) that wraps
//! BIP-157/158 compact block filters. This module starts, health-checks,
//! supervises, and stops that process. The binary is resolved from the runtime tree (dev fetch or installer resources); it is not compiled into this
//! milestone; set `NEUTRINO_API_BINARY` or pass an explicit path.
//!
//! Fail-closed rules:
//! - Never start without `TOR_PROXY` / `--torproxy` (no clearnet P2P).
//! - If the API port is already held by a program this app did not start, we do
//!   **not** adopt it (it may not use Tor) unless `allow_external` is set.
//! - After repeated crashes we stay down until the user retries.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::logutil;
use crate::process::{
    is_loopback_host, kill_pid, listener_ownership, pid_alive, process_cmdline, process_exe_path,
    tcp_listener_pid, tcp_port_open, terminate_pid, validate_loopback_url, ListenerOwnership,
    ManagedProcess, ProcessConfig,
};
use crate::runtime_paths::runtime_data_dir;
use crate::supervisor::{
    backoff_or_give_up, classify_failure, ComponentState, ComponentStatus, Failure, RestartPolicy,
    RestartTracker,
};

/// Default loopback HTTPS port used by `neutrino-api`.
pub const DEFAULT_NEUTRINO_PORT: u16 = 8334;

/// How the GUI / orchestrator should locate and run Neutrino.
#[derive(Clone, Serialize, Deserialize)]
pub struct NeutrinoConfig {
    /// Path to the `neutrino-api` (or compatible) binary.
    pub binary: PathBuf,
    /// Extra CLI args (data-dir, network, listen address, etc.).
    pub args: Vec<String>,
    /// Base URL for health checks, e.g. `https://127.0.0.1:8334`.
    pub health_url: String,
    /// Optional path to TLS cert for health checks (pinning).
    pub tls_cert: Option<PathBuf>,
    /// Optional bearer token for authenticated health checks.
    pub auth_token: Option<String>,
    /// Working directory for the child process.
    pub workdir: Option<PathBuf>,
    /// Environment variables (e.g. TOR_PROXY). Never log secret values.
    pub env: Vec<(String, String)>,
    /// Allow adopting a healthy Neutrino this app did not start. Off by default:
    /// an unknown instance might reach the network without Tor.
    #[serde(default)]
    pub allow_external: bool,
}

impl fmt::Debug for NeutrinoConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NeutrinoConfig")
            .field("binary", &self.binary.file_name())
            .field("args", &format_args!("<{} args>", self.args.len()))
            .field("health_url", &"<loopback>")
            .field(
                "auth_token",
                &self.auth_token.as_ref().map(|_| "<redacted>"),
            )
            .field("env_keys", &self.env.iter().map(|(k, _)| k).collect::<Vec<_>>())
            .field("allow_external", &self.allow_external)
            .finish()
    }
}

impl Default for NeutrinoConfig {
    fn default() -> Self {
        let binary = std::env::var_os("NEUTRINO_API_BINARY")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("neutrinod"));
        Self {
            binary,
            args: vec![],
            health_url: format!("https://127.0.0.1:{DEFAULT_NEUTRINO_PORT}"),
            tls_cert: None,
            auth_token: None,
            workdir: None,
            env: vec![],
            // Never from the environment: adopting a foreign Neutrino is an
            // explicit in-code opt-in only (audit C3/C4).
            allow_external: false,
        }
    }
}

impl NeutrinoConfig {
    /// The configured Tor SOCKS endpoint, only when it is exactly one
    /// valid loopback `host:port` and the arg/env forms agree. Presence
    /// of a key, an empty value, or `--torproxyXYZ` does not count
    /// (audit C8).
    pub fn tor_proxy_addr(&self) -> Option<String> {
        let mut arg_values: Vec<&str> = Vec::new();
        let mut it = self.args.iter();
        while let Some(a) = it.next() {
            if let Some(v) = a.strip_prefix("--torproxy=") {
                arg_values.push(v);
            } else if a == "--torproxy" {
                arg_values.push(it.next().map(String::as_str).unwrap_or(""));
            } else if a.starts_with("--torproxy") {
                return None;
            }
        }
        let env_value = self
            .env
            .iter()
            .find(|(k, _)| k == "TOR_PROXY")
            .map(|(_, v)| v.as_str());
        let candidate = match (arg_values.as_slice(), env_value) {
            ([only], Some(env)) if *only == env => Some(*only),
            ([only], None) => Some(*only),
            ([], Some(env)) => Some(env),
            _ => None,
        }?;
        let (host, port) = candidate.rsplit_once(':')?;
        if !is_loopback_host(host) || port.parse::<u16>().ok().filter(|p| *p != 0).is_none() {
            return None;
        }
        Some(candidate.to_string())
    }

    /// True only for a valid, unambiguous loopback Tor proxy (C8).
    pub fn has_tor_proxy(&self) -> bool {
        self.tor_proxy_addr().is_some()
    }

    /// Configured network name (`mainnet` when absent, neutrinod's default).
    pub fn network(&self) -> String {
        arg_value(&self.args, "--network")
            .unwrap_or("mainnet")
            .to_ascii_lowercase()
    }

    /// Plain-HTTP / no-auth is a debug-build, non-mainnet convenience only.
    /// Release builds and mainnet always require TLS + auth (audit C4).
    fn dev_insecure_allowed(&self) -> bool {
        cfg!(debug_assertions)
            && matches!(self.network().as_str(), "signet" | "testnet" | "regtest")
    }

    /// Enforce fail-closed configuration in place: exact loopback health
    /// URL, valid network, exactly one loopback Tor proxy, clearnet
    /// initial sync forced off, `--no-auth` stripped outside debug
    /// non-mainnet, loopback listen address, no peer/DNS-seed overrides.
    pub fn sanitize(&mut self) -> Result<()> {
        validate_loopback_url(&self.health_url)?;
        let network = self.network();
        if !matches!(
            network.as_str(),
            "mainnet" | "bitcoin" | "signet" | "testnet" | "regtest"
        ) {
            return Err(Error::Config("unknown Neutrino network".into()));
        }
        let Some(tor_proxy) = self.tor_proxy_addr() else {
            return Err(Error::TorRequired);
        };
        let dev_insecure = self.dev_insecure_allowed();
        let port = self.port();
        let mut args: Vec<String> = Vec::with_capacity(self.args.len() + 2);
        let mut saw_listen = false;
        let mut it = self.args.iter().peekable();
        while let Some(a) = it.next() {
            if a == "--no-auth" || a.starts_with("--no-auth=") {
                if dev_insecure {
                    args.push("--no-auth".into());
                }
                continue;
            }
            if a.starts_with("--clearnet-initial-sync") {
                continue; // re-added as =false below (audit C1)
            }
            if a.starts_with("--torproxy") {
                if a == "--torproxy" {
                    let _ = it.next();
                }
                continue; // re-added once, exactly, below
            }
            if a.starts_with("--listen") {
                let value = if a == "--listen" {
                    it.next().cloned().unwrap_or_default()
                } else {
                    a.trim_start_matches("--listen=").to_string()
                };
                if value != format!("127.0.0.1:{port}") {
                    return Err(Error::Config(
                        "Neutrino listen address must be exact loopback on the health port"
                            .into(),
                    ));
                }
                saw_listen = true;
                args.push(format!("--listen={value}"));
                continue;
            }
            if [
                "--peer",
                "--connect",
                "--addpeer",
                "--dnsseed",
                "--seednode",
                "--externalip",
                "--proxy",
                "--onion",
            ]
            .iter()
            .any(|bad| a == bad || a.starts_with(&format!("{bad}=")))
            {
                return Err(Error::Config(
                    "Neutrino peer/proxy override args are not allowed".into(),
                ));
            }
            args.push(a.clone());
        }
        if !saw_listen {
            args.push(format!("--listen=127.0.0.1:{port}"));
        }
        args.push(format!("--torproxy={tor_proxy}"));
        args.push("--clearnet-initial-sync=false".into());
        self.args = args;
        // Environment: TOR_PROXY exactly the managed endpoint; no proxy or
        // no-auth overrides smuggled through env.
        self.env.retain(|(k, _)| {
            !k.to_ascii_uppercase().ends_with("_PROXY") && k != "NEUTRINO_NO_AUTH"
        });
        self.env.push(("TOR_PROXY".into(), tor_proxy));
        if !dev_insecure && self.health_url.starts_with("http://") {
            self.health_url = format!("https://{}", &self.health_url["http://".len()..]);
        }
        Ok(())
    }

    fn datadir(&self) -> Option<PathBuf> {
        arg_value(&self.args, "--datadir").map(PathBuf::from)
    }

    /// Auth token from config or the daemon's `auth_token` file in its
    /// data dir (written by neutrinod when auth is on).
    pub fn discovered_auth_token(&self) -> Option<String> {
        if let Some(token) = &self.auth_token {
            if !token.trim().is_empty() {
                return Some(token.clone());
            }
        }
        let path = self.datadir()?.join("auth_token");
        let token = std::fs::read_to_string(path).ok()?;
        let token = token.trim().to_string();
        (!token.is_empty()).then_some(token)
    }

    /// Pinned TLS cert path from config or `tls.cert` in the data dir.
    pub fn discovered_tls_cert(&self) -> Option<PathBuf> {
        if let Some(cert) = &self.tls_cert {
            if cert.is_file() {
                return Some(cert.clone());
            }
        }
        let path = self.datadir()?.join("tls.cert");
        path.is_file().then_some(path)
    }

    /// Loopback port from `health_url` (falls back to the default).
    pub fn port(&self) -> u16 {
        url::Url::parse(&self.health_url)
            .ok()
            .and_then(|u| u.port_or_known_default())
            .unwrap_or(DEFAULT_NEUTRINO_PORT)
    }
}

/// Lifecycle wrapper around a Neutrino backend child process.
pub struct NeutrinoBackend {
    process: Option<ManagedProcess>,
    config: NeutrinoConfig,
    tracker: RestartTracker,
    startup_timeout: Duration,
    failure: Option<Failure>,
    external: bool,
    /// PID of our own `neutrinod` left over from an earlier run of this app
    /// (for example after the GUI was closed without its shutdown handler, or
    /// after a crash). Adopted only when the listener's executable is this
    /// app's Neutrino binary and its data dir / network / listen / Tor proxy
    /// match the current configuration. Stopped like our own child.
    adopted_pid: Option<u32>,
    /// Tor SOCKS endpoint (host:port) and network the running (or adopted)
    /// neutrinod was started with.
    started_socks: Option<String>,
    started_network: Option<String>,
}

impl NeutrinoBackend {
    pub fn new(config: NeutrinoConfig) -> Self {
        Self {
            process: None,
            config,
            tracker: RestartTracker::new(RestartPolicy::default()),
            startup_timeout: Duration::from_secs(90),
            failure: None,
            external: false,
            adopted_pid: None,
            started_socks: None,
            started_network: None,
        }
    }

    pub fn with_restart_policy(mut self, policy: RestartPolicy) -> Self {
        self.tracker = RestartTracker::new(policy);
        self
    }

    pub fn with_startup_timeout(mut self, timeout: Duration) -> Self {
        self.startup_timeout = timeout;
        self
    }

    pub fn config(&self) -> &NeutrinoConfig {
        &self.config
    }

    /// Replace config (e.g. after injecting TOR_PROXY). Keeps restart history.
    pub fn set_config(&mut self, config: NeutrinoConfig) {
        self.config = config;
    }

    /// Forget past failures so the next network action may try again.
    pub fn reset_failures(&mut self) {
        self.tracker.reset();
        self.failure = None;
    }

    /// Start the backend if not already running (single attempt, no waiting).
    pub async fn start(&mut self) -> Result<()> {
        if let Some(proc) = self.process.as_mut() {
            if proc.is_running().await {
                return Ok(());
            }
        }
        if self.adopted_alive() {
            return Ok(());
        }
        self.config.sanitize()?;
        if tcp_port_open("127.0.0.1", self.config.port()) {
            // Never spawn into a squatted port and then probe the squatter.
            return Err(Error::PortInUse(self.config.port()));
        }
        if !self.config.has_tor_proxy() {
            logutil::notice(
                "neutrino",
                "refusing start without TOR_PROXY/--torproxy (fail-closed)",
            );
            return Err(Error::TorRequired);
        }
        let data = runtime_data_dir().join("neutrino");
        let proc_cfg = ProcessConfig {
            binary: self.config.binary.clone(),
            args: self.config.args.clone(),
            workdir: self.config.workdir.clone(),
            env: self.config.env.clone(),
            log_dir: Some(data.join("proc-logs")),
            pid_file: Some(data.join("neutrino.pid")),
        };
        logutil::event("neutrino", "starting neutrinod with Tor proxy required");
        let proc = ManagedProcess::spawn("neutrino", proc_cfg).await?;
        self.process = Some(proc);
        self.external = false;
        self.record_started_endpoint();
        Ok(())
    }

    /// Make sure a healthy, Tor-proxied Neutrino is available.
    ///
    /// Reuses our own running process; refuses a foreign listener on the API
    /// port (fail-closed) unless `allow_external`; otherwise starts Neutrino,
    /// restarting with exponential backoff if it crashes during startup.
    pub async fn ensure_running(&mut self, timeout: Duration) -> Result<()> {
        self.startup_timeout = timeout;
        // Fail closed on bad config before touching any listener. A config
        // without a Tor proxy keeps the historical TorRequired error.
        if let Err(e) = self.config.sanitize() {
            self.failure = Some(classify_failure("neutrino", &e, false));
            return Err(e);
        }
        let mut ours = match self.process.as_mut() {
            Some(p) => p.is_running().await,
            None => false,
        } || self.adopted_alive();
        if ours && self.health_ok().await {
            logutil::event("neutrino", "already healthy");
            return Ok(());
        }
        if !ours && tcp_port_open("127.0.0.1", self.config.port()) {
            if self.config.allow_external && self.health_ok().await {
                logutil::notice("neutrino", "adopting external Neutrino (allow_external)");
                self.external = true;
                self.failure = None;
                return Ok(());
            }
            // The listener may be this app's own neutrinod that an earlier
            // run (or an earlier backend instance) left behind. Only a
            // listener we can prove is ours is adopted or stopped; anything
            // else is still refused (fail-closed).
            match self.reclaim_own_leftover().await {
                LeftoverOutcome::Adopted => {
                    if self.health_ok().await {
                        self.failure = None;
                        return Ok(());
                    }
                    ours = true;
                }
                LeftoverOutcome::Stopped | LeftoverOutcome::NotOurs => {}
            }
            if !ours && tcp_port_open("127.0.0.1", self.config.port()) {
                let e = Error::PortInUse(self.config.port());
                self.failure = Some(classify_failure("neutrino", &e, false));
                logutil::notice("neutrino", "API port held by another program — fail-closed");
                return Err(e);
            }
        }
        if !self.config.has_tor_proxy() {
            let e = Error::TorRequired;
            self.failure = Some(classify_failure("neutrino", &e, false));
            return Err(e);
        }
        if self.tracker.exhausted() {
            let e = Error::BackendUnavailable("Neutrino restart limit reached".into());
            self.failure = Some(classify_failure("neutrino", &e, true));
            return Err(e);
        }
        let result = loop {
            match self.start_and_wait_healthy_once().await {
                Ok(()) => {
                    self.tracker.record_success();
                    break Ok(());
                }
                Err(e) => {
                    if !backoff_or_give_up("neutrino", &mut self.tracker, &e).await {
                        break Err(e);
                    }
                }
            }
        };
        match result {
            Ok(()) => {
                self.failure = None;
                // Surface the daemon-issued token/cert so the orchestrator
                // can build an authenticated, pinned API client (C4).
                if self.config.auth_token.is_none() {
                    self.config.auth_token = self.config.discovered_auth_token();
                }
                if self.config.tls_cert.is_none() {
                    self.config.tls_cert = self.config.discovered_tls_cert();
                }
                logutil::event("neutrino", "health probe succeeded");
                Ok(())
            }
            Err(e) => {
                self.failure = Some(classify_failure("neutrino", &e, self.tracker.exhausted()));
                logutil::notice("neutrino", "could not start — fail-closed");
                Err(e)
            }
        }
    }

    /// One attempt: spawn, then wait for health or an early exit.
    async fn start_and_wait_healthy_once(&mut self) -> Result<()> {
        self.start().await?;
        let started = tokio::time::Instant::now();
        loop {
            let alive = match self.process.as_mut() {
                Some(p) => p.is_running().await,
                None => false,
            };
            if !alive && self.adopted_pid.is_none() {
                self.process = None;
                return Err(Error::Process("neutrino exited during startup".into()));
            }
            if self.health_ok().await {
                let pid = self
                    .process
                    .as_ref()
                    .and_then(|p| p.id())
                    .or(self.adopted_pid);
                if listener_ownership(self.config.port(), pid) == ListenerOwnership::Foreign {
                    if let Some(mut p) = self.process.take() {
                        let _ = p.stop(Duration::from_secs(3)).await;
                    }
                    return Err(Error::PortInUse(self.config.port()));
                }
                return Ok(());
            }
            if started.elapsed() > self.startup_timeout {
                if let Some(mut p) = self.process.take() {
                    let _ = p.stop(Duration::from_secs(3)).await;
                }
                logutil::notice("neutrino", "health probe timed out");
                return Err(Error::BackendUnavailable(
                    "Neutrino did not become healthy in time".into(),
                ));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Start and wait until a health probe succeeds (or timeout). Single attempt.
    pub async fn start_and_wait_healthy(&mut self, timeout: Duration) -> Result<()> {
        self.startup_timeout = timeout;
        self.start_and_wait_healthy_once().await
    }

    /// Best-effort HTTP(S) health probe. Returns false on any failure.
    pub async fn health_ok(&self) -> bool {
        match self.health().await {
            Ok(status) => status.healthy,
            Err(_) => false,
        }
    }

    /// Structured health check against the local Neutrino API.
    ///
    /// Exact-loopback URL, no redirects, no invalid certificates: HTTPS
    /// requires the daemon's pinned `tls.cert`; plain HTTP is accepted
    /// only in debug builds on non-mainnet networks (audit C4/C5).
    pub async fn health(&self) -> Result<NeutrinoHealth> {
        let url = validate_loopback_url(&self.config.health_url)?;
        if url.scheme() == "http" && !self.config.dev_insecure_allowed() {
            return Err(Error::Config(
                "Neutrino health URL must be HTTPS outside debug non-mainnet".into(),
            ));
        }
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(3))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none());
        if url.scheme() == "https" {
            let Some(cert_path) = self.config.discovered_tls_cert() else {
                return Err(Error::Config(
                    "Neutrino TLS certificate not found for pinning; refusing unverified HTTPS"
                        .into(),
                ));
            };
            let pem = std::fs::read(&cert_path).map_err(Error::Io)?;
            let cert = reqwest::Certificate::from_pem(&pem)
                .map_err(|_| Error::Config("invalid Neutrino TLS certificate".into()))?;
            builder = builder
                .tls_built_in_root_certs(false)
                .add_root_certificate(cert);
        }
        let client = builder
            .build()
            .map_err(|_| Error::Http("failed to build Neutrino health client".into()))?;
        let base = self.config.health_url.trim_end_matches('/');
        let status_url = if base.ends_with("/v1/status") {
            base.to_string()
        } else {
            format!("{base}/v1/status")
        };
        let mut req = client.get(&status_url);
        let token = self.config.discovered_auth_token();
        if let Some(token) = &token {
            req = req.bearer_auth(token);
        }
        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                Ok(NeutrinoHealth {
                    // 401 is not healthy: with a token it means the token
                    // is wrong; without one the daemon is not yet usable.
                    healthy: status.is_success(),
                    http_status: Some(status.as_u16()),
                    detail: format!("reachable at {}", self.redacted_url()),
                })
            }
            Err(_) => {
                if self.process.as_ref().and_then(|p| p.id()).is_some() {
                    Ok(NeutrinoHealth {
                        healthy: false,
                        http_status: None,
                        detail: "process started but not ready".into(),
                    })
                } else {
                    Err(Error::Http("neutrino health request failed".into()))
                }
            }
        }
    }

    /// Stop the child process if we started it.
    fn record_started_endpoint(&mut self) {
        self.started_socks = self.config.tor_proxy_addr();
        self.started_network = Some(self.config.network());
    }

    /// Tor SOCKS endpoint the running neutrinod was started with.
    pub fn started_socks(&self) -> Option<&str> {
        self.started_socks.as_deref()
    }

    /// Network the running neutrinod was started with.
    pub fn started_network(&self) -> Option<&str> {
        self.started_network.as_deref()
    }

    pub async fn stop(&mut self) -> Result<()> {
        self.external = false;
        self.started_socks = None;
        self.started_network = None;
        if let Some(mut proc) = self.process.take() {
            logutil::event("neutrino", "stopping");
            proc.stop(Duration::from_secs(5)).await?;
        }
        if let Some(pid) = self.adopted_pid.take() {
            if self.pid_is_own_binary(pid) {
                logutil::event("neutrino", "stopping adopted neutrinod left over from an earlier run");
                stop_pid_and_wait(pid, Duration::from_secs(5)).await;
            }
        }
        Ok(())
    }

    pub async fn is_running(&mut self) -> bool {
        let child = match self.process.as_mut() {
            Some(p) => p.is_running().await,
            None => false,
        };
        child || self.adopted_alive()
    }

    fn adopted_alive(&mut self) -> bool {
        match self.adopted_pid {
            Some(pid) if pid_alive(pid) && self.pid_is_own_binary(pid) => true,
            Some(_) => {
                self.adopted_pid = None;
                false
            }
            None => false,
        }
    }

    /// True when `pid` runs the same executable as this backend's Neutrino binary.
    fn pid_is_own_binary(&self, pid: u32) -> bool {
        let Some(exe) = process_exe_path(pid) else {
            return false;
        };
        same_executable(&exe, &self.config.binary)
    }

    /// True when the loopback listener on our API port is this app's own
    /// neutrinod started with the current configuration. Read-only.
    fn own_leftover_matches(&self) -> bool {
        let Some(pid) = tcp_listener_pid(self.config.port()) else {
            return false;
        };
        self.pid_is_own_binary(pid)
            && leftover_matches_config(&process_cmdline(pid).unwrap_or_default(), &self.config)
    }

    /// Handle a loopback listener on our API port that this backend instance
    /// does not own.
    ///
    /// - Listener is this app's own `neutrinod` with the same data dir,
    ///   network, listen address and a Tor proxy: adopt it.
    /// - Listener is this app's own `neutrinod` but configured differently
    ///   (other network / data dir), or without a Tor proxy: stop it so a
    ///   correctly configured one can start.
    /// - Anything we cannot prove is ours: leave it alone (caller refuses).
    async fn reclaim_own_leftover(&mut self) -> LeftoverOutcome {
        let port = self.config.port();
        let Some(pid) = tcp_listener_pid(port) else {
            return LeftoverOutcome::NotOurs;
        };
        if !self.pid_is_own_binary(pid) {
            return LeftoverOutcome::NotOurs;
        }
        let cmdline = process_cmdline(pid).unwrap_or_default();
        if leftover_matches_config(&cmdline, &self.config) {
            logutil::notice(
                "neutrino",
                "adopting this app's own neutrinod left running from an earlier run",
            );
            self.adopted_pid = Some(pid);
            self.external = false;
            self.record_started_endpoint();
            return LeftoverOutcome::Adopted;
        }
        logutil::notice(
            "neutrino",
            "stopping this app's own leftover neutrinod with a different configuration",
        );
        stop_pid_and_wait(pid, Duration::from_secs(5)).await;
        for _ in 0..50 {
            if !tcp_port_open("127.0.0.1", port) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        LeftoverOutcome::Stopped
    }

    /// UI-facing status (no secrets, loopback only).
    pub async fn status(&mut self) -> ComponentStatus {
        let mut ours = self.is_running().await;
        let mut healthy = self.health_ok().await;
        if !ours && healthy && self.adopted_pid.is_none() && !self.external {
            // Status only observes: adopt a matching leftover of our own so it
            // is reported as ready, but never stop anything from here.
            if self.own_leftover_matches() {
                if let Some(pid) = tcp_listener_pid(self.config.port()) {
                    self.adopted_pid = Some(pid);
                    self.record_started_endpoint();
                    ours = self.adopted_alive();
                    healthy = self.health_ok().await;
                }
            }
        }
        let base = if healthy && ours {
            ComponentStatus::new("neutrino", ComponentState::Running, "light client ready")
        } else if healthy && self.external {
            ComponentStatus::new(
                "neutrino",
                ComponentState::External,
                "light client reachable (not started by this app)",
            )
        } else if ours {
            ComponentStatus::new("neutrino", ComponentState::Starting, "starting")
        } else if self.failure.is_some() && self.tracker.exhausted()
            || matches!(&self.failure, Some(f) if f.code.ends_with("port_in_use") || f.code.ends_with("no_tor_proxy") || f.code.ends_with("binary_missing"))
        {
            ComponentStatus::new(
                "neutrino",
                ComponentState::Failed,
                "stopped; will not restart until retried",
            )
        } else if self.tracker.consecutive_failures() > 0 {
            ComponentStatus::new("neutrino", ComponentState::Backoff, "last start failed; will retry")
        } else {
            ComponentStatus::new(
                "neutrino",
                ComponentState::Stopped,
                "not running (starts when needed)",
            )
        };
        let failure = if base.state.is_ready() { None } else { self.failure.clone() };
        base.with_tracker(&self.tracker).with_failure(failure)
    }

    fn redacted_url(&self) -> String {
        // Avoid embedding host details beyond loopback label in logs/UI.
        format!("loopback:{}", self.config.port())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LeftoverOutcome {
    Adopted,
    Stopped,
    NotOurs,
}

fn normalize_exe(p: &std::path::Path) -> PathBuf {
    let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = canon.to_string_lossy().to_string();
    // Linux appends " (deleted)" when the binary was replaced on disk.
    PathBuf::from(s.trim_end_matches(" (deleted)").to_string())
}

/// Same file on disk. `neutrino-api` is a packaged alias of `neutrinod`, so a
/// listener whose executable is the sibling alias also counts as ours.
fn same_executable(exe: &std::path::Path, binary: &std::path::Path) -> bool {
    if !binary.is_absolute() && binary.parent().map(|p| p.as_os_str().is_empty()).unwrap_or(true) {
        // Bare name resolved through PATH: cannot prove ownership by path.
        if std::fs::canonicalize(binary).is_err() {
            return false;
        }
    }
    let exe_n = normalize_exe(exe);
    let bin_n = normalize_exe(binary);
    let eq = |a: &std::path::Path, b: &std::path::Path| {
        if cfg!(windows) {
            a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
        } else {
            a == b
        }
    };
    if eq(&exe_n, &bin_n) {
        return true;
    }
    let stem_ok = |p: &std::path::Path| {
        p.file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .map(|s| s == "neutrinod" || s == "neutrino-api")
            .unwrap_or(false)
    };
    stem_ok(&exe_n) && stem_ok(&bin_n) && exe_n.parent().is_some() && exe_n.parent() == bin_n.parent()
}

fn arg_value<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    let prefix = format!("{key}=");
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if let Some(v) = a.strip_prefix(&prefix) {
            return Some(v);
        }
        if a == key {
            return it.next().map(String::as_str);
        }
    }
    None
}

/// Whether a leftover neutrinod was started with this configuration: same
/// listen address, data dir and network, exactly our Tor proxy, clearnet
/// initial sync off, auth on (outside debug non-mainnet), and no peer
/// overrides. Anything else is stopped (if provably ours) or refused.
fn leftover_matches_config(cmdline: &[String], config: &NeutrinoConfig) -> bool {
    if cmdline.is_empty() {
        return false;
    }
    let want_listen = format!("127.0.0.1:{}", config.port());
    match arg_value(cmdline, "--listen") {
        Some(l) if l == want_listen => {}
        _ => return false,
    }
    // Exactly our managed Tor endpoint, not any non-empty proxy (C8).
    let Some(want_proxy) = config.tor_proxy_addr() else {
        return false;
    };
    let proxies: Vec<&str> = cmdline
        .iter()
        .filter_map(|a| a.strip_prefix("--torproxy="))
        .collect();
    if proxies != vec![want_proxy.as_str()] {
        return false;
    }
    for a in cmdline {
        if a == "--no-auth" || a.starts_with("--no-auth=") {
            if !config.dev_insecure_allowed() {
                return false;
            }
        }
        if let Some(v) = a.strip_prefix("--clearnet-initial-sync=") {
            if !matches!(v, "false" | "0" | "no") {
                return false;
            }
        } else if a == "--clearnet-initial-sync" {
            return false;
        }
        if let Some(v) = a.strip_prefix("--auto-sync-watched=") {
            if matches!(v, "true" | "1" | "yes") {
                return false;
            }
        }
        if [
            "--peer",
            "--connect",
            "--addpeer",
            "--dnsseed",
            "--seednode",
            "--externalip",
            "--proxy",
            "--onion",
        ]
        .iter()
        .any(|bad| a == bad || a.starts_with(&format!("{bad}=")))
        {
            return false;
        }
    }
    if let Some(dir) = config
        .args
        .iter()
        .find_map(|a| a.strip_prefix("--datadir="))
    {
        match arg_value(cmdline, "--datadir") {
            Some(d) if same_path(d, dir) => {}
            _ => return false,
        }
    }
    if let Some(net) = config
        .args
        .iter()
        .find_map(|a| a.strip_prefix("--network="))
    {
        // neutrinod defaults to mainnet when --network is absent.
        let theirs = arg_value(cmdline, "--network").unwrap_or("mainnet");
        if theirs != net {
            return false;
        }
    }
    true
}

fn same_path(a: &str, b: &str) -> bool {
    let na = normalize_exe(std::path::Path::new(a));
    let nb = normalize_exe(std::path::Path::new(b));
    if cfg!(windows) {
        na.to_string_lossy().eq_ignore_ascii_case(&nb.to_string_lossy())
    } else {
        na == nb
    }
}

async fn stop_pid_and_wait(pid: u32, timeout: Duration) {
    terminate_pid(pid);
    let start = tokio::time::Instant::now();
    while pid_alive(pid) {
        if start.elapsed() > timeout {
            kill_pid(pid);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    for _ in 0..30 {
        if !pid_alive(pid) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Health snapshot for the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeutrinoHealth {
    pub healthy: bool,
    pub http_status: Option<u16>,
    pub detail: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_loopback() {
        let cfg = NeutrinoConfig::default();
        assert!(cfg.health_url.contains("127.0.0.1"));
        assert!(!cfg.has_tor_proxy());
        assert_eq!(cfg.port(), DEFAULT_NEUTRINO_PORT);
    }

    fn cfg(binary: &str, port: u16, tor: bool) -> NeutrinoConfig {
        NeutrinoConfig {
            binary: PathBuf::from(binary),
            args: if tor {
                vec!["--torproxy=127.0.0.1:9050".into(), "--network=signet".into()]
            } else {
                vec!["--network=signet".into()]
            },
            health_url: format!("http://127.0.0.1:{port}"),
            tls_cert: None,
            auth_token: None,
            workdir: None,
            env: if tor { vec![("TOR_PROXY".into(), "127.0.0.1:9050".into())] } else { vec![] },
            allow_external: false,
        }
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn backend(c: NeutrinoConfig) -> NeutrinoBackend {
        NeutrinoBackend::new(c).with_restart_policy(RestartPolicy::immediate(2))
    }

    #[test]
    fn port_is_parsed_from_url() {
        assert_eq!(cfg("x", 9911, true).port(), 9911);
        let mut c = cfg("x", 1, true);
        c.health_url = "https://127.0.0.1".into();
        assert_eq!(c.port(), 443);
        c.health_url = "garbage".into();
        assert_eq!(c.port(), DEFAULT_NEUTRINO_PORT);
    }

    #[test]
    fn debug_never_prints_token_or_env_values() {
        let mut c = cfg("/opt/x/neutrinod", 8334, true);
        c.auth_token = Some("SECRET-TOKEN-123".into());
        c.env.push(("NEUTRINO_AUTH".into(), "SECRET-ENV".into()));
        c.args.push("--auth=SECRET-ARG".into());
        let shown = format!("{c:?}");
        for s in ["SECRET-TOKEN-123", "SECRET-ENV", "SECRET-ARG", "/opt/x", "9050"] {
            assert!(!shown.contains(s), "leaked {s}");
        }
        assert!(shown.contains("<redacted>"));
    }

    #[test]
    fn has_tor_proxy_requires_exact_valid_loopback_endpoint() {
        let mut c = NeutrinoConfig::default();
        assert!(!c.has_tor_proxy());
        c.env.push(("TOR_PROXY".into(), "127.0.0.1:9050".into()));
        assert!(c.has_tor_proxy());
        // Empty, lookalike, remote, and mismatched values never count (C8).
        for bad in ["", "127.0.0.1", "1.2.3.4:1080", "localhost:9050", "127.0.0.1:0"] {
            let mut c = NeutrinoConfig::default();
            c.env.push(("TOR_PROXY".into(), bad.into()));
            assert!(!c.has_tor_proxy(), "accepted TOR_PROXY={bad:?}");
            let mut c2 = NeutrinoConfig::default();
            c2.args.push(format!("--torproxy={bad}"));
            assert!(!c2.has_tor_proxy(), "accepted --torproxy={bad:?}");
        }
        let mut c3 = NeutrinoConfig::default();
        c3.args.push("--torproxyXYZ".into());
        assert!(!c3.has_tor_proxy());
        let mut c4 = NeutrinoConfig::default();
        c4.args.push("--torproxy=127.0.0.1:9050".into());
        c4.env.push(("TOR_PROXY".into(), "127.0.0.1:9999".into()));
        assert!(!c4.has_tor_proxy(), "arg/env mismatch must refuse");
    }

    #[test]
    fn sanitize_forces_clearnet_off_and_auth_on_for_mainnet() {
        let mut c = cfg("/opt/neutrinod", 8334, true);
        c.args.retain(|a| !a.starts_with("--network"));
        c.args.push("--network=mainnet".into());
        c.args.push("--no-auth".into());
        c.args.push("--clearnet-initial-sync=true".into());
        c.env.push(("NEUTRINO_NO_AUTH".into(), "1".into()));
        c.env.push(("HTTPS_PROXY".into(), "http://127.0.0.1:9999".into()));
        c.sanitize().unwrap();
        assert!(!c.args.iter().any(|a| a == "--no-auth"));
        assert!(c.args.iter().any(|a| a == "--clearnet-initial-sync=false"));
        assert!(!c.args.iter().any(|a| a.contains("clearnet-initial-sync=true")));
        assert_eq!(
            c.args.iter().filter(|a| a.starts_with("--torproxy=")).count(),
            1
        );
        assert!(c.health_url.starts_with("https://"), "{}", c.health_url);
        assert!(!c.env.iter().any(|(k, _)| k == "NEUTRINO_NO_AUTH" || k == "HTTPS_PROXY"));
        assert!(c
            .env
            .iter()
            .any(|(k, v)| k == "TOR_PROXY" && v == "127.0.0.1:9050"));
    }

    #[test]
    fn sanitize_rejects_peer_overrides_and_bad_network() {
        let mut c = cfg("/opt/neutrinod", 8334, true);
        c.args.push("--peer=1.2.3.4:8333".into());
        assert!(c.sanitize().is_err());
        let mut c = cfg("/opt/neutrinod", 8334, true);
        c.args.retain(|a| !a.starts_with("--network"));
        c.args.push("--network=signet\"\n[tor]".into());
        assert!(c.sanitize().is_err());
    }

    #[test]
    fn leftover_with_clearnet_or_wrong_proxy_is_not_adopted() {
        let mut c = cfg("/opt/neutrinod", 8334, true);
        c.args.push("--listen=127.0.0.1:8334".into());
        c.sanitize().unwrap();
        let good: Vec<String> = vec![
            "neutrinod".into(),
            "--listen=127.0.0.1:8334".into(),
            "--network=signet".into(),
            "--torproxy=127.0.0.1:9050".into(),
            "--clearnet-initial-sync=false".into(),
        ];
        assert!(leftover_matches_config(&good, &c));
        for bad_arg in [
            "--clearnet-initial-sync=true",
            "--torproxy=1.2.3.4:1080",
            "--peer=1.2.3.4:8333",
        ] {
            let mut bad = good.clone();
            bad.push(bad_arg.into());
            // Wrong-proxy case replaces rather than duplicates:
            if bad_arg.starts_with("--torproxy") {
                bad.retain(|a| !a.starts_with("--torproxy") || a == bad_arg);
            }
            assert!(
                !leftover_matches_config(&bad, &c),
                "adopted leftover with {bad_arg}"
            );
        }
    }

    #[tokio::test]
    async fn start_without_tor_proxy_fails_closed() {
        let mut b = backend(cfg("/nonexistent/neutrino-api", free_port(), false));
        assert!(matches!(b.start().await, Err(Error::TorRequired)));
        let err = b.ensure_running(Duration::from_secs(1)).await.unwrap_err();
        assert!(matches!(err, Error::TorRequired));
        let st = b.status().await;
        assert_eq!(st.state, ComponentState::Failed);
        assert_eq!(st.failure.unwrap().code, "neutrino_no_tor_proxy");
    }

    #[tokio::test]
    async fn start_without_binary_errors_when_tor_set() {
        let mut b = backend(cfg("/nonexistent/neutrino-api", free_port(), true));
        assert!(b.start().await.is_err());
        let err = b.ensure_running(Duration::from_secs(1)).await.unwrap_err();
        assert!(matches!(err, Error::BinaryNotFound(_)));
        let st = b.status().await;
        assert_eq!(st.failure.unwrap().code, "neutrino_binary_missing");
    }

    #[tokio::test]
    async fn foreign_listener_on_api_port_is_refused() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut b = backend(cfg("/nonexistent/neutrino-api", port, true));
        let err = b.ensure_running(Duration::from_secs(1)).await.unwrap_err();
        assert!(matches!(err, Error::PortInUse(p) if p == port));
        let st = b.status().await;
        assert_eq!(st.state, ComponentState::Failed);
        assert_eq!(st.failure.as_ref().unwrap().code, "neutrino_port_in_use");
        // The failure message must not leak paths.
        assert!(!st.failure.unwrap().message.contains("/nonexistent"));
        drop(listener);
    }



    #[cfg(unix)]
    mod fake_neutrino {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        /// Stand-in `neutrinod` serving `GET /v1/status` on `port`.
        fn script(dir: &std::path::Path, port: u16, fail_first: bool) -> PathBuf {
            let marker = dir.join("first-run-done");
            let guard = if fail_first {
                format!("if [ ! -f '{}' ]; then touch '{}'; exit 1; fi\n", marker.display(), marker.display())
            } else {
                String::new()
            };
            let py = format!(
                "from http.server import BaseHTTPRequestHandler, HTTPServer\n\
                 class H(BaseHTTPRequestHandler):\n\
                 \x20   def do_GET(self):\n\
                 \x20       self.send_response(200)\n\
                 \x20       self.send_header('Content-Length', '2')\n\
                 \x20       self.end_headers()\n\
                 \x20       self.wfile.write(b'{{}}')\n\
                 \x20   def log_message(self, *a):\n\
                 \x20       pass\n\
                 HTTPServer(('127.0.0.1', {port}), H).serve_forever()\n"
            );
            let py_path = dir.join("fake_neutrino.py");
            std::fs::write(&py_path, py).unwrap();
            let body = format!("#!/bin/sh\n{guard}exec python3 '{}'\n", py_path.display());
            let path = dir.join("fake-neutrinod.sh");
            std::fs::write(&path, body).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        }

        fn setup() -> (tempfile::TempDir, u16) {
            (tempfile::tempdir().unwrap(), free_port())
        }

        #[tokio::test]
        async fn autostarts_is_idempotent_and_stops() {
            let (dir, port) = setup();
            let mut b = backend(cfg(script(dir.path(), port, false).to_str().unwrap(), port, true));
            assert_eq!(b.status().await.state, ComponentState::Stopped);
            b.ensure_running(Duration::from_secs(15)).await.unwrap();
            assert_eq!(b.status().await.state, ComponentState::Running);
            let pid = b.process.as_ref().unwrap().id();
            b.ensure_running(Duration::from_secs(15)).await.unwrap();
            assert_eq!(b.process.as_ref().unwrap().id(), pid, "no respawn when healthy");
            b.stop().await.unwrap();
            assert!(!tcp_port_open("127.0.0.1", port));
            assert_eq!(b.status().await.state, ComponentState::Stopped);
        }

        #[tokio::test]
        async fn restarts_after_startup_crash() {
            let (dir, port) = setup();
            let mut b = backend(cfg(script(dir.path(), port, true).to_str().unwrap(), port, true));
            b.ensure_running(Duration::from_secs(15)).await.unwrap();
            let st = b.status().await;
            assert_eq!(st.state, ComponentState::Running);
            assert_eq!(st.total_failures, 1);
            assert_eq!(st.restart_attempts, 0);
            b.stop().await.unwrap();
        }

        #[tokio::test]
        async fn restart_limit_then_manual_retry() {
            let (dir, port) = setup();
            let crash = dir.path().join("crash.sh");
            std::fs::write(&crash, "#!/bin/sh\nexit 1\n").unwrap();
            std::fs::set_permissions(&crash, std::fs::Permissions::from_mode(0o755)).unwrap();
            let mut b = backend(cfg(crash.to_str().unwrap(), port, true));
            assert!(b.ensure_running(Duration::from_secs(5)).await.is_err());
            let st = b.status().await;
            assert_eq!(st.state, ComponentState::Failed);
            assert_eq!(st.failure.as_ref().unwrap().code, "neutrino_restart_limit");
            assert_eq!(st.total_failures, 3);
            // Further calls do not respawn.
            assert!(b.ensure_running(Duration::from_secs(5)).await.is_err());
            assert_eq!(b.status().await.total_failures, 3);
            // Fix the binary, user retries.
            std::fs::copy(script(dir.path(), port, false), &crash).unwrap();
            b.reset_failures();
            b.ensure_running(Duration::from_secs(15)).await.unwrap();
            assert_eq!(b.status().await.state, ComponentState::Running);
            b.stop().await.unwrap();
        }

        #[tokio::test]
        async fn external_instance_only_adopted_when_allowed() {
            let (dir, port) = setup();
            // An independent healthy instance (not started through this backend).
            let ext_bin = script(dir.path(), port, false);
            let mut child = std::process::Command::new(&ext_bin).spawn().unwrap();
            for _ in 0..100 {
                if tcp_port_open("127.0.0.1", port) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            // Default: refused (fail-closed).
            let mut strict = backend(cfg(ext_bin.to_str().unwrap(), port, true));
            assert!(matches!(
                strict.ensure_running(Duration::from_secs(5)).await,
                Err(Error::PortInUse(_))
            ));
            // Explicit opt-in: adopted, reported as External, never killed on stop.
            let mut c = cfg(ext_bin.to_str().unwrap(), port, true);
            c.allow_external = true;
            let mut lax = backend(c);
            lax.ensure_running(Duration::from_secs(5)).await.unwrap();
            assert_eq!(lax.status().await.state, ComponentState::External);
            lax.stop().await.unwrap();
            assert!(tcp_port_open("127.0.0.1", port));
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }
}

#[cfg(all(test, unix))]
mod leftover_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Child, Command as StdCommand, Stdio as StdStdio};

    const FAKE_SRC: &str = r#"
use std::io::{Read, Write};
use std::net::TcpListener;
fn main() {
    let mut listen = String::from("127.0.0.1:0");
    for a in std::env::args() {
        if let Some(v) = a.strip_prefix("--listen=") { listen = v.to_string(); }
    }
    let l = TcpListener::bind(&listen).expect("bind");
    for s in l.incoming() {
        let Ok(mut s) = s else { continue };
        let mut buf = [0u8; 2048];
        let _ = s.read(&mut buf);
        let body = b"{}";
        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        let _ = s.write_all(body);
    }
}
"#;

    fn free_port() -> u16 {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    }

    /// Compile (once per test dir) a stand-in executable with the given name.
    fn build_fake(dir: &std::path::Path, name: &str) -> PathBuf {
        let src = dir.join(format!("{name}.rs"));
        std::fs::write(&src, FAKE_SRC).unwrap();
        let bin = dir.join(name);
        let status = StdCommand::new("rustc")
            .arg("+stable")
            .arg("-O")
            .arg(&src)
            .arg("-o")
            .arg(&bin)
            .status()
            .expect("rustc available");
        assert!(status.success(), "compile fake {name}");
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        bin
    }

    fn spawn_leftover(bin: &std::path::Path, args: &[String]) -> Child {
        StdCommand::new(bin)
            .args(args)
            .stdin(StdStdio::null())
            .stdout(StdStdio::null())
            .stderr(StdStdio::null())
            .spawn()
            .unwrap()
    }

    fn wait_port(port: u16, open: bool) {
        for _ in 0..100 {
            if tcp_port_open("127.0.0.1", port) == open {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("port {port} did not become open={open}");
    }

    fn backend_cfg(bin: &std::path::Path, port: u16, datadir: &str, network: &str) -> NeutrinoConfig {
        NeutrinoConfig {
            binary: bin.to_path_buf(),
            args: vec![
                format!("--listen=127.0.0.1:{port}"),
                format!("--datadir={datadir}"),
                format!("--network={network}"),
                "--torproxy=127.0.0.1:9050".into(),
            ],
            health_url: format!("http://127.0.0.1:{port}"),
            tls_cert: None,
            auth_token: None,
            workdir: None,
            env: vec![("TOR_PROXY".into(), "127.0.0.1:9050".into())],
            allow_external: false,
        }
    }

    #[test]
    fn listener_pid_lookup_finds_owner() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert_eq!(tcp_listener_pid(port), Some(std::process::id()));
        drop(l);
    }

    #[tokio::test]
    async fn own_leftover_neutrinod_is_adopted_then_stopped_with_backends() {
        let dir = tempfile::tempdir().unwrap();
        let bin = build_fake(dir.path(), "neutrinod");
        let port = free_port();
        let data = dir.path().join("neutrino");
        let args = backend_cfg(&bin, port, &data.display().to_string(), "signet").args;
        // A neutrinod left behind by an earlier run of this app (not our child).
        let mut leftover = spawn_leftover(&bin, &args);
        wait_port(port, true);

        let mut b = NeutrinoBackend::new(backend_cfg(&bin, port, &data.display().to_string(), "signet"));
        b.ensure_running(Duration::from_secs(10))
            .await
            .expect("own leftover must be adopted, not refused");
        assert!(b.process.is_none(), "adopted, not respawned");
        assert_eq!(b.adopted_pid, Some(leftover.id()));
        assert_eq!(b.status().await.state, ComponentState::Running);
        assert!(leftover.try_wait().unwrap().is_none(), "adopted process kept running");

        // Stopping backends also stops the adopted leftover.
        b.stop().await.unwrap();
        wait_port(port, false);
        let _ = leftover.wait();
    }

    #[tokio::test]
    async fn own_leftover_on_other_network_is_stopped_and_restarted() {
        let dir = tempfile::tempdir().unwrap();
        let bin = build_fake(dir.path(), "neutrinod");
        let port = free_port();
        let data = dir.path().join("neutrino");
        let mainnet_args =
            backend_cfg(&bin, port, &dir.path().join("neutrino-mainnet").display().to_string(), "mainnet").args;
        let mut leftover = spawn_leftover(&bin, &mainnet_args);
        wait_port(port, true);
        let old_pid = leftover.id();

        let mut b = NeutrinoBackend::new(backend_cfg(&bin, port, &data.display().to_string(), "signet"));
        b.ensure_running(Duration::from_secs(10))
            .await
            .expect("own leftover with another network is replaced");
        assert!(leftover.try_wait().unwrap().is_some(), "mismatched own leftover stopped");
        let new_pid = b.process.as_ref().and_then(|p| p.id());
        assert!(new_pid.is_some() && new_pid != Some(old_pid), "fresh neutrinod started");
        b.stop().await.unwrap();
        wait_port(port, false);
    }

    #[tokio::test]
    async fn foreign_program_on_port_is_still_refused() {
        let dir = tempfile::tempdir().unwrap();
        let ours = build_fake(dir.path(), "neutrinod");
        let other = build_fake(dir.path(), "other-program");
        let port = free_port();
        let data = dir.path().join("neutrino");
        let args = backend_cfg(&ours, port, &data.display().to_string(), "signet").args;
        // Same arguments, but a different executable: not ours.
        let mut foreign = spawn_leftover(&other, &args);
        wait_port(port, true);

        let mut b = NeutrinoBackend::new(backend_cfg(&ours, port, &data.display().to_string(), "signet"));
        let err = b.ensure_running(Duration::from_secs(5)).await.unwrap_err();
        assert!(matches!(err, Error::PortInUse(p) if p == port));
        assert!(foreign.try_wait().unwrap().is_none(), "foreign listener left alone");
        let _ = foreign.kill();
        let _ = foreign.wait();
    }
}
