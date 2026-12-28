//! Generic local child-process lifecycle helpers.
//!
//! Used to start, health-check, and stop Neutrino, Tor, and `jmwalletd`
//! backends. Binaries are optional at build time; missing binaries surface
//! clear errors rather than embedding third-party code in this crate.
//!
//! Robustness / fail-closed features:
//! - PID file per managed process; a **stale** PID file from a crashed earlier
//!   session is reaped (only if the PID still belongs to the same program,
//!   verified by executable path on Linux and Windows).
//! - Graceful stop (SIGTERM / `taskkill /T`, then kill after a timeout).
//! - The child is killed and its PID file removed when the handle is dropped;
//!   on Windows children are also assigned to a Job Object with
//!   `KILL_ON_JOB_CLOSE`, so a GUI crash cannot leave an unlocked daemon (or
//!   its grandchildren) behind (audit C12).
//! - Children get a scrubbed, allowlisted environment — never the parent's
//!   proxy variables, `PYTHON*` injection variables, nested-config overrides
//!   or secrets (audit C6).
//! - Binaries must be explicit paths; a bare name is never resolved through
//!   `PATH` or the current directory (audit C7).
//! - stdout/stderr are piped through a redacting, size-capped writer, so a
//!   chatty or compromised child can neither fill the disk nor persist
//!   addresses/txids/tokens in log files (audit C13).
//!
//! Logs and `Debug` output never include environment values or arguments that
//! could carry secrets.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};

use crate::error::{Error, Result};
use crate::logutil;

/// Rotate a captured log once it exceeds this size.
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// Win32 `CREATE_NO_WINDOW` process creation flag.
///
/// Console-subsystem children (tor.exe, neutrinod.exe, the Python launchers
/// `jmwalletd.exe` / `jm-orderbook-watcher.exe`) get a fresh, visible console
/// window when started from a GUI-subsystem parent (`windows_subsystem =
/// "windows"`), even if stdin/stdout/stderr are redirected. Passing this flag
/// to `CreateProcess` suppresses that console. stdout/stderr still go to the
/// per-process log files configured through `log_dir`.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Hide the console window of a spawned backend on Windows. No-op elsewhere.
fn apply_no_console_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

// ---------------------------------------------------------------------------
// Managed-child registry (quit fallback)
// ---------------------------------------------------------------------------

/// PIDs of every backend child this process spawned and has not yet
/// reaped. Lets an app quit force-kill leftover backends even when the
/// orderly shutdown cannot get the orchestrator lock (for example while a
/// long backend start or sync still holds it).
static MANAGED_CHILD_PIDS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

fn register_managed_child(pid: u32) {
    if let Ok(mut pids) = MANAGED_CHILD_PIDS.lock() {
        if !pids.contains(&pid) {
            pids.push(pid);
        }
    }
}

fn unregister_managed_child(pid: u32) {
    if let Ok(mut pids) = MANAGED_CHILD_PIDS.lock() {
        pids.retain(|p| *p != pid);
    }
}

/// PIDs of backend children still registered as ours.
pub fn managed_child_pids() -> Vec<u32> {
    MANAGED_CHILD_PIDS.lock().map(|p| p.clone()).unwrap_or_default()
}

/// Last-resort quit cleanup: force-kill every still-registered backend
/// child and its process tree. Returns how many were signalled.
pub fn force_kill_managed_children() -> usize {
    let pids = managed_child_pids();
    let mut killed = 0;
    for pid in pids {
        if force_kill_pid_tree(pid) {
            killed += 1;
        }
        unregister_managed_child(pid);
    }
    if killed > 0 {
        logutil::notice("process", "quit fallback force-killed leftover backend processes");
    }
    killed
}

fn force_kill_pid_tree(pid: u32) -> bool {
    #[cfg(unix)]
    {
        send_signal(pid, "KILL")
    }
    #[cfg(windows)]
    {
        let Some(taskkill) = windows_system32_tool("taskkill.exe") else {
            return false;
        };
        let mut cmd = std::process::Command::new(taskkill);
        apply_no_window(&mut cmd)
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        false
    }
}

/// Configuration for a managed local process.
#[derive(Clone)]
pub struct ProcessConfig {
    /// Absolute or PATH-resolved executable.
    pub binary: PathBuf,
    /// Arguments passed to the binary.
    pub args: Vec<String>,
    /// Working directory (optional).
    pub workdir: Option<PathBuf>,
    /// Extra environment variables (never log secret values).
    pub env: Vec<(String, String)>,
    /// Optional directory for stdout/stderr capture files (`{name}.stdout.log`).
    pub log_dir: Option<PathBuf>,
    /// Optional PID file used for stale-process handling.
    pub pid_file: Option<PathBuf>,
}

impl ProcessConfig {
    pub fn simple(binary: PathBuf, args: Vec<String>) -> Self {
        Self {
            binary,
            args,
            workdir: None,
            env: vec![],
            log_dir: None,
            pid_file: None,
        }
    }
}

impl fmt::Debug for ProcessConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Env values and args may carry proxy endpoints or tokens: show only names/counts.
        let env_keys: Vec<&str> = self.env.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("ProcessConfig")
            .field("binary", &self.binary.file_name())
            .field("args", &format_args!("<{} args>", self.args.len()))
            .field("env_keys", &env_keys)
            .field("log_dir", &self.log_dir.is_some())
            .field("pid_file", &self.pid_file.is_some())
            .finish()
    }
}

/// Handle to a spawned child process.
pub struct ManagedProcess {
    pub name: String,
    /// PID registered in the managed-child registry at spawn.
    registered_pid: Option<u32>,
    child: Child,
    config: ProcessConfig,
    log_paths: Vec<PathBuf>,
    /// Windows Job Object handle (`KILL_ON_JOB_CLOSE`); closed on drop.
    #[cfg(windows)]
    job: Option<isize>,
}

/// Hide the console window of a short-lived Windows helper process
/// (`icacls`, `netstat`, `powershell`, `taskkill`). Without
/// `CREATE_NO_WINDOW` each of these flashes a console window for a few
/// milliseconds when started from the GUI-subsystem app. No-op elsewhere.
#[cfg_attr(not(windows), allow(dead_code, unused_mut))]
fn apply_no_window(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

impl ManagedProcess {
    /// Spawn the process. Does not wait for readiness — callers health-check.
    pub async fn spawn(name: impl Into<String>, config: ProcessConfig) -> Result<Self> {
        let name = name.into();
        if !binary_available(&config.binary) {
            // Name only: full paths leak the OS username into UI/logs (C16).
            return Err(Error::BinaryNotFound(binary_display_name(&config.binary)));
        }
        if let Some(pid_file) = &config.pid_file {
            let outcome = reap_stale_pid(pid_file, &config.binary);
            if outcome != StaleOutcome::NoFile {
                logutil::event("process", &format!("{name}: stale pid file: {outcome:?}"));
            }
        }
        let mut cmd = Command::new(&config.binary);
        cmd.args(&config.args)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        apply_no_console_window(&mut cmd);
        if let Some(dir) = &config.workdir {
            cmd.current_dir(dir);
        }
        // C6: never inherit the parent environment. Build the child's from an
        // allowlist plus the explicit per-child variables (proxy/PYTHON*
        // injection variables are dropped even when passed explicitly).
        cmd.env_clear();
        for (k, v) in sanitized_child_env(&config.env) {
            cmd.env(k, v);
        }
        let mut log_paths = Vec::new();
        if let Some(log_dir) = &config.log_dir {
            ensure_private_dir(log_dir)?;
            for stream in ["stdout", "stderr"] {
                let path = log_dir.join(format!("{name}.{stream}.log"));
                rotate_if_large(&path, MAX_LOG_BYTES);
                log_paths.push(path);
            }
            // Piped (not a raw file) so output is redacted and capped while
            // the child runs, not just rotated at spawn (C13).
            cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
            logutil::event(
                "process",
                &format!("{name}: logging stdout/stderr under local log_dir"),
            );
        } else {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
        let mut child = cmd.spawn().map_err(|e| {
            Error::Process(format!(
                "failed to spawn {}: {}",
                binary_display_name(&config.binary),
                e.kind()
            ))
        })?;
        #[cfg(windows)]
        let job = assign_to_kill_on_close_job(&child);
        if log_paths.len() == 2 {
            if let Some(out) = child.stdout.take() {
                spawn_log_writer(out, log_paths[0].clone());
            }
            if let Some(err) = child.stderr.take() {
                spawn_log_writer(err, log_paths[1].clone());
            }
        }
        if let (Some(pid_file), Some(pid)) = (&config.pid_file, child.id()) {
            if let Some(parent) = pid_file.parent() {
                let _ = ensure_private_dir(parent);
            }
            let _ = write_private_file(pid_file, pid.to_string().as_bytes());
        }
        logutil::event("process", &format!("{name}: spawned pid={:?}", child.id()));
        let registered_pid = child.id();
        if let Some(pid) = registered_pid {
            register_managed_child(pid);
        }
        Ok(Self {
            name,
            registered_pid,
            child,
            config,
            log_paths,
            #[cfg(windows)]
            job,
        })
    }

    /// Process ID if still known.
    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }

    /// True if the OS still reports the child as running.
    pub async fn is_running(&mut self) -> bool {
        match self.child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                logutil::event("process", &format!("{}: exited ({status})", self.name));
                self.remove_pid_file();
                false
            }
            Err(_) => false,
        }
    }

    /// Graceful stop: SIGTERM (Unix) and wait up to `timeout`, then force-kill.
    pub async fn stop(&mut self, timeout: Duration) -> Result<()> {
        logutil::event("process", &format!("{}: stop requested", self.name));
        #[cfg(unix)]
        let asked_nicely = match self.child.id() {
            Some(pid) => send_signal(pid, "TERM"),
            None => false,
        };
        // Windows: `taskkill /T` (no /F) asks the tree to close first; the
        // force-kill below is only the escalation (C12).
        #[cfg(windows)]
        let asked_nicely = match self.child.id() {
            Some(pid) => terminate_pid(pid),
            None => false,
        };
        #[cfg(not(any(unix, windows)))]
        let asked_nicely = false;

        if asked_nicely {
            if let Ok(Ok(_)) = tokio::time::timeout(timeout, self.child.wait()).await {
                self.remove_pid_file();
                self.purge_logs_in_release();
                return Ok(());
            }
            logutil::event(
                "process",
                &format!("{}: did not exit on SIGTERM; killing", self.name),
            );
        }
        let _ = self.child.start_kill();
        let res = match tokio::time::timeout(timeout, self.child.wait()).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(Error::Process(format!("wait after kill failed: {e}"))),
            Err(_) => {
                let _ = self.child.start_kill();
                let _ = self.child.wait().await;
                Ok(())
            }
        };
        self.remove_pid_file();
        self.purge_logs_in_release();
        res
    }

    /// Release builds do not retain child logs after a clean stop (C13);
    /// debug builds keep them for development.
    fn purge_logs_in_release(&self) {
        if !cfg!(debug_assertions) {
            for path in &self.log_paths {
                let _ = fs::remove_file(path);
                let mut rotated = path.as_os_str().to_os_string();
                rotated.push(".1");
                let _ = fs::remove_file(PathBuf::from(rotated));
            }
        }
    }

    /// Borrow the spawn configuration (binary path, args).
    pub fn config(&self) -> &ProcessConfig {
        &self.config
    }

    fn remove_pid_file(&self) {
        if let Some(pid) = self.registered_pid {
            unregister_managed_child(pid);
        }
        if let Some(pf) = &self.config.pid_file {
            let _ = fs::remove_file(pf);
        }
    }
}

impl Drop for ManagedProcess {
    fn drop(&mut self) {
        // `kill_on_drop` terminates the child; also drop the PID file so the next
        // session does not see a stale entry.
        let _ = self.child.start_kill();
        self.remove_pid_file();
        if let Some(pid) = self.registered_pid {
            unregister_managed_child(pid);
        }
        // Closing the job handle kills the whole tree (KILL_ON_JOB_CLOSE),
        // including Python grandchildren, even if this process is exiting.
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            close_job_handle(job);
        }
    }
}

/// File name only, for error messages that may reach the UI/logs (C16).
pub fn binary_display_name(binary: &Path) -> String {
    binary
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "backend program".into())
}

/// What happened to a leftover PID file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaleOutcome {
    NoFile,
    /// File content was not a PID.
    RemovedInvalid,
    /// PID no longer exists.
    RemovedDead,
    /// PID exists but belongs to a different program (PID reuse): left running.
    RemovedMismatch,
    /// An orphan of the same program from a crashed session was terminated.
    Killed,
    /// Platform cannot verify identity; the file was removed, nothing killed.
    RemovedUnverified,
}

/// Handle a PID file left behind by a previous session.
///
/// Only terminates a process whose name matches `binary` (an orphan of the
/// previous run). A PID that now belongs to anything else is never touched.
pub fn reap_stale_pid(pid_file: &Path, binary: &Path) -> StaleOutcome {
    let Ok(raw) = fs::read_to_string(pid_file) else {
        return StaleOutcome::NoFile;
    };
    let Ok(pid) = raw.trim().parse::<u32>() else {
        let _ = fs::remove_file(pid_file);
        return StaleOutcome::RemovedInvalid;
    };
    let outcome = reap_pid(pid, binary);
    // If identity could not be verified, keep the file: deleting it would
    // hide a possible orphan from the next launch's port/identity checks.
    if outcome != StaleOutcome::RemovedUnverified {
        let _ = fs::remove_file(pid_file);
    }
    outcome
}

#[cfg(target_os = "linux")]
fn reap_pid(pid: u32, binary: &Path) -> StaleOutcome {
    if !linux_pid_alive(pid) {
        return StaleOutcome::RemovedDead;
    }
    let expected = binary
        .file_name()
        .map(|n| n.to_string_lossy().chars().take(15).collect::<String>())
        .unwrap_or_default();
    let comm = fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if expected.is_empty() || comm != expected {
        return StaleOutcome::RemovedMismatch;
    }
    send_signal(pid, "TERM");
    for _ in 0..20 {
        if !linux_pid_alive(pid) {
            return StaleOutcome::Killed;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    send_signal(pid, "KILL");
    for _ in 0..20 {
        if !linux_pid_alive(pid) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    StaleOutcome::Killed
}

/// Windows: identity-verify by executable path, then terminate the tree.
/// A PID whose executable cannot be read or does not match is never touched.
#[cfg(windows)]
fn reap_pid(pid: u32, binary: &Path) -> StaleOutcome {
    if !pid_alive(pid) {
        return StaleOutcome::RemovedDead;
    }
    let Some(exe) = process_exe_path(pid) else {
        return StaleOutcome::RemovedUnverified;
    };
    let same = exe.to_string_lossy().eq_ignore_ascii_case(&binary.to_string_lossy())
        || (binary.is_absolute()
            && std::fs::canonicalize(&exe).ok() == std::fs::canonicalize(binary).ok()
            && std::fs::canonicalize(binary).is_ok());
    if !same {
        return StaleOutcome::RemovedMismatch;
    }
    terminate_pid(pid);
    for _ in 0..30 {
        if !pid_alive(pid) {
            return StaleOutcome::Killed;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    kill_pid(pid);
    StaleOutcome::Killed
}

#[cfg(not(any(target_os = "linux", windows)))]
fn reap_pid(_pid: u32, _binary: &Path) -> StaleOutcome {
    StaleOutcome::RemovedUnverified
}

/// Alive and not a zombie.
#[cfg(target_os = "linux")]
pub fn linux_pid_alive(pid: u32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .and_then(|rest| rest.trim_start().chars().next())
            .map(|state| state != 'Z' && state != 'X')
            .unwrap_or(false),
        Err(_) => false,
    }
}

/// Send a signal by name via the system `kill` (keeps this crate `unsafe`-free).
#[cfg(unix)]
fn send_signal(pid: u32, signal: &str) -> bool {
    // Absolute path only: never resolve helpers through PATH/CWD (C7).
    let kill = ["/bin/kill", "/usr/bin/kill"]
        .iter()
        .map(Path::new)
        .find(|p| p.is_file());
    let Some(kill) = kill else { return false };
    std::process::Command::new(kill)
        .arg(format!("-{signal}"))
        .arg(pid.to_string())
        .env_clear()
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Rename `path` to `path.1` when it is larger than `max_bytes`.
pub fn rotate_if_large(path: &Path, max_bytes: u64) {
    // Never follow a pre-planted symlink/junction at a log path (C13):
    // remove the link itself so the writer creates a fresh private file.
    if fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        let _ = fs::remove_file(path);
        return;
    }
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > max_bytes {
            let mut rotated = path.as_os_str().to_os_string();
            rotated.push(".1");
            let _ = fs::rename(path, PathBuf::from(rotated));
        }
    }
}

/// True only for the exact loopback IP literals this app uses. Hostnames
/// (including `localhost`) are rejected: hosts-file/DNS ambiguity must never
/// decide where secrets go (audit C5/C15).
pub fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "::1")
}

fn loopback_socket_addr(host: &str, port: u16) -> Option<SocketAddr> {
    if !is_loopback_host(host) || port == 0 {
        return None;
    }
    let ip: IpAddr = host.parse().ok()?;
    Some(SocketAddr::new(ip, port))
}

/// True if something accepts TCP connections on loopback `host:port`.
/// An unparseable or non-loopback host is `false`, never silently remapped
/// to 127.0.0.1 (that masked misconfiguration, audit C15). NOTE: a bare TCP
/// connect proves nothing about *what* is listening; identity checks are
/// [`socks5_handshake_ok`] / [`listener_ownership`] / daemon health probes.
pub fn tcp_port_open(host: &str, port: u16) -> bool {
    let Some(addr) = loopback_socket_addr(host, port) else {
        return false;
    };
    TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok()
}

/// A currently-free loopback TCP port (bind :0, read it back, release).
/// Callers must still identity-check the listener after spawning: another
/// process can race in between release and the child's bind.
pub fn free_loopback_port() -> Option<u16> {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .ok()
        .and_then(|l| l.local_addr().ok())
        .map(|a| a.port())
}

/// Real SOCKS5 greeting handshake (audit C2): offers no-auth and requires
/// the peer to answer as a SOCKS5 server selecting it. A dummy TCP listener,
/// an HTTP proxy, or a clearnet forwarder that does not speak SOCKS5 fails.
/// This proves protocol, not Tor identity on its own — managed Tor is
/// additionally verified through its cookie-authenticated control port.
pub fn socks5_handshake_ok(host: &str, port: u16) -> bool {
    let Some(addr) = loopback_socket_addr(host, port) else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    if stream.write_all(&[0x05, 0x01, 0x00]).is_err() {
        return false;
    }
    let mut reply = [0u8; 2];
    stream.read_exact(&mut reply).is_ok() && reply == [0x05, 0x00]
}

/// Who owns the loopback listener on `port`, relative to `expected_pid`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenerOwnership {
    /// The listener is the process we spawned.
    Owned,
    /// A different process holds the port: never send it anything.
    Foreign,
    /// The platform cannot tell us (or the port is closed). Callers may only
    /// proceed when the port was verified free before spawn and the child is
    /// alive; the residual race must be documented, not assumed away.
    Unknown,
}

pub fn listener_ownership(port: u16, expected_pid: Option<u32>) -> ListenerOwnership {
    match (tcp_listener_pid(port), expected_pid) {
        (Some(listener), Some(expected)) if listener == expected => ListenerOwnership::Owned,
        (Some(_), _) => ListenerOwnership::Foreign,
        (None, _) => ListenerOwnership::Unknown,
    }
}

/// Parse and validate a daemon base/health URL: scheme http/https, host
/// exactly `127.0.0.1` or `::1`, no userinfo, explicit port, no query or
/// fragment. Prefix checks accepted `127.0.0.1.evil.example` and
/// `127.0.0.1@evil.example` (audit C5); this cannot.
pub fn validate_loopback_url(raw: &str) -> Result<url::Url> {
    let parsed = url::Url::parse(raw.trim())
        .map_err(|_| Error::Config("daemon URL is not a valid URL".into()))?;
    let host_ok = match parsed.host() {
        Some(url::Host::Ipv4(ip)) => ip == std::net::Ipv4Addr::LOCALHOST,
        Some(url::Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
        _ => false,
    };
    if !matches!(parsed.scheme(), "http" | "https")
        || !host_ok
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_none()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(Error::Config(
            "daemon URL must be http(s) on exact loopback IP with an explicit port".into(),
        ));
    }
    Ok(parsed)
}

/// True if `binary` is an explicit path to an existing file. A bare name is
/// never resolved through `PATH` or the current directory (audit C7): the
/// resolver in `runtime_paths` must produce a real path first.
pub fn binary_available(binary: &Path) -> bool {
    if binary.as_os_str().is_empty() {
        return false;
    }
    let has_parent = binary
        .parent()
        .map(|p| !p.as_os_str().is_empty())
        .unwrap_or(false);
    if !binary.is_absolute() && !has_parent {
        return false;
    }
    binary.is_file()
}

// ---------------------------------------------------------------------------
// Child environment scrubbing (audit C6)
// ---------------------------------------------------------------------------

/// Parent variables a child may inherit: OS plumbing only, no proxies, no
/// language-runtime injection hooks, no application config, no secrets.
const ENV_ALLOWLIST: &[&str] = &[
    "SystemRoot",
    "WINDIR",
    "SystemDrive",
    "TEMP",
    "TMP",
    // Home/profile folders (LOCALAPPDATA, APPDATA, USERPROFILE, HOME)
    // are deliberately not inherited: every child receives its data and
    // runtime locations explicitly, and profile paths reveal the OS
    // account name.
    "LANG",
    "LC_ALL",
    "TZ",
];

/// Explicit variables that are still dropped: they redirect traffic or
/// inject code into Python children. `TOR_PROXY` (the managed endpoint we
/// set ourselves) is the one proxy-shaped exception.
fn env_key_forbidden(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    if upper == "TOR_PROXY" {
        return false;
    }
    upper.ends_with("_PROXY")
        || upper == "PYTHONPATH"
        || upper == "PYTHONSTARTUP"
        || upper == "PYTHONUSERBASE"
        || upper == "PYTHONEXECUTABLE"
        || upper == "LD_PRELOAD"
        || upper == "LD_LIBRARY_PATH"
        || upper == "DYLD_INSERT_LIBRARIES"
        || upper == "DYLD_LIBRARY_PATH"
        || upper == "NEUTRINO_NO_AUTH"
        || upper == "NEUTRINO_NO_CLEARNET_BOOTSTRAP"
        || upper == "JMWALLETD_NO_TLS"
}

/// Reduced `PATH` for children: system directories only, never the parent's
/// `PATH` (which may start with a user-writable directory).
pub fn system_path_env() -> String {
    if cfg!(windows) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        format!("{root}\\System32;{root};{root}\\System32\\Wbem")
    } else {
        "/usr/bin:/bin".into()
    }
}

/// Build a child's complete environment: allowlisted parent variables, a
/// reduced `PATH`, Python hardening flags, loopback `NO_PROXY`, then the
/// explicit per-child variables (minus forbidden keys). An explicit `PATH`
/// is filtered to absolute entries so a relative/CWD entry cannot smuggle
/// a planted helper binary in.
pub fn sanitized_child_env(explicit: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let push = |k: &str, v: String, out: &mut Vec<(String, String)>| {
        if let Some(slot) = out.iter_mut().find(|(ek, _)| ek.eq_ignore_ascii_case(k)) {
            slot.1 = v;
        } else {
            out.push((k.to_string(), v));
        }
    };
    for key in ENV_ALLOWLIST {
        if let Ok(value) = std::env::var(key) {
            if !value.is_empty() {
                push(key, value, &mut out);
            }
        }
    }
    push("PATH", system_path_env(), &mut out);
    push("NO_PROXY", "127.0.0.1,::1,localhost".into(), &mut out);
    push("no_proxy", "127.0.0.1,::1,localhost".into(), &mut out);
    // Embeddable-Python children must not load user-site or .pth injections.
    push("PYTHONNOUSERSITE", "1".into(), &mut out);
    push("PYTHONDONTWRITEBYTECODE", "1".into(), &mut out);
    for (key, value) in explicit {
        if env_key_forbidden(key) {
            continue;
        }
        if key.eq_ignore_ascii_case("PATH") {
            let kept: Vec<PathBuf> = std::env::split_paths(value)
                .filter(|p| p.is_absolute())
                .collect();
            if kept.is_empty() {
                continue;
            }
            if let Ok(joined) = std::env::join_paths(&kept) {
                push("PATH", joined.to_string_lossy().into_owned(), &mut out);
            }
            continue;
        }
        push(key, value.clone(), &mut out);
    }
    out
}

// ---------------------------------------------------------------------------
// Private files/directories (audit C13)
// ---------------------------------------------------------------------------

/// Create `path` (and parents) as an owner-only directory, refusing to
/// follow a pre-planted symlink/junction at the final component.
pub fn ensure_private_dir(path: &Path) -> std::io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "refusing symlinked data directory",
            ));
        }
        if meta.is_dir() {
            restrict_permissions(path, true);
            return Ok(());
        }
    }
    fs::create_dir_all(path)?;
    if fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "refusing symlinked data directory",
        ));
    }
    restrict_permissions(path, true);
    Ok(())
}

/// Write `contents` to `path` owner-only, refusing a symlinked target.
pub fn write_private_file(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    if fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "refusing symlinked file",
        ));
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            ensure_private_dir(parent)?;
        }
    }
    let mut opts = OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(contents)?;
    file.sync_all()?;
    restrict_permissions(path, false);
    Ok(())
}

/// Owner-only permissions: mode bits on Unix; on Windows an `icacls` ACL
/// reset to the current user (best effort — the binary is invoked by
/// absolute System32 path with a scrubbed environment that keeps
/// `SystemRoot`/`WINDIR`).
/// Apply owner-only file permissions (mode 0600 on Unix; owner-only NTFS ACL on Windows).
pub(crate) fn restrict_file_permissions(path: &Path) {
    restrict_permissions(path, false);
}

fn restrict_permissions(path: &Path, is_dir: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if is_dir { 0o700 } else { 0o600 };
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
    }
    #[cfg(windows)]
    {
        windows_restrict_acl(path, is_dir);
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, is_dir);
    }
}

#[cfg(windows)]
fn windows_system_command(cmd: &mut std::process::Command) -> &mut std::process::Command {
    // Keep the environment scrubbed, but Windows PowerShell cannot start
    // without SystemRoot. Preserve only the Windows system directory settings.
    cmd.env_clear();
    for key in ["SystemRoot", "WINDIR"] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    apply_no_window(cmd)
}

#[cfg(windows)]
fn windows_system32_tool(name: &str) -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot")?;
    let path = PathBuf::from(root).join("System32").join(name);
    path.is_file().then_some(path)
}

#[cfg(windows)]
fn windows_powershell() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot")?;
    let path = PathBuf::from(root)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    path.is_file().then_some(path)
}

/// SID of the current process token user, as *S-1-..., read from
/// whoami /user (absolute System32 path, scrubbed environment). Returns
/// None when it cannot be determined, so no ACL change is attempted.
#[cfg(windows)]
fn windows_current_user_sid() -> Option<String> {
    let root = std::env::var_os("SystemRoot")?;
    let whoami = PathBuf::from(root).join("System32").join("whoami.exe");
    if !whoami.is_file() {
        return None;
    }
    let mut cmd = std::process::Command::new(whoami);
    cmd.args(["/user", "/fo", "csv", "/nh"])
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    for key in ["SystemRoot", "WINDIR"] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    apply_no_window(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse_whoami_sid(&String::from_utf8_lossy(&out.stdout))
}

/// Parse the SID from the CSV output of whoami /user /fo csv /nh.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_whoami_sid(text: &str) -> Option<String> {
    let line = text.lines().find(|l| !l.trim().is_empty())?;
    let last = line.rsplit(',').next()?.trim().trim_matches('"').trim();
    let rest = last.strip_prefix("S-1-")?;
    if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_digit() || c == '-') {
        return None;
    }
    Some(format!("*{last}"))
}

/// Grant arguments for `icacls`: the current user (plus SYSTEM). The
/// `(OI)(CI)` inheritance flags are only valid on directories; on a file
/// icacls rejects them, so files get plain `:F`.
#[cfg(windows)]
fn windows_acl_grants(is_dir: bool) -> Option<(String, String)> {
    // The principal comes from the process token SID, never from the
    // USERNAME/USERDOMAIN environment variables, which a launcher can set
    // to another local account.
    let principal = windows_current_user_sid()?;
    let perm = if is_dir { "(OI)(CI)F" } else { "F" };
    Some((
        format!("{principal}:{perm}"),
        format!("*S-1-5-18:{perm}"),
    ))
}

#[cfg(windows)]
fn windows_icacls(icacls: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(icacls);
    // Scrub the environment, but keep SystemRoot/WINDIR: icacls and the
    // Win32 account-lookup APIs it uses rely on them.
    cmd.env_clear();
    for key in ["SystemRoot", "WINDIR"] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    apply_no_window(&mut cmd);
    cmd
}

#[cfg(windows)]
fn windows_restrict_acl(path: &Path, is_dir: bool) {
    let Some(icacls) = windows_system32_tool("icacls.exe") else {
        return;
    };
    let Some((grant, system)) = windows_acl_grants(is_dir) else {
        return;
    };
    // Safety order: add the explicit grants FIRST and only remove
    // inherited ACEs if that succeeded, so a failed grant can never
    // leave the object with an empty protected DACL (`D:PAI`).
    let granted = windows_icacls(&icacls)
        .arg(path)
        .args(["/grant:r", &grant, &system])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !granted {
        return;
    }
    let _ = windows_icacls(&icacls)
        .arg(path)
        .arg("/inheritance:r")
        .status();
}

/// Drain a child's piped stdout/stderr into `path`, redacting every line
/// and stopping writes at [`MAX_LOG_BYTES`] (draining continues so the
/// child never blocks on a full pipe).
fn spawn_log_writer<R>(mut reader: R, path: PathBuf)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        if fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            let _ = fs::remove_file(&path);
        }
        let mut opts = OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let Ok(mut file) = opts.open(&path) else {
            return;
        };
        restrict_permissions(&path, false);
        let mut written: u64 = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mut pending: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match reader.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    pending.extend_from_slice(&chunk[..n]);
                    // Flush complete lines; cap a single line so a child
                    // printing one endless line cannot grow memory.
                    while let Some(pos) = pending.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = pending.drain(..=pos).collect();
                        written = write_redacted_line(&mut file, &line, written);
                    }
                    if pending.len() > 64 * 1024 {
                        let line: Vec<u8> = pending.drain(..).collect();
                        written = write_redacted_line(&mut file, &line, written);
                    }
                }
            }
        }
        if !pending.is_empty() {
            let _ = write_redacted_line(&mut file, &pending, written);
        }
    });
}

fn write_redacted_line(file: &mut fs::File, raw: &[u8], written: u64) -> u64 {
    if written >= MAX_LOG_BYTES {
        return written;
    }
    let text = String::from_utf8_lossy(raw);
    let line = format!("{}\n", logutil::scrub_for_log(text.trim_end()));
    let bytes = line.as_bytes();
    let room = (MAX_LOG_BYTES - written) as usize;
    let take = bytes.len().min(room);
    let _ = file.write_all(&bytes[..take]);
    written + take as u64
}

// ---------------------------------------------------------------------------
// Windows Job Object (audit C12)
// ---------------------------------------------------------------------------

/// Assign the child to a new Job Object with `KILL_ON_JOB_CLOSE` so the
/// whole tree dies when this process exits or the handle is dropped.
/// Returns the job handle to keep alive for the child's lifetime.
/// Best effort: failure leaves `kill_on_drop` as the only guarantee, which
/// the caller logs via the returned `None` in status paths.
#[cfg(windows)]
#[allow(unsafe_code)] // Windows Job Object FFI; see crate-level `deny(unsafe_code)`.
fn assign_to_kill_on_close_job(child: &Child) -> Option<isize> {
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(
            attrs: *mut std::ffi::c_void,
            name: *const u16,
        ) -> *mut std::ffi::c_void;
        fn SetInformationJobObject(
            job: *mut std::ffi::c_void,
            class: i32,
            info: *mut std::ffi::c_void,
            len: u32,
        ) -> i32;
        fn AssignProcessToJobObject(
            job: *mut std::ffi::c_void,
            process: *mut std::ffi::c_void,
        ) -> i32;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    }
    // JOBOBJECT_EXTENDED_LIMIT_INFORMATION is 144 bytes on 64-bit Windows;
    // LimitFlags (DWORD) sits at offset 16 in the basic-limit block.
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    unsafe {
        let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let mut info = [0u8; 144];
        info[16..20].copy_from_slice(&JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE.to_ne_bytes());
        let configured = SetInformationJobObject(
            job,
            JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
            info.as_mut_ptr() as *mut std::ffi::c_void,
            info.len() as u32,
        );
        let assigned = if configured != 0 {
            // `tokio::process::Child::raw_handle` is `None` once the child has
            // been reaped; treat that as a failed assignment.
            match child.raw_handle() {
                Some(raw) => AssignProcessToJobObject(job, raw as *mut std::ffi::c_void),
                None => 0,
            }
        } else {
            0
        };
        if assigned == 0 {
            CloseHandle(job);
            return None;
        }
        Some(job as isize)
    }
}

#[cfg(windows)]
#[allow(unsafe_code)] // Windows Job Object FFI; see crate-level `deny(unsafe_code)`.
fn close_job_handle(job: isize) {
    #[link(name = "kernel32")]
    extern "system" {
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    }
    unsafe {
        CloseHandle(job as *mut std::ffi::c_void);
    }
}

/// Poll `check` until it returns true or `timeout` elapses.
pub async fn wait_until<F, Fut>(timeout: Duration, interval: Duration, mut check: F) -> Result<()>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let start = tokio::time::Instant::now();
    loop {
        if check().await {
            return Ok(());
        }
        if start.elapsed() > timeout {
            return Err(Error::Process("timed out waiting for readiness".into()));
        }
        tokio::time::sleep(interval).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn no_console_window_flag_matches_win32_create_no_window() {
        // backends must not pop console windows on Windows.
        assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
        let mut cmd = Command::new("true");
        apply_no_console_window(&mut cmd); // compiles on every target
    }

    #[test]
    fn missing_binary_detected() {
        assert!(!binary_available(Path::new(
            "/nonexistent/privacy-wallet-binary-xyz"
        )));
    }

    #[tokio::test]
    async fn spawn_missing_binary_errors() {
        let cfg = ProcessConfig::simple(PathBuf::from("/nonexistent/privacy-wallet-binary-xyz"), vec![]);
        let err = ManagedProcess::spawn("test", cfg)
            .await
            .err()
            .expect("should fail");
        match err {
            Error::BinaryNotFound(_) => {}
            other => panic!("unexpected {other}"),
        }
    }

    #[test]
    fn debug_hides_env_values_and_args() {
        let cfg = ProcessConfig {
            binary: PathBuf::from("/opt/x/neutrinod"),
            args: vec!["--auth=SECRET-ARG".into()],
            workdir: None,
            env: vec![("TOR_PROXY".into(), "SECRET-ENV-VALUE".into())],
            log_dir: None,
            pid_file: None,
        };
        let shown = format!("{cfg:?}");
        assert!(!shown.contains("SECRET-ENV-VALUE"));
        assert!(!shown.contains("SECRET-ARG"));
        assert!(!shown.contains("/opt/x"), "no full paths in debug output");
        assert!(shown.contains("TOR_PROXY"));
        assert!(shown.contains("neutrinod"));
    }

    #[test]
    fn log_rotation_caps_size() {
        let dir = TempDir::new().unwrap();
        let log = dir.path().join("a.stdout.log");
        fs::write(&log, vec![b'x'; 100]).unwrap();
        rotate_if_large(&log, 1000);
        assert!(log.exists(), "small log untouched");
        fs::write(&log, vec![b'x'; 2000]).unwrap();
        rotate_if_large(&log, 1000);
        assert!(!log.exists());
        assert!(dir.path().join("a.stdout.log.1").exists());
        rotate_if_large(&dir.path().join("missing.log"), 1); // must not panic
    }

    #[test]
    fn stale_pid_file_invalid_and_missing() {
        let dir = TempDir::new().unwrap();
        let pf = dir.path().join("x.pid");
        assert_eq!(reap_stale_pid(&pf, Path::new("tor")), StaleOutcome::NoFile);
        fs::write(&pf, "not-a-pid").unwrap();
        assert_eq!(reap_stale_pid(&pf, Path::new("tor")), StaleOutcome::RemovedInvalid);
        assert!(!pf.exists());
    }

    #[test]
    fn bare_binary_name_is_never_resolved_via_path() {
        // C7: even a program that exists on PATH must not be spawnable by
        // bare name; the resolver must hand us an explicit path.
        assert!(!binary_available(Path::new("sleep")));
        assert!(!binary_available(Path::new("tor")));
        assert!(!binary_available(Path::new("")));
    }

    #[test]
    fn child_env_is_scrubbed_allowlist() {
        // C6: proxy + Python injection + nested-config vars never reach a
        // child, even when passed explicitly; TOR_PROXY (ours) survives.
        std::env::set_var("HTTPS_PROXY", "http://127.0.0.1:9999");
        std::env::set_var("PYTHONPATH", "/tmp/evil");
        let env = sanitized_child_env(&[
            ("TOR_PROXY".into(), "127.0.0.1:9050".into()),
            ("ALL_PROXY".into(), "socks5h://127.0.0.1:9999".into()),
            ("PYTHONPATH".into(), "/tmp/evil".into()),
            ("PYTHONHOME".into(), "/opt/python".into()),
            ("JOINMARKET_DATA_DIR".into(), "/data/jm".into()),
            ("PATH".into(), "relative/bin:/usr/bin".into()),
        ]);
        std::env::remove_var("HTTPS_PROXY");
        std::env::remove_var("PYTHONPATH");
        let get = |k: &str| env.iter().find(|(ek, _)| ek == k).map(|(_, v)| v.as_str());
        assert_eq!(get("TOR_PROXY"), Some("127.0.0.1:9050"));
        assert_eq!(get("PYTHONHOME"), Some("/opt/python"));
        assert_eq!(get("JOINMARKET_DATA_DIR"), Some("/data/jm"));
        assert!(get("ALL_PROXY").is_none());
        assert!(get("HTTPS_PROXY").is_none());
        assert!(get("PYTHONPATH").is_none());
        assert_eq!(get("PYTHONNOUSERSITE"), Some("1"));
        let path = get("PATH").unwrap();
        assert!(!path.contains("relative"), "relative PATH entry kept: {path}");
        assert!(path.contains("/usr/bin") || cfg!(windows));
    }

    #[test]
    fn loopback_url_validation_is_exact() {
        // C5: prefix-lookalikes and userinfo tricks must be rejected.
        for bad in [
            "http://127.0.0.1.evil.example:8334",
            "http://127.0.0.1@evil.example:8334",
            "http://localhost.evil.example:8334",
            "http://localhost:8334",
            "https://example.com:8334",
            "http://127.0.0.1",
            "http://user:pass@127.0.0.1:8334",
            "http://0.0.0.0:8334",
            "ftp://127.0.0.1:8334",
            "http://127.0.0.1:8334/?x=1",
        ] {
            assert!(validate_loopback_url(bad).is_err(), "accepted {bad}");
        }
        for good in [
            "http://127.0.0.1:8334",
            "https://127.0.0.1:28183",
            "http://[::1]:8000",
            "https://127.0.0.1:8334/v1/status",
        ] {
            assert!(validate_loopback_url(good).is_ok(), "rejected {good}");
        }
    }

    #[test]
    fn tcp_probe_rejects_non_loopback_and_garbage_hosts() {
        assert!(!tcp_port_open("0.0.0.0", 9050));
        assert!(!tcp_port_open("localhost", 9050));
        assert!(!tcp_port_open("not a host", 9050));
        assert!(!tcp_port_open("127.0.0.1", 0));
    }

    #[test]
    fn socks5_handshake_rejects_dummy_listener() {
        use std::io::Read as _;
        // Dummy listener that accepts and sends HTTP-ish bytes (C2 squatter).
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut sock, _)) = listener.accept() {
                let mut buf = [0u8; 16];
                let _ = sock.read(&mut buf);
                let _ = sock.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
            }
        });
        assert!(!socks5_handshake_ok("127.0.0.1", port));
        // A peer that answers the SOCKS5 greeting correctly passes.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut sock, _)) = listener.accept() {
                let mut buf = [0u8; 3];
                let _ = sock.read_exact(&mut buf);
                assert_eq!(buf, [0x05, 0x01, 0x00]);
                let _ = sock.write_all(&[0x05, 0x00]);
            }
        });
        assert!(socks5_handshake_ok("127.0.0.1", port));
    }

    #[cfg(unix)]
    #[test]
    fn private_dir_and_file_reject_symlinks_and_restrict_modes() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new().unwrap();
        let real = dir.path().join("real");
        fs::create_dir_all(&real).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(ensure_private_dir(&link).is_err());
        let data = dir.path().join("data");
        ensure_private_dir(&data).unwrap();
        assert_eq!(fs::metadata(&data).unwrap().permissions().mode() & 0o777, 0o700);
        let file = data.join("config.toml");
        write_private_file(&file, b"x").unwrap();
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        let flink = data.join("evil.toml");
        std::os::unix::fs::symlink(&file, &flink).unwrap();
        assert!(write_private_file(&flink, b"y").is_err());
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use super::*;

        fn sleep_path() -> PathBuf {
            ["/usr/bin/sleep", "/bin/sleep"]
                .iter()
                .map(PathBuf::from)
                .find(|p| p.is_file())
                .expect("sleep binary")
        }

        fn spawn_sleep() -> std::process::Child {
            std::process::Command::new(sleep_path()).arg("60").spawn().unwrap()
        }

        #[test]
        fn stale_dead_pid_is_removed() {
            let dir = TempDir::new().unwrap();
            let pf = dir.path().join("d.pid");
            let mut child = spawn_sleep();
            let pid = child.id();
            child.kill().unwrap();
            child.wait().unwrap();
            fs::write(&pf, pid.to_string()).unwrap();
            assert_eq!(reap_stale_pid(&pf, Path::new("sleep")), StaleOutcome::RemovedDead);
            assert!(!pf.exists());
        }

        #[test]
        fn stale_orphan_of_same_program_is_terminated() {
            let dir = TempDir::new().unwrap();
            let pf = dir.path().join("o.pid");
            let mut child = spawn_sleep();
            fs::write(&pf, child.id().to_string()).unwrap();
            // Reap in a thread-free way: the child is ours, so wait for it afterwards.
            assert_eq!(
                reap_stale_pid(&pf, Path::new("/usr/bin/sleep")),
                StaleOutcome::Killed
            );
            assert!(!pf.exists());
            child.wait().unwrap();
        }

        #[test]
        fn stale_pid_of_other_program_is_left_alone() {
            let dir = TempDir::new().unwrap();
            let pf = dir.path().join("m.pid");
            let mut child = spawn_sleep();
            fs::write(&pf, child.id().to_string()).unwrap();
            // PID reuse scenario: the PID now belongs to `sleep`, we manage `tor`.
            assert_eq!(reap_stale_pid(&pf, Path::new("tor")), StaleOutcome::RemovedMismatch);
            assert!(linux_pid_alive(child.id()), "unrelated process must survive");
            assert!(!pf.exists());
            child.kill().unwrap();
            child.wait().unwrap();
        }

        #[tokio::test]
        async fn spawn_writes_and_stop_removes_pid_file_gracefully() {
            let dir = TempDir::new().unwrap();
            let pf = dir.path().join("p.pid");
            let mut cfg = ProcessConfig::simple(sleep_path(), vec!["60".into()]);
            cfg.pid_file = Some(pf.clone());
            let mut p = ManagedProcess::spawn("sleeper", cfg).await.unwrap();
            let pid = p.id().unwrap();
            assert_eq!(fs::read_to_string(&pf).unwrap(), pid.to_string());
            assert!(p.is_running().await);
            let t = std::time::Instant::now();
            p.stop(Duration::from_secs(5)).await.unwrap();
            assert!(t.elapsed() < Duration::from_secs(3), "SIGTERM is honoured promptly");
            assert!(!p.is_running().await);
            assert!(!pf.exists());
            assert!(!linux_pid_alive(pid));
        }

        #[tokio::test]
        async fn stop_escalates_to_kill_when_sigterm_is_ignored() {
            let dir = TempDir::new().unwrap();
            let script = dir.path().join("stubborn.sh");
            fs::write(&script, "#!/bin/sh\ntrap '' TERM\nexec sleep 60\n").unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            let mut p = ManagedProcess::spawn("stubborn", ProcessConfig::simple(script, vec![]))
                .await
                .unwrap();
            let pid = p.id().unwrap();
            tokio::time::sleep(Duration::from_millis(200)).await; // let exec happen
            p.stop(Duration::from_millis(400)).await.unwrap();
            assert!(!linux_pid_alive(pid));
        }

        #[tokio::test]
        async fn dropping_the_handle_kills_child_and_clears_pid_file() {
            let dir = TempDir::new().unwrap();
            let pf = dir.path().join("drop.pid");
            let mut cfg = ProcessConfig::simple(sleep_path(), vec!["60".into()]);
            cfg.pid_file = Some(pf.clone());
            let p = ManagedProcess::spawn("dropme", cfg).await.unwrap();
            let pid = p.id().unwrap();
            assert!(linux_pid_alive(pid));
            drop(p);
            assert!(!pf.exists());
            for _ in 0..40 {
                if !linux_pid_alive(pid) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert!(!linux_pid_alive(pid), "child must not outlive its handle");
        }

        #[tokio::test]
        async fn spawn_reaps_orphan_from_crashed_session() {
            let dir = TempDir::new().unwrap();
            let pf = dir.path().join("crash.pid");
            let mut orphan = spawn_sleep();
            fs::write(&pf, orphan.id().to_string()).unwrap();
            let mut cfg = ProcessConfig::simple(sleep_path(), vec!["60".into()]);
            cfg.pid_file = Some(pf.clone());
            let mut p = ManagedProcess::spawn("sleeper", cfg).await.unwrap();
            assert!(!linux_pid_alive(orphan.id()), "stale orphan terminated");
            assert_eq!(fs::read_to_string(&pf).unwrap(), p.id().unwrap().to_string());
            orphan.wait().unwrap();
            p.stop(Duration::from_secs(3)).await.unwrap();
        }
    }
}

// ---------------------------------------------------------------------------
// Who is listening on a local port?
// ---------------------------------------------------------------------------

/// PID of the process listening on `127.0.0.1:port` (or `[::1]:port`), when the
/// platform lets us find out without extra privileges. `None` means unknown.
pub fn tcp_listener_pid(port: u16) -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        linux_listener_pid(port)
    }
    #[cfg(windows)]
    {
        windows_listener_pid(port)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = port;
        None
    }
}

#[cfg(target_os = "linux")]
fn linux_listener_pid(port: u16) -> Option<u32> {
    let mut inodes = Vec::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(text) = fs::read_to_string(table) else {
            continue;
        };
        for line in text.lines().skip(1) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() < 10 || cols[3] != "0A" {
                continue;
            }
            let Some((addr, p)) = cols[1].rsplit_once(':') else {
                continue;
            };
            let Ok(p) = u16::from_str_radix(p, 16) else {
                continue;
            };
            if p != port {
                continue;
            }
            // Loopback listeners only (plus the IPv6 wildcard, which includes ::1).
            let loopback = addr == "0100007F"
                || addr == "00000000000000000000000001000000"
                || addr.chars().all(|c| c == '0');
            if loopback {
                inodes.push(cols[9].to_string());
            }
        }
    }
    if inodes.is_empty() {
        return None;
    }
    for entry in fs::read_dir("/proc").ok()?.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(fds) = fs::read_dir(entry.path().join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            if let Ok(target) = fs::read_link(fd.path()) {
                let t = target.to_string_lossy();
                if let Some(inode) = t.strip_prefix("socket:[").and_then(|s| s.strip_suffix(']')) {
                    if inodes.iter().any(|i| i == inode) {
                        return Some(pid);
                    }
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn windows_listener_pid(port: u16) -> Option<u32> {
    let netstat = windows_system32_tool("netstat.exe")?;
    let mut netstat_cmd = std::process::Command::new(netstat);
    let out = windows_system_command(&mut netstat_cmd)
        .args(["-ano", "-p", "tcp"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    parse_netstat_listener_pid(&String::from_utf8_lossy(&out.stdout), port)
}

/// Parse `netstat -ano -p tcp` output for the PID listening on loopback `port`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_netstat_listener_pid(text: &str, port: u16) -> Option<u32> {
    let suffix = format!(":{port}");
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        // TCP  127.0.0.1:8334  0.0.0.0:0  LISTENING  1128
        if cols.len() < 5 || !cols[0].eq_ignore_ascii_case("TCP") {
            continue;
        }
        if !cols[3].eq_ignore_ascii_case("LISTENING") {
            continue;
        }
        let local = cols[1];
        if !local.ends_with(&suffix) {
            continue;
        }
        let host = &local[..local.len() - suffix.len()];
        if !(host == "127.0.0.1" || host == "[::1]" || host == "0.0.0.0" || host == "[::]") {
            continue;
        }
        if let Ok(pid) = cols[4].parse::<u32>() {
            return Some(pid);
        }
    }
    None
}

/// Executable path of `pid`, when readable.
pub fn process_exe_path(pid: u32) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        fs::read_link(format!("/proc/{pid}/exe")).ok()
    }
    #[cfg(windows)]
    {
        let script = format!("(Get-Process -Id {pid} -ErrorAction Stop).Path");
        let powershell = windows_powershell()?;
        let mut powershell_cmd = std::process::Command::new(powershell);
        let out = windows_system_command(&mut powershell_cmd)
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() && !path.is_empty() {
            Some(PathBuf::from(path))
        } else {
            None
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = pid;
        None
    }
}

/// Command-line arguments of `pid`, when readable.
pub fn process_cmdline(pid: u32) -> Option<Vec<String>> {
    #[cfg(target_os = "linux")]
    {
        let raw = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        Some(
            raw.split(|b| *b == 0)
                .filter(|s| !s.is_empty())
                .map(|s| String::from_utf8_lossy(s).into_owned())
                .collect(),
        )
    }
    #[cfg(windows)]
    {
        let script = format!(
            "(Get-CimInstance Win32_Process -Filter \"ProcessId = {pid}\").CommandLine"
        );
        let powershell = windows_powershell()?;
        let mut powershell_cmd = std::process::Command::new(powershell);
        let out = windows_system_command(&mut powershell_cmd)
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() && !line.is_empty() {
            Some(split_windows_cmdline(&line))
        } else {
            None
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = pid;
        None
    }
}

/// Minimal Windows command-line splitter (double quotes group, no escapes).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn split_windows_cmdline(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// True when `pid` is still alive.
pub fn pid_alive(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        linux_pid_alive(pid)
    }
    #[cfg(windows)]
    {
        let script = format!(
            "if (Get-Process -Id {pid} -ErrorAction SilentlyContinue) {{ 'yes' }} else {{ 'no' }}"
        );
        let Some(powershell) = windows_powershell() else {
            return false;
        };
        let mut powershell_cmd = std::process::Command::new(powershell);
        windows_system_command(&mut powershell_cmd)
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "yes")
            .unwrap_or(false)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = pid;
        false
    }
}

/// Terminate a process by PID (SIGTERM, Unix). Callers must have verified it
/// is their own leftover process first.
pub fn terminate_pid(pid: u32) -> bool {
    #[cfg(unix)]
    {
        send_signal(pid, "TERM")
    }
    #[cfg(windows)]
    {
        let Some(taskkill) = windows_system32_tool("taskkill.exe") else {
            return false;
        };
        let mut taskkill_cmd = std::process::Command::new(taskkill);
        windows_system_command(&mut taskkill_cmd)
            .args(["/PID", &pid.to_string(), "/T"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        false
    }
}

/// Force-kill a process by PID.
pub fn kill_pid(pid: u32) -> bool {
    #[cfg(unix)]
    {
        send_signal(pid, "KILL")
    }
    #[cfg(windows)]
    {
        let Some(taskkill) = windows_system32_tool("taskkill.exe") else {
            return false;
        };
        let mut taskkill_cmd = std::process::Command::new(taskkill);
        windows_system_command(&mut taskkill_cmd)
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        false
    }
}

#[cfg(test)]
mod quit_registry_tests {
    use super::*;

    #[test]
    fn whoami_sid_parsing_accepts_only_sid_shapes() {
        assert_eq!(
            parse_whoami_sid("\"desktop\\\\alice\",\"S-1-5-21-1-2-3-1001\"\r\n").as_deref(),
            Some("*S-1-5-21-1-2-3-1001")
        );
        assert!(parse_whoami_sid("").is_none());
        assert!(parse_whoami_sid("\"desktop\\\\alice\",\"alice\"").is_none());
        assert!(parse_whoami_sid("\"x\",\"S-1-5-21-abc\"").is_none());
    }

    #[test]
    fn child_env_does_not_inherit_profile_paths() {
        let env = sanitized_child_env(&[]);
        for key in ["USERPROFILE", "HOME", "LOCALAPPDATA", "APPDATA"] {
            assert!(
                !env.iter().any(|(k, _)| k.eq_ignore_ascii_case(key)),
                "{key} must not be inherited by backend children"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn quit_fallback_force_kills_registered_children() {
        let proc = ManagedProcess::spawn(
            "quit-fallback-test",
            ProcessConfig {
                binary: PathBuf::from("/bin/sleep"),
                args: vec!["30".into()],
                workdir: None,
                env: vec![],
                log_dir: None,
                pid_file: None,
            },
        )
        .await
        .unwrap();
        let pid = proc.id().unwrap();
        assert!(managed_child_pids().contains(&pid));
        assert!(force_kill_managed_children() >= 1);
        let mut proc = proc;
        let started = std::time::Instant::now();
        while proc.is_running().await && started.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(!proc.is_running().await, "child must be killed by the quit fallback");
        assert!(!managed_child_pids().contains(&pid));
    }

}
