# Fetch optional runtimes into .\runtime (gitignored) on Windows.
# Requires an approved VPN / proxy for ALL network access (OPS-SECURITY.md).
# The effective proxy is HTTPS_PROXY, else HTTP_PROXY, else ALL_PROXY
# (socks5h included) and is always passed explicitly to curl.exe: setting
# only ALL_PROXY must never fall back to a direct connection (audit C14).
# Usage:
#   $env:ALL_PROXY = "socks5h://127.0.0.1:9050"
#   .\scripts\fetch-runtimes.ps1 -All
#
# Integrity: downloads are verified against PINNED SHA-256 hashes below.
# PLACEHOLDER pins fail closed until a maintainer plugs hashes from the
# signed upstream release and commits them (docs/REPIN_0.45.0.md).
# Operator env hashes/versions are BREAK-GLASS ONLY (VELUM_BREAK_GLASS=1,
# loud warning) and never silently override a real in-tree pin.
# Verified hashes of installed binaries are written to runtime\bin\SHA256SUMS
# for the app's runtime integrity check.

param(
  [switch]$Neutrinod,
  [switch]$Tor,
  [switch]$All
)

$ErrorActionPreference = "Stop"
if (-not $Neutrinod -and -not $Tor -and -not $All) { $All = $true }
if ($All) { $Neutrinod = $true; $Tor = $true }

# --- PINNED HASHES: verified from the signed upstream releases ---
# Neutrino v1.8.0 neutrinod-windows-amd64.exe: release SHA256SUMS signed
# by the upstream release key (good signature), matching the downloaded
# asset and the cached Windows binary.
# Tor Expert Bundle 16.0.3 windows-x86_64: sha256sums-signed-build.txt
# and the bundle's own .asc, both good signatures from the Tor Browser
# Developers signing key, matching the downloaded bundle and the cached
# copy. See docs/REPIN_0.45.0.md.
$PinnedNeutrinoSha256 = "978c0081abb0388c73c6d7edfafbe1a8abbc1a4b1f5a40a651b37b5cb1de0fb1"
$PinnedTorSha256 = "b70cabe2b93b5b1fd144466e42afaabe7a1a470228912657b3b5776e9cb7a9f1"

$Proxy = $env:HTTPS_PROXY
if (-not $Proxy) { $Proxy = $env:HTTP_PROXY }
if (-not $Proxy) { $Proxy = $env:ALL_PROXY }
if (-not $Proxy) {
  throw "Refusing to download without HTTPS_PROXY/HTTP_PROXY/ALL_PROXY. Bring the VPN up first."
}
if ($Proxy -notmatch '^(http|https|socks5|socks5h)://') {
  throw "Refusing unsupported proxy scheme in effective proxy (value not echoed)."
}
if ($Proxy -match '["\\\r\n]') {
  throw "Refusing proxy value containing quote/backslash/newline."
}
function Invoke-BreakGlass($What) {
  if ($env:VELUM_BREAK_GLASS -ne '1') {
    throw "Refusing break-glass override ($What): set VELUM_BREAK_GLASS=1 only for a deliberate, reviewed exception. Release fetches use in-tree pins."
  }
  Write-Warning "=================================================================="
  Write-Warning "WARNING: BREAK-GLASS OVERRIDE IN USE: $What"
  Write-Warning "This fetch is NOT covered by the in-tree pins. Do not ship it as a"
  Write-Warning "release runtime without committing verified pins first."
  Write-Warning "=================================================================="
}

$Root = Split-Path -Parent $PSScriptRoot
$Bin = Join-Path $Root "runtime\bin"
$Tmp = Join-Path $Root "runtime\tmp"
New-Item -ItemType Directory -Force -Path $Bin, $Tmp | Out-Null

$PinnedNeutrinoVersion = "v1.8.0"
$PinnedTorVersion = "16.0.3"
$NeutrinoVersion = if ($env:NEUTRINO_VERSION) { $env:NEUTRINO_VERSION } else { $PinnedNeutrinoVersion }
$TorVersion = if ($env:TOR_VERSION) { $env:TOR_VERSION } else { $PinnedTorVersion }
foreach ($v in @($NeutrinoVersion, $TorVersion)) {
  if ($v -notmatch '^v?\d+\.\d+\.\d+([-.][A-Za-z0-9]+)*$') {
    throw "Refusing unsafe version string: $v"
  }
}
if ($NeutrinoVersion -ne $PinnedNeutrinoVersion) {
  Invoke-BreakGlass "NEUTRINO_VERSION=$NeutrinoVersion differs from pinned $PinnedNeutrinoVersion"
}
if ($TorVersion -ne $PinnedTorVersion) {
  Invoke-BreakGlass "TOR_VERSION=$TorVersion differs from pinned $PinnedTorVersion"
}
$NuAsset = "neutrinod-windows-amd64.exe"
$TorAsset = "tor-expert-bundle-windows-x86_64-$TorVersion.tar.gz"

# curl.exe by absolute System32 path: supports socks5h proxies (which
# Invoke-WebRequest -Proxy does not) and is never resolved through PATH.
$Curl = Join-Path $env:SystemRoot "System32\curl.exe"
if (-not (Test-Path $Curl)) {
  throw "curl.exe not found under System32; refusing to download without explicit proxy support."
}

function Remove-TreeChecked($Path) {
  if (-not (Test-Path -LiteralPath $Path)) { return }
  foreach ($item in @(Get-Item -LiteralPath $Path -Force) +
      @(Get-ChildItem -LiteralPath $Path -Recurse -Force)) {
    if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
      throw "Refusing recursive delete through a reparse point: $($item.FullName)"
    }
  }
  Remove-Item -LiteralPath $Path -Recurse -Force
}

function Download-File($Url, $Out) {
  # Proxy (with any credentials) goes via stdin config, never argv;
  # --proto-redir stops https->http redirect downgrade ().
  "proxy = `"$Proxy`"" | & $Curl -K - -fsSL --proto '=https' --proto-redir '=https' --tlsv1.2 --noproxy '' -o $Out $Url
  if ($LASTEXITCODE -ne 0) { throw "download failed for $Url (curl exit $LASTEXITCODE)" }
}

function Require-Hash($Pinned, $EnvValue, $What, $EnvName) {
  $hash = $null
  if ($Pinned -match '^[0-9a-fA-F]{64}$') {
    $hash = $Pinned
    if ($EnvValue -and $EnvValue.ToLowerInvariant() -ne $Pinned.ToLowerInvariant()) {
      Invoke-BreakGlass "$EnvName differs from the in-tree pin for $What"
      $hash = $EnvValue
    }
  } elseif ($EnvValue) {
    Invoke-BreakGlass "$What has no in-tree pin yet (PLACEHOLDER); using operator $EnvName"
    $hash = $EnvValue
  } else {
    throw "Refusing to fetch $What`: in-tree pin is still a PLACEHOLDER and $EnvName is unset. Plug the hash from the signed upstream release into this script and commit it (docs/REPIN_0.45.0.md), or use the documented break-glass override."
  }
  if ($hash -notmatch '^[0-9a-fA-F]{64}$') {
    throw "Refusing to fetch $What`: expected SHA-256 is not 64 hex characters."
  }
  return $hash.ToLowerInvariant()
}

function Verify-File($File, $Expect, $What) {
  $actual = (Get-FileHash -Algorithm SHA256 $File).Hash.ToLowerInvariant()
  if ($actual -ne $Expect) {
    Remove-Item $File -Force -ErrorAction SilentlyContinue
    throw "SHA-256 mismatch for $What`: expected $Expect, got $actual. Refusing to install."
  }
  Write-Host "Verified $What SHA-256 $actual"
}

function Record-Manifest($Name, $File) {
  $manifest = Join-Path $Bin "SHA256SUMS"
  $hash = (Get-FileHash -Algorithm SHA256 $File).Hash.ToLowerInvariant()
  $lines = @()
  if (Test-Path $manifest) {
    $lines = @(Get-Content $manifest | Where-Object { $_ -notmatch ("  " + [regex]::Escape($Name) + '$') })
  }
  $lines += "$hash  $Name"
  Set-Content -Path $manifest -Value $lines -Encoding ascii
}

if ($Neutrinod) {
  $expect = Require-Hash $PinnedNeutrinoSha256 $env:NEUTRINO_SHA256 "Neutrino $NeutrinoVersion ($NuAsset)" "NEUTRINO_SHA256"
  $base = "https://github.com/m0wer/neutrino-api/releases/download/$NeutrinoVersion"
  $file = Join-Path $Tmp $NuAsset
  Write-Host "Fetching Neutrino $NeutrinoVersion ($NuAsset) [MIT] via proxy..."
  Download-File "$base/$NuAsset" $file
  Verify-File $file $expect $NuAsset
  Copy-Item $file (Join-Path $Bin "neutrinod.exe") -Force
  Copy-Item $file (Join-Path $Bin "neutrino-api.exe") -Force
  Record-Manifest "neutrinod.exe" (Join-Path $Bin "neutrinod.exe")
  Record-Manifest "neutrino-api.exe" (Join-Path $Bin "neutrino-api.exe")
  Write-Host "Installed runtime\bin\neutrinod.exe"
}

if ($Tor) {
  $expect = Require-Hash $PinnedTorSha256 $env:TOR_SHA256 "Tor Expert Bundle $TorVersion ($TorAsset)" "TOR_SHA256"
  $base = "https://dist.torproject.org/torbrowser/$TorVersion"
  $archive = Join-Path $Tmp $TorAsset
  Write-Host "Fetching Tor Expert Bundle $TorVersion via proxy..."
  Download-File "$base/$TorAsset" $archive
  # Verify the bundle before extracting anything from it.
  Verify-File $archive $expect $TorAsset
  $extract = Join-Path $Tmp "tor-extract"
  Remove-TreeChecked $extract
  New-Item -ItemType Directory -Force -Path $extract | Out-Null
  $Tar = Join-Path $env:SystemRoot "System32\tar.exe"
  if (-not (Test-Path $Tar)) { throw "tar.exe not found under System32; refusing PATH-resolved extraction." }
  foreach ($entry in (& $Tar -tzf $archive)) {
    if ($entry -match '^(/|\\|[A-Za-z]:)' -or $entry -match '(^|/)\.\.(/|$)' -or $entry -match ':') {
      throw "Refusing unsafe tar entry: $entry"
    }
  }
  if ((& $Tar -tvzf $archive) -match '^[lhbcps]') {
    throw "Refusing Tor archive containing link/device/fifo entries."
  }
  & $Tar -xzf $archive -C $extract
  if ($LASTEXITCODE -ne 0) { throw "tar extraction failed (exit $LASTEXITCODE)" }
  $torExe = Get-ChildItem -Path $extract -Recurse -Filter tor.exe | Select-Object -First 1
  if (-not $torExe) { throw "tor.exe not found in expert bundle" }
  $dest = Join-Path $Bin "tor-bundle"
  Remove-TreeChecked $dest
  New-Item -ItemType Directory -Force -Path $dest | Out-Null
  Copy-Item -Recurse $torExe.Directory.FullName (Join-Path $dest "tor")
  # Sibling payload beside tor\ (geoip data, pluggable transports).
  foreach ($sibling in (Get-ChildItem -LiteralPath $torExe.Directory.Parent.FullName -Force)) {
    if ($sibling.FullName -eq $torExe.Directory.FullName) { continue }
    Copy-Item -Recurse $sibling.FullName (Join-Path $dest $sibling.Name) -Force
  }
  Copy-Item (Join-Path $dest "tor\tor.exe") (Join-Path $Bin "tor.exe") -Force
  Record-Manifest "tor.exe" (Join-Path $Bin "tor.exe")
  Record-Manifest "tor-bundle/tor/tor.exe" (Join-Path $dest "tor\tor.exe")
  foreach ($extra in (Get-ChildItem -LiteralPath $dest -Recurse -File -Force)) {
    $rel = $extra.FullName.Substring($Bin.Length + 1) -replace '\\', '/'
    if ($rel -ne 'tor-bundle/tor/tor.exe') { Record-Manifest $rel $extra.FullName }
  }
  Write-Host "Installed runtime\bin\tor.exe"
}

Write-Host @"

Runtimes are in: $Bin
Prefer portable jmwalletd under runtime\jmwalletd-runtime\python\Scripts\jmwalletd.exe.
See docs/BACKENDS.md.
"@
