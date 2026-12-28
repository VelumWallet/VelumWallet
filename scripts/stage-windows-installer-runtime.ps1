#Requires -Version 5.1
<#
.SYNOPSIS
  Stage Tor + neutrinod + portable jmwalletd into the Tauri installer payload.

.DESCRIPTION
  Copies already-fetched / assembled Windows backends into
  apps/windows-gui/src-tauri/bundled-runtime/ so `cargo tauri build` can
  embed them via bundle.resources (see docs/WINDOWS_INSTALLER.md).

  This script does NOT download anything. Run (with VPN) first when needed:
    .\scripts\fetch-runtimes.ps1 -All
    .\scripts\assemble-jmwalletd-runtime.ps1

  Payload hygiene (fail closed):
    * The previous payload is deleted first (everything under
      bundled-runtime\ except the tracked README.md), so stale binaries
      or a previously staged jmwalletd-runtime can never survive a
      re-stage, including a -SkipJm re-stage.
    * The JoinMarket runtime is copied from an ALLOWLIST only
      (python\, licenses\, SOURCE.txt, ASSEMBLE-MANIFEST.txt). A
      non-empty data\ directory (wallet files, JM config, commitment
      history, logs from a smoke run) aborts staging; unknown top-level
      entries abort; the manual start-*.cmd debug helpers are excluded.
      __pycache__/*.pyc are excluded; *.wallet anywhere, and
      config.toml/*.log outside python\Lib\, abort.
    * Symlinks/junctions/reparse points anywhere in the sources abort.
    * bin\tor.exe must hash-match tor-bundle\tor\tor.exe (and the
      neutrino-api alias must match neutrinod.exe), so a mixed/stale
      fetch cannot ship.
    * A PAYLOAD-MANIFEST.sha256 covering every staged file is written
      into the payload and its digest printed for review/signing.

.PARAMETER JmRuntimeDir
  Portable JoinMarket runtime root (contains python\Scripts\jmwalletd.exe).
  Default: repo\runtime\jmwalletd-runtime, else C:\src\jmwalletd-runtime.

.PARAMETER Build
  After a successful stage, run `cargo tauri build -- --locked` from
  apps/windows-gui. Refuses if tauri.conf.json would download the
  WebView2 bootstrapper at install time or still targets MSI (see
  docs/WINDOWS_INSTALLER.md); warns loudly if the build is unsigned.

.PARAMETER SkipJm
  Stage only Tor + Neutrino (installer will lack CoinJoin until JM is
  staged). Any previously staged jmwalletd-runtime is removed.
#>
[CmdletBinding()]
param(
  [string]$RepoRoot = '',
  [string]$JmRuntimeDir = '',
  [switch]$Build,
  [switch]$SkipJm,
 # -Build gates: the build must run behind the approved
 # proxy or explicitly offline; an unsigned distributable build needs
 # the explicit -AllowUnsignedBuild acknowledgement.
  [switch]$OfflineBuild,
  [switch]$AllowUnsignedBuild
)

# Expected JoinMarket identity: must match assemble-jmwalletd-runtime.ps1
# pins. Stage parses ASSEMBLE-MANIFEST.txt/SOURCE.txt and refuses a
# stale/mismatched runtime. Active pin: JoinMarket NG 0.45.0
# (docs/REPIN_0.45.0.md); a 0.44.1 runtime is refused.
$ExpectedJmVersion = '0.45.0'
$ExpectedJmCommit = '40744ec23b2adfffabb811b81e2c7e483dffede3'

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if (-not $RepoRoot) {
  if (-not $PSScriptRoot) {
    throw 'RepoRoot was not set and $PSScriptRoot is empty; pass -RepoRoot explicitly.'
  }
  $RepoRoot = Split-Path -Parent $PSScriptRoot
}

function Require-File([string]$Path, [string]$Hint) {
  if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
    throw "Missing required file: $Path`n$Hint"
  }
}

function Require-WindowsExe([string]$Path, [string]$Hint) {
  Require-File $Path $Hint
  $item = Get-Item -LiteralPath $Path
  if ($item.Length -lt 4096) {
    throw "Staged file looks like a stub ($($item.Length) bytes): $Path`n$Hint"
  }
  $stream = [System.IO.File]::OpenRead($Path)
  try {
    $b0 = $stream.ReadByte()
    $b1 = $stream.ReadByte()
  } finally {
    $stream.Dispose()
  }
  if ($b0 -ne 0x4D -or $b1 -ne 0x5A) {
    throw "Staged file is not a Windows executable (no MZ header): $Path`n$Hint"
  }
}

function Assert-NotReparsePoint([string]$Path, [string]$Label) {
  $item = Get-Item -LiteralPath $Path -Force
  if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
    throw "$Label is a symlink/junction/reparse point, refusing: $Path"
  }
}

function Get-Sha256([string]$Path) {
  return (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
}

function Test-AllowedLibraryDataDir([string]$RelLower) {
  return $RelLower -in @(
    'bin/tor-bundle/data',
    'jmwalletd-runtime/python/lib/site-packages/jmcore/data',
    'jmwalletd-runtime/python/lib/site-packages/bitcointx/tests/data'
  )
}

function Test-ForbiddenPayloadPath([string]$Rel, [string]$Name) {
 # Whole-payload wallet-material denylist . No broad python\Lib
 # exemption: genuine library files matching these shapes are
 # allowlisted deliberately by exact path after review.
 # Returns $true when the file must abort staging.
  $lower = $Name.ToLowerInvariant()
  $relLower = $Rel.ToLowerInvariant()
  # Reviewed public CA bundles shipped inside pinned wheels (not private keys).
  if ($relLower -in @(
    'jmwalletd-runtime/python/lib/site-packages/certifi/cacert.pem',
    'jmwalletd-runtime/python/lib/site-packages/pip/_vendor/certifi/cacert.pem'
  )) { return $false }
  $segments = $relLower -split '/'
  if ($segments -contains 'cmtdata') { return $true }
  if ($segments -contains 'data') {
    $inAllowedPkgData =
      $relLower.StartsWith('bin/tor-bundle/data/') -or
      $relLower.StartsWith('jmwalletd-runtime/python/lib/site-packages/jmcore/data/') -or
      $relLower.StartsWith('jmwalletd-runtime/python/lib/site-packages/bitcointx/tests/data/')
    if (-not $inAllowedPkgData) { return $true }
  }
  if ($lower -in @('commitments.json', 'history.csv', 'auth_token',
                   'tls.cert', 'tls.key', 'ignored_makers.txt',
                   'config.toml', 'control_auth_cookie', 'wallet.dat',
                   'seed.txt', 'mnemonic.txt', 'recovery-phrase.txt',
                   'seedphrase.txt')) { return $true }
  foreach ($ext in @('.wallet', '.jmdat', '.pem', '.key', '.log')) {
    if ($lower.EndsWith($ext)) { return $true }
  }
 # Seed/mnemonic shapes in data files; library code (e.g. a mnemonic
 # package's .py modules) is not wallet material by name alone.
  if ($lower -match '(seed|mnemonic|seedphrase|recovery[-_ ]?phrase)' -and
      $lower -notmatch '\.(py|pyd|dll|exe)$') { return $true }
 # Tor state shapes: under bin/ (the Tor tree) or any tor-data segment.
 # 'state'/'lock'/'cached-*' are too generic to ban inside site-packages.
  $inTorTree = $relLower.StartsWith('bin/') -or ($segments -contains 'tor-data')
  if ($inTorTree -and ($lower -in @('state', 'lock') -or $lower.StartsWith('cached-'))) {
    return $true
  }
  return $false
}

function Assert-NoForbiddenPayload([string]$Root, [string]$Label) {
  foreach ($item in (Get-ChildItem -LiteralPath $Root -Recurse -Force -File)) {
    $rel = $item.FullName.Substring($Root.Length + 1) -replace '\\', '/'
    if (Test-ForbiddenPayloadPath $rel $item.Name) {
      throw "Forbidden wallet/runtime-state file in ${Label}: $rel. Aborting; do not build from this payload."
    }
    if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
      throw "Reparse point in ${Label}: $rel. Aborting."
    }
  }
}

function Remove-TreeChecked([string]$Path, [string]$Label) {
 # Refuse nested reparse points before any recursive delete .
  if (-not (Test-Path -LiteralPath $Path)) { return }
  Assert-NotReparsePoint $Path $Label
  if (Test-Path -LiteralPath $Path -PathType Leaf) {
    Remove-Item -LiteralPath $Path -Force
    return
  }
  $items = @(Get-ChildItem -LiteralPath $Path -Recurse -Force)
  foreach ($item in $items) {
    if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
      throw "$Label contains a nested symlink/junction/reparse point; remove it manually after inspecting: $($item.FullName)"
    }
  }
  foreach ($item in ($items | Sort-Object { $_.FullName.Length } -Descending)) {
    if (Test-Path -LiteralPath $item.FullName) {
      Remove-Item -LiteralPath $item.FullName -Force
    }
  }
  if (Test-Path -LiteralPath $Path) {
    Remove-Item -LiteralPath $Path -Force
  }
}

function Read-Sha256Manifest([string]$Path, [string]$Label) {
  if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
    throw "$Label not found: $Path"
  }
  Assert-NotReparsePoint $Path $Label
  $map = @{}
  foreach ($raw in (Get-Content -LiteralPath $Path)) {
    $line = $raw.Trim()
    if ($line -eq '' -or $line.StartsWith('#')) { continue }
    if ($line -match 'PLACEHOLDER') {
      throw "$Label contains an unplugged PLACEHOLDER slot; refusing."
    }
    if ($line -notmatch '^([0-9a-fA-F]{64})[ \t]+\*?(.+)$') {
      throw "$Label has a malformed line: $line"
    }
    $rel = $Matches[2].Trim() -replace '\\', '/'
    if ($rel.StartsWith('/') -or $rel -match '^[A-Za-z]:' -or $rel -match '(^|/)\.\.(/|$)') {
      throw "$Label has an unsafe path: $rel"
    }
    $map[$rel.ToLowerInvariant()] = $Matches[1].ToLowerInvariant()
  }
  if ($map.Count -eq 0) { throw "$Label contains no entries: $Path" }
  return $map
}

function Test-IsUnder([string]$Child, [string]$Parent) {
  $c = [System.IO.Path]::GetFullPath($Child).TrimEnd('\') + '\'
  $p = [System.IO.Path]::GetFullPath($Parent).TrimEnd('\') + '\'
  return $c.StartsWith($p, [System.StringComparison]::OrdinalIgnoreCase)
}

function Copy-TreeChecked {
 # Recursive copy that refuses reparse points and applies the payload
 # exclusion/abort rules. $RelRoot is the destination-relative prefix
 # (forward slashes) used for the python\Lib\ exemption checks.
  param(
    [string]$Src,
    [string]$Dst,
    [string]$RelRoot
  )
  Assert-NotReparsePoint $Src 'Copy source'
  New-Item -ItemType Directory -Force -Path $Dst | Out-Null
  foreach ($item in (Get-ChildItem -LiteralPath $Src -Force)) {
    if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
      throw "Source tree contains a symlink/junction/reparse point, refusing to stage: $($item.FullName)"
    }
    $rel = "$RelRoot/$($item.Name)"
    if ($item.PSIsContainer) {
      if ($item.Name -eq '__pycache__') { continue }
      if ($item.Name.ToLowerInvariant() -in @('cmtdata', 'data', 'tor-data') -and
          -not (Test-AllowedLibraryDataDir $rel.ToLowerInvariant())) {
        throw "Runtime state directory found in staging source, refusing: $($item.FullName)"
      }
      Copy-TreeChecked $item.FullName (Join-Path $Dst $item.Name) $rel
      continue
    }
    if ($item.Extension -in @('.pyc', '.pyo')) { continue }
    if (Test-ForbiddenPayloadPath $rel $item.Name) {
      throw "Wallet/runtime-state file found in staging source, refusing to bake it into the installer: $($item.FullName)"
    }
    Copy-Item -LiteralPath $item.FullName -Destination (Join-Path $Dst $item.Name) -Force
  }
}

$RepoRoot = (Resolve-Path -LiteralPath $RepoRoot).Path
foreach ($marker in @('Cargo.toml', 'apps\windows-gui\src-tauri\tauri.conf.json')) {
  if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot $marker) -PathType Leaf)) {
    throw "RepoRoot does not look like the Velum Wallet checkout (missing $marker): $RepoRoot"
  }
}
$StageRoot = Join-Path $RepoRoot 'apps\windows-gui\src-tauri\bundled-runtime'
$BinSrc = Join-Path $RepoRoot 'runtime\bin'
$BinDst = Join-Path $StageRoot 'bin'

Write-Host "=== Stage Windows OOB installer runtime ==="
Write-Host "RepoRoot  : $RepoRoot"
Write-Host "StageRoot : $StageRoot"

if (-not (Test-Path -LiteralPath (Join-Path $StageRoot 'README.md') -PathType Leaf)) {
  throw "bundled-runtime/README.md missing - unexpected checkout layout"
}
Assert-NotReparsePoint $StageRoot 'bundled-runtime'

# Delete the entire previous payload first. Only the tracked README.md
# survives; stale bin\, jmwalletd-runtime\, manifests, or anything else
# from an earlier stage must not ride along into this installer.
foreach ($item in (Get-ChildItem -LiteralPath $StageRoot -Force)) {
  if ($item.Name -eq 'README.md') { continue }
  if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
    throw "Stale payload entry is a symlink/junction/reparse point; remove it manually after inspecting: $($item.FullName)"
  }
  if (-not (Test-IsUnder $item.FullName $StageRoot)) {
    throw "Refusing to delete path outside the stage root: $($item.FullName)"
  }
  Write-Host "Removing stale payload: $($item.Name)"
  Remove-TreeChecked $item.FullName 'Stale payload entry'
}
New-Item -ItemType Directory -Force -Path $BinDst | Out-Null

# --- Verify bin\ against the fetch SHA256SUMS ---
# Fetch wrote runtime\bin\SHA256SUMS from the hashes it verified
# against the in-tree pins. Stage refuses any bin file that does not
# match it, so a swapped neutrinod.exe/tor.exe cannot ship on an
# MZ-header check alone.
$fetchSums = Read-Sha256Manifest (Join-Path $BinSrc 'SHA256SUMS') 'Fetch SHA256SUMS (runtime\bin\SHA256SUMS)'
function Assert-BinMatchesFetchSums([string]$Rel, [string]$Full) {
  $key = $Rel.ToLowerInvariant()
  if (-not $fetchSums.ContainsKey($key)) {
    throw "runtime\bin\$Rel has no entry in the fetch SHA256SUMS; re-run fetch-runtimes.ps1 so the staged binary is pin-verified."
  }
  if ((Get-Sha256 $Full) -ne $fetchSums[$key]) {
    throw "runtime\bin\$Rel does not match the fetch SHA256SUMS (swapped/stale binary). Re-run fetch-runtimes.ps1."
  }
}

# --- Neutrino ---
$neutrinod = Join-Path $BinSrc 'neutrinod.exe'
Require-WindowsExe $neutrinod "Run .\scripts\fetch-runtimes.ps1 -Neutrinod (VPN + proxy)."
Assert-BinMatchesFetchSums 'neutrinod.exe' $neutrinod
Copy-Item -LiteralPath $neutrinod -Destination (Join-Path $BinDst 'neutrinod.exe') -Force
$nuAlias = Join-Path $BinSrc 'neutrino-api.exe'
if (Test-Path -LiteralPath $nuAlias -PathType Leaf) {
  if ((Get-Sha256 $nuAlias) -ne (Get-Sha256 $neutrinod)) {
    throw "runtime\bin\neutrino-api.exe does not hash-match neutrinod.exe (stale/mixed fetch). Re-run fetch-runtimes.ps1 -Neutrinod."
  }
  Assert-BinMatchesFetchSums 'neutrino-api.exe' $nuAlias
  Copy-Item -LiteralPath $nuAlias -Destination (Join-Path $BinDst 'neutrino-api.exe') -Force
}
Write-Host "Staged neutrinod.exe"

# --- Tor (+ Expert Bundle DLLs) ---
$torExe = Join-Path $BinSrc 'tor.exe'
Require-WindowsExe $torExe "Run .\scripts\fetch-runtimes.ps1 -Tor (VPN + proxy)."
$torBundleSrc = Join-Path $BinSrc 'tor-bundle'
if (-not (Test-Path -LiteralPath $torBundleSrc -PathType Container)) {
  throw "Missing $torBundleSrc (Tor Expert Bundle tree with DLLs). Re-run fetch-runtimes.ps1 -Tor."
}
$torBundleTop = @(Get-ChildItem -LiteralPath $torBundleSrc -Force)
if (-not (Test-Path -LiteralPath (Join-Path $torBundleSrc 'tor') -PathType Container)) {
  throw "runtime\bin\tor-bundle must contain the tor\ directory from the Expert Bundle (geoip/transport siblings beside it are staged too); found: $($torBundleTop.Name -join ', ')"
}
$bundleTorExe = Join-Path $torBundleSrc 'tor\tor.exe'
Require-WindowsExe $bundleTorExe "Re-run fetch-runtimes.ps1 -Tor."
if ((Get-Sha256 $torExe) -ne (Get-Sha256 $bundleTorExe)) {
  throw "runtime\bin\tor.exe does not hash-match tor-bundle\tor\tor.exe (stale/mixed fetch). Re-run fetch-runtimes.ps1 -Tor."
}
Assert-BinMatchesFetchSums 'tor.exe' $torExe
Assert-BinMatchesFetchSums 'tor-bundle/tor/tor.exe' $bundleTorExe
# Every file in the Tor bundle (DLLs, geoip, transports) must match the
# fetch manifest; an unlisted or changed sibling aborts staging.
foreach ($item in (Get-ChildItem -LiteralPath $torBundleSrc -Recurse -Force -File)) {
  $rel = 'tor-bundle/' + ($item.FullName.Substring($torBundleSrc.Length + 1) -replace '\\', '/')
  Assert-BinMatchesFetchSums $rel $item.FullName
}
Copy-Item -LiteralPath $torExe -Destination (Join-Path $BinDst 'tor.exe') -Force
Copy-TreeChecked $torBundleSrc (Join-Path $BinDst 'tor-bundle') 'bin/tor-bundle'
Write-Host "Staged tor.exe + tor-bundle/"

# --- Portable JoinMarket (allowlist copy; data\ must be empty) ---
if (-not $SkipJm) {
  if ([string]::IsNullOrWhiteSpace($JmRuntimeDir)) {
    $candidateRepo = Join-Path $RepoRoot 'runtime\jmwalletd-runtime'
    $candidateVps = 'C:\src\jmwalletd-runtime'
    if (Test-Path -LiteralPath (Join-Path $candidateRepo 'python\Scripts\jmwalletd.exe')) {
      $JmRuntimeDir = $candidateRepo
    } elseif (Test-Path -LiteralPath (Join-Path $candidateVps 'python\Scripts\jmwalletd.exe')) {
      $JmRuntimeDir = $candidateVps
    } else {
      throw @"
Portable jmwalletd runtime not found.
Expected one of:
  $candidateRepo\python\Scripts\jmwalletd.exe
  $candidateVps\python\Scripts\jmwalletd.exe
Assemble offline (assemble-jmwalletd-runtime.ps1), copy under runtime\jmwalletd-runtime,
or pass -JmRuntimeDir. Use -SkipJm to stage Tor/Neutrino only.
"@
    }
  }
  $JmRuntimeDir = (Resolve-Path -LiteralPath $JmRuntimeDir).Path
  Assert-NotReparsePoint $JmRuntimeDir 'JmRuntimeDir'
  if ((Test-IsUnder $JmRuntimeDir $StageRoot) -or (Test-IsUnder $StageRoot $JmRuntimeDir) -or
      $JmRuntimeDir -eq $RepoRoot) {
    throw "JmRuntimeDir must not overlap the repo or the stage root: $JmRuntimeDir"
  }
  $jmw = Join-Path $JmRuntimeDir 'python\Scripts\jmwalletd.exe'
  $obw = Join-Path $JmRuntimeDir 'python\Scripts\jm-orderbook-watcher.exe'
  Require-WindowsExe $jmw "Incomplete JM runtime at $JmRuntimeDir"
  Require-WindowsExe $obw "Orderbook watcher missing beside jmwalletd (required for Mix book)."
  foreach ($required in @('licenses', 'SOURCE.txt')) {
    if (-not (Test-Path -LiteralPath (Join-Path $JmRuntimeDir $required))) {
      throw "JM runtime is missing $required (re-assemble with assemble-jmwalletd-runtime.ps1): $JmRuntimeDir"
    }
  }

 # Allowlist gate over the source top level BEFORE copying anything.
  $allowedTop = @('python', 'licenses', 'scripts', 'SOURCE.txt', 'ASSEMBLE-MANIFEST.txt')
  foreach ($item in (Get-ChildItem -LiteralPath $JmRuntimeDir -Force)) {
    if ($item.Name -in $allowedTop) { continue }
    if ($item.Name -eq 'data') {
      $dataFiles = @(Get-ChildItem -LiteralPath $item.FullName -Recurse -Force -File)
      if ($dataFiles.Count -gt 0) {
        throw @"
JM runtime data\ is not empty ($($dataFiles.Count) file(s), e.g. $($dataFiles[0].FullName)).
This runtime has been run and may hold JM wallet files, config, commitment
history, or logs. Refusing to bake any of it into the installer.
Assemble a fresh runtime (assemble-jmwalletd-runtime.ps1) and stage that.
"@
      }
      continue
    }
    if ($item.Name -in @('start-jmwalletd-loopback.cmd', 'start-orderbook-watcher-loopback.cmd')) {
      Write-Host "Excluding manual debug helper from payload: $($item.Name)"
      continue
    }
    throw "Unknown top-level entry in JM runtime: $($item.FullName). Staging is allowlist-only; remove it or re-assemble a clean runtime."
  }
  $assembleManifestSrc = Join-Path $JmRuntimeDir 'ASSEMBLE-MANIFEST.txt'
  if (-not (Test-Path -LiteralPath $assembleManifestSrc -PathType Leaf)) {
    throw "JM runtime has no ASSEMBLE-MANIFEST.txt; provenance cannot be verified. Re-assemble with assemble-jmwalletd-runtime.ps1."
  }
  $manifestText = Get-Content -LiteralPath $assembleManifestSrc -Raw
  if ($manifestText -notmatch "JoinMarket NG:\s*$([regex]::Escape($ExpectedJmVersion))\s+commit\s+$ExpectedJmCommit") {
    throw "ASSEMBLE-MANIFEST.txt does not record the expected JoinMarket NG $ExpectedJmVersion commit $ExpectedJmCommit (stale or mismatched runtime). Re-assemble the pinned runtime."
  }
  $sourceText = Get-Content -LiteralPath (Join-Path $JmRuntimeDir 'SOURCE.txt') -Raw
  if ($sourceText -notmatch "JoinMarket NG\s+$([regex]::Escape($ExpectedJmVersion))" -or
      $sourceText -notmatch "commit\s+$ExpectedJmCommit") {
    throw "SOURCE.txt does not record the expected JoinMarket NG $ExpectedJmVersion commit $ExpectedJmCommit. Re-assemble the pinned runtime."
  }

  $jmDst = Join-Path $StageRoot 'jmwalletd-runtime'
  New-Item -ItemType Directory -Force -Path $jmDst | Out-Null
  Copy-TreeChecked (Join-Path $JmRuntimeDir 'python') (Join-Path $jmDst 'python') 'jmwalletd-runtime/python'
  Copy-TreeChecked (Join-Path $JmRuntimeDir 'licenses') (Join-Path $jmDst 'licenses') 'jmwalletd-runtime/licenses'
  Copy-Item -LiteralPath (Join-Path $JmRuntimeDir 'SOURCE.txt') -Destination (Join-Path $jmDst 'SOURCE.txt') -Force
  Copy-Item -LiteralPath $assembleManifestSrc -Destination (Join-Path $jmDst 'ASSEMBLE-MANIFEST.txt') -Force
  if (Test-Path -LiteralPath (Join-Path $jmDst 'data')) {
    throw "Internal error: data\ was staged. Aborting; inspect $jmDst before building."
  }
  Write-Host "Staged jmwalletd-runtime (allowlist) from $JmRuntimeDir"
} else {
 # The payload purge above already removed any previously staged JM tree.
  if (Test-Path -LiteralPath (Join-Path $StageRoot 'jmwalletd-runtime')) {
    throw "Internal error: jmwalletd-runtime still staged despite -SkipJm."
  }
  Write-Warning "SkipJm set - installer will not include CoinJoin backends, and any previously staged JM runtime was removed."
}

# --- Post-stage guard on the DESTINATION payload ---
$postHint = "Re-assemble the portable JoinMarket runtime (assemble-jmwalletd-runtime.ps1) and re-run this script."
if (-not $SkipJm) {
  $jmStage = Join-Path $StageRoot 'jmwalletd-runtime'
  $stagedJm = Join-Path $jmStage 'python\Scripts\jmwalletd.exe'
  $stagedOb = Join-Path $jmStage 'python\Scripts\jm-orderbook-watcher.exe'
  $stagedPy = Join-Path $jmStage 'python\python.exe'
  Require-WindowsExe $stagedJm $postHint
  Require-WindowsExe $stagedOb $postHint
  Require-WindowsExe $stagedPy $postHint
 # Shebang check WITHOUT executing the staged python.exe before
 # integrity verification: parse launcher bytes here.
  foreach ($launcher in @($stagedJm, $stagedOb)) {
    $bytes = [System.IO.File]::ReadAllBytes($launcher)
    $head = [System.Text.Encoding]::ASCII.GetString($bytes)
    if ($head -notmatch '#!\.\.\\python\.exe') {
      throw @"
Staged Scripts launcher does not carry the portable relative shebang #!..\python.exe: $launcher
Portable Scripts must not hardcode an assemble-machine path.
Re-run .\scripts\assemble-jmwalletd-runtime.ps1 (shebang rewrite step), then re-stage.
"@
    }
    if ($head -match '#!([A-Za-z]:\\|\\\\)') {
      throw "Staged Scripts launcher embeds an absolute Python shebang: $launcher"
    }
  }
  Write-Host "Shebang check OK (portable relative shebang in Scripts launchers)"
} else {
  Write-Warning "SkipJm set - staged payload has no JoinMarket runtime; Create wallet will fail in this build."
}
Require-WindowsExe (Join-Path $BinDst 'neutrinod.exe') "Run .\scripts\fetch-runtimes.ps1 -Neutrinod."
Require-WindowsExe (Join-Path $BinDst 'tor.exe') "Run .\scripts\fetch-runtimes.ps1 -Tor."
Require-WindowsExe (Join-Path $BinDst 'tor-bundle\tor\tor.exe') "Run .\scripts\fetch-runtimes.ps1 -Tor."

# --- Official commitment-history initializer (Mix / Auto-Mix) ---
# wallet_core::commitment_history::find_init_script looks, in release builds,
# only inside the bundled runtime: <jmwalletd-runtime>\scripts\jm-init-commitment-history.py
# (portable root of python\Scripts\jmwalletd.exe), <jmwalletd-runtime>\jm-init-commitment-history.py,
# and <GUI exe dir>\scripts\. Without this file Mix and Auto-Mix cannot create a
# missing cmtdata\commitments.json (for example after a seed import). Stage it
# from the repo and fail closed if it is missing or did not land.
if (-not $SkipJm) {
  $initScriptName = 'jm-init-commitment-history.py'
  $initScriptSrc = Join-Path $RepoRoot "scripts\$initScriptName"
  Require-File $initScriptSrc "Expected the official commitment-history initializer in the repo scripts\ folder."
  Assert-NotReparsePoint $initScriptSrc 'commitment-history initializer'
  $initScriptDstDir = Join-Path $StageRoot 'jmwalletd-runtime\scripts'
  New-Item -ItemType Directory -Force -Path $initScriptDstDir | Out-Null
  $initScriptDst = Join-Path $initScriptDstDir $initScriptName
  Copy-Item -LiteralPath $initScriptSrc -Destination $initScriptDst -Force
  Require-File $initScriptDst "Staging the commitment-history initializer failed."
  if ((Get-Sha256 $initScriptSrc) -ne (Get-Sha256 $initScriptDst)) {
    throw "Staged $initScriptName does not match the repo copy: $initScriptDst"
  }
  $assembledInit = Join-Path $JmRuntimeDir "scripts\$initScriptName"
  if ((Test-Path -LiteralPath $assembledInit -PathType Leaf) -and
      (Get-Sha256 $assembledInit) -ne (Get-Sha256 $initScriptSrc)) {
    throw "Assembled $initScriptName does not match the repo copy (stale runtime). Re-assemble."
  }
  Write-Host "Staged jmwalletd-runtime\scripts\$initScriptName (official commitment-history initializer)"
}

# Final sweep with the SAME denylist over the whole destination
# payload, wherever a file came from.
Assert-NoForbiddenPayload $StageRoot 'staged payload'

# --- Staged SHA256SUMS for the runtime integrity check ---
# Format (consumed by runtime_paths::verify_binary_integrity):
# <sha256><two spaces><path relative to bundled-runtime, forward slashes>
# staged at bundled-runtime\SHA256SUMS and bundled-runtime\bin\SHA256SUMS
# (identical content). Covers bin\ executables + Tor bundle siblings AND
# the JoinMarket runtime executables the resolver integrity-checks in the
# staged layout (jmwalletd-runtime\python\Scripts\jmwalletd.exe,
# jm-orderbook-watcher.exe and the python.exe interpreter they launch
# through): a bin-only manifest makes verify_binary_integrity refuse
# those binaries as "no entry", so JoinMarket/order-book resolution
# would fail on every installed build. PAYLOAD-MANIFEST.sha256 below
# covers every payload file including python\ + site-packages.
$sumsLines = @()
foreach ($item in (Get-ChildItem -LiteralPath $BinDst -Recurse -Force -File |
    Sort-Object { $_.FullName.ToLowerInvariant() })) {
  $rel = 'bin/' + ($item.FullName.Substring($BinDst.Length + 1) -replace '\\', '/')
  $sumsLines += "$(Get-Sha256 $item.FullName)  $rel"
}
if (-not $SkipJm) {
  $jmStageRoot = Join-Path $StageRoot 'jmwalletd-runtime'
 # Required resolver entry points, by staged-layout relative path.
  $jmRequiredSums = @(
    'jmwalletd-runtime/python/Scripts/jmwalletd.exe',
    'jmwalletd-runtime/python/Scripts/jm-orderbook-watcher.exe',
    'jmwalletd-runtime/python/python.exe'
  )
  $jmSumsRel = @{}
  foreach ($rel in $jmRequiredSums) {
    $full = Join-Path $StageRoot ($rel -replace '/', '\')
    Require-WindowsExe $full $postHint
    $jmSumsRel[$rel] = $full
  }
 # Every other staged Scripts launcher / interpreter sibling too, so a
 # future entry point is never refused for a missing manifest entry.
  foreach ($item in (Get-ChildItem -LiteralPath (Join-Path $jmStageRoot 'python\Scripts') -Force -File |
      Where-Object { $_.Extension -eq '.exe' })) {
    $jmSumsRel["jmwalletd-runtime/python/Scripts/$($item.Name)"] = $item.FullName
  }
  $pythonw = Join-Path $jmStageRoot 'python\pythonw.exe'
  if (Test-Path -LiteralPath $pythonw -PathType Leaf) {
    $jmSumsRel['jmwalletd-runtime/python/pythonw.exe'] = $pythonw
  }
  foreach ($rel in ($jmSumsRel.Keys | Sort-Object { $_.ToLowerInvariant() })) {
    $sumsLines += "$(Get-Sha256 $jmSumsRel[$rel])  $rel"
  }
}
foreach ($sumsPath in @((Join-Path $StageRoot 'SHA256SUMS'), (Join-Path $BinDst 'SHA256SUMS'))) {
  [System.IO.File]::WriteAllText($sumsPath, ($sumsLines -join "`n") + "`n",
    [System.Text.Encoding]::ASCII)
}
Write-Host "Staged SHA256SUMS ($($sumsLines.Count) entries incl. JoinMarket runtime executables) for runtime integrity verification"

# --- Payload manifest (ships in the installer; review/sign its digest) ---
$manifestPath = Join-Path $StageRoot 'PAYLOAD-MANIFEST.sha256'
$lines = @()
$totalBytes = 0
# Every payload file, nested README.md included; only the
# manifest itself is excluded (it cannot hash itself).
$payloadFiles = @(Get-ChildItem -LiteralPath $StageRoot -Recurse -Force -File |
  Where-Object { $_.FullName -ne $manifestPath } |
  Sort-Object { $_.FullName.Substring($StageRoot.Length + 1).ToLowerInvariant() })
foreach ($item in $payloadFiles) {
  $rel = $item.FullName.Substring($StageRoot.Length + 1) -replace '\\', '/'
  $lines += "$(Get-Sha256 $item.FullName)  $rel"
  $totalBytes += $item.Length
}
[System.IO.File]::WriteAllText($manifestPath, ($lines -join "`n") + "`n",
  [System.Text.Encoding]::ASCII)
$manifestHash = Get-Sha256 $manifestPath

Write-Host ""
Write-Host "Stage OK: $($payloadFiles.Count) payload files, $totalBytes bytes."
Write-Host "Payload manifest: bundled-runtime\PAYLOAD-MANIFEST.sha256"
Write-Host "Payload manifest SHA-256: $manifestHash"
Write-Host "First entries (full list in the manifest):"
$lines | Select-Object -First 40 | ForEach-Object { Write-Host "  $_" }

if ($Build) {
  $tauriConf = Get-Content -LiteralPath (Join-Path $RepoRoot 'apps\windows-gui\src-tauri\tauri.conf.json') -Raw
  if ($tauriConf -notmatch '"webviewInstallMode"\s*:\s*\{\s*"type"\s*:\s*"(offlineInstaller|embedBootstrapper)"') {
    throw @"
tauri.conf.json does not set bundle.windows.webviewInstallMode to
offlineInstaller (or embedBootstrapper). The default downloads the
WebView2 bootstrapper from Microsoft at install time: a clearnet call
from a Tor-only privacy product, and an offline-install failure.
Set it (docs/WINDOWS_INSTALLER.md) before building a distributable
installer. Payload staging above is still valid.
"@
  }
  if ($tauriConf -match '"targets"\s*:\s*\[[^\]]*"msi"') {
    throw @"
tauri.conf.json still targets MSI. The per-machine MSI installs code
under Program Files while wallet/runtime data paths are still inside
the install tree, so a standard user cannot write them (and must never
run the wallet elevated). Remove "msi" from bundle.targets until data
paths move out of the install tree. Payload staging above is valid.
"@
  }
  if ($tauriConf -notmatch 'certificateThumbprint|signCommand') {
    if (-not $AllowUnsignedBuild) {
      throw "tauri.conf.json has no Authenticode signing configured. Refusing an unsigned -Build without the explicit -AllowUnsignedBuild acknowledgement (internal testing only, never distribute it as a wallet download)."
    }
    Write-Warning "UNSIGNED build explicitly acknowledged with -AllowUnsignedBuild: internal testing only, never distribute it as a wallet download."
  }
 # Proxy/offline gate: cargo/tauri must not fetch in the
 # clear. Either the approved proxy is set, or -OfflineBuild forces
 # cargo offline (dependencies must already be vendored/cached).
  $hasProxy = $env:HTTPS_PROXY -or $env:HTTP_PROXY -or $env:ALL_PROXY
  if ($OfflineBuild) {
    $env:CARGO_NET_OFFLINE = 'true'
    Write-Host "Offline build: CARGO_NET_OFFLINE=true."
  } elseif (-not $hasProxy) {
    throw "Refusing -Build without a proxy variable and without -OfflineBuild: cargo/tauri could fetch dependencies in the clear. Bring the approved VPN/proxy up, or pass -OfflineBuild with a warm cargo cache."
  }
  Write-Host "Running supply-chain gate before build..."
  & (Join-Path $RepoRoot 'scripts\check-supply-chain.ps1') -RepoRoot $RepoRoot
  if ($LASTEXITCODE -ne 0) { throw "Supply-chain gate failed; refusing to build." }
  $guiDir = Join-Path $RepoRoot 'apps\windows-gui'
  Write-Host "Building NSIS (cargo tauri build -- --locked)..."
  Push-Location $guiDir
  try {
    cargo tauri build -- --locked
    if ($LASTEXITCODE -ne 0) { throw "cargo tauri build failed with exit $LASTEXITCODE" }
  } finally {
    Pop-Location
  }
  $bundle = Join-Path $RepoRoot 'apps\windows-gui\src-tauri\target\release\bundle'
  Write-Host "Artifacts under: $bundle"
  Write-Host "Record the installer SHA-256 and the payload manifest SHA-256 above in the release notes; sign both."
}

Write-Host @"

Next (manual):
  1. Review bundled-runtime\PAYLOAD-MANIFEST.sha256 (no data\, no *.wallet,
     no start-*.cmd helpers) and record its SHA-256.
  2. From apps\windows-gui: cargo tauri build -- --locked
     (or re-run this script with -Build, which enforces the WebView2
     offline-installer and no-MSI gates first)
  3. Install on a clean Windows user profile with network capture:
     install must make NO clearnet connection (WebView2 included).
  4. Smoke-test on a practice network with test coins only.
  5. Unsigned builds are internal-only. A distributable build needs
     Authenticode signing plus published signed hashes
     (docs/WINDOWS_INSTALLER.md).
"@
