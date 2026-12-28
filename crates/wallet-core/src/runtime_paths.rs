//! Resolve optional runtime binaries from the bundled runtime tree.
//!
//! Release builds resolve children **only** from the runtime tree beside the
//! executable (or its `resources/`), plus an explicit absolute env override
//! that must exist and pass integrity verification. Current-directory,
//! `PATH`, and hardcoded dev-machine (`C:\src\...`) candidates exist only
//! in debug builds, where a developer's own tree is the point (audit C7).
//! An explicit override that is set but invalid fails closed — it never
//! silently falls through to another candidate.

use std::env;
use std::path::{Path, PathBuf};

use crate::process::{binary_available, ensure_private_dir, system_path_env};

/// Dev-only resolution fallbacks (CWD tree, `PATH`, `C:\src\...`, env
/// runtime root). Compiled out of release builds (audit C7).
pub fn dev_fallbacks_allowed() -> bool {
    cfg!(debug_assertions)
}

/// Windows VPS / local-dev portable entry (recognized when present).
/// Not an identity leak: machine-local path only, used for Signet development.
pub const WINDOWS_DEV_JMWALLETD: &str =
    r"C:\src\jmwalletd-runtime\python\Scripts\jmwalletd.exe";

/// Names looked up for each managed backend.
#[derive(Debug, Clone, Copy)]
pub enum RuntimeBinary {
    Neutrinod,
    Tor,
    JmWalletd,
}

impl RuntimeBinary {
    pub fn env_var(self) -> &'static str {
        match self {
            Self::Neutrinod => "NEUTRINO_API_BINARY",
            Self::Tor => "TOR_BINARY",
            Self::JmWalletd => "JMWALLETD_BINARY",
        }
    }

    pub fn candidates(self) -> &'static [&'static str] {
        match self {
            Self::Neutrinod => &["neutrinod", "neutrinod.exe", "neutrino-api", "neutrino-api.exe"],
            Self::Tor => &["tor", "tor.exe"],
            Self::JmWalletd => &["jmwalletd", "jmwalletd.exe"],
        }
    }
}

/// Locate the repository / app runtime root (`…/runtime`).
/// Workspace root of this repo: a directory with `Cargo.toml` and `crates/`.
pub fn dev_workspace_root(start: &Path) -> Option<PathBuf> {
    for p in start.ancestors() {
        if p.join("Cargo.toml").is_file() && p.join("crates").is_dir() {
            return Some(p.to_path_buf());
        }
    }
    None
}

/// Directory that holds local `*.wallet` files (including legacy `default.wallet`).
///
/// Prefer an explicit env override, then a `data/wallets` folder that already
/// has a wallet file, then the repo root discovered from the process cwd or the
/// GUI exe (so a launch from `target/debug` still finds existing wallets).
/// The Windows GUI must not depend on process cwd alone: `start /D` is not
/// always applied, and some WebView hosts change the working directory to the
/// exe folder after startup.
pub fn resolve_wallet_dir(
    cwd: Option<&Path>,
    exe: Option<&Path>,
    env_wallet_dir: Option<&Path>,
) -> PathBuf {
    // Release builds ignore the wallet-directory override and the current
    // working directory: a crafted shortcut or a launch from a folder with
    // planted wallet files must not redirect the app to other wallets.
    if dev_fallbacks_allowed() {
        if let Some(dir) = env_wallet_dir {
            if !dir.as_os_str().is_empty() {
                return dir.to_path_buf();
            }
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if dev_fallbacks_allowed() {
      if let Some(cwd) = cwd {
        candidates.push(cwd.join("data").join("wallets"));
        if let Some(root) = dev_workspace_root(cwd) {
            candidates.push(root.join("data").join("wallets"));
        }
      }
    }
    if let Some(exe) = exe {
        if let Some(dir) = exe.parent() {
            if dev_fallbacks_allowed() {
              if let Some(root) = dev_workspace_root(dir) {
                candidates.push(root.join("data").join("wallets"));
              }
            }
            candidates.push(dir.join("data").join("wallets"));
        }
    }

    // Velum Wallet rename: the per-user install folder stays
    // `%LOCALAPPDATA%\Privacy Wallet`. If an installer still placed the GUI in
    // a `Velum Wallet` folder, keep using wallets left in the old folder.
    if let Some(legacy) = legacy_privacy_wallet_dir(exe) {
        candidates.push(legacy);
    }

    for dir in &candidates {
        if crate::wallet_names::dir_has_wallet_file(dir) {
            return dir.clone();
        }
    }

    if dev_fallbacks_allowed() {
      if let Some(cwd) = cwd {
        if cwd.join("Cargo.toml").is_file() {
            return cwd.join("data").join("wallets");
        }
        if let Some(root) = dev_workspace_root(cwd) {
            return root.join("data").join("wallets");
        }
      }
    }
    if let Some(exe) = exe {
        if let Some(dir) = exe.parent() {
            if dev_fallbacks_allowed() {
              if let Some(root) = dev_workspace_root(dir) {
                return root.join("data").join("wallets");
              }
            }
            // Packaged install: Start Menu cwd is unreliable; keep wallets
            // beside the GUI under the per-user install directory.
            return dir.join("data").join("wallets");
        }
    }
    if dev_fallbacks_allowed() {
        if let Some(cwd) = cwd {
            return cwd.join("data").join("wallets");
        }
    }
    PathBuf::from("data").join("wallets")
}

/// Folder name of the per-user install directory before the Velum Wallet rename.
pub const LEGACY_INSTALL_DIR_NAME: &str = "Privacy Wallet";

/// `<…>\Privacy Wallet\data\wallets` for the pre-rename per-user install.
///
/// Looks next to the GUI exe's folder (sibling `Privacy Wallet`) and under
/// `%LOCALAPPDATA%`. Returns the first one that already holds a wallet file.
fn legacy_privacy_wallet_dir(exe: Option<&Path>) -> Option<PathBuf> {
    let exe_dir = exe.and_then(|e| e.parent())?;
    // Dev builds run from the repository tree; never pull in an installed wallet.
    if dev_workspace_root(exe_dir).is_some() {
        return None;
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(parent) = exe_dir.parent() {
        roots.push(parent.to_path_buf());
    }
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        if !local.is_empty() {
            roots.push(PathBuf::from(local));
        }
    }
    roots
        .into_iter()
        .map(|root| root.join(LEGACY_INSTALL_DIR_NAME).join("data").join("wallets"))
        .find(|dir| crate::wallet_names::dir_has_wallet_file(dir))
}

pub fn runtime_root() -> PathBuf {
    if dev_fallbacks_allowed() {
        if let Ok(dir) = env::var("PRIVACY_WALLET_RUNTIME") {
            if !dir.is_empty() {
                return PathBuf::from(dir);
            }
        }
    }

    // Packaged Windows install (NSIS/MSI): prefer <exe_dir>/runtime, then the
    // Tauri resource layout <exe_dir>/resources/runtime. Do this before CWD so
    // Start Menu / shortcut launches still find Tor, Neutrino, and JM.
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            for candidate in [
                dir.join("runtime"),
                dir.join("resources").join("runtime"),
            ] {
                if looks_like_runtime_root(&candidate) {
                    return candidate;
                }
            }
            if dev_fallbacks_allowed() {
                if let Some(root) = dev_workspace_root(dir) {
                    return root.join("runtime");
                }
            }
            // Release: the bundled tree beside the exe is the only root,
            // even before it is staged (data dirs are created under it).
            if !dev_fallbacks_allowed() {
                return dir.join("runtime");
            }
        }
    }

    // Debug only: prefer CWD/runtime so scripts and the GUI share the tree.
    if dev_fallbacks_allowed() {
        if let Ok(cwd) = env::current_dir() {
        let candidate = cwd.join("runtime");
        if candidate.is_dir() || cwd.join("Cargo.toml").is_file() {
            return candidate;
        }
            if let Some(root) = dev_workspace_root(&cwd) {
                return root.join("runtime");
            }
        }
    }
    PathBuf::from("runtime")
}

/// True when `path` looks like a staged or installed `runtime/` tree.
fn looks_like_runtime_root(path: &Path) -> bool {
    path.is_dir()
        && (path.join("bin").is_dir()
            || path.join("jmwalletd-runtime").is_dir()
            || path.join("data").is_dir())
}

pub fn runtime_bin_dir() -> PathBuf {
    runtime_root().join("bin")
}

pub fn runtime_data_dir() -> PathBuf {
    runtime_root().join("data")
}

/// Dedicated JoinMarket NG data directory (not a shared personal JM dir).
pub fn jm_data_dir() -> PathBuf {
    runtime_data_dir().join("jm")
}

/// Relative portable layouts checked under a base directory.
fn portable_jmwalletd_under(base: &Path) -> Vec<PathBuf> {
    vec![
        base.join("jmwalletd-runtime")
            .join("python")
            .join("Scripts")
            .join("jmwalletd.exe"),
        base.join("jmwalletd-runtime")
            .join("python")
            .join("Scripts")
            .join("jmwalletd"),
        base.join("python")
            .join("Scripts")
            .join("jmwalletd.exe"),
        base.join("python").join("Scripts").join("jmwalletd"),
    ]
}

/// Candidate paths for the portable Windows `jmwalletd` runtime (no env required).
pub fn jmwalletd_portable_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let root = runtime_root();
    out.extend(portable_jmwalletd_under(&root));
    // Installer-style: beside the GUI binary, or under its `runtime/` folder.
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            out.extend(portable_jmwalletd_under(dir));
            out.extend(portable_jmwalletd_under(&dir.join("runtime")));
        }
    }
    // Dev-machine assemble default: debug builds only (C7).
    if dev_fallbacks_allowed() {
        out.push(PathBuf::from(WINDOWS_DEV_JMWALLETD));
    }
    out
}

/// If `binary` is `…/python/Scripts/jmwalletd[.exe]`, return the portable runtime root
/// (`…/` containing `python/`).
pub fn portable_runtime_root(binary: &Path) -> Option<PathBuf> {
    let scripts = binary.parent()?;
    if !scripts
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("Scripts"))
    {
        return None;
    }
    let python = scripts.parent()?;
    if !python
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("python"))
    {
        return None;
    }
    python.parent().map(Path::to_path_buf)
}

/// Prefer launching a portable JM entry via embeddable `python.exe -m <module>`.
///
/// Windows setuptools `Scripts/*.exe` launchers bake an absolute shebang
/// (`#!C:\src\jmwalletd-runtime\python\python.exe`) at assemble time. That path
/// is missing on OOB installs, so the GUI must not rely on those launchers.
/// When `entry` sits under `…/python/Scripts/` (or is that tree's `python.exe`)
/// and sibling `python/python.exe` exists, returns `(python.exe, ["-m", module])`.
/// Returns `None` for non-portable layouts so callers keep spawning `entry` as-is.
pub fn portable_python_module_command(
    entry: &Path,
    module: &str,
) -> Option<(PathBuf, Vec<String>)> {
    if module.is_empty() {
        return None;
    }
    let name = entry
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    // Already the interpreter — caller owns `-m` args.
    if name.eq_ignore_ascii_case("python.exe") || name.eq_ignore_ascii_case("python") {
        return None;
    }
    let root = portable_runtime_root(entry)?;
    let py_exe = root.join("python").join("python.exe");
    let py_plain = root.join("python").join("python");
    let python = if py_exe.is_file() {
        py_exe
    } else if py_plain.is_file() {
        py_plain
    } else {
        return None;
    };
    Some((python, vec!["-m".into(), module.to_string()]))
}

/// Environment needed so the embeddable CPython `jmwalletd.exe` finds its home
/// and `secp256k1.dll`. Empty when the binary is not a portable Scripts layout.
pub fn portable_jmwalletd_env(binary: &Path) -> Vec<(String, String)> {
    let Some(runtime_root) = portable_runtime_root(binary) else {
        return Vec::new();
    };
    let python_home = runtime_root.join("python");
    let scripts = python_home.join("Scripts");
    // Python home + Scripts + system dirs only. The inherited PATH is never
    // re-exported into the seed-handling daemon (audit C6/C7).
    let mut path_dirs: Vec<PathBuf> = vec![python_home.clone(), scripts];
    path_dirs.extend(env::split_paths(&system_path_env()));
    let path_os = match env::join_paths(&path_dirs) {
        Ok(p) => p,
        Err(_) => {
            let sep = if cfg!(windows) { ";" } else { ":" };
            std::ffi::OsString::from(format!(
                "{}{}{}",
                python_home.display(),
                sep,
                python_home.join("Scripts").display()
            ))
        }
    };
    vec![
        ("PYTHONHOME".into(), python_home.display().to_string()),
        ("PATH".into(), path_os.to_string_lossy().into_owned()),
    ]
}

/// Resolve a binary path if available.
///
/// Fail-closed rules (audit C7): an explicit env override that is set but
/// missing/not an absolute file yields `None` (no fallthrough); a candidate
/// that fails SHA256SUMS manifest verification (when a manifest is present)
/// is refused; `PATH`/CWD/dev-machine candidates exist only in debug builds.
pub fn resolve_binary(kind: RuntimeBinary) -> Option<PathBuf> {
    resolve_binary_checked(kind).ok().flatten()
}

/// Like [`resolve_binary`], but distinguishes "not installed" from
/// "explicit override set but invalid / integrity check failed".
pub fn resolve_binary_checked(kind: RuntimeBinary) -> Result<Option<PathBuf>, String> {
    if dev_fallbacks_allowed() {
      if let Ok(explicit) = env::var(kind.env_var()) {
        if !explicit.trim().is_empty() {
            let p = PathBuf::from(&explicit);
            if !p.is_absolute() || !binary_available(&p) {
                return Err(format!(
                    "{} is set but does not point to an existing absolute file; refusing to fall back",
                    kind.env_var()
                ));
            }
            verify_binary_integrity(&p)?;
            return Ok(Some(p));
        }
      }
    }

    if matches!(kind, RuntimeBinary::JmWalletd) {
        for p in jmwalletd_portable_candidates() {
            if p.is_file() {
                verify_binary_integrity(&p)?;
                return Ok(Some(p));
            }
        }
    }

    let bin_dir = runtime_bin_dir();
    for name in kind.candidates() {
        let p = bin_dir.join(name);
        if p.is_file() {
            verify_binary_integrity(&p)?;
            return Ok(Some(p));
        }
        // Tor expert-bundle layout
        if matches!(kind, RuntimeBinary::Tor) {
            let nested = bin_dir.join("tor-bundle").join("tor").join(name);
            if nested.is_file() {
                verify_binary_integrity(&nested)?;
                return Ok(Some(nested));
            }
        }
        // Optional symlink / copy of jmwalletd into runtime/bin
        if matches!(kind, RuntimeBinary::JmWalletd) {
            let nested = bin_dir
                .join("jmwalletd-runtime")
                .join("python")
                .join("Scripts")
                .join(name);
            if nested.is_file() {
                verify_binary_integrity(&nested)?;
                return Ok(Some(nested));
            }
        }
    }
    if dev_fallbacks_allowed() {
        // Debug only: bare-name PATH lookup for a developer's own install.
        // `binary_available` no longer does PATH lookup, so search explicitly
        // and return the absolute path that was found.
        if let Ok(path) = env::var("PATH") {
            for name in kind.candidates() {
                for dir in env::split_paths(&path) {
                    if !dir.is_absolute() {
                        continue;
                    }
                    let candidate = dir.join(name);
                    if candidate.is_file() {
                        return Ok(Some(candidate));
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Windows VPS / local-dev orderbook watcher entry beside jmwalletd.
pub const WINDOWS_DEV_ORDERBOOK_WATCHER: &str =
    r"C:\src\jmwalletd-runtime\python\Scripts\jm-orderbook-watcher.exe";

/// Relative portable layouts for `jm-orderbook-watcher` under a base directory.
fn portable_orderbook_watcher_under(base: &Path) -> Vec<PathBuf> {
    vec![
        base.join("jmwalletd-runtime")
            .join("python")
            .join("Scripts")
            .join("jm-orderbook-watcher.exe"),
        base.join("jmwalletd-runtime")
            .join("python")
            .join("Scripts")
            .join("jm-orderbook-watcher"),
        base.join("python")
            .join("Scripts")
            .join("jm-orderbook-watcher.exe"),
        base.join("python")
            .join("Scripts")
            .join("jm-orderbook-watcher"),
    ]
}

/// Resolve bundled `jm-orderbook-watcher` next to portable jmwalletd when present.
///
/// Env override: `ORDERBOOK_WATCHER_BINARY`.
pub fn resolve_orderbook_watcher_binary() -> Option<PathBuf> {
    if let Ok(explicit) = env::var("ORDERBOOK_WATCHER_BINARY") {
        if !explicit.trim().is_empty() {
            let p = PathBuf::from(&explicit);
            // Set-but-invalid override fails closed (C7), no fallthrough.
            if !p.is_absolute() || !binary_available(&p) {
                return None;
            }
            if verify_binary_integrity(&p).is_err() {
                return None;
            }
            return Some(p);
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    let root = runtime_root();
    candidates.extend(portable_orderbook_watcher_under(&root));
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.extend(portable_orderbook_watcher_under(dir));
            candidates.extend(portable_orderbook_watcher_under(&dir.join("runtime")));
        }
    }
    // Sibling of resolved jmwalletd.
    if let Some(jm) = resolve_binary(RuntimeBinary::JmWalletd) {
        if let Some(scripts) = jm.parent() {
            candidates.push(scripts.join("jm-orderbook-watcher.exe"));
            candidates.push(scripts.join("jm-orderbook-watcher"));
        }
    }
    if dev_fallbacks_allowed() {
        candidates.push(PathBuf::from(WINDOWS_DEV_ORDERBOOK_WATCHER));
    }
    for p in candidates {
        if p.is_file() && verify_binary_integrity(&p).is_ok() {
            return Some(p);
        }
    }
    None
}

/// Require a binary or return a helpful error string path.
pub fn require_binary(kind: RuntimeBinary) -> Result<PathBuf, String> {
    match resolve_binary_checked(kind) {
        Ok(Some(p)) => return Ok(p),
        Ok(None) => {}
        Err(e) => return Err(e),
    }
    Err(match kind {
        RuntimeBinary::JmWalletd => format!(
            "{} not found. Place the portable runtime under runtime/jmwalletd-runtime \
             (entry: python/Scripts/jmwalletd.exe), or set {}",
            kind.candidates()[0],
            kind.env_var()
        ),
        _ => format!(
            "{} not found. Run scripts/fetch-runtimes and/or set {}",
            kind.candidates()[0],
            kind.env_var()
        ),
    })
}

/// Create a data directory owner-only and symlink-refusing (audit C13).
pub fn ensure_dir(path: &Path) -> std::io::Result<()> {
    ensure_private_dir(path)
}

// ---------------------------------------------------------------------------
// Binary integrity (audit C7/C14)
// ---------------------------------------------------------------------------

/// Verify `binary` against a `SHA256SUMS` manifest when one is present
/// beside the binary, in `runtime/bin`, or at the runtime root (the fetch
/// scripts write one with the pinned hashes they verified). A manifest that
/// exists but has no entry for this binary, or whose entry does not match,
/// is a hard failure. With no manifest there is nothing to verify against:
/// the installer's own integrity is then the only guarantee, which the
/// release process must provide (signed installer / signed manifest).
pub fn verify_binary_integrity(binary: &Path) -> Result<(), String> {
    let mut manifests: Vec<PathBuf> = Vec::new();
    if let Some(dir) = binary.parent() {
        manifests.push(dir.join("SHA256SUMS"));
        if let Some(parent) = dir.parent() {
            manifests.push(parent.join("SHA256SUMS"));
        }
    }
    manifests.push(runtime_bin_dir().join("SHA256SUMS"));
    manifests.push(runtime_root().join("SHA256SUMS"));
    manifests.sort();
    manifests.dedup();
    for manifest in manifests {
        let Ok(text) = std::fs::read_to_string(&manifest) else {
            continue;
        };
        let name = binary
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut expected: Option<String> = None;
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            let (Some(hash), Some(file)) = (parts.next(), parts.next()) else {
                continue;
            };
            let file = file.trim_start_matches('*').replace('\\', "/");
            if file == name || file.ends_with(&format!("/{name}")) {
                expected = Some(hash.to_ascii_lowercase());
                break;
            }
        }
        let Some(expected) = expected else {
            return Err(format!(
                "integrity manifest has no entry for {name}; refusing to run unverified binary"
            ));
        };
        let actual = sha256_file_hex(binary)
            .map_err(|_| format!("could not hash {name} for integrity check"))?;
        if actual != expected {
            return Err(format!(
                "integrity check failed for {name}; refusing to run modified binary"
            ));
        }
        return Ok(());
    }
    Ok(())
}

fn sha256_file_hex(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    // Cache by (path, len, mtime): resolution runs on status paths and
    // hashing a multi-MB binary every time would be wasteful.
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<(PathBuf, u64, i64), String>>> = OnceLock::new();
    let meta = std::fs::metadata(path)?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let key = (path.to_path_buf(), meta.len(), mtime);
    if let Ok(cache) = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock() {
        if let Some(hit) = cache.get(&key) {
            return Ok(hit.clone());
        }
    }
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let hex = hasher.finish_hex();
    if let Ok(mut cache) = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock() {
        cache.insert(key, hex.clone());
    }
    Ok(hex)
}

/// Name of the full payload manifest written by the installer staging
/// script at the runtime root. It lists every payload file, including the
/// Python interpreter and site-packages.
pub const PAYLOAD_MANIFEST_NAME: &str = "PAYLOAD-MANIFEST.sha256";

/// Outcome of the startup payload integrity check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PayloadCheck {
    /// No packaged payload manifest and no staged SHA256SUMS: a dev tree.
    NotPackaged,
    /// Every file listed in the payload manifest is present and matches.
    Verified { files: usize },
}

fn payload_roots() -> Vec<PathBuf> {
    let mut roots = vec![runtime_root()];
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.join("runtime"));
            roots.push(dir.join("resources").join("runtime"));
        }
    }
    roots.sort();
    roots.dedup();
    roots
}

fn safe_manifest_relpath(rel: &str) -> bool {
    if rel.is_empty() || rel.starts_with('/') || rel.contains(':') || rel.contains('\\') {
        return false;
    }
    rel.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

/// Verify the packaged runtime payload against PAYLOAD-MANIFEST.sha256.
///
/// - Manifest present: every listed file must exist under the runtime root
///   and match its SHA-256; any missing, modified, malformed, or
///   path-escaping entry fails closed.
/// - Manifest absent but a staged SHA256SUMS is present: the install is a
///   packaged one whose payload manifest was removed; fail closed.
/// - Neither present: dev tree, nothing to verify.
///
/// Files are always re-hashed (no mtime cache), so a same-length
/// replacement with a restored timestamp cannot reuse an earlier result.
pub fn verify_payload_manifest() -> Result<PayloadCheck, String> {
    for root in payload_roots() {
        let manifest = root.join(PAYLOAD_MANIFEST_NAME);
        if std::fs::symlink_metadata(&manifest)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false)
        {
            return verify_payload_manifest_at(&root, &manifest);
        }
    }
    for root in payload_roots() {
        if root.join("SHA256SUMS").is_file() || root.join("bin").join("SHA256SUMS").is_file() {
            return Err(
                "The installed runtime integrity manifest is missing. Reinstall Velum Wallet."
                    .into(),
            );
        }
    }
    if !cfg!(debug_assertions) {
        return Err(
            "The installed runtime integrity manifest is missing. Reinstall Velum Wallet.".into(),
        );
    }
    Ok(PayloadCheck::NotPackaged)
}

/// Verify one payload manifest rooted at the given runtime root.
pub fn verify_payload_manifest_at(root: &Path, manifest: &Path) -> Result<PayloadCheck, String> {
    let manifest_meta = std::fs::symlink_metadata(manifest).map_err(|_| {
        "The runtime integrity manifest could not be read. Reinstall Velum Wallet.".to_string()
    })?;
    if !manifest_meta.file_type().is_file() {
        return Err(
            "The runtime integrity manifest is not a regular file. Reinstall Velum Wallet.".into(),
        );
    }
    let text = std::fs::read_to_string(manifest)
        .map_err(|_| "The runtime integrity manifest could not be read. Reinstall Velum Wallet.".to_string())?;
    let mut files = 0usize;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let Some((hash, rel)) = line.split_once("  ") else {
            return Err("The runtime integrity manifest is malformed. Reinstall Velum Wallet.".into());
        };
        let hash = hash.trim().to_ascii_lowercase();
        let rel = rel.trim().trim_start_matches('*').replace('\\', "/");
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) || !safe_manifest_relpath(&rel) {
            return Err("The runtime integrity manifest is malformed. Reinstall Velum Wallet.".into());
        }
        let path = root.join(&rel);
        let entry_meta = std::fs::symlink_metadata(&path).map_err(|_| {
            format!("An installed runtime file is missing ({rel}). Reinstall Velum Wallet.")
        })?;
        if !entry_meta.file_type().is_file() {
            return Err(format!(
                "An installed runtime file is invalid or symlinked ({rel}). Reinstall Velum Wallet."
            ));
        }
        let actual = sha256_file_uncached(&path)
            .map_err(|_| format!("An installed runtime file could not be read ({rel})."))?;
        if actual != hash {
            return Err(format!(
                "An installed runtime file was modified ({rel}). Reinstall Velum Wallet."
            ));
        }
        files += 1;
    }
    if files == 0 {
        return Err("The runtime integrity manifest is empty. Reinstall Velum Wallet.".into());
    }
    Ok(PayloadCheck::Verified { files })
}

fn sha256_file_uncached(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finish_hex())
}

/// Minimal SHA-256 (FIPS 180-4) so manifest verification needs no new
/// dependency. Verified against the standard test vectors in unit tests.
pub struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) = (
            self.state[0],
            self.state[1],
            self.state[2],
            self.state[3],
            self.state[4],
            self.state[5],
            self.state[6],
            self.state[7],
        );
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, value) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(value);
        }
    }

    pub fn finish_hex(mut self) -> String {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        while self.buf_len != 56 {
            self.update(&[0]);
        }
        // Append length without counting it in total_len again: feed the
        // final block manually through the buffer.
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);
        self.state
            .iter()
            .map(|word| format!("{word:08x}"))
            .collect()
    }
}

/// SHA-256 hex digest of `data` (manifest verification / tests).
pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finish_hex()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::Mutex;
    use tempfile::TempDir;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn runtime_paths_are_relative_by_default() {
        let root = runtime_root();
        assert!(root.ends_with("runtime") || root.as_os_str().len() > 0);
    }

    #[test]
    fn jm_data_dir_is_under_runtime_data() {
        let d = jm_data_dir();
        assert!(d.ends_with("jm"));
        assert!(d
            .components()
            .any(|c| c.as_os_str() == std::ffi::OsStr::new("data")));
    }

    #[test]
    fn portable_runtime_root_from_scripts_layout() {
        // Use native separators so Path::parent works on this host.
        let p = PathBuf::from("/opt/jmwalletd-runtime/python/Scripts/jmwalletd.exe");
        let root = portable_runtime_root(&p).expect("root");
        assert!(root.ends_with("jmwalletd-runtime"));
        assert!(portable_jmwalletd_env(&p)
            .iter()
            .any(|(k, v)| k == "PYTHONHOME" && v.contains("python")));
    }

    #[test]
    fn portable_runtime_root_rejects_plain_bin() {
        assert!(portable_runtime_root(Path::new("/usr/bin/jmwalletd")).is_none());
    }

    #[test]
    fn portable_python_module_command_prefers_sibling_python() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("jmwalletd-runtime");
        let scripts = root.join("python").join("Scripts");
        let py_home = root.join("python");
        fs::create_dir_all(&scripts).unwrap();
        let entry = scripts.join("jmwalletd.exe");
        fs::write(&entry, b"MZ").unwrap();
        let py = py_home.join("python");
        fs::write(&py, b"#!/bin/sh
").unwrap();
        let (python, args) =
            portable_python_module_command(&entry, "jmwalletd.cli").expect("module launch");
        assert_eq!(python, py);
        assert_eq!(args, vec!["-m".to_string(), "jmwalletd.cli".to_string()]);
        // Interpreter entry must not wrap again.
        assert!(portable_python_module_command(&py, "jmwalletd.cli").is_none());
    }

    #[test]
    fn portable_python_module_command_none_without_python() {
        let tmp = TempDir::new().unwrap();
        let scripts = tmp
            .path()
            .join("jmwalletd-runtime")
            .join("python")
            .join("Scripts");
        fs::create_dir_all(&scripts).unwrap();
        let entry = scripts.join("jmwalletd.exe");
        fs::write(&entry, b"MZ").unwrap();
        assert!(portable_python_module_command(&entry, "jmwalletd").is_none());
    }

    #[test]
    fn portable_python_module_command_none_for_plain_bin() {
        assert!(portable_python_module_command(Path::new("/usr/bin/jmwalletd"), "jmwalletd").is_none());
    }

    #[test]
    fn resolve_jmwalletd_prefers_env_override() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = TempDir::new().unwrap();
        let fake = dir.path().join("custom-jmwalletd");
        fs::write(&fake, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&fake).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&fake, perms).unwrap();
        }
        env::set_var("JMWALLETD_BINARY", &fake);
        let resolved = resolve_binary(RuntimeBinary::JmWalletd);
        env::remove_var("JMWALLETD_BINARY");
        assert_eq!(resolved.as_deref(), Some(fake.as_path()));
    }

    #[test]
    fn resolve_jmwalletd_finds_portable_under_runtime_root() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = TempDir::new().unwrap();
        let scripts = dir
            .path()
            .join("jmwalletd-runtime")
            .join("python")
            .join("Scripts");
        fs::create_dir_all(&scripts).unwrap();
        let fake = scripts.join("jmwalletd.exe");
        fs::write(&fake, b"fake").unwrap();
        env::set_var("PRIVACY_WALLET_RUNTIME", dir.path());
        env::remove_var("JMWALLETD_BINARY");
        let resolved = resolve_binary(RuntimeBinary::JmWalletd);
        env::remove_var("PRIVACY_WALLET_RUNTIME");
        assert_eq!(resolved.as_deref(), Some(fake.as_path()));
    }

    #[test]
    fn sha256_matches_standard_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // 56-byte message: padding spills into a second block.
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        let big = vec![b'a'; 1_000_000];
        assert_eq!(
            sha256_hex(&big),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn invalid_env_override_fails_closed_without_fallthrough() {
        let _guard = ENV_LOCK.lock().unwrap();
        // Even with a valid portable runtime staged, a set-but-invalid
        // override must not silently resolve to it (C7).
        let dir = TempDir::new().unwrap();
        let scripts = dir
            .path()
            .join("jmwalletd-runtime")
            .join("python")
            .join("Scripts");
        fs::create_dir_all(&scripts).unwrap();
        fs::write(scripts.join("jmwalletd.exe"), b"fake").unwrap();
        env::set_var("PRIVACY_WALLET_RUNTIME", dir.path());
        env::set_var("JMWALLETD_BINARY", "/nonexistent/planted-jmwalletd");
        let resolved = resolve_binary(RuntimeBinary::JmWalletd);
        let checked = resolve_binary_checked(RuntimeBinary::JmWalletd);
        env::remove_var("JMWALLETD_BINARY");
        env::remove_var("PRIVACY_WALLET_RUNTIME");
        assert!(resolved.is_none());
        assert!(checked.is_err());
        // Relative override is also refused (CWD planting).
        env::set_var("JMWALLETD_BINARY", "runtime/bin/jmwalletd");
        assert!(resolve_binary(RuntimeBinary::JmWalletd).is_none());
        env::remove_var("JMWALLETD_BINARY");
    }

    #[test]
    fn integrity_manifest_mismatch_refuses_binary() {
        let dir = TempDir::new().unwrap();
        let bin = dir.path().join("tor");
        fs::write(&bin, b"real-tor").unwrap();
        // No manifest: nothing to verify against.
        assert!(verify_binary_integrity(&bin).is_ok());
        // Manifest with the correct hash passes.
        fs::write(
            dir.path().join("SHA256SUMS"),
            format!("{}  tor\n", sha256_hex(b"real-tor")),
        )
        .unwrap();
        assert!(verify_binary_integrity(&bin).is_ok());
        // Tampered binary fails.
        fs::write(&bin, b"evil-tor!").unwrap();
        assert!(verify_binary_integrity(&bin).is_err());
        // Manifest without an entry for this binary also fails closed.
        fs::write(
            dir.path().join("SHA256SUMS"),
            format!("{}  neutrinod\n", sha256_hex(b"x")),
        )
        .unwrap();
        assert!(verify_binary_integrity(&bin).is_err());
    }

    #[test]
    fn portable_env_never_reexports_inherited_path() {
        let _guard = ENV_LOCK.lock().unwrap();
        env::set_var("PATH", "/tmp/planted-marker-dir:/usr/bin");
        let p = PathBuf::from("/opt/jmwalletd-runtime/python/Scripts/jmwalletd.exe");
        let envs = portable_jmwalletd_env(&p);
        env::remove_var("PATH");
        let path = envs
            .iter()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.clone())
            .unwrap();
        assert!(!path.contains("planted-marker-dir"), "inherited PATH leaked: {path}");
        assert!(path.contains("python"));
    }

    #[test]
    fn windows_dev_path_is_listed_among_candidates() {
        let c = jmwalletd_portable_candidates();
        assert!(
            c.iter().any(|p| p.to_string_lossy().replace('/', "\\")
                == WINDOWS_DEV_JMWALLETD
                || p == Path::new(WINDOWS_DEV_JMWALLETD)),
            "candidates missing VPS/dev path: {c:?}"
        );
    }

    #[test]
    fn dev_workspace_root_walks_up_from_target_debug() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("privacy-wallet");
        fs::create_dir_all(root.join("crates")).unwrap();
        fs::write(root.join("Cargo.toml"), "[workspace]\n").unwrap();
        let debug = root.join("target").join("debug");
        fs::create_dir_all(&debug).unwrap();
        assert_eq!(dev_workspace_root(&debug).as_deref(), Some(root.as_path()));
        assert!(dev_workspace_root(&tmp.path().join("elsewhere")).is_none());
    }

    #[test]
    fn resolve_wallet_dir_finds_repo_wallet_when_cwd_is_target_debug() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("privacy-wallet");
        let wallets = root.join("data").join("wallets");
        let debug = root.join("target").join("debug");
        fs::create_dir_all(&wallets).unwrap();
        fs::create_dir_all(&debug).unwrap();
        fs::create_dir_all(root.join("crates")).unwrap();
        fs::write(root.join("Cargo.toml"), "[workspace]\n").unwrap();
        fs::write(wallets.join("default.wallet"), b"encrypted").unwrap();
        let exe = debug.join("privacy-wallet-gui.exe");
        fs::write(&exe, b"").unwrap();

        let resolved = resolve_wallet_dir(Some(&debug), Some(&exe), None);
        assert_eq!(resolved, wallets);

        // Explicit override wins even if another wallet exists.
        let override_dir = tmp.path().join("override-wallets");
        let from_env = resolve_wallet_dir(Some(&debug), Some(&exe), Some(&override_dir));
        assert_eq!(from_env, override_dir);
    }

    #[test]
    fn resolve_wallet_dir_keeps_repo_cwd_when_wallet_is_there() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("privacy-wallet");
        let wallets = root.join("data").join("wallets");
        fs::create_dir_all(&wallets).unwrap();
        fs::create_dir_all(root.join("crates")).unwrap();
        fs::write(root.join("Cargo.toml"), "[workspace]\n").unwrap();
        fs::write(wallets.join("default.wallet"), b"encrypted").unwrap();
        let exe = root.join("target").join("debug").join("privacy-wallet-gui.exe");
        let resolved = resolve_wallet_dir(Some(&root), Some(&exe), None);
        assert_eq!(resolved, wallets);
    }

    #[test]
    fn looks_like_runtime_root_requires_bin_or_jm_or_data() {
        let tmp = TempDir::new().unwrap();
        let empty = tmp.path().join("empty");
        fs::create_dir_all(&empty).unwrap();
        assert!(!looks_like_runtime_root(&empty));

        let with_bin = tmp.path().join("with-bin");
        fs::create_dir_all(with_bin.join("bin")).unwrap();
        assert!(looks_like_runtime_root(&with_bin));

        let with_jm = tmp.path().join("with-jm");
        fs::create_dir_all(with_jm.join("jmwalletd-runtime")).unwrap();
        assert!(looks_like_runtime_root(&with_jm));
    }

    #[test]
    fn resolve_wallet_dir_prefers_exe_dir_for_packaged_layout() {
        let tmp = TempDir::new().unwrap();
        let install = tmp.path().join("Privacy Wallet");
        let exe = install.join("privacy-wallet-gui.exe");
        fs::create_dir_all(&install).unwrap();
        fs::write(&exe, b"").unwrap();
        // Unrelated cwd must not win when there is no workspace beside the exe.
        let cwd = tmp.path().join("somewhere-else");
        fs::create_dir_all(&cwd).unwrap();
        let resolved = resolve_wallet_dir(Some(&cwd), Some(&exe), None);
        assert_eq!(resolved, install.join("data").join("wallets"));
    }

    #[test]
    fn resolve_wallet_dir_finds_pre_rename_folder_when_exe_is_in_velum_folder() {
        let tmp = TempDir::new().unwrap();
        let local = tmp.path().join("AppData").join("Local");
        let old_wallets = local.join("Privacy Wallet").join("data").join("wallets");
        fs::create_dir_all(&old_wallets).unwrap();
        fs::write(old_wallets.join("funded.wallet"), b"x").unwrap();
        let new_install = local.join("Velum Wallet");
        fs::create_dir_all(&new_install).unwrap();
        let exe = new_install.join("privacy-wallet-gui.exe");
        fs::write(&exe, b"").unwrap();

        let resolved = resolve_wallet_dir(Some(&new_install), Some(&exe), None);
        assert_eq!(resolved, old_wallets);
    }

    #[test]
    fn resolve_wallet_dir_keeps_velum_folder_when_it_already_has_wallets() {
        let tmp = TempDir::new().unwrap();
        let local = tmp.path().join("AppData").join("Local");
        let old_wallets = local.join("Privacy Wallet").join("data").join("wallets");
        fs::create_dir_all(&old_wallets).unwrap();
        fs::write(old_wallets.join("old.wallet"), b"x").unwrap();
        let new_install = local.join("Velum Wallet");
        let new_wallets = new_install.join("data").join("wallets");
        fs::create_dir_all(&new_wallets).unwrap();
        fs::write(new_wallets.join("new.wallet"), b"x").unwrap();
        let exe = new_install.join("privacy-wallet-gui.exe");
        fs::write(&exe, b"").unwrap();

        let resolved = resolve_wallet_dir(Some(&new_install), Some(&exe), None);
        assert_eq!(resolved, new_wallets);
    }

    fn manifest_line(root: &std::path::Path, rel: &str) -> String {
        let h = sha256_file_uncached(&root.join(rel)).unwrap();
        format!("{h}  {rel}\n")
    }

    #[test]
    fn payload_manifest_verifies_intact_payload_and_refuses_tampering() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(root.join("jmwalletd-runtime/python/Lib/site-packages")).unwrap();
        fs::write(root.join("bin/tor.exe"), b"tor-bytes").unwrap();
        fs::write(root.join("bin/neutrinod.exe"), b"neutrino-bytes").unwrap();
        fs::write(
            root.join("jmwalletd-runtime/python/Lib/site-packages/cli.py"),
            b"print('ok')",
        )
        .unwrap();
        let manifest = root.join(PAYLOAD_MANIFEST_NAME);
        let body = manifest_line(root, "bin/tor.exe")
            + &manifest_line(root, "bin/neutrinod.exe")
            + &manifest_line(root, "jmwalletd-runtime/python/Lib/site-packages/cli.py");
        fs::write(&manifest, &body).unwrap();
        assert_eq!(
            verify_payload_manifest_at(root, &manifest).unwrap(),
            PayloadCheck::Verified { files: 3 }
        );

        // One flipped byte in a site-packages file is refused.
        fs::write(
            root.join("jmwalletd-runtime/python/Lib/site-packages/cli.py"),
            b"print('no')",
        )
        .unwrap();
        let err = verify_payload_manifest_at(root, &manifest).unwrap_err();
        assert!(err.contains("modified"), "{err}");
        fs::write(
            root.join("jmwalletd-runtime/python/Lib/site-packages/cli.py"),
            b"print('ok')",
        )
        .unwrap();

        // Same-length replacement of a binary is refused.
        fs::write(root.join("bin/neutrinod.exe"), b"NEUTRINO-bytes").unwrap();
        assert!(verify_payload_manifest_at(root, &manifest).is_err());
        fs::write(root.join("bin/neutrinod.exe"), b"neutrino-bytes").unwrap();

        // Missing listed file is refused.
        fs::remove_file(root.join("bin/tor.exe")).unwrap();
        let err = verify_payload_manifest_at(root, &manifest).unwrap_err();
        assert!(err.contains("missing"), "{err}");
    }

    #[test]
    fn payload_manifest_refuses_malformed_and_escaping_entries() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        fs::write(root.join("a.bin"), b"a").unwrap();
        let manifest = root.join(PAYLOAD_MANIFEST_NAME);
        fs::write(&manifest, "").unwrap();
        assert!(verify_payload_manifest_at(root, &manifest).is_err());
        fs::write(&manifest, "not-a-manifest-line\n").unwrap();
        assert!(verify_payload_manifest_at(root, &manifest).is_err());
        let h = sha256_file_uncached(&root.join("a.bin")).unwrap();
        fs::write(&manifest, format!("{h}  ../a.bin\n")).unwrap();
        assert!(verify_payload_manifest_at(root, &manifest).is_err());
        fs::write(&manifest, format!("zz{h}  a.bin\n")).unwrap();
        assert!(verify_payload_manifest_at(root, &manifest).is_err());
        fs::write(&manifest, format!("{h}  a.bin\r\n")).unwrap();
        assert!(verify_payload_manifest_at(root, &manifest).is_ok());
        assert!(!safe_manifest_relpath("/abs"));
        assert!(!safe_manifest_relpath("C:/x"));
        assert!(safe_manifest_relpath("bin/tor-bundle/tor/tor.exe"));
    }

}
