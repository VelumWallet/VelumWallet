//! Process-management hooks for JoinMarket NG `jmwalletd`.
//!
//! The daemon stays a **separate** program (do not merge into the GUI binary).
//! On Windows the preferred layout is the portable runtime assembled under
//! `runtime/jmwalletd-runtime` (resolved via `python/Scripts/jmwalletd.exe`,
//! launched as `python/python.exe -m jmwalletd.cli` so setuptools shebangs never
//! matter). `JMWALLETD_BINARY` may still override.
//!
//! The daemon binds loopback only, on a random port per launch, with TLS
//! by default: `--no-tls` plain HTTP is a debug-build, non-mainnet
//! convenience only and is stripped in release builds / on mainnet
//! (audit C4). A pre-existing listener on the daemon port is refused,
//! never adopted — wallet passwords/seeds are only ever sent to a process
//! this app spawned and identity-checked (audit C3). Dedicated data
//! directory under the app runtime tree — never a shared personal
//! JoinMarket directory. Package metadata for jmwalletd/jmcore declares
//! GPL-3.0; keep license notices with the separate runtime.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::jm_client::{JmClient, JmClientConfig, DEFAULT_JMWALLETD_PORT};
use crate::logutil;
use crate::process::{
    binary_display_name, free_loopback_port, is_loopback_host, listener_ownership, reap_stale_pid,
    tcp_port_open, validate_loopback_url, write_private_file, ListenerOwnership, ManagedProcess,
    ProcessConfig,
};
use crate::runtime_paths::{
    ensure_dir, jm_data_dir, portable_jmwalletd_env, portable_python_module_command,
    resolve_binary, RuntimeBinary,
};
use crate::supervisor::{ComponentState, ComponentStatus, Failure};

/// Remove a stale JoinMarket `wallets/wallet-operation.lock` left behind by
/// a crashed or force-closed `jmwalletd`.
///
/// Safety: if `jmwalletd.pid` in `data_dir` still names a live process,
/// the lock is left untouched. Symlinks are never followed or removed.
pub fn cleanup_stale_wallet_operation_lock(data_dir: &Path) -> bool {
    let pid_file = data_dir.join("jmwalletd.pid");
    if let Ok(raw) = std::fs::read_to_string(&pid_file) {
        if let Ok(pid) = raw.trim().parse::<u32>() {
            if crate::process::pid_alive(pid) {
                return false;
            }
        }
    }
    let lock_path = data_dir.join("wallets").join("wallet-operation.lock");
    match std::fs::symlink_metadata(&lock_path) {
        Ok(meta) if meta.file_type().is_file() => {
            if std::fs::remove_file(&lock_path).is_ok() {
                logutil::notice("jmwalletd", "removed stale wallet-operation.lock");
                return true;
            }
            false
        }
        _ => false,
    }
}

/// How to launch a local `jmwalletd`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JmDaemonConfig {
    pub binary: PathBuf,
    pub args: Vec<String>,
    pub workdir: Option<PathBuf>,
    /// Base URL used for readiness probes and the API client.
    pub base_url: String,
    /// Data directory passed through when set (`--data-dir`).
    pub data_dir: Option<PathBuf>,
    /// Prefer plain HTTP on loopback (`--no-tls`) for tightly controlled local use.
    pub no_tls: bool,
    /// Neutrino REST URL written into the managed config.toml.
    #[serde(default = "default_neutrino_url")]
    pub neutrino_url: String,
    /// Tor SOCKS host for the managed config.toml.
    #[serde(default = "default_socks_host")]
    pub tor_socks_host: String,
    /// Tor SOCKS port for the managed config.toml.
    #[serde(default = "default_socks_port")]
    pub tor_socks_port: u16,
    /// JoinMarket / Bitcoin network name (`signet` for current development).
    #[serde(default = "default_network")]
    pub network: String,
    /// Neutrino TLS cert to pin in the managed config (discovered beside
    /// the JM data dir when unset).
    #[serde(default)]
    pub neutrino_tls_cert: Option<PathBuf>,
    /// Neutrino auth-token file for the managed config (discovered beside
    /// the JM data dir when unset).
    #[serde(default)]
    pub neutrino_auth_token_file: Option<PathBuf>,
    /// Explicit `[wallet] scan_start_height` for a pending recovery /
    /// rescan-older override. `None` (the normal state) writes no such
    /// key: a leftover value would override every wallet's creation
    /// height, so it is only ever set while that scan is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_start_height: Option<u64>,
}

fn default_neutrino_url() -> String {
    "https://127.0.0.1:8334".into()
}

/// Networks this wallet will ever write into a daemon config. Anything
/// else (including TOML-injection attempts) is refused (audit C8).
pub fn validate_network_name(network: &str) -> Result<()> {
    if matches!(
        network,
        "mainnet" | "bitcoin" | "signet" | "testnet" | "regtest"
    ) {
        Ok(())
    } else {
        Err(Error::Config("unknown network name".into()))
    }
}

fn is_mainnet_like(network: &str) -> bool {
    matches!(network, "mainnet" | "bitcoin")
}

/// Escape a string for a TOML basic string value.
fn toml_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}
fn default_socks_host() -> String {
    "127.0.0.1".into()
}
fn default_socks_port() -> u16 {
    9050
}
fn default_network() -> String {
    "signet".into()
}

impl Default for JmDaemonConfig {
    fn default() -> Self {
        let binary = resolve_binary(RuntimeBinary::JmWalletd)
            .unwrap_or_else(|| PathBuf::from("jmwalletd"));
        Self {
            binary,
            args: vec![],
            workdir: None,
            base_url: format!("https://127.0.0.1:{DEFAULT_JMWALLETD_PORT}"),
            data_dir: Some(jm_data_dir()),
            // TLS by default (C4); no_tls is honoured only in debug
            // builds on non-mainnet networks.
            no_tls: false,
            neutrino_url: default_neutrino_url(),
            tor_socks_host: default_socks_host(),
            tor_socks_port: default_socks_port(),
            network: default_network(),
            neutrino_tls_cert: None,
            neutrino_auth_token_file: None,
            scan_start_height: None,
        }
    }
}

impl JmDaemonConfig {
    /// Bind host for the daemon (always loopback for this wallet).
    pub fn listen_host(&self) -> &'static str {
        "127.0.0.1"
    }

    pub fn listen_port(&self) -> u16 {
        validate_loopback_url(&self.base_url)
            .ok()
            .and_then(|u| u.port())
            .unwrap_or(DEFAULT_JMWALLETD_PORT)
    }

    /// Plain HTTP only in debug builds on non-mainnet networks (C4).
    pub fn effective_no_tls(&self) -> bool {
        self.no_tls && cfg!(debug_assertions) && !is_mainnet_like(&self.network)
    }
}

/// Marker comment proving a `config.toml` is the app-managed Signet file.
const MANAGED_CONFIG_MARKER: &str = "# Managed by Privacy Wallet for local Signet.";

/// Neutrino URL to write into the managed `config.toml`: exact-loopback
/// URLs pass through unchanged (HTTPS is never downgraded to HTTP, audit
/// C4/C8); anything else is returned trimmed for the writer to reject.
pub fn managed_signet_neutrino_url(neutrino_url: &str) -> String {
    neutrino_url.trim().to_string()
}

/// Discover `tls.cert` / `auth_token` in a Neutrino data dir beside the
/// JM data dir (`../neutrino[-network]/`), as written by neutrinod.
fn discover_neutrino_auth_files(
    jm_data_dir: &Path,
    network: &str,
) -> Option<(PathBuf, PathBuf)> {
    let parent = jm_data_dir.parent()?;
    // Signet keeps the legacy "neutrino" directory name; every other network
    // (mainnet, testnet, regtest) uses its own "neutrino-<network>" directory
    // and must NEVER pick up Signet's TLS cert or auth token.
    let candidates: Vec<String> = if network == "signet" {
        vec!["neutrino".to_string(), "neutrino-signet".to_string()]
    } else {
        vec![format!("neutrino-{network}")]
    };
    for name in candidates {
        let dir = parent.join(name);
        let cert = dir.join("tls.cert");
        let token = dir.join("auth_token");
        if cert.is_file() && token.is_file() {
            return Some((cert, token));
        }
    }
    None
}

/// Write the managed `config.toml` (Neutrino + local Tor), validating and
/// TOML-escaping every interpolated value (audit C8). No seeds, passwords,
/// or token *values* — only paths to the daemon-issued cert/token files.
pub fn write_managed_config(
    data_dir: &Path,
    neutrino_url: &str,
    socks_host: &str,
    socks_port: u16,
    network: &str,
    neutrino_auth: Option<(&Path, &Path)>,
) -> Result<PathBuf> {
    write_managed_config_with_scan(
        data_dir,
        neutrino_url,
        socks_host,
        socks_port,
        network,
        neutrino_auth,
        None,
    )
}

/// Like [`write_managed_config`], additionally writing
/// `[wallet] scan_start_height` when a recovery/rescan override is
/// pending. The value is validated against the network floor; the
/// marker, pinned `[taker]` verification, and foreign-file refusal
/// are identical either way.
#[allow(clippy::too_many_arguments)]
pub fn write_managed_config_with_scan(
    data_dir: &Path,
    neutrino_url: &str,
    socks_host: &str,
    socks_port: u16,
    network: &str,
    neutrino_auth: Option<(&Path, &Path)>,
    scan_start_height: Option<u64>,
) -> Result<PathBuf> {
    validate_network_name(network)?;
    if let Some(height) = scan_start_height {
        let floor = match network {
            "mainnet" | "bitcoin" => 481_824,
            "testnet" => 834_624,
            _ => 1,
        };
        if height < floor || height > 10_000_000 {
            return Err(Error::Config(
                "scan_start_height is outside the valid range for this network".into(),
            ));
        }
    }
    if !is_loopback_host(socks_host) || socks_port == 0 {
        return Err(Error::Config(
            "Tor SOCKS endpoint for JM config must be exact loopback".into(),
        ));
    }
    let neutrino_url = managed_signet_neutrino_url(neutrino_url);
    validate_loopback_url(&neutrino_url)?;
    ensure_dir(data_dir).map_err(Error::Io)?;
    let path = data_dir.join("config.toml");
    // Preserve-or-refuse (A5): never silently overwrite a config this app
    // did not write. A managed file (marker present) is rewritten whole
    // so pinned policy cannot drift; a foreign file stops JM start with
    // a clear error instead of being clobbered or trusted.
    if path.is_file() {
        let existing = std::fs::read_to_string(&path).map_err(Error::Io)?;
        if !existing.contains(MANAGED_CONFIG_MARKER) {
            return Err(Error::Config(
                "existing JoinMarket config.toml was not written by this app; refusing to overwrite or trust it. Move it aside and restart backends.".into(),
            ));
        }
    }
    // Pinned taker policy (A5): network-aware values matching Mix preview and
    // jmcore.settings.TakerSettings ([taker]).
    let policy = crate::mix::PinnedTakerPolicy::for_network_name(network);
    let policy_lines = policy.config_lines().join("\n");
    let auth_lines = match neutrino_auth {
        Some((cert, token)) => format!(
            "neutrino_tls_cert = \"{}\"\nneutrino_auth_token_file = \"{}\"\n",
            toml_escape(&cert.display().to_string()),
            toml_escape(&token.display().to_string())
        ),
        None => String::new(),
    };
    let wallet_lines = match scan_start_height {
        Some(height) => format!("[wallet]\nscan_start_height = {height}\n\n"),
        None => String::new(),
    };
    let body = format!(
        "{MANAGED_CONFIG_MARKER} Do not put seeds or wallet secrets here.\n\
         # jmwalletd remains a separate JoinMarket NG program (see docs/BACKENDS.md).\n\
         # orderbook_watcher is loopback-only and is started by the wallet after Tor.\n\
         \n\
         [bitcoin]\n\
         backend_type = \"neutrino\"\n\
         neutrino_url = \"{}\"\n\
         {auth_lines}\
         \n\
         [tor]\n\
         socks_host = \"{}\"\n\
         socks_port = {socks_port}\n\
         control_enabled = false\n\
         \n\
         [network_config]\n\
         network = \"{}\"\n\
         \n\
         [orderbook_watcher]\n\
         http_host = \"127.0.0.1\"\n\
         http_port = 8000\n\
         \n\
         {wallet_lines}[taker]\n\
         {policy_lines}\n",
        toml_escape(&neutrino_url),
        toml_escape(socks_host),
        toml_escape(network),
    );
    // Verify before writing and read back after: a config that does not
    // carry the pinned policy must never reach the daemon (A5).
    policy.verify_config_text(&body)?;
    write_private_file(&path, body.as_bytes()).map_err(Error::Io)?;
    let written = std::fs::read_to_string(&path).map_err(Error::Io)?;
    policy.verify_config_text(&written)?;
    // Read-back: the scan override is present exactly when pending,
    // and absent on every normal startup (no stale override).
    match scan_start_height {
        Some(height) => {
            if !written.contains(&format!("[wallet]\nscan_start_height = {height}\n")) {
                return Err(Error::Config(
                    "managed config did not carry the pending scan start height".into(),
                ));
            }
        }
        None => {
            if written.contains("scan_start_height") {
                return Err(Error::Config(
                    "managed config carries a stale scan start height".into(),
                ));
            }
        }
    }
    Ok(path)
}

/// Write a minimal managed `config.toml` for loopback Neutrino + local Tor,
/// discovering the Neutrino cert/token files beside the JM data dir.
pub fn write_loopback_signet_config(
    data_dir: &Path,
    neutrino_url: &str,
    socks_host: &str,
    socks_port: u16,
    network: &str,
) -> Result<PathBuf> {
    let discovered = discover_neutrino_auth_files(data_dir, network);
    write_managed_config(
        data_dir,
        neutrino_url,
        socks_host,
        socks_port,
        network,
        discovered
            .as_ref()
            .map(|(cert, token)| (cert.as_path(), token.as_path())),
    )
}

/// Managed `jmwalletd` child process plus a ready-made API client config.
pub struct JmDaemon {
    process: Option<ManagedProcess>,
    config: JmDaemonConfig,
    last_error: Option<String>,
    /// Scan override the running daemon actually loaded at start
    /// (`Some(None)` = started with no override). Settings are read
    /// at daemon start, so a changed desired value needs a restart
    /// before it can take effect.
    applied_scan_start_height: Option<Option<u64>>,
    /// Tor SOCKS endpoint (host:port) and network the running daemon
    /// loaded from the managed config at start. Config structs are updated
    /// when Tor rerandomizes its port or the network changes, but a running
    /// daemon keeps the values it started with.
    started_socks: Option<String>,
    started_network: Option<String>,
}

impl JmDaemon {
    pub fn new(config: JmDaemonConfig) -> Self {
        Self {
            process: None,
            config,
            last_error: None,
            applied_scan_start_height: None,
            started_socks: None,
            started_network: None,
        }
    }

    pub fn config(&self) -> &JmDaemonConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut JmDaemonConfig {
        &mut self.config
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn clear_error(&mut self) {
        self.last_error = None;
    }

    /// Tor SOCKS endpoint the running daemon was started with.
    pub fn started_socks(&self) -> Option<&str> {
        self.started_socks.as_deref()
    }

    /// Network the running daemon was started with.
    pub fn started_network(&self) -> Option<&str> {
        self.started_network.as_deref()
    }

    /// Scan override loaded by the running daemon, if it is running.
    pub fn applied_scan_start_height(&self) -> Option<Option<u64>> {
        self.applied_scan_start_height
    }

    /// True when the daemon is running with a scan override different
    /// from the desired one and must restart before wallet work.
    pub fn scan_override_needs_restart(&self, desired: Option<u64>) -> bool {
        matches!(self.applied_scan_start_height, Some(applied) if applied != desired)
    }

    /// Refresh binary from resolver when still using a placeholder name.
    pub fn refresh_binary_from_resolver(&mut self) {
        if let Some(bin) = resolve_binary(RuntimeBinary::JmWalletd) {
            self.config.binary = bin;
        }
    }

    /// Ensure data dir + managed config.toml exist for Signet loopback.
    pub fn prepare_data_dir(&mut self) -> Result<PathBuf> {
        let data = self
            .config
            .data_dir
            .clone()
            .unwrap_or_else(jm_data_dir);
        self.config.data_dir = Some(data.clone());
        let discovered = discover_neutrino_auth_files(&data, &self.config.network);
        let cert = self
            .config
            .neutrino_tls_cert
            .clone()
            .or_else(|| discovered.as_ref().map(|(c, _)| c.clone()));
        let token = self
            .config
            .neutrino_auth_token_file
            .clone()
            .or_else(|| discovered.as_ref().map(|(_, t)| t.clone()));
        let auth = match (&cert, &token) {
            (Some(c), Some(t)) => Some((c.as_path(), t.as_path())),
            _ => None,
        };
        write_managed_config_with_scan(
            &data,
            &self.config.neutrino_url,
            &self.config.tor_socks_host,
            self.config.tor_socks_port,
            &self.config.network,
            auth,
            self.config.scan_start_height,
        )?;
        logutil::event("jmwalletd", "prepared managed config");
        Ok(data)
    }

    /// Build a client aimed at this daemon.
    ///
    /// When the daemon's TLS cert file is discoverable in its data dir,
    /// the client pins exactly that cert and invalid-cert acceptance is
    /// off (A4). The cert file name in the bundled daemon still needs
    /// Windows runtime confirmation; until a cert is found, identity
    /// rests on the random port + listener-ownership check and
    /// loopback-only invalid-cert acceptance for the self-signed cert.
    pub fn client(&self) -> Result<JmClient> {
        validate_loopback_url(&self.config.base_url)?;
        let cfg = JmClientConfig {
            base_url: self.config.base_url.clone(),
            accept_invalid_certs: !self.config.effective_no_tls(),
            timeout: Duration::from_secs(30),
        };
        if !self.config.effective_no_tls() {
            if let Some(data) = self.config.data_dir.as_deref() {
                for candidate in [
                    data.join("tls.cert"),
                    data.join("cert.pem"),
                    data.join("ssl").join("cert.pem"),
                    data.join("ssl").join("tls.cert"),
                    data.join("tls").join("cert.pem"),
                    data.join("tls").join("tls.cert"),
                ] {
                    if std::fs::symlink_metadata(&candidate)
                        .map(|m| m.file_type().is_file())
                        .unwrap_or(false)
                    {
                        if let Ok(pem) = std::fs::read(&candidate) {
                            if let Ok(client) =
                                JmClient::with_pinned_certificate(cfg.clone(), &pem)
                            {
                                return Ok(client);
                            }
                        }
                    }
                }
            }
            if !cfg!(debug_assertions) {
                return Err(Error::Config(
                    "JoinMarket TLS certificate not found for pinning; refusing unverified HTTPS"
                        .into(),
                ));
            }
        }
        JmClient::new(cfg)
    }

    /// Whether the configured (or resolved) binary exists.
    pub fn binary_present(&self) -> bool {
        resolve_binary(RuntimeBinary::JmWalletd).is_some()
            || crate::process::binary_available(&self.config.binary)
    }

    /// Start `jmwalletd` if not running.
    pub async fn start(&mut self) -> Result<()> {
        if let Some(proc) = self.process.as_mut() {
            if proc.is_running().await {
                return Ok(());
            }
        }
        self.refresh_binary_from_resolver();
        if !self.binary_present() {
            let msg = String::from("jmwalletd not installed");
            self.last_error = Some(msg.clone());
            return Err(Error::BinaryNotFound(binary_display_name(
                &self.config.binary,
            )));
        }
        // Validate everything that reaches the daemon/config (C8), and
        // enforce TLS outside debug non-mainnet (C4) even if a caller set
        // no_tls=true.
        validate_network_name(&self.config.network)?;
        validate_loopback_url(&self.config.neutrino_url)?;
        validate_loopback_url(&self.config.base_url)?;
        if !is_loopback_host(&self.config.tor_socks_host) {
            return Err(Error::Config("Tor SOCKS host must be exact loopback".into()));
        }
        if self.config.no_tls && !self.config.effective_no_tls() {
            logutil::notice(
                "jmwalletd",
                "ignoring no_tls outside debug non-mainnet; TLS required",
            );
            self.config.no_tls = false;
        }
        let effective_no_tls = self.config.effective_no_tls();

        let data = match self.prepare_data_dir() {
            Ok(d) => d,
            Err(e) => {
                self.last_error = Some(logutil::scrub_for_log(&e.to_string()));
                return Err(e);
            }
        };

        // Random port per launch (C3): the well-known 28183 is squattable
        // and a squatter would receive the wallet password/seed. An
        // explicit custom port is kept but still squatter-checked below.
        let mut port = self.config.listen_port();
        if port == DEFAULT_JMWALLETD_PORT {
            port = free_loopback_port().ok_or_else(|| {
                Error::BackendUnavailable("no free loopback port for jmwalletd".into())
            })?;
        }
        // Reap our own stale daemon first (identity-verified), then refuse
        // any remaining listener: never probe, let alone POST secrets to,
        // a process we did not spawn.
        let _ = reap_stale_pid(&data.join("jmwalletd.pid"), &self.config.binary);
        for _ in 0..20 {
            if !tcp_port_open("127.0.0.1", port) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if tcp_port_open("127.0.0.1", port) {
            let e = Error::PortInUse(port);
            self.last_error = Some(format!(
                "jmwalletd port {port} held by another program; refusing to use it"
            ));
            logutil::notice("jmwalletd", "daemon port held by another program — fail-closed");
            return Err(e);
        }
        // Safe stale lock cleanup: after confirming no live managed jmwalletd
        // is running for this data dir, remove any leftover wallet-operation.lock
        // from a previous crash or force-close so wallet unlock isn't wedged.
        let _ = cleanup_stale_wallet_operation_lock(&data);
        self.config.base_url = format!(
            "{}://127.0.0.1:{port}",
            if effective_no_tls { "http" } else { "https" }
        );

        // Our bind/TLS/data-dir arguments win over any caller-supplied ones.
        let mut args: Vec<String> = Vec::new();
        let mut it = self.config.args.iter();
        while let Some(a) = it.next() {
            if matches!(
                a.as_str(),
                "--host" | "--port" | "--data-dir" | "--config-file"
            ) {
                let _ = it.next();
                continue;
            }
            if a == "--no-tls" || a.starts_with("--host=") || a.starts_with("--port=") {
                continue;
            }
            args.push(a.clone());
        }
        args.push("--host".into());
        args.push(self.config.listen_host().into());
        args.push("--port".into());
        args.push(port.to_string());
        if effective_no_tls {
            args.push("--no-tls".into());
        }
        args.push("--data-dir".into());
        args.push(data.display().to_string());
        let config_file = data.join("config.toml");
        args.push("--config-file".into());
        args.push(config_file.display().to_string());

        // Derive PYTHONHOME/PATH from the Scripts entry before optionally
        // switching the spawn target to python.exe -m (shebang-safe OOB path).
        let mut env = portable_jmwalletd_env(&self.config.binary);
        env.push(("JOINMARKET_DATA_DIR".into(), data.display().to_string()));
        // No JMWALLETD_NO_TLS env: the --no-tls arg above is the only
        // switch, and only in debug non-mainnet. (Child env scrubbing
        // would drop it anyway.)

        let log_dir = data.join("proc-logs");
        let workdir = self.config.workdir.clone().or_else(|| {
            use crate::runtime_paths::portable_runtime_root;
            portable_runtime_root(&self.config.binary).map(|root| root.join("python"))
        });

        let mut binary = self.config.binary.clone();
        // Prefer `python.exe -m jmwalletd.cli` so baked Scripts/*.exe shebangs
        // (`#!C:\src\jmwalletd-runtime\...`) never matter on OOB installs.
        // The `jmwalletd` package has no `__main__.py` upstream (console entry is
        // `jmwalletd.cli:main`), so bare `-m jmwalletd` exits immediately.
        // Non-portable / PATH jmwalletd entries keep spawning the resolved binary.
        if let Some((py, mod_args)) = portable_python_module_command(&binary, "jmwalletd.cli") {
            let mut wrapped = mod_args;
            wrapped.extend(args);
            args = wrapped;
            binary = py;
            logutil::event(
                "jmwalletd",
                "launching via portable python.exe -m jmwalletd.cli (Scripts shebang bypass)",
            );
        }

        let proc_cfg = ProcessConfig {
            binary,
            args,
            workdir,
            env,
            log_dir: Some(log_dir.clone()),
            pid_file: Some(data.join("jmwalletd.pid")),
        };
        match ManagedProcess::spawn("jmwalletd", proc_cfg).await {
            Ok(proc) => {
                self.process = Some(proc);
                self.last_error = None;
                self.applied_scan_start_height = Some(self.config.scan_start_height);
                self.started_socks = Some(format!(
                    "{}:{}",
                    self.config.tor_socks_host, self.config.tor_socks_port
                ));
                self.started_network = Some(self.config.network.trim().to_ascii_lowercase());
                Ok(())
            }
            Err(e) => {
                self.last_error = Some(logutil::scrub_for_log(&e.to_string()));
                Err(e)
            }
        }
    }

    /// Start and wait until `/api/v1/session` responds **from our child**:
    /// child exit fails immediately, and a foreign listener owning the
    /// port at readiness is refused (audit C3).
    pub async fn start_and_wait_ready(&mut self, timeout: Duration) -> Result<()> {
        self.start().await?;
        let mut client = self.client().ok();
        let port = self.config.listen_port();
        let started = tokio::time::Instant::now();
        loop {
            let alive = match self.process.as_mut() {
                Some(p) => p.is_running().await,
                None => false,
            };
            if !alive {
                self.process = None;
                let e = Error::Process("jmwalletd exited during startup".into());
                self.last_error = Some(e.to_string());
                return Err(e);
            }
            if client.is_none() {
                client = self.client().ok();
            }
            if let Some(ref c) = client {
                if c.session().await.is_ok() {
                let pid = self.process.as_ref().and_then(|p| p.id());
                if listener_ownership(port, pid) == ListenerOwnership::Foreign {
                    if let Some(mut p) = self.process.take() {
                        let _ = p.stop(Duration::from_secs(3)).await;
                    }
                    let e = Error::PortInUse(port);
                    self.last_error = Some(
                        "jmwalletd port is held by another program; refusing to send credentials"
                            .into(),
                    );
                    return Err(e);
                }
                self.last_error = None;
                return Ok(());
                }
            }
            if started.elapsed() > timeout {
                let e = Error::Process("timed out waiting for jmwalletd readiness".into());
                self.last_error = Some(format!("jmwalletd started but API not ready: {e}"));
                return Err(e);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    pub async fn stop(&mut self) -> Result<()> {
        self.applied_scan_start_height = None;
        self.started_socks = None;
        self.started_network = None;
        if let Some(mut proc) = self.process.take() {
            proc.stop(Duration::from_secs(8)).await?;
        }
        Ok(())
    }

    pub async fn is_running(&mut self) -> bool {
        let running = match self.process.as_mut() {
            Some(p) => p.is_running().await,
            None => false,
        };
        if !running {
            self.applied_scan_start_height = None;
            self.started_socks = None;
            self.started_network = None;
        }
        running
    }

    /// UI-facing status. Missing binary → clear not-installed (CoinJoin unavailable).
    pub async fn status(&mut self) -> ComponentStatus {
        if self.is_running().await {
            return ComponentStatus::new("jmwalletd", ComponentState::Running, "daemon running");
        }
        if !self.binary_present() {
            return ComponentStatus::new(
                "jmwalletd",
                ComponentState::Stopped,
                "not installed (CoinJoin unavailable until portable jmwalletd is present)",
            );
        }
        if let Some(err) = &self.last_error {
            return ComponentStatus::new(
                "jmwalletd",
                ComponentState::Failed,
                "failed to start (CoinJoin unavailable)",
            )
            .with_failure(Some(Failure {
                code: "jmwalletd.start_failed".into(),
                message: logutil::scrub_for_log(err),
            }));
        }
        ComponentStatus::new("jmwalletd", ComponentState::Stopped, "not running")
    }
}

#[cfg(test)]
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;


    #[test]
    fn discover_neutrino_auth_files_isolates_mainnet_from_signet() {
        let root = std::env::temp_dir().join(format!(
            "pw-jm-auth-iso-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let signet_n = root.join("neutrino");
        let mainnet_n = root.join("neutrino-mainnet");
        let jm_mainnet = root.join("jm-mainnet");
        std::fs::create_dir_all(&signet_n).unwrap();
        std::fs::create_dir_all(&jm_mainnet).unwrap();
        std::fs::write(signet_n.join("tls.cert"), "signet-cert").unwrap();
        std::fs::write(signet_n.join("auth_token"), "signet-token").unwrap();

        // Mainnet must NOT fall back to Signet's "neutrino/" directory.
        assert!(discover_neutrino_auth_files(&jm_mainnet, "mainnet").is_none());

        // Once neutrino-mainnet/ has its own files, Mainnet discovers them.
        std::fs::create_dir_all(&mainnet_n).unwrap();
        std::fs::write(mainnet_n.join("tls.cert"), "mainnet-cert").unwrap();
        std::fs::write(mainnet_n.join("auth_token"), "mainnet-token").unwrap();
        let (cert, token) = discover_neutrino_auth_files(&jm_mainnet, "mainnet").unwrap();
        assert_eq!(cert, mainnet_n.join("tls.cert"));
        assert_eq!(token, mainnet_n.join("auth_token"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn managed_config_scan_override_only_while_pending() {
        let dir = TempDir::new().unwrap();
        // Pending recovery: override present, policy still pinned.
        let path = write_managed_config_with_scan(
            dir.path(), "https://127.0.0.1:8334", "127.0.0.1", 9050, "signet", None,
            Some(300_000),
        ).unwrap();
        let body = fs::read_to_string(&path).unwrap();
        assert!(body.contains("[wallet]\nscan_start_height = 300000\n"), "{body}");
        assert!(body.contains(MANAGED_CONFIG_MARKER));
        crate::mix::PinnedTakerPolicy::for_network_name("signet").verify_config_text(&body).unwrap();
        // Normal rewrite afterwards: override gone (no stale value).
        let path = write_managed_config(
            dir.path(), "https://127.0.0.1:8334", "127.0.0.1", 9050, "signet", None,
        ).unwrap();
        let body = fs::read_to_string(&path).unwrap();
        assert!(!body.contains("scan_start_height"), "{body}");
        crate::mix::PinnedTakerPolicy::for_network_name("signet").verify_config_text(&body).unwrap();
        // Out-of-range heights refuse, per network floor.
        assert!(write_managed_config_with_scan(
            dir.path(), "https://127.0.0.1:8334", "127.0.0.1", 9050, "mainnet", None, Some(100),
        ).is_err());
        assert!(write_managed_config_with_scan(
            dir.path(), "https://127.0.0.1:8334", "127.0.0.1", 9050, "signet", None, Some(0),
        ).is_err());
        assert!(write_managed_config_with_scan(
            dir.path(), "https://127.0.0.1:8334", "127.0.0.1", 9050, "mainnet", None,
            Some(481_824),
        ).is_ok());
        // A foreign config is still refused, override or not.
        let dir2 = TempDir::new().unwrap();
        fs::write(dir2.path().join("config.toml"), "[wallet]\nscan_start_height = 1\n").unwrap();
        assert!(write_managed_config_with_scan(
            dir2.path(), "https://127.0.0.1:8334", "127.0.0.1", 9050, "signet", None,
            Some(300_000),
        ).is_err());
    }

    #[test]
    fn write_loopback_config_contains_signet_neutrino_and_tor() {
        let dir = TempDir::new().unwrap();
        let path = write_loopback_signet_config(
            dir.path(),
            "http://127.0.0.1:8334",
            "127.0.0.1",
            9050,
            "signet",
        )
        .unwrap();
        let body = fs::read_to_string(path).unwrap();
        assert!(body.contains("backend_type = \"neutrino\""));
        assert!(body.contains("neutrino_url = \"http://127.0.0.1:8334\""));
        assert!(body.contains("socks_port = 9050"));
        assert!(body.contains("control_enabled = false"));
        assert!(body.contains("network = \"signet\""));
        assert!(body.contains("[orderbook_watcher]"));
        assert!(body.contains("http_host = \"127.0.0.1\""));
        assert!(body.contains("http_port = 8000"));
        assert!(body.contains("[taker]"));
        assert!(!body.contains("[policy]"));
        assert!(!body.contains("require_neutrino_compat"));
        assert!(body.contains("max_cj_fee_abs = 1000"));
        assert!(body.contains("max_cj_fee_rel = \"0.005\""));
        assert!(body.contains("require_quantized_cj_fees = false"));
        assert!(body.contains("bondless_require_zero_fee = false"));
        assert!(body.contains("taker_utxo_age = 5"));
        assert!(body.contains("[taker]"));
        assert_eq!(body.matches("bare_pubkey_policy = \"strict\"").count(), 1, "{body}");
        crate::mix::PinnedTakerPolicy::for_network_name("signet")
            .verify_config_text(&body)
            .expect("signet config must pass verification");

        let dir_main = TempDir::new().unwrap();
        let main_path = write_loopback_signet_config(
            dir_main.path(),
            "http://127.0.0.1:8334",
            "127.0.0.1",
            9050,
            "mainnet",
        )
        .unwrap();
        let main_body = fs::read_to_string(main_path).unwrap();
        assert!(main_body.contains("[taker]"));
        assert!(!main_body.contains("[policy]"));
        assert!(!main_body.contains("require_neutrino_compat"));
        assert!(main_body.contains("max_cj_fee_abs = 500"));
        assert!(main_body.contains("max_cj_fee_rel = \"0.002\""));
        assert!(main_body.contains("require_quantized_cj_fees = true"));
        assert!(main_body.contains("bondless_require_zero_fee = true"));
        assert!(main_body.contains("taker_utxo_age = 5"));
        assert_eq!(main_body.matches("bare_pubkey_policy = \"strict\"").count(), 1, "{main_body}");
        crate::mix::PinnedTakerPolicy::for_network_name("mainnet")
            .verify_config_text(&main_body)
            .expect("mainnet config must pass verification");
        assert!(!body.to_lowercase().contains("mnemonic"));
        assert!(!body.to_lowercase().contains("seed phrase"));
        assert!(!body.to_lowercase().contains("rpc_password"));
    }

    #[test]
    fn managed_config_pins_bare_pubkey_policy_strict_and_verifies_it() {
        // JoinMarket NG 0.45.0: the managed config pins
        // [taker] bare_pubkey_policy = "strict" on every network, and the
        // verifier refuses a missing or different value.
        for network in ["signet", "mainnet"] {
            let dir = TempDir::new().unwrap();
            let path = write_managed_config(
                dir.path(), "https://127.0.0.1:8334", "127.0.0.1", 9050, network, None,
            ).unwrap();
            let body = fs::read_to_string(&path).unwrap();
            let policy = crate::mix::PinnedTakerPolicy::for_network_name(network);
            policy.verify_config_text(&body).unwrap();
            let taker = body.split("[taker]").nth(1).expect("[taker] section");
            assert!(taker.contains("bare_pubkey_policy = \"strict\""), "{body}");
            assert_eq!(crate::mix::PINNED_BARE_PUBKEY_POLICY, "strict");

            let missing = body.replace("bare_pubkey_policy = \"strict\"\n", "");
            assert!(policy.verify_config_text(&missing).is_err(), "missing pin must fail");
            for other in ["direct", "reject", "allow"] {
                let changed = body.replace(
                    "bare_pubkey_policy = \"strict\"",
                    &format!("bare_pubkey_policy = \"{other}\""),
                );
                assert!(policy.verify_config_text(&changed).is_err(), "{other} must fail");
            }
            // Wrong section: the key outside [taker] does not satisfy the pin.
            let moved = body.replace("bare_pubkey_policy = \"strict\"\n", "")
                + "\n[wallet]\nbare_pubkey_policy = \"strict\"\n";
            assert!(policy.verify_config_text(&moved).is_err(), "misplaced pin must fail");
        }
    }

    #[tokio::test]
    async fn missing_binary_errors_and_status_not_installed() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = TempDir::new().unwrap();
        let mut daemon = JmDaemon::new(JmDaemonConfig {
            binary: PathBuf::from("/nonexistent/jmwalletd"),
            args: vec![],
            workdir: None,
            base_url: "http://127.0.0.1:28183".into(),
            data_dir: Some(dir.path().join("jm")),
            no_tls: true,
            neutrino_url: default_neutrino_url(),
            tor_socks_host: default_socks_host(),
            tor_socks_port: default_socks_port(),
            network: default_network(),
            neutrino_tls_cert: None,
            neutrino_auth_token_file: None,
            scan_start_height: None,
        });
        // Ensure resolver does not accidentally find a real binary via PATH in CI.
        std::env::remove_var("JMWALLETD_BINARY");
        assert!(daemon.start().await.is_err());
        let st = daemon.status().await;
        // Either not_installed (resolver empty) or failed — both must not claim running.
        assert_ne!(st.state, ComponentState::Running);
        assert!(
            st.detail.contains("not installed") || st.state == ComponentState::Failed,
            "detail={}",
            st.detail
        );
    }

    #[tokio::test]
    async fn status_not_installed_when_binary_absent() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::remove_var("JMWALLETD_BINARY");
        let mut daemon = JmDaemon::new(JmDaemonConfig {
            binary: PathBuf::from("/nonexistent/jmwalletd-absent"),
            args: vec![],
            workdir: None,
            base_url: "http://127.0.0.1:28183".into(),
            data_dir: None,
            no_tls: true,
            neutrino_url: default_neutrino_url(),
            tor_socks_host: default_socks_host(),
            tor_socks_port: default_socks_port(),
            network: default_network(),
            neutrino_tls_cert: None,
            neutrino_auth_token_file: None,
            scan_start_height: None,
        });
        // Only assert the not-installed wording when resolver also finds nothing.
        if resolve_binary(RuntimeBinary::JmWalletd).is_none() {
            let st = daemon.status().await;
            assert_eq!(st.state, ComponentState::Stopped);
            assert!(st.detail.contains("not installed"), "{}", st.detail);
            assert!(st.detail.contains("CoinJoin unavailable"), "{}", st.detail);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn start_records_error_when_child_exits_immediately() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = TempDir::new().unwrap();
        let script = dir.path().join("fake-jmwalletd");
        fs::write(&script, b"#!/bin/sh\nexit 1\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&script, perms).unwrap();

        std::env::set_var("JMWALLETD_BINARY", &script);
        let mut daemon = JmDaemon::new(JmDaemonConfig {
            binary: script.clone(),
            args: vec![],
            workdir: None,
            base_url: "http://127.0.0.1:28183".into(),
            data_dir: Some(dir.path().join("jm-data")),
            no_tls: true,
            neutrino_url: "http://127.0.0.1:8334".into(),
            tor_socks_host: "127.0.0.1".into(),
            tor_socks_port: 9050,
            network: "signet".into(),
            neutrino_tls_cert: None,
            neutrino_auth_token_file: None,
            scan_start_height: None,
        });
        // start() succeeds at spawn; readiness fails.
        let ready = daemon
            .start_and_wait_ready(Duration::from_secs(2))
            .await;
        std::env::remove_var("JMWALLETD_BINARY");
        assert!(ready.is_err());
        let st = daemon.status().await;
        assert!(
            st.state == ComponentState::Failed || st.state == ComponentState::Stopped,
            "state={:?} detail={}",
            st.state,
            st.detail
        );
        assert!(daemon.last_error().is_some());
        // Managed config must have been written before spawn.
        assert!(dir.path().join("jm-data").join("config.toml").is_file());
    }
}

#[cfg(test)]
mod managed_neutrino_url_tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn https_loopback_is_never_downgraded() {
        assert_eq!(
            managed_signet_neutrino_url("https://127.0.0.1:8334"),
            "https://127.0.0.1:8334"
        );
        let dir = TempDir::new().unwrap();
        let path = write_loopback_signet_config(
            dir.path(),
            "https://127.0.0.1:8334",
            "127.0.0.1",
            9050,
            "signet",
        )
        .unwrap();
        let body = fs::read_to_string(&path).unwrap();
        assert!(body.starts_with(MANAGED_CONFIG_MARKER), "{body}");
        assert!(body.contains("neutrino_url = \"https://127.0.0.1:8334\""), "{body}");
    }

    #[test]
    fn non_loopback_and_injection_are_rejected() {
        let dir = TempDir::new().unwrap();
        for bad_url in [
            "https://neutrino.example:8334",
            "http://127.0.0.1.evil.example:8334",
            "http://localhost:8334",
            "http://127.0.0.1@evil.example:8334",
        ] {
            assert!(
                write_loopback_signet_config(dir.path(), bad_url, "127.0.0.1", 9050, "signet")
                    .is_err(),
                "accepted {bad_url}"
            );
        }
        // TOML injection through network / socks host must refuse (C8).
        assert!(write_loopback_signet_config(
            dir.path(),
            "https://127.0.0.1:8334",
            "127.0.0.1",
            9050,
            "signet\"\n[tor]\nsocks_host = \"evil",
        )
        .is_err());
        assert!(write_loopback_signet_config(
            dir.path(),
            "https://127.0.0.1:8334",
            "0.0.0.0",
            9050,
            "signet",
        )
        .is_err());
    }

    #[test]
    fn defaults_are_tls_and_https() {
        let cfg = JmDaemonConfig::default();
        assert!(!cfg.no_tls);
        assert!(cfg.base_url.starts_with("https://"));
        assert!(cfg.neutrino_url.starts_with("https://"));
    }

    #[tokio::test]
    async fn squatted_port_is_refused_before_spawn() {
        // C3: a foreign listener on the configured port must be refused,
        // never probed as if it were jmwalletd.
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::remove_var("JMWALLETD_BINARY");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let dir = TempDir::new().unwrap();
        let script = dir.path().join("fake-jmwalletd");
        fs::write(&script, b"#!/bin/sh\nsleep 5\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut daemon = JmDaemon::new(JmDaemonConfig {
            binary: script,
            args: vec![],
            workdir: None,
            base_url: format!("https://127.0.0.1:{port}"),
            data_dir: Some(dir.path().join("jm-data")),
            no_tls: false,
            neutrino_url: "https://127.0.0.1:8334".into(),
            tor_socks_host: "127.0.0.1".into(),
            tor_socks_port: 9050,
            network: "signet".into(),
            neutrino_tls_cert: None,
            neutrino_auth_token_file: None,
            scan_start_height: None,
        });
        let err = daemon.start().await.unwrap_err();
        assert!(matches!(err, Error::PortInUse(p) if p == port), "{err:?}");
        assert!(!daemon.is_running().await);
        drop(listener);
    }

    #[test]
    fn stale_wallet_operation_lock_removed_only_when_no_live_daemon() {
        let dir = TempDir::new().unwrap();
        let wallets = dir.path().join("wallets");
        fs::create_dir_all(&wallets).unwrap();
        let lock = wallets.join("wallet-operation.lock");

        // No lock file: harmless no-op.
        assert!(!cleanup_stale_wallet_operation_lock(dir.path()));

        // Live PID in jmwalletd.pid (use current process): lock must NOT be removed.
        fs::write(&lock, b"locked").unwrap();
        fs::write(dir.path().join("jmwalletd.pid"), std::process::id().to_string()).unwrap();
        assert!(!cleanup_stale_wallet_operation_lock(dir.path()));
        assert!(lock.exists(), "lock must stay while jmwalletd.pid is live");

        // No PID file (or reaped): stale lock is removed cleanly.
        fs::remove_file(dir.path().join("jmwalletd.pid")).unwrap();
        assert!(cleanup_stale_wallet_operation_lock(dir.path()));
        assert!(!lock.exists(), "stale wallet-operation.lock must be removed");
    }
}
