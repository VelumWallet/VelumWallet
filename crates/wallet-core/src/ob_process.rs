//! Process management for JoinMarket NG `orderbook_watcher`.
//!
//! Bundled beside portable `jmwalletd` (`python/Scripts/jm-orderbook-watcher.exe`,
//! launched as `python/python.exe -m orderbook_watcher.main` so setuptools
//! shebangs never matter on OOB installs).
//! Starts only after Tor is up, binds loopback only (`127.0.0.1`), and stops when
//! wallet backends shut down. Not a Windows system service.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::logutil;
use crate::orderbook::{OrderbookClient, OrderbookClientConfig, DEFAULT_ORDERBOOK_WATCHER_PORT};
use crate::jm_process::validate_network_name;
use crate::process::{
    binary_display_name, is_loopback_host, listener_ownership, reap_stale_pid, tcp_port_open,
    validate_loopback_url, ListenerOwnership, ManagedProcess, ProcessConfig,
};
use crate::runtime_paths::{
    ensure_dir, jm_data_dir, portable_jmwalletd_env, portable_python_module_command,
    portable_runtime_root, resolve_binary, resolve_orderbook_watcher_binary, RuntimeBinary,
};
use crate::supervisor::{classify_failure, ComponentState, ComponentStatus, Failure, RestartTracker};

/// Default HTTP bind for the watcher (loopback only).
pub const DEFAULT_OB_HTTP_HOST: &str = "127.0.0.1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderbookWatcherConfig {
    pub binary: PathBuf,
    pub args: Vec<String>,
    pub workdir: Option<PathBuf>,
    /// Shared JoinMarket data dir (managed `config.toml` lives here).
    pub data_dir: Option<PathBuf>,
    pub http_host: String,
    pub http_port: u16,
    pub tor_socks_host: String,
    pub tor_socks_port: u16,
    pub network: String,
    /// Neutrino URL recorded in managed config (bond checks; optional).
    pub neutrino_url: String,
}

impl Default for OrderbookWatcherConfig {
    fn default() -> Self {
        let binary = resolve_orderbook_watcher_binary()
            .unwrap_or_else(|| PathBuf::from("jm-orderbook-watcher"));
        Self {
            binary,
            args: vec![],
            workdir: None,
            data_dir: Some(jm_data_dir()),
            http_host: DEFAULT_OB_HTTP_HOST.into(),
            http_port: DEFAULT_ORDERBOOK_WATCHER_PORT,
            tor_socks_host: "127.0.0.1".into(),
            tor_socks_port: 9050,
            network: "signet".into(),
            neutrino_url: "https://127.0.0.1:8334".into(),
        }
    }
}

impl OrderbookWatcherConfig {
    pub fn base_url(&self) -> String {
        // Client destination is always exact loopback, whatever the
        // configured bind host claims.
        format!("http://127.0.0.1:{}", self.http_port)
    }
}

/// Managed `jm-orderbook-watcher` child.
pub struct OrderbookWatcherDaemon {
    process: Option<ManagedProcess>,
    config: OrderbookWatcherConfig,
    last_error: Option<String>,
    restarts: RestartTracker,
    /// Tor SOCKS endpoint (host:port) and network passed to the running
    /// watcher at start (it reads them from its environment once).
    started_socks: Option<String>,
    started_network: Option<String>,
}

impl OrderbookWatcherDaemon {
    pub fn new(config: OrderbookWatcherConfig) -> Self {
        Self {
            process: None,
            config,
            last_error: None,
            restarts: RestartTracker::default(),
            started_socks: None,
            started_network: None,
        }
    }

    pub fn config(&self) -> &OrderbookWatcherConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut OrderbookWatcherConfig {
        &mut self.config
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn reset_failures(&mut self) {
        self.restarts.reset();
        self.last_error = None;
    }

    pub fn binary_present(&self) -> bool {
        resolve_orderbook_watcher_binary().is_some()
            || crate::process::binary_available(&self.config.binary)
    }

    pub fn refresh_binary_from_resolver(&mut self) {
        // Resolve a Scripts entry (or python fallback) first — start() may then
        // rewrite to `python.exe -m orderbook_watcher.main` for shebang safety.
        if let Some(bin) = resolve_orderbook_watcher_binary() {
            self.config.binary = bin;
            return;
        }
        if let Some(jm) = resolve_binary(RuntimeBinary::JmWalletd) {
            if let Some(scripts) = jm.parent() {
                for name in ["jm-orderbook-watcher.exe", "jm-orderbook-watcher"] {
                    let p = scripts.join(name);
                    if p.is_file() {
                        self.config.binary = p;
                        return;
                    }
                }
                // No Scripts watcher entry: fall back to embeddable python -m.
                if let Some(root) = portable_runtime_root(&jm) {
                    for py_name in ["python.exe", "python"] {
                        let py = root.join("python").join(py_name);
                        if py.is_file() {
                            self.config.binary = py;
                            if self.config.args.is_empty()
                                || !self.config.args.iter().any(|a| a == "-m")
                            {
                                self.config.args = vec![
                                    "-m".into(),
                                    "orderbook_watcher.main".into(),
                                ];
                            }
                            return;
                        }
                    }
                }
            }
        }
    }

    pub async fn is_running(&mut self) -> bool {
        let running = if let Some(proc) = self.process.as_mut() {
            proc.is_running().await
        } else {
            false
        };
        if !running {
            self.started_socks = None;
            self.started_network = None;
        }
        running
    }

    pub async fn status(&mut self) -> ComponentStatus {
        if self.is_running().await {
            // Prefer health probe when possible.
            let client_ok = OrderbookClient::new(OrderbookClientConfig {
                watcher_base_url: self.config.base_url(),
                jm_proxy_base_url: None,
                timeout: Duration::from_secs(2),
            })
            .ok();
            let healthy = if let Some(c) = client_ok {
                c.watcher_healthy().await
            } else {
                false
            };
            if healthy {
                return ComponentStatus::new(
                    "orderbook",
                    ComponentState::Running,
                    format!("order book watcher on {}", self.config.base_url()),
                )
                .with_tracker(&self.restarts);
            }
            return ComponentStatus::new(
                "orderbook",
                ComponentState::Starting,
                "order book watcher started; waiting for /health",
            )
            .with_tracker(&self.restarts);
        }
        if !self.binary_present() {
            return ComponentStatus::new(
                "orderbook",
                ComponentState::Stopped,
                "orderbook_watcher not installed in portable runtime",
            )
            .with_tracker(&self.restarts)
            .with_failure(Some(Failure {
                code: "orderbook_binary_missing".into(),
                message: "bundle jm-orderbook-watcher with the portable JM runtime".into(),
            }));
        }
        if let Some(err) = &self.last_error {
            let failed = ComponentStatus::new(
                "orderbook",
                if self.restarts.exhausted() {
                    ComponentState::Failed
                } else {
                    ComponentState::Backoff
                },
                "order book watcher not running",
            )
            .with_tracker(&self.restarts);
            let classified = classify_failure(
                "orderbook",
                &Error::Process(err.clone()),
                self.restarts.exhausted(),
            );
            return failed.with_failure(Some(classified));
        }
        ComponentStatus::new(
            "orderbook",
            ComponentState::Stopped,
            "order book watcher stopped",
        )
        .with_tracker(&self.restarts)
    }

    pub async fn start(&mut self) -> Result<()> {
        if self.is_running().await {
            return Ok(());
        }
        self.refresh_binary_from_resolver();
        if !self.binary_present() {
            let msg = String::from("orderbook_watcher not installed");
            self.last_error = Some(msg.clone());
            return Err(Error::BinaryNotFound(binary_display_name(
                &self.config.binary,
            )));
        }
        // Validate config that reaches the child env (C8): known network,
        // exact-loopback Tor SOCKS and Neutrino URL.
        validate_network_name(&self.config.network)?;
        if !is_loopback_host(&self.config.tor_socks_host) || self.config.tor_socks_port == 0 {
            return Err(Error::Config("Tor SOCKS endpoint must be exact loopback".into()));
        }
        validate_loopback_url(&self.config.neutrino_url)?;
        if self.config.http_port == 0 {
            return Err(Error::Config("orderbook watcher port must not be 0".into()));
        }
        // Enforce exact loopback bind via env even if config.toml is edited.
        self.config.http_host = "127.0.0.1".into();

        let data = self
            .config
            .data_dir
            .clone()
            .unwrap_or_else(jm_data_dir);
        ensure_dir(&data).map_err(Error::Io)?;
        self.config.data_dir = Some(data.clone());

        // Squatter check (C3): reap our own stale watcher, then refuse any
        // remaining listener — a forged order book must never be served
        // as if it were ours.
        let _ = reap_stale_pid(&data.join("orderbook-watcher.pid"), &self.config.binary);
        for _ in 0..20 {
            if !tcp_port_open("127.0.0.1", self.config.http_port) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if tcp_port_open("127.0.0.1", self.config.http_port) {
            let e = Error::PortInUse(self.config.http_port);
            self.last_error = Some(format!(
                "orderbook watcher port {} held by another program; refusing to use it",
                self.config.http_port
            ));
            logutil::notice("orderbook", "watcher port held by another program — fail-closed");
            return Err(e);
        }

        let config_file = data.join("config.toml");
        let mut args = self.config.args.clone();
        let mut binary = self.config.binary.clone();

        // Env from Scripts layout (or synthetic Scripts hint when binary is python.exe).
        let mut env = portable_jmwalletd_env(&sibling_jmwalletd_hint(&binary));
        if env.is_empty() {
            env = portable_jmwalletd_env(&binary);
        }
        if env.is_empty() {
            if let Some(python_home) = binary.parent() {
                if python_home
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("python"))
                {
                    let fake = python_home.join("Scripts").join("jmwalletd.exe");
                    env = portable_jmwalletd_env(&fake);
                }
            }
        }

        env.push(("JOINMARKET_DATA_DIR".into(), data.display().to_string()));
        env.push((
            "JOINMARKET_CONFIG_FILE".into(),
            config_file.display().to_string(),
        ));
        env.push((
            "ORDERBOOK_WATCHER__HTTP_HOST".into(),
            self.config.http_host.clone(),
        ));
        env.push((
            "ORDERBOOK_WATCHER__HTTP_PORT".into(),
            self.config.http_port.to_string(),
        ));
        env.push(("TOR__SOCKS_HOST".into(), self.config.tor_socks_host.clone()));
        env.push((
            "TOR__SOCKS_PORT".into(),
            self.config.tor_socks_port.to_string(),
        ));
        env.push((
            "NETWORK_CONFIG__NETWORK".into(),
            self.config.network.clone(),
        ));

        let log_dir = data.join("proc-logs");
        let workdir = self.config.workdir.clone().or_else(|| {
            portable_runtime_root(&binary)
                .map(|root| root.join("python"))
                .or_else(|| {
                    binary.parent().map(|p| {
                        if p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.eq_ignore_ascii_case("Scripts"))
                        {
                            p.parent().unwrap_or(p).to_path_buf()
                        } else {
                            p.to_path_buf()
                        }
                    })
                })
        });

        // Prefer python.exe -m so Scripts shebangs never matter on OOB installs.
        // Skip when args already contain `-m` (resolver already chose module launch).
        if !args.iter().any(|a| a == "-m") {
            if let Some((py, mod_args)) =
                portable_python_module_command(&binary, "orderbook_watcher.main")
            {
                let mut wrapped = mod_args;
                wrapped.extend(args);
                args = wrapped;
                binary = py;
                logutil::event(
                    "orderbook",
                    "launching via portable python.exe -m orderbook_watcher.main (Scripts shebang bypass)",
                );
            }
        }

        let proc_cfg = ProcessConfig {
            binary,
            args,
            workdir,
            env,
            log_dir: Some(log_dir),
            pid_file: Some(data.join("orderbook-watcher.pid")),
        };

        match ManagedProcess::spawn("orderbook-watcher", proc_cfg).await {
            Ok(proc) => {
                self.process = Some(proc);
                self.started_socks = Some(format!(
                    "{}:{}",
                    self.config.tor_socks_host, self.config.tor_socks_port
                ));
                self.started_network = Some(self.config.network.trim().to_ascii_lowercase());
                self.last_error = None;
                logutil::event(
                    "orderbook",
                    &format!(
                        "started orderbook_watcher (loopback {}:{})",
                        self.config.http_host, self.config.http_port
                    ),
                );
                Ok(())
            }
            Err(e) => {
                self.last_error = Some(logutil::scrub_for_log(&e.to_string()));
                Err(e)
            }
        }
    }

    pub async fn start_and_wait_ready(&mut self, timeout: Duration) -> Result<()> {
        self.start().await?;
        let client = OrderbookClient::new(OrderbookClientConfig {
            watcher_base_url: self.config.base_url(),
            jm_proxy_base_url: None,
            timeout: Duration::from_secs(3),
        })?;
        let started = tokio::time::Instant::now();
        loop {
            let alive = self.is_running().await;
            if !alive {
                self.process = None;
                let e = Error::Process("orderbook_watcher exited during startup".into());
                self.last_error = Some(e.to_string());
                return Err(e);
            }
            if client.watcher_healthy().await {
                let pid = self.process.as_ref().and_then(|p| p.id());
                if listener_ownership(self.config.http_port, pid)
                    == ListenerOwnership::Foreign
                {
                    if let Some(mut p) = self.process.take() {
                        let _ = p.stop(Duration::from_secs(3)).await;
                    }
                    let e = Error::PortInUse(self.config.http_port);
                    self.last_error = Some(
                        "orderbook watcher port is held by another program; refusing its book"
                            .into(),
                    );
                    return Err(e);
                }
                self.last_error = None;
                self.restarts.record_success();
                return Ok(());
            }
            if started.elapsed() > timeout {
                // Watcher may need longer to fetch the first book; /health
                // can lag. Keep the process; surface starting state rather
                // than hard-fail sync.
                let e = Error::Process("timed out waiting for orderbook watcher".into());
                self.last_error = Some(format!("orderbook_watcher started but not healthy yet: {e}"));
                return Err(e);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Tor SOCKS endpoint the running watcher was started with.
    pub fn started_socks(&self) -> Option<&str> {
        self.started_socks.as_deref()
    }

    /// Network the running watcher was started with.
    pub fn started_network(&self) -> Option<&str> {
        self.started_network.as_deref()
    }

    pub async fn stop(&mut self) -> Result<()> {
        self.started_socks = None;
        self.started_network = None;
        if let Some(mut proc) = self.process.take() {
            logutil::event("orderbook", "stopping orderbook_watcher");
            proc.stop(Duration::from_secs(5)).await?;
        }
        Ok(())
    }
}

/// When the watcher binary is `…/Scripts/jm-orderbook-watcher.exe`, portable env
/// helpers expect a jmwalletd-like Scripts path — reuse the same file for PATH.
fn sibling_jmwalletd_hint(watcher_binary: &Path) -> PathBuf {
    if let Some(scripts) = watcher_binary.parent() {
        let jm = scripts.join("jmwalletd.exe");
        if jm.is_file() {
            return jm;
        }
        let jm = scripts.join("jmwalletd");
        if jm.is_file() {
            return jm;
        }
    }
    watcher_binary.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_rewrites_wildcard_bind() {
        let mut cfg = OrderbookWatcherConfig::default();
        cfg.http_host = "0.0.0.0".into();
        cfg.http_port = 8000;
        assert_eq!(cfg.base_url(), "http://127.0.0.1:8000");
    }

    #[tokio::test]
    async fn squatted_watcher_port_is_refused() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("fake-watcher");
        std::fs::write(&script, b"#!/bin/sh\nsleep 5\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut cfg = OrderbookWatcherConfig::default();
        cfg.binary = script;
        cfg.http_port = port;
        cfg.data_dir = Some(dir.path().join("jm"));
        let mut daemon = OrderbookWatcherDaemon::new(cfg);
        // Resolver may replace the binary if a real watcher is installed;
        // either way the squatted port must be refused before spawn.
        let err = daemon.start().await.unwrap_err();
        assert!(matches!(err, Error::PortInUse(p) if p == port), "{err:?}");
        assert!(!daemon.is_running().await);
        drop(listener);
    }

    #[test]
    fn default_is_loopback_8000() {
        let cfg = OrderbookWatcherConfig::default();
        assert_eq!(cfg.http_host, "127.0.0.1");
        assert_eq!(cfg.http_port, 8000);
    }
}
