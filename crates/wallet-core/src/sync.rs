//! End-to-end sync orchestration: Tor → Neutrino → portable `jmwalletd`.
//!
//! Private keys stay local. Only addresses are registered with Neutrino.
//! When the portable JoinMarket NG runtime is present it is auto-started on
//! Signet after Tor and Neutrino (loopback only). Missing `jmwalletd` stays a
//! clear not-installed state — CoinJoin is not pretended to work.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::addresses::{
    address_window, classify_utxos, Classification, find_reuse, reconcile_indices_with_used,
    used_locations_from_history, watch_list, ClassifiedCoin,
    ReuseFinding, DEFAULT_GAP_LIMIT,
};
use crate::derivation::derive_address;
use crate::hygiene::peek_receive_address;
use crate::error::{Error, Result};
use crate::logutil;
use crate::jm_client::JmClient;
use crate::jm_process::{JmDaemon, JmDaemonConfig};
use crate::ob_process::{OrderbookWatcherConfig, OrderbookWatcherDaemon};
use crate::mixdepth::{CoinRef, Mixdepth, WalletBalanceView};
use crate::neutrino::{NeutrinoBackend, NeutrinoConfig, DEFAULT_NEUTRINO_PORT};
use crate::mempool_conflict::{drop_utxos_spent_by_history, filter_conflicted_mempool_utxos};
use crate::neutrino_client::{
    balance_view_from_coins, NeutrinoClient, NeutrinoClientConfig, NeutrinoStatus,
};
use crate::runtime_paths::{
    ensure_dir, require_binary, resolve_binary, runtime_data_dir, RuntimeBinary,
};
use crate::supervisor::BackendStatus;
use crate::tor::{TorConfig, TorManager, TorPolicy};
use crate::wallet_file::UnlockedWallet;
use crate::AddressType;

/// Disable `neutrinod` `--auto-sync-watched` (default true in v1.8.0).
///
/// Go's `flag` package accepts this equals form. `--auto-sync-watched false`
/// (space-separated) is not a boolean value, and `--no-auto-sync-watched`
/// is not defined.
pub const NEUTRINOD_DISABLE_AUTO_SYNC_WATCHED: &str = "--auto-sync-watched=false";

/// Safety lookback, in blocks, when no wallet birthday is known and Neutrino
/// has never finished a scan (`last_scanned_tip == 0`).
///
/// Matches `neutrinod` v1.8.0 `--prefetchlookback` default: about two years
/// of 10-minute blocks. Production rescans must not use start height 0.
pub const RESCAN_SAFETY_LOOKBACK_BLOCKS: u64 = 105_120;

/// Choose a production `POST /v1/rescan` start height.
///
/// Prefer a completed prior scan (`last_scanned_tip > 0`) so later launches
/// only catch up from that tip. Otherwise use `birthday_height` when known,
/// else `tip` minus [`RESCAN_SAFETY_LOOKBACK_BLOCKS`]. When `tip` is already
/// above zero the result is never 0 (genesis).
pub fn rescan_start_height(
    tip: u64,
    last_scanned_tip: i64,
    birthday_height: Option<u64>,
) -> u64 {
    if last_scanned_tip > 0 {
        let prior = last_scanned_tip as u64;
        if tip == 0 {
            return prior;
        }
        return prior.min(tip);
    }
    if let Some(birthday) = birthday_height.filter(|height| *height > 0) {
        if tip == 0 {
            return birthday;
        }
        return birthday.min(tip);
    }
    if tip == 0 {
        return 0;
    }
    tip.saturating_sub(RESCAN_SAFETY_LOOKBACK_BLOCKS).max(1)
}

/// Ensure startup args disable auto-sync of persisted watches.
///
/// In neutrinod v1.8.0, `runAutoSyncPass` sets `startHeight = lastTip + 1`
/// and only falls back to the chain tip when `startHeight <= 0`. When
/// `last_scanned_tip` is 0 (no scan has finished — metadata is written only
/// on completion), that yields start height 1: a from-genesis historical
/// scan of every persisted watch as soon as filters report current. The
/// scan holds the single rescan slot until it finishes. Restarting mid-scan
/// starts it over from height 1 because `last_scanned_tip` is still 0.
///
/// There is no runtime API to toggle auto-sync, so this must be set at
/// process start. Do not restart a running `neutrinod` just to add the
/// flag: that retriggers the genesis scan. Filters and headers still sync
/// with auto-sync off. After a one-time historical catch-up, this wallet
/// issues idle tip-catch-up rescans from `last_scanned_tip` instead.
pub fn ensure_auto_sync_watched_disabled(args: &mut Vec<String>) {
    args.retain(|a| {
        !a.starts_with("--auto-sync-watched") && !a.starts_with("-auto-sync-watched")
    });
    args.push(NEUTRINOD_DISABLE_AUTO_SYNC_WATCHED.to_string());
}

/// Neutrino clearnet initial sync is always off (C1). There is no opt-in:
/// bootstrap goes through Tor or not at all.
pub const NEUTRINOD_DISABLE_CLEARNET_INITIAL_SYNC: &str = "--clearnet-initial-sync=false";

pub fn ensure_clearnet_initial_sync_disabled(args: &mut Vec<String>) {
    args.retain(|a| {
        !a.starts_with("--clearnet-initial-sync") && !a.starts_with("-clearnet-initial-sync")
    });
    args.push(NEUTRINOD_DISABLE_CLEARNET_INITIAL_SYNC.to_string());
}

/// True when args explicitly disable clearnet initial sync and never enable it.
pub fn clearnet_initial_sync_disabled(args: &[String]) -> bool {
    let mut disabled = false;
    for a in args {
        if a == NEUTRINOD_DISABLE_CLEARNET_INITIAL_SYNC {
            disabled = true;
        } else if a.starts_with("--clearnet-initial-sync")
            || a.starts_with("-clearnet-initial-sync")
        {
            return false;
        }
    }
    disabled
}

/// Force exactly one `--torproxy=<managed socks>` arg (stale/foreign proxy
/// values are replaced, never kept alongside).
pub fn ensure_torproxy_arg(args: &mut Vec<String>, socks: &str) {
    args.retain(|a| !a.starts_with("--torproxy") && !a.starts_with("-torproxy"));
    args.push(format!("--torproxy={socks}"));
}

/// Safety margin subtracted from current tip when recording a newly created
/// wallet's birthday height, so minor reorgs never miss an early deposit.
pub const NEW_WALLET_BIRTHDAY_MARGIN_BLOCKS: u64 = 6;

/// Earliest height a BIP-84 wallet on this network can have coins.
/// Mainnet/Testnet: SegWit activation. Signet/Regtest: chain start.
pub fn wallet_scan_floor(network: bitcoin::Network, birthday_height: Option<u64>) -> u64 {
    if let Some(b) = birthday_height.filter(|h| *h > 0) {
        return b;
    }
    match network {
        bitcoin::Network::Bitcoin => 481_824,
        bitcoin::Network::Testnet => 834_624,
        _ => 1,
    }
}

/// Gap-scan rounds before declaring sync incomplete (B3). Each round can
/// advance indices by the 20-address gap, so this covers ~5,000 indices
/// per chain; still advancing at the cap is an error, never "synced".
pub const MAX_GAP_SCAN_ROUNDS: u32 = 250;

/// Snapshot returned to the GUI after a sync attempt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncReport {
    pub balance: WalletBalanceView,
    pub tor_ready: bool,
    pub neutrino_ready: bool,
    pub jm_ready: bool,
    pub neutrino_status: Option<NeutrinoStatus>,
    pub notes: Vec<String>,
    /// Coins found in the wallet window, classified by mixdepth and chain.
    #[serde(default)]
    pub coins: Vec<ClassifiedCoin>,
    /// Addresses currently holding more than one coin.
    #[serde(default)]
    pub reuse: Vec<ReuseFinding>,
}


impl SyncReport {
    /// A report is only constructed after a complete scan; incomplete
    /// scans return `Err` and must keep the last-good coin cache (B5).
    pub fn is_complete(&self) -> bool {
        self.neutrino_ready
            && self
                .neutrino_status
                .as_ref()
                .map(neutrino_filters_caught_up)
                .unwrap_or(false)
    }
}

/// Neutrino / JoinMarket network flag for a wallet [`bitcoin::Network`].
///
/// Neutrino expects `mainnet` (not `bitcoin`). Signet keeps the legacy
/// `neutrino` / `jm` data directories so existing installs keep their chain state.
/// True when a running daemon's recorded start-time Tor SOCKS endpoint is
/// known and differs from the currently verified endpoint. An unknown
/// record (daemon not started by this process) is not treated as stale.
pub fn endpoint_is_stale(started: Option<&str>, live: &str) -> bool {
    matches!(started, Some(s) if s.trim() != live.trim())
}

/// True when a running daemon's recorded start-time network is known and
/// differs from the wanted network.
pub fn network_is_stale(started: Option<&str>, want: &str) -> bool {
    matches!(started, Some(s) if !s.trim().eq_ignore_ascii_case(want.trim()))
}

pub fn backend_network_name(network: bitcoin::Network) -> &'static str {
    match network {
        bitcoin::Network::Bitcoin => "mainnet",
        bitcoin::Network::Testnet => "testnet",
        bitcoin::Network::Signet => "signet",
        bitcoin::Network::Regtest => "regtest",
        _ => "signet",
    }
}

fn network_neutrino_datadir(network: &str) -> std::path::PathBuf {
    if network == "signet" {
        runtime_data_dir().join("neutrino")
    } else {
        runtime_data_dir().join(format!("neutrino-{network}"))
    }
}

fn network_jm_datadir(network: &str) -> std::path::PathBuf {
    if network == "signet" {
        runtime_data_dir().join("jm")
    } else {
        runtime_data_dir().join(format!("jm-{network}"))
    }
}

/// Owns Tor + Neutrino + JM processes for the app session.
pub struct SyncOrchestrator {
    pub tor: TorManager,
    pub neutrino: NeutrinoBackend,
    pub jm: JmDaemon,
    pub orderbook: OrderbookWatcherDaemon,
    pub neutrino_api: NeutrinoClientConfig,
    pub prefer_jm_balances: bool,
    /// Desired `[wallet] scan_start_height` for the next jmwalletd
    /// start. `None` on every normal startup; only set while a
    /// recovery / rescan-older scan for the open wallet is pending.
    desired_scan_start_height: Option<u64>,
}

impl SyncOrchestrator {
    pub fn new(policy: TorPolicy) -> Result<Self> {
        let tor_cfg = match TorConfig::detect(&policy) {
            Ok(cfg) => cfg,
            Err(_) => TorConfig {
                binary: resolve_binary(RuntimeBinary::Tor)
                    .unwrap_or_else(|| std::path::PathBuf::from("tor")),
                socks_host: policy.socks_host.clone(),
                socks_port: policy.socks_port,
                data_dir: runtime_data_dir().join("tor"),
                extra_torrc: vec![],
            },
        };
        let mut neutrino_cfg = NeutrinoConfig::default();
        if let Some(bin) = resolve_binary(RuntimeBinary::Neutrinod) {
            neutrino_cfg.binary = bin;
        }
        let data = runtime_data_dir().join("neutrino");
        ensure_dir(&data).map_err(Error::Io)?;
        neutrino_cfg.workdir = Some(data.clone());
        // Prefer loopback listen; Tor for P2P is passed via env at start.
        if neutrino_cfg.args.is_empty() {
            neutrino_cfg.args = vec![
                format!("--listen=127.0.0.1:{DEFAULT_NEUTRINO_PORT}"),
                format!("--datadir={}", data.display()),
                // Override the v1.8.0 default (true). See
                // ensure_auto_sync_watched_disabled for why.
                NEUTRINOD_DISABLE_AUTO_SYNC_WATCHED.into(),
                NEUTRINOD_DISABLE_CLEARNET_INITIAL_SYNC.into(),
            ];
        }

        let tor = TorManager::new(policy.clone(), tor_cfg);
        let mut jm_cfg = JmDaemonConfig::default();
        if let Some(bin) = resolve_binary(RuntimeBinary::JmWalletd) {
            jm_cfg.binary = bin;
        }
        let jm_data = runtime_data_dir().join("jm");
        ensure_dir(&jm_data).map_err(Error::Io)?;
        jm_cfg.data_dir = Some(jm_data);
        // TLS + auth by default on every network (C4/E1). No environment
        // variable may downgrade this: the no-TLS / no-auth / network env
        // switches are deliberately not read here. The network placeholder
        // is replaced from the unlocked wallet by `ensure_wallet_network`
        // before any wallet daemon work (D11).
        jm_cfg.no_tls = false;
        jm_cfg.base_url =
            format!("https://127.0.0.1:{}", crate::jm_client::DEFAULT_JMWALLETD_PORT);
        jm_cfg.network = "signet".into();
        jm_cfg.tor_socks_host = tor.config().socks_host.clone();
        jm_cfg.tor_socks_port = tor.jm_socks_port();

        let neutrino_api = NeutrinoClientConfig {
            base_url: neutrino_cfg.health_url.clone(),
            auth_token: neutrino_cfg.auth_token.clone(),
            // Never accept invalid certs; the daemon cert is pinned in
            // `neutrino_client()` once neutrinod has written it (C4/C5).
            accept_invalid_certs: false,
            timeout: Duration::from_secs(30),
        };
        // Point jmwalletd at the same Neutrino URL the GUI health-checks.
        jm_cfg.neutrino_url = neutrino_api.base_url.clone();

        let mut ob_cfg = OrderbookWatcherConfig::default();
        ob_cfg.data_dir = jm_cfg.data_dir.clone();
        ob_cfg.tor_socks_host = tor.config().socks_host.clone();
        ob_cfg.tor_socks_port = tor.jm_socks_port();
        ob_cfg.network = jm_cfg.network.clone();
        ob_cfg.neutrino_url = neutrino_api.base_url.clone();

        Ok(Self {
            tor,
            neutrino: NeutrinoBackend::new(neutrino_cfg),
            jm: JmDaemon::new(jm_cfg),
            orderbook: OrderbookWatcherDaemon::new(ob_cfg),
            neutrino_api,
            prefer_jm_balances: true,
            desired_scan_start_height: None,
        })
    }

    /// Start Tor (fail closed), Neutrino (with TOR_PROXY), then portable jmwalletd
    /// when the binary is present.
    ///
    /// Idempotent: a healthy backend started earlier is reused, never restarted.
    /// `start_jm` is retained for API compatibility; when the portable runtime
    /// (or `JMWALLETD_BINARY`) resolves, jmwalletd is started after Neutrino
    /// regardless. A missing binary is not a sync failure.
    pub async fn start_backends(&mut self, start_jm: bool) -> Result<()> {
        let _ = start_jm; // auto-start when binary is present
        logutil::event("sync", "starting backends (Tor first, fail-closed)");
        self.tor.ensure_running().await?;
        // Bootstrap=100, not just an open SOCKS port, before any child
        // that will use Tor is started (C9).
        self.tor.require_bootstrapped()?;
        let socks = self.tor.config().socks_addr();

        // Only rebuild the config when we do not already own a running process
        // (replacing the backend would kill it).
        if self.neutrino.is_running().await
            && !clearnet_initial_sync_disabled(&self.neutrino.config().args)
        {
            // A running daemon started with clearnet bootstrap (or without
            // the explicit disable) must not be adopted for sync (C1).
            return Err(Error::BackendUnavailable(
                "Neutrino is running without clearnet initial sync disabled; restart backends"
                    .into(),
            ));
        }
        if !self.neutrino.is_running().await {
            let mut cfg = self.neutrino.config().clone();
            cfg.binary = require_binary(RuntimeBinary::Neutrinod).map_err(Error::Config)?;
            ensure_torproxy_arg(&mut cfg.args, &socks);
            cfg.env.retain(|(k, _)| k != "TOR_PROXY");
            cfg.env.push(("TOR_PROXY".into(), socks.clone()));
            ensure_clearnet_initial_sync_disabled(&mut cfg.args);
            // Auth is always on (C4/E1): strip any inherited --no-auth and
            // keep the HTTPS health URL. Token/cert neutrinod writes are
            // discovered after start (see `neutrino_client`).
            cfg.args.retain(|a| a != "--no-auth" && !a.starts_with("--no-auth="));
            if cfg.health_url.starts_with("http://") {
                cfg.health_url = format!("https://127.0.0.1:{DEFAULT_NEUTRINO_PORT}");
            }
            self.neutrino_api.base_url = cfg.health_url.clone();
            self.neutrino_api.accept_invalid_certs = false;
            // Network comes from the wallet via ensure_wallet_network only.
            let net = {
                let configured = self.jm.config().network.trim().to_string();
                if configured.is_empty() { "signet".into() } else { configured }
            };
            crate::mix::validate_daemon_network_name(&net)?;
            if !cfg.args.iter().any(|a| a.starts_with("--network")) {
                cfg.args.push(format!("--network={net}"));
            }
            // Always set this on a fresh start. Do not restart a running
            // process just to flip the flag (that retriggers a genesis scan
            // while last_scanned_tip is still 0).
            ensure_auto_sync_watched_disabled(&mut cfg.args);
            ensure_clearnet_initial_sync_disabled(&mut cfg.args);
            self.neutrino.set_config(cfg);
        }
        // A running neutrinod keeps the Tor proxy it was started with. If
        // Tor came back on a new random SOCKS port, restart it onto the
        // verified live endpoint instead of leaving it pointed at a dead
        // port or a local process that took the old one over.
        if self.neutrino.is_running().await
            && endpoint_is_stale(self.neutrino.started_socks(), &socks)
        {
            logutil::notice(
                "sync",
                "Tor SOCKS endpoint changed; restarting Neutrino onto the live Tor port",
            );
            self.neutrino.stop().await?;
            if self.neutrino.is_running().await {
                return Err(Error::BackendUnavailable(
                    "Neutrino kept running on the previous Tor SOCKS endpoint; refusing to continue"
                        .into(),
                ));
            }
        }
        if !self.neutrino.is_running().await {
            // Make sure the next start is aimed at the live endpoint even
            // when the config was built while Tor was down.
            let mut cfg = self.neutrino.config().clone();
            if endpoint_is_stale(cfg.tor_proxy_addr().as_deref(), &socks)
                || cfg.tor_proxy_addr().is_none()
            {
                ensure_torproxy_arg(&mut cfg.args, &socks);
                cfg.env.retain(|(k, _)| k != "TOR_PROXY");
                cfg.env.push(("TOR_PROXY".into(), socks.clone()));
                self.neutrino.set_config(cfg);
            }
        }
        self.neutrino.ensure_running(Duration::from_secs(90)).await?;
        self.refresh_neutrino_api_config();

        // Keep JM aimed at the live (random-port) Tor SOCKS and the HTTPS
        // Neutrino URL, with discovered cert/token files pinned into its
        // managed config (C4). Endpoints are read after start.
        {
            let cert = self.neutrino.config().discovered_tls_cert();
            let token_file = self
                .neutrino
                .config()
                .args
                .iter()
                .find_map(|a| a.strip_prefix("--datadir="))
                .map(|d| std::path::PathBuf::from(d).join("auth_token"))
                .filter(|p| p.is_file());
            self.apply_joinmarket_tor_proxy();
            let cfg = self.jm.config_mut();
            cfg.neutrino_url = self.neutrino_api.base_url.clone();
            cfg.no_tls = false;
            if cert.is_some() {
                cfg.neutrino_tls_cert = cert;
            }
            if token_file.is_some() {
                cfg.neutrino_auth_token_file = token_file;
            }
            if let Some(bin) = resolve_binary(RuntimeBinary::JmWalletd) {
                cfg.binary = bin;
            }
        }

        // The scan override must be in the managed config before
        // jmwalletd starts; a running daemon that loaded a different
        // value (or a stale one) restarts first.
        self.jm.config_mut().scan_start_height = self.desired_scan_start_height;
        let jm_socks = self.tor.jm_socks_addr();
        if self.jm.is_running().await && endpoint_is_stale(self.jm.started_socks(), &jm_socks) {
            logutil::notice(
                "sync",
                "Tor SOCKS endpoint changed; restarting jmwalletd onto the live Tor port",
            );
            self.jm.stop().await?;
            if self.jm.is_running().await {
                return Err(Error::BackendUnavailable(
                    "jmwalletd kept running on the previous Tor SOCKS endpoint; refusing to continue"
                        .into(),
                ));
            }
        }
        if self.jm.is_running().await
            && self
                .jm
                .scan_override_needs_restart(self.desired_scan_start_height)
        {
            logutil::event(
                "sync",
                "restarting jmwalletd so the scan start height takes effect",
            );
            let _ = self.jm.stop().await;
        }
        if resolve_binary(RuntimeBinary::JmWalletd).is_some()
            || crate::process::binary_available(&self.jm.config().binary)
        {
            logutil::event("sync", "starting portable jmwalletd after Tor + Neutrino");
            match self.jm.start_and_wait_ready(Duration::from_secs(60)).await {
                Ok(()) => logutil::event("sync", "jmwalletd ready on loopback"),
                Err(e) => {
                    // Neutrino-only sync still works; status surfaces the failure.
                    logutil::event(
                        "sync",
                        &format!("jmwalletd not ready (CoinJoin unavailable): {e}"),
                    );
                }
            }
        } else {
            logutil::event(
                "sync",
                "jmwalletd not installed (CoinJoin unavailable until portable runtime is present)",
            );
        }

        // Order book watcher: only after Tor is up; loopback only; soft-fail if missing.
        {
            self.apply_joinmarket_tor_proxy();
            let cfg = self.orderbook.config_mut();
            cfg.neutrino_url = self.neutrino_api.base_url.clone();
            if let Some(data) = self.jm.config().data_dir.clone() {
                cfg.data_dir = Some(data);
            }
            cfg.network = self.jm.config().network.clone();
            cfg.http_host = "127.0.0.1".into();
        }
        if self.orderbook.is_running().await
            && endpoint_is_stale(self.orderbook.started_socks(), &jm_socks)
        {
            logutil::notice(
                "sync",
                "Tor SOCKS endpoint changed; restarting orderbook_watcher onto the live Tor port",
            );
            let _ = self.orderbook.stop().await;
        }
        if self.orderbook.binary_present() {
            logutil::event(
                "sync",
                "starting orderbook_watcher after Tor (loopback 127.0.0.1:8000)",
            );
            match self
                .orderbook
                .start_and_wait_ready(Duration::from_secs(45))
                .await
            {
                Ok(()) => logutil::event("sync", "orderbook_watcher healthy on loopback"),
                Err(e) => {
                    // Mix still works; Mix panel shows unavailable / empty book.
                    logutil::event(
                        "sync",
                        &format!("orderbook_watcher not ready (Mix summary empty): {e}"),
                    );
                }
            }
        } else {
            logutil::event(
                "sync",
                "orderbook_watcher not installed (Mix order-book summary unavailable)",
            );
        }
        Ok(())
    }

    /// Refresh the API config from the running daemon: HTTPS URL plus the
    /// auth token neutrinod wrote into its data dir (C4).
    pub fn refresh_neutrino_api_config(&mut self) {
        self.neutrino_api.base_url = self.neutrino.config().health_url.clone();
        self.neutrino_api.accept_invalid_certs = false;
        if let Some(token) = self.neutrino.config().discovered_auth_token() {
            self.neutrino_api.auth_token = Some(token);
        }
    }

    /// Authenticated Neutrino client pinning the daemon's own TLS cert.
    /// Fails closed when the HTTPS daemon's cert/token cannot be found:
    /// balances must never be read over an unauthenticated channel (C4).
    pub fn neutrino_client(&self) -> Result<NeutrinoClient> {
        let mut cfg = self.neutrino_api.clone();
        // Production config is HTTPS (health_url); an explicit http
        // loopback API URL is a debug/dev or test-mock endpoint only and
        // is never produced by start_backends.
        if !cfg.base_url.starts_with("http://") {
            cfg.base_url = self.neutrino.config().health_url.clone();
        }
        cfg.accept_invalid_certs = false;
        if cfg.auth_token.is_none() {
            cfg.auth_token = self.neutrino.config().discovered_auth_token();
        }
        if cfg.base_url.starts_with("https://") {
            let cert_path = self.neutrino.config().discovered_tls_cert().ok_or_else(|| {
                Error::BackendUnavailable(
                    "Neutrino TLS certificate not found; refusing unauthenticated sync".into(),
                )
            })?;
            if cfg.auth_token.is_none() {
                return Err(Error::BackendUnavailable(
                    "Neutrino auth token not found; refusing unauthenticated sync".into(),
                ));
            }
            let pem = std::fs::read(&cert_path).map_err(Error::Io)?;
            NeutrinoClient::with_pinned_cert(cfg, &pem)
        } else {
            // Plain HTTP is only reachable in debug non-mainnet dev setups
            // where sanitize() allowed it; production config is HTTPS.
            NeutrinoClient::new(cfg)
        }
    }

    /// Clear fail-closed state so the next network action may retry Tor/Neutrino.
    pub fn reset_failures(&mut self) {
        self.tor.reset_failures();
        self.neutrino.reset_failures();
        self.orderbook.reset_failures();
    }

    /// Network Neutrino/JM/orderbook are currently configured for.
    pub fn configured_backend_network(&self) -> &str {
        self.jm.config().network.as_str()
    }

    pub fn desired_scan_start_height(&self) -> Option<u64> {
        self.desired_scan_start_height
    }

    /// Record the desired scan override without touching processes;
    /// [`Self::start_backends`] restarts jmwalletd first if the
    /// running daemon loaded a different value.
    pub fn set_desired_scan_start_height(&mut self, desired: Option<u64>) {
        self.desired_scan_start_height = desired;
        self.jm.config_mut().scan_start_height = desired;
    }

    /// Apply a scan override now: rewrite the managed config and
    /// restart jmwalletd when the running daemon loaded a different
    /// value (settings are read at daemon start). Returns true when
    /// the daemon was restarted (its wallet session is gone; callers
    /// re-unlock). Clearing after a completed recovery goes through
    /// here so no stale override can reach another wallet.
    pub async fn apply_scan_start_height(&mut self, desired: Option<u64>) -> Result<bool> {
        self.set_desired_scan_start_height(desired);
        if self.jm.is_running().await {
            if self.jm.scan_override_needs_restart(desired) {
                logutil::event(
                    "sync",
                    "restarting jmwalletd so the scan start height takes effect",
                );
                self.jm.stop().await?;
                if resolve_binary(RuntimeBinary::JmWalletd).is_some()
                    || crate::process::binary_available(&self.jm.config().binary)
                {
                    self.jm.start_and_wait_ready(Duration::from_secs(60)).await?;
                }
                return Ok(true);
            }
            // Running daemon already matches; keep the file in sync.
            let _ = self.jm.prepare_data_dir();
            Ok(false)
        } else {
            // Not running: the next start writes the config, but
            // rewrite now too so the file never carries a stale key
            // between launches.
            let _ = self.jm.prepare_data_dir();
            Ok(false)
        }
    }

    /// Neutrino data directory (for the scan-progress log tail).
    pub fn neutrino_datadir(&self) -> std::path::PathBuf {
        self.neutrino
            .config()
            .args
            .iter()
            .find_map(|a| a.strip_prefix("--datadir=").map(std::path::PathBuf::from))
            .or_else(|| self.neutrino.config().workdir.clone())
            .unwrap_or_else(|| runtime_data_dir().join("neutrino"))
    }

    /// Authenticated Neutrino client plus its data directory, for
    /// read-only progress polling.
    pub fn progress_source(&self) -> Option<(NeutrinoClient, std::path::PathBuf)> {
        let client = self.neutrino_client().ok()?;
        Some((client, self.neutrino_datadir()))
    }

    /// Align Neutrino, jmwalletd, and the orderbook watcher with the wallet network.
    ///
    /// If a backend is already running on a different network, stop Neutrino / JM /
    /// orderbook (Tor stays up) and point them at network-specific data dirs before
    /// the next [`Self::start_backends`]. Never mixes Signet chain state with Mainnet.
    pub async fn ensure_wallet_network(&mut self, wallet_network: bitcoin::Network) -> Result<()> {
        let want = backend_network_name(wallet_network).to_string();
        let current = self.jm.config().network.clone();
        let neutrino_arg = self
            .neutrino
            .config()
            .args
            .iter()
            .find(|a| a.starts_with("--network="))
            .map(|a| a.trim_start_matches("--network=").to_string());
        let ob_network = self.orderbook.config().network.clone();
        let already = current == want
            && neutrino_arg.as_deref() == Some(want.as_str())
            && ob_network == want;
        if already {
            // Config agrees, but a daemon that survived an earlier failed
            // stop may still be running on another network. Restart any
            // running daemon whose start-time network differs.
            self.restart_running_daemons_off_network(&want).await?;
            return Ok(());
        }
        logutil::event(
            "sync",
            &format!(
                "wallet network is {want}; backend was {} — restarting Neutrino/JM/orderbook onto the wallet network",
                neutrino_arg.as_deref().unwrap_or(current.as_str())
            ),
        );
        // Stop failures are propagated and every daemon must be confirmed
        // stopped before the new network is applied: otherwise a surviving
        // old-network daemon would be reused while the config claims the
        // new network.
        if self.orderbook.is_running().await {
            self.orderbook.stop().await?;
        }
        if self.jm.is_running().await {
            self.jm.stop().await?;
        }
        if self.neutrino.is_running().await {
            self.neutrino.stop().await?;
        }
        let mut survivors = Vec::new();
        if self.orderbook.is_running().await {
            survivors.push("orderbook_watcher");
        }
        if self.jm.is_running().await {
            survivors.push("jmwalletd");
        }
        if self.neutrino.is_running().await {
            survivors.push("Neutrino");
        }
        if !survivors.is_empty() {
            return Err(Error::BackendUnavailable(format!(
                "could not stop {} before switching to {want}; refusing to reuse a daemon from another network",
                survivors.join(", ")
            )));
        }
        self.apply_backend_network(&want)?;
        Ok(())
    }

    async fn restart_running_daemons_off_network(&mut self, want: &str) -> Result<()> {
        if self.orderbook.is_running().await
            && network_is_stale(self.orderbook.started_network(), want)
        {
            logutil::notice("sync", "orderbook_watcher is running on another network; restarting");
            self.orderbook.stop().await?;
            if self.orderbook.is_running().await {
                return Err(Error::BackendUnavailable(
                    "orderbook_watcher from another network is still running".into(),
                ));
            }
        }
        if self.jm.is_running().await && network_is_stale(self.jm.started_network(), want) {
            logutil::notice("sync", "jmwalletd is running on another network; restarting");
            self.jm.stop().await?;
            if self.jm.is_running().await {
                return Err(Error::BackendUnavailable(
                    "jmwalletd from another network is still running".into(),
                ));
            }
        }
        if self.neutrino.is_running().await
            && network_is_stale(self.neutrino.started_network(), want)
        {
            logutil::notice("sync", "Neutrino is running on another network; restarting");
            self.neutrino.stop().await?;
            if self.neutrino.is_running().await {
                return Err(Error::BackendUnavailable(
                    "Neutrino from another network is still running".into(),
                ));
            }
        }
        Ok(())
    }

    /// Runtime network check: every *running* daemon must have been started
    /// on the wanted network. Unlike the config check this looks at what the
    /// live process loaded, so a surviving daemon from another network is
    /// caught even after the config files were rewritten.
    pub async fn running_daemon_network_mismatch(&mut self, want: &str) -> Option<String> {
        if self.jm.is_running().await && network_is_stale(self.jm.started_network(), want) {
            return Some("jmwalletd".into());
        }
        if self.orderbook.is_running().await
            && network_is_stale(self.orderbook.started_network(), want)
        {
            return Some("orderbook_watcher".into());
        }
        if self.neutrino.is_running().await
            && network_is_stale(self.neutrino.started_network(), want)
        {
            return Some("Neutrino".into());
        }
        None
    }

    /// Point both JoinMarket processes at the dedicated JoinMarket listener.
    fn apply_joinmarket_tor_proxy(&mut self) -> String {
        let host = self.tor.config().socks_host.clone();
        let port = self.tor.jm_socks_port();
        self.jm.config_mut().tor_socks_host = host.clone();
        self.jm.config_mut().tor_socks_port = port;
        self.orderbook.config_mut().tor_socks_host = host;
        self.orderbook.config_mut().tor_socks_port = port;
        self.tor.jm_socks_addr()
    }

    /// Runtime Tor endpoint check: every running daemon must be using the
    /// currently verified Tor SOCKS endpoint.
    pub async fn running_daemon_socks_mismatch(&mut self) -> Option<String> {
        let socks = self.tor.config().socks_addr();
        let jm_socks = self.tor.jm_socks_addr();
        if self.neutrino.is_running().await
            && endpoint_is_stale(self.neutrino.started_socks(), &socks)
        {
            return Some("Neutrino".into());
        }
        if self.jm.is_running().await && endpoint_is_stale(self.jm.started_socks(), &jm_socks) {
            return Some("jmwalletd".into());
        }
        if self.orderbook.is_running().await
            && endpoint_is_stale(self.orderbook.started_socks(), &jm_socks)
        {
            return Some("orderbook_watcher".into());
        }
        None
    }

    fn apply_backend_network(&mut self, network: &str) -> Result<()> {
        let neutrino_data = network_neutrino_datadir(network);
        ensure_dir(&neutrino_data).map_err(Error::Io)?;
        let jm_data = network_jm_datadir(network);
        ensure_dir(&jm_data).map_err(Error::Io)?;

        let mut ncfg = self.neutrino.config().clone();
        ncfg.workdir = Some(neutrino_data.clone());
        ncfg.args.retain(|a| {
            !a.starts_with("--network=")
                && !a.starts_with("--datadir=")
                && !a.starts_with("--listen=")
                && a.as_str() != NEUTRINOD_DISABLE_AUTO_SYNC_WATCHED
        });
        // Keep listen + datadir + network + auto-sync flag as a coherent set.
        let mut rebuilt = vec![
            format!("--listen=127.0.0.1:{DEFAULT_NEUTRINO_PORT}"),
            format!("--datadir={}", neutrino_data.display()),
            format!("--network={network}"),
            NEUTRINOD_DISABLE_AUTO_SYNC_WATCHED.into(),
        ];
        // Preserve only the managed torproxy. Clearnet initial sync and
        // --no-auth are never preserved across a network switch (C1/C4).
        for a in ncfg.args.iter() {
            if a.starts_with("--torproxy") {
                rebuilt.push(a.clone());
            }
        }
        ncfg.args = rebuilt;
        ensure_auto_sync_watched_disabled(&mut ncfg.args);
        ensure_clearnet_initial_sync_disabled(&mut ncfg.args);
        self.neutrino.set_config(ncfg);

        {
            let cfg = self.jm.config_mut();
            cfg.network = network.to_string();
            cfg.data_dir = Some(jm_data.clone());
            cfg.neutrino_url = self.neutrino_api.base_url.clone();
            // Clear any cert/token path from the previous network so
            // start_backends() always discovers the new network's files.
            cfg.neutrino_tls_cert = None;
            cfg.neutrino_auth_token_file = None;
        }
        {
            let cfg = self.orderbook.config_mut();
            cfg.network = network.to_string();
            cfg.data_dir = Some(jm_data);
            cfg.neutrino_url = self.neutrino_api.base_url.clone();
        }
        Ok(())
    }


    /// Snapshot of Tor / Neutrino / jmwalletd for the UI, including whether the
    /// app is currently failing closed. Never contains secrets.
    pub async fn backend_status(&mut self) -> BackendStatus {
        let tor = self.tor.status().await;
        let neutrino = self.neutrino.status().await;
        let jm = self.jm.status().await;
        let orderbook = self.orderbook.status().await;
        let mut status = BackendStatus::assemble_with_orderbook(
            tor,
            neutrino,
            jm,
            orderbook,
            self.tor.policy().tor_required,
        );
        // Live progress for the Create screen (first start / first sync).
        status.tor_bootstrap_percent = if status.tor.state.is_ready() {
            Some(100)
        } else {
            self.tor.bootstrap_percent()
        };
        if let Ok(client) = self.neutrino_client() {
            if let Ok(st) = client.status().await {
                status.neutrino_block_height = Some(st.block_height);
                status.neutrino_filter_height = Some(st.filter_height);
                status.neutrino_synced = Some(st.synced);
            }
        }
        status
    }

    /// Stop the orderbook watcher, jmwalletd, Neutrino, then Tor (only
    /// processes we started). Independent daemons stop concurrently so the
    /// total time is the slowest single stop, not the sum; Tor stops last
    /// so the others can still close their Tor circuits cleanly. A failed
    /// stop is reported after every daemon had its chance to stop.
    pub async fn shutdown(&mut self) -> Result<()> {
        let (ob, jm, neutrino) =
            tokio::join!(self.orderbook.stop(), self.jm.stop(), self.neutrino.stop());
        let tor = self.tor.stop().await;
        ob?;
        jm?;
        neutrino?;
        tor?;
        Ok(())
    }

    /// Watch the wallet's address window on Neutrino and build a balance view.
    ///
    /// Scans `next_index + gap` addresses on the receive *and* change chain of
    /// every mixdepth, classifies coins by derivation, and advances the wallet's
    /// indices past every funded address (re-scanning with the grown window
    /// until stable). The caller persists the advanced indices.
    pub async fn sync_wallet(&mut self, wallet: &mut UnlockedWallet) -> Result<SyncReport> {
        let mut notes = Vec::new();
        // Fail closed: never sync over clearnet.
        self.tor.ensure_running().await?;
        self.tor.require_bootstrapped()?;

        self.ensure_wallet_network(wallet.network).await?;
        notes.push(format!(
            "backends aligned to wallet network {}",
            backend_network_name(wallet.network)
        ));

        // Auto-start Tor → Neutrino → jmwalletd (when present).
        self.start_backends(true).await?;

        let client = self.neutrino_client()?;
        let status = wait_for_neutrino_sync_for_network(&client, &mut notes, wallet.network).await?;
        notes.push(format!(
            "scanning from height {} ({})",
            wallet_scan_floor(wallet.network, wallet.birthday_height),
            if wallet.birthday_height.is_some() {
                "wallet birthday"
            } else {
                "network floor; no birthday stored"
            }
        ));
        let classified = scan_wallet_with_birthday(
            &client,
            wallet,
            &status,
            &mut notes,
            wallet.birthday_height,
        )
        .await?;

        let coins: Vec<CoinRef> = classified.coins.iter().map(|c| c.coin.clone()).collect();
        let mut receive = Vec::with_capacity(wallet.mixdepth_count as usize);
        for i in 0..wallet.mixdepth_count {
            receive.push((Mixdepth(i), peek_receive_address(wallet, Mixdepth(i))?));
        }
        let mut balance = balance_view_from_coins(&receive, &coins, &status, wallet.network);
        let reuse = find_reuse(&coins);

        let mut jm_ready = false;
        if !self.jm.is_running().await {
            if resolve_binary(RuntimeBinary::JmWalletd).is_none()
                && !crate::process::binary_available(&self.jm.config().binary)
            {
                notes.push(
                    "jmwalletd not installed — CoinJoin unavailable (Neutrino sync still works)"
                        .into(),
                );
            } else if let Some(err) = self.jm.last_error() {
                notes.push(format!("jmwalletd error — CoinJoin unavailable: {err}"));
            }
        }
        if self.prefer_jm_balances {
            if let Ok(jm_view) = self.try_jm_balance().await {
                notes.push(
                    "jmwalletd reachable — totals stay from filtered Neutrino coins (JM display not applied)"
                        .into(),
                );
                // Do not copy JM display totals: they can reintroduce conflicted
                // mempool ghosts. Keep filtered coin totals; fill missing addresses.
                for (slot, jm_md) in balance.mixdepths.iter_mut().zip(jm_view.mixdepths.iter()) {
                    if slot.receive_address.is_none() {
                        slot.receive_address = jm_md.receive_address.clone();
                    }
                }
                balance.sync_status =
                    format!("{}; {}", balance.sync_status, jm_view.sync_status);
                jm_ready = true;
            }
        }

        Ok(SyncReport {
            balance,
            tor_ready: self.tor.socks_ready(),
            neutrino_ready: true,
            jm_ready,
            neutrino_status: Some(status),
            notes,
            coins: classified.coins,
            reuse,
        })
    }

    async fn try_jm_balance(&self) -> Result<WalletBalanceView> {
        // Without an unlocked JM session token stored here, only probe session.
        let client = self.jm.client()?;
        let _ = client.session().await?;
        Err(Error::JmApi(
            "jmwalletd reachable but wallet unlock not performed in orchestrator".into(),
        ))
    }
}


/// Start height for a forced historical backfill of the open wallet window.
///
/// Legacy helper kept for callers without a network: never lets a previous
/// scan's `last_start_height` raise the floor above the safety lookback.
pub fn historical_backfill_start(tip: u64, last_start_height: i64) -> u64 {
    let lookback = rescan_start_height(tip, 0, None);
    if last_start_height > 0 {
        let start = last_start_height as u64;
        if tip == 0 {
            return start.min(lookback.max(1));
        }
        return start.min(lookback).max(1);
    }
    lookback
}

/// B4 backfill start for a wallet: its birthday, or the earliest height a
/// BIP-84 wallet on this network can have coins. A previous wallet/scan's
/// `last_start_height` never shrinks coverage for this wallet.
pub fn historical_backfill_start_for_network(
    tip: u64,
    network: bitcoin::Network,
    birthday_height: Option<u64>,
) -> u64 {
    let floor = wallet_scan_floor(network, birthday_height);
    if tip == 0 {
        return floor;
    }
    floor.min(tip).max(1)
}

/// Effective historical backfill floor for an unlock/sync scan.
///
/// - When an explicit `birthday_height` is present (`Some(b)` with `b > 0`),
///   it is strictly enforced (`b.min(tip).max(1)`), even if Neutrino's prior
///   `last_start_height` is later.
/// - When `birthday_height` is `None` (legacy/existing wallet or recovery
///   without a known birthday):
///   - If Neutrino already has a valid `last_start_height > 0`, respect it
///     rather than forcing a genesis/SegWit-activation full-chain rescan over Tor.
///   - Otherwise (fresh Neutrino with `last_start_height <= 0`), use the
///     two-year safety lookback (`RESCAN_SAFETY_LOOKBACK_BLOCKS`), clamped to
///     the network SegWit floor and `tip`.
pub fn effective_backfill_floor(
    tip: u64,
    network: bitcoin::Network,
    birthday_height: Option<u64>,
    last_start_height: i64,
) -> u64 {
    if let Some(b) = birthday_height.filter(|h| *h > 0) {
        if tip == 0 {
            return b;
        }
        return b.min(tip).max(1);
    }
    if last_start_height > 0 {
        let existing = last_start_height as u64;
        if tip == 0 {
            return existing;
        }
        return existing.min(tip).max(1);
    }
    let lookback = rescan_start_height(tip, 0, None);
    let net_floor = wallet_scan_floor(network, None);
    if tip == 0 {
        return net_floor;
    }
    lookback.max(net_floor).min(tip).max(1)
}

/// Shared scan-round tail: filter, classify, reconcile, completeness gates.
/// Returns Ok(true) when indices advanced and another round is needed.
fn finish_scan_round(
    wallet: &mut UnlockedWallet,
    window: &[crate::addresses::WindowEntry],
    utxos: Vec<crate::neutrino_client::NeutrinoUtxo>,
    history: &[crate::neutrino_client::NeutrinoTxRecord],
    status: &NeutrinoStatus,
    notes: &mut Vec<String>,
) -> Result<(Classification, bool)> {
    let (filtered, report) = filter_conflicted_mempool_utxos(utxos, history);
    if report.dropped > 0 {
        notes.push(format!(
            "dropped {} conflicted mempool output(s) replaced by confirmed spends",
            report.dropped
        ));
    }
    // Surface coins hidden by pending spends with the hiding txid (B13).
    let hiders = crate::mempool_conflict::spent_outpoint_hiders(
        history,
        &std::collections::HashSet::new(),
    );
    let mut hidden_pending = 0usize;
    for u in &filtered {
        let id = format!("{}:{}", u.txid, u.vout);
        if let Some((txid, false)) = hiders.get(&id) {
            hidden_pending += 1;
            if hidden_pending <= 5 {
                notes.push(format!(
                    "coin {id} hidden as spent by pending transaction {txid}; \
                     if that transaction never confirms, rescan/recheck to release it"
                ));
            }
        }
    }
    let (filtered, spent_dropped) = drop_utxos_spent_by_history(filtered, history);
    if spent_dropped > 0 {
        notes.push(format!(
            "dropped {spent_dropped} coin(s) already spent by a transaction in local history"
        ));
    }
    let cls = classify_utxos(window, &filtered, status.block_height);
    if !cls.invalid.is_empty() {
        return Err(Error::BackendUnavailable(format!(
            "sync incomplete: {} invalid UTXO(s) from Neutrino were rejected; \
             balances are not presented as complete",
            cls.invalid.len()
        )));
    }
    if !cls.unknown.is_empty() {
        return Err(Error::BackendUnavailable(format!(
            "sync incomplete: {} UTXO(s) on addresses outside the wallet window; \
             balances are not presented as complete",
            cls.unknown.len()
        )));
    }
    if cls.duplicates_collapsed > 0 {
        notes.push(format!(
            "collapsed {} duplicate UTXO row(s) from Neutrino",
            cls.duplicates_collapsed
        ));
    }
    let history_used = used_locations_from_history(window, history, wallet.network);
    let rep = reconcile_indices_with_used(wallet, &cls.coins, &history_used);
    Ok((cls, rep.changed()))
}

async fn fetch_history_complete(
    client: &NeutrinoClient,
) -> Result<Vec<crate::neutrino_client::NeutrinoTxRecord>> {
    client.transactions().await.map_err(|e| {
        Error::BackendUnavailable(format!(
            "sync incomplete: transaction history unavailable for mempool \
             conflict filter: {e}"
        ))
    })
}

/// Scan the wallet's address window against a Neutrino API, advancing the
/// wallet's receive/change indices past every funded address and re-scanning
/// with the grown window until stable (gap-limit handling).
///
/// Incomplete scans (deferred rescan, missing history, unstable UTXO set,
/// invalid/unknown UTXOs, gap scan still advancing at the round cap) return
/// `Err` — never a partial coin set presented as synced (B3/B5/C10).
pub async fn scan_wallet(
    client: &NeutrinoClient,
    wallet: &mut UnlockedWallet,
    status: &NeutrinoStatus,
    notes: &mut Vec<String>,
) -> Result<Classification> {
    scan_wallet_with_birthday(client, wallet, status, notes, None).await
}

/// Like [`scan_wallet`], with a known wallet birthday height (B4). Callers
/// that store a birthday must pass it; `None` scans from the network floor.
pub async fn scan_wallet_with_birthday(
    client: &NeutrinoClient,
    wallet: &mut UnlockedWallet,
    status: &NeutrinoStatus,
    notes: &mut Vec<String>,
    birthday_height: Option<u64>,
) -> Result<Classification> {
    if !neutrino_filters_caught_up(status) {
        return Err(Error::BackendUnavailable(
            "sync incomplete: Neutrino filters are not caught up".into(),
        ));
    }
    let mut round = 0u32;
    let mut watched: std::collections::HashSet<String> = std::collections::HashSet::new();
    loop {
        round += 1;
        let window = address_window(wallet, DEFAULT_GAP_LIMIT)?;
        let addrs = watch_list(&window);
        for addr in &addrs {
            client.watch_address(addr).await?;
        }
        // First round may skip the deep backfill only when daemon coverage
        // already starts at/below this wallet's floor and reaches the tip.
        // Grown windows backfill only the newly added addresses, from the
        // floor, so gap rounds do not re-scan the whole window each time.
        let new_addrs: Vec<String> = addrs
            .iter()
            .filter(|a| !watched.contains(*a))
            .cloned()
            .collect();
        watched.extend(addrs.iter().cloned());
        if round == 1 {
            force_backfill_window(
                client,
                &addrs,
                status,
                notes,
                wallet.network,
                birthday_height,
                false,
            )
            .await?;
        } else if !new_addrs.is_empty() {
            force_backfill_window(
                client,
                &new_addrs,
                status,
                notes,
                wallet.network,
                birthday_height,
                true,
            )
            .await?;
        }
        let utxos = poll_utxos(client, &addrs, notes).await?;
        let history = fetch_history_complete(client).await?;
        let (cls, changed) =
            finish_scan_round(wallet, &window, utxos, &history, status, notes)?;
        if !changed {
            return Ok(cls);
        }
        if round >= MAX_GAP_SCAN_ROUNDS {
            return Err(Error::BackendUnavailable(format!(
                "sync incomplete: address gap scan still advancing after \
                 {MAX_GAP_SCAN_ROUNDS} rounds; receive addresses must not be \
                 offered until a complete scan finishes"
            )));
        }
        notes.push(format!(
            "gap-limit scan advanced indices (round {round}); re-scanning"
        ));
    }
}

/// Catch the wallet window up to the Neutrino tip without requiring a Settings
/// password re-entry. Incomplete catch-ups error like [`scan_wallet`].
pub async fn catch_up_wallet_tip(
    client: &NeutrinoClient,
    wallet: &mut UnlockedWallet,
    status: &NeutrinoStatus,
    notes: &mut Vec<String>,
) -> Result<Classification> {
    if !neutrino_filters_caught_up(status) {
        return Err(Error::BackendUnavailable(
            "sync incomplete: Neutrino filters are not caught up".into(),
        ));
    }
    let tip = if status.filter_height > 0 {
        status.filter_height
    } else {
        status.block_height
    };
    let rescan = client
        .rescan_status()
        .await
        .map_err(|e| {
            Error::BackendUnavailable(format!(
                "sync incomplete: rescan status unavailable: {e}"
            ))
        })?;
    let last_scanned_tip = rescan.last_scanned_tip;

    let mut tip_rescanned = false;
    let mut round = 0u32;
    loop {
        round += 1;
        let window = address_window(wallet, DEFAULT_GAP_LIMIT)?;
        let addrs = watch_list(&window);
        for addr in &addrs {
            client.watch_address(addr).await?;
        }

        if !tip_rescanned {
            if tip > 0 && (last_scanned_tip <= 0 || (last_scanned_tip as u64) < tip) {
                let start = if last_scanned_tip <= 0 {
                    effective_backfill_floor(
                        tip,
                        wallet.network,
                        wallet.birthday_height,
                        rescan.last_start_height,
                    )
                } else {
                    rescan_start_height(tip, last_scanned_tip, wallet.birthday_height)
                };
                notes.push(format!(
                    "Neutrino tip catch-up from height {start} (tip {tip}, last scanned {last_scanned_tip})"
                ));
                run_rescan(client, &addrs, start, last_scanned_tip <= 0, notes)
                    .await
                    .map_err(|e| {
                        Error::BackendUnavailable(format!(
                            "tip catch-up rescan deferred: {e}"
                        ))
                    })?;
            } else {
                notes.push(format!(
                    "Neutrino already scanned through tip {tip} (last scanned {last_scanned_tip})"
                ));
            }
            tip_rescanned = true;
        }

        let utxos = poll_utxos(client, &addrs, notes).await?;
        let history = fetch_history_complete(client).await?;
        let (cls, changed) =
            finish_scan_round(wallet, &window, utxos, &history, status, notes)?;
        if !changed {
            return Ok(cls);
        }
        if round >= MAX_GAP_SCAN_ROUNDS {
            return Err(Error::BackendUnavailable(format!(
                "sync incomplete: address gap scan still advancing after \
                 {MAX_GAP_SCAN_ROUNDS} rounds"
            )));
        }
        notes.push(format!(
            "gap-limit scan advanced indices (round {round}); forced historical backfill"
        ));
        let grown = address_window(wallet, DEFAULT_GAP_LIMIT)?;
        let grown_addrs = watch_list(&grown);
        let new_addrs: Vec<String> = grown_addrs
            .iter()
            .filter(|a| !addrs.contains(a))
            .cloned()
            .collect();
        if !new_addrs.is_empty() {
            for addr in &new_addrs {
                client.watch_address(addr).await?;
            }
            force_backfill_window(
                client,
                &new_addrs,
                status,
                notes,
                wallet.network,
                wallet.birthday_height,
                true,
            )
            .await?;
        }
    }
}

/// Start a rescan and wait for it to finish; any deferral/failure errors.
async fn run_rescan(
    client: &NeutrinoClient,
    addrs: &[String],
    start: u64,
    force: bool,
    notes: &mut Vec<String>,
) -> Result<()> {
    if let Err(e) = client.wait_for_rescan_idle().await {
        notes.push(format!("rescan slot busy before rescan: {e}"));
    }
    let mut started = client.rescan_with_force(addrs, start, force).await;
    if started.is_err() {
        if let Err(e) = client.wait_for_rescan_idle().await {
            notes.push(format!("rescan slot still busy: {e}"));
        }
        started = client.rescan_with_force(addrs, start, force).await;
    }
    started?;
    let status = client.wait_for_rescan_idle().await?;
    if let Some(err) = status.last_error.as_deref().filter(|e| !e.trim().is_empty()) {
        return Err(Error::BackendUnavailable(format!(
            "Neutrino rescan failed: {err}"
        )));
    }
    Ok(())
}

/// Force a historical backfill from this wallet's floor (B4), unless daemon
/// coverage already starts at/below the floor and reaches the tip and the
/// window has not grown. Errors propagate (B5/C10); returns scanned-from.
async fn force_backfill_window(
    client: &NeutrinoClient,
    addrs: &[String],
    status: &NeutrinoStatus,
    notes: &mut Vec<String>,
    network: bitcoin::Network,
    birthday_height: Option<u64>,
    force_even_if_covered: bool,
) -> Result<Option<u64>> {
    let tip = if status.filter_height > 0 {
        status.filter_height
    } else {
        status.block_height
    };
    if tip == 0 {
        return Err(Error::BackendUnavailable(
            "sync incomplete: Neutrino tip is still 0".into(),
        ));
    }
    let rescan = client.rescan_status().await.map_err(|e| {
        Error::BackendUnavailable(format!(
            "sync incomplete: rescan status unavailable: {e}"
        ))
    })?;
    let floor = effective_backfill_floor(tip, network, birthday_height, rescan.last_start_height);
    let start_covered =
        rescan.last_start_height > 0 && (rescan.last_start_height as u64) <= floor;
    let tip_covered =
        rescan.last_scanned_tip > 0 && (rescan.last_scanned_tip as u64) >= tip.saturating_sub(2);
    if start_covered && tip_covered && !force_even_if_covered {
        notes.push(format!(
            "Neutrino coverage already from height {} through tip {tip}; \
             historical backfill not repeated",
            rescan.last_start_height
        ));
        return Ok(Some(rescan.last_start_height as u64));
    }
    if start_covered && rescan.last_scanned_tip > 0 && !force_even_if_covered {
        let catchup_start = (rescan.last_scanned_tip as u64).max(floor).min(tip).max(1);
        notes.push(format!(
            "Neutrino incremental catch-up from height {catchup_start} (tip {tip}, last scanned {}, coverage start {})",
            rescan.last_scanned_tip, rescan.last_start_height
        ));
        run_rescan(client, addrs, catchup_start, false, notes)
            .await
            .map_err(|e| {
                Error::BackendUnavailable(format!("sync incomplete: rescan deferred: {e}"))
            })?;
        return Ok(Some(catchup_start));
    }
    notes.push(format!(
        "Neutrino forced rescan from height {floor} (tip {tip}, last scanned {}, coverage start {})",
        rescan.last_scanned_tip, rescan.last_start_height
    ));
    run_rescan(client, addrs, floor, true, notes).await.map_err(|e| {
        Error::BackendUnavailable(format!("sync incomplete: rescan deferred: {e}"))
    })?;
    Ok(Some(floor))
}

/// True when Neutrino reports a caught-up, sane filter tip (C11): synced,
/// at least two peers, filter height at the block tip and not beyond it.
pub fn neutrino_filters_caught_up(status: &NeutrinoStatus) -> bool {
    status.synced
        && status.peers >= 2
        && status.block_height > 0
        && status.filter_height > 0
        && status.filter_height + 2 >= status.block_height
        && status.filter_height <= status.block_height + 2
}

/// Network-aware sanity: an eclipsed daemon frozen at an old height must
/// not pass as synced on Mainnet/Signet.
pub fn neutrino_status_sane_for_network(
    status: &NeutrinoStatus,
    network: bitcoin::Network,
) -> bool {
    if !neutrino_filters_caught_up(status) {
        return false;
    }
    let min_height = match network {
        bitcoin::Network::Bitcoin => 800_000,
        bitcoin::Network::Signet => 200_000,
        bitcoin::Network::Testnet => 2_000_000,
        _ => 1,
    };
    // C11 sanity gate in one place: synced + peers + checkpoint height +
    // filter/block consistency.
    status.is_trustworthy(min_height, 2)
}

/// Overall safety ceiling for initial/slow-connection Neutrino sync (90 min).
///
/// Sized for first-time Mainnet sync over a slow Tor circuit (~50 KB/s):
/// ~72 MB block headers (~24 min) + ~29 MB filter headers (~10 min) +
/// compact block filter prefetch & peer rotation (~25-55 min).
pub const NEUTRINO_SYNC_MAX_WAIT_SECS: u64 = 5400;

/// Maximum time without any height/filter/peer progress before declaring
/// Neutrino sync stalled (10 min). Resets whenever heights advance.
pub const NEUTRINO_SYNC_STALL_TIMEOUT_SECS: u64 = 600;

/// Production HTTP timeout for JoinMarket unlock/recover (60 min) so slow
/// Tor connections and deep historical rescans are not cut off mid-flight.
pub const JM_AUTH_HTTP_TIMEOUT_SECS: u64 = 3600;

pub async fn wait_for_neutrino_sync(
    client: &NeutrinoClient,
    notes: &mut Vec<String>,
) -> Result<NeutrinoStatus> {
    wait_for_neutrino_sync_inner(
        client,
        notes,
        None,
        Duration::from_secs(NEUTRINO_SYNC_MAX_WAIT_SECS),
        Duration::from_secs(NEUTRINO_SYNC_STALL_TIMEOUT_SECS),
    )
    .await
}

/// Like [`wait_for_neutrino_sync`] with network height sanity (C11).
pub async fn wait_for_neutrino_sync_for_network(
    client: &NeutrinoClient,
    notes: &mut Vec<String>,
    network: bitcoin::Network,
) -> Result<NeutrinoStatus> {
    wait_for_neutrino_sync_inner(
        client,
        notes,
        Some(network),
        Duration::from_secs(NEUTRINO_SYNC_MAX_WAIT_SECS),
        Duration::from_secs(NEUTRINO_SYNC_STALL_TIMEOUT_SECS),
    )
    .await
}

async fn wait_for_neutrino_sync_inner(
    client: &NeutrinoClient,
    notes: &mut Vec<String>,
    network: Option<bitcoin::Network>,
    max_wait: Duration,
    stall_timeout: Duration,
) -> Result<NeutrinoStatus> {
    let poll = if cfg!(test) {
        Duration::from_millis(1)
    } else {
        Duration::from_secs(2)
    };
    // Unit tests must not wait out the production sync timeout.
    let max_wait = if cfg!(test) {
        max_wait.min(Duration::from_secs(2))
    } else {
        max_wait
    };
    let stall_timeout = if cfg!(test) {
        stall_timeout.min(Duration::from_secs(2))
    } else {
        stall_timeout
    };
    let start = Instant::now();
    let mut last_progress_at = start;
    let mut last_block_height = 0u64;
    let mut last_filter_height = 0u64;
    let mut last_peers = 0u32;
    loop {
        let status = client.status().await?;
        let ok = match network {
            Some(n) => neutrino_status_sane_for_network(&status, n),
            None => neutrino_filters_caught_up(&status),
        };
        if ok {
            if start.elapsed() > Duration::from_secs(2) {
                notes.push(format!(
                    "waited {}s for Neutrino filters to catch up at height {}",
                    start.elapsed().as_secs(),
                    status.block_height
                ));
            }
            return Ok(status);
        }
        let progressed = status.block_height > last_block_height
            || status.filter_height > last_filter_height
            || (status.block_height == 0 && status.peers > last_peers);
        if progressed {
            last_block_height = last_block_height.max(status.block_height);
            last_filter_height = last_filter_height.max(status.filter_height);
            last_peers = last_peers.max(status.peers);
            last_progress_at = Instant::now();
        }
        if last_progress_at.elapsed() >= stall_timeout {
            return Err(Error::BackendUnavailable(format!(
                "sync incomplete: Neutrino stalled with no progress for {}s \
                 (height {}, filters {}, peers {}, synced={})",
                last_progress_at.elapsed().as_secs(),
                status.block_height,
                status.filter_height,
                status.peers,
                status.synced
            )));
        }
        if start.elapsed() >= max_wait {
            // Never scan on an unsynced/eclipsed view and call it synced.
            return Err(Error::BackendUnavailable(format!(
                "sync incomplete: Neutrino not fully synced after {}s \
                 (height {}, filters {}, peers {}, synced={})",
                start.elapsed().as_secs(),
                status.block_height,
                status.filter_height,
                status.peers,
                status.synced
            )));
        }
        tokio::time::sleep(poll).await;
    }
}

/// Wait until Neutrino's single rescan slot is idle.
pub async fn wait_for_idle_rescan_slot(
    client: &NeutrinoClient,
    notes: &mut Vec<String>,
) -> Result<crate::neutrino_client::NeutrinoRescanStatus> {
    match client.wait_for_rescan_idle().await {
        Ok(status) => {
            notes.push(format!(
                "Neutrino rescan slot idle (last scanned tip {})",
                status.last_scanned_tip
            ));
            Ok(status)
        }
        Err(err) => {
            notes.push(format!("Neutrino rescan slot did not become idle: {err}"));
            Err(err)
        }
    }
}

/// Poll UTXOs until two consecutive reads agree (B5: a first non-empty
/// partial set is not complete; persistent errors are not an empty wallet).
async fn poll_utxos(
    client: &NeutrinoClient,
    addrs: &[String],
    notes: &mut Vec<String>,
) -> Result<Vec<crate::neutrino_client::NeutrinoUtxo>> {
    let max_wait = if cfg!(test) {
        Duration::from_millis(200)
    } else {
        Duration::from_secs(60)
    };
    let poll = if cfg!(test) {
        Duration::from_millis(1)
    } else {
        Duration::from_secs(2)
    };
    let key = |utxos: &[crate::neutrino_client::NeutrinoUtxo]| {
        let mut k: Vec<String> = utxos
            .iter()
            .map(|u| format!("{}:{}:{}:{}:{}", u.txid, u.vout, u.value, u.address, u.height))
            .collect();
        k.sort();
        k.dedup();
        k
    };
    let start = Instant::now();
    let mut previous: Option<Vec<String>> = None;
    let mut last_err: Option<String>;
    loop {
        match client.utxos(addrs).await {
            Ok(utxos) => {
                let k = key(&utxos);
                if previous.as_ref() == Some(&k) {
                    return Ok(utxos);
                }
                previous = Some(k);
                last_err = None;
            }
            Err(e) => {
                last_err = Some(e.to_string());
                previous = None;
            }
        }
        if start.elapsed() >= max_wait {
            return Err(Error::BackendUnavailable(match last_err {
                Some(e) => format!("sync incomplete: UTXOs unavailable: {e}"),
                None => "sync incomplete: UTXO set did not stabilise".into(),
            }));
        }
        tokio::time::sleep(poll).await;
        let _ = notes;
    }
}


/// HTTP timeout for JM unlock/recover in production (historical backfill can be slow).
fn jm_auth_http_timeout() -> Duration {
    if cfg!(test) {
        Duration::from_secs(5)
    } else {
        Duration::from_secs(JM_AUTH_HTTP_TIMEOUT_SECS)
    }
}

/// Helper used by GUI: unlock, or recover only if the JoinMarket wallet is missing.
///
/// When `allow_recover` is false, never POST `/wallet/recover` again — a prior
/// recover in this process may still hold the admission lock. On timeout, poll
/// session until ready and unlock only.
pub async fn jm_recover_and_display(
    client: &JmClient,
    walletname: &str,
    password: &str,
    seedphrase: &str,
    bip39_passphrase: &str,
    allow_recover: bool,
    network: bitcoin::Network,
) -> Result<(String, WalletBalanceView)> {
    let timeout = jm_auth_http_timeout();
    // The BIP-39 passphrase is plumbed through (D9): recovering without it
    // would create/unlock a different, empty daemon wallet. The client is
    // the daemon's own (pinned-cert when a cert file is discoverable).
    let auth = client
        .unlock_or_recover_with_wait(
            walletname,
            password,
            seedphrase,
            bip39_passphrase,
            allow_recover,
            timeout,
        )
        .await?;
    let token = auth.token.clone();
    // Do not call JM new_address here: it advances JM's index with no Velum
    // index update, so Velum could later re-offer that address (B19).
    // Receive addresses come from Velum's own allocation/peeking.
    let view = client.wallet_display(walletname, &token, network).await?;
    Ok((token, view))
}

/// Convenience for tests: build receive address list without network.
pub fn local_address_list(wallet: &UnlockedWallet) -> Result<Vec<(Mixdepth, String)>> {
    let seed = wallet.seed();
    let mut out = Vec::new();
    for i in 0..wallet.mixdepth_count {
        let md = Mixdepth(i);
        let index = wallet
            .next_receive_index
            .get(i as usize)
            .copied()
            .unwrap_or(0);
        let addr = derive_address(
            &seed,
            wallet.network,
            AddressType::NativeSegwit,
            md,
            false,
            index,
        )?;
        out.push((md, addr));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jm_client::JmClientConfig;
    use crate::seed::MnemonicLength;
    use crate::neutrino_client::NeutrinoUtxo;
    use bitcoin::Network;
    use tempfile::TempDir;

    /// Responds to `/v1/utxos` with only the fixture UTXOs whose address was asked about.
    struct UtxoResponder(Vec<NeutrinoUtxo>);
    impl wiremock::Respond for UtxoResponder {
        fn respond(&self, req: &wiremock::Request) -> wiremock::ResponseTemplate {
            let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            let asked: std::collections::HashSet<String> = body["addresses"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a.as_str().unwrap().to_string())
                .collect();
            let hits: Vec<&NeutrinoUtxo> =
                self.0.iter().filter(|u| asked.contains(&u.address)).collect();
            wiremock::ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({ "utxos": hits }))
        }
    }

    #[test]
    fn rescan_start_height_never_uses_genesis_when_tip_is_known() {
        assert_eq!(
            rescan_start_height(334_184, 0, None),
            334_184 - RESCAN_SAFETY_LOOKBACK_BLOCKS
        );
        assert_eq!(rescan_start_height(100, 0, None), 1);
        assert_eq!(rescan_start_height(0, 0, None), 0);
        assert_eq!(rescan_start_height(334_184, 260_000, None), 260_000);
        assert_eq!(rescan_start_height(250_000, 260_000, None), 250_000);
        assert_eq!(rescan_start_height(334_184, 0, Some(229_047)), 229_047);
        assert_eq!(rescan_start_height(200_000, 0, Some(229_047)), 200_000);
        assert_eq!(rescan_start_height(334_184, 260_000, Some(1)), 260_000);
        assert_eq!(rescan_start_height(334_184, 0, Some(0)), 334_184 - RESCAN_SAFETY_LOOKBACK_BLOCKS);
    }

    #[test]
    fn default_neutrino_args_disable_auto_sync_watched() {
        let orch = SyncOrchestrator::new(crate::tor::TorPolicy::default()).unwrap();
        let args = &orch.neutrino.config().args;
        assert!(
            args.iter().any(|a| a == NEUTRINOD_DISABLE_AUTO_SYNC_WATCHED),
            "missing disable flag in {args:?}"
        );
        assert!(
            !args.iter().any(|a| a == "--auto-sync-watched" || a == "--auto-sync-watched=true"),
            "default true form must not remain in {args:?}"
        );
    }

    #[test]
    fn ensure_auto_sync_watched_disabled_overrides_any_prior_form() {
        let mut args = vec![
            "--listen=127.0.0.1:8334".into(),
            "--auto-sync-watched".into(),
        ];
        ensure_auto_sync_watched_disabled(&mut args);
        ensure_auto_sync_watched_disabled(&mut args);
        let flags: Vec<_> = args
            .iter()
            .filter(|a| a.contains("auto-sync-watched"))
            .cloned()
            .collect();
        assert_eq!(flags, vec![NEUTRINOD_DISABLE_AUTO_SYNC_WATCHED.to_string()]);
        assert!(args.iter().any(|a| a == "--listen=127.0.0.1:8334"));
    }

    #[test]
    fn neutrino_filters_caught_up_requires_tip() {
        assert!(neutrino_filters_caught_up(&NeutrinoStatus {
            synced: true,
            block_height: 100,
            filter_height: 100,
            peers: 2,
        }));
        assert!(!neutrino_filters_caught_up(&NeutrinoStatus {
            synced: false,
            block_height: 100,
            filter_height: 100,
            peers: 2,
        }));
        assert!(!neutrino_filters_caught_up(&NeutrinoStatus {
            synced: true,
            block_height: 100,
            filter_height: 0,
            peers: 2,
        }));
    }

    #[tokio::test]
    async fn recover_is_not_started_while_rescan_slot_is_busy() {
        use serde_json::json;
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let neutrino_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/rescan/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "in_progress": true,
                "last_started": 1,
                "last_finished": 0,
                "last_scanned_tip": 900000,
                "force_rescan_supported": true
            })))
            .mount(&neutrino_server)
            .await;
        let neutrino = NeutrinoClient::new(NeutrinoClientConfig {
            base_url: neutrino_server.uri(),
            auth_token: None,
            accept_invalid_certs: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap();

        let jm_server = MockServer::start().await;
        let recover = Mock::given(method("POST"))
            .and(path("/api/v1/wallet/recover"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "walletname": "privacy-wallet",
                "token": "tok",
                "refresh_token": "ref",
                "expires_in": 1800
            })))
            .expect(0)
            .mount_as_scoped(&jm_server)
            .await;
        let jm = JmClient::new(JmClientConfig {
            base_url: jm_server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap();

        // Same order as GuiSession::sync_wallet: wait for an idle slot, then
        // recover. A busy slot must fail before recover is posted.
        let mut notes = Vec::new();
        let err = wait_for_idle_rescan_slot(&neutrino, &mut notes)
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("stayed busy"), "{msg}");
        assert!(notes.iter().any(|n| n.contains("did not become idle")));
        if wait_for_idle_rescan_slot(&neutrino, &mut notes).await.is_ok() {
            let _ = jm
                .wallet_recover("privacy-wallet", "password-ok", "seed-words", "")
                .await;
        }
        drop(recover);
    }

    #[tokio::test]
    async fn scan_wallet_follows_gap_limit_and_stays_separated() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let dir = TempDir::new().unwrap();
        let mut w = UnlockedWallet::create(
            &dir.path().join("s.wallet"),
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Bitcoin,
            3,
        )
        .unwrap();
        // Fixture coins: md1 receive #4, #22, #40 (each only reachable once the
        // window has grown past the previous one), #90 (beyond any gap: must stay
        // unseen), md2 change #0, plus a foreign coin.
        let big = address_window(&w, 100).unwrap();
        let at = |md: u32, change: bool, i: u32| {
            big.iter()
                .find(|e| e.mixdepth == md && e.change == change && e.index == i)
                .unwrap()
                .address
                .clone()
        };
        let mk = |txid: &str, addr: String, v: u64| NeutrinoUtxo {
            txid: format!("{txid:0<64}"), vout: 0, value: v, address: addr, height: 90,
        };
        let fixture = vec![
            mk("a1", at(1, false, 4), 1_000),
            mk("a2", at(1, false, 22), 2_000),
            mk("a4", at(1, false, 40), 4_000),
            mk("a5", at(1, false, 90), 5_000),
            mk("a3", at(2, true, 0), 3_000),
            mk("zz", "bc1qforeign".into(), 9_999),
        ];
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/v1/rescan/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "in_progress": false,
                "last_started": 0,
                "last_finished": 0,
                "last_start_height": 0,
                "last_scanned_tip": 0,
                "force_rescan_supported": true
            })))
            .mount(&server).await;
        for (m, p) in [("POST", "/v1/watch/address"), ("POST", "/v1/rescan")] {
            Mock::given(method(m)).and(path(p))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status":"ok"})))
                .mount(&server).await;
        }
        Mock::given(method("POST")).and(path("/v1/utxos"))
            .respond_with(UtxoResponder(fixture))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/v1/transactions"))
            .respond_with(ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"transactions": []})))
            .mount(&server).await;
        let client = NeutrinoClient::new(NeutrinoClientConfig {
            base_url: server.uri(),
            auth_token: None,
            accept_invalid_certs: true,
            timeout: Duration::from_secs(10),
        })
        .unwrap();
        let status = NeutrinoStatus { synced: true, block_height: 100, filter_height: 100, peers: 2 };
        let mut notes = Vec::new();
        let cls = scan_wallet(&client, &mut w, &status, &mut notes).await.unwrap();

        assert_eq!(cls.coins.len(), 4, "chained coins found; coin beyond the gap is not");
        assert!(cls.coins.iter().all(|c| c.index != 90));
        assert_eq!(w.next_receive_index, vec![0, 41, 0]);
        assert_eq!(w.next_change_index, vec![0, 0, 1]);
        assert!(notes.iter().any(|n| n.contains("gap-limit")));
        let md2 = cls.coins.iter().find(|c| c.coin.mixdepth == 2).unwrap();
        assert!(md2.change);
        assert_eq!(md2.coin.confirmations, 11);
        // Fresh address now points past the funded index.
        let fresh = crate::hygiene::peek_receive_address(&w, Mixdepth(1)).unwrap();
        assert_eq!(fresh, at(1, false, 41));
        let requests = server.received_requests().await.unwrap();
        let rescans: Vec<_> = requests
            .iter()
            .filter(|r| r.url.path() == "/v1/rescan")
            .collect();
        assert!(!rescans.is_empty(), "production scan must POST /v1/rescan");
        for req in rescans {
            let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            let start = body["start_height"].as_u64();
            assert_ne!(start, Some(0), "production rescan must not start at genesis: {body}");
        }
        assert!(notes.iter().any(|n| n.contains("Neutrino forced rescan from height")));
    }

    #[tokio::test]
    async fn scan_wallet_explicit_birthday_backfills_earlier_than_recent_coverage() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let dir = TempDir::new().unwrap();
        let mut w = UnlockedWallet::create(
            &dir.path().join("s.wallet"),
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Bitcoin,
            1,
        )
        .unwrap();
        w.birthday_height = Some(700_000);
        let window = address_window(&w, DEFAULT_GAP_LIMIT).unwrap();
        let addr = window[0].address.clone();
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/v1/rescan/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "in_progress": false,
                "last_started": 100,
                "last_finished": 200,
                "last_start_height": 850000,
                "last_scanned_tip": 900000,
                "force_rescan_supported": true
            })))
            .mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/watch/address"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status":"ok"})))
            .mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/rescan"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status":"ok"})))
            .mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/utxos"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "utxos": [{
                    "txid": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "vout": 0,
                    "value": 42,
                    "address": addr,
                    "height": 710000
                }]
            })))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/v1/transactions"))
            .respond_with(ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"transactions": []})))
            .mount(&server).await;
        let client = NeutrinoClient::new(NeutrinoClientConfig {
            base_url: server.uri(),
            auth_token: None,
            accept_invalid_certs: true,
            timeout: Duration::from_secs(10),
        })
        .unwrap();
        let status = NeutrinoStatus {
            synced: true,
            block_height: 900000,
            filter_height: 900000,
            peers: 4,
        };
        let mut notes = Vec::new();
        let bday = w.birthday_height;
        let cls = scan_wallet_with_birthday(&client, &mut w, &status, &mut notes, bday)
            .await
            .unwrap();
        assert_eq!(cls.coins.len(), 1);
        let requests = server.received_requests().await.unwrap();
        let rescans: Vec<_> = requests
            .iter()
            .filter(|r| r.url.path() == "/v1/rescan")
            .collect();
        assert!(!rescans.is_empty());
        let body: serde_json::Value = serde_json::from_slice(&rescans[0].body).unwrap();
        assert_eq!(body["start_height"].as_u64(), Some(700_000), "explicit birthday earlier than last_start_height must force backfill");
        assert_eq!(body["force"].as_bool(), Some(true));
        assert!(notes.iter().any(|n| n.contains("from height 700000")));
    }

    #[tokio::test]
    async fn scan_wallet_legacy_none_birthday_respects_existing_neutrino_coverage() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let dir = TempDir::new().unwrap();
        let mut w = UnlockedWallet::create(
            &dir.path().join("legacy.wallet"),
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Signet,
            1,
        )
        .unwrap();
        assert_eq!(w.birthday_height, None);
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/v1/rescan/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "in_progress": false,
                "last_started": 100,
                "last_finished": 200,
                "last_start_height": 229285,
                "last_scanned_tip": 336050,
                "force_rescan_supported": true
            })))
            .mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/watch/address"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status":"ok"})))
            .mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/rescan"))
            .respond_with(ResponseTemplate::new(500).set_body_string("must not trigger genesis rescan"))
            .expect(0)
            .mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/utxos"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"utxos": []})))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/v1/transactions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"transactions": []})))
            .mount(&server).await;
        let client = NeutrinoClient::new(NeutrinoClientConfig {
            base_url: server.uri(),
            auth_token: None,
            accept_invalid_certs: true,
            timeout: Duration::from_secs(10),
        })
        .unwrap();
        let status = NeutrinoStatus {
            synced: true,
            block_height: 336050,
            filter_height: 336050,
            peers: 4,
        };
        let mut notes = Vec::new();
        let cls = scan_wallet(&client, &mut w, &status, &mut notes).await.unwrap();
        assert!(cls.coins.is_empty());
        assert!(notes.iter().any(|n| n.contains("historical backfill not repeated")));
    }

    #[tokio::test]
    async fn scan_wallet_legacy_none_birthday_catches_up_incrementally() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let dir = TempDir::new().unwrap();
        let mut w = UnlockedWallet::create(
            &dir.path().join("legacy-catchup.wallet"),
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Signet,
            1,
        )
        .unwrap();
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/v1/rescan/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "in_progress": false,
                "last_started": 100,
                "last_finished": 200,
                "last_start_height": 229285,
                "last_scanned_tip": 336000,
                "force_rescan_supported": true
            })))
            .mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/watch/address"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status":"ok"})))
            .mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/rescan"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status":"ok"})))
            .mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/utxos"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"utxos": []})))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/v1/transactions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"transactions": []})))
            .mount(&server).await;
        let client = NeutrinoClient::new(NeutrinoClientConfig {
            base_url: server.uri(),
            auth_token: None,
            accept_invalid_certs: true,
            timeout: Duration::from_secs(10),
        })
        .unwrap();
        let status = NeutrinoStatus {
            synced: true,
            block_height: 336050,
            filter_height: 336050,
            peers: 4,
        };
        let mut notes = Vec::new();
        scan_wallet(&client, &mut w, &status, &mut notes).await.unwrap();
        let requests = server.received_requests().await.unwrap();
        let rescans: Vec<_> = requests
            .iter()
            .filter(|r| r.url.path() == "/v1/rescan")
            .collect();
        assert_eq!(rescans.len(), 1);
        let body: serde_json::Value = serde_json::from_slice(&rescans[0].body).unwrap();
        assert_eq!(body["start_height"].as_u64(), Some(336_000));
        assert_eq!(body["force"].as_bool(), Some(false));
    }

    #[tokio::test]
    async fn scan_wallet_new_wallet_with_creation_birthday_never_scans_from_genesis() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let dir = TempDir::new().unwrap();
        let mut w = UnlockedWallet::create(
            &dir.path().join("fresh.wallet"),
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Signet,
            1,
        )
        .unwrap();
        w.birthday_height = Some(336_050 - NEW_WALLET_BIRTHDAY_MARGIN_BLOCKS);
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/v1/rescan/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "in_progress": false,
                "last_started": 0,
                "last_finished": 0,
                "last_start_height": 0,
                "last_scanned_tip": 0,
                "force_rescan_supported": true
            })))
            .mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/watch/address"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status":"ok"})))
            .mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/rescan"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status":"ok"})))
            .mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/utxos"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"utxos": []})))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/v1/transactions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"transactions": []})))
            .mount(&server).await;
        let client = NeutrinoClient::new(NeutrinoClientConfig {
            base_url: server.uri(),
            auth_token: None,
            accept_invalid_certs: true,
            timeout: Duration::from_secs(10),
        })
        .unwrap();
        let status = NeutrinoStatus {
            synced: true,
            block_height: 336_050,
            filter_height: 336_050,
            peers: 4,
        };
        let mut notes = Vec::new();
        let bday = w.birthday_height;
        scan_wallet_with_birthday(&client, &mut w, &status, &mut notes, bday)
            .await
            .unwrap();
        let requests = server.received_requests().await.unwrap();
        let rescans: Vec<_> = requests
            .iter()
            .filter(|r| r.url.path() == "/v1/rescan")
            .collect();
        assert_eq!(rescans.len(), 1);
        let body: serde_json::Value = serde_json::from_slice(&rescans[0].body).unwrap();
        assert_eq!(body["start_height"].as_u64(), Some(336_044));
    }

    #[test]
    fn local_addresses_are_bc1q() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("w.wallet");
        let w = UnlockedWallet::create(
            &path,
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Bitcoin,
            3,
        )
        .unwrap();
        let list = local_address_list(&w).unwrap();
        assert_eq!(list.len(), 3);
        assert!(list[0].1.starts_with("bc1q"));
    }

    #[test]
    fn backend_network_name_maps_bitcoin_to_mainnet() {
        assert_eq!(backend_network_name(bitcoin::Network::Bitcoin), "mainnet");
        assert_eq!(backend_network_name(bitcoin::Network::Signet), "signet");
        assert_eq!(backend_network_name(bitcoin::Network::Testnet), "testnet");
        assert_eq!(backend_network_name(bitcoin::Network::Regtest), "regtest");
    }

    #[tokio::test]
    async fn start_backends_fails_closed_when_tor_cannot_start() {
        use crate::supervisor::ComponentState;
        use crate::tor::{TorConfig, TorManager, TorPolicy};
        use std::path::PathBuf;
        use std::time::Duration;

        let dir = TempDir::new().unwrap();
        let policy = TorPolicy::default();
        let tor_cfg = TorConfig {
            binary: PathBuf::from("/nonexistent/tor-for-orchestrator-test"),
            socks_host: "127.0.0.1".into(),
            socks_port: 1, // almost certainly closed
            data_dir: dir.path().join("tor"),
            extra_torrc: vec![],
        };
        let tor = TorManager::new(policy.clone(), tor_cfg)
            .with_restart_policy(crate::supervisor::RestartPolicy::immediate(0))
            .with_startup_timeout(Duration::from_millis(50));

        let mut neutrino_cfg = crate::neutrino::NeutrinoConfig::default();
        neutrino_cfg.binary = PathBuf::from("/nonexistent/neutrinod");
        neutrino_cfg.workdir = Some(dir.path().join("neutrino"));
        // Deliberately omit TOR_PROXY so a mistaken start would also fail closed.
        neutrino_cfg.args = vec!["--listen=127.0.0.1:18334".into()];

        let mut orch = SyncOrchestrator {
            tor,
            neutrino: crate::neutrino::NeutrinoBackend::new(neutrino_cfg),
            jm: crate::jm_process::JmDaemon::new(crate::jm_process::JmDaemonConfig::default()),
            orderbook: crate::ob_process::OrderbookWatcherDaemon::new(crate::ob_process::OrderbookWatcherConfig::default()),
            neutrino_api: NeutrinoClientConfig::default(),
            prefer_jm_balances: false,
            desired_scan_start_height: None,
        };

        let err = orch.start_backends(false).await.unwrap_err();
        assert!(
            matches!(
                err,
                Error::TorRequired
                    | Error::BinaryNotFound(_)
                    | Error::Process(_)
                    | Error::BackendUnavailable(_)
            ),
            "got {err:?}"
        );
        // Neutrino must not have been started when Tor failed.
        assert!(!orch.neutrino.is_running().await);
        let status = orch.backend_status().await;
        assert!(status.fail_closed, "summary={}", status.summary);
        assert!(!status.network_allowed);
        assert!(
            matches!(
                status.tor.state,
                ComponentState::Failed | ComponentState::Backoff | ComponentState::Stopped
            ),
            "tor state={:?}",
            status.tor.state
        );
        assert_ne!(status.neutrino.state, ComponentState::Running);
        orch.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn catch_up_wallet_tip_errors_when_rescan_deferred() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let dir = TempDir::new().unwrap();
        let mut w = UnlockedWallet::create(
            &dir.path().join("tip.wallet"),
            "unit-test-password",
            MnemonicLength::Words12,
            Network::Bitcoin,
            1,
        )
        .unwrap();
        let server = MockServer::start().await;
        // Idle slot, but tip is ahead of last_scanned_tip so a catch-up is needed.
        Mock::given(method("GET"))
            .and(path("/v1/rescan/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "in_progress": false,
                "last_started": 1,
                "last_finished": 2,
                "last_start_height": 100,
                "last_scanned_tip": 200000,
                "force_rescan_supported": true
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/watch/address"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"status":"ok"})))
            .mount(&server)
            .await;
        // Rescan refuses — must not be treated as a successful tip catch-up.
        Mock::given(method("POST"))
            .and(path("/v1/rescan"))
            .respond_with(ResponseTemplate::new(503).set_body_string("rescan unavailable"))
            .mount(&server)
            .await;
        // Stale UTXOs would be tempting to return; they must not be fetched on failure.
        Mock::given(method("POST"))
            .and(path("/v1/utxos"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "utxos": [{
                    "txid": "deadbeef",
                    "vout": 0,
                    "value": 999,
                    "address": "bc1qstale",
                    "height": 199000
                }]
            })))
            .expect(0)
            .mount(&server)
            .await;

        let client = NeutrinoClient::new(NeutrinoClientConfig {
            base_url: server.uri(),
            auth_token: None,
            accept_invalid_certs: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        let status = NeutrinoStatus {
            synced: true,
            block_height: 200100,
            filter_height: 200100,
            peers: 2,
        };
        let mut notes = Vec::new();
        let err = catch_up_wallet_tip(&client, &mut w, &status, &mut notes)
            .await
            .expect_err("deferred tip catch-up must error");
        let msg = err.to_string();
        assert!(
            msg.contains("tip catch-up rescan deferred") || notes.iter().any(|n| n.contains("tip catch-up rescan deferred")),
            "msg={msg} notes={notes:?}"
        );
        assert!(
            matches!(err, Error::BackendUnavailable(_)),
            "expected BackendUnavailable, got {err:?}"
        );
    }

    #[tokio::test]
    async fn shutdown_is_idempotent_and_leaves_backends_stopped() {
        let mut orch = SyncOrchestrator::new(TorPolicy::default()).unwrap();
        orch.shutdown().await.unwrap();
        orch.shutdown().await.unwrap();
        let st = orch.backend_status().await;
        assert!(!st.neutrino.state.is_ready() || st.neutrino.state == crate::supervisor::ComponentState::External);
        // Tor may be External if the machine already has SOCKS; either way shutdown must not error.
        let _ = st;
    }

    #[test]
    fn subsystems_use_distinct_isolated_tor_endpoints() {
        let dir = TempDir::new().unwrap();
        let policy = TorPolicy::default();
        let tor = TorManager::new(
            policy,
            TorConfig {
                binary: std::path::PathBuf::from("/nonexistent/tor"),
                socks_host: "127.0.0.1".into(),
                socks_port: crate::tor::DEFAULT_TOR_SOCKS_PORT,
                data_dir: dir.path().join("tor"),
                extra_torrc: vec![],
            },
        );
        let mut orch = SyncOrchestrator {
            tor,
            neutrino: crate::neutrino::NeutrinoBackend::new(crate::neutrino::NeutrinoConfig::default()),
            jm: crate::jm_process::JmDaemon::new(crate::jm_process::JmDaemonConfig::default()),
            orderbook: crate::ob_process::OrderbookWatcherDaemon::new(crate::ob_process::OrderbookWatcherConfig::default()),
            neutrino_api: NeutrinoClientConfig::default(),
            prefer_jm_balances: false,
            desired_scan_start_height: None,
        };
        let jm_socks = orch.apply_joinmarket_tor_proxy();
        let neutrino_socks = orch.tor.config().socks_addr();
        assert_ne!(jm_socks, neutrino_socks);

        let mut ncfg = crate::neutrino::NeutrinoConfig::default();
        ncfg.args.clear();
        ncfg.env.clear();
        ensure_torproxy_arg(&mut ncfg.args, &neutrino_socks);
        ncfg.env.push(("TOR_PROXY".into(), neutrino_socks.clone()));
        assert_eq!(ncfg.tor_proxy_addr().as_deref(), Some(neutrino_socks.as_str()));

        assert_eq!(orch.jm.config().tor_socks_port, orch.tor.jm_socks_port());
        assert_eq!(orch.orderbook.config().tor_socks_port, orch.tor.jm_socks_port());
        assert_eq!(orch.jm.config().tor_socks_host, "127.0.0.1");
        for network in ["signet", "mainnet"] {
            let path = crate::jm_process::write_managed_config(
                &dir.path().join(network),
                "https://127.0.0.1:8334",
                &orch.jm.config().tor_socks_host,
                orch.jm.config().tor_socks_port,
                network,
                None,
            )
            .unwrap();
            let body = std::fs::read_to_string(path).unwrap();
            assert!(body.contains(&format!(
                "[tor]\nsocks_host = \"127.0.0.1\"\nsocks_port = {}\ncontrol_enabled = false",
                orch.tor.jm_socks_port()
            )), "{body}");
            assert!(!body.contains(&format!("socks_port = {}\n", orch.tor.config().socks_port)));
        }
        // A daemon still using the other subsystem's listener is stale.
        assert!(endpoint_is_stale(Some(&neutrino_socks), &jm_socks));
        assert!(!endpoint_is_stale(Some(&jm_socks), &jm_socks));
    }

    #[test]
    fn c1_clearnet_initial_sync_always_disabled() {
        for prior in [
            vec!["--clearnet-initial-sync=true".to_string()],
            vec!["--clearnet-initial-sync".to_string()],
            vec![],
        ] {
            let mut args = prior;
            ensure_clearnet_initial_sync_disabled(&mut args);
            assert!(clearnet_initial_sync_disabled(&args), "{args:?}");
            assert!(!args.iter().any(|a| a.contains("=true")));
        }
        let orch = SyncOrchestrator::new(crate::tor::TorPolicy::default()).unwrap();
        assert!(clearnet_initial_sync_disabled(&orch.neutrino.config().args));
        // Stale torproxy is replaced by the managed endpoint, exactly once.
        let mut args = vec!["--torproxy=1.2.3.4:1080".to_string()];
        ensure_torproxy_arg(&mut args, "127.0.0.1:9050");
        assert_eq!(args, vec!["--torproxy=127.0.0.1:9050".to_string()]);
    }

    #[test]
    fn b4_b11_scan_floor_and_status_sanity() {
        assert_eq!(wallet_scan_floor(Network::Bitcoin, None), 481_824);
        assert_eq!(wallet_scan_floor(Network::Signet, None), 1);
        assert_eq!(wallet_scan_floor(Network::Bitcoin, Some(700_000)), 700_000);
        assert_eq!(
            historical_backfill_start_for_network(900_000, Network::Bitcoin, None),
            481_824
        );
        // Eclipse/frozen tip and zero peers must not pass as synced.
        let frozen = NeutrinoStatus {
            synced: true, block_height: 100, filter_height: 100, peers: 4,
        };
        assert!(!neutrino_status_sane_for_network(&frozen, Network::Bitcoin));
        let no_peers = NeutrinoStatus {
            synced: true, block_height: 900_000, filter_height: 900_000, peers: 0,
        };
        assert!(!neutrino_filters_caught_up(&no_peers));
        let one_peer = NeutrinoStatus { peers: 1, ..no_peers.clone() };
        assert!(!neutrino_filters_caught_up(&one_peer));
    }

    #[tokio::test]
    async fn b5_history_failure_is_incomplete_not_synced() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let dir = TempDir::new().unwrap();
        let mut w = UnlockedWallet::create(
            &dir.path().join("h.wallet"), "unit-test-password",
            MnemonicLength::Words12, Network::Signet, 1,
        )
        .unwrap();
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/v1/rescan/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "in_progress": false, "last_start_height": 1,
                "last_scanned_tip": 300000, "force_rescan_supported": true
            })))
            .mount(&server).await;
        for p in ["/v1/watch/address", "/v1/rescan"] {
            Mock::given(method("POST")).and(path(p))
                .respond_with(ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"status":"ok"})))
                .mount(&server).await;
        }
        Mock::given(method("POST")).and(path("/v1/utxos"))
            .respond_with(ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"utxos": []})))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/v1/transactions"))
            .respond_with(ResponseTemplate::new(500).set_body_string("boom"))
            .mount(&server).await;
        let client = NeutrinoClient::new(NeutrinoClientConfig {
            base_url: server.uri(), auth_token: None,
            accept_invalid_certs: true, timeout: Duration::from_secs(5),
        })
        .unwrap();
        let status = NeutrinoStatus {
            synced: true, block_height: 300_000, filter_height: 300_000, peers: 3,
        };
        let mut notes = Vec::new();
        let err = scan_wallet(&client, &mut w, &status, &mut notes)
            .await
            .expect_err("missing history must not present as synced");
        assert!(err.to_string().contains("incomplete"), "{err}");
    }

    #[tokio::test]
    async fn b5_utxo_error_is_not_empty_wallet() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(method("POST")).and(path("/v1/utxos"))
            .respond_with(ResponseTemplate::new(500).set_body_string("boom"))
            .mount(&server).await;
        let client = NeutrinoClient::new(NeutrinoClientConfig {
            base_url: server.uri(), auth_token: None,
            accept_invalid_certs: true, timeout: Duration::from_secs(5),
        })
        .unwrap();
        let mut notes = Vec::new();
        let err = poll_utxos(&client, &["tb1qx".to_string()], &mut notes)
            .await
            .expect_err("utxo error must not become an empty coin set");
        assert!(err.to_string().contains("incomplete"), "{err}");
    }

    #[tokio::test]
    async fn b3_gap_scan_continues_past_eight_rounds() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let dir = TempDir::new().unwrap();
        let mut w = UnlockedWallet::create(
            &dir.path().join("g.wallet"), "unit-test-password",
            MnemonicLength::Words12, Network::Bitcoin, 1,
        )
        .unwrap();
        w.next_receive_index[0] = 200;
        let big = address_window(&w, 20).unwrap();
        w.next_receive_index[0] = 0;
        // Funded every 19 indices up to 209: needs >8 gap rounds to reach.
        let mut fixture = Vec::new();
        for (n, i) in (0..=209u32).step_by(19).enumerate() {
            let addr = big
                .iter()
                .find(|e| !e.change && e.index == i)
                .unwrap()
                .address
                .clone();
            fixture.push(NeutrinoUtxo {
                txid: format!("{:064x}", n + 1),
                vout: 0, value: 1_000, address: addr, height: 90,
            });
        }
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/v1/rescan/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "in_progress": false, "last_start_height": 0,
                "last_scanned_tip": 0, "force_rescan_supported": true
            })))
            .mount(&server).await;
        for p in ["/v1/watch/address", "/v1/rescan"] {
            Mock::given(method("POST")).and(path(p))
                .respond_with(ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"status":"ok"})))
                .mount(&server).await;
        }
        Mock::given(method("POST")).and(path("/v1/utxos"))
            .respond_with(UtxoResponder(fixture))
            .mount(&server).await;
        Mock::given(method("GET")).and(path("/v1/transactions"))
            .respond_with(ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"transactions": []})))
            .mount(&server).await;
        let client = NeutrinoClient::new(NeutrinoClientConfig {
            base_url: server.uri(), auth_token: None,
            accept_invalid_certs: true, timeout: Duration::from_secs(10),
        })
        .unwrap();
        let status = NeutrinoStatus {
            synced: true, block_height: 100, filter_height: 100, peers: 2,
        };
        let mut notes = Vec::new();
        let cls = scan_wallet(&client, &mut w, &status, &mut notes).await.unwrap();
        assert_eq!(cls.coins.len(), 12);
        assert_eq!(w.next_receive_index[0], 210);
    }

    #[test]
    fn stale_tor_endpoint_and_network_detection() {
        assert!(!endpoint_is_stale(None, "127.0.0.1:40000"));
        assert!(!endpoint_is_stale(Some("127.0.0.1:40000"), "127.0.0.1:40000"));
        assert!(endpoint_is_stale(Some("127.0.0.1:40000"), "127.0.0.1:40001"));
        assert!(!network_is_stale(None, "signet"));
        assert!(!network_is_stale(Some("Signet"), "signet"));
        assert!(network_is_stale(Some("mainnet"), "signet"));
        assert!(network_is_stale(Some("signet"), "mainnet"));
    }

}
