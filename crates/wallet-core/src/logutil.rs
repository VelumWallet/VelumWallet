//! Structured process/event logging that never includes secrets.
//!
//! Defence in depth: every message passed to [`event`] / [`notice`] is run
//! through [`scrub_for_log`] first. Scrubbing is substring-based, not
//! token-shape-based: a secret wrapped in JSON, quotes, brackets or other
//! punctuation is still recognised and removed wherever it appears. Callers
//! must still not format secrets into messages on purpose; scrubbing is a
//! safety net, not a licence.

use std::sync::atomic::{AtomicBool, Ordering};

static VERBOSE: AtomicBool = AtomicBool::new(false);

/// Enable or disable verbose backend lifecycle logs for the current process.
pub fn set_verbose(enabled: bool) {
    VERBOSE.store(enabled, Ordering::Relaxed);
}

pub fn verbose() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

/// Emit a single-line lifecycle log. The message is scrubbed before printing.
pub fn event(component: &str, message: &str) {
    if verbose() {
        eprintln!("[velum:{}] {}", scrub_component(component), scrub_for_log(message));
    }
}

/// Always-on fail-closed / hygiene notice (scrubbed before printing).
pub fn notice(component: &str, message: &str) {
    eprintln!("[velum:{}] {}", scrub_component(component), scrub_for_log(message));
}

/// Redact a bearer token or similar for any accidental formatting.
pub fn redact_secret(value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }
    format!("<redacted len={}>", value.len())
}

fn scrub_component(component: &str) -> String {
    let cleaned: String = component
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(32)
        .collect();
    if cleaned.is_empty() {
        "backend".into()
    } else {
        cleaned
    }
}

/// Keys whose value must never survive scrubbing, wherever the assignment
/// appears (`key=value`, `key: value`, `"key":"value"`).
const SECRET_KEYS: &[&str] = &[
    "seedphrase", "seed_phrase", "seed_words", "seed", "mnemonic_words",
    "mnemonic", "recovery_phrase", "recovery-phrase", "words", "password",
    "passwd", "passphrase", "pass", "pwd", "private_key", "privatekey",
    "xprv", "refresh_token", "access_token", "auth_token", "api_key",
    "x-api-key", "token", "secret", "authorization", "auth", "bearer",
    "cookie", "wallet_name", "walletname", "wallet", "destination",
    "address", "txid", "utxo", "amount_sats", "amount_sat", "amount",
    "balance", "data_dir", "datadir", "path",
];

/// Assignment keys whose value is a word list / phrase: everything after
/// the separator is secret material, not just the first token
/// (`words=[...]`, `{"seed":["..."]}`, `seed: word word ...`).
const REST_VALUE_KEYS: &[&str] = &[
    "seedphrase", "seed_phrase", "seed_words", "seed", "mnemonic_words",
    "mnemonic", "recovery_phrase", "recovery-phrase", "words",
];

/// Words after which the remainder of the line is secret material.
const REDACT_REST_WORDS: &[&str] = &[
    "seedphrase", "seed_phrase", "seed phrase", "seed words", "seed",
    "mnemonic_words", "mnemonic words", "mnemonic", "recovery phrase",
    "recovery-phrase", "password", "passwd", "passphrase",
];

fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// Scrub a free-form string so it is safe for logs / UI notes / error text.
///
/// Substring-based: JSON- or punctuation-wrapped Bitcoin addresses, 64-hex
/// txids/hashes, `.onion` names, URLs, e-mail addresses, Unix/Windows/UNC/
/// relative filesystem paths, long hex/base64 blobs, and assignments with
/// secret-bearing keys are removed wherever they occur. Any line mentioning
/// a seed phrase, mnemonic or password is truncated at that word. Ordinary
/// words, small numbers and stable error codes pass through.
pub fn scrub_for_log(input: &str) -> String {
    // One log event is one line: daemon bodies must not forge extra lines.
    input.lines().map(scrub_line).collect::<Vec<_>>().join(" ")
}

/// Scrub daemon-supplied error text before GUI display, then bound length.
/// Same rules as [`scrub_for_log`]; safe for screenshots/support reports.
pub fn scrub_daemon_error_text(input: &str) -> String {
    // Fail closed for daemon error bodies that mention seed material: the
    // whole body is replaced, not just the remainder after the keyword, so
    // nothing around the phrase can reach the GUI or a log.
    let lower = input.to_ascii_lowercase();
    if lower.contains("seedphrase")
        || lower.contains("seed phrase")
        || lower.contains("seed_phrase")
        || lower.contains("mnemonic")
        || lower.contains("recovery phrase")
    {
        return "<redacted error body>".into();
    }
    scrub_for_log(input).chars().take(240).collect()
}

fn scrub_line(line: &str) -> String {
    let flat: String = line
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let lower = flat.to_ascii_lowercase();
    let mut cut = flat.len();
    for word in REDACT_REST_WORDS {
        let mut from = 0usize;
        while let Some(pos) = lower[from..].find(word) {
            let start = from + pos;
            let end = start + word.len();
            let before_ok = start == 0 || !is_word_char(lower.as_bytes()[start - 1]);
            let after_ok = end >= lower.len() || !is_word_char(lower.as_bytes()[end]);
            if before_ok && after_ok {
                cut = cut.min(start);
                break;
            }
            from = start + 1;
        }
    }
    let (head, truncated) = if cut < flat.len() {
        (&flat[..cut], true)
    } else {
        (flat.as_str(), false)
    };
    let mut scrubbed = scrub_substrings(head);
    if truncated {
        if !scrubbed.is_empty() && !scrubbed.ends_with(' ') {
            scrubbed.push(' ');
        }
        scrubbed.push_str("<redacted>");
    }
    scrubbed.trim_end().to_string()
}

/// Secret assignment starting at `i`, if any. Returns
/// `(key_end, value_end)` byte offsets.
fn secret_assignment_at(bytes: &[u8], lower: &[u8], i: usize) -> Option<(usize, usize)> {
    if i > 0 && is_word_char(bytes[i - 1]) {
        return None;
    }
    let key_start = if matches!(bytes[i], b'"' | b'\'') { i + 1 } else { i };
    for key in SECRET_KEYS {
        let kb = key.as_bytes();
        if lower.len() < key_start + kb.len() || &lower[key_start..key_start + kb.len()] != kb {
            continue;
        }
        let mut j = key_start + kb.len();
        if j < bytes.len() && matches!(bytes[j], b'"' | b'\'') {
            j += 1;
        }
        while j < bytes.len() && bytes[j] == b' ' {
            j += 1;
        }
        if j >= bytes.len() || !matches!(bytes[j], b'=' | b':') {
            continue;
        }
        j += 1;
        while j < bytes.len() && bytes[j] == b' ' {
            j += 1;
        }
        if j >= bytes.len() {
            return Some((key_start + kb.len(), j));
        }
        // Word-list values (`seed: w w w`, `words=[...]`,
        // `{"seed":[...]}`) consume the rest of the line: the first
        // token alone is not the whole secret.
        if REST_VALUE_KEYS.contains(key) {
            return Some((key_start + kb.len(), bytes.len()));
        }
        let mut value_end = if matches!(bytes[j], b'"' | b'\'') {
            let quote = bytes[j];
            let mut k = j + 1;
            while k < bytes.len() && bytes[k] != quote {
                k += 1;
            }
            (k + 1).min(bytes.len())
        } else if matches!(bytes[j], b'[' | b'{') {
            // Bracketed/braced value: consume through the matching
            // close, honouring quoted strings inside.
            let (open, close) = if bytes[j] == b'[' {
                (b'[', b']')
            } else {
                (b'{', b'}')
            };
            let mut depth = 0usize;
            let mut k = j;
            let mut quote: Option<u8> = None;
            while k < bytes.len() {
                match quote {
                    Some(q) => {
                        if bytes[k] == q {
                            quote = None;
                        }
                    }
                    None if matches!(bytes[k], b'"' | b'\'') => quote = Some(bytes[k]),
                    None if bytes[k] == open => depth += 1,
                    None if bytes[k] == close => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            k += 1;
                            break;
                        }
                    }
                    None => {}
                }
                k += 1;
            }
            k
        } else {
            let mut k = j;
            while k < bytes.len()
                && !bytes[k].is_ascii_whitespace()
                && !matches!(bytes[k], b',' | b'}' | b']' | b')' | b';')
            {
                k += 1;
            }
            k
        };
        // `Authorization: Bearer <token>` / `auth: Basic <token>`: the
        // scheme word is not the secret; consume the token after it.
        let scheme = std::str::from_utf8(&lower[j..value_end])
            .unwrap_or("")
            .trim_matches(|c| c == '"' || c == '\'');
        if matches!(scheme, "bearer" | "basic") {
            let mut k = value_end;
            while k < bytes.len() && bytes[k] == b' ' {
                k += 1;
            }
            while k < bytes.len()
                && !bytes[k].is_ascii_whitespace()
                && !matches!(bytes[k], b',' | b'}' | b']' | b')' | b';' | b'"' | b'\'')
            {
                k += 1;
            }
            value_end = k;
        }
        return Some((key_start + kb.len(), value_end));
    }
    None
}

/// Bare auth header without `=`/`:` (`Authorization Bearer <token>`,
/// `Bearer <token>`). Returns `(prefix_end, value_end)`: the caller keeps
/// the prefix and redacts through `value_end`.
fn bare_auth_at(bytes: &[u8], lower: &[u8], i: usize) -> Option<(usize, usize)> {
    if i > 0 && is_word_char(bytes[i - 1]) {
        return None;
    }
    let rest = &lower[i..];
    let mut j = i;
    let mut has_authorization = false;
    if rest.starts_with(b"authorization") {
        has_authorization = true;
        j += "authorization".len();
        if j < bytes.len() && is_word_char(bytes[j]) {
            return None;
        }
        while j < bytes.len() && matches!(bytes[j], b' ' | b':') {
            j += 1;
        }
    }
    let scheme_len = if lower[j..].starts_with(b"bearer") {
        6
    } else if has_authorization && lower[j..].starts_with(b"basic") {
        5
    } else {
        return None;
    };
    let after_scheme = j + scheme_len;
    if after_scheme < bytes.len() && is_word_char(bytes[after_scheme]) {
        return None;
    }
    let mut k = after_scheme;
    while k < bytes.len() && bytes[k] == b' ' {
        k += 1;
    }
    if k == after_scheme || k >= bytes.len() {
        return None;
    }
    let mut end = k;
    while end < bytes.len()
        && !bytes[end].is_ascii_whitespace()
        && !matches!(bytes[end], b',' | b'}' | b']' | b')' | b';' | b'"' | b'\'')
    {
        end += 1;
    }
    if end == k {
        return None;
    }
    Some((after_scheme, end))
}

/// Words that legitimately follow "wallet" in authored status text and
/// are not a wallet name (`wallet locked`, `wallet session`, ...).
const WALLET_FOLLOW_STOPWORDS: &[&str] = &[
    "is", "was", "are", "were", "has", "have", "had", "must", "will",
    "can", "could", "does", "did", "not", "no", "the", "a", "an", "this",
    "that", "your", "my", "our", "open", "opened", "closed", "locked",
    "unlocked", "auto-locked", "session", "file", "files", "name",
    "sync", "balance", "ready", "error", "failed", "failure", "status",
    "address", "addresses", "coin", "coins", "pocket", "pockets",
    "network", "birthday", "created", "recovered", "imported", "exists",
    "missing", "found", "list", "chooser", "screen", "tab", "mode",
    "settings", "history", "activity", "data", "dir", "directory",
    "path", "password", "phrase", "seed", "backup", "restore", "recovery",
    "creation", "unlock", "lock", "opened.", "again", "first", "before",
    "after", "when", "while", "with", "without", "from", "into", "for",
    "to", "of", "on", "in", "at", "and", "or", "but", "so", "then",
    "than", "more", "less", "only", "already", "still", "never",
    "always", "now", "later", "today", "needs", "need", "shows",
    "show", "contains", "holds", "keeps", "stays", "remains", "works",
    "working", "running", "stopped", "starts", "started", "stops",
];

/// Bare `utxo <value>` / `txid <value>` / `address <value>` /
/// `destination <value>` (space, no assignment): the following token
/// is an identifier and must not survive.
fn bare_secret_value_at(bytes: &[u8], lower: &[u8], i: usize) -> Option<(usize, usize)> {
    if i > 0 && is_word_char(bytes[i - 1]) {
        return None;
    }
    for key in ["utxo", "txid", "outpoint", "address", "destination"] {
        if !lower[i..].starts_with(key.as_bytes()) {
            continue;
        }
        let after = i + key.len();
        if after < bytes.len() && is_word_char(bytes[after]) {
            continue;
        }
        let mut j = after;
        while j < bytes.len() && bytes[j] == b' ' {
            j += 1;
        }
        if j == after || j >= bytes.len() {
            return None;
        }
        let mut k = j;
        while k < bytes.len()
            && (bytes[k].is_ascii_alphanumeric() || matches!(bytes[k], b'-' | b'_' | b'.' | b':'))
        {
            k += 1;
        }
        if k == j {
            return None;
        }
        // Ordinary prose ("address is invalid") keeps its words: only
        // identifier-shaped values are redacted for address/destination.
        if matches!(key, "address" | "destination")
            && !(k - j >= 8 || bytes[j..k].iter().any(|b| b.is_ascii_digit() || *b == b':'))
        {
            return None;
        }
        return Some((after, k));
    }
    None
}

/// Bare `wallet <name>` (no `=`/`:`): a wallet name is private, so the
/// token after "wallet" is redacted unless it is ordinary status prose.
/// Returns `(prefix_end, value_end)` like [`bare_auth_at`].
fn bare_wallet_name_at(bytes: &[u8], lower: &[u8], i: usize) -> Option<(usize, usize)> {
    if i > 0 && is_word_char(bytes[i - 1]) {
        return None;
    }
    if !lower[i..].starts_with(b"wallet") {
        return None;
    }
    let after = i + "wallet".len();
    if after < bytes.len() && is_word_char(bytes[after]) {
        return None;
    }
    // Possessive (`wallet's coins`) is prose, not a name.
    if lower[after..].starts_with(b"'s") {
        return None;
    }
    let mut j = after;
    while j < bytes.len() && bytes[j] == b' ' {
        j += 1;
    }
    if j == after || j >= bytes.len() {
        return None;
    }
    if matches!(bytes[j], b'"' | b'\'') {
        let quote = bytes[j];
        let mut k = j + 1;
        while k < bytes.len() && bytes[k] != quote {
            k += 1;
        }
        if k == j + 1 {
            return None;
        }
        return Some((after, (k + 1).min(bytes.len())));
    }
    let mut k = j;
    while k < bytes.len()
        && (bytes[k].is_ascii_alphanumeric() || matches!(bytes[k], b'-' | b'_' | b'.'))
    {
        k += 1;
    }
    if k == j {
        return None;
    }
    let token = &lower[j..k];
    let token_str = std::str::from_utf8(token).unwrap_or("");
    if matches!(token_str, "name" | "named" | "called") {
        // `wallet name alice-savings`: the name is the next token.
        let mut m = k;
        while m < bytes.len() && matches!(bytes[m], b' ' | b':' | b'=') {
            m += 1;
        }
        if m >= bytes.len() {
            return None;
        }
        if matches!(bytes[m], b'"' | b'\'') {
            let quote = bytes[m];
            let mut e = m + 1;
            while e < bytes.len() && bytes[e] != quote {
                e += 1;
            }
            return Some((k, (e + 1).min(bytes.len())));
        }
        let mut e = m;
        while e < bytes.len()
            && (bytes[e].is_ascii_alphanumeric() || matches!(bytes[e], b'-' | b'_' | b'.'))
        {
            e += 1;
        }
        if e == m {
            return None;
        }
        return Some((k, e));
    }
    if WALLET_FOLLOW_STOPWORDS.contains(&token_str.trim_end_matches('.'))
        || !token.iter().any(|b| b.is_ascii_alphabetic())
    {
        return None;
    }
    Some((after, k))
}

/// IPv6 literal starting at `i` (`::1`, `2001:db8::1`, optionally
/// bracketed / with a zone or port handled by the caller). Returns the
/// end offset. Peer addresses never belong in logs.
fn ipv6_at(bytes: &[u8], i: usize) -> Option<usize> {
    if i > 0 && (is_word_char(bytes[i - 1]) || bytes[i - 1] == b':') {
        return None;
    }
    let mut j = i;
    while j < bytes.len()
        && (bytes[j].is_ascii_hexdigit() || matches!(bytes[j], b':' | b'.' | b'%'))
    {
        j += 1;
    }
    let core = &bytes[i..j];
    let colons = core.iter().filter(|&&b| b == b':').count();
    if colons < 2 {
        return None;
    }
    // Every colon-separated group must be 1-4 hex digits (empty only
    // from a `::` compression), and there must be a `::` or at least
    // four groups, so times/ratios never match.
    let text = std::str::from_utf8(core).ok()?;
    let body = text.split('%').next().unwrap_or(text);
    let groups: Vec<&str> = body.split(':').collect();
    let has_compression = body.contains("::");
    if !has_compression && groups.len() < 4 {
        return None;
    }
    for group in &groups {
        if group.is_empty() {
            if !has_compression {
                return None;
            }
            continue;
        }
        // Last group may be an embedded IPv4 tail.
        if group.contains('.') {
            if !is_ipv4(group) {
                return None;
            }
            continue;
        }
        if group.len() > 4 || !group.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
    }
    Some(j)
}

fn is_ipv4(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.len() <= 3
                && part.bytes().all(|b| b.is_ascii_digit())
                && part.parse::<u32>().map(|v| v <= 255).unwrap_or(false)
        })
}

fn scrub_substrings(s: &str) -> String {
    let bytes = s.as_bytes();
    let lower = s.to_ascii_lowercase();
    let lb = lower.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some((key_end, value_end)) = secret_assignment_at(bytes, lb, i) {
            out.push_str(&s[i..key_end]);
            out.push_str("=<redacted>");
            i = value_end.max(key_end);
            continue;
        }
        if let Some((prefix_end, value_end)) = bare_auth_at(bytes, lb, i) {
            out.push_str(&s[i..prefix_end]);
            out.push_str(" <redacted>");
            i = value_end;
            continue;
        }
        if let Some((prefix_end, value_end)) = bare_secret_value_at(bytes, lb, i) {
            out.push_str(&s[i..prefix_end]);
            out.push_str(" <redacted>");
            i = value_end;
            continue;
        }
        if let Some((prefix_end, value_end)) = bare_wallet_name_at(bytes, lb, i) {
            out.push_str(&s[i..prefix_end]);
            out.push_str(" <redacted>");
            i = value_end;
            continue;
        }
        if let Some(end) = ipv6_at(bytes, i) {
            out.push_str("<redacted>");
            i = end;
            continue;
        }
        if lower[i..].starts_with("http://") || lower[i..].starts_with("https://") {
            let mut j = i;
            while j < bytes.len()
                && !bytes[j].is_ascii_whitespace()
                && !matches!(bytes[j], b'"' | b'\'' | b')' | b']' | b'}' | b',')
            {
                j += 1;
            }
            out.push_str("<redacted>");
            i = j;
            continue;
        }
        // Windows drive path.
        if i + 2 < bytes.len()
            && bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && matches!(bytes[i + 2], b'\\' | b'/')
            && (i == 0 || !is_word_char(bytes[i - 1]))
        {
            let mut j = i;
            while j < bytes.len()
                && !bytes[j].is_ascii_whitespace()
                && !matches!(bytes[j], b'"' | b'\'' | b')' | b']' | b'}' | b',')
            {
                j += 1;
            }
            out.push_str("<redacted>");
            i = j;
            continue;
        }
        if is_word_char(bytes[i]) || matches!(bytes[i], b'.' | b'/' | b'\\' | b'@' | b'+' | b'=') {
            let mut j = i;
            while j < bytes.len()
                && (is_word_char(bytes[j])
                    || matches!(bytes[j], b'.' | b'/' | b'\\' | b'@' | b'+' | b'=' | b':' | b'~'))
            {
                j += 1;
            }
            let mut core_end = j;
            while core_end > i && matches!(bytes[core_end - 1], b'.' | b':' | b'/' | b'\\') {
                core_end -= 1;
            }
            let core = &s[i..core_end];
            if run_is_sensitive(core, &lower[i..core_end]) {
                out.push_str("<redacted>");
            } else {
                out.push_str(core);
            }
            out.push_str(&s[core_end..j]);
            i = j;
            continue;
        }
        let ch_len = s[i..].chars().next().map(char::len_utf8).unwrap_or(1);
        out.push_str(&s[i..i + ch_len]);
        i += ch_len;
    }
    out
}

fn run_is_sensitive(core: &str, lower: &str) -> bool {
    if core.is_empty() {
        return false;
    }
    if lower.contains(".onion") {
        return true;
    }
    // Peer / host IP literals (with optional port) never belong in logs.
    // A three-part version string is not an address and passes through.
    if is_ipv4(core) {
        return true;
    }
    if let Some((host, port)) = core.rsplit_once(':') {
        if is_ipv4(host) && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
            return true;
        }
    }
    if core.contains('@') && core.split('@').all(|p| !p.is_empty()) {
        return true;
    }
    for prefix in ["bcrt1", "bc1", "tb1"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if rest.len() >= 8 && rest.chars().all(|c| c.is_ascii_alphanumeric()) {
                return true;
            }
        }
    }
    let slashes = core.matches('/').count();
    let backslashes = core.matches('\\').count();
    if slashes >= 2 || backslashes >= 2 || core.starts_with("~/") {
        return true;
    }
    if (slashes == 1 || backslashes == 1)
        && [".wallet", ".jmdat", ".json", ".log", ".toml", ".csv"]
            .iter()
            .any(|ext| lower.ends_with(ext))
    {
        return true;
    }
    if core.len() > 8 && [".wallet", ".jmdat"].iter().any(|ext| lower.ends_with(ext)) {
        return true;
    }
    if let Some((txid, vout)) = core.split_once(':') {
        if txid.len() >= 32
            && txid.chars().all(|c| c.is_ascii_hexdigit())
            && !vout.is_empty()
            && vout.chars().all(|c| c.is_ascii_digit())
        {
            return true;
        }
    }
    if core.len() >= 32 && core.chars().all(|c| c.is_ascii_hexdigit()) {
        return true;
    }
    if (26..=35).contains(&core.len())
        && matches!(core.chars().next(), Some('1' | '3' | 'm' | 'n' | '2'))
        && core.chars().all(|c| c.is_ascii_alphanumeric())
        && core.chars().any(|c| c.is_ascii_digit())
        && core.chars().any(|c| c.is_ascii_alphabetic())
    {
        return true;
    }
    if core.len() >= 40
        && core
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+' | '/' | '='))
        && core.chars().any(|c| c.is_ascii_digit())
        && core.chars().any(|c| c.is_ascii_alphabetic())
    {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_hides_value() {
        let r = redact_secret("super-secret-token");
        assert!(!r.contains("super"));
        assert!(r.contains("len=18"));
    }

    #[test]
    fn scrub_removes_addresses_tokens_paths_and_urls() {
        let addr = "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq";
        let txid = "a".repeat(64);
        let msg = format!(
            "daemon error for {addr} txid={txid} token=supersecretvalue \
             at https://127.0.0.1.evil.example/x path C:\\Users\\alice\\wallet \
             unix /home/alice/.joinmarket onion abcdefghij234567.onion ok"
        );
        let scrubbed = scrub_for_log(&msg);
        for leak in [addr, &txid, "supersecretvalue", "evil.example", "alice", ".onion"] {
            assert!(!scrubbed.contains(leak), "leaked {leak}: {scrubbed}");
        }
        assert!(scrubbed.contains("daemon error"));
        assert!(scrubbed.ends_with("ok"));
    }

    #[test]
    fn scrub_keeps_ordinary_status_text_and_flattens_lines() {
        let scrubbed =
            scrub_for_log("tor: SOCKS ready\nsecond line\tport 9050 code=tor_port_in_use");
        assert!(!scrubbed.contains('\n'));
        assert!(scrubbed.contains("SOCKS ready"));
        assert!(scrubbed.contains("9050"));
    }

    #[test]
    fn scrub_removes_json_and_punctuated_secrets() {
        let addr = "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq";
        let txid = "0123456789abcdef".repeat(4);
        for msg in [
            format!("{{\"destination\":\"{addr}\"}}"),
            format!("[\"{addr}\"]"),
            format!("({addr})"),
            format!("{{\"txid\":\"{txid}\"}}"),
            format!("tx {txid}:0 spent"),
            "wallet_name=alice-savings".to_string(),
            "{\"wallet_name\": \"alice-savings\"}".to_string(),
            "relative/path/to/wallets/alice.wallet".to_string(),
            "host abcdefghij234567.onion:9050 down".to_string(),
            format!("addr={addr},amount=12345"),
        ] {
            let scrubbed = scrub_for_log(&msg);
            for leak in [addr, &txid, "alice-savings", "alice.wallet", ".onion", "12345"] {
                assert!(!scrubbed.contains(leak), "leaked {leak} in {msg}: {scrubbed}");
            }
        }
    }

    #[test]
    fn scrub_redacts_remainder_after_seed_or_password_words() {
        for msg in [
            "seedphrase: abandon ability able about above absent absorb abstract absurd abuse access accident",
            "mnemonic abandon ability able about",
            "error password=hunter2hunter2 trailing words",
            "{\"seedphrase\": \"abandon ability able\"}",
        ] {
            let scrubbed = scrub_for_log(msg);
            for leak in ["abandon", "ability", "hunter2"] {
                assert!(!scrubbed.contains(leak), "leaked {leak} in {msg}: {scrubbed}");
            }
            assert!(scrubbed.contains("<redacted>"), "{scrubbed}");
        }
    }

    #[test]
    fn scrub_removes_probe_shapes() {
        // Every shape below has leaked through a substring scrubber at
        // some point; none of the secret material may survive.
        for msg in [
            "seed: abandon ability able about",
            "seed words abandon ability able about",
            "words=[\"abandon\", \"ability\", \"able\"]",
            "{\"seed\":[\"abandon\",\"ability\",\"able\"]}",
            "recovery phrase abandon ability able about",
            "mnemonic_words=[\"abandon\",\"ability\"]",
            "mnemonic_words: abandon ability able",
            "pass=hunter2secret",
            "pwd: hunter2secret",
            "Authorization Bearer abcdef1234567890token",
            "Authorization: Bearer abcdef1234567890token",
            "bearer abcdef1234567890token",
            "amount_sats=1234567",
            "wallet alice-savings opened",
            "wallet name alice-savings",
            "wallet \"alice-savings\"",
            "peer 203.0.113.7:8333 connected",
            "peer [2001:db8::42]:8333 connected",
            "peer 2001:db8:85a3::8a2e:370:7334 connected",
            "loopback 127.0.0.1 refused",
        ] {
            let scrubbed = scrub_for_log(msg);
            for leak in [
                "abandon", "ability", "hunter2secret", "abcdef1234567890token",
                "1234567", "alice-savings", "203.0.113.7", "2001:db8",
                "127.0.0.1",
            ] {
                assert!(!scrubbed.contains(leak), "leaked {leak} in {msg}: {scrubbed}");
            }
            assert!(scrubbed.contains("<redacted>"), "{msg}: {scrubbed}");
        }
        // Ordinary status prose and version strings survive.
        for msg in [
            "wallet locked after inactivity",
            "wallet session released",
            "basic mode enabled version 0.5.1 port 9050",
            "wallet sync complete",
        ] {
            assert_eq!(scrub_for_log(msg), msg, "{msg}");
        }
    }

    #[test]
    fn daemon_error_text_is_scrubbed_and_bounded() {
        let addr = "tb1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq";
        let msg = format!("failed for {addr} {}", "x".repeat(400));
        let scrubbed = scrub_daemon_error_text(&msg);
        assert!(!scrubbed.contains(addr));
        assert!(scrubbed.chars().count() <= 240);
    }
}
