//! Loopback HTTP client for `neutrinod` (m0wer/neutrino-api).
//!
//! Used for sync status, watching receive addresses, and reading UTXO balances.
//! Private keys are never sent — only addresses and public chain queries.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{Error, Result};
use crate::logutil;
use crate::mixdepth::{Mixdepth, MixdepthBalance, WalletBalanceView};
use crate::process::validate_loopback_url;

/// Default Neutrino REST listen URL (TLS+auth by default in production builds).
pub const DEFAULT_NEUTRINO_API_URL: &str = "https://127.0.0.1:8334";

#[derive(Clone)]
pub struct NeutrinoClientConfig {
    pub base_url: String,
    pub auth_token: Option<String>,
    /// Deprecated no-op kept for API compatibility: invalid certificates
    /// are never accepted (audit C5). Pin the daemon's self-signed cert
    /// with [`NeutrinoClient::with_pinned_cert`] instead.
    pub accept_invalid_certs: bool,
    pub timeout: Duration,
}

impl std::fmt::Debug for NeutrinoClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NeutrinoClientConfig")
            .field("base_url", &"<loopback>")
            .field("auth_token", &self.auth_token.as_ref().map(|_| "<redacted>"))
            .field("accept_invalid_certs", &self.accept_invalid_certs)
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl Default for NeutrinoClientConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_NEUTRINO_API_URL.into(),
            auth_token: None,
            accept_invalid_certs: false,
            timeout: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeutrinoStatus {
    #[serde(default)]
    pub synced: bool,
    #[serde(default)]
    pub block_height: u64,
    #[serde(default)]
    pub filter_height: u64,
    #[serde(default)]
    pub peers: u32,
}

impl NeutrinoStatus {
    /// Sanity gate on the daemon's self-report (audit C11): a daemon
    /// eclipsed at an old height reports `synced` with both heights equal.
    /// Callers must require this (with a network checkpoint minimum height)
    /// before presenting balances as final. `min_peers` is the daemon's
    /// healthy threshold; 2 is the audit-recommended floor.
    pub fn is_trustworthy(&self, min_height: u64, min_peers: u32) -> bool {
        self.synced
            && self.peers >= min_peers
            && self.block_height >= min_height
            && self.filter_height + 2 >= self.block_height
            && self.filter_height <= self.block_height
    }
}

/// Body of `GET /v1/rescan/status` (m0wer/neutrino-api v1.5+ / neutrinod v1.8.0).
///
/// Extra fields such as `watched_addresses` and `server_version` are ignored.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NeutrinoRescanStatus {
    #[serde(default)]
    pub in_progress: bool,
    /// Unix seconds when the current or last scan was admitted; 0 if never started.
    #[serde(default)]
    pub last_started: i64,
    /// Unix seconds when the last scan finished or failed; 0 if still running / never finished.
    #[serde(default)]
    pub last_finished: i64,
    #[serde(default)]
    pub last_start_height: i64,
    #[serde(default)]
    pub last_scanned_tip: i64,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub force_rescan_supported: bool,
}

impl NeutrinoRescanStatus {
    pub fn is_idle(&self) -> bool {
        !self.in_progress
    }

    fn last_error_text(&self) -> Option<&str> {
        self.last_error
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

/// Production safety ceiling for waiting on Neutrino's single rescan slot
/// (60 min) so slow Tor connections and deep seed recoveries are not aborted
/// while actively scanning. Consecutive HTTP failures still fail fast.
pub const RESCAN_IDLE_TIMEOUT_SECS: u64 = 3600;

/// How long production waits for the single Neutrino rescan slot to go idle.
pub fn rescan_idle_timeout() -> Duration {
    if cfg!(test) {
        Duration::from_secs(2)
    } else {
        Duration::from_secs(RESCAN_IDLE_TIMEOUT_SECS)
    }
}

fn rescan_idle_poll() -> Duration {
    if cfg!(test) {
        Duration::from_millis(5)
    } else {
        Duration::from_secs(1)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeutrinoUtxo {
    pub txid: String,
    pub vout: u32,
    pub value: u64,
    pub address: String,
    #[serde(default)]
    pub height: u64,
}

/// One entry from Neutrino `GET /v1/transactions` (local tx history with hex).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NeutrinoTxRecord {
    pub txid: String,
    /// Raw transaction hex (used to detect conflicted mempool spends).
    #[serde(default)]
    pub hex: String,
    #[serde(default)]
    pub height: u64,
    #[serde(default)]
    pub confirmed: bool,
    #[serde(default)]
    pub addresses: Vec<String>,
    #[serde(default)]
    pub direction: String,
}

impl NeutrinoTxRecord {
    /// Prefer the explicit `confirmed` flag; height 0 also means unconfirmed.
    pub fn is_confirmed(&self) -> bool {
        self.confirmed && self.height > 0
    }
}

#[derive(Clone)]
pub struct NeutrinoClient {
    http: reqwest::Client,
    base_url: String,
    auth_token: Option<String>,
}

impl NeutrinoClient {
    pub fn new(config: NeutrinoClientConfig) -> Result<Self> {
        Self::build(config, None)
    }

    /// Client that pins the daemon's self-signed TLS certificate (PEM,
    /// e.g. `tls.cert` from the neutrinod data dir) instead of accepting
    /// invalid certificates (audit C4/C5).
    pub fn with_pinned_cert(config: NeutrinoClientConfig, cert_pem: &[u8]) -> Result<Self> {
        Self::build(config, Some(cert_pem))
    }

    fn build(config: NeutrinoClientConfig, pinned_cert_pem: Option<&[u8]>) -> Result<Self> {
        validate_loopback(&config.base_url)?;
        // Loopback-only client: never inherit proxy env, never follow
        // redirects (a squatted daemon answering 307 must not get the
        // original POST body re-sent off-box, audit C5), never accept
        // invalid certificates.
        let mut builder = reqwest::Client::builder()
            .timeout(config.timeout)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none());
        if let Some(pem) = pinned_cert_pem {
            let cert = reqwest::Certificate::from_pem(pem)
                .map_err(|_| Error::Config("invalid pinned Neutrino TLS certificate".into()))?;
            builder = builder
                .tls_built_in_root_certs(false)
                .add_root_certificate(cert);
        }
        let http = builder
            .build()
            .map_err(|_| Error::Http("failed to build Neutrino HTTP client".into()))?;
        Ok(Self {
            http,
            base_url: config.base_url.trim_end_matches('/').to_string(),
            auth_token: config.auth_token,
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    fn apply_auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(token) = &self.auth_token {
            req.bearer_auth(token)
        } else {
            req
        }
    }

    pub async fn status(&self) -> Result<NeutrinoStatus> {
        let req = self.apply_auth(self.http.get(self.url("/v1/status")));
        let resp = req.send().await.map_err(|e| http_error(&e))?;
        if !resp.status().is_success() {
            return Err(Error::Http(format!("neutrino status {}", resp.status())));
        }
        resp.json().await.map_err(|e| http_error(&e))
    }

    pub async fn watch_address(&self, address: &str) -> Result<()> {
        let req = self.apply_auth(
            self.http
                .post(self.url("/v1/watch/address"))
                .json(&json!({ "address": address })),
        );
        let resp = req.send().await.map_err(|e| Error::Http(e.to_string()))?;
        if !resp.status().is_success() {
            // Status only: daemon error bodies can echo addresses/tokens (C16).
            return Err(Error::Http(format!("watch address failed: HTTP {}", resp.status().as_u16())));
        }
        Ok(())
    }

    pub async fn rescan(&self, addresses: &[String], start_height: u64) -> Result<()> {
        self.rescan_with_force(addresses, start_height, false).await
    }

    /// Rescan `addresses` from `start_height`, optionally forcing a historical
    /// backfill.
    ///
    /// Without `force`, Neutrino skips any range already covered by
    /// `last_scanned_tip`. Addresses watched after that range was scanned then
    /// never see their earlier outputs. `force: true` rescans the requested
    /// addresses from `start_height` even when that range is already covered.
    pub async fn rescan_with_force(
        &self,
        addresses: &[String],
        start_height: u64,
        force: bool,
    ) -> Result<()> {
        let req = self.apply_auth(
            self.http
                .post(self.url("/v1/rescan"))
                .json(&json!({
                    "start_height": start_height,
                    "addresses": addresses,
                    "force": force,
                })),
        );
        let resp = req.send().await.map_err(|e| Error::Http(e.to_string()))?;
        // 409 means a scan is already running — treat as acceptable.
        // 409: wait for idle, then re-issue once (audit C10).
        // 409 means a scan is already running, but not necessarily one
        // covering our addresses (audit C10): wait for the slot to go
        // idle, then re-issue once so coverage is ours. A second 409 is
        // an error, never silent success.
        if resp.status().as_u16() == 409 {
            self.wait_for_rescan_idle().await?;
            let retry = self.apply_auth(
                self.http
                    .post(self.url("/v1/rescan"))
                    .json(&json!({
                        "start_height": start_height,
                        "addresses": addresses,
                        "force": force,
                    })),
            );
            let resp = retry.send().await.map_err(|e| http_error(&e))?;
            if resp.status().as_u16() == 409 {
                return Err(Error::BackendUnavailable(
                    "Neutrino rescan slot busy again after waiting; scan coverage unverified"
                        .into(),
                ));
            }
            if !resp.status().is_success() {
                return Err(Error::Http(format!(
                    "rescan failed: HTTP {}",
                    resp.status().as_u16()
                )));
            }
            return Ok(());
        }
        if !resp.status().is_success() {
            // Status only: daemon error bodies can echo addresses/tokens (C16).
            return Err(Error::Http(format!("rescan failed: HTTP {}", resp.status().as_u16())));
        }
        Ok(())
    }

    pub async fn rescan_status(&self) -> Result<NeutrinoRescanStatus> {
        let req = self.apply_auth(self.http.get(self.url("/v1/rescan/status")));
        let resp = req.send().await.map_err(|e| Error::Http(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(Error::Http(format!(
                "neutrino rescan status {}",
                resp.status()
            )));
        }
        resp.json().await.map_err(|e| http_error(&e))
    }

    /// Poll `GET /v1/rescan/status` until `in_progress` is false.
    ///
    /// Neutrino serializes auto-sync, watch-address removal, and `POST /v1/rescan`
    /// on one slot. Filters can already look caught up while that slot is still
    /// held (often `--auto-sync-watched`). There is no supported API to clear a
    /// stuck slot: `force` on `POST /v1/rescan` only starts a new scan when the
    /// slot is already idle, and deleting `rescan_state.db` or `neutrino.db`
    /// would drop persisted watch/UTXO state. `last_scanned_tip` is written
    /// only when a scan finishes, so an unchanged `rescan_state.db` is not a
    /// safe mid-scan progress signal. If the slot stays busy until the
    /// timeout, fail rather than starting JoinMarket recover into a 409.
    pub async fn wait_for_rescan_idle(&self) -> Result<NeutrinoRescanStatus> {
        let timeout = rescan_idle_timeout();
        let poll = rescan_idle_poll();
        let start = std::time::Instant::now();
        let mut last: Option<NeutrinoRescanStatus> = None;
        let mut consecutive_errors = 0u32;
        const MAX_CONSECUTIVE_ERRORS: u32 = 15;
        loop {
            match self.rescan_status().await {
                Ok(status) if status.is_idle() => return Ok(status),
                Ok(status) => {
                    consecutive_errors = 0;
                    last = Some(status);
                }
                Err(err) => {
                    consecutive_errors += 1;
                    if consecutive_errors >= MAX_CONSECUTIVE_ERRORS || start.elapsed() >= timeout {
                        return Err(Error::BackendUnavailable(format!(
                            "Neutrino rescan slot did not become idle after {}s ({err})",
                            start.elapsed().as_secs()
                        )));
                    }
                }
            }
            if start.elapsed() >= timeout {
                return Err(busy_slot_error(start.elapsed(), last.as_ref()));
            }
            tokio::time::sleep(poll).await;
        }
    }

    pub async fn utxos(&self, addresses: &[String]) -> Result<Vec<NeutrinoUtxo>> {
        let req = self.apply_auth(
            self.http
                .post(self.url("/v1/utxos"))
                .json(&json!({
                    "addresses": addresses,
                    "include_mempool": true,
                })),
        );
        let resp = req.send().await.map_err(|e| Error::Http(e.to_string()))?;
        if !resp.status().is_success() {
            // Status only: daemon error bodies can echo addresses/tokens (C16).
            return Err(Error::Http(format!("utxos failed: HTTP {}", resp.status().as_u16())));
        }
        let body: UtxosResponse = resp.json().await.map_err(|e| http_error(&e))?;
        validate_and_dedupe_utxos(body.utxos)
    }

    /// Read a block's timestamp from the local daemon's stored headers.
    /// neutrino-api v1.8.0: GET /v1/block/{height}/header.
    pub(crate) async fn block_header_time(&self, height: u64) -> std::result::Result<u64, HeaderTimeError> {
        #[derive(Deserialize)]
        struct Header {
            height: u64,
            timestamp: i64,
        }
        if height > i32::MAX as u64 {
            return Err(HeaderTimeError::Missing);
        }
        let req = self
            .apply_auth(self.http.get(self.url(&format!("/v1/block/{height}/header"))))
            .timeout(Duration::from_millis(600));
        let mut resp = req.send().await.map_err(|_| HeaderTimeError::Unavailable)?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(HeaderTimeError::Missing);
        }
        if !resp.status().is_success() {
            return Err(HeaderTimeError::Unavailable);
        }
        const LIMIT: usize = 16 * 1024;
        if resp.content_length().is_some_and(|n| n > LIMIT as u64) {
            return Err(HeaderTimeError::Unavailable);
        }
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|_| HeaderTimeError::Unavailable)? {
            if body.len() + chunk.len() > LIMIT {
                return Err(HeaderTimeError::Unavailable);
            }
            body.extend_from_slice(&chunk);
        }
        let header: Header = serde_json::from_slice(&body).map_err(|_| HeaderTimeError::Missing)?;
        if header.height != height || header.timestamp <= 0 || header.timestamp > u32::MAX as i64 {
            return Err(HeaderTimeError::Missing);
        }
        Ok(header.timestamp as u64)
    }

    /// Local transaction history from Neutrino (`GET /v1/transactions`).
    ///
    /// Loopback only. Used to drop replaced mempool outputs that spend an
    /// input already spent by a confirmed transaction.
    pub async fn transactions(&self) -> Result<Vec<NeutrinoTxRecord>> {
        let req = self.apply_auth(self.http.get(self.url("/v1/transactions")));
        let resp = req.send().await.map_err(|e| Error::Http(e.to_string()))?;
        if !resp.status().is_success() {
            // Status only: daemon error bodies can echo addresses/tokens (C16).
            return Err(Error::Http(format!("transactions failed: HTTP {}", resp.status().as_u16())));
        }
        let body: TransactionsResponse =
            resp.json().await.map_err(|e| http_error(&e))?;
        Ok(body.transactions)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderTimeError {
    Missing,
    Unavailable,
}

#[derive(Debug, Deserialize)]
struct UtxosResponse {
    #[serde(default)]
    utxos: Vec<NeutrinoUtxo>,
}

#[derive(Debug, Deserialize)]
struct TransactionsResponse {
    #[serde(default)]
    transactions: Vec<NeutrinoTxRecord>,
}

fn busy_slot_error(elapsed: Duration, last: Option<&NeutrinoRescanStatus>) -> Error {
    let detail = match last {
        Some(status) => {
            let mut parts = vec![
                format!("in_progress={}", status.in_progress),
                format!("last_started={}", status.last_started),
                format!("last_finished={}", status.last_finished),
                format!("last_scanned_tip={}", status.last_scanned_tip),
            ];
            if let Some(err) = status.last_error_text() {
                // Daemon-supplied text: scrub before it reaches UI/notes.
                parts.push(format!("last_error={}", logutil::scrub_for_log(err)));
            }
            parts.join(", ")
        }
        None => "rescan status was never read".into(),
    };
    Error::BackendUnavailable(format!(
        "Neutrino rescan slot stayed busy for {}s ({detail}).          There is no supported way to clear a stuck slot; not starting JoinMarket recover",
        elapsed.as_secs()
    ))
}

fn validate_loopback(base_url: &str) -> Result<()> {
    validate_loopback_url(base_url).map(|_| ())
}

/// reqwest errors can embed the request URL; keep only a scrubbed,
/// bounded summary (audit C16).
fn http_error(e: &reqwest::Error) -> Error {
    let kind = if e.is_timeout() {
        "timeout"
    } else if e.is_connect() {
        "connect failed"
    } else if e.is_decode() {
        "invalid response body"
    } else if let Some(status) = e.status() {
        return Error::Http(format!("neutrino HTTP {}", status.as_u16()));
    } else {
        "request failed"
    };
    Error::Http(format!("neutrino {kind}"))
}

/// Dedupe by outpoint and reject impossible rows (audit C11): a lying or
/// eclipsed daemon must not double-count coins or invent value.
fn validate_and_dedupe_utxos(utxos: Vec<NeutrinoUtxo>) -> Result<Vec<NeutrinoUtxo>> {
    const MAX_MONEY_SATS: u64 = 21_000_000 * 100_000_000;
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(utxos.len());
    for utxo in utxos {
        if utxo.value > MAX_MONEY_SATS || utxo.address.trim().is_empty() || utxo.txid.is_empty() {
            return Err(Error::BackendUnavailable(
                "Neutrino returned an invalid UTXO row; refusing to trust balances".into(),
            ));
        }
        if seen.insert((utxo.txid.clone(), utxo.vout)) {
            out.push(utxo);
        }
    }
    Ok(out)
}

fn sync_status_text(status: &NeutrinoStatus) -> String {
    if status.synced {
        format!(
            "Neutrino synced at height {} (filters {}), {} peers",
            status.block_height, status.filter_height, status.peers
        )
    } else {
        format!(
            "Neutrino syncing… headers {} / filters {}, {} peers",
            status.block_height, status.filter_height, status.peers
        )
    }
}

/// Build a mixdepth-labeled balance view from classified coins.
///
/// `receive_addresses` carries the *next unused* receive address per mixdepth.
/// Frozen and unconfirmed coins count toward the balance but not toward `available`.
pub fn balance_view_from_coins(
    receive_addresses: &[(Mixdepth, String)],
    coins: &[crate::mixdepth::CoinRef],
    status: &NeutrinoStatus,
    network: bitcoin::Network,
) -> WalletBalanceView {
    let mut total = 0u64;
    let mut available = 0u64;
    let mut incoming_total = 0u64;
    let mut rows = Vec::with_capacity(receive_addresses.len());
    for (md, addr) in receive_addresses {
        let mut bal = 0u64;
        let mut avail = 0u64;
        let mut incoming = 0u64;
        let mut incoming_count = 0u32;
        for c in coins.iter().filter(|c| c.mixdepth == md.0) {
            bal = bal.saturating_add(c.value_sats);
            if !c.frozen && c.confirmations > 0 {
                // Available matches Coins spendable: confirmed and not frozen.
                avail = avail.saturating_add(c.value_sats);
            } else if !c.frozen && c.confirmations == 0 {
                incoming = incoming.saturating_add(c.value_sats);
                incoming_count = incoming_count.saturating_add(1);
            }
        }
        total = total.saturating_add(bal);
        available = available.saturating_add(avail);
        incoming_total = incoming_total.saturating_add(incoming);
        let mut row = MixdepthBalance::new(*md, bal, avail, Some(addr.clone()));
        row.incoming_sats = incoming;
        row.incoming_coin_count = incoming_count;
        rows.push(row);
    }
    WalletBalanceView {
        total_sats: total,
        available_sats: available,
        incoming_sats: incoming_total,
        mixdepths: rows,
        sync_status: sync_status_text(status),
        hygiene_policy: crate::hygiene::hygiene_policy_summary(network),
    }
}

/// Merge Neutrino UTXOs into a mixdepth-labeled balance view.
pub fn balance_view_from_utxos(
    addresses_by_mixdepth: &[(Mixdepth, String)],
    utxos: &[NeutrinoUtxo],
    status: &NeutrinoStatus,
    network: bitcoin::Network,
) -> WalletBalanceView {
    let mut mixdepths = Vec::with_capacity(addresses_by_mixdepth.len());
    let mut total = 0u64;
    // Duplicate rows count once (C11); sums saturate instead of wrapping.
    let deduped = validate_and_dedupe_utxos(utxos.to_vec()).unwrap_or_default();
    for (md, addr) in addresses_by_mixdepth {
        let sats: u64 = deduped
            .iter()
            .filter(|u| u.address == *addr)
            .fold(0u64, |acc, u| acc.saturating_add(u.value));
        total = total.saturating_add(sats);
        let mut row = MixdepthBalance::new(*md, sats, sats, Some(addr.clone()));
        for u in deduped.iter().filter(|u| u.address == *addr && u.height == 0) {
            row.incoming_sats = row.incoming_sats.saturating_add(u.value);
            row.incoming_coin_count = row.incoming_coin_count.saturating_add(1);
        }
        mixdepths.push(row);
    }
    let sync_status = sync_status_text(status);
    let incoming_sats = mixdepths
        .iter()
        .fold(0u64, |acc, b| acc.saturating_add(b.incoming_sats));
    WalletBalanceView {
        total_sats: total,
        available_sats: total,
        incoming_sats,
        mixdepths,
        sync_status,
        hygiene_policy: crate::hygiene::hygiene_policy_summary(network),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixdepth::Mixdepth;
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn client_config_debug_hides_token() {
        let cfg = NeutrinoClientConfig {
            auth_token: Some("NEUTRINO-SECRET".into()),
            ..Default::default()
        };
        assert!(!format!("{cfg:?}").contains("NEUTRINO-SECRET"));
    }

    #[test]
    fn rejects_non_loopback() {
        let cfg = NeutrinoClientConfig {
            base_url: "https://example.com:8334".into(),
            ..Default::default()
        };
        assert!(NeutrinoClient::new(cfg).is_err());
    }

    #[test]
    fn merge_utxos_by_address() {
        let addrs = vec![
            (Mixdepth(0), "bc1qaaa".into()),
            (Mixdepth(1), "bc1qbbb".into()),
        ];
        let utxos = vec![
            NeutrinoUtxo {
                txid: "aa".into(),
                vout: 0,
                value: 1000,
                address: "bc1qaaa".into(),
                height: 1,
            },
            NeutrinoUtxo {
                txid: "bb".into(),
                vout: 1,
                value: 2000,
                address: "bc1qaaa".into(),
                height: 2,
            },
        ];
        let status = NeutrinoStatus {
            synced: true,
            block_height: 10,
            filter_height: 10,
            peers: 2,
        };
        let view = balance_view_from_utxos(&addrs, &utxos, &status, bitcoin::Network::Bitcoin);
        assert_eq!(view.total_sats, 3000);
        assert_eq!(view.mixdepths[0].balance_sats, 3000);
        assert_eq!(view.mixdepths[1].balance_sats, 0);
        assert!(view.sync_status.contains("synced"));
    }

    #[test]
    fn coin_balance_view_separates_mixdepths_and_frozen() {
        let coin = |u: &str, md: u32, v: u64, frozen: bool| crate::mixdepth::CoinRef {
            utxo: u.into(),
            mixdepth: md,
            value_sats: v,
            address: format!("bc1q{u}"),
            confirmations: 3,
            frozen,
            locktime: None,
        };
        let recv = vec![
            (Mixdepth(0), "bc1qr0".to_string()),
            (Mixdepth(1), "bc1qr1".to_string()),
            (Mixdepth(2), "bc1qr2".to_string()),
        ];
        let mut pending = coin("d", 1, 500, false);
        pending.confirmations = 0;
        let mut frozen_pending = coin("e", 1, 60, true);
        frozen_pending.confirmations = 0;
        let coins = vec![coin("a", 0, 100, false), coin("b", 0, 50, true), coin("c", 2, 7, false), pending, frozen_pending];
        let status = NeutrinoStatus { synced: false, block_height: 5, filter_height: 4, peers: 1 };
        let v = balance_view_from_coins(&recv, &coins, &status, bitcoin::Network::Bitcoin);
        assert_eq!(v.total_sats, 717);
        assert_eq!(v.available_sats, 107);
        // Incoming: unconfirmed + unfrozen only, per pocket and total.
        assert_eq!(v.incoming_sats, 500);
        assert_eq!(v.mixdepths[1].incoming_sats, 500);
        assert_eq!(v.mixdepths[1].incoming_coin_count, 1);
        assert_eq!(v.mixdepths[0].incoming_sats, 0);
        assert_eq!((v.mixdepths[0].balance_sats, v.mixdepths[0].available_sats), (150, 100));
        // Pocket balance includes incoming + frozen-pending; none available.
        assert_eq!(v.mixdepths[1].balance_sats, 560);
        assert_eq!(v.mixdepths[1].available_sats, 0);
        assert_eq!(v.mixdepths[2].balance_sats, 7);
        assert_eq!(v.mixdepths[1].receive_address.as_deref(), Some("bc1qr1"));
        assert!(v.sync_status.contains("syncing"));
        assert!(!v.hygiene_policy.is_empty());
        assert!(v.hygiene_policy.contains("bc1q"));
    }

    #[test]
    fn live_balance_views_use_wallet_network_receive_hint() {
        // The synced home balance comes from these builders; on Signet the hint
        // must say tb1q (matching the Coins page), on Mainnet bc1q.
        let recv = vec![(Mixdepth(0), "tb1qr0".to_string())];
        let status = NeutrinoStatus {
            synced: true,
            block_height: 10,
            filter_height: 10,
            peers: 1,
        };
        for network in [
            bitcoin::Network::Signet,
            bitcoin::Network::Testnet,
            bitcoin::Network::Regtest,
            bitcoin::Network::Bitcoin,
        ] {
            let expected = crate::hygiene::hygiene_policy_summary(network);
            let from_coins = balance_view_from_coins(&recv, &[], &status, network);
            let from_utxos = balance_view_from_utxos(&recv, &[], &status, network);
            assert_eq!(from_coins.hygiene_policy, expected);
            assert_eq!(from_utxos.hygiene_policy, expected);
        }
        let signet = balance_view_from_coins(&recv, &[], &status, bitcoin::Network::Signet);
        assert!(signet.hygiene_policy.contains("tb1q"));
        assert!(!signet.hygiene_policy.contains("bc1q"));
    }

    #[test]
    fn coin_balance_view_excludes_unconfirmed_from_available() {
        let coin = |u: &str, v: u64, conf: u32| crate::mixdepth::CoinRef {
            utxo: u.into(),
            mixdepth: 0,
            value_sats: v,
            address: format!("bc1q{u}"),
            confirmations: conf,
            frozen: false,
            locktime: None,
        };
        let recv = vec![(Mixdepth(0), "bc1qr0".to_string())];
        let coins = vec![coin("confirmed", 789_025, 3), coin("pending", 12_345, 0)];
        let status = NeutrinoStatus {
            synced: true,
            block_height: 10,
            filter_height: 10,
            peers: 1,
        };
        let v = balance_view_from_coins(&recv, &coins, &status, bitcoin::Network::Bitcoin);
        assert_eq!(v.total_sats, 801_370);
        assert_eq!(v.available_sats, 789_025);
        assert_eq!(v.mixdepths[0].balance_sats, 801_370);
        assert_eq!(v.mixdepths[0].available_sats, 789_025);
    }

    #[tokio::test]
    async fn status_and_utxos_against_mock() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "synced": false,
                "block_height": 100,
                "filter_height": 90,
                "peers": 1
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/watch/address"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status":"ok"})))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/rescan"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status":"started"})))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/utxos"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "utxos": [{
                    "txid": "ab",
                    "vout": 0,
                    "value": 42,
                    "address": "bc1qtest",
                    "height": 100
                }]
            })))
            .mount(&server)
            .await;

        // wiremock binds to 127.0.0.1 — allowed by loopback check.
        let cfg = NeutrinoClientConfig {
            base_url: server.uri(),
            auth_token: None,
            accept_invalid_certs: true,
            timeout: std::time::Duration::from_secs(5),
        };
        let client = NeutrinoClient::new(cfg).unwrap();
        let st = client.status().await.unwrap();
        assert_eq!(st.block_height, 100);
        client.watch_address("bc1qtest").await.unwrap();
        client.rescan(&["bc1qtest".into()], 0).await.unwrap();
        let utxos = client.utxos(&["bc1qtest".into()]).await.unwrap();
        assert_eq!(utxos[0].value, 42);
    }

    fn test_client(server: &MockServer) -> NeutrinoClient {
        let cfg = NeutrinoClientConfig {
            base_url: server.uri(),
            auth_token: None,
            accept_invalid_certs: true,
            timeout: std::time::Duration::from_secs(5),
        };
        NeutrinoClient::new(cfg).unwrap()
    }

    fn busy_body() -> serde_json::Value {
        json!({
            "in_progress": true,
            "last_started": 100,
            "last_finished": 0,
            "last_start_height": 229047,
            "last_scanned_tip": 260000,
            "last_error": "",
            "force_rescan_supported": true
        })
    }

    fn idle_body() -> serde_json::Value {
        json!({
            "in_progress": false,
            "last_started": 100,
            "last_finished": 200,
            "last_start_height": 229047,
            "last_scanned_tip": 260000,
            "force_rescan_supported": true
        })
    }

    #[test]
    fn rejects_loopback_lookalikes_and_defaults_to_verified_certs() {
        assert!(!NeutrinoClientConfig::default().accept_invalid_certs);
        for bad in [
            "http://127.0.0.1.evil.example:8334",
            "http://127.0.0.1@evil.example:8334",
            "http://localhost:8334",
            "http://localhost.evil.example:8334",
        ] {
            let cfg = NeutrinoClientConfig {
                base_url: bad.into(),
                ..Default::default()
            };
            assert!(NeutrinoClient::new(cfg).is_err(), "accepted {bad}");
        }
    }

    #[test]
    fn status_trust_gate_rejects_eclipsed_daemon() {
        let eclipsed = NeutrinoStatus {
            synced: true,
            block_height: 100,
            filter_height: 100,
            peers: 0,
        };
        assert!(!eclipsed.is_trustworthy(800_000, 2));
        let healthy = NeutrinoStatus {
            synced: true,
            block_height: 850_000,
            filter_height: 850_000,
            peers: 4,
        };
        assert!(healthy.is_trustworthy(800_000, 2));
    }

    #[tokio::test]
    async fn redirects_are_never_followed_and_error_bodies_not_leaked() {
        // C5/C16: a squatted daemon answering 307 to another server must
        // not get the request re-sent; error bodies stay out of errors.
        let target = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/utxos"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"utxos": []})))
            .mount(&target)
            .await;
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/utxos"))
            .respond_with(
                ResponseTemplate::new(307)
                    .insert_header("Location", format!("{}/v1/utxos", target.uri())),
            )
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/watch/address"))
            .respond_with(ResponseTemplate::new(500).set_body_string(
                "failed for bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq token=supersecret",
            ))
            .mount(&server)
            .await;
        let client = test_client(&server);
        assert!(client.utxos(&["bc1qtest".into()]).await.is_err());
        let received = target.received_requests().await.unwrap();
        assert!(received.is_empty(), "redirect target must see nothing");
        let err = client.watch_address("bc1qtest").await.unwrap_err();
        let msg = err.to_string();
        assert!(!msg.contains("bc1qar0"), "{msg}");
        assert!(!msg.contains("supersecret"), "{msg}");
        assert!(msg.contains("500"), "{msg}");
    }

    #[tokio::test]
    async fn duplicate_utxo_rows_count_once() {
        let server = MockServer::start().await;
        let row = json!({
            "txid": "ab", "vout": 0, "value": 42,
            "address": "bc1qtest", "height": 100
        });
        Mock::given(method("POST"))
            .and(path("/v1/utxos"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"utxos": [row.clone(), row]})),
            )
            .mount(&server)
            .await;
        let utxos = test_client(&server).utxos(&["bc1qtest".into()]).await.unwrap();
        assert_eq!(utxos.len(), 1);
        assert_eq!(utxos[0].value, 42);
    }

    #[tokio::test]
    async fn wait_for_rescan_idle_busy_then_idle() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/rescan/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(busy_body()))
            .up_to_n_times(2)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/rescan/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(idle_body()))
            .mount(&server)
            .await;

        let status = test_client(&server).wait_for_rescan_idle().await.unwrap();
        assert!(!status.in_progress);
        assert_eq!(status.last_scanned_tip, 260000);
        assert!(status.force_rescan_supported);
    }

    #[tokio::test]
    async fn wait_for_rescan_idle_times_out_while_busy() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/rescan/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(busy_body()))
            .mount(&server)
            .await;

        let err = test_client(&server)
            .wait_for_rescan_idle()
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("stayed busy"), "{msg}");
        assert!(msg.contains("not starting JoinMarket recover"), "{msg}");
        assert!(msg.contains("in_progress=true"), "{msg}");
    }
}
