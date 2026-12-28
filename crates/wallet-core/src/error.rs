//! Error types for wallet-core. Messages must never include seed material or passwords.

use thiserror::Error;

/// Public error type for wallet-core operations.
#[derive(Debug, Error)]
pub enum Error {
    #[error("invalid mnemonic")]
    InvalidMnemonic,

    #[error("unsupported word count (use 12 or 24)")]
    UnsupportedWordCount,

    #[error("derivation failed")]
    Derivation,

    #[error("encryption failed")]
    Encryption,

    #[error("decryption failed (wrong password or corrupt wallet file)")]
    Decryption,

    #[error("wallet file I/O error")]
    Io(#[from] std::io::Error),

    #[error("wallet file format error")]
    Format,

    #[error("unsupported address type: {0}")]
    UnsupportedAddressType(String),

    #[error("mixdepth out of range")]
    MixdepthOutOfRange,

    /// Address / mixdepth hygiene rule violated. Safe for GUI display.
    #[error("hygiene: {0}")]
    Hygiene(String),

    /// Structured hygiene block (GUI can render code, severity, subjects).
    #[error("hygiene: {}", .0.message)]
    HygieneBlocked(Box<crate::hygiene::HygieneWarning>),

    /// Coin selection or Mix flow validation failed. Safe for GUI display.
    #[error("mix: {0}")]
    Mix(String),

    #[error("process error: {0}")]
    Process(String),

    #[error("process is not running")]
    ProcessNotRunning,

    #[error("process binary not found: {0}")]
    BinaryNotFound(String),

    /// Tor is required and SOCKS is unavailable — fail closed (no clearnet).
    #[error("Tor required but SOCKS is unavailable (fail-closed)")]
    TorRequired,

    /// A local port we need is already bound by something we did not start.
    #[error("local port {0} is already in use by another process (fail-closed)")]
    PortInUse(u16),

    #[error("backend unavailable: {0}")]
    BackendUnavailable(String),

    #[error("HTTP client error: {0}")]
    Http(String),

    #[error("JoinMarket daemon API error: {0}")]
    JmApi(String),

    #[error("invalid configuration: {0}")]
    Config(String),

    /// Wallet was created/recovered with a BIP-39 passphrase; unlocking
    /// without it would silently derive a different (empty) wallet.
    #[error("this wallet uses a BIP-39 passphrase — enter it to unlock")]
    PassphraseRequired,

    #[error("internal error")]
    Internal,
}

/// Convenient result alias.
pub type Result<T> = std::result::Result<T, Error>;
