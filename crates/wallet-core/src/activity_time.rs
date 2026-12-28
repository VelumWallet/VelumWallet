//! Local-only timestamps for wallet activity.
//!
//! Confirmed transactions use block headers from the authenticated loopback
//! Neutrino daemon. Live transactions without a header use a persisted
//! per-wallet first-seen time. Historical transactions are never given the
//! current time. No explorer or other external service is contacted.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::activity::ActivityView;
use crate::neutrino_client::NeutrinoClient;

const MAX_BLOCKS: usize = 1024;
const MAX_FIRST_SEEN: usize = 2000;
const MAX_SCOPES: usize = 8;
const MAX_FETCH: usize = 100;
const BATCH: usize = 10;
const RECENT_BLOCKS: u64 = 6;
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const TOTAL_BUDGET: Duration = Duration::from_millis(1200);
const RETRY_AFTER: Duration = Duration::from_secs(15);
const RECENT_TTL: Duration = Duration::from_secs(60);
const DEEP_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TimestampScope {
    pub wallet_path: PathBuf,
    pub network: String,
    /// Hash binding the sidecar to the wallet, should its file name be reused.
    pub owner: String,
}

impl TimestampScope {
    pub fn new(wallet_path: PathBuf, network: &str, identity: &str) -> Self {
        let owner = if identity.is_empty() {
            String::new()
        } else {
            crate::runtime_paths::sha256_hex(
                format!("velum-activity-time:{network}:{identity}").as_bytes(),
            )
        };
        Self {
            wallet_path,
            network: network.to_string(),
            owner,
        }
    }
}

/// Per-wallet timestamp file beside the wallet file.
pub fn timestamps_path(wallet_path: &Path) -> PathBuf {
    let stem = wallet_path
        .file_stem()
        .unwrap_or_else(|| std::ffi::OsStr::new("wallet"));
    let mut name = stem.to_os_string();
    name.push(".tx_timestamps.json");
    wallet_path.with_file_name(name)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Seen {
    first_seen: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    network: String,
    owner: String,
    transactions: BTreeMap<String, Seen>,
}

#[derive(Debug, Clone)]
struct CachedBlock {
    time: u64,
    fetched: Instant,
    tip: u64,
}

#[derive(Default)]
struct ScopeCache {
    blocks: HashMap<u64, CachedBlock>,
    missing: HashMap<u64, Instant>,
    first_seen: BTreeMap<String, u64>,
    unsaved: bool,
    retry_after: Option<Instant>,
    last_used: Option<Instant>,
}

fn cache() -> std::sync::MutexGuard<'static, HashMap<TimestampScope, ScopeCache>> {
    static CACHE: OnceLock<Mutex<HashMap<TimestampScope, ScopeCache>>> = OnceLock::new();
    CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn entry<'a>(
    all: &'a mut HashMap<TimestampScope, ScopeCache>,
    scope: &TimestampScope,
) -> &'a mut ScopeCache {
    if !all.contains_key(scope) && all.len() >= MAX_SCOPES {
        let oldest = all
            .iter()
            .min_by_key(|(_, c)| c.last_used)
            .map(|(k, _)| k.clone());
        if let Some(k) = oldest {
            all.remove(&k);
        }
    }
    let c = all.entry(scope.clone()).or_default();
    c.last_used = Some(Instant::now());
    c
}

fn valid_time(t: u64) -> bool {
    t > 0 && t <= u32::MAX as u64
}

fn is_confirmed(item: &crate::activity::ActivityItem) -> bool {
    item.confirmed && item.height > 0
}

fn fresh(c: &CachedBlock, height: u64, tip: u64) -> bool {
    if tip > 0 && height > tip {
        return false;
    }
    let recent = tip == 0 || tip.saturating_sub(height) <= RECENT_BLOCKS;
    if recent {
        c.tip == tip && c.fetched.elapsed() < RECENT_TTL
    } else {
        c.fetched.elapsed() < DEEP_TTL
    }
}

struct AbortOnDrop(Vec<tokio::task::AbortHandle>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        for h in &self.0 {
            h.abort();
        }
    }
}

/// Fetch missing local block headers into the bounded in-memory cache.
/// Errors and timeouts only leave the affected timestamps unavailable.
pub async fn fetch_block_times(
    client: &NeutrinoClient,
    scope: &TimestampScope,
    view: &ActivityView,
    tip: u64,
) {
    static FETCH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let deadline = tokio::time::Instant::now() + TOTAL_BUDGET;

    let needs_fetch = {
        let mut all = cache();
        let c = entry(&mut all, scope);
        view.items.iter().any(|i| {
            i.timestamp.is_none()
                && is_confirmed(i)
                && !c
                    .blocks
                    .get(&i.height)
                    .is_some_and(|b| fresh(b, i.height, tip))
        })
    };
    if !needs_fetch {
        return;
    }
    let Ok(_guard) = tokio::time::timeout_at(deadline, FETCH.lock()).await else {
        return;
    };

    let heights: Vec<u64> = {
        let mut all = cache();
        let c = entry(&mut all, scope);
        // A tip moving backwards indicates a reorganisation.
        if tip > 0 {
            c.blocks.retain(|h, _| *h <= tip);
        }
        if c.retry_after.is_some_and(|t| Instant::now() < t) {
            return;
        }
        c.retry_after = None;
        c.missing.retain(|_, t| Instant::now() < *t);
        let mut seen = HashSet::new();
        view.items
            .iter()
            .filter(|i| i.timestamp.is_none() && is_confirmed(i))
            .map(|i| i.height)
            .filter(|h| tip == 0 || *h <= tip)
            .filter(|h| seen.insert(*h))
            .filter(|h| !c.missing.contains_key(h))
            .filter(|h| !c.blocks.get(h).is_some_and(|b| fresh(b, *h, tip)))
            .take(MAX_FETCH)
            .collect()
    };

    for batch in heights.chunks(BATCH) {
        if tokio::time::Instant::now() >= deadline {
            let mut all = cache();
            entry(&mut all, scope).retry_after = Some(Instant::now() + RETRY_AFTER);
            return;
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut tasks = AbortOnDrop(Vec::new());
        for &height in batch {
            let client = client.clone();
            let tx = tx.clone();
            let task = tokio::spawn(async move {
                let result = client.block_header_time(height).await;
                let _ = tx.send((height, result));
            });
            tasks.0.push(task.abort_handle());
        }
        drop(tx);

        let mut hard_failure = false;
        let mut missing = 0usize;
        let mut received = 0usize;
        while received < batch.len() {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some((height, Ok(time)))) => {
                    received += 1;
                    let mut all = cache();
                    let c = entry(&mut all, scope);
                    if !c.blocks.contains_key(&height) && c.blocks.len() >= MAX_BLOCKS {
                        if let Some(old) = c
                            .blocks
                            .iter()
                            .min_by_key(|(_, b)| b.fetched)
                            .map(|(h, _)| *h)
                        {
                            c.blocks.remove(&old);
                        }
                    }
                    c.missing.remove(&height);
                    c.blocks.insert(
                        height,
                        CachedBlock {
                            time,
                            fetched: Instant::now(),
                            tip,
                        },
                    );
                }
                Ok(Some((height, Err(crate::neutrino_client::HeaderTimeError::Missing)))) => {
                    received += 1;
                    missing += 1;
                    let mut all = cache();
                    let c = entry(&mut all, scope);
                    c.blocks.remove(&height);
                    if c.missing.len() >= MAX_BLOCKS {
                        c.missing.clear();
                    }
                    c.missing.insert(height, Instant::now() + RETRY_AFTER);
                }
                Ok(Some((_, Err(crate::neutrino_client::HeaderTimeError::Unavailable))))
                | Ok(None)
                | Err(_) => {
                    hard_failure = true;
                    break;
                }
            }
        }
        drop(tasks);
        if hard_failure || (missing == batch.len() && missing > 0) {
            let mut all = cache();
            entry(&mut all, scope).retry_after = Some(Instant::now() + RETRY_AFTER);
            return;
        }
    }
}

fn io_err(msg: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, msg.to_string())
}

fn load(scope: &TimestampScope) -> std::io::Result<BTreeMap<String, u64>> {
    let path = timestamps_path(&scope.wallet_path);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(e),
    };
    if !meta.file_type().is_file() || meta.len() > MAX_FILE_BYTES {
        return Err(io_err("invalid transaction timestamp file"));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(io_err("transaction timestamp file too large"));
    }
    let stored: Stored =
        serde_json::from_slice(&bytes).map_err(|_| io_err("invalid transaction timestamp file"))?;
    if stored.network != scope.network || stored.owner != scope.owner {
        return Ok(BTreeMap::new());
    }
    Ok(stored
        .transactions
        .into_iter()
        .filter(|(id, s)| crate::addresses::is_valid_txid(id) && valid_time(s.first_seen))
        .map(|(id, s)| (id.to_ascii_lowercase(), s.first_seen))
        .collect())
}

fn trim(map: &mut BTreeMap<String, u64>) {
    if map.len() <= MAX_FIRST_SEEN {
        return;
    }
    let mut ordered: Vec<(u64, String)> = map.iter().map(|(k, v)| (*v, k.clone())).collect();
    ordered.sort();
    let remove = map.len() - MAX_FIRST_SEEN;
    for (_, k) in ordered.into_iter().take(remove) {
        map.remove(&k);
    }
}

fn save(scope: &TimestampScope, map: &BTreeMap<String, u64>) -> std::io::Result<()> {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = timestamps_path(&scope.wallet_path);
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if !meta.file_type().is_file() {
            return Err(io_err("invalid transaction timestamp file"));
        }
    }
    let stored = Stored {
        network: scope.network.clone(),
        owner: scope.owner.clone(),
        transactions: map
            .iter()
            .map(|(k, v)| (k.clone(), Seen { first_seen: *v }))
            .collect(),
    };
    let data = serde_json::to_vec(&stored).map_err(|_| io_err("cannot encode timestamps"))?;
    let name = path
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("tx_timestamps.json"))
        .to_string_lossy()
        .into_owned();
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{name}.tmp-{}-{n}", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    let result = file.write_all(&data).and_then(|_| file.sync_all());
    drop(file);
    if result.is_ok() {
        crate::process::restrict_file_permissions(&tmp);
    }
    let result = result.and_then(|_| std::fs::rename(&tmp, &path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Apply cached header times or persisted first-seen times. Never fails the
/// activity request. When the daemon is still catching up, an old syncing
/// tip must not make historical transactions look recent.
pub fn apply_timestamps(
    scope: &TimestampScope,
    view: &mut ActivityView,
    tip: u64,
    synced: bool,
    now: u64,
) {
    if view.items.iter().all(|i| i.timestamp.is_some()) {
        return;
    }
    let mut all = cache();
    let c = entry(&mut all, scope);
    let (disk, writable) = match load(scope) {
        Ok(m) => (m, true),
        // Leave an unreadable or corrupt file untouched.
        Err(_) => (BTreeMap::new(), false),
    };
    let mut changed = c.unsaved;
    for (id, t) in disk {
        c.first_seen
            .entry(id)
            .and_modify(|v| *v = (*v).min(t))
            .or_insert(t);
    }

    for item in &mut view.items {
        if item.timestamp.is_some() {
            continue;
        }
        if is_confirmed(item) {
            if let Some(block) = c.blocks.get(&item.height) {
                if tip == 0 || item.height <= tip {
                    item.timestamp = Some(block.time);
                    continue;
                }
            }
        }
        if !crate::addresses::is_valid_txid(&item.txid) {
            continue;
        }
        let id = item.txid.to_ascii_lowercase();
        if let Some(t) = c.first_seen.get(&id) {
            item.timestamp = Some(*t);
            continue;
        }
        let unconfirmed = !item.confirmed && item.height == 0 && item.confirmations == 0;
        let recent = is_confirmed(item)
            && synced
            && tip > 0
            && item.height <= tip
            && tip - item.height <= RECENT_BLOCKS;
        if (unconfirmed || recent) && valid_time(now) {
            c.first_seen.insert(id, now);
            item.timestamp = Some(now);
            changed = true;
        }
    }
    trim(&mut c.first_seen);
    if changed {
        c.unsaved = !(writable && save(scope, &c.first_seen).is_ok());
    }
}

#[cfg(test)]
mod tests;
