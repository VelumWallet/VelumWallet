//! Tor process management for application network traffic.
//!
//! Policy: Tor is required. When the app needs the network (sync / mix /
//! broadcast), a managed Tor is auto-started first on a **random loopback
//! SOCKS port**; Neutrino and JoinMarket NG must use that endpoint. Fail
//! closed if Tor never becomes ready — no clearnet fallback, and
//! `tor_required=false` is never clearnet permission. On app shutdown Tor
//! is stopped — no permanent background connection.
//!
//! Identity (audit C2/C9): "Tor is up" never means "something accepts TCP".
//! A managed Tor is accepted only when (a) the listener answers a real
//! SOCKS5 greeting, (b) the listener is not owned by a foreign process
//! where the platform can tell, and (c) its cookie-authenticated control
//! port (random port, cookie in our private data dir) answers
//! `GETINFO status/bootstrap-phase` with `PROGRESS=100`. A pre-existing
//! listener on the SOCKS port is never adopted unless the user explicitly
//! opted into external Tor (`allow_external_tor`), and even then only
//! after a SOCKS5 handshake; external Tor's bootstrap state cannot be
//! verified, which is part of that opt-in's documented risk.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::logutil;
use crate::process::{
    free_loopback_port, is_loopback_host, listener_ownership, socks5_handshake_ok, tcp_port_open,
    write_private_file, ListenerOwnership, ManagedProcess, ProcessConfig,
};
use crate::runtime_paths::{
    ensure_dir, require_binary, resolve_binary, runtime_data_dir, RuntimeBinary,
};
use crate::supervisor::{
    backoff_or_give_up, classify_failure, ComponentState, ComponentStatus, Failure, RestartPolicy,
    RestartTracker,
};

/// Loopback host for the managed Tor SOCKS endpoint.
pub const DEFAULT_TOR_SOCKS_HOST: &str = "127.0.0.1";
/// Well-known Tor SOCKS port. The managed Tor does **not** use it (a fixed
/// well-known port is trivially squatted, audit C2); it is only the
/// endpoint an explicitly opted-in external Tor is expected on, and the
/// value that triggers random-port selection in [`TorManager::new`].
pub const DEFAULT_TOR_SOCKS_PORT: u16 = 9050;

/// When the application is allowed to open network sockets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConnectMode {
    /// No sockets until the user triggers sync / mix / broadcast.
    #[default]
    OnDemand,
}

/// Tor routing preference for application traffic.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorPolicy {
    pub connect_mode: ConnectMode,
    /// Force application P2P / directory traffic through Tor. Even when
    /// false, networking without Tor is refused (fail closed).
    pub tor_required: bool,
    pub socks_host: String,
    pub socks_port: u16,
    /// Explicit user opt-in to reuse a Tor this app did not start.
    /// Default off: a foreign listener is refused, never adopted.
    #[serde(default)]
    pub allow_external_tor: bool,
}

impl Default for TorPolicy {
    fn default() -> Self {
        Self {
            connect_mode: ConnectMode::OnDemand,
            tor_required: true,
            socks_host: DEFAULT_TOR_SOCKS_HOST.into(),
            socks_port: DEFAULT_TOR_SOCKS_PORT,
            allow_external_tor: false,
        }
    }
}

impl TorPolicy {
    pub fn socks_url(&self) -> String {
        // socks5h: hostnames (incl. .onion) resolve inside Tor, never via
        // local DNS, for any client that takes a SOCKS URL from us.
        format!("socks5h://{}:{}", self.socks_host, self.socks_port)
    }

    pub fn socks_addr(&self) -> String {
        format!("{}:{}", self.socks_host, self.socks_port)
    }
}

/// How to locate and launch a local Tor daemon.
#[derive(Debug, Clone)]
pub struct TorConfig {
    pub binary: PathBuf,
    pub socks_host: String,
    pub socks_port: u16,
    pub data_dir: PathBuf,
    /// Extra torrc lines (validated; identity-critical keys are refused).
    pub extra_torrc: Vec<String>,
}

impl TorConfig {
    pub fn socks_addr(&self) -> String {
        format!("{}:{}", self.socks_host, self.socks_port)
    }

    fn validate(&self) -> Result<()> {
        if !is_loopback_host(&self.socks_host) {
            return Err(Error::Config(
                "Tor SOCKS host must be an exact loopback IP (127.0.0.1 or ::1)".into(),
            ));
        }
        if self.socks_port == 0 {
            return Err(Error::Config("Tor SOCKS port must not be 0".into()));
        }
        validate_extra_torrc(&self.extra_torrc)
    }

    /// Build config from policy + resolved binary / data dirs.
    pub fn from_policy(policy: &TorPolicy) -> Result<Self> {
        if !is_loopback_host(&policy.socks_host) {
            return Err(Error::Config(
                "Tor SOCKS host must be an exact loopback IP (127.0.0.1 or ::1)".into(),
            ));
        }
        let binary = require_binary(RuntimeBinary::Tor).map_err(Error::Config)?;
        Ok(Self {
            binary,
            socks_host: policy.socks_host.clone(),
            socks_port: policy.socks_port,
            data_dir: runtime_data_dir().join("tor"),
            extra_torrc: vec![],
        })
    }

    /// Locate Tor. An already-running listener is only ever used when the
    /// user explicitly opted into external Tor *and* it answers a SOCKS5
    /// handshake; otherwise the bundled binary is required and a squatter
    /// on the well-known port is irrelevant (managed Tor uses a random
    /// port) or fatal (explicit custom port), never adopted.
    pub fn detect(policy: &TorPolicy) -> Result<Self> {
        if policy.allow_external_tor
            && socks5_handshake_ok(&policy.socks_host, policy.socks_port)
        {
            // Placeholder binary path — we will not spawn while the opted-in
            // external Tor answers; if it dies, spawning requires the real
            // bundled binary and fails closed without it.
            let binary = resolve_binary(RuntimeBinary::Tor)
                .unwrap_or_else(|| PathBuf::from("tor"));
            return Ok(Self {
                binary,
                socks_host: policy.socks_host.clone(),
                socks_port: policy.socks_port,
                data_dir: runtime_data_dir().join("tor"),
                extra_torrc: vec![],
            });
        }
        Self::from_policy(policy)
    }
}

/// torrc keys that would change identity, binding, or logging: extra lines
/// may not set them (audit C15).
const FORBIDDEN_TORRC_KEYS: &[&str] = &[
    "socksport",
    "controlport",
    "controlsocket",
    "datadirectory",
    "cookieauthentication",
    "cookieauthfile",
    "hashedcontrolpassword",
    "clientonly",
    "avoiddiskwrites",
    "log",
    "sockslistenaddress",
    "orport",
    "dirport",
    "exitrelay",
    "exitnodes",
    "strictnodes",
    "excludeexitnodes",
    "excludenodes",
    "entrynodes",
    "dnsport",
    "automaphostsonresolve",
    "sockspolicy",
    "transport",
    "natdport",
    "httpproxy",
    "httpsproxy",
    "socks4proxy",
    "socks5proxy",
    "bridge",
    "usebridges",
];

fn validate_extra_torrc(lines: &[String]) -> Result<()> {
    for line in lines {
        if line.chars().any(|c| c.is_control()) {
            return Err(Error::Config(
                "extra torrc line contains control characters".into(),
            ));
        }
        let trimmed = line.trim();
        if trimmed.starts_with('%') {
            return Err(Error::Config(
                "extra torrc may not use % directives such as %include".into(),
            ));
        }
        let raw_key = trimmed
            .split(|c: char| c.is_whitespace() || c == '=')
            .next()
            .unwrap_or("");
        let key = raw_key
            .trim_start_matches(['+', '/'])
            .to_ascii_lowercase();
        if FORBIDDEN_TORRC_KEYS.contains(&key.as_str()) {
            return Err(Error::Config(format!(
                "extra torrc may not set {key}; it is managed by the wallet"
            )));
        }
    }
    Ok(())
}

/// Quote a path for torrc: reject control characters (newline injection),
/// escape backslashes/quotes so Windows paths with spaces work (C15).
fn torrc_quoted_path(path: &Path) -> Result<String> {
    let raw = path.to_string_lossy();
    if raw.chars().any(|c| c.is_control()) {
        return Err(Error::Config(
            "Tor data path contains control characters".into(),
        ));
    }
    Ok(format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// Render the managed torrc file for `config`.
///
/// `DataDirectory` and `CookieAuthFile` are parsed by Tor as quoted
/// filename options, so they use `torrc_quoted_path`. `Log notice file`
/// is a `LINELIST` option whose file target is NOT unquoted by Tor on
/// Windows (a quoted path fails with `Invalid argument`); because Tor is
/// always spawned with `workdir = config.data_dir`, a plain relative
/// filename keeps the log inside `data_dir` without spaces or quotes.
const SOCKS_ISOLATION: &str = "IsolateSOCKSAuth IsolateDestAddr IsolateDestPort";

/// Pick a random loopback port distinct from every port already assigned.
fn distinct_loopback_port(exclude: &[u16]) -> Option<u16> {
    let mut held = Vec::new();
    for _ in 0..32 {
        let l = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
        let port = l.local_addr().ok()?.port();
        if !exclude.contains(&port) && port != DEFAULT_TOR_SOCKS_PORT && port != 9150 {
            return Some(port);
        }
        held.push(l);
    }
    None
}

fn render_torrc(
    config: &TorConfig,
    control_port: u16,
    jm_socks_port: u16,
    cookie_file: &Path,
) -> Result<String> {
    if jm_socks_port == 0
        || jm_socks_port == config.socks_port
        || jm_socks_port == control_port
        || control_port == config.socks_port
    {
        return Err(Error::Config(
            "managed Tor listeners must use distinct, nonzero ports".into(),
        ));
    }
    // No shared SessionGroup: Tor keeps each listener's circuits separate.
    // Both daemons receive plain host:port endpoints; no SOCKS credentials
    // are required (Neutrino connects without SOCKS authentication).
    let mut lines = vec![
        format!("DataDirectory {}", torrc_quoted_path(&config.data_dir)?),
        format!(
            "SocksPort {}:{} {SOCKS_ISOLATION}",
            config.socks_host, config.socks_port
        ),
        format!(
            "SocksPort {}:{} {SOCKS_ISOLATION}",
            config.socks_host, jm_socks_port
        ),
        format!("ControlPort 127.0.0.1:{control_port}"),
        "CookieAuthentication 1".into(),
        format!("CookieAuthFile {}", torrc_quoted_path(cookie_file)?),
        "ClientOnly 1".into(),
        "AvoidDiskWrites 1".into(),
        // Keep logs local and minimal; never ship them. Relative to workdir (data_dir).
        "Log notice file tor-notice.log".into(),
    ];
    lines.extend(config.extra_torrc.iter().cloned());
    Ok(lines.join("\n") + "\n")
}

/// Managed Tor child process (or explicitly opted-in external SOCKS).
pub struct TorManager {
    process: Option<ManagedProcess>,
    config: TorConfig,
    /// True when attached to an opted-in external Tor we did not spawn.
    external: bool,
    policy: TorPolicy,
    tracker: RestartTracker,
    startup_timeout: Duration,
    failure: Option<Failure>,
    /// Random loopback control port for the managed Tor (cookie auth).
    control_port: u16,
    /// Dedicated managed SOCKS port for JoinMarket NG and its orderbook watcher.
    jm_socks_port: u16,
    /// True when the SOCKS port was auto-chosen (default/0): a squatter
    /// racing us just makes us pick another port instead of failing.
    auto_port: bool,
    /// Bootstrap reached 100% for the current managed process.
    bootstrapped: bool,
}

impl TorManager {
    pub fn new(mut policy: TorPolicy, mut config: TorConfig) -> Self {
        // Managed Tor never binds the well-known 9050: pick a random free
        // loopback port per launch so a local squatter cannot pre-claim
        // the endpoint children will be told to use (C2). An explicit
        // custom port, or opted-in external Tor, keeps the configured one.
        let auto_port = !policy.allow_external_tor
            && (config.socks_port == DEFAULT_TOR_SOCKS_PORT || config.socks_port == 0);
        if auto_port {
            if let Some(port) = free_loopback_port() {
                config.socks_port = port;
                policy.socks_port = port;
            }
        }
        let control_port = free_loopback_port()
            .filter(|p| *p != config.socks_port)
            .unwrap_or(0);
        let jm_socks_port =
            distinct_loopback_port(&[config.socks_port, control_port]).unwrap_or(0);
        Self {
            process: None,
            config,
            external: false,
            policy,
            tracker: RestartTracker::new(RestartPolicy::default()),
            // Tor bootstrap on a slow network legitimately takes minutes;
            // readiness requires bootstrap=100, so allow for it.
            startup_timeout: Duration::from_secs(180),
            failure: None,
            control_port,
            jm_socks_port,
            auto_port,
            bootstrapped: false,
        }
    }

    /// Override restart/backoff behaviour.
    pub fn with_restart_policy(mut self, policy: RestartPolicy) -> Self {
        self.tracker = RestartTracker::new(policy);
        self
    }

    /// Override how long a freshly spawned Tor may take to bootstrap.
    pub fn with_startup_timeout(mut self, timeout: Duration) -> Self {
        self.startup_timeout = timeout;
        self
    }

    pub fn policy(&self) -> &TorPolicy {
        &self.policy
    }

    pub fn config(&self) -> &TorConfig {
        &self.config
    }

    /// SOCKS port for JoinMarket NG (taker, maker, directory) and the
    /// orderbook watcher. Only an explicitly opted-in external Tor, whose
    /// configuration Velum cannot change, shares its single endpoint.
    pub fn jm_socks_port(&self) -> u16 {
        if self.external && self.policy.allow_external_tor {
            self.config.socks_port
        } else {
            self.jm_socks_port
        }
    }

    pub fn jm_socks_addr(&self) -> String {
        format!("{}:{}", self.config.socks_host, self.jm_socks_port())
    }

    /// Forget past failures so the next network action may try again.
    pub fn reset_failures(&mut self) {
        self.tracker.reset();
        self.failure = None;
    }

    fn rerandomize_ports(&mut self) {
        if let Some(port) = free_loopback_port() {
            self.config.socks_port = port;
            self.policy.socks_port = port;
        }
        if let Some(port) = free_loopback_port() {
            if port != self.config.socks_port && port != self.jm_socks_port {
                self.control_port = port;
            }
        }
    }

    /// Ensure verified Tor SOCKS is available. Auto-starts the bundled Tor
    /// if needed, restarting with exponential backoff if it crashes during
    /// startup. Fails closed when Tor cannot be verified — never falls
    /// back to clearnet and never adopts a foreign listener.
    pub async fn ensure_running(&mut self) -> Result<()> {
        self.config.validate()?;
        let ours = match self.process.as_mut() {
            Some(p) => p.is_running().await,
            None => false,
        };
        if ours && self.socks_ready() {
            self.external = false;
            self.failure = None;
            logutil::event("tor", "SOCKS ready (managed, identity verified)");
            return Ok(());
        }
        if !ours && tcp_port_open(&self.config.socks_host, self.config.socks_port) {
            if self.policy.allow_external_tor
                && socks5_handshake_ok(&self.config.socks_host, self.config.socks_port)
            {
                self.external = true;
                self.failure = None;
                logutil::notice(
                    "tor",
                    "using external Tor (explicit opt-in; bootstrap unverifiable)",
                );
                return Ok(());
            }
            if self.auto_port {
                // Squatter/leftover on our random port: move, don't adopt.
                logutil::notice("tor", "SOCKS port held by another program; choosing a new port");
                self.rerandomize_ports();
            } else {
                let e = Error::PortInUse(self.config.socks_port);
                self.failure = Some(classify_failure("tor", &e, false));
                logutil::notice("tor", "SOCKS port held by another program — fail-closed");
                return Err(e);
            }
        }
        if !self.policy.tor_required {
            logutil::notice("tor", "SOCKS down and tor_required=false — refusing clearnet");
            return Err(Error::TorRequired);
        }
        if self.tracker.exhausted() {
            logutil::notice("tor", "restart limit reached — fail-closed until reset");
            return Err(Error::TorRequired);
        }
        logutil::event("tor", "SOCKS down; auto-starting managed tor");
        let result = loop {
            match self.start_and_wait_socks().await {
                Ok(()) => {
                    self.tracker.record_success();
                    break Ok(());
                }
                Err(e) => {
                    if !backoff_or_give_up("tor", &mut self.tracker, &e).await {
                        break Err(e);
                    }
                }
            }
        };
        let exhausted = self.tracker.exhausted();
        match result {
            Ok(()) => {
                self.failure = None;
                logutil::event("tor", "Tor bootstrapped and SOCKS identity verified");
                Ok(())
            }
            Err(e) => {
                self.failure = Some(classify_failure("tor", &e, exhausted));
                logutil::notice("tor", "could not start — fail-closed");
                match e {
                    Error::Process(_) | Error::BackendUnavailable(_) => Err(Error::TorRequired),
                    other => Err(other),
                }
            }
        }
    }

    /// One start attempt: spawn, then wait for verified readiness or exit.
    /// Child liveness is checked before the port, so a squatter racing a
    /// dying Tor can never be mistaken for success (C2).
    async fn start_and_wait_socks(&mut self) -> Result<()> {
        if tcp_port_open(&self.config.socks_host, self.config.socks_port)
            && self.process.is_none()
        {
            if self.auto_port {
                self.rerandomize_ports();
            } else {
                return Err(Error::PortInUse(self.config.socks_port));
            }
        }
        self.start().await?;
        let started = tokio::time::Instant::now();
        loop {
            let alive = match self.process.as_mut() {
                Some(p) => p.is_running().await,
                None => false,
            };
            if !alive {
                self.process = None;
                self.bootstrapped = false;
                return Err(Error::Process("tor exited during startup".into()));
            }
            if self.managed_identity_verified() {
                self.bootstrapped = true;
                return Ok(());
            }
            if started.elapsed() > self.startup_timeout {
                if let Some(mut p) = self.process.take() {
                    let _ = p.stop(Duration::from_secs(3)).await;
                }
                self.bootstrapped = false;
                return Err(Error::BackendUnavailable(
                    "Tor did not finish bootstrapping in time".into(),
                ));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// SOCKS handshake + listener not foreign + control-port cookie auth
    /// with bootstrap at 100%.
    fn managed_identity_verified(&self) -> bool {
        let pid = self.process.as_ref().and_then(|p| p.id());
        if pid.is_none() {
            return false;
        }
        if listener_ownership(self.config.socks_port, pid) == ListenerOwnership::Foreign {
            return false;
        }
        socks5_handshake_ok(&self.config.socks_host, self.config.socks_port)
            && self.jm_listener_ready(pid)
            && self.bootstrap_percent() == Some(100)
    }

    fn jm_listener_ready(&self, pid: Option<u32>) -> bool {
        self.jm_socks_port != 0
            && self.jm_socks_port != self.config.socks_port
            && listener_ownership(self.jm_socks_port, pid) != ListenerOwnership::Foreign
            && socks5_handshake_ok(&self.config.socks_host, self.jm_socks_port)
    }

    /// Bootstrap progress (0-100) from the managed Tor's control port, or
    /// `None` when it cannot be authenticated/queried. This is the Tor
    /// identity proof: only our Tor can read the cookie in our data dir.
    pub fn bootstrap_percent(&self) -> Option<u8> {
        if self.control_port == 0 {
            return None;
        }
        let cookie = std::fs::read(self.config.data_dir.join("control_auth_cookie")).ok()?;
        if cookie.is_empty() || cookie.len() > 64 {
            return None;
        }
        let hex: String = cookie.iter().map(|b| format!("{b:02x}")).collect();
        let addr: SocketAddr = format!("127.0.0.1:{}", self.control_port).parse().ok()?;
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500)).ok()?;
        stream
            .set_read_timeout(Some(Duration::from_millis(1000)))
            .ok()?;
        stream
            .set_write_timeout(Some(Duration::from_millis(500)))
            .ok()?;
        stream
            .write_all(format!("AUTHENTICATE {hex}\r\n").as_bytes())
            .ok()?;
        let auth = read_control_reply(&mut stream)?;
        if !auth.starts_with("250") {
            return None;
        }
        stream
            .write_all(b"GETINFO status/bootstrap-phase\r\nQUIT\r\n")
            .ok()?;
        let reply = read_control_reply(&mut stream)?;
        parse_bootstrap_progress(&reply)
    }

    pub async fn start(&mut self) -> Result<()> {
        self.config.validate()?;
        if let Some(proc) = self.process.as_mut() {
            if proc.is_running().await {
                return Ok(());
            }
        }
        if tcp_port_open(&self.config.socks_host, self.config.socks_port) {
            if self.auto_port {
                self.rerandomize_ports();
            } else if !self.policy.allow_external_tor {
                return Err(Error::PortInUse(self.config.socks_port));
            }
        }
        if self.control_port == 0
            || self.control_port == self.config.socks_port
            || tcp_port_open("127.0.0.1", self.control_port)
            || std::net::TcpListener::bind(("127.0.0.1", self.control_port)).is_err()
        {
            self.control_port = distinct_loopback_port(&[self.config.socks_port])
                .ok_or_else(|| Error::BackendUnavailable("no free control port".into()))?;
        }
        // The JoinMarket port is always auto-chosen. If another program took
        // it, move to a new port; never adopt it or share the Neutrino port.
        if self.jm_socks_port == 0
            || self.jm_socks_port == self.config.socks_port
            || self.jm_socks_port == self.control_port
            || tcp_port_open(&self.config.socks_host, self.jm_socks_port)
            || std::net::TcpListener::bind(("127.0.0.1", self.jm_socks_port)).is_err()
        {
            self.jm_socks_port =
                distinct_loopback_port(&[self.config.socks_port, self.control_port]).ok_or_else(
                    || Error::BackendUnavailable("no free JoinMarket SOCKS port".into()),
                )?;
        }
        ensure_dir(&self.config.data_dir).map_err(Error::Io)?;
        let torrc = self.config.data_dir.join("torrc");
        let cookie_file = self.config.data_dir.join("control_auth_cookie");
        // A stale cookie from a previous Tor must not authenticate a new
        // process identity check before the new Tor writes its own.
        let _ = std::fs::remove_file(&cookie_file);
        let torrc_body = render_torrc(&self.config, self.control_port, self.jm_socks_port, &cookie_file)?;
        write_private_file(&torrc, torrc_body.as_bytes()).map_err(Error::Io)?;

        let proc_cfg = ProcessConfig {
            binary: self.config.binary.clone(),
            args: vec!["-f".into(), torrc.display().to_string()],
            workdir: Some(self.config.data_dir.clone()),
            env: vec![],
            log_dir: Some(self.config.data_dir.join("proc-logs")),
            pid_file: Some(self.config.data_dir.join("tor.pid")),
        };
        self.process = Some(ManagedProcess::spawn("tor", proc_cfg).await?);
        self.external = false;
        self.bootstrapped = false;
        logutil::event("tor", "spawned managed tor process");
        Ok(())
    }

    /// True only for a verified endpoint: our bootstrapped managed Tor
    /// answering SOCKS5, or an explicitly opted-in external Tor answering
    /// SOCKS5. A foreign listener is never "ready".
    pub fn socks_ready(&self) -> bool {
        if self.external && self.policy.allow_external_tor {
            return socks5_handshake_ok(&self.config.socks_host, self.config.socks_port);
        }
        if self.process.is_none() {
            return false;
        }
        let pid = self.process.as_ref().and_then(|p| p.id());
        if listener_ownership(self.config.socks_port, pid) == ListenerOwnership::Foreign {
            return false;
        }
        socks5_handshake_ok(&self.config.socks_host, self.config.socks_port)
            && self.jm_listener_ready(pid)
    }

    /// Fail-closed probe used immediately before any network operation.
    /// Re-handshakes every call, so Tor dying after backend start is
    /// caught before the operation, not after (C9).
    pub fn require_socks(&self) -> Result<()> {
        if self.socks_ready() {
            Ok(())
        } else {
            Err(Error::TorRequired)
        }
    }

    /// Stronger recheck: managed Tor must also still report bootstrap
    /// 100% on its control port. External opt-in can only handshake.
    pub fn require_bootstrapped(&self) -> Result<()> {
        self.require_socks()?;
        if self.external {
            return Ok(());
        }
        if self.bootstrap_percent() == Some(100) {
            Ok(())
        } else {
            Err(Error::TorRequired)
        }
    }

    pub async fn stop(&mut self) -> Result<()> {
        if self.external {
            logutil::event("tor", "leaving external Tor running");
            self.external = false;
            return Ok(());
        }
        if let Some(mut proc) = self.process.take() {
            logutil::event("tor", "stopping managed tor");
            proc.stop(Duration::from_secs(8)).await?;
        }
        self.bootstrapped = false;
        Ok(())
    }

    pub async fn is_running(&mut self) -> bool {
        if self.socks_ready() {
            return true;
        }
        match self.process.as_mut() {
            Some(p) => p.is_running().await,
            None => false,
        }
    }

    /// UI-facing status (no secrets, loopback only).
    pub async fn status(&mut self) -> ComponentStatus {
        let ours = match self.process.as_mut() {
            Some(p) => p.is_running().await,
            None => false,
        };
        let ready = self.socks_ready();
        let base = if ready && ours {
            ComponentStatus::new(
                "tor",
                ComponentState::Running,
                "SOCKS ready (managed Tor, bootstrap verified; Neutrino and JoinMarket isolated)",
            )
        } else if ready && self.external {
            ComponentStatus::new(
                "tor",
                ComponentState::External,
                "SOCKS reachable (external Tor, explicit opt-in; Velum cannot enforce separate ports)",
            )
        } else if ours {
            ComponentStatus::new("tor", ComponentState::Starting, "starting / bootstrapping")
        } else if self.tracker.exhausted() {
            ComponentStatus::new(
                "tor",
                ComponentState::Failed,
                "stopped; will not restart until retried",
            )
        } else if self.tracker.consecutive_failures() > 0 {
            ComponentStatus::new("tor", ComponentState::Backoff, "last start failed; will retry")
        } else {
            ComponentStatus::new("tor", ComponentState::Stopped, "not running (starts when needed)")
        };
        let failure = if ready { None } else { self.failure.clone() };
        base.with_tracker(&self.tracker).with_failure(failure)
    }
}

fn read_control_reply(stream: &mut TcpStream) -> Option<String> {
    let mut buf = [0u8; 4096];
    let mut out = String::new();
    loop {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        out.push_str(&String::from_utf8_lossy(&buf[..n]));
        // Final reply line is "250 ..." (continuations are "250-...").
        if out
            .lines()
            .any(|l| l.len() >= 4 && &l[..3] == "250" && l.as_bytes()[3] == b' ')
            || out.lines().any(|l| l.starts_with("5"))
        {
            break;
        }
        if out.len() > 16384 {
            break;
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn parse_bootstrap_progress(reply: &str) -> Option<u8> {
    let idx = reply.find("PROGRESS=")? + "PROGRESS=".len();
    let digits: String = reply[idx..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse::<u8>().ok().filter(|p| *p <= 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_require_tor_on_demand_and_refuse_external() {
        let p = TorPolicy::default();
        assert!(p.tor_required);
        assert!(!p.allow_external_tor, "external Tor must be explicit opt-in");
        assert_eq!(p.connect_mode, ConnectMode::OnDemand);
        assert!(p.socks_url().starts_with("socks5h://"));
    }

    #[test]
    fn managed_tor_never_uses_well_known_port_by_default() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = TorConfig {
            binary: PathBuf::from("/nonexistent/tor"),
            socks_host: "127.0.0.1".into(),
            socks_port: DEFAULT_TOR_SOCKS_PORT,
            data_dir: dir.path().to_path_buf(),
            extra_torrc: vec![],
        };
        let mgr = TorManager::new(TorPolicy::default(), cfg);
        assert_ne!(mgr.config().socks_port, DEFAULT_TOR_SOCKS_PORT);
        assert_eq!(mgr.policy().socks_port, mgr.config().socks_port);
    }

    #[test]
    fn bootstrap_progress_parsing() {
        assert_eq!(
            parse_bootstrap_progress(
                "250-status/bootstrap-phase=NOTICE BOOTSTRAP PROGRESS=100 TAG=done\r\n250 OK\r\n"
            ),
            Some(100)
        );
        assert_eq!(parse_bootstrap_progress("250 OK"), None);
        assert_eq!(parse_bootstrap_progress("PROGRESS=999"), None);
    }

    #[test]
    fn torrc_injection_and_non_loopback_host_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = TorConfig {
            binary: PathBuf::from("/nonexistent/tor"),
            socks_host: "0.0.0.0".into(),
            socks_port: 19050,
            data_dir: dir.path().to_path_buf(),
            extra_torrc: vec![],
        };
        assert!(cfg.validate().is_err(), "wildcard SOCKS host must refuse");
        cfg.socks_host = "127.0.0.1".into();
        cfg.extra_torrc = vec!["SocksPort 0.0.0.0:9050".into()];
        assert!(cfg.validate().is_err());
        cfg.extra_torrc = vec!["+SocksPort 0.0.0.0:9050".into()];
        assert!(cfg.validate().is_err());
        cfg.extra_torrc = vec!["/SocksPort".into()];
        assert!(cfg.validate().is_err());
        cfg.extra_torrc = vec!["%include /etc/tor/extra".into()];
        assert!(cfg.validate().is_err());
        cfg.extra_torrc = vec!["SocksPort=0.0.0.0:9050".into()];
        assert!(cfg.validate().is_err());
        cfg.extra_torrc = vec!["ExitNodes {us}".into()];
        assert!(cfg.validate().is_err());
        cfg.extra_torrc = vec!["DNSPort 5353".into()];
        assert!(cfg.validate().is_err());
        cfg.extra_torrc = vec!["AutomapHostsOnResolve 1".into()];
        assert!(cfg.validate().is_err());
        cfg.extra_torrc = vec!["SocksPolicy accept *".into()];
        assert!(cfg.validate().is_err());
        cfg.extra_torrc = vec!["SafeLogging 1\nSocksPort 0.0.0.0:9050".into()];
        assert!(cfg.validate().is_err(), "newline injection must refuse");
        cfg.extra_torrc = vec!["SafeLogging 1".into()];
        assert!(cfg.validate().is_ok());
        // Path with spaces is quoted; newline path is refused.
        assert_eq!(
            torrc_quoted_path(Path::new("/tmp/my dir/tor")).unwrap(),
            "\"/tmp/my dir/tor\""
        );
        assert!(torrc_quoted_path(Path::new("/tmp/bad\nSocksPort 0.0.0.0:1")).is_err());
    }

    #[test]
    fn render_torrc_unquoted_relative_log_and_quoted_paths_with_spaces() {
        let data_dir = PathBuf::from(
            r"C:\Users\Test User\AppData\Local\Privacy Wallet\resources\runtime\data\tor",
        );
        let cookie_file = PathBuf::from(
            r"C:\Users\Test User\AppData\Local\Privacy Wallet\resources\runtime\data\tor\control_auth_cookie",
        );
        let cfg = TorConfig {
            binary: PathBuf::from(r"C:\Program Files\tor\tor.exe"),
            socks_host: "127.0.0.1".into(),
            socks_port: 19050,
            data_dir,
            extra_torrc: vec!["SafeLogging 1".into()],
        };
        let rendered = render_torrc(&cfg, 19051, 19052, &cookie_file).unwrap();
        let lines: Vec<&str> = rendered.lines().collect();
        assert!(
            lines.contains(&"Log notice file tor-notice.log"),
            "Log notice file must be unquoted relative filename: {rendered}"
        );
        assert!(
            !rendered.contains(r#"Log notice file ""#),
            "Log notice file must not be quoted: {rendered}"
        );
        assert!(
            lines.contains(
                &r#"DataDirectory "C:\\Users\\Test User\\AppData\\Local\\Privacy Wallet\\resources\\runtime\\data\\tor""#
            ),
            "DataDirectory must be quoted and backslash-escaped: {rendered}"
        );
        assert!(
            lines.contains(
                &r#"CookieAuthFile "C:\\Users\\Test User\\AppData\\Local\\Privacy Wallet\\resources\\runtime\\data\\tor\\control_auth_cookie""#
            ),
            "CookieAuthFile must be quoted and backslash-escaped: {rendered}"
        );
        assert!(lines.contains(
            &"SocksPort 127.0.0.1:19050 IsolateSOCKSAuth IsolateDestAddr IsolateDestPort"
        ));
        assert!(lines.contains(
            &"SocksPort 127.0.0.1:19052 IsolateSOCKSAuth IsolateDestAddr IsolateDestPort"
        ));
        assert!(lines.contains(&"ControlPort 127.0.0.1:19051"));
        assert!(lines.contains(&"CookieAuthentication 1"));
        assert!(lines.contains(&"ClientOnly 1"));
        assert!(lines.contains(&"AvoidDiskWrites 1"));
        assert!(lines.contains(&"SafeLogging 1"));
    }

    fn free_port() -> u16 {
        free_loopback_port().unwrap()
    }

    fn manager(binary: PathBuf, port: u16, dir: &Path, required: bool) -> TorManager {
        manager_ext(binary, port, dir, required, false)
    }

    fn manager_ext(
        binary: PathBuf,
        port: u16,
        dir: &Path,
        required: bool,
        allow_external: bool,
    ) -> TorManager {
        let policy = TorPolicy {
            tor_required: required,
            socks_port: port,
            allow_external_tor: allow_external,
            ..TorPolicy::default()
        };
        let cfg = TorConfig {
            binary,
            socks_host: "127.0.0.1".into(),
            socks_port: port,
            data_dir: dir.to_path_buf(),
            extra_torrc: vec![],
        };
        TorManager::new(policy, cfg)
            .with_restart_policy(RestartPolicy::immediate(2))
            .with_startup_timeout(Duration::from_secs(10))
    }

    #[test]
    fn require_socks_fails_closed_when_down() {
        let dir = tempfile::tempdir().unwrap();
        let mgr = manager(PathBuf::from("/nonexistent/tor"), free_port(), dir.path(), true);
        assert!(matches!(mgr.require_socks(), Err(Error::TorRequired)));
    }

    #[tokio::test]
    async fn not_required_and_down_refuses_instead_of_clearnet() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = manager(PathBuf::from("/nonexistent/tor"), free_port(), dir.path(), false);
        assert!(matches!(mgr.ensure_running().await, Err(Error::TorRequired)));
        assert_eq!(mgr.status().await.state, ComponentState::Stopped);
    }

    #[tokio::test]
    async fn missing_binary_is_permanent_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = manager(PathBuf::from("/nonexistent/tor"), free_port(), dir.path(), true);
        let err = mgr.ensure_running().await.unwrap_err();
        assert!(matches!(err, Error::BinaryNotFound(_)));
        let st = mgr.status().await;
        assert_eq!(st.failure.as_ref().unwrap().code, "tor_binary_missing");
        assert_eq!(st.total_failures, 0, "permanent errors do not burn the restart budget");
    }

    #[tokio::test]
    async fn foreign_listener_is_refused_not_adopted() {
        // C2: a dummy listener (or even a SOCKS-speaking squatter) on the
        // configured port must never be adopted as Tor by default.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = manager(PathBuf::from("/nonexistent/tor"), port, dir.path(), true);
        let err = mgr.ensure_running().await.unwrap_err();
        assert!(matches!(err, Error::PortInUse(p) if p == port), "{err:?}");
        assert!(!mgr.socks_ready());
        assert_ne!(mgr.status().await.state, ComponentState::External);
        drop(listener);
    }

    #[test]
    fn managed_torrc_has_distinct_isolated_socks_ports() {
        let dir = tempfile::tempdir().unwrap();
        let mgr = manager(PathBuf::from("/nonexistent/tor"), DEFAULT_TOR_SOCKS_PORT, dir.path(), true);
        let primary = mgr.config().socks_port;
        let jm = mgr.jm_socks_port();
        let ports = std::collections::HashSet::from([primary, jm, mgr.control_port]);
        assert_eq!(ports.len(), 3);
        assert!(!ports.contains(&0));
        assert_ne!(jm, DEFAULT_TOR_SOCKS_PORT);
        let rendered = render_torrc(
            mgr.config(),
            mgr.control_port,
            jm,
            &dir.path().join("control_auth_cookie"),
        )
        .unwrap();
        let socks: Vec<&str> = rendered
            .lines()
            .filter(|l| l.starts_with("SocksPort "))
            .collect();
        assert_eq!(
            socks,
            vec![
                format!("SocksPort 127.0.0.1:{primary} IsolateSOCKSAuth IsolateDestAddr IsolateDestPort"),
                format!("SocksPort 127.0.0.1:{jm} IsolateSOCKSAuth IsolateDestAddr IsolateDestPort"),
            ]
        );
        assert!(!rendered.contains("SessionGroup"));
        assert!(!rendered.contains("NoIsolate"));
        for bad in [0, primary, mgr.control_port] {
            assert!(render_torrc(
                mgr.config(),
                mgr.control_port,
                bad,
                &dir.path().join("control_auth_cookie"),
            )
            .is_err());
        }
    }

    #[cfg(unix)]
    mod fake_tor {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        const FAKE_PY: &str = r#"
import socket, sys, threading, time

torrc = sys.argv[sys.argv.index("-f") + 1]
socks_ports = []
control_port = None
cookie_file = None
for line in open(torrc):
    parts = line.strip().split()
    if not parts:
        continue
    if parts[0] == "SocksPort":
        socks_ports.append(int(parts[1].rsplit(":", 1)[1]))
    elif parts[0] == "ControlPort":
        control_port = int(parts[1].rsplit(":", 1)[1])
    elif parts[0] == "CookieAuthFile":
        cookie_file = parts[1].strip('"')
with open(cookie_file, "wb") as f:
    f.write(bytes(range(32)))

def serve_socks(socks_port):
    s = socket.socket()
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("127.0.0.1", socks_port))
    s.listen(16)
    while True:
        conn, _ = s.accept()
        def handle(c=conn):
            try:
                greeting = c.recv(16)
                if greeting[:1] == b"\x05":
                    c.sendall(b"\x05\x00")
                time.sleep(0.05)
            except OSError:
                pass
            finally:
                c.close()
        threading.Thread(target=handle, daemon=True).start()

def serve_control():
    s = socket.socket()
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("127.0.0.1", control_port))
    s.listen(16)
    while True:
        conn, _ = s.accept()
        def handle(c=conn):
            try:
                buf = b""
                while b"QUIT" not in buf:
                    chunk = c.recv(4096)
                    if not chunk:
                        break
                    buf += chunk
                    while b"\r\n" in buf:
                        line, buf = buf.split(b"\r\n", 1)
                        if line.startswith(b"AUTHENTICATE"):
                            c.sendall(b"250 OK\r\n")
                        elif line.startswith(b"GETINFO"):
                            c.sendall(b"250-status/bootstrap-phase=NOTICE BOOTSTRAP PROGRESS=100 TAG=done\r\n250 OK\r\n")
                        elif line.startswith(b"QUIT"):
                            c.sendall(b"250 closing connection\r\n")
                            return
            except OSError:
                pass
            finally:
                c.close()
        threading.Thread(target=handle, daemon=True).start()

for isolated_port in socks_ports:
    threading.Thread(target=serve_socks, args=(isolated_port,), daemon=True).start()
threading.Thread(target=serve_control, daemon=True).start()
time.sleep(120)
"#;

        /// A stand-in `tor` speaking SOCKS5 + cookie control protocol,
        /// reading its ports from the torrc we generated.
        fn script(dir: &Path, fail_first: bool) -> PathBuf {
            let py = dir.join("fake_tor.py");
            std::fs::write(&py, FAKE_PY).unwrap();
            let marker = dir.join("first-run-done");
            let guard = if fail_first {
                format!(
                    "if [ ! -f '{}' ]; then touch '{}'; exit 1; fi\n",
                    marker.display(),
                    marker.display()
                )
            } else {
                String::new()
            };
            let body = format!("#!/bin/sh\n{guard}exec python3 '{}' \"$@\"\n", py.display());
            let path = dir.join("fake-tor.sh");
            std::fs::write(&path, body).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        }

        #[tokio::test]
        async fn autostarts_reports_running_and_stops_cleanly() {
            let dir = tempfile::tempdir().unwrap();
            let port = free_port();
            let data = dir.path().join("data");
            let mut mgr = manager(script(dir.path(), false), port, &data, true);
            assert_eq!(mgr.status().await.state, ComponentState::Stopped);
            mgr.ensure_running().await.unwrap();
            assert!(mgr.socks_ready());
            assert_eq!(mgr.bootstrap_percent(), Some(100));
            assert!(mgr.require_bootstrapped().is_ok());
            let st = mgr.status().await;
            assert_eq!(st.state, ComponentState::Running);
            assert!(st.failure.is_none());
            assert!(data.join("tor.pid").exists());
            // torrc must carry the identity controls, not a bare SocksPort.
            let torrc = std::fs::read_to_string(data.join("torrc")).unwrap();
            assert!(torrc.contains("CookieAuthentication 1"), "{torrc}");
            assert!(torrc.contains("ControlPort 127.0.0.1:"), "{torrc}");
            assert!(torrc.contains("IsolateDestAddr"), "{torrc}");
            assert!(torrc.contains("Log notice file tor-notice.log\n"), "{torrc}");
            // Idempotent: a second call keeps the same process.
            let pid = std::fs::read_to_string(data.join("tor.pid")).unwrap();
            mgr.ensure_running().await.unwrap();
            assert_eq!(std::fs::read_to_string(data.join("tor.pid")).unwrap(), pid);
            mgr.stop().await.unwrap();
            assert!(!mgr.socks_ready(), "stop closes SOCKS");
            assert!(!data.join("tor.pid").exists());
        }

        #[tokio::test]
        async fn restarts_after_startup_crash_with_backoff() {
            let dir = tempfile::tempdir().unwrap();
            let port = free_port();
            let mut mgr = manager(script(dir.path(), true), port, &dir.path().join("d"), true);
            mgr.ensure_running().await.unwrap();
            let st = mgr.status().await;
            assert_eq!(st.state, ComponentState::Running);
            assert_eq!(st.total_failures, 1, "first launch crashed, second succeeded");
            assert_eq!(st.restart_attempts, 0, "consecutive count reset on success");
            mgr.stop().await.unwrap();
        }

        #[tokio::test]
        async fn gives_up_fail_closed_then_retries_after_reset() {
            let dir = tempfile::tempdir().unwrap();
            let port = free_port();
            let crash = dir.path().join("crash.sh");
            std::fs::write(&crash, "#!/bin/sh\nexit 1\n").unwrap();
            std::fs::set_permissions(&crash, std::fs::Permissions::from_mode(0o755)).unwrap();
            let mut mgr = manager(crash, port, &dir.path().join("d"), true);
            assert!(matches!(mgr.ensure_running().await, Err(Error::TorRequired)));
            let st = mgr.status().await;
            assert_eq!(st.state, ComponentState::Failed);
            assert_eq!(st.failure.as_ref().unwrap().code, "tor_restart_limit");
            assert_eq!(st.total_failures, 3);
            assert!(matches!(mgr.ensure_running().await, Err(Error::TorRequired)));
            assert_eq!(mgr.status().await.total_failures, 3);
            std::fs::copy(script(dir.path(), false), dir.path().join("crash.sh")).unwrap();
            mgr.reset_failures();
            mgr.ensure_running().await.unwrap();
            assert_eq!(mgr.status().await.state, ComponentState::Running);
            mgr.stop().await.unwrap();
        }

        #[tokio::test]
        async fn isolated_joinmarket_port_moves_when_occupied_and_fails_closed() {
            let dir = tempfile::tempdir().unwrap();
            let data = dir.path().join("data");
            let mut mgr = manager(script(dir.path(), false), free_port(), &data, true);
            let squatter = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let occupied = squatter.local_addr().unwrap().port();
            mgr.jm_socks_port = occupied;
            mgr.ensure_running().await.unwrap();
            assert_ne!(mgr.jm_socks_port(), occupied);
            assert_ne!(mgr.jm_socks_port(), mgr.config().socks_port);
            assert!(socks5_handshake_ok("127.0.0.1", mgr.jm_socks_port()));
            let torrc = std::fs::read_to_string(data.join("torrc")).unwrap();
            assert!(torrc.contains(&format!("SocksPort {} ", mgr.jm_socks_addr())));

            // A missing secondary listener makes the whole managed Tor unready.
            let live = mgr.jm_socks_port;
            mgr.jm_socks_port = 0;
            assert!(!mgr.socks_ready());
            assert!(mgr.require_socks().is_err());
            mgr.jm_socks_port = live;
            assert!(mgr.socks_ready());

            let ext_dir = tempfile::tempdir().unwrap();
            let mut ext = manager_ext(
                PathBuf::from("/nonexistent/tor"),
                mgr.config().socks_port,
                ext_dir.path(),
                true,
                true,
            );
            ext.ensure_running().await.unwrap();
            assert_eq!(ext.jm_socks_port(), mgr.config().socks_port);
            ext.stop().await.unwrap();
            assert_ne!(ext.jm_socks_port(), mgr.config().socks_port);

            mgr.stop().await.unwrap();
            assert!(!mgr.socks_ready());
        }

        #[tokio::test]
        async fn external_socks_only_with_explicit_opt_in_and_handshake() {
            // A SOCKS5-speaking external Tor stand-in.
            let dir = tempfile::tempdir().unwrap();
            let port = free_port();
            let data = dir.path().join("ext-data");
            std::fs::create_dir_all(&data).unwrap();
            // Start it through a throwaway manager so it speaks the protocol.
            let mut owner = manager(script(dir.path(), false), port, &data, true);
            owner.ensure_running().await.unwrap();

            // Default policy: refused even though it speaks SOCKS5.
            let dir2 = tempfile::tempdir().unwrap();
            let mut strict = manager(PathBuf::from("/nonexistent/tor"), port, dir2.path(), true);
            assert!(matches!(
                strict.ensure_running().await,
                Err(Error::PortInUse(_))
            ));
            // Explicit opt-in: adopted as External, never killed on stop.
            let mut lax = manager_ext(
                PathBuf::from("/nonexistent/tor"),
                port,
                dir2.path(),
                true,
                true,
            );
            lax.ensure_running().await.unwrap();
            assert_eq!(lax.status().await.state, ComponentState::External);
            lax.stop().await.unwrap();
            assert!(owner.socks_ready(), "external Tor must be left running");
            owner.stop().await.unwrap();
        }
    }
}
