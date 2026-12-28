#!/usr/bin/env bash
# Supply-chain gate for the Rust workspace. Run before any release build
# and whenever Cargo.lock changes. Fails closed: missing tools, a git
# dependency, an unpinned toolchain, or an audit/deny finding all abort.
#
# Network: cargo audit / cargo deny fetch advisory and license data.
# Per OPS-SECURITY.md that traffic must go through the approved VPN or
# proxy, so this script refuses to run without a proxy variable unless
# VELUM_SUPPLY_OFFLINE=1 is set (then cargo audit uses its local
# advisory database copy with --no-fetch and may be stale -- say so in
# the release notes if you ship on an offline run).
#
# Waivers: an advisory or license exception needs a written justification
# and an expiry date in config/audit.toml / config/deny.toml, reviewed
# like code. Never silence a finding by skipping this script.
#
# Tool versions: plug the reviewed versions below (pin checklist in
# docs/REPIN_0.45.0.md). While a pin is empty the script warns loudly
# and records the actual version; once plugged, a different installed
# version fails the gate. Env VELUM_CARGO_AUDIT_VERSION /
# VELUM_CARGO_DENY_VERSION override the in-tree pin for one run and are
# announced, never silent.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
PINNED_CARGO_AUDIT_VERSION=""
PINNED_CARGO_DENY_VERSION=""
test -f config/deny.toml || { echo "config/deny.toml missing; gate cannot run as shipped." >&2; exit 1; }
test -f config/audit.toml || { echo "config/audit.toml missing; gate cannot run as shipped." >&2; exit 1; }

if [[ -z "${HTTPS_PROXY:-}${HTTP_PROXY:-}${ALL_PROXY:-}" && "${VELUM_SUPPLY_OFFLINE:-}" != "1" ]]; then
  echo "Refusing: no proxy variable set and VELUM_SUPPLY_OFFLINE is not 1." >&2
  echo "Bring the approved VPN/proxy up first (OPS-SECURITY.md), or set" >&2
  echo "VELUM_SUPPLY_OFFLINE=1 to audit against the local advisory DB only." >&2
  exit 1
fi

# Toolchain must be pinned to an exact version, never floating stable.
if grep -Eq '^[[:space:]]*channel[[:space:]]*=[[:space:]]*"(stable|beta|nightly)"' rust-toolchain.toml; then
  echo "rust-toolchain.toml floats on a moving channel; pin an exact version." >&2
  exit 1
fi
grep -Eq '^[[:space:]]*channel[[:space:]]*=[[:space:]]*"[0-9]+\.[0-9]+\.[0-9]+"' rust-toolchain.toml || {
  echo "rust-toolchain.toml does not pin an exact x.y.z toolchain version." >&2
  exit 1
}

# Lockfile must exist, be usable as-is (--locked), and contain no git
# dependencies (registry-only keeps checksums meaningful).
test -f Cargo.lock || { echo "Cargo.lock missing." >&2; exit 1; }
if grep -Eq '^source = "git\+' Cargo.lock; then
  echo "Cargo.lock contains a git dependency; registry-only is required." >&2
  grep -B2 '^source = "git\+' Cargo.lock >&2 || true
  exit 1
fi
cargo metadata --locked --format-version 1 >/dev/null

for tool in cargo-audit cargo-deny; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "Required tool '$tool' is not installed; the gate fails closed." >&2
    echo "Install the pinned version through the approved proxy route, e.g.:" >&2
    echo "  cargo install --locked --version <pinned> ${tool}   # VPN/proxy up" >&2
    exit 1
  fi
done
check_tool_version() {
  local tool="$1" pinned="$2" env_override="$3"
  local actual
  actual="$("$tool" --version | awk '{print $NF}')"
  echo "$tool version: $actual"
  if [[ -n "$env_override" ]]; then
    echo "WARNING: $tool version pin overridden by environment ($env_override)." >&2
    pinned="$env_override"
  fi
  if [[ -z "$pinned" ]]; then
    echo "WARNING: no in-tree pinned version for $tool yet; plug it in" >&2
    echo "scripts/check-supply-chain.sh/.ps1 before the release build." >&2
  elif [[ "$actual" != "$pinned" ]]; then
    echo "Refusing: $tool $actual != pinned $pinned." >&2; exit 1
  fi
}
check_tool_version cargo-audit "$PINNED_CARGO_AUDIT_VERSION" "${VELUM_CARGO_AUDIT_VERSION:-}"
check_tool_version cargo-deny "$PINNED_CARGO_DENY_VERSION" "${VELUM_CARGO_DENY_VERSION:-}"

if [[ "${VELUM_SUPPLY_OFFLINE:-}" == "1" ]]; then
  # True offline: cargo itself must not fetch anything either.
  export CARGO_NET_OFFLINE=true
  echo "OFFLINE gate: local advisory DB only, may be stale; say so in release notes."
else
  # Proxy verification posture: mirror the effective proxy into every
  # spelling cargo/git read, and make cargo use the git CLI so the
  # advisory-DB git fetch honours ALL_PROXY (incl. socks5h) instead of
  # silently going direct.
  PROXY="${HTTPS_PROXY:-${HTTP_PROXY:-${ALL_PROXY:-}}}"
  case "$PROXY" in
    http://*|https://*|socks5://*|socks5h://*) ;;
    *) echo "Refusing unsupported proxy scheme (value not echoed)." >&2; exit 1 ;;
  esac
  export HTTPS_PROXY="$PROXY" HTTP_PROXY="$PROXY" ALL_PROXY="$PROXY"
  export https_proxy="$PROXY" http_proxy="$PROXY" all_proxy="$PROXY"
  export CARGO_NET_GIT_FETCH_WITH_CLI=true
  echo "Advisory/licence fetches go through the configured proxy (scheme: ${PROXY%%://*})."
fi

echo "== cargo audit =="
if [[ "${VELUM_SUPPLY_OFFLINE:-}" == "1" ]]; then
  cargo audit --no-fetch --deny warnings
else
  cargo audit --deny warnings
fi

echo "== cargo deny --config config/deny.toml check advisories licenses bans sources (advisories, licenses, bans, sources) =="
cargo deny --config config/deny.toml check advisories licenses bans sources

echo "== duplicate crate versions (review; known duplicates need a note) =="
cargo tree --locked -d || true

echo "Supply-chain gate passed. Release builds must use --locked."
