#Requires -Version 5.1
<#
.SYNOPSIS
  Supply-chain gate for the Rust workspace (Windows counterpart of
  check-supply-chain.sh). Run before any release build and whenever
  Cargo.lock changes. Fails closed on missing tools, git dependencies,
  an unpinned toolchain, or audit/deny findings.

.DESCRIPTION
  cargo audit / cargo deny fetch advisory and license data; per
  OPS-SECURITY.md that must go through the approved VPN/proxy, so this
  script refuses without a proxy variable unless
  VELUM_SUPPLY_OFFLINE=1 (local advisory DB only, possibly stale).
  Waivers need a written justification and expiry in config\audit.toml
  / config\deny.toml, reviewed like code. Tool versions are pinned in
  the variables below once plugged (docs/REPIN_0.45.0.md checklist);
  until then the actual versions are recorded with a loud warning.
#>
[CmdletBinding()]
param([string]$RepoRoot = '')

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if (-not $RepoRoot) {
  if (-not $PSScriptRoot) { throw 'RepoRoot was not set and $PSScriptRoot is empty.' }
  $RepoRoot = Split-Path -Parent $PSScriptRoot
}
$RepoRoot = (Resolve-Path -LiteralPath $RepoRoot).Path
Push-Location $RepoRoot
try {
  $hasProxy = $env:HTTPS_PROXY -or $env:HTTP_PROXY -or $env:ALL_PROXY
  if (-not $hasProxy -and $env:VELUM_SUPPLY_OFFLINE -ne '1') {
    throw 'Refusing: no proxy variable set and VELUM_SUPPLY_OFFLINE is not 1. Bring the approved VPN/proxy up first (OPS-SECURITY.md).'
  }

  $toolchain = Get-Content -LiteralPath 'rust-toolchain.toml' -Raw
  if ($toolchain -match 'channel\s*=\s*"(stable|beta|nightly)"') {
    throw 'rust-toolchain.toml floats on a moving channel; pin an exact version.'
  }
  if ($toolchain -notmatch 'channel\s*=\s*"\d+\.\d+\.\d+"') {
    throw 'rust-toolchain.toml does not pin an exact x.y.z toolchain version.'
  }

  if (-not (Test-Path -LiteralPath 'Cargo.lock' -PathType Leaf)) {
    throw 'Cargo.lock missing.'
  }
  if (Select-String -LiteralPath 'Cargo.lock' -Pattern '^source = "git\+' -Quiet) {
    throw 'Cargo.lock contains a git dependency; registry-only is required.'
  }
  cargo metadata --locked --format-version 1 | Out-Null
  if ($LASTEXITCODE -ne 0) { throw 'cargo metadata --locked failed (lockfile out of date?).' }

  foreach ($tool in @('cargo-audit', 'cargo-deny')) {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
      throw "Required tool '$tool' is not installed; the gate fails closed. Install it through the approved proxy route: cargo install --locked $tool"
    }
  }

  foreach ($pair in @(@('cargo-audit', $PinnedCargoAuditVersion, $env:VELUM_CARGO_AUDIT_VERSION),
                      @('cargo-deny', $PinnedCargoDenyVersion, $env:VELUM_CARGO_DENY_VERSION))) {
    $actual = ((& $pair[0] --version) -split '\s+')[-1]
    Write-Host "$($pair[0]) version: $actual"
    $pinned = $pair[1]
    if ($pair[2]) {
      Write-Warning "$($pair[0]) version pin overridden by environment ($($pair[2]))."
      $pinned = $pair[2]
    }
    if (-not $pinned) {
      Write-Warning "No in-tree pinned version for $($pair[0]) yet; plug it in scripts/check-supply-chain.ps1/.sh before the release build."
    } elseif ($actual -ne $pinned) {
      throw "Refusing: $($pair[0]) $actual != pinned $pinned."
    }
  }
  if ($env:VELUM_SUPPLY_OFFLINE -eq '1') {
    $env:CARGO_NET_OFFLINE = 'true'
    Write-Host 'OFFLINE gate: local advisory DB only, may be stale; say so in release notes.'
  } else {
    $proxy = $env:HTTPS_PROXY
    if (-not $proxy) { $proxy = $env:HTTP_PROXY }
    if (-not $proxy) { $proxy = $env:ALL_PROXY }
    if ($proxy -notmatch '^(http|https|socks5|socks5h)://') {
      throw 'Refusing unsupported proxy scheme (value not echoed).'
    }
    $env:HTTPS_PROXY = $proxy; $env:HTTP_PROXY = $proxy; $env:ALL_PROXY = $proxy
    $env:https_proxy = $proxy; $env:http_proxy = $proxy; $env:all_proxy = $proxy
    $env:CARGO_NET_GIT_FETCH_WITH_CLI = 'true'
    Write-Host "Advisory/licence fetches go through the configured proxy (scheme: $($proxy.Split(':')[0]))."
  }

  Write-Host '== cargo audit =='
  if ($env:VELUM_SUPPLY_OFFLINE -eq '1') { cargo audit --no-fetch --deny warnings } else { cargo audit --deny warnings }
  if ($LASTEXITCODE -ne 0) { throw 'cargo audit reported findings.' }

  Write-Host '== cargo deny --config config/deny.toml check advisories licenses bans sources (advisories, licenses, bans, sources) =='
  cargo deny --config config/deny.toml check advisories licenses bans sources
  if ($LASTEXITCODE -ne 0) { throw 'cargo deny --config config/deny.toml check advisories licenses bans sources reported findings.' }

  Write-Host '== duplicate crate versions (review; known duplicates need a note) =='
  cargo tree --locked -d

  Write-Host 'Supply-chain gate passed. Release builds must use --locked.'
} finally {
  Pop-Location
}
