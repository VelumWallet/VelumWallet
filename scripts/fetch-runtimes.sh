#!/usr/bin/env bash
# Fetch optional runtimes into ./runtime (gitignored).
# Requires an approved VPN / proxy for ALL network access (OPS-SECURITY.md).
# The effective proxy is HTTPS_PROXY, else HTTP_PROXY, else ALL_PROXY
# (socks5h included) and is always passed to curl explicitly: setting only
# ALL_PROXY must never fall back to a direct connection (audit C14).
#
# Usage (from repo root, after VPN is up):
#   export ALL_PROXY=socks5h://127.0.0.1:9050
#   ./scripts/fetch-runtimes.sh [--neutrinod] [--tor] [--all]
#
# Integrity: downloads are verified against PINNED SHA-256 hashes below.
# PLACEHOLDER pins fail closed: a maintainer must fill them from the
# signed upstream release (verified out-of-band / signature-checked) and
# commit them before any release fetch (see docs/REPIN_0.45.0.md pin
# checklist). Operator env hashes/versions are BREAK-GLASS ONLY: they
# require VELUM_BREAK_GLASS=1, print a loud warning, and can never
# silently override a real in-tree pin or pinned version. A checksum
# fetched from the same origin as the binary is not a pin.
# Verified hashes of installed binaries are written to runtime/bin/SHA256SUMS
# for the app's runtime integrity check.
#
# Does not vendor JoinMarket NG binaries (Python install). See docs/BACKENDS.md.

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
RUNTIME="$ROOT/runtime"
BIN="$RUNTIME/bin"
TMP="$RUNTIME/tmp"
PINNED_NEUTRINO_VERSION="v1.8.0"
PINNED_TOR_VERSION="16.0.3"
NEUTRINO_VERSION="${NEUTRINO_VERSION:-$PINNED_NEUTRINO_VERSION}"
TOR_VERSION="${TOR_VERSION:-$PINNED_TOR_VERSION}"
DO_NEUTRINO=0
DO_TOR=0

# --- PINNED HASHES: verified from the signed upstream releases ---
# Neutrino v1.8.0: release SHA256SUMS signed by the upstream release key
# (good signature); each downloaded asset matches its signed entry.
# Tor Expert Bundle 16.0.3: sha256sums-signed-build.txt with a good
# signature from the Tor Browser Developers signing key; each downloaded
# bundle matches its signed entry. See docs/REPIN_0.45.0.md.
# Keyed by asset name. A PLACEHOLDER value fails closed.
PINNED_NEUTRINO_SHA256_linux_amd64="eee77deed06e5a69ccbcd204703aae10701e20be6e208fab2a4112f82e53bde7"
PINNED_NEUTRINO_SHA256_linux_arm64="4f0746265a06ac23d6c4c6aeccd523283362bb88bdafbc5c2b1794a14fe1be27"
PINNED_NEUTRINO_SHA256_darwin_amd64="360794bef997b620e31868eec6615c0207641375a3754bdbfdc7f4260aa2516b"
PINNED_NEUTRINO_SHA256_darwin_arm64="c65bb68d99830f6f8d2989755098cb33b1a636ff7b582a75df65946c6a2a93f9"
PINNED_TOR_SHA256_linux_x86_64="a3fae0d3c263b81ba09e3446bd2af92bc9f8f6edf5bd8f16ab666c6140dc29f7"
PINNED_TOR_SHA256_linux_aarch64="4252a9635fa7c9ab65bb26568364f76adaf0b7f23a1e60448c2d855afdd3f57b"
PINNED_TOR_SHA256_macos_x86_64="57b86966733bc1abf7f2aedaad95a94f4dd79517bdadf9028260f2ac97204a8a"
PINNED_TOR_SHA256_macos_aarch64="0afc78ae11288edd5e5cbb6f3ca45ede0505f275aabd95ccccd620630ee59e28"

for arg in "$@"; do
  case "$arg" in
    --neutrinod) DO_NEUTRINO=1 ;;
    --tor) DO_TOR=1 ;;
    --all) DO_NEUTRINO=1; DO_TOR=1 ;;
    -h|--help)
      sed -n '1,30p' "$0"
      exit 0
      ;;
    *) echo "unknown arg: $arg" >&2; exit 2 ;;
  esac
done

if [[ "$DO_NEUTRINO" -eq 0 && "$DO_TOR" -eq 0 ]]; then
  DO_NEUTRINO=1
  DO_TOR=1
fi

# Version strings are interpolated into URLs and filenames: strict
# allowlist, no separators/traversal ().
for _v in "$NEUTRINO_VERSION" "$TOR_VERSION"; do
  if [[ ! "$_v" =~ ^v?[0-9]+\.[0-9]+\.[0-9]+([-.][A-Za-z0-9]+)*$ ]]; then
    echo "Refusing unsafe version string: $_v" >&2; exit 1
  fi
done
break_glass() {
  if [[ "${VELUM_BREAK_GLASS:-}" != "1" ]]; then
    echo "Refusing break-glass override ($1): set VELUM_BREAK_GLASS=1 only for a" >&2
    echo "deliberate, reviewed exception. Release fetches use in-tree pins." >&2
    exit 1
  fi
  echo "==================================================================" >&2
  echo "WARNING: BREAK-GLASS OVERRIDE IN USE: $1" >&2
  echo "This fetch is NOT covered by the in-tree pins. Do not ship it as a" >&2
  echo "release runtime without committing verified pins first." >&2
  echo "==================================================================" >&2
}
if [[ "$NEUTRINO_VERSION" != "$PINNED_NEUTRINO_VERSION" ]]; then
  break_glass "NEUTRINO_VERSION=$NEUTRINO_VERSION differs from pinned $PINNED_NEUTRINO_VERSION"
fi
if [[ "$TOR_VERSION" != "$PINNED_TOR_VERSION" ]]; then
  break_glass "TOR_VERSION=$TOR_VERSION differs from pinned $PINNED_TOR_VERSION"
fi

# Effective proxy: first non-empty of HTTPS_PROXY / HTTP_PROXY / ALL_PROXY.
PROXY="${HTTPS_PROXY:-}"
[[ -n "$PROXY" ]] || PROXY="${HTTP_PROXY:-}"
[[ -n "$PROXY" ]] || PROXY="${ALL_PROXY:-}"
if [[ -z "$PROXY" ]]; then
  echo "Refusing to download without HTTPS_PROXY/HTTP_PROXY/ALL_PROXY set." >&2
  echo "Bring the project VPN up first (OPS-SECURITY.md)." >&2
  exit 1
fi
case "$PROXY" in
  http://*|https://*|socks5://*|socks5h://*) ;;
  *)
    echo "Refusing unsupported proxy scheme in effective proxy (value not echoed)." >&2
    exit 1
    ;;
esac
# Proxy credentials must never appear in argv (visible in ps): the proxy
# is handed to curl via a config stream on stdin (curl -K -). Reject
# characters that could break out of the quoted config value.
case "$PROXY" in
  *'"'*|*'\'*|*$'\n'*|*$'\r'*)
    echo "Refusing proxy value containing quote/backslash/newline." >&2; exit 1 ;;
esac

mkdir -p "$BIN" "$TMP"
# --noproxy '' + proxy via stdin config: environment can never widen or
# bypass the chosen proxy and credentials stay out of argv.
# --proto AND --proto-redir pin HTTPS so redirects cannot downgrade
# (--proto alone does not restrict redirect protocols).
curl_fetch() {
  local out="$1" url="$2"
  printf 'proxy = "%s"\n' "$PROXY" | curl -K - -fsSL --proto '=https' \
    --proto-redir '=https' --tlsv1.2 --noproxy '' -o "$out" "$url"
}

os="$(uname -s | tr '[:upper:]' '[:lower:]')"
arch="$(uname -m)"
case "$os-$arch" in
  linux-x86_64|linux-amd64)
    NU_ASSET="neutrinod-linux-amd64"; NU_PIN="$PINNED_NEUTRINO_SHA256_linux_amd64"
    TOR_ASSET="tor-expert-bundle-linux-x86_64-${TOR_VERSION}.tar.gz"; TOR_PIN="$PINNED_TOR_SHA256_linux_x86_64" ;;
  linux-aarch64|linux-arm64)
    NU_ASSET="neutrinod-linux-arm64"; NU_PIN="$PINNED_NEUTRINO_SHA256_linux_arm64"
    TOR_ASSET="tor-expert-bundle-linux-aarch64-${TOR_VERSION}.tar.gz"; TOR_PIN="$PINNED_TOR_SHA256_linux_aarch64" ;;
  darwin-x86_64)
    NU_ASSET="neutrinod-darwin-amd64"; NU_PIN="$PINNED_NEUTRINO_SHA256_darwin_amd64"
    TOR_ASSET="tor-expert-bundle-macos-x86_64-${TOR_VERSION}.tar.gz"; TOR_PIN="$PINNED_TOR_SHA256_macos_x86_64" ;;
  darwin-arm64)
    NU_ASSET="neutrinod-darwin-arm64"; NU_PIN="$PINNED_NEUTRINO_SHA256_darwin_arm64"
    TOR_ASSET="tor-expert-bundle-macos-aarch64-${TOR_VERSION}.tar.gz"; TOR_PIN="$PINNED_TOR_SHA256_macos_aarch64" ;;
  mingw*|msys*|cygwin*|windows*)
    echo "On Windows use scripts/fetch-runtimes.ps1" >&2
    exit 1
    ;;
  *)
    echo "Unsupported platform: $os $arch" >&2
    exit 1
    ;;
esac

# Resolve the expected hash: pinned constant, else operator-supplied env.
# Anything else fails closed before any download happens.
require_hash() {
  local pinned="$1" env_value="$2" what="$3" env_name="$4"
  local hash=""
  if [[ "$pinned" =~ ^[0-9a-fA-F]{64}$ ]]; then
    hash="$pinned"
    if [[ -n "$env_value" && "${env_value,,}" != "${pinned,,}" ]]; then
      break_glass "$env_name differs from the in-tree pin for $what"
      hash="$env_value"
    fi
  elif [[ -n "$env_value" ]]; then
    break_glass "$what has no in-tree pin yet (PLACEHOLDER); using operator $env_name"
    hash="$env_value"
  else
    echo "Refusing to fetch $what: in-tree pin is still a PLACEHOLDER and $env_name is unset." >&2
    echo "Plug the hash from the signed upstream release into this script and commit" >&2
    echo "it (docs/REPIN_0.45.0.md), or use the documented break-glass override." >&2
    exit 1
  fi
  if [[ ! "$hash" =~ ^[0-9a-fA-F]{64}$ ]]; then
    echo "Refusing to fetch $what: expected SHA-256 is not 64 hex characters." >&2
    exit 1
  fi
  printf '%s' "$hash" | tr '[:upper:]' '[:lower:]'
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

verify_file() {
  local file="$1" expect="$2" what="$3"
  local actual
  actual="$(sha256_of "$file")"
  if [[ "$actual" != "$expect" ]]; then
    echo "SHA-256 mismatch for $what: expected $expect, got $actual. Refusing to install." >&2
    rm -f "$file"
    exit 1
  fi
  echo "Verified $what SHA-256 $actual"
}

# Record an installed binary's hash in runtime/bin/SHA256SUMS (merged),
# which the app verifies at resolve time.
record_manifest() {
  local name="$1" file="$2"
  local manifest="$BIN/SHA256SUMS"
  local hash
  hash="$(sha256_of "$file")"
  local tmp_manifest="$TMP/SHA256SUMS.new"
  if [[ -f "$manifest" ]]; then
    grep -v "  ${name}\$" "$manifest" > "$tmp_manifest" || true
  else
    : > "$tmp_manifest"
  fi
  printf '%s  %s\n' "$hash" "$name" >> "$tmp_manifest"
  mv "$tmp_manifest" "$manifest"
}

fetch_neutrinod() {
  local expect
  expect="$(require_hash "$NU_PIN" "${NEUTRINO_SHA256:-}" "Neutrino $NEUTRINO_VERSION ($NU_ASSET)" "NEUTRINO_SHA256")"
  local base="https://github.com/m0wer/neutrino-api/releases/download/${NEUTRINO_VERSION}"
  echo "Fetching Neutrino ${NEUTRINO_VERSION} (${NU_ASSET}) [MIT] via proxy…"
  curl_fetch "$TMP/$NU_ASSET" "${base}/${NU_ASSET}"
  verify_file "$TMP/$NU_ASSET" "$expect" "$NU_ASSET"
  install -m 0755 "$TMP/$NU_ASSET" "$BIN/neutrinod"
  # Compatibility alias used by older env docs
  ln -sfn neutrinod "$BIN/neutrino-api"
  record_manifest "neutrinod" "$BIN/neutrinod"
  record_manifest "neutrino-api" "$BIN/neutrinod"
  echo "Installed $BIN/neutrinod"
}

fetch_tor() {
  local expect
  expect="$(require_hash "$TOR_PIN" "${TOR_SHA256:-}" "Tor Expert Bundle $TOR_VERSION ($TOR_ASSET)" "TOR_SHA256")"
  local base="https://dist.torproject.org/torbrowser/${TOR_VERSION}"
  local archive="$TMP/$TOR_ASSET"
  echo "Fetching Tor Expert Bundle ${TOR_VERSION} via proxy…"
  curl_fetch "$archive" "${base}/${TOR_ASSET}"
  # Verify the bundle before extracting anything from it.
  verify_file "$archive" "$expect" "$TOR_ASSET"
  # Validate every tar entry BEFORE extraction: no absolute/traversing
  # paths, no links/devices, no NTFS ADS or reserved names ().
  local entry
  while IFS= read -r entry; do
    case "$entry" in
      /*|*\\*|*:*|../*|*/../*|*/..)
        echo "Refusing unsafe tar entry: $entry" >&2; exit 1 ;;
    esac
  done < <(tar -tzf "$archive")
  if tar -tvzf "$archive" | grep -Eq '^[lhbcps]'; then
    echo "Refusing Tor archive containing link/device/fifo entries." >&2; exit 1
  fi
  rm -rf "$TMP/tor-extract"
  mkdir -p "$TMP/tor-extract"
  tar -xzf "$archive" -C "$TMP/tor-extract"
  # Layout: tor/tor binary inside the bundle
  local tor_bin
  tor_bin="$(find "$TMP/tor-extract" -type f -name tor | head -n 1)"
  if [[ -z "$tor_bin" ]]; then
    echo "tor binary not found inside expert bundle" >&2
    exit 1
  fi
  mkdir -p "$BIN/tor-bundle"
  # Copy the tor directory tree so shared libs/pluggable bits stay together
  local tor_dir
  tor_dir="$(dirname "$tor_bin")"
  rm -rf "$BIN/tor-bundle/tor"
  cp -a "$tor_dir" "$BIN/tor-bundle/tor"
  # Copy sibling payload (geoip data, pluggable transports) that lives
  # beside tor/ in the bundle; dropping it breaks transports silently.
  local sibling
  for sibling in "$(dirname "$tor_dir")"/*; do
    [[ -e "$sibling" ]] || continue
    [[ "$sibling" == "$tor_dir" ]] && continue
    rm -rf "$BIN/tor-bundle/$(basename "$sibling")"
    cp -a "$sibling" "$BIN/tor-bundle/$(basename "$sibling")"
  done
  ln -sfn "tor-bundle/tor/tor" "$BIN/tor"
  chmod +x "$BIN/tor-bundle/tor/tor" || true
  record_manifest "tor" "$BIN/tor-bundle/tor/tor"
  record_manifest "tor-bundle/tor/tor" "$BIN/tor-bundle/tor/tor"
  # Hash geoip/transport siblings into the manifest too, when present.
  local extra
  while IFS= read -r extra; do
    record_manifest "${extra#"$BIN"/}" "$extra"
  done < <(find "$BIN/tor-bundle" -type f ! -path '*/tor/tor' | sort)
  echo "Installed $BIN/tor -> tor-bundle/tor/tor"
}

if [[ "$DO_NEUTRINO" -eq 1 ]]; then fetch_neutrinod; fi
if [[ "$DO_TOR" -eq 1 ]]; then fetch_tor; fi

cat <<MSG

Runtimes are in: $BIN
JoinMarket NG jmwalletd is not fetched here (separate GPL-leaning runtime).
Prefer the portable Windows runtime under runtime/jmwalletd-runtime
(entry: python/Scripts/jmwalletd.exe).

See docs/BACKENDS.md for Neutrino Tor flags, JM config, and app wiring.
MSG
