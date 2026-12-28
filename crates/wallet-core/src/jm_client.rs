//! JoinMarket NG `jmwalletd` HTTP client (JAM-compatible `/api/v1`).
//!
//! Target surface (high level, from JoinMarket NG routers / OpenAPI):
//! - `GET  /api/v1/session` — daemon heartbeat
//! - `GET  /api/v1/getinfo` — backend version
//! - `POST /api/v1/wallet/create` — create wallet (returns seedphrase once)
//! - `POST /api/v1/wallet/recover` — recover from seedphrase
//! - `POST /api/v1/wallet/{name}/unlock` — unlock + JWT
//! - `GET  /api/v1/wallet/{name}/display` — balances by mixdepth
//! - `GET  /api/v1/wallet/{name}/address/new/{mixdepth}` — new receive address
//! - `GET  /api/v1/wallet/{name}/utxos` — list UTXOs with mixdepth labels
//! - `POST /api/v1/wallet/{name}/taker/direct-send` — broadcast a direct payment
//! - `POST /api/v1/wallet/{name}/taker/coinjoin` — start taker CoinJoin (202)
//! - `GET  /api/v1/wallet/{name}/taker/status` — poll CoinJoin outcome
//! - `GET  /api/v1/wallet/{name}/taker/stop` — abort CoinJoin attempt
//! - `POST /api/v1/wallet/{name}/maker/start` — start yield-generator (202)
//! - `GET  /api/v1/wallet/{name}/maker/stop` — stop maker (202)
//! - `POST /api/v1/wallet/{name}/tumbler/plan` — create Auto-Mix plan (201)
//! - `POST /api/v1/wallet/{name}/tumbler/start` — start Auto-Mix (202)
//! - `GET  /api/v1/wallet/{name}/tumbler/status` — Auto-Mix plan / stale flag
//! - `POST /api/v1/wallet/{name}/tumbler/stop` — stop Auto-Mix (202)
//! - `DELETE /api/v1/wallet/{name}/tumbler/plan` — delete plan (204)
//!
//! Default daemon bind: `https://127.0.0.1:28183` with a local self-signed cert.
//! This client speaks to loopback only. Application traffic beyond the local
//! daemon is expected to go through Tor (configured in JoinMarket NG / Tor).

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{Error, Result};
use crate::mixdepth::{Mixdepth, MixdepthBalance, WalletBalanceView};
use crate::tumbler::{TumblerParameters, TumblerPlanView};

/// Default `jmwalletd` HTTPS port.
pub const DEFAULT_JMWALLETD_PORT: u16 = 28183;

/// Connection settings for a local jmwalletd.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JmClientConfig {
    /// Base URL, must be loopback, e.g. `https://127.0.0.1:28183`.
    pub base_url: String,
    /// Accept the daemon's local self-signed certificate (loopback only).
    pub accept_invalid_certs: bool,
    /// Request timeout.
    pub timeout: Duration,
}

impl Default for JmClientConfig {
    fn default() -> Self {
        Self {
            base_url: format!("https://127.0.0.1:{DEFAULT_JMWALLETD_PORT}"),
            // Never accept invalid certificates by default. A loopback
            // daemon with a self-signed cert must be pinned explicitly via
            // `JmClient::with_pinned_certificate`; opting into
            // `accept_invalid_certs` is a deliberate, visible choice.
            accept_invalid_certs: false,
            timeout: Duration::from_secs(30),
        }
    }
}

/// Hard cap on any single daemon response body. The daemon is local, but a
/// loopback impostor or a wedged daemon must not force unbounded allocation
/// in the wallet process (responses can carry seed material on create).
pub const MAX_JM_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
/// Hard cap on UTXO rows retained from one daemon response.
pub const MAX_JM_UTXOS: usize = 100_000;

/// Authenticated session tokens from create / recover / unlock.
///
/// `Debug` is hand-written so tokens and the seed phrase can never reach logs.
#[derive(Clone, Serialize, Deserialize)]
pub struct JmAuthTokens {
    pub walletname: String,
    pub token: String,
    pub refresh_token: String,
    pub expires_in: u64,
    /// Present only on create/recover responses — never log or persist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seedphrase: Option<String>,
}

impl std::fmt::Debug for JmAuthTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JmAuthTokens")
            .field("walletname", &"<wallet>")
            .field("token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("expires_in", &self.expires_in)
            .field("seedphrase", &self.seedphrase.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// UTXO row from `GET /api/v1/wallet/{name}/utxos`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JmUtxo {
    pub utxo: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub label: String,
    pub value: u64,
    #[serde(default)]
    pub tries: u32,
    #[serde(default)]
    pub tries_remaining: u32,
    #[serde(default)]
    pub external: bool,
    pub mixdepth: u32,
    #[serde(default)]
    pub confirmations: u32,
    #[serde(default)]
    pub frozen: bool,
    /// Present only for timelocked fidelity bond UTXOs (e.g. "2027-06-01 00:00:00").
    #[serde(default)]
    pub locktime: Option<String>,
}

impl JmUtxo {
    /// True when JoinMarket reports a non-empty timelock on this UTXO (fidelity bond).
    pub fn is_fidelity_bond(&self) -> bool {
        self.locktime
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
    }
}

/// Body for `POST .../taker/direct-send` (JoinMarket NG `DirectSendRequest`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DirectSendRequest {
    pub mixdepth: u32,
    pub amount_sats: u64,
    pub destination: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub txfee: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_utxos: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rbf: Option<bool>,
}

/// Successful direct-send response (`txinfo.txid` required).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DirectSendResult {
    pub txid: String,
    #[serde(default)]
    pub fee_sats: Option<u64>,
}

/// reqwest's Display omits the underlying cause, so a timeout and a
/// connection reset both read "error sending request for url (...)".
/// Append the source chain so diagnostics can tell them apart. The
/// result still goes through scrub_daemon_error, which redacts URLs.
fn transport_error_chain(err: &reqwest::Error) -> String {
    use std::error::Error as _;
    let mut text = err.to_string();
    let mut source = err.source();
    let mut depth = 0;
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !cause_text.is_empty() && !text.contains(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
        depth += 1;
        if depth >= 8 {
            break;
        }
    }
    if err.is_timeout() && !text.to_ascii_lowercase().contains("timed out") {
        text.push_str(" (timed out)");
    }
    text
}

/// Marker prefix tagging an ambiguous direct-send outcome in error text
/// for legacy `Result` callers (). Prefer [`DirectSendOutcome`].
pub const SEND_OUTCOME_UNKNOWN_PREFIX: &str = "SEND_OUTCOME_UNKNOWN:";

/// True when an error is a tagged ambiguous broadcast outcome.
pub fn is_send_outcome_unknown(err: &Error) -> bool {
    err.to_string().contains(SEND_OUTCOME_UNKNOWN_PREFIX)
}

/// Explicit direct-send outcome (). `Unknown` means the payment may
/// already be broadcast: never retry the same inputs until reconciled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectSendOutcome {
    Broadcast(DirectSendResult),
    Unknown { reason: String },
    RejectedBeforeBroadcast { reason: String },
}

impl DirectSendOutcome {
    pub fn is_unknown(&self) -> bool {
        matches!(self, DirectSendOutcome::Unknown { .. })
    }
}

/// Marker prefix for an ambiguous maker-start outcome ().
pub const MAKER_START_UNKNOWN_PREFIX: &str = "MAKER_START_UNKNOWN:";

pub fn is_maker_start_unknown(err: &Error) -> bool {
    err.to_string().contains(MAKER_START_UNKNOWN_PREFIX)
}

/// Explicit maker-start outcome ().
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MakerStartOutcome {
    Offering,
    Unknown { reason: String },
    RejectedBeforePost { reason: String },
}

/// Body for `POST .../taker/coinjoin` (JoinMarket NG `DoCoinjoinRequest`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CoinJoinRequest {
    pub mixdepth: u32,
    pub amount_sats: u64,
    pub counterparties: u32,
    pub destination: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub txfee: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_utxos: Option<Vec<String>>,
}

/// `202` response from taker/coinjoin.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CoinJoinStarted {
    pub run_id: String,
}

/// `GET .../taker/status` response.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TakerStatus {
    pub running: bool,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub txid: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub broadcast_method: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
}

/// Body for `POST .../maker/start` (JoinMarket NG / JAM `StartMakerRequest`).
///
/// All fields are **strings** on the wire per the reference OpenAPI / JM-NG models.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StartMakerRequest {
    pub txfee: String,
    pub cjfee_a: String,
    pub cjfee_r: String,
    pub ordertype: String,
    pub minsize: String,
}

/// Thin async client for local jmwalletd.
#[derive(Clone)]
pub struct JmClient {
    http: reqwest::Client,
    /// Loopback client with no request timeout. Used only for wallet create,
    /// which waits on JoinMarket's one-time Neutrino historical backfill.
    http_no_timeout: reqwest::Client,
    base_url: String,
}

impl JmClient {
    pub fn new(config: JmClientConfig) -> Result<Self> {
        Self::build(config, None)
    }

    /// Client that trusts exactly one pinned daemon certificate (PEM) and
    /// nothing else: invalid-certificate acceptance is forced off, so a
    /// loopback impostor with a different self-signed cert is rejected.
    pub fn with_pinned_certificate(config: JmClientConfig, cert_pem: &[u8]) -> Result<Self> {
        let cert = reqwest::Certificate::from_pem(cert_pem)
            .map_err(|e| Error::Config(format!("pinned daemon certificate: {e}")))?;
        let mut config = config;
        config.accept_invalid_certs = false;
        Self::build(config, Some(cert))
    }

    fn build(config: JmClientConfig, pinned: Option<reqwest::Certificate>) -> Result<Self> {
        validate_loopback(&config.base_url)?;
        // Loopback-only client: never inherit ALL_PROXY / HTTPS_PROXY, and
        // never follow redirects — a redirect could carry an unlock/recover
        // POST body (password / seed phrase) off loopback.
        let make = |timeout: Option<Duration>| -> Result<reqwest::Client> {
            let mut builder = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy();
            if let Some(timeout) = timeout {
                builder = builder.timeout(timeout);
            }
            if let Some(cert) = &pinned {
                builder = builder
                    .tls_built_in_root_certs(false)
                    .add_root_certificate(cert.clone());
            } else if config.accept_invalid_certs {
                builder = builder.danger_accept_invalid_certs(true);
            }
            builder.build().map_err(|e| Error::Http(e.to_string()))
        };
        let http = make(Some(config.timeout))?;
        // Separate client: reqwest applies the client timeout when a request
        // does not set its own, so omitting a per-request timeout would still
        // inherit the shared 30s limit.
        let http_no_timeout = make(None)?;
        Ok(Self {
            http,
            http_no_timeout,
            base_url: config.base_url.trim_end_matches('/').to_string(),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    async fn read_limited_text(&self, mut resp: reqwest::Response) -> Result<String> {
        if let Some(len) = resp.content_length() {
            if len > MAX_JM_RESPONSE_BYTES as u64 {
                return Err(Error::Http("daemon response exceeds size cap".into()));
            }
        }
        let mut body: Vec<u8> = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| Error::Http(e.to_string()))?
        {
            if body.len().saturating_add(chunk.len()) > MAX_JM_RESPONSE_BYTES {
                return Err(Error::Http("daemon response exceeds size cap".into()));
            }
            body.extend_from_slice(&chunk);
        }
        String::from_utf8(body).map_err(|_| Error::Http("daemon response is not UTF-8".into()))
    }

    async fn read_limited_json<T: serde::de::DeserializeOwned>(
        &self,
        resp: reqwest::Response,
    ) -> Result<T> {
        let text = self.read_limited_text(resp).await?;
        serde_json::from_str(&text).map_err(|e| Error::JmApi(e.to_string()))
    }

    /// `GET /api/v1/session` — works without a token.
    pub async fn session(&self) -> Result<JmSession> {
        let resp = self
            .http
            .get(self.url("/api/v1/session"))
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(Error::JmApi(format!("session status {}", resp.status())));
        }
        self.read_limited_json(resp).await
    }

    /// `GET /api/v1/getinfo`
    pub async fn getinfo(&self) -> Result<JmGetInfo> {
        let resp = self
            .http
            .get(self.url("/api/v1/getinfo"))
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(Error::JmApi(format!("getinfo status {}", resp.status())));
        }
        self.read_limited_json(resp).await
    }

    /// Native segwit, no automatic fidelity-bond discovery.
    ///
    /// `sw-fb` makes JoinMarket scan hundreds of timelock addresses during
    /// recover, which holds the daemon admission lock so later unlock/Mix
    /// requests time out. Taker Mix does not need that scan. Maker/bond
    /// support can be opted in later.
    ///
    /// `sw` already skips `discover_fidelity_bonds` (the 960 timelock
    /// addresses). The remaining "Rescanning 1000 historically uncovered
    /// address(es) (e.g. fidelity bonds)" line on first recover is JoinMarket
    /// NG's Neutrino regular-address backfill: 5 mixdepths × 2 branches ×
    /// `NEUTRINO_HISTORICAL_BACKFILL_BATCH_SIZE` (100), not fidelity bonds.
    /// There is no verified config or recover flag to skip that one-time
    /// window without risking missed funds. After it completes, JM records
    /// reconstruction coverage and later unlocks should not repeat it.
    pub const TAKER_WALLET_TYPE: &str = "sw";

    /// `POST /api/v1/wallet/create` with taker wallet type `sw`.
    pub async fn wallet_create(
        &self,
        walletname: &str,
        password: &str,
        bip39_passphrase: &str,
    ) -> Result<JmAuthTokens> {
        let body = json!({
            "walletname": walletname,
            "password": password,
            "bip39_passphrase": bip39_passphrase,
            "wallettype": Self::TAKER_WALLET_TYPE,
        });
        // Create waits on JoinMarket's one-time Neutrino historical backfill.
        // The shared client timeout is 30s, and a fixed longer cap can still
        // drop the response on a slow connection or computer. The seed phrase
        // is only in that response, so create uses a client with no timeout
        // and waits until JoinMarket finishes or returns an error.
        self.post_auth_on(&self.http_no_timeout, "/api/v1/wallet/create", body)
            .await
    }

    /// `POST /api/v1/wallet/recover` with taker wallet type `sw`.
    pub async fn wallet_recover(
        &self,
        walletname: &str,
        password: &str,
        seedphrase: &str,
        bip39_passphrase: &str,
    ) -> Result<JmAuthTokens> {
        let body = json!({
            "walletname": walletname,
            "password": password,
            "bip39_passphrase": bip39_passphrase,
            "wallettype": Self::TAKER_WALLET_TYPE,
            "seedphrase": seedphrase,
        });
        self.post_auth("/api/v1/wallet/recover", body).await
    }

    /// Unlock if the JoinMarket wallet already exists; recover only when the
    /// daemon says the file is missing. A timeout or busy daemon must not
    /// start a second recover (that scan holds the admission lock).
    pub async fn unlock_or_recover(
        &self,
        walletname: &str,
        password: &str,
        seedphrase: &str,
        bip39_passphrase: &str,
    ) -> Result<JmAuthTokens> {
        match self
            .wallet_unlock(walletname, password, bip39_passphrase)
            .await
        {
            Ok(auth) => Ok(auth),
            Err(err) if jm_wallet_missing(&err) => {
                self.wallet_recover(walletname, password, seedphrase, bip39_passphrase)
                    .await
            }
            Err(err) => Err(err),
        }
    }

    /// Unlock (and optionally recover once), then on timeout wait for a ready
    /// session and unlock only — never a second recover.
    ///
    /// When `allow_recover` is false, a 404 is treated like an in-flight first
    /// recover: poll session, then unlock again. Do not POST `/wallet/recover`
    /// a second time in the same process while the first may still hold the
    /// admission lock.
    pub async fn unlock_or_recover_with_wait(
        &self,
        walletname: &str,
        password: &str,
        seedphrase: &str,
        bip39_passphrase: &str,
        allow_recover: bool,
        session_wait: Duration,
    ) -> Result<JmAuthTokens> {
        let first = if allow_recover {
            self.unlock_or_recover(walletname, password, seedphrase, bip39_passphrase)
                .await
        } else {
            // Prior recover in this process may still be writing the wallet file.
            self.wallet_unlock(walletname, password, bip39_passphrase)
                .await
        };
        match first {
            Ok(auth) => Ok(auth),
            Err(err) if jm_request_timed_out(&err) => {
                wait_for_jm_session(self, session_wait).await?;
                self.wallet_unlock(walletname, password, bip39_passphrase)
                    .await
            }
            Err(err) if !allow_recover && jm_wallet_missing(&err) => {
                wait_for_jm_session(self, session_wait).await?;
                self.wallet_unlock(walletname, password, bip39_passphrase)
                    .await
            }
            Err(err) => Err(err),
        }
    }

    /// `POST /api/v1/wallet/{name}/unlock`
    pub async fn wallet_unlock(
        &self,
        walletname: &str,
        password: &str,
        bip39_passphrase: &str,
    ) -> Result<JmAuthTokens> {
        let body = json!({
            "password": password,
            "bip39_passphrase": bip39_passphrase,
        });
        let path = format!("/api/v1/wallet/{walletname}/unlock");
        self.post_auth(&path, body).await
    }

    /// `POST /api/v1/token` — exchange a valid refresh token (with the current
    /// or expired access token in `Authorization: Bearer`) for a fresh token pair.
    pub async fn refresh_token(
        &self,
        access_token: &str,
        refresh_token: &str,
    ) -> Result<JmAuthTokens> {
        let body = json!({
            "grant_type": "refresh_token",
            "refresh_token": refresh_token,
        });
        let resp = self
            .http
            .post(self.url("/api/v1/token"))
            .bearer_auth(access_token)
            .json(&body)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            let text = self.read_limited_text(resp).await.unwrap_or_default();
            return Err(Error::JmApi(format!(
                "token refresh status {status}: {}",
                truncate_api_error(&text)
            )));
        }
        let raw: AuthResponse = self.read_limited_json(resp).await?;
        Ok(JmAuthTokens {
            walletname: raw.walletname,
            token: raw.token,
            refresh_token: raw.refresh_token,
            expires_in: raw.expires_in,
            seedphrase: raw.seedphrase,
        })
    }

    /// `GET /api/v1/wallet/{name}/lock` — lock the daemon's wallet session and
    /// stop its maker/taker services. Needs the session token of that wallet.
    pub async fn wallet_lock(&self, walletname: &str, token: &str) -> Result<()> {
        let path = format!("/api/v1/wallet/{walletname}/lock");
        let resp = self
            .http
            .get(self.url(&path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(Error::JmApi(format!("lock status {}", resp.status())));
        }
        Ok(())
    }

    /// `GET /api/v1/wallet/{name}/display`
    ///
    /// `network` is the unlocked wallet's network, so the hygiene hint names
    /// the right receive prefix (bc1q on Mainnet, tb1q on Signet/Testnet).
    pub async fn wallet_display(
        &self,
        walletname: &str,
        token: &str,
        network: bitcoin::Network,
    ) -> Result<WalletBalanceView> {
        let path = format!("/api/v1/wallet/{walletname}/display");
        let resp = self
            .http
            .get(self.url(&path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(Error::JmApi(format!("display status {}", resp.status())));
        }
        let raw: WalletDisplayResponse = self.read_limited_json(resp).await?;
        Ok(raw.into_balance_view(network))
    }

    /// `GET /api/v1/wallet/{name}/address/new/{mixdepth}`
    pub async fn new_address(
        &self,
        walletname: &str,
        token: &str,
        mixdepth: Mixdepth,
    ) -> Result<String> {
        let path = format!(
            "/api/v1/wallet/{walletname}/address/new/{}",
            mixdepth.0
        );
        let resp = self
            .http
            .get(self.url(&path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(Error::JmApi(format!("address status {}", resp.status())));
        }
        let body: GetAddressResponse = self.read_limited_json(resp).await?;
        Ok(body.address)
    }

    /// `GET /api/v1/wallet/{name}/address/timelock/new/{lockdate}`
    ///
    /// Strictly validates `lockdate` (`YYYY-MM`, `2020-01`..`2099-12`) before
    /// contacting `jmwalletd` so out-of-range dates never trigger an unhandled 500.
    pub async fn get_timelock_address(
        &self,
        walletname: &str,
        token: &str,
        lockdate: &str,
    ) -> Result<String> {
        let _ = crate::fidelity_bond::validate_lockdate(lockdate)?;
        let lockdate = lockdate.trim();
        let path = format!("/api/v1/wallet/{walletname}/address/timelock/new/{lockdate}");
        let resp = self
            .http
            .get(self.url(&path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            let text = self.read_limited_text(resp).await.unwrap_or_default();
            return Err(Error::JmApi(format!(
                "timelock address status {status}: {}",
                truncate_api_error(&text)
            )));
        }
        let body: GetAddressResponse = self.read_limited_json(resp).await?;
        crate::fidelity_bond::validate_timelock_address_shape(&body.address)?;
        Ok(body.address)
    }

    /// `GET /api/v1/wallet/yieldgen/report` — maker earnings CSV rows.
    pub async fn get_yieldgen_report(&self, token: &str) -> Result<Vec<String>> {
        let path = "/api/v1/wallet/yieldgen/report";
        let resp = self
            .http
            .get(self.url(path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        if status.as_u16() == 404 {
            return Ok(Vec::new());
        }
        if !status.is_success() {
            let text = self.read_limited_text(resp).await.unwrap_or_default();
            return Err(Error::JmApi(format!(
                "yieldgen report status {status}: {}",
                truncate_api_error(&text)
            )));
        }
        let body: YieldGenReportResponse = self.read_limited_json(resp).await?;
        Ok(body.yigen_data)
    }

    /// Yieldgen report distinguishing unavailable from empty ():
    /// a daemon/transport failure is `Unavailable`, never an empty report
    /// that looks like "0 CoinJoins".
    pub async fn get_yieldgen_report_outcome(
        &self,
        token: &str,
    ) -> crate::fidelity_bond::YieldgenReportOutcome {
        match self.get_yieldgen_report(token).await {
            Ok(rows) => crate::fidelity_bond::YieldgenReportOutcome::Available(
                crate::fidelity_bond::parse_yieldgen_report(&rows),
            ),
            Err(e) => crate::fidelity_bond::YieldgenReportOutcome::Unavailable {
                reason: scrub_daemon_error(&e.to_string()),
            },
        }
    }

    /// `GET /api/v1/wallet/{name}/utxos`
    pub async fn list_utxos(&self, walletname: &str, token: &str) -> Result<Vec<JmUtxo>> {
        let path = format!("/api/v1/wallet/{walletname}/utxos");
        let resp = self
            .http
            .get(self.url(&path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(Error::JmApi(format!("utxos status {}", resp.status())));
        }
        let body: ListUtxosResponse = self.read_limited_json(resp).await?;
        if body.utxos.len() > MAX_JM_UTXOS {
            return Err(Error::JmApi(
                "daemon returned an implausible number of UTXOs".into(),
            ));
        }
        // Duplicate UTXO ids from the daemon would double-count balances and
        // sweep estimates downstream; refuse the whole list instead.
        let mut seen = std::collections::HashSet::new();
        for utxo in &body.utxos {
            if utxo.utxo.trim().is_empty() || !seen.insert(utxo.utxo.clone()) {
                return Err(Error::JmApi(
                    "daemon returned duplicate or empty UTXO ids".into(),
                ));
            }
        }
        if body.utxos.iter().any(|u| u.mixdepth >= 1_000) {
            return Err(Error::JmApi(
                "daemon returned a UTXO with an implausible mixdepth".into(),
            ));
        }
        Ok(body.utxos)
    }

    /// `POST /api/v1/wallet/{name}/taker/direct-send` — broadcasts a payment.
    ///
    /// once the POST is sent, a transport error, non-2xx status,
    /// unparseable body, or missing/invalid txid is **Unknown**, never a
    /// plain failure: the daemon may have broadcast. Callers must mark the
    /// inputs pending-unknown and reconcile before any retry. This wrapper
    /// keeps the old `Result` shape but tags Unknown with
    /// [`SEND_OUTCOME_UNKNOWN_PREFIX`] so it is distinguishable; new code
    /// should use [`Self::direct_send_outcome`].
    pub async fn direct_send(
        &self,
        walletname: &str,
        token: &str,
        request: &DirectSendRequest,
    ) -> Result<DirectSendResult> {
        match self.direct_send_outcome(walletname, token, request).await {
            DirectSendOutcome::Broadcast(result) => Ok(result),
            DirectSendOutcome::Unknown { reason } => Err(Error::JmApi(format!(
                "{SEND_OUTCOME_UNKNOWN_PREFIX} direct-send outcome unknown ({reason}); do not resend — reconcile the pinned inputs first"
            ))),
            DirectSendOutcome::RejectedBeforeBroadcast { reason } => {
                Err(Error::JmApi(reason))
            }
        }
    }

    /// Direct-send with an explicit ambiguous-outcome type ().
    /// Only failures *before* the POST is sent (request validation) are
    /// `RejectedBeforeBroadcast`; everything after is `Unknown` unless a
    /// valid 64-hex txid comes back.
    pub async fn direct_send_outcome(
        &self,
        walletname: &str,
        token: &str,
        request: &DirectSendRequest,
    ) -> DirectSendOutcome {
        if request.destination.trim().is_empty()
            || request.destination.chars().any(char::is_whitespace)
        {
            return DirectSendOutcome::RejectedBeforeBroadcast {
                reason: "direct-send destination is invalid; nothing was sent".into(),
            };
        }
        let path = format!("/api/v1/wallet/{walletname}/taker/direct-send");
        // Direct-send waits while JoinMarket syncs the wallet (including
        // registered fidelity bonds) over Neutrino/Tor, builds, signs and
        // broadcasts. That can exceed the shared 30s client timeout; a
        // client-side timeout drops the response and turns a normal payment
        // into SEND_OUTCOME_UNKNOWN. Use the client with no request timeout
        // (as wallet create does) and wait for the daemon's answer.
        let resp = match self
            .http_no_timeout
            .post(self.url(&path))
            .bearer_auth(token)
            .json(request)
            .send()
            .await
        {
            Ok(resp) => resp,
            Err(e) => {
                return DirectSendOutcome::Unknown {
                    reason: format!(
                        "transport error after POST: {}",
                        scrub_daemon_error(&transport_error_chain(&e))
                    ),
                }
            }
        };
        let status = resp.status();
        let text = self.read_limited_text(resp).await.unwrap_or_default();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return DirectSendOutcome::RejectedBeforeBroadcast {
                reason: format!(
                    "direct-send status {status}: {}",
                    truncate_api_error(&text)
                ),
            };
        }
        if !status.is_success() {
            return DirectSendOutcome::Unknown {
                reason: format!(
                    "direct-send status {status}: {}",
                    truncate_api_error(&text)
                ),
            };
        }
        let value: serde_json::Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => {
                return DirectSendOutcome::Unknown {
                    reason: "direct-send response was not valid JSON".into(),
                }
            }
        };
        let txid = value
            .get("txid")
            .and_then(|v| v.as_str())
            .or_else(|| {
                value
                    .get("txinfo")
                    .and_then(|t| t.get("txid"))
                    .and_then(|v| v.as_str())
            })
            .unwrap_or("")
            .trim()
            .to_string();
        if !crate::addresses::is_valid_txid(&txid) {
            return DirectSendOutcome::Unknown {
                reason: "direct-send response missing a valid txid".into(),
            };
        }
        let fee_sats = value
            .get("txinfo")
            .and_then(|t| t.get("fee"))
            .and_then(|v| v.as_u64())
            .or_else(|| value.get("fee").and_then(|v| v.as_u64()));
        DirectSendOutcome::Broadcast(DirectSendResult { txid, fee_sats })
    }

    /// `POST /api/v1/wallet/{name}/freeze` — freeze or unfreeze one UTXO.
    pub async fn freeze_utxo(
        &self,
        walletname: &str,
        token: &str,
        utxo: &str,
        freeze: bool,
    ) -> Result<()> {
        let path = format!("/api/v1/wallet/{walletname}/freeze");
        let body = serde_json::json!({
            "utxo-string": utxo,
            "freeze": freeze,
        });
        let resp = self
            .http
            .post(self.url(&path))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            let text = self.read_limited_text(resp).await.unwrap_or_default();
            return Err(Error::JmApi(format!(
                "freeze status {status}: {}",
                truncate_api_error(&text)
            )));
        }
        Ok(())
    }

    /// `POST /api/v1/wallet/{name}/taker/coinjoin` — expects 202 Accepted.
    pub async fn start_coinjoin(
        &self,
        walletname: &str,
        token: &str,
        request: &CoinJoinRequest,
    ) -> Result<CoinJoinStarted> {
        // Transport bounds only. Product policy (Signet may allow 1; Mainnet
        // still requires >= 2) is enforced in mix::validate_counterparties /
        // GuiSession before this call.
        if request.counterparties < 1 || request.counterparties > 20 {
            return Err(Error::Mix(
                "counterparties must be between 1 and 20".into(),
            ));
        }
        validate_coinjoin_request(request)?;
        let path = format!("/api/v1/wallet/{walletname}/taker/coinjoin");
        let resp = self
            .http
            .post(self.url(&path))
            .bearer_auth(token)
            .json(request)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        // 202 is success; some mocks may return 200 with the same body.
        if status.as_u16() != 202 && !status.is_success() {
            let text = self.read_limited_text(resp).await.unwrap_or_default();
            return Err(Error::JmApi(format!(
                "coinjoin status {status}: {}",
                truncate_api_error(&text)
            )));
        }
        let started: CoinJoinStarted = self.read_limited_json(resp).await?;
        if started.run_id.trim().is_empty() {
            return Err(Error::JmApi(
                "coinjoin response missing run_id — outcome unknown, check taker status before retrying"
                    .into(),
            ));
        }
        Ok(started)
    }

    /// `GET /api/v1/wallet/{name}/taker/status`
    pub async fn taker_status(&self, walletname: &str, token: &str) -> Result<TakerStatus> {
        let path = format!("/api/v1/wallet/{walletname}/taker/status");
        let resp = self
            .http
            .get(self.url(&path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(Error::JmApi(format!(
                "taker status {}",
                resp.status()
            )));
        }
        self.read_limited_json(resp).await
    }

    /// `GET /api/v1/wallet/{name}/taker/stop` — expects 202.
    pub async fn stop_coinjoin(&self, walletname: &str, token: &str) -> Result<()> {
        let path = format!("/api/v1/wallet/{walletname}/taker/stop");
        let resp = self
            .http
            .get(self.url(&path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        if status.as_u16() != 202 && !status.is_success() {
            return Err(Error::JmApi(format!("stop coinjoin status {status}")));
        }
        Ok(())
    }

    /// `POST /api/v1/wallet/{name}/maker/start` — expects 202 Accepted.
    ///
    /// Does not start anything by itself beyond this explicit call. Callers must
    /// only invoke this after a user opt-in (never on unlock / launch).
    pub async fn start_maker(
        &self,
        walletname: &str,
        token: &str,
        request: &StartMakerRequest,
    ) -> Result<()> {
        validate_maker_request(request)?;
        // Never POST a maker start over a running CoinJoin/maker; do not
        // rely on the daemon rejecting the overlap. Identity first.
        let session = self.session().await?;
        session.verify_wallet_name(walletname)?;
        session.ensure_idle_for_maker()?;
        let path = format!("/api/v1/wallet/{walletname}/maker/start");
        let resp = self
            .http
            .post(self.url(&path))
            .bearer_auth(token)
            .json(request)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        if status.as_u16() != 202 && !status.is_success() {
            let text = self.read_limited_text(resp).await.unwrap_or_default();
            return Err(Error::JmApi(format!(
                "maker start status {status}: {}",
                truncate_api_error(&text)
            )));
        }
        Ok(())
    }

    /// Start the maker and poll `GET /api/v1/session` (bounded) to confirm
    /// `maker_running` for this wallet. after an accepted POST,
    /// not-yet-running resolves to an explicit Unknown (tagged
    /// [`MAKER_START_UNKNOWN_PREFIX`]), never plain Failed — the maker may
    /// still come up offering, so the gate must stay Unknown.
    pub async fn start_maker_and_confirm(
        &self,
        walletname: &str,
        token: &str,
        request: &StartMakerRequest,
        polls: u32,
        interval: Duration,
    ) -> Result<()> {
        match self.start_maker_outcome(walletname, token, request, polls, interval).await {
            MakerStartOutcome::Offering => Ok(()),
            MakerStartOutcome::Unknown { reason } => Err(Error::JmApi(format!(
                "{MAKER_START_UNKNOWN_PREFIX} {reason}"
            ))),
            MakerStartOutcome::RejectedBeforePost { reason } => Err(Error::JmApi(reason)),
        }
    }

    /// Maker start with explicit outcome type ().
    pub async fn start_maker_outcome(
        &self,
        walletname: &str,
        token: &str,
        request: &StartMakerRequest,
        polls: u32,
        interval: Duration,
    ) -> MakerStartOutcome {
        if let Err(e) = self.start_maker(walletname, token, request).await {
            // start_maker only errors before/at the POST; a transport error
            // at the POST is ambiguous, validation/idle refusals are not.
            // Validation/idle/identity refusals are Error::Mix and happen
            // before the POST. Transport and daemon non-2xx errors may be
            // after it: ambiguous, never plain Failed.
            if !matches!(e, Error::Mix(_)) {
                return MakerStartOutcome::Unknown {
                    reason: "maker start outcome unknown; check maker status before retrying — it may already be offering".into(),
                };
            }
            return MakerStartOutcome::RejectedBeforePost {
                reason: scrub_daemon_error(&e.to_string()),
            };
        }
        let checks = polls.max(1);
        for _ in 0..checks {
            tokio::time::sleep(interval).await;
            match self.session().await {
                Ok(session) if session.maker_running_for(walletname) => {
                    return MakerStartOutcome::Offering;
                }
                Ok(_) | Err(_) => continue,
            }
        }
        MakerStartOutcome::Unknown {
            reason: "maker accepted the start but offering is not confirmed yet; outcome unknown — check maker status, do not start again".into(),
        }
    }

    /// `GET /api/v1/wallet/{name}/maker/stop` — expects 202.
    pub async fn stop_maker(&self, walletname: &str, token: &str) -> Result<()> {
        let path = format!("/api/v1/wallet/{walletname}/maker/stop");
        let resp = self
            .http
            .get(self.url(&path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        if status.as_u16() != 202 && !status.is_success() {
            let text = self.read_limited_text(resp).await.unwrap_or_default();
            return Err(Error::JmApi(format!(
                "maker stop status {status}: {}",
                truncate_api_error(&text)
            )));
        }
        Ok(())
    }

    /// Stop the maker and poll session until the daemon confirms it is no
    /// longer offering. The stop acknowledgement alone is never reported
    /// as stopped.
    pub async fn stop_maker_and_confirm(
        &self,
        walletname: &str,
        token: &str,
        max_polls: u32,
        interval: Duration,
    ) -> Result<()> {
        self.stop_maker(walletname, token).await?;
        for _ in 0..max_polls.max(1) {
            if !self.session().await?.maker_running {
                return Ok(());
            }
            tokio::time::sleep(interval).await;
        }
        Err(Error::Mix(
            "maker stop requested but the daemon still reports offering; coins may still be locked in a maker round"
                .into(),
        ))
    }


    /// `POST /api/v1/wallet/{name}/tumbler/plan` — expects 201 + plan.
    ///
    /// `destinations` must be fresh addresses of this same wallet,
    /// allocated by the caller (see `tumbler::allocate_tumbler_destination`);
    /// this client only refuses shapes the daemon would reject anyway
    /// (empty list, the `INTERNAL` sentinel, whitespace).
    pub async fn tumbler_create_plan(
        &self,
        walletname: &str,
        token: &str,
        destinations: &[String],
        parameters: Option<&TumblerParameters>,
        force: bool,
    ) -> Result<TumblerPlanView> {
        if destinations.is_empty() || destinations.len() > 100 {
            return Err(Error::Mix(
                "Auto-Mix needs at least one destination address".into(),
            ));
        }
        for d in destinations {
            let d = d.trim();
            if d.is_empty() || d.eq_ignore_ascii_case("INTERNAL") || d.chars().any(char::is_whitespace) {
                return Err(Error::Mix("Auto-Mix destination address is invalid".into()));
            }
        }
        // Expand any GUI schedule preset into real daemon parameters;
        // the preset name itself never reaches the daemon.
        let expanded = match parameters {
            Some(params) => Some(params.expanded()?),
            None => None,
        };
        let path = format!("/api/v1/wallet/{walletname}/tumbler/plan");
        let body = json!({
            "destinations": destinations,
            "parameters": expanded,
            "force": force,
        });
        let resp = self
            .http
            .post(self.url(&path))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(tumbler_api_error("tumbler plan", status, self.read_limited_text(resp).await.unwrap_or_default()));
        }
        let mut plan: TumblerPlanView = self.read_limited_json(resp).await?;
        check_tumbler_plan_shape(&plan)?;
        plan.refresh_derived();
        Ok(plan)
    }

    /// `POST /api/v1/wallet/{name}/tumbler/start` — expects 202.
    pub async fn tumbler_start(&self, walletname: &str, token: &str) -> Result<()> {
        self.tumbler_post_empty(walletname, token, "start").await
    }

    /// `POST /api/v1/wallet/{name}/tumbler/stop` — expects 202. The stop
    /// is cooperative: poll [`Self::tumbler_status`] for the outcome.
    pub async fn tumbler_stop(&self, walletname: &str, token: &str) -> Result<()> {
        self.tumbler_post_empty(walletname, token, "stop").await
    }

    async fn tumbler_post_empty(&self, walletname: &str, token: &str, action: &str) -> Result<()> {
        let path = format!("/api/v1/wallet/{walletname}/tumbler/{action}");
        let resp = self
            .http
            .post(self.url(&path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(tumbler_api_error(
                &format!("tumbler {action}"),
                status,
                self.read_limited_text(resp).await.unwrap_or_default(),
            ));
        }
        Ok(())
    }

    /// `GET /api/v1/wallet/{name}/tumbler/status`.
    ///
    /// `Ok(None)` only when the daemon says no plan exists for this
    /// wallet; every other failure is an error, never an invented
    /// "no plan".
    pub async fn tumbler_status(
        &self,
        walletname: &str,
        token: &str,
    ) -> Result<Option<TumblerPlanView>> {
        let path = format!("/api/v1/wallet/{walletname}/tumbler/status");
        let resp = self
            .http
            .get(self.url(&path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            let text = self.read_limited_text(resp).await.unwrap_or_default();
            if status.as_u16() == 404 && text.to_ascii_lowercase().contains("no tumbler plan") {
                return Ok(None);
            }
            return Err(tumbler_api_error("tumbler status", status, text));
        }
        let mut plan: TumblerPlanView = self.read_limited_json(resp).await?;
        check_tumbler_plan_shape(&plan)?;
        plan.refresh_derived();
        Ok(Some(plan))
    }

    /// `DELETE /api/v1/wallet/{name}/tumbler/plan` — expects 204.
    pub async fn tumbler_delete_plan(&self, walletname: &str, token: &str) -> Result<()> {
        let path = format!("/api/v1/wallet/{walletname}/tumbler/plan");
        let resp = self
            .http
            .delete(self.url(&path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(tumbler_api_error(
                "tumbler plan delete",
                status,
                self.read_limited_text(resp).await.unwrap_or_default(),
            ));
        }
        Ok(())
    }

    async fn post_auth(&self, path: &str, body: serde_json::Value) -> Result<JmAuthTokens> {
        self.post_auth_with_timeout(path, body, None).await
    }

    async fn post_auth_on(
        &self,
        http: &reqwest::Client,
        path: &str,
        body: serde_json::Value,
    ) -> Result<JmAuthTokens> {
        self.post_auth_with_client(http, path, body, None).await
    }

    async fn post_auth_with_timeout(
        &self,
        path: &str,
        body: serde_json::Value,
        timeout: Option<Duration>,
    ) -> Result<JmAuthTokens> {
        self.post_auth_with_client(&self.http, path, body, timeout)
            .await
    }

    async fn post_auth_with_client(
        &self,
        http: &reqwest::Client,
        path: &str,
        body: serde_json::Value,
        timeout: Option<Duration>,
    ) -> Result<JmAuthTokens> {
        let mut req = http.post(self.url(path)).json(&body);
        if let Some(timeout) = timeout {
            req = req.timeout(timeout);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            let text = self.read_limited_text(resp).await.unwrap_or_default();
            return Err(Error::JmApi(format!(
                "status {status}: {}",
                truncate_api_error(&text)
            )));
        }
        let raw: AuthResponse = self.read_limited_json(resp).await?;
        Ok(JmAuthTokens {
            walletname: raw.walletname,
            token: raw.token,
            refresh_token: raw.refresh_token,
            expires_in: raw.expires_in,
            seedphrase: raw.seedphrase,
        })
    }
}

/// True when a daemon error message indicates an expired or rejected JWT access token.
pub fn is_token_expired_message(msg: &str) -> bool {
    let s = msg.to_ascii_lowercase();
    s.contains("signature has expired")
        || s.contains("token has expired")
        || s.contains("status 401")
        || (s.contains("401") && (s.contains("expired") || s.contains("invalid token") || s.contains("unauthorized")))
}

/// True when a `JmClient` error indicates an expired JWT access token that can be refreshed.
pub fn is_token_expired_error(err: &Error) -> bool {
    match err {
        Error::JmApi(msg) => is_token_expired_message(msg),
        _ => false,
    }
}

pub(crate) fn jm_wallet_missing(err: &Error) -> bool {
    let s = err.to_string().to_ascii_lowercase();
    s.contains("status 404") || s.contains("wallet not found") || s.contains("walletnotfound")
}

/// True when the HTTP client gave up waiting (not a missing-wallet 404).
pub(crate) fn jm_request_timed_out(err: &Error) -> bool {
    let s = err.to_string().to_ascii_lowercase();
    s.contains("timed out")
        || s.contains("timeout")
        || s.contains("error sending request")
}

/// Poll `GET /api/v1/session` until [`JmSession::is_ready`], or fail.
///
/// Production polls about every 2s; unit tests poll every 1ms.
///
/// Use this only where an *unlocked* wallet session is required (unlock/Mix).
/// First-run Create must use [`wait_for_jm_daemon`] instead: a fresh daemon
/// with no wallet loaded correctly answers `session: false`.
pub async fn wait_for_jm_session(client: &JmClient, max_wait: Duration) -> Result<JmSession> {
    poll_jm_session(client, max_wait, JmSession::is_ready, "session not ready").await
}

/// Poll `GET /api/v1/session` until jmwalletd answers with any valid session
/// JSON, even `session: false` / empty `wallet_name`.
///
/// A daemon that is up but has no wallet unlocked reports `session: false`;
/// that is enough for GUI Create, which then calls `POST /wallet/create`.
/// Connection errors, non-2xx responses, and non-session bodies keep polling
/// until `max_wait`.
pub async fn wait_for_jm_daemon(client: &JmClient, max_wait: Duration) -> Result<JmSession> {
    poll_jm_session(client, max_wait, |_| true, "daemon not reachable").await
}

async fn poll_jm_session(
    client: &JmClient,
    max_wait: Duration,
    accept: fn(&JmSession) -> bool,
    what: &str,
) -> Result<JmSession> {
    let poll = if cfg!(test) {
        Duration::from_millis(1)
    } else {
        Duration::from_secs(2)
    };
    let start = std::time::Instant::now();
    loop {
        let last_note = match client.session().await {
            Ok(session) if accept(&session) => return Ok(session),
            Ok(session) => format!("session={}", session.session),
            Err(err) => err.to_string(),
        };
        if start.elapsed() >= max_wait {
            return Err(Error::JmApi(format!(
                "JoinMarket {what} after {}s ({last_note})",
                max_wait.as_secs()
            )));
        }
        tokio::time::sleep(poll).await;
    }
}

fn truncate_api_error(text: &str) -> String {
    // daemon text is scrubbed (addresses, txids, wallet names,
    // amounts, paths, seed material) before it can reach GUI/logs.
    crate::logutil::scrub_daemon_error_text(text)
}

/// Plain-language mapping for common daemon refusals (empty wallet etc.),
/// scrubbed first. Returns `None` when no known shape matches.
pub fn plain_language_daemon_error(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("no confirmed coins")
        || lower.contains("insufficient funds")
        || lower.contains("insufficient balance")
        || lower.contains("no coins")
        || lower.contains("empty wallet")
        || lower.contains("balance is 0")
        || lower.contains("not enough")
    {
        return Some(
            "This wallet has no confirmed coins available for that yet. Receive coins, wait for confirmations, then Sync and try again."
                .to_string(),
        );
    }
    if lower.contains("wallet not found") || lower.contains("walletnotfound") {
        return Some(
            "The daemon does not have this wallet loaded yet. Unlock the wallet and try again."
                .to_string(),
        );
    }
    None
}

/// Scrub daemon error text for display (public helper).
pub fn scrub_daemon_error(text: &str) -> String {
    crate::logutil::scrub_daemon_error_text(text)
}


/// Daemon error for a tumbler call, preserving the daemon's own message
/// (the GUI shows it: "Wallet has no confirmed coins to tumble." is far
/// more useful than a generic failure). Seed material is still redacted
/// and the message is length-bounded like every other daemon error.
fn tumbler_api_error(action: &str, status: reqwest::StatusCode, body: String) -> Error {
    Error::JmApi(format!(
        "{action} status {status}: {}",
        daemon_error_message(&body)
    ))
}

/// Extract the human message from a daemon error body: a JSON `message`,
/// `detail`, or `error` string when present, else the bounded raw body.
fn daemon_error_message(body: &str) -> String {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(body) {
        for key in ["message", "detail", "error"] {
            if let Some(msg) = value.get(key).and_then(|v| v.as_str()) {
                if !msg.trim().is_empty() {
                    return truncate_api_error(msg.trim());
                }
            }
        }
    }
    truncate_api_error(body.trim())
}

/// Bound a daemon plan before it reaches the UI: a loopback impostor or
/// wedged daemon must not force unbounded rows into the GUI.
fn check_tumbler_plan_shape(plan: &TumblerPlanView) -> Result<()> {
    if plan.phases.len() > 10_000 || plan.destinations.len() > 100 {
        return Err(Error::JmApi(
            "daemon returned an implausible Auto-Mix plan".into(),
        ));
    }
    Ok(())
}

/// Exact loopback validation for the daemon base URL (parsed host compared
/// exactly; look-alike hosts and userinfo tricks are refused).
pub fn validate_loopback(base_url: &str) -> Result<()> {
    crate::orderbook::require_loopback_url(base_url)
}

/// Transport-level CoinJoin request validation, applied before any POST so
/// a malformed request never reaches the daemon (where it could consume a
/// commitment try before failing).
pub fn validate_coinjoin_request(request: &CoinJoinRequest) -> Result<()> {
    if request.mixdepth >= 1_000 {
        return Err(Error::Mix("mixdepth out of range".into()));
    }
    // Amount 0 is a sweep; a fixed amount must clear the dust/minimum bound
    // and can never exceed the total possible supply.
    if request.amount_sats != 0
        && !(crate::mix::MIN_MIX_AMOUNT_SATS..=crate::mix::MAX_MIX_AMOUNT_SATS)
            .contains(&request.amount_sats)
    {
        return Err(Error::Mix(format!(
            "amount must be 0 (sweep) or between {} and {} sats",
            crate::mix::MIN_MIX_AMOUNT_SATS,
            crate::mix::MAX_MIX_AMOUNT_SATS
        )));
    }
    let destination = request.destination.trim();
    if destination.is_empty() || destination.chars().any(char::is_whitespace) {
        return Err(Error::Mix("destination address is invalid".into()));
    }
    if let Some(inputs) = &request.input_utxos {
        let mut seen = std::collections::HashSet::new();
        for input in inputs {
            if input.trim().is_empty() || !seen.insert(input.as_str()) {
                return Err(Error::Mix(
                    "input_utxos contains duplicates or empty ids".into(),
                ));
            }
        }
    }
    Ok(())
}

/// Transport-level maker-offer validation mirroring `maker` bounds, so no
/// caller can POST an unbounded offer by bypassing the offer resolver.
pub fn validate_maker_request(request: &StartMakerRequest) -> Result<()> {
    crate::maker::validate_offer_bounds(request)
}

#[derive(Debug, Deserialize)]
struct AuthResponse {
    walletname: String,
    token: String,
    refresh_token: String,
    #[serde(default = "default_expires")]
    expires_in: u64,
    #[serde(default)]
    seedphrase: Option<String>,
}

fn default_expires() -> u64 {
    1800
}

#[derive(Debug, Deserialize, Serialize)]
pub struct JmSession {
    #[serde(default)]
    pub session: bool,
    #[serde(default)]
    pub maker_running: bool,
    #[serde(default)]
    pub coinjoin_in_process: bool,
    #[serde(default)]
    pub wallet_name: String,
    #[serde(default)]
    pub rescanning: bool,
    #[serde(default)]
    pub block_height: Option<u64>,
    /// Daemon-reported network, when the daemon exposes it. Absent on
    /// daemons that do not report it; callers must then verify the managed
    /// config/data-dir alignment instead of assuming.
    #[serde(default)]
    pub network: Option<String>,
}

impl JmSession {
    /// A usable JoinMarket session: the wallet is loaded and named.
    /// HTTP 200 with `session: false` is not ready.
    pub fn is_ready(&self) -> bool {
        self.session && !self.wallet_name.trim().is_empty()
    }

    /// Refuse to start a taker CoinJoin while the daemon already runs a
    /// CoinJoin or a maker from the same wallet. Velum must not rely on the
    /// daemon rejecting a second concurrent run.
    pub fn ensure_idle_for_coinjoin(&self) -> Result<()> {
        if self.coinjoin_in_process {
            return Err(Error::Mix(
                "a CoinJoin is already in process on the daemon; check its status instead of starting another"
                    .into(),
            ));
        }
        if self.maker_running {
            return Err(Error::Mix(
                "maker is offering from this wallet; stop offering before Mix".into(),
            ));
        }
        Ok(())
    }

    /// the session must belong to the expected wallet before
    /// any maker_running/coinjoin state is trusted for that wallet.
    pub fn verify_wallet_name(&self, expected_walletname: &str) -> Result<()> {
        // Accept the legacy alias spelling with/without ".jmdat" for the
        // same wallet; anything else is a different wallet.
        let norm = |n: &str| n.trim().strip_suffix(".jmdat").unwrap_or(n.trim()).to_string();
        if norm(&self.wallet_name) != norm(expected_walletname) {
            return Err(Error::Mix(
                "daemon session belongs to a different wallet; refusing to trust its status for this wallet".into(),
            ));
        }
        Ok(())
    }

    /// Maker running *for this wallet* (identity-checked).
    pub fn maker_running_for(&self, expected_walletname: &str) -> bool {
        self.maker_running && self.verify_wallet_name(expected_walletname).is_ok()
    }

    /// refuse direct-send while the daemon runs a CoinJoin/maker
    /// (identity-checked). Auto-Mix is checked by the caller via tumbler
    /// status; see `send::ensure_idle_before_direct_send`.
    pub fn ensure_idle_for_direct_send(&self, expected_walletname: &str) -> Result<()> {
        self.verify_wallet_name(expected_walletname)?;
        if self.coinjoin_in_process {
            return Err(Error::Mix(
                "a CoinJoin is already in process on the daemon; wait for it to finish before sending".into(),
            ));
        }
        if self.maker_running {
            return Err(Error::Mix(
                "maker is offering from this wallet; stop offering before sending".into(),
            ));
        }
        Ok(())
    }

    /// Refuse to start offering while a CoinJoin or maker already runs.
    pub fn ensure_idle_for_maker(&self) -> Result<()> {
        if self.coinjoin_in_process {
            return Err(Error::Mix(
                "a CoinJoin is in process; wait for it to finish before offering".into(),
            ));
        }
        if self.maker_running {
            return Err(Error::Mix("maker is already offering".into()));
        }
        Ok(())
    }
}

/// PoDLE commitment preflight over daemon UTXOs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PodelePreflight {
    /// UTXOs considered (selected inputs, or the whole mixdepth).
    pub considered_utxos: usize,
    /// Minimum `tries_remaining` across considered UTXOs, if any.
    pub min_tries_remaining: Option<u32>,
    /// True when at least one considered UTXO has no tries left.
    pub exhausted: bool,
    /// True when the minimum is low enough to warn before Confirm.
    pub low: bool,
    pub warning: Option<String>,
}

/// Summarise PoDLE tries for the coins a Mix would spend. When
/// `input_utxos` is given only those coins count; otherwise every unfrozen
/// coin in `mixdepth` counts (sweep). Frozen coins never count.
pub fn podele_preflight(
    utxos: &[JmUtxo],
    mixdepth: u32,
    input_utxos: Option<&[String]>,
) -> PodelePreflight {
    let selected: Option<std::collections::HashSet<&str>> =
        input_utxos.map(|ids| ids.iter().map(String::as_str).collect());
    let considered: Vec<&JmUtxo> = utxos
        .iter()
        .filter(|u| !u.frozen && !u.is_fidelity_bond() && u.mixdepth == mixdepth)
        .filter(|u| match &selected {
            Some(ids) => ids.contains(u.utxo.as_str()),
            None => true,
        })
        .collect();
    let min_tries = considered.iter().map(|u| u.tries_remaining).min();
    let exhausted = min_tries == Some(0);
    let low = matches!(min_tries, Some(1));
    let warning = if exhausted {
        Some(
            "At least one selected coin has no privacy-proof (PoDLE) tries left; this Mix would likely fail. Choose different coins or wait for fresh coins."
                .into(),
        )
    } else if low {
        Some(
            "A selected coin has only 1 privacy-proof (PoDLE) try left. A failed round may use it up; only confirm when the order book looks healthy."
                .into(),
        )
    } else if considered.is_empty() {
        Some("PoDLE tries could not be checked for the selected coins.".into())
    } else {
        None
    };
    PodelePreflight {
        considered_utxos: considered.len(),
        min_tries_remaining: min_tries,
        exhausted,
        low,
        warning,
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct JmGetInfo {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub backend: String,
}

#[derive(Debug, Deserialize)]
struct GetAddressResponse {
    address: String,
}

#[derive(Deserialize)]
struct YieldGenReportResponse {
    #[serde(default)]
    yigen_data: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct ListUtxosResponse {
    #[serde(default)]
    utxos: Vec<JmUtxo>,
}

#[derive(Debug, Deserialize)]
struct WalletDisplayResponse {
    #[serde(default)]
    walletname: String,
    walletinfo: WalletInfoJson,
}

#[derive(Debug, Deserialize)]
struct WalletInfoJson {
    #[serde(default)]
    total_balance: String,
    #[serde(default)]
    available_balance: String,
    #[serde(default)]
    accounts: Vec<AccountJson>,
}

#[derive(Debug, Deserialize)]
struct AccountJson {
    account: String,
    #[serde(default)]
    account_balance: String,
    #[serde(default)]
    available_balance: String,
}

impl WalletDisplayResponse {
    fn into_balance_view(self, network: bitcoin::Network) -> WalletBalanceView {
        let mixdepths = self
            .walletinfo
            .accounts
            .into_iter()
            .filter_map(|a| {
                let idx: u32 = a.account.parse().ok()?;
                Some(MixdepthBalance::new(
                    Mixdepth(idx),
                    btc_to_sats(&a.account_balance),
                    btc_to_sats(&a.available_balance),
                    None,
                ))
            })
            .collect();
        WalletBalanceView {
            total_sats: btc_to_sats(&self.walletinfo.total_balance),
            available_sats: btc_to_sats(&self.walletinfo.available_balance),
            // The daemon display has no per-pocket unconfirmed split;
            // incoming comes from the filtered Neutrino coin view.
            incoming_sats: 0,
            mixdepths,
            sync_status: if self.walletname.is_empty() {
                "synced via jmwalletd".into()
            } else {
                format!("synced via jmwalletd ({})", self.walletname)
            },
            hygiene_policy: crate::hygiene::hygiene_policy_summary(network),
        }
    }
}

/// Exact decimal BTC string to sats. No float: large balances keep satoshi
/// precision, signed amounts and amounts above 21M BTC are rejected
/// (shown as 0 rather than a fabricated balance), and fractions finer than
/// one satoshi are rejected instead of rounded.
fn btc_to_sats(amount: &str) -> u64 {
    let t = amount.trim();
    let (digits, scale) = match crate::orderbook::parse_decimal_exact(t) {
        Some(v) => v,
        None => return 0,
    };
    if scale > 8 {
        return 0;
    }
    let sats = digits * 10u128.pow(8 - scale);
    if sats > 21_000_000u128 * 100_000_000 {
        return 0;
    }
    sats as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn rejects_non_loopback() {
        let cfg = JmClientConfig {
            base_url: "https://example.com:28183".into(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(1),
        };
        assert!(JmClient::new(cfg).is_err());
    }

    #[test]
    fn auth_tokens_debug_is_redacted() {
        let t = JmAuthTokens {
            walletname: "my-private-wallet.jmdat".into(),
            token: "JWT-ACCESS-SECRET".into(),
            refresh_token: "JWT-REFRESH-SECRET".into(),
            expires_in: 1800,
            seedphrase: Some("abandon abandon abandon".into()),
        };
        let shown = format!("{t:?} {:#?}", t);
        for s in ["JWT-ACCESS-SECRET", "JWT-REFRESH-SECRET", "abandon", "my-private-wallet"] {
            assert!(!shown.contains(s), "leaked {s}");
        }
    }

    #[test]
    fn api_error_bodies_never_echo_seed_material() {
        assert_eq!(truncate_api_error("bad seedphrase: abandon abandon"), "<redacted error body>");
        assert_eq!(truncate_api_error("wrong MNEMONIC"), "<redacted error body>");
        assert_eq!(truncate_api_error("plain error"), "plain error");
        assert_eq!(truncate_api_error(&"x".repeat(1000)).len(), 240);
    }

    #[test]
    fn btc_parse() {
        assert_eq!(btc_to_sats("1.00000000"), 100_000_000);
        assert_eq!(btc_to_sats("0.00000001"), 1);
    }

    #[tokio::test]
    async fn coinjoin_and_utxos_against_mock() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/w.jmdat/utxos"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "utxos": [{
                    "utxo": "ab:0",
                    "address": "bc1qz",
                    "value": 42,
                    "mixdepth": 3,
                    "confirmations": 1,
                    "frozen": false
                }]
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/taker/coinjoin"))
            .respond_with(ResponseTemplate::new(202).set_body_json(json!({
                "run_id": "r-9"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/w.jmdat/taker/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "running": true,
                "status": "broadcasting",
                "run_id": "r-9"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/w.jmdat/taker/stop"))
            .respond_with(ResponseTemplate::new(202).set_body_json(json!({})))
            .mount(&server)
            .await;

        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        let utxos = client.list_utxos("w.jmdat", "tok").await.unwrap();
        assert_eq!(utxos[0].mixdepth, 3);
        let started = client
            .start_coinjoin(
                "w.jmdat",
                "tok",
                &CoinJoinRequest {
                    mixdepth: 3,
                    amount_sats: 42_000,
                    counterparties: 4,
                    destination: "bc1qdest".into(),
                    txfee: None,
                    input_utxos: Some(vec!["ab:0".into()]),
                },
            )
            .await
            .unwrap();
        assert_eq!(started.run_id, "r-9");
        let st = client.taker_status("w.jmdat", "tok").await.unwrap();
        assert!(st.running);
        client.stop_coinjoin("w.jmdat", "tok").await.unwrap();
    }

    #[tokio::test]
    async fn direct_send_against_mock_returns_txid() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/taker/direct-send"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "txinfo": {
                    "txid": "abcd0123abcd0123abcd0123abcd0123abcd0123abcd0123abcd0123abcd0123",
                    "hex": "00",
                    "inputs": [],
                    "outputs": []
                }
            })))
            .mount(&server)
            .await;

        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        let res = client
            .direct_send(
                "w.jmdat",
                "tok",
                &DirectSendRequest {
                    mixdepth: 1,
                    amount_sats: 12_000,
                    destination: "tb1qdest".into(),
                    txfee: None,
                    input_utxos: Some(vec!["ab:0".into()]),
                    rbf: Some(true),
                },
            )
            .await
            .unwrap();
        assert_eq!(res.txid.len(), 64);
    }

    #[tokio::test]
    async fn direct_send_failure_is_surfaced() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/taker/direct-send"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({
                "message": "insufficient funds"
            })))
            .mount(&server)
            .await;
        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        let err = client
            .direct_send(
                "w.jmdat",
                "tok",
                &DirectSendRequest {
                    mixdepth: 0,
                    amount_sats: 1,
                    destination: "tb1qdest".into(),
                    txfee: None,
                    input_utxos: None,
                    rbf: None,
                },
            )
            .await
            .unwrap_err();
        let msg = err.to_string();
        // a non-2xx after the POST is Unknown, not a plain failure.
        assert!(is_send_outcome_unknown(&err), "{msg}");
        assert!(msg.contains("400"), "{msg}");
    }

    #[tokio::test]
    async fn maker_start_and_stop_against_mock() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/maker/start"))
            .and(wiremock::matchers::body_json(json!({
                "txfee": "0",
                "cjfee_a": "500",
                "cjfee_r": "0.00002",
                "ordertype": "sw0reloffer",
                "minsize": "100000",
            })))
            .respond_with(ResponseTemplate::new(202).set_body_json(json!({})))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/w.jmdat/maker/stop"))
            .respond_with(ResponseTemplate::new(202).set_body_json(json!({})))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/session"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "session": true,
                "maker_running": false,
                "coinjoin_in_process": false,
                "wallet_name": "w.jmdat"
            })))
            .mount(&server)
            .await;

        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        client
            .start_maker(
                "w.jmdat",
                "tok",
                &StartMakerRequest {
                    txfee: "0".into(),
                    cjfee_a: "500".into(),
                    cjfee_r: "0.00002".into(),
                    ordertype: "sw0reloffer".into(),
                    minsize: "100000".into(),
                },
            )
            .await
            .unwrap();
        let sess = client.session().await.unwrap();
        assert!(!sess.maker_running);
        client.stop_maker("w.jmdat", "tok").await.unwrap();
    }

    #[tokio::test]
    async fn start_maker_and_confirm_fails_when_maker_drops_after_202() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/maker/start"))
            .respond_with(ResponseTemplate::new(202))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/session"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "session": true,
                "maker_running": false,
                "coinjoin_in_process": false,
                "wallet_name": "w.jmdat"
            })))
            .mount(&server)
            .await;
        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: false,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        let req = crate::maker::default_maker_offer();
        let err = client
            .start_maker_and_confirm("w.jmdat", "tok", &req, 2, Duration::from_millis(10))
            .await
            .unwrap_err();
        assert!(is_maker_start_unknown(&err), "{err}");
    }

    #[tokio::test]
    async fn timelock_address_yieldgen_report_and_bond_sweep_payload() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/w.jmdat/address/timelock/new/2027-06"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "address": "tb1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/yieldgen/report"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "yigen_data": [
                    "timestamp,cj amount/satoshi,my input count,my input value/satoshi,cjfee/satoshi,earned/satoshi,confirm time/min,notes",
                    "2026/12/22 10:00:00,500000,1,600000,250,250,10.0,"
                ]
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/taker/direct-send"))
            .and(wiremock::matchers::body_json(serde_json::json!({
                "mixdepth": 0,
                "amount_sats": 0,
                "destination": "tb1qpocket1freshaddress",
                "input_utxos": ["deadbeef:0"],
                "rbf": true
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "txinfo": { "txid": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" }
            })))
            .mount(&server)
            .await;

        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: false,
            timeout: Duration::from_secs(5),
        })
        .unwrap();

        // Out-of-range lockdate rejected locally before HTTP
        assert!(client.get_timelock_address("w.jmdat", "tok", "2100-01").await.is_err());
        assert!(client.get_timelock_address("w.jmdat", "tok", "2019-12").await.is_err());

        let addr = client.get_timelock_address("w.jmdat", "tok", "2027-06").await.unwrap();
        assert!(addr.starts_with("tb1q"));

        let rows = client.get_yieldgen_report("tok").await.unwrap();
        let rep = crate::fidelity_bond::parse_yieldgen_report(&rows);
        assert_eq!(rep.total_coinjoins, 1);
        assert_eq!(rep.total_earned_sats, 250);

        let sweep = client
            .direct_send(
                "w.jmdat",
                "tok",
                &DirectSendRequest {
                    mixdepth: 0,
                    amount_sats: 0,
                    destination: "tb1qpocket1freshaddress".into(),
                    txfee: None,
                    input_utxos: Some(vec!["deadbeef:0".into()]),
                    rbf: Some(true),
                },
            )
            .await
            .unwrap();
        assert_eq!(sweep.txid.len(), 64);
    }

    #[test]
    fn wallet_missing_is_only_not_found() {
        assert!(jm_wallet_missing(&Error::JmApi("status 404 Not Found".into())));
        assert!(jm_wallet_missing(&Error::JmApi("status 404: Wallet not found".into())));
        assert!(!jm_wallet_missing(&Error::Http(
            "error sending request for url (http://127.0.0.1:28183/api/v1/wallet/velum-wallet/unlock)"
                .into()
        )));
        assert!(!jm_wallet_missing(&Error::JmApi("status 401: Invalid credentials".into())));
    }

    #[tokio::test]
    async fn unlock_or_recover_recovers_only_when_missing() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/velum-wallet/unlock"))
            .respond_with(ResponseTemplate::new(404).set_body_string("Wallet not found"))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/recover"))
            .and(wiremock::matchers::body_json(json!({
                "walletname": "velum-wallet",
                "password": "password-ok",
                "bip39_passphrase": "",
                "wallettype": "sw",
                "seedphrase": "seed-words",
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "walletname": "velum-wallet",
                "token": "tok",
                "refresh_token": "ref",
                "expires_in": 1800
            })))
            .mount(&server)
            .await;
        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        let auth = client
            .unlock_or_recover("velum-wallet", "password-ok", "seed-words", "")
            .await
            .unwrap();
        assert_eq!(auth.token, "tok");
    }

    #[tokio::test]
    async fn unlock_or_recover_does_not_recover_after_a_timeout() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/velum-wallet/unlock"))
            .respond_with(ResponseTemplate::new(200).set_delay(std::time::Duration::from_secs(60)))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/recover"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "walletname": "velum-wallet",
                "token": "should-not-be-used",
                "refresh_token": "ref",
                "expires_in": 1800
            })))
            .expect(0)
            .mount(&server)
            .await;
        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_millis(50),
        })
        .unwrap();
        let err = client
            .unlock_or_recover("velum-wallet", "password-ok", "seed-words", "")
            .await
            .unwrap_err();
        assert!(!jm_wallet_missing(&err));
    }

    #[test]
    fn session_is_ready_requires_flag_and_wallet_name() {
        let ready = JmSession {
            session: true,
            maker_running: false,
            coinjoin_in_process: false,
            wallet_name: "velum-wallet".into(),
            rescanning: false,
            block_height: Some(1),
            network: None,
        };
        assert!(ready.is_ready());
        let no_flag = JmSession {
            session: false,
            maker_running: false,
            coinjoin_in_process: false,
            wallet_name: String::new(),
            rescanning: false,
            block_height: None,
            network: None,
        };
        assert!(!no_flag.is_ready());
        let empty_name = JmSession {
            session: true,
            maker_running: false,
            coinjoin_in_process: false,
            wallet_name: "  ".into(),
            rescanning: false,
            block_height: None,
            network: None,
        };
        assert!(!empty_name.is_ready());
    }

    #[test]
    fn request_timed_out_detects_client_timeouts() {
        assert!(jm_request_timed_out(&Error::Http(
            "error sending request for url (http://127.0.0.1:28183/api/v1/wallet/x/unlock): operation timed out"
                .into()
        )));
        assert!(jm_request_timed_out(&Error::Http("timed out".into())));
        assert!(!jm_request_timed_out(&Error::JmApi("status 404 Not Found".into())));
    }

    #[tokio::test]
    async fn wait_for_jm_session_false_then_true() {
        let server = MockServer::start().await;
        let counter = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c = counter.clone();
        Mock::given(method("GET"))
            .and(path("/api/v1/session"))
            .respond_with(move |_req: &wiremock::Request| {
                let n = c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n == 0 {
                    ResponseTemplate::new(200).set_body_json(json!({
                        "session": false,
                        "maker_running": false,
                        "coinjoin_in_process": false,
                        "wallet_name": "",
                        "rescanning": false
                    }))
                } else {
                    ResponseTemplate::new(200).set_body_json(json!({
                        "session": true,
                        "maker_running": false,
                        "coinjoin_in_process": false,
                        "wallet_name": "velum-wallet",
                        "rescanning": false,
                        "block_height": 10
                    }))
                }
            })
            .mount(&server)
            .await;
        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(2),
        })
        .unwrap();
        let session = wait_for_jm_session(&client, Duration::from_secs(2))
            .await
            .unwrap();
        assert!(session.is_ready());
        assert!(counter.load(std::sync::atomic::Ordering::SeqCst) >= 2);
    }

    fn fresh_daemon_session_json() -> serde_json::Value {
        // What jmwalletd returns before any wallet is created/unlocked.
        json!({
            "session": false,
            "maker_running": false,
            "coinjoin_in_process": false,
            "wallet_name": "",
            "rescanning": false,
            "block_height": null
        })
    }

    #[tokio::test]
    async fn wait_for_jm_daemon_accepts_session_false_but_session_wait_does_not() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/session"))
            .respond_with(ResponseTemplate::new(200).set_body_json(fresh_daemon_session_json()))
            .mount(&server)
            .await;
        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(2),
        })
        .unwrap();

        // Create path: daemon answering is enough.
        let session = wait_for_jm_daemon(&client, Duration::from_millis(200))
            .await
            .expect("fresh daemon with session=false must count as reachable");
        assert!(!session.session);
        assert!(!session.is_ready());

        // Unlock/Mix path: still requires an unlocked wallet session.
        let err = wait_for_jm_session(&client, Duration::from_millis(50))
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("session not ready"), "{msg}");
        assert!(msg.contains("session=false"), "{msg}");
    }

    #[tokio::test]
    async fn wait_for_jm_daemon_keeps_polling_until_http_answers() {
        let server = MockServer::start().await;
        let counter = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c = counter.clone();
        Mock::given(method("GET"))
            .and(path("/api/v1/session"))
            .respond_with(move |_req: &wiremock::Request| {
                let n = c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n < 3 {
                    ResponseTemplate::new(503)
                } else {
                    ResponseTemplate::new(200).set_body_json(fresh_daemon_session_json())
                }
            })
            .mount(&server)
            .await;
        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(2),
        })
        .unwrap();
        let session = wait_for_jm_daemon(&client, Duration::from_secs(2))
            .await
            .unwrap();
        assert!(!session.is_ready());
        assert!(counter.load(std::sync::atomic::Ordering::SeqCst) >= 4);
    }

    #[tokio::test]
    async fn wait_for_jm_daemon_times_out_when_daemon_never_answers() {
        // Nothing listens on this port.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let client = JmClient::new(JmClientConfig {
            base_url: format!("http://127.0.0.1:{port}"),
            accept_invalid_certs: true,
            timeout: Duration::from_millis(200),
        })
        .unwrap();
        let err = wait_for_jm_daemon(&client, Duration::from_millis(50))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("daemon not reachable"), "{err}");
    }

    #[tokio::test]
    async fn timeout_then_poll_unlocks_without_second_recover() {
        let server = MockServer::start().await;
        let unlock_hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits = unlock_hits.clone();
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/velum-wallet/unlock"))
            .respond_with(move |_req: &wiremock::Request| {
                let n = hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n == 0 {
                    // First unlock hangs until the client times out.
                    ResponseTemplate::new(200).set_delay(Duration::from_secs(30))
                } else {
                    ResponseTemplate::new(200).set_body_json(json!({
                        "walletname": "velum-wallet",
                        "token": "tok-after-wait",
                        "refresh_token": "ref",
                        "expires_in": 1800
                    }))
                }
            })
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/recover"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "walletname": "velum-wallet",
                "token": "should-not-be-used",
                "refresh_token": "ref",
                "expires_in": 1800
            })))
            .expect(0)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/session"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "session": true,
                "maker_running": false,
                "coinjoin_in_process": false,
                "wallet_name": "velum-wallet",
                "rescanning": false
            })))
            .mount(&server)
            .await;

        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_millis(40),
        })
        .unwrap();
        let auth = client
            .unlock_or_recover_with_wait(
                "velum-wallet",
                "password-ok",
                "seed-words",
                "",
                true,
                Duration::from_secs(2),
            )
            .await
            .unwrap();
        assert_eq!(auth.token, "tok-after-wait");
        assert!(unlock_hits.load(std::sync::atomic::Ordering::SeqCst) >= 2);
    }

    #[tokio::test]
    async fn wallet_create_waits_past_the_short_client_timeout() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/create"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_millis(700))
                    .set_body_json(json!({
                        "walletname": "velum-wallet",
                        "token": "created-token",
                        "refresh_token": "ref",
                        "expires_in": 1800,
                        "seedphrase": "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about"
                    })),
            )
            .mount(&server)
            .await;
        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_millis(150),
        })
        .unwrap();
        let auth = client
            .wallet_create("velum-wallet", "password-ok", "")
            .await
            .expect("create must outwait the 30s-style client timeout");
        assert_eq!(auth.token, "created-token");
        assert!(auth.seedphrase.is_some());
    }

    #[tokio::test]
    async fn direct_send_waits_past_the_short_client_timeout() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/taker/direct-send"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_millis(700))
                    .set_body_json(json!({
                        "txinfo": {
                            "txid": "abcd0123abcd0123abcd0123abcd0123abcd0123abcd0123abcd0123abcd0123",
                            "hex": "00",
                            "fee": 282,
                            "inputs": [],
                            "outputs": []
                        }
                    })),
            )
            .mount(&server)
            .await;
        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_millis(150),
        })
        .unwrap();
        let outcome = client
            .direct_send_outcome(
                "w.jmdat",
                "tok",
                &DirectSendRequest {
                    mixdepth: 0,
                    amount_sats: 50_000,
                    destination: "tb1qdest".into(),
                    txfee: None,
                    input_utxos: Some(vec!["ab:0".into()]),
                    rbf: Some(true),
                },
            )
            .await;
        match outcome {
            DirectSendOutcome::Broadcast(res) => {
                assert_eq!(res.txid.len(), 64);
                assert_eq!(res.fee_sats, Some(282));
            }
            other => panic!("slow direct-send must outwait the 30s-style client timeout, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn direct_send_transport_error_names_the_underlying_cause() {
        // Nothing listens here: the connection is refused before any response.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let client = JmClient::new(JmClientConfig {
            base_url: format!("http://127.0.0.1:{port}"),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        let outcome = client
            .direct_send_outcome(
                "w.jmdat",
                "tok",
                &DirectSendRequest {
                    mixdepth: 0,
                    amount_sats: 50_000,
                    destination: "tb1qdest".into(),
                    txfee: None,
                    input_utxos: Some(vec!["ab:0".into()]),
                    rbf: Some(true),
                },
            )
            .await;
        match outcome {
            DirectSendOutcome::Unknown { reason } => {
                assert!(reason.starts_with("transport error after POST: "), "{reason}");
                assert!(!reason.contains("127.0.0.1"), "URL must stay redacted: {reason}");
                assert!(!reason.contains(&port.to_string()), "port must stay redacted: {reason}");
                let lower = reason.to_ascii_lowercase();
                assert!(
                    lower.contains("refused") || lower.contains("connect"),
                    "cause chain missing: {reason}"
                );
            }
            other => panic!("expected Unknown, got {other:?}"),
        }
    }

    #[test]
    fn jm_display_view_uses_wallet_network_receive_hint() {
        let raw = || WalletDisplayResponse {
            walletname: "w.jmdat".into(),
            walletinfo: WalletInfoJson {
                total_balance: "0.00000000".into(),
                available_balance: "0.00000000".into(),
                accounts: Vec::new(),
            },
        };
        let signet = raw().into_balance_view(bitcoin::Network::Signet);
        assert!(signet.hygiene_policy.contains("tb1q"));
        assert!(!signet.hygiene_policy.contains("bc1q"));
        let mainnet = raw().into_balance_view(bitcoin::Network::Bitcoin);
        assert!(mainnet.hygiene_policy.contains("bc1q"));
    }
    #[test]
    fn loopback_rejects_lookalike_hosts_and_userinfo() {
        for bad in [
            "https://127.0.0.1.evil.example:28183",
            "http://localhost.evil.example:28183",
            "https://127.0.0.1@evil.example:28183",
            "https://example.com:28183",
            "http://0.0.0.0:28183",
        ] {
            assert!(validate_loopback(bad).is_err(), "{bad}");
            assert!(
                JmClient::new(JmClientConfig {
                    base_url: bad.into(),
                    ..Default::default()
                })
                .is_err(),
                "{bad}"
            );
        }
        for good in [
            "https://127.0.0.1:28183",
            "http://localhost:28183",
            "http://[::1]:28183",
        ] {
            assert!(validate_loopback(good).is_ok(), "{good}");
        }
        // Invalid certs are never accepted by default.
        assert!(!JmClientConfig::default().accept_invalid_certs);
    }

    #[tokio::test]
    async fn client_never_follows_redirects_with_secret_bodies() {
        let target = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/recover"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "walletname": "w", "token": "t", "refresh_token": "r", "expires_in": 1
            })))
            .expect(0)
            .mount(&target)
            .await;
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/recover"))
            .respond_with(
                ResponseTemplate::new(307).insert_header(
                    "location",
                    format!("{}/api/v1/wallet/recover", target.uri()),
                ),
            )
            .mount(&server)
            .await;
        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: false,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        assert!(client
            .wallet_recover("w", "password", "seed words", "")
            .await
            .is_err());
    }

    #[test]
    fn btc_to_sats_is_exact_and_bounded() {
        assert_eq!(btc_to_sats("20999999.99999999"), 2_099_999_999_999_999);
        assert_eq!(btc_to_sats("21000000.00000000"), 2_100_000_000_000_000);
        assert_eq!(btc_to_sats("21000000.00000001"), 0);
        assert_eq!(btc_to_sats("1e3"), 100_000_000_000);
        // Exponent form is a valid decimal for the daemon parser, but the
        // value is still exact and capped; absurd values never saturate.
        assert_eq!(btc_to_sats("999999999999999999999"), 0);
        assert_eq!(btc_to_sats("-1.0"), 0);
        assert_eq!(btc_to_sats("0.000000001"), 0);
        assert_eq!(btc_to_sats(" 1.0 "), 100_000_000);
        assert_eq!(btc_to_sats(""), 0);
    }

    #[test]
    fn coinjoin_request_validation_refuses_duplicates_and_dust() {
        let base = CoinJoinRequest {
            mixdepth: 0,
            amount_sats: 50_000,
            counterparties: 4,
            destination: "bc1qdest".into(),
            txfee: None,
            input_utxos: Some(vec!["a:0".into(), "b:1".into()]),
        };
        assert!(validate_coinjoin_request(&base).is_ok());
        let mut dup = base.clone();
        dup.input_utxos = Some(vec!["a:0".into(), "a:0".into()]);
        assert!(validate_coinjoin_request(&dup).is_err());
        let mut dust = base.clone();
        dust.amount_sats = 1;
        assert!(validate_coinjoin_request(&dust).is_err());
        let mut sweep = base.clone();
        sweep.amount_sats = 0;
        assert!(validate_coinjoin_request(&sweep).is_ok());
    }

    #[test]
    fn session_idle_guards_refuse_concurrent_runs() {
        let mut session = JmSession {
            session: true,
            maker_running: false,
            coinjoin_in_process: true,
            wallet_name: "w".into(),
            rescanning: false,
            block_height: None,
            network: None,
        };
        assert!(session.ensure_idle_for_coinjoin().is_err());
        assert!(session.ensure_idle_for_maker().is_err());
        session.coinjoin_in_process = false;
        session.maker_running = true;
        assert!(session.ensure_idle_for_coinjoin().is_err());
        session.maker_running = false;
        assert!(session.ensure_idle_for_coinjoin().is_ok());
        assert!(session.ensure_idle_for_maker().is_ok());
    }

    #[test]
    fn podele_preflight_surfaces_low_and_exhausted_tries() {
        let utxo = |id: &str, tries_remaining: u32, frozen: bool| JmUtxo {
            utxo: id.into(),
            address: String::new(),
            path: String::new(),
            label: String::new(),
            value: 100_000,
            tries: 0,
            tries_remaining,
            external: true,
            mixdepth: 0,
            confirmations: 10,
            frozen,
            locktime: None,
        };
        let utxos = vec![utxo("a:0", 3, false), utxo("b:0", 1, false), utxo("c:0", 0, true)];
        let pre = podele_preflight(&utxos, 0, None);
        assert_eq!(pre.min_tries_remaining, Some(1));
        assert!(pre.low && !pre.exhausted);
        let ids = vec!["a:0".to_string()];
        let pre = podele_preflight(&utxos, 0, Some(&ids));
        assert_eq!(pre.min_tries_remaining, Some(3));
        assert!(pre.warning.is_none());
        let utxos = vec![utxo("a:0", 0, false)];
        let pre = podele_preflight(&utxos, 0, None);
        assert!(pre.exhausted);
    }

    fn tumbler_client(server: &MockServer) -> JmClient {
        JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap()
    }

    fn tumbler_plan_json(status: &str, stale: bool) -> serde_json::Value {
        json!({
            "plan_id": "plan-1", "wallet_name": "w.jmdat", "status": status,
            "destinations": ["tb1qdest"], "current_phase": 0,
            "phases": [{
                "kind": "taker_coinjoin", "index": 0, "status": "pending",
                "wait_seconds": 120.0, "started_at": null, "finished_at": null,
                "error": null, "attempt_count": 0, "mixdepth": 0,
                "amount": 50000, "amount_fraction": null,
                "counterparty_count": 6, "destination": "INTERNAL",
                "txid": null, "duration_seconds": null,
                "target_cj_count": null, "idle_timeout_seconds": null,
                "cj_served": null
            }],
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z",
            "error": null, "stale": stale
        })
    }

    #[tokio::test]
    async fn tumbler_endpoints_against_mock() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/tumbler/plan"))
            .and(wiremock::matchers::header("authorization", "Bearer tok"))
            .and(wiremock::matchers::body_json(json!({
                "destinations": ["tb1qdest"],
                "parameters": {"maker_count_min": 4, "maker_count_max": 6},
                "force": false
            })))
            .respond_with(ResponseTemplate::new(201).set_body_json(tumbler_plan_json("pending", false)))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/tumbler/start"))
            .respond_with(ResponseTemplate::new(202).set_body_json(json!({})))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/w.jmdat/tumbler/status"))
            .respond_with(ResponseTemplate::new(200).set_body_json(tumbler_plan_json("running", true)))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/wallet/w.jmdat/tumbler/stop"))
            .respond_with(ResponseTemplate::new(202).set_body_json(json!({})))
            .mount(&server)
            .await;
        Mock::given(method("DELETE"))
            .and(path("/api/v1/wallet/w.jmdat/tumbler/plan"))
            .respond_with(ResponseTemplate::new(204))
            .mount(&server)
            .await;

        let client = tumbler_client(&server);
        let params = TumblerParameters {
            maker_count_min: Some(4),
            maker_count_max: Some(6),
            ..Default::default()
        };
        let plan = client
            .tumbler_create_plan("w.jmdat", "tok", &["tb1qdest".into()], Some(&params), false)
            .await
            .unwrap();
        assert_eq!(plan.status, "pending");
        assert_eq!(plan.total_phases, 1);
        assert_eq!(plan.estimated_duration_seconds, 120.0);
        assert_eq!(plan.destination_mixdepth, 4);
        client.tumbler_start("w.jmdat", "tok").await.unwrap();
        let status = client.tumbler_status("w.jmdat", "tok").await.unwrap().unwrap();
        assert!(status.is_running());
        assert!(status.stale, "stale flag must survive parsing");
        client.tumbler_stop("w.jmdat", "tok").await.unwrap();
        client.tumbler_delete_plan("w.jmdat", "tok").await.unwrap();
    }

    #[tokio::test]
    async fn tumbler_status_no_plan_is_none_other_errors_surface() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/w.jmdat/tumbler/status"))
            .respond_with(
                ResponseTemplate::new(404)
                    .set_body_json(json!({"message": "No tumbler plan exists for this wallet."})),
            )
            .mount(&server)
            .await;
        let client = tumbler_client(&server);
        assert!(client.tumbler_status("w.jmdat", "tok").await.unwrap().is_none());

        // A different 404 (wallet missing) is an error, not "no plan".
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/wallet/w.jmdat/tumbler/status"))
            .respond_with(
                ResponseTemplate::new(404).set_body_json(json!({"message": "Wallet not found"})),
            )
            .mount(&server)
            .await;
        let client = tumbler_client(&server);
        let err = client.tumbler_status("w.jmdat", "tok").await.unwrap_err();
        assert!(err.to_string().contains("Wallet not found"), "{err}");
    }

    #[tokio::test]
    async fn tumbler_errors_preserve_daemon_message() {
        // (method, path, status, daemon message, call index)
        let cases: [(&str, &str, u16, &str); 5] = [
            ("POST", "/api/v1/wallet/w.jmdat/tumbler/plan", 400, "Wallet has no confirmed coins to tumble."),
            ("POST", "/api/v1/wallet/w.jmdat/tumbler/start", 409, "A coinjoin or maker service is already running."),
            ("GET", "/api/v1/wallet/w.jmdat/tumbler/status", 500, "Tumbler plan is corrupt: bad yaml"),
            ("POST", "/api/v1/wallet/w.jmdat/tumbler/stop", 409, "No tumbler is running for this wallet."),
            ("DELETE", "/api/v1/wallet/w.jmdat/tumbler/plan", 409, "A tumbler is running; stop it before deleting the plan."),
        ];
        for (i, (m, path_str, code, message)) in cases.iter().enumerate() {
            let server = MockServer::start().await;
            Mock::given(method(*m))
                .and(path(*path_str))
                .respond_with(ResponseTemplate::new(*code).set_body_json(json!({"message": message})))
                .mount(&server)
                .await;
            let client = tumbler_client(&server);
            let err = match i {
                0 => client
                    .tumbler_create_plan("w.jmdat", "tok", &["tb1qdest".into()], None, true)
                    .await
                    .unwrap_err(),
                1 => client.tumbler_start("w.jmdat", "tok").await.unwrap_err(),
                2 => client.tumbler_status("w.jmdat", "tok").await.unwrap_err(),
                3 => client.tumbler_stop("w.jmdat", "tok").await.unwrap_err(),
                _ => client.tumbler_delete_plan("w.jmdat", "tok").await.unwrap_err(),
            };
            let shown = err.to_string();
            assert!(shown.contains(message), "case {i}: {shown}");
            assert!(shown.contains(&code.to_string()), "case {i}: {shown}");
        }
    }

    #[tokio::test]
    async fn tumbler_create_plan_refuses_bad_destinations_before_post() {
        let server = MockServer::start().await;
        // No mock mounted: any POST would 404, so a validation error here
        // proves the request never left the client.
        let client = tumbler_client(&server);
        for dests in [
            vec![],
            vec!["INTERNAL".to_string()],
            vec!["tb1q dest".to_string()],
            vec![String::new()],
        ] {
            let err = client
                .tumbler_create_plan("w.jmdat", "tok", &dests, None, false)
                .await
                .unwrap_err();
            assert!(err.to_string().contains("Auto-Mix"), "{err}");
        }
        let bad_params = TumblerParameters {
            maker_count_min: Some(9),
            maker_count_max: Some(5),
            ..Default::default()
        };
        assert!(client
            .tumbler_create_plan("w.jmdat", "tok", &["tb1qdest".into()], Some(&bad_params), false)
            .await
            .is_err());
    }

    #[test]
    fn daemon_error_message_extracts_and_redacts() {
        assert_eq!(
            daemon_error_message(r#"{"message":"No tumbler plan exists for this wallet."}"#),
            "No tumbler plan exists for this wallet."
        );
        assert_eq!(daemon_error_message(r#"{"detail":"nope"}"#), "nope");
        assert_eq!(daemon_error_message("plain failure"), "plain failure");
        assert_eq!(
            daemon_error_message(r#"{"message":"bad seedphrase: abandon"}"#),
            "<redacted error body>"
        );
    }

    #[tokio::test]
    async fn refresh_token_posts_grant_type_and_bearer_header() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v1/token"))
            .and(wiremock::matchers::header("authorization", "Bearer expired-tok"))
            .and(wiremock::matchers::body_json(json!({
                "grant_type": "refresh_token",
                "refresh_token": "ref-old"
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "walletname": "w.jmdat",
                "token": "fresh-tok",
                "refresh_token": "ref-new",
                "expires_in": 1800
            })))
            .expect(1)
            .mount(&server)
            .await;
        let client = JmClient::new(JmClientConfig {
            base_url: server.uri(),
            accept_invalid_certs: true,
            ..Default::default()
        })
        .unwrap();
        let auth = client.refresh_token("expired-tok", "ref-old").await.unwrap();
        assert_eq!(auth.token, "fresh-tok");
        assert_eq!(auth.refresh_token, "ref-new");
        assert_eq!(auth.expires_in, 1800);
        assert_eq!(auth.walletname, "w.jmdat");
    }

    #[test]
    fn is_token_expired_error_detects_401_and_signature_expired() {
        assert!(is_token_expired_error(&Error::JmApi(
            "tumbler stop status 401 Unauthorized: {\"message\":\"Signature has expired\"}".into()
        )));
        assert!(is_token_expired_error(&Error::JmApi(
            "Token has expired".into()
        )));
        assert!(!is_token_expired_error(&Error::JmApi(
            "status 500 Internal Server Error".into()
        )));
        assert!(!is_token_expired_error(&Error::Http(
            "connection refused".into()
        )));
    }
}
