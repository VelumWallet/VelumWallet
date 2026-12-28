#Requires -Version 5.1
<#
.SYNOPSIS
  Offline assemble a portable Windows jmwalletd runtime from the staged tree.

.DESCRIPTION
  Run on the Windows build machine AFTER copying the stage tree via an
  approved transfer channel. This script must NOT access the internet and
  fails closed on any unverified input:

    * <StageDir>\SHA256SUMS is MANDATORY (transfer manifest).
    * A repo-pinned manifest (default: assemble-inputs.sha256 beside this
      script, override with -PinnedInputsFile) is MANDATORY and must list
      exactly the same entries/hashes as the stage SHA256SUMS. The pinned
      file is the trust anchor: take it from a reviewed checkout, never
      from the same transfer as the payload, and preferably pass
      -ExpectedPinnedInputsSha256 with the digest recorded in the repo.
      No hashes are invented here; see assemble-inputs.sha256.example.
    * Every input file (Python zip, get-pip.py, every wheel, the JoinMarket
      and secp256k1 source zips, CMake zip, licenses, and the Windows shim
      scripts) must be listed in the pinned manifest, and every listed
      file is hash-verified BEFORE anything is extracted or executed.
      Unlisted files in the input directories abort the assemble.
    * pip installs run offline with --no-index --require-hashes from
      wheels\requirements-runtime.txt and wheels\requirements-tooling.txt
      (exact == pins with --hash=sha256: for every requirement). There are
      no unpinned "extra" installs. Source distributions in wheels\ are
      refused; keep sdists kept for license compliance outside wheels\.

  Produces: C:\src\jmwalletd-runtime\  (override with -RuntimeDir)
#>
[CmdletBinding()]
param(
  [Parameter(Mandatory = $false)]
  [string]$StageDir = $PSScriptRoot + '\..',

  [Parameter(Mandatory = $false)]
  [string]$RuntimeDir = 'C:\src\jmwalletd-runtime',

  [Parameter(Mandatory = $false)]
  [string]$WorkDir = 'C:\src\jmwalletd-build',

  [Parameter(Mandatory = $false)]
  [string]$PinnedInputsFile = '',

  [Parameter(Mandatory = $false)]
  [string]$ExpectedPinnedInputsSha256 = '',

  # Release assemble: -ExpectedPinnedInputsSha256 becomes mandatory
  # (). A non-release assemble without it warns loudly.
  [switch]$Release,

  # Compatibility switch: selects the same verified JoinMarket NG
  # 0.45.0 pin that is now the default (docs/REPIN_0.45.0.md).
  [switch]$UseJm045Prep
)

# --- Pinned JoinMarket NG identity (single place to re-pin) ---
# Active pin: JoinMarket NG 0.45.0 (Velum 0.5.1). Commit, exact source
# zip name, pretend version, and exact internal top-level directory were
# taken from the upstream tag 0.45.0 (lightweight tag -> commit) and two
# agreeing downloads of the commit archive through the approved VPN
# route (docs/REPIN_0.45.0.md). Exact zip name + exact internal
# top-level directory are matched; there is no commit-substring matching.
$JmVersion = '0.45.0'
$JmCommit = '40744ec23b2adfffabb811b81e2c7e483dffede3'
$JmPretendVersion = '0.45.0'
$JmSourceZip = "joinmarket-ng-$JmCommit.zip"
$JmSourceTopDir = "joinmarket-ng-$JmCommit"
$SecpCommit = '6e2c8bc4ecdc6e71dbe7a368f360d8d453ce435d'
$SecpSourceZip = "secp256k1-$SecpCommit.zip"
$SecpSourceTopDir = "secp256k1-$SecpCommit"
# Kept for command-line compatibility with the 0.45.0 re-pin checklist:
# -UseJm045Prep selects the same verified 0.45.0 pin as the default, so
# assembling with or without the switch produces the same 0.45.0 runtime.
# The placeholder guard stays so an unplugged slot can never assemble.
$Jm045Version = '0.45.0'
$Jm045Commit = '40744ec23b2adfffabb811b81e2c7e483dffede3'
$Jm045PretendVersion = '0.45.0'
$Jm045SourceZip = "joinmarket-ng-$Jm045Commit.zip"
$Jm045SourceTopDir = "joinmarket-ng-$Jm045Commit"
if ($UseJm045Prep) {
  foreach ($slot in @($Jm045Commit, $Jm045PretendVersion, $Jm045SourceZip, $Jm045SourceTopDir)) {
    if ($slot -match 'PLACEHOLDER') {
      throw "0.45.0 pin is not plugged ($slot). Follow docs/REPIN_0.45.0.md. Refusing to assemble a pretend 0.45.0."
    }
  }
  $JmVersion = $Jm045Version
  $JmCommit = $Jm045Commit
  $JmPretendVersion = $Jm045PretendVersion
  $JmSourceZip = $Jm045SourceZip
  $JmSourceTopDir = $Jm045SourceTopDir
}
if ($JmVersion -ne '0.45.0' -or $JmCommit -ne '40744ec23b2adfffabb811b81e2c7e483dffede3') {
  throw "Internal pin mismatch: expected JoinMarket NG 0.45.0 commit 40744ec23b2adfffabb811b81e2c7e483dffede3, got $JmVersion commit $JmCommit."
}

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Assert-NoProxyEnv {
  # Offline assemble: a proxy variable is how a child tool (pip, a setup.py
  # build backend) would reach the clearnet. Refuse rather than warn.
  foreach ($name in @('HTTP_PROXY','HTTPS_PROXY','ALL_PROXY','http_proxy','https_proxy','all_proxy')) {
    if (-not [string]::IsNullOrEmpty([Environment]::GetEnvironmentVariable($name))) {
      throw "Env $name is set. This assemble is offline-only; unset proxy variables and re-run."
    }
  }
}

function Assert-SafeDirectoryPath([string]$Path, [string]$Label) {
  if ([string]::IsNullOrWhiteSpace($Path)) { throw "$Label path is empty." }
  if ($Path -match '[\*\?\[\]]') {
    throw "$Label path contains wildcard characters, refusing: $Path"
  }
  $full = [System.IO.Path]::GetFullPath($Path)
  $root = [System.IO.Path]::GetPathRoot($full)
  if ($full.TrimEnd('\') -eq $root.TrimEnd('\')) {
    throw "$Label must not be a drive root: $full"
  }
  foreach ($bad in @($env:SystemRoot, $env:ProgramFiles, ${env:ProgramFiles(x86)})) {
    if ($bad -and $full.TrimEnd('\') -eq $bad.TrimEnd('\')) {
      throw "$Label must not be a system directory: $full"
    }
  }
  if ($full -match '^[A-Za-z]:\\Users(\\[^\\]+)?\\?$') {
    throw "$Label must be a dedicated subdirectory, not a profile root: $full"
  }
  return $full.TrimEnd('\')
}

function Test-IsUnder([string]$Child, [string]$Parent) {
  $c = [System.IO.Path]::GetFullPath($Child).TrimEnd('\') + '\'
  $p = [System.IO.Path]::GetFullPath($Parent).TrimEnd('\') + '\'
  return $c.StartsWith($p, [System.StringComparison]::OrdinalIgnoreCase)
}

function Assert-NotReparsePoint([string]$Path, [string]$Label) {
  $item = Get-Item -LiteralPath $Path -Force
  if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
    throw "$Label is a symlink/junction/reparse point, refusing: $Path"
  }
}

function Remove-TreeChecked([string]$Path, [string]$Label) {
  # Recursive delete that refuses nested reparse points anywhere in the
  # tree (): walk first, delete bottom-up, never follow a link.
  if (-not (Test-Path -LiteralPath $Path)) { return }
  Assert-NotReparsePoint $Path $Label
  $items = @(Get-ChildItem -LiteralPath $Path -Recurse -Force)
  foreach ($item in $items) {
    if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
      throw "$Label contains a nested symlink/junction/reparse point, refusing recursive delete: $($item.FullName)"
    }
  }
  foreach ($item in ($items | Sort-Object { $_.FullName.Length } -Descending)) {
    Remove-Item -LiteralPath $item.FullName -Force
  }
  Remove-Item -LiteralPath $Path -Force
}

function New-FreshEmptyDir([string]$Path, [string]$Label) {
  # Fresh empty extraction/output dir: stale payload can never merge
  # into an assemble ().
  Remove-TreeChecked $Path $Label
  New-Item -ItemType Directory -Force -Path $Path | Out-Null
}

function Get-Sha256([string]$Path) {
  return (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
}

function Read-Sha256Manifest([string]$Path, [string]$Label) {
  # Returns a hashtable: normalized relative path (lowercase key) ->
  # @{ Rel; Hash }. Malformed, duplicate, absolute, or traversing
  # entries abort.
  if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
    throw "$Label not found: $Path"
  }
  Assert-NotReparsePoint $Path $Label
  $map = @{}
  $lineNo = 0
  foreach ($raw in (Get-Content -LiteralPath $Path)) {
    $lineNo++
    $line = $raw.Trim()
    if ($line -eq '' -or $line.StartsWith('#')) { continue }
    if ($line -match 'PLACEHOLDER') {
      throw "$Label line $lineNo is an unplugged PLACEHOLDER slot. Plug the verified upstream hash (docs/REPIN_0.45.0.md); placeholders fail closed."
    }
    if ($line -notmatch '^([0-9a-fA-F]{64})[ \t]+\*?(.+)$') {
      throw "$Label line $lineNo is not '<sha256>  <relative-path>': $line"
    }
    $hash = $Matches[1].ToLowerInvariant()
    $rel = $Matches[2].Trim() -replace '\\', '/'
    if ($hash -eq ('0' * 64)) {
      throw "$Label line $lineNo has a placeholder all-zero hash for $rel. Fill in the verified upstream hash; do not invent one."
    }
    if ($rel.StartsWith('/') -or $rel -match '^[A-Za-z]:' -or $rel.StartsWith('//')) {
      throw "$Label line $lineNo has an absolute path: $rel"
    }
    foreach ($segment in ($rel -split '/')) {
      if ($segment -eq '' -or $segment -eq '.' -or $segment -eq '..') {
        throw "$Label line $lineNo has an unsafe path segment in: $rel"
      }
    }
    $key = $rel.ToLowerInvariant()
    if ($map.ContainsKey($key)) {
      throw "$Label lists $rel more than once (Windows paths are case-insensitive)."
    }
    $map[$key] = @{ Rel = $rel; Hash = $hash }
  }
  if ($map.Count -eq 0) { throw "$Label contains no entries: $Path" }
  return $map
}

function Assert-ZipEntriesSafe([string]$ZipPath, [switch]$AllowInTreeNonPackageSymlinks) {
  # Reject zip-slip entries (absolute paths, drive letters, .. segments)
  # and symlink entries before extraction touches the archive. When
  # -AllowInTreeNonPackageSymlinks is set (upstream source tarballs/zips
  # with docs/script symlinks), verify each symlink stays inside the
  # archive top-level dir and outside installed Python packages, so
  # Expand-ZipSafely can skip extracting those benign symlinks cleanly.
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $pkgDirs = @('jmcore', 'jmwallet', 'jmwalletd', 'maker', 'taker', 'tumbler', 'orderbook_watcher')
  $archive = [System.IO.Compression.ZipFile]::OpenRead($ZipPath)
  try {
    $seen = @{}
    foreach ($entry in $archive.Entries) {
      $name = $entry.FullName -replace '\\', '/'
      if ($name.StartsWith('/') -or $name -match '^[A-Za-z]:' -or $name.StartsWith('//')) {
        throw "Zip entry with absolute path in ${ZipPath}: $($entry.FullName)"
      }
      $caseKey = $name.ToLowerInvariant()
      if ($seen.ContainsKey($caseKey)) {
        throw "Zip entries collide case-insensitively in ${ZipPath}: $($entry.FullName)"
      }
      $seen[$caseKey] = $true
      foreach ($segment in ($name -split '/')) {
        if ($segment -eq '..') {
          throw "Zip entry escapes its destination in ${ZipPath}: $($entry.FullName)"
        }
        if ($segment -eq '') { continue }
        if ($segment.Contains(':')) {
          throw "Zip entry uses an NTFS alternate data stream in ${ZipPath}: $($entry.FullName)"
        }
        if ($segment -match '[\x00-\x1F<>"|?*]') {
          throw "Zip entry has illegal Windows characters in ${ZipPath}: $($entry.FullName)"
        }
        if ($segment.EndsWith('.') -or $segment.EndsWith(' ')) {
          throw "Zip entry segment ends with dot/space in ${ZipPath}: $($entry.FullName)"
        }
        $stem = ($segment -split '\.')[0].ToUpperInvariant()
        if ($stem -in @('CON','PRN','AUX','NUL','COM1','COM2','COM3','COM4','COM5','COM6','COM7','COM8','COM9','LPT1','LPT2','LPT3','LPT4','LPT5','LPT6','LPT7','LPT8','LPT9')) {
          throw "Zip entry uses a reserved Windows device name in ${ZipPath}: $($entry.FullName)"
        }
      }
      $unixMode = ($entry.ExternalAttributes -shr 16) -band 0xF000
      if ($unixMode -eq 0xA000) {
        if (-not $AllowInTreeNonPackageSymlinks) {
          throw "Zip entry is a symlink in ${ZipPath}: $($entry.FullName)"
        }
        $parts = @($name -split '/' | Where-Object { $_ -ne '' })
        if ($parts.Count -lt 2) {
          throw "Top-level symlink not allowed in ${ZipPath}: $($entry.FullName)"
        }
        if ($pkgDirs -contains $parts[1].ToLowerInvariant()) {
          throw "Symlink inside installed package dir not allowed in ${ZipPath}: $($entry.FullName)"
        }
        $sr = New-Object System.IO.StreamReader($entry.Open(), [System.Text.Encoding]::UTF8)
        try { $target = ($sr.ReadToEnd()).Trim() } finally { $sr.Dispose() }
        $targetNorm = $target -replace '\\', '/'
        if ([string]::IsNullOrWhiteSpace($targetNorm) -or $targetNorm.StartsWith('/') -or $targetNorm -match '^[A-Za-z]:') {
          throw "Absolute or empty symlink target in ${ZipPath}: $($entry.FullName) -> $target"
        }
        $stack = New-Object System.Collections.Generic.List[string]
        for ($i = 0; $i -lt ($parts.Count - 1); $i++) { $stack.Add($parts[$i]) }
        foreach ($seg in ($targetNorm -split '/')) {
          if ($seg -eq '' -or $seg -eq '.') { continue }
          if ($seg -eq '..') {
            if ($stack.Count -le 1) {
              throw "Symlink escapes archive top-level dir in ${ZipPath}: $($entry.FullName) -> $target"
            }
            $stack.RemoveAt($stack.Count - 1)
          } else {
            $stack.Add($seg)
          }
        }
        Write-Host "Skipping verified in-tree non-package symlink in archive: $($entry.FullName) -> $target"
      }
    }
  } finally {
    $archive.Dispose()
  }
}

function Expand-ZipSafely([string]$ZipPath, [string]$Destination, [switch]$AllowInTreeNonPackageSymlinks) {
  Assert-ZipEntriesSafe $ZipPath -AllowInTreeNonPackageSymlinks:$AllowInTreeNonPackageSymlinks
  # Destination must be fresh and empty: Expand-Archive -Force merging
  # over a stale tree is how planted files survive ().
  if (Test-Path -LiteralPath $Destination) {
    Assert-NotReparsePoint $Destination 'Extraction destination'
    if (@(Get-ChildItem -LiteralPath $Destination -Force).Count -gt 0) {
      throw "Extraction destination is not empty, refusing to merge: $Destination"
    }
  } else {
    New-Item -ItemType Directory -Force -Path $Destination | Out-Null
  }
  if (-not $AllowInTreeNonPackageSymlinks) {
    Expand-Archive -LiteralPath $ZipPath -DestinationPath $Destination
    return
  }
  $destFull = [System.IO.Path]::GetFullPath($Destination)
  $archive = [System.IO.Compression.ZipFile]::OpenRead($ZipPath)
  try {
    foreach ($entry in $archive.Entries) {
      $unixMode = ($entry.ExternalAttributes -shr 16) -band 0xF000
      if ($unixMode -eq 0xA000) { continue }
      $rel = ($entry.FullName -replace '/', '\').TrimStart('\')
      if ([string]::IsNullOrEmpty($rel)) { continue }
      $outPath = [System.IO.Path]::GetFullPath((Join-Path $destFull $rel))
      if (-not $outPath.StartsWith($destFull + '\', [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "Resolved zip entry escapes destination: $($entry.FullName)"
      }
      if ($entry.FullName.EndsWith('/') -or $entry.FullName.EndsWith('\')) {
        New-Item -ItemType Directory -Force -Path $outPath | Out-Null
      } else {
        $parent = Split-Path -Parent $outPath
        if ($parent -and -not (Test-Path -LiteralPath $parent)) {
          New-Item -ItemType Directory -Force -Path $parent | Out-Null
        }
        [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $outPath, $false)
      }
    }
  } finally {
    $archive.Dispose()
  }
}

function Assert-RequirementsHashed {
  param(
    [string]$Path,
    [string[]]$RequiredPackages,
    [hashtable]$RequiredVersions
  )
  # Every requirement must be an exact == pin with at least one
  # --hash=sha256: entry. URLs, editable installs, index options, and
  # unpinned names abort. Returns normalized name -> version map.
  if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
    throw "Required hashed requirements file missing: $Path"
  }
  $logical = @()
  $buffer = ''
  foreach ($raw in (Get-Content -LiteralPath $Path)) {
    $line = $raw.TrimEnd()
    if ($line.EndsWith('\')) {
      $buffer += $line.Substring(0, $line.Length - 1) + ' '
      continue
    }
    $logical += ($buffer + $line)
    $buffer = ''
  }
  if ($buffer -ne '') { throw "Dangling line continuation in $Path" }

  $found = @{}
  foreach ($rawLine in $logical) {
    $line = $rawLine.Trim()
    if ($line -eq '' -or $line.StartsWith('#')) { continue }
    if ($line.StartsWith('-')) {
      throw "Option lines are not allowed in $Path (offline, pinned installs only): $line"
    }
    if ($line -match '://' -or $line -match '(^|\s)-e(\s|$)') {
      throw "URL/editable requirements are not allowed in $Path : $line"
    }
    if ($line -notmatch '^([A-Za-z0-9_.-]+)(\[[^\]]+\])?==([^ \t;\\]+)') {
      throw "Requirement in $Path is not an exact == pin: $line"
    }
    $name = ($Matches[1].ToLowerInvariant() -replace '[_.]', '-')
    $version = $Matches[3]
    $hashMatches = [regex]::Matches($line, '--hash=sha256:([0-9a-fA-F]{64})')
    if ($hashMatches.Count -eq 0) {
      throw "Requirement $name in $Path has no --hash=sha256: pin. Generate the file with hashes (e.g. pip-compile --generate-hashes) from verified wheels."
    }
    foreach ($m in $hashMatches) {
      if ($m.Groups[1].Value -eq ('0' * 64)) {
        throw "Requirement $name in $Path has a placeholder all-zero hash."
      }
    }
    if ($found.ContainsKey($name)) {
      throw "Requirement $name appears more than once in $Path"
    }
    $found[$name] = $version
  }
  if ($found.Count -eq 0) { throw "No requirements found in $Path" }
  foreach ($pkg in $RequiredPackages) {
    $norm = ($pkg.ToLowerInvariant() -replace '[_.]', '-')
    if (-not $found.ContainsKey($norm)) {
      throw "$Path must pin required package '$pkg' with == and --hash=sha256:."
    }
    if ($RequiredVersions -and $RequiredVersions.ContainsKey($norm) -and
        $found[$norm] -ne $RequiredVersions[$norm]) {
      throw "$Path pins $pkg==$($found[$norm]) but this assemble requires $pkg==$($RequiredVersions[$norm]). Update the pin deliberately, with new verified hashes."
    }
  }
  return $found
}

function Import-VsDevEnvironment {
  if (Get-Command cl.exe -ErrorAction SilentlyContinue) {
    Write-Host "MSVC cl.exe already on PATH"
    return
  }
  $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
  $candidates = @()
  if (Test-Path -LiteralPath $vswhere) {
    $install = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($install) { $candidates += $install }
  }
  $candidates += @(
    'C:\Program Files\Microsoft Visual Studio\2022\BuildTools',
    'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools',
    'C:\Program Files\Microsoft Visual Studio\2022\Community',
    'C:\Program Files\Microsoft Visual Studio\2022\Professional'
  )
  $vcvars = $null
  foreach ($root in $candidates) {
    if ([string]::IsNullOrWhiteSpace($root)) { continue }
    $p = Join-Path $root 'VC\Auxiliary\Build\vcvars64.bat'
    if (Test-Path -LiteralPath $p) { $vcvars = $p; break }
  }
  if (-not $vcvars) {
    throw 'MSVC Build Tools not found (vcvars64.bat). Install VS 2022 C++ tools, then re-run offline.'
  }
  Write-Host "Loading MSVC env via $vcvars"
  $cmd = "`"$vcvars`" >NUL && set"
  $vars = & cmd.exe /c $cmd
  foreach ($line in $vars) {
    if ($line -match '^([^=]+)=(.*)$') {
      [Environment]::SetEnvironmentVariable($Matches[1], $Matches[2], 'Process')
    }
  }
  if (-not (Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    throw 'cl.exe still not on PATH after vcvars64'
  }
}

Write-Host "=== Offline jmwalletd runtime assemble ==="
Assert-NoProxyEnv

$StageDir = Assert-SafeDirectoryPath $StageDir 'StageDir'
$RuntimeDir = Assert-SafeDirectoryPath $RuntimeDir 'RuntimeDir'
$WorkDir = Assert-SafeDirectoryPath $WorkDir 'WorkDir'
foreach ($pair in @(@($StageDir, $RuntimeDir), @($StageDir, $WorkDir),
                    @($RuntimeDir, $StageDir), @($WorkDir, $StageDir),
                    @($RuntimeDir, $WorkDir), @($WorkDir, $RuntimeDir))) {
  if ((Test-IsUnder $pair[0] $pair[1]) -or $pair[0] -eq $pair[1]) {
    throw "StageDir, RuntimeDir, and WorkDir must be disjoint directories: $($pair[0]) vs $($pair[1])"
  }
}
if (-not (Test-Path -LiteralPath $StageDir -PathType Container)) {
  throw "StageDir not found: $StageDir"
}
Assert-NotReparsePoint $StageDir 'StageDir'
Write-Host "StageDir   : $StageDir"
Write-Host "WorkDir    : $WorkDir"
Write-Host "RuntimeDir : $RuntimeDir"

# --- Locate inputs (exactly one of each pinned source archive) ---
$pythonZip = Join-Path $StageDir 'python\python-3.11.9-embed-amd64.zip'
$getPip = Join-Path $StageDir 'python\get-pip.py'
$wheels = Join-Path $StageDir 'wheels'
$cmakeZip = Join-Path $StageDir 'tools\cmake-4.5.1-windows-x86_64.zip'
$sumsFile = Join-Path $StageDir 'SHA256SUMS'
$licensesDir = Join-Path $StageDir 'licenses'
$reqRuntime = Join-Path $wheels 'requirements-runtime.txt'
$reqTooling = Join-Path $wheels 'requirements-tooling.txt'
$shimSitecustomize = Join-Path $StageDir 'scripts\jmwalletd-windows-sitecustomize.py'
$shimFcntl = Join-Path $StageDir 'scripts\jmwalletd-windows-fcntl.py'
$shimPatch = Join-Path $StageDir 'scripts\patch-orderbook-watcher-windows.py'
$shimRewrite = Join-Path $StageDir 'scripts\rewrite-python-launcher-shebang.py'
$shimWalletOps = Join-Path $StageDir 'scripts\patch-jmwalletd-wallet-ops.py'
$shimInitHistory = Join-Path $StageDir 'scripts\jm-init-commitment-history.py'

# Exact archive names only (): no commit-substring matching, no
# "any secp256k1-*.zip". Extra archives in the stage abort via the
# pinned-manifest exact-set check below.
$jmZip = Get-Item -LiteralPath (Join-Path $StageDir "source\$JmSourceZip") -ErrorAction SilentlyContinue
if (-not $jmZip) {
  throw "Expected exact JoinMarket NG source zip source\$JmSourceZip (pinned $JmVersion commit $JmCommit) in the stage tree."
}
$secpZip = Get-Item -LiteralPath (Join-Path $StageDir "secp256k1\$SecpSourceZip") -ErrorAction SilentlyContinue
if (-not $secpZip) {
  throw "Expected exact secp256k1 source zip secp256k1\$SecpSourceZip in the stage tree. If the verified archive name differs, plug it into `$SecpSourceZip deliberately."
}

foreach ($p in @($pythonZip, $getPip, $cmakeZip, $reqRuntime, $reqTooling,
                 $shimSitecustomize, $shimFcntl, $shimPatch, $shimRewrite,
                 $shimWalletOps, $shimInitHistory)) {
  if (-not (Test-Path -LiteralPath $p -PathType Leaf)) {
    throw "Missing required stage file: $p"
  }
}
foreach ($d in @($wheels, $licensesDir)) {
  if (-not (Test-Path -LiteralPath $d -PathType Container)) {
    throw "Missing required stage directory: $d"
  }
  Assert-NotReparsePoint $d 'Stage input directory'
}
if (@(Get-ChildItem -LiteralPath $licensesDir -File -Recurse).Count -eq 0) {
  throw "Stage licenses directory is empty: $licensesDir"
}

# --- Mandatory integrity verification, before extraction or execution ---
if (-not $PinnedInputsFile) {
  if (-not $PSScriptRoot) {
    throw 'PinnedInputsFile was not set and $PSScriptRoot is empty; pass -PinnedInputsFile explicitly.'
  }
  $PinnedInputsFile = Join-Path $PSScriptRoot 'assemble-inputs.sha256'
}
if (-not (Test-Path -LiteralPath $PinnedInputsFile -PathType Leaf)) {
  throw @"
Repo-pinned input manifest not found: $PinnedInputsFile
Assemble refuses to run on unpinned inputs. Create the manifest from
verified upstream hashes (see scripts\assemble-inputs.sha256.example),
review it into the repo, and copy it from that reviewed checkout --
never generate it from the transferred payload itself.
"@
}
$pinnedFileHash = Get-Sha256 $PinnedInputsFile
Write-Host "Pinned inputs manifest: $PinnedInputsFile"
Write-Host "Pinned inputs manifest SHA-256: $pinnedFileHash"
if ($ExpectedPinnedInputsSha256) {
  if ($ExpectedPinnedInputsSha256.ToLowerInvariant() -ne $pinnedFileHash) {
    throw "Pinned inputs manifest digest mismatch.`n expected $($ExpectedPinnedInputsSha256.ToLowerInvariant())`n got      $pinnedFileHash"
  }
} elseif ($Release) {
  throw "-Release assemble requires -ExpectedPinnedInputsSha256 (the digest recorded in the reviewed repo/release checklist). Refusing a release assemble on an unverified trust anchor."
} else {
  Write-Warning "No -ExpectedPinnedInputsSha256 supplied (non-release assemble). Confirm the digest above matches the reviewed repo copy before trusting this assemble; -Release makes it mandatory."
}
$pinned = Read-Sha256Manifest $PinnedInputsFile 'Pinned inputs manifest'
if (-not (Test-Path -LiteralPath $sumsFile -PathType Leaf)) {
  throw "Stage SHA256SUMS is mandatory and missing: $sumsFile"
}
$staged = Read-Sha256Manifest $sumsFile 'Stage SHA256SUMS'
if ($staged.Count -ne $pinned.Count) {
  throw "Stage SHA256SUMS ($($staged.Count) entries) does not match the pinned manifest ($($pinned.Count) entries). Regenerate the stage manifest from the pinned one; partial manifests are refused."
}
foreach ($key in $pinned.Keys) {
  if (-not $staged.ContainsKey($key) -or $staged[$key].Hash -ne $pinned[$key].Hash) {
    throw "Stage SHA256SUMS disagrees with the pinned manifest for $($pinned[$key].Rel)."
  }
}

# Enumerate every actual input file; each must be pinned, and each pinned
# entry must exist. This is what makes the manifest complete rather than
# a spot-check: a dropped-in wheel or a swapped get-pip.py aborts here.
$inputRoots = @('python', 'wheels', 'source', 'secp256k1', 'tools', 'licenses')
$actual = @{}
foreach ($rootName in $inputRoots) {
  $rootPath = Join-Path $StageDir $rootName
  if (-not (Test-Path -LiteralPath $rootPath -PathType Container)) {
    throw "Missing required stage directory: $rootPath"
  }
  foreach ($item in (Get-ChildItem -LiteralPath $rootPath -Recurse -Force)) {
    if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
      throw "Stage input is a symlink/junction/reparse point, refusing: $($item.FullName)"
    }
    if ($item.PSIsContainer) { continue }
    $rel = $item.FullName.Substring($StageDir.Length + 1) -replace '\\', '/'
    $actual[$rel.ToLowerInvariant()] = $rel
  }
}
foreach ($item in (Get-ChildItem -LiteralPath (Join-Path $StageDir 'scripts') -Filter '*.py' -File -Force)) {
  if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
    throw "Stage script is a symlink/junction/reparse point, refusing: $($item.FullName)"
  }
  $rel = $item.FullName.Substring($StageDir.Length + 1) -replace '\\', '/'
  $actual[$rel.ToLowerInvariant()] = $rel
}
foreach ($key in $actual.Keys) {
  if (-not $pinned.ContainsKey($key)) {
    throw "Unpinned stage input file (not in the repo-pinned manifest), refusing: $($actual[$key])"
  }
}
foreach ($key in $pinned.Keys) {
  if (-not $actual.ContainsKey($key)) {
    throw "Pinned manifest entry missing from the stage tree: $($pinned[$key].Rel)"
  }
  $full = Join-Path $StageDir ($pinned[$key].Rel -replace '/', '\')
  $got = Get-Sha256 $full
  if ($got -ne $pinned[$key].Hash) {
    throw "Hash mismatch for $($pinned[$key].Rel)`n expected $($pinned[$key].Hash)`n got      $got"
  }
}
Write-Host "Verified $($pinned.Count) pinned stage inputs against the repo manifest."

# Wheels: hashed requirements, no sdists, and a 1:1 wheel/requirement match.
foreach ($item in (Get-ChildItem -LiteralPath $wheels -File -Force)) {
  if ($item.Name -in @('requirements-runtime.txt', 'requirements-tooling.txt')) { continue }
  if ($item.Extension -ne '.whl') {
    throw "Non-wheel file in wheels\ (source distributions execute build code and are refused here; keep sdists outside wheels\): $($item.Name)"
  }
}
$runtimePkgs = Assert-RequirementsHashed $reqRuntime `
  @('python-bitcointx', 'win32-setctime', 'importlib-metadata', 'zipp', 'lazy-importer') `
  @{ 'python-bitcointx' = '2.2.0' }
$toolingPkgs = Assert-RequirementsHashed $reqTooling `
  @('pip', 'setuptools', 'wheel', 'setuptools-scm') $null
$allPkgs = @{}
foreach ($map in @($runtimePkgs, $toolingPkgs)) {
  foreach ($name in $map.Keys) {
    if ($allPkgs.ContainsKey($name) -and $allPkgs[$name] -ne $map[$name]) {
      throw "Package $name is pinned to two different versions across the requirements files."
    }
    $allPkgs[$name] = $map[$name]
  }
}
$wheelPkgs = @{}
foreach ($item in (Get-ChildItem -LiteralPath $wheels -Filter '*.whl' -File)) {
  $parts = $item.BaseName -split '-'
  if ($parts.Count -lt 2) { throw "Unparseable wheel filename: $($item.Name)" }
  $name = ($parts[0].ToLowerInvariant() -replace '[_.]', '-')
  $version = $parts[1]
  if (-not $allPkgs.ContainsKey($name)) {
    throw "Wheel $($item.Name) has no matching hashed requirement; refusing to install unlisted code."
  }
  if ($allPkgs[$name] -ne $version) {
    throw "Wheel $($item.Name) is version $version but the hashed requirements pin $name==$($allPkgs[$name])."
  }
  $wheelPkgs[$name] = $true
}
foreach ($name in $allPkgs.Keys) {
  if (-not $wheelPkgs.ContainsKey($name)) {
    throw "Hashed requirement $name==$($allPkgs[$name]) has no wheel in wheels\."
  }
}
Write-Host "Hashed requirements OK: $($runtimePkgs.Count) runtime + $($toolingPkgs.Count) tooling packages, all wheel-backed."

# Refuse to assemble over a runtime that has been used (wallet/JM data) or
# that carries unknown top-level payload from some earlier experiment.
if (Test-Path -LiteralPath $RuntimeDir) {
  Assert-NotReparsePoint $RuntimeDir 'RuntimeDir'
  $knownTop = @('python', 'licenses', 'scripts', 'SOURCE.txt', 'ASSEMBLE-MANIFEST.txt',
                'start-jmwalletd-loopback.cmd', 'start-orderbook-watcher-loopback.cmd', 'data')
  foreach ($item in (Get-ChildItem -LiteralPath $RuntimeDir -Force)) {
    if ($item.Name -notin $knownTop) {
      throw "RuntimeDir contains unknown top-level entry '$($item.Name)'. Assemble into a fresh directory so stale payload cannot ship."
    }
  }
  $existingData = Join-Path $RuntimeDir 'data'
  if ((Test-Path -LiteralPath $existingData) -and
      @(Get-ChildItem -LiteralPath $existingData -Recurse -Force -File).Count -gt 0) {
    throw "RuntimeDir\data is not empty (the runtime has been run). Move that data aside or assemble into a fresh -RuntimeDir; wallet/JM data must never be carried into a fresh runtime."
  }
}

Import-VsDevEnvironment
# WorkDir must contain only known assemble subdirs, each removed with
# nested-reparse refusal; unknown content aborts ().
if (Test-Path -LiteralPath $WorkDir) {
  Assert-NotReparsePoint $WorkDir 'WorkDir'
  foreach ($item in (Get-ChildItem -LiteralPath $WorkDir -Force)) {
    if ($item.Name -notin @('cmake', 'cmake-extract', 'secp256k1-src', 'joinmarket-ng-src')) {
      throw "WorkDir contains unknown entry '$($item.Name)'. Assemble with a fresh dedicated -WorkDir so stale payload cannot merge into build tooling."
    }
    Remove-TreeChecked $item.FullName 'WorkDir entry'
  }
}
New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null
New-Item -ItemType Directory -Force -Path $RuntimeDir | Out-Null

# Offline pip posture for every child process below.
$env:PIP_NO_INDEX = '1'
$env:PIP_DISABLE_PIP_VERSION_CHECK = '1'
$env:PYTHONNOUSERSITE = '1'
$env:PYTHONDONTWRITEBYTECODE = '1'

# --- Tooling: portable CMake from the verified stage zip (always fresh) ---
$cmakeRoot = Join-Path $WorkDir 'cmake'
$cmakeExtract = Join-Path $WorkDir 'cmake-extract'
New-FreshEmptyDir $cmakeExtract 'CMake extraction dir'
Write-Host "Extracting portable CMake from verified zip..."
Expand-ZipSafely $cmakeZip $cmakeExtract
$extracted = @(Get-ChildItem -LiteralPath $cmakeExtract -Directory)
if ($extracted.Count -ne 1 -or $extracted[0].Name -ne 'cmake-4.5.1-windows-x86_64') {
  throw 'CMake extract failed (expected exactly the cmake-4.5.1-windows-x86_64 top-level directory)'
}
Move-Item -LiteralPath $extracted[0].FullName -Destination $cmakeRoot
Remove-TreeChecked $cmakeExtract 'CMake extraction dir'
$cmake = Join-Path $cmakeRoot 'bin\cmake.exe'
if (-not (Test-Path -LiteralPath $cmake -PathType Leaf)) { throw "cmake.exe missing at $cmake" }

# --- Embedded Python (zip hash-verified above) ---
$pyRoot = Join-Path $RuntimeDir 'python'
Write-Host "Preparing embeddable CPython 3.11.9 at $pyRoot"
New-FreshEmptyDir $pyRoot 'Embedded Python dir'
Expand-ZipSafely $pythonZip $pyRoot

$pth = Get-ChildItem -LiteralPath $pyRoot -Filter 'python*._pth' -File | Select-Object -First 1
if (-not $pth) { throw 'python*._pth not found in embeddable package' }
$pthText = @(
  'python311.zip'
  '.'
  'Lib\site-packages'
  'import site'
) -join "`r`n"
Set-Content -LiteralPath $pth.FullName -Value $pthText -Encoding ASCII

# Windows shims (hash-verified stage copies; missing shim = broken daemon,
# so fail instead of warning).
Copy-Item -LiteralPath $shimSitecustomize -Destination (Join-Path $pyRoot 'sitecustomize.py') -Force
Write-Host "Installed sitecustomize.py (Windows os.fchmod shim)"
$sitePackages = Join-Path $pyRoot 'Lib\site-packages'
New-Item -ItemType Directory -Force -Path $sitePackages | Out-Null
Copy-Item -LiteralPath $shimFcntl -Destination (Join-Path $sitePackages 'fcntl.py') -Force
Write-Host "Installed fcntl.py (Windows flock shim)"

$python = Join-Path $pyRoot 'python.exe'
if (-not (Test-Path -LiteralPath $python -PathType Leaf)) { throw 'python.exe missing' }

# Bootstrap pip offline. get-pip.py was hash-verified against the pinned
# manifest above before this first execution of staged code.
Write-Host "Bootstrapping pip (offline, verified get-pip.py)..."
& $python $getPip --no-index --find-links $wheels --no-warn-script-location
if ($LASTEXITCODE -ne 0) { throw "get-pip.py failed with exit $LASTEXITCODE" }

Write-Host "Installing build tooling (offline, --require-hashes)..."
& $python -m pip install --no-index --no-cache-dir --find-links $wheels `
  --require-hashes -r $reqTooling
if ($LASTEXITCODE -ne 0) { throw "pip tooling install failed" }

Write-Host "Installing runtime wheels (offline, --require-hashes)..."
& $python -m pip install --no-index --no-cache-dir --find-links $wheels `
  --require-hashes -r $reqRuntime
if ($LASTEXITCODE -ne 0) { throw "runtime requirements install failed" }

# --- secp256k1.dll (MSVC + verified CMake + verified source zip) ---
$secpSrcParent = Join-Path $WorkDir 'secp256k1-src'
New-FreshEmptyDir $secpSrcParent 'secp256k1 extraction dir'
Expand-ZipSafely $secpZip.FullName $secpSrcParent
$secpTop = @(Get-ChildItem -LiteralPath $secpSrcParent -Force)
if ($secpTop.Count -ne 1 -or -not $secpTop[0].PSIsContainer -or $secpTop[0].Name -ne $SecpSourceTopDir) {
  throw "secp256k1 source zip must contain exactly the pinned top-level directory $SecpSourceTopDir"
}
$secpSource = $secpTop[0]
$secpBuild = Join-Path $secpSource.FullName 'build'

Write-Host "Configuring secp256k1 (pinned upstream Windows commit)..."
& $cmake -S $secpSource.FullName -B $secpBuild `
  -DBUILD_SHARED_LIBS=ON `
  -DSECP256K1_ENABLE_MODULE_RECOVERY=ON `
  -DSECP256K1_ENABLE_MODULE_ECDH=ON `
  -DSECP256K1_BUILD_TESTS=OFF `
  -DSECP256K1_BUILD_BENCHMARK=OFF `
  -DSECP256K1_BUILD_EXHAUSTIVE_TESTS=OFF
if ($LASTEXITCODE -ne 0) { throw "cmake configure secp256k1 failed" }

Write-Host "Building secp256k1 Release..."
& $cmake --build $secpBuild --config Release
if ($LASTEXITCODE -ne 0) { throw "cmake build secp256k1 failed" }

$secpDll = Get-ChildItem -LiteralPath $secpBuild -Recurse -Filter '*secp256k1*.dll' -File | Select-Object -First 1
if (-not $secpDll) { throw 'secp256k1.dll not produced' }
$scriptsDir = Join-Path $pyRoot 'Scripts'
New-Item -ItemType Directory -Force -Path $scriptsDir | Out-Null
Copy-Item -LiteralPath $secpDll.FullName -Destination (Join-Path $scriptsDir 'secp256k1.dll') -Force
Copy-Item -LiteralPath $secpDll.FullName -Destination (Join-Path $pyRoot 'secp256k1.dll') -Force
Write-Host "Installed secp256k1.dll -> $scriptsDir and $pyRoot"

# --- JoinMarket NG packages from the verified source zip ---
# The zip is pinned by commit name and hash-verified above; this script
# does not check an upstream signature on the archive.
$jmParent = Join-Path $WorkDir 'joinmarket-ng-src'
New-FreshEmptyDir $jmParent 'JoinMarket extraction dir'
Expand-ZipSafely $jmZip.FullName $jmParent -AllowInTreeNonPackageSymlinks
$jmTop = @(Get-ChildItem -LiteralPath $jmParent -Force)
if ($jmTop.Count -ne 1 -or -not $jmTop[0].PSIsContainer -or $jmTop[0].Name -ne $JmSourceTopDir) {
  throw "JoinMarket NG source zip must contain exactly the pinned top-level directory $JmSourceTopDir (got: $($jmTop.Name -join ', ')). If the verified 0.45.0 archive layout differs, plug `$Jm045SourceTopDir deliberately."
}
$jmRoot = $jmTop[0]

$env:SETUPTOOLS_SCM_PRETEND_VERSION = $JmPretendVersion
$env:SETUPTOOLS_SCM_PRETEND_VERSION_FOR_JMWALLETD = $JmPretendVersion

$pkgs = @('jmcore', 'jmwallet', 'jmwalletd', 'maker', 'taker', 'tumbler', 'orderbook_watcher')
foreach ($pkg in $pkgs) {
  $path = Join-Path $jmRoot.FullName $pkg
  if (-not (Test-Path -LiteralPath $path -PathType Container)) { throw "Missing package dir: $path" }
  Write-Host "Installing $pkg from verified local source (--no-deps --no-build-isolation, offline)..."
  & $python -m pip install --no-index --no-cache-dir --find-links $wheels `
    --no-deps --no-build-isolation $path
  if ($LASTEXITCODE -ne 0) { throw "pip install $pkg failed" }
}

# Windows: patch orderbook_watcher signal handlers (ProactorEventLoop).
# Both files are required; a silently unpatched watcher dies at startup.
$obMain = Join-Path $sitePackages 'orderbook_watcher\main.py'
if (-not (Test-Path -LiteralPath $obMain -PathType Leaf)) {
  throw "orderbook_watcher main.py missing at $obMain (pip install failed?)"
}
Write-Host "Patching orderbook_watcher for Windows signal handlers..."
& $python $shimPatch $obMain
if ($LASTEXITCODE -ne 0) { throw "orderbook_watcher Windows patch failed" }

# Creation-height patch (): pinned shim, applied to the
# installed wallet_ops.py and verified with --check. Its anchors fail
# closed if upstream changed (recheck on the 0.45.0 re-pin: if upstream
# fixed creation-height handling, delete the shim deliberately instead
# of carrying an orphaned patch across the bump).
$walletOps = Join-Path $sitePackages 'jmwalletd\wallet_ops.py'
if (-not (Test-Path -LiteralPath $walletOps -PathType Leaf)) {
  throw "jmwalletd wallet_ops.py missing at $walletOps (pip install failed?)"
}
Write-Host "Patching jmwalletd wallet_ops creation-height handling..."
& $python $shimWalletOps $walletOps
if ($LASTEXITCODE -ne 0) { throw "wallet_ops creation-height patch failed (anchor drift? see docs/REPIN_0.45.0.md)" }
& $python $shimWalletOps --check $walletOps
if ($LASTEXITCODE -ne 0) { throw "wallet_ops creation-height patch --check failed" }

# Commitment-history initializer ships inside the runtime (hash-verified
# stage copy) so staging can verify it against the repo copy.
$runtimeScripts = Join-Path $RuntimeDir 'scripts'
New-FreshEmptyDir $runtimeScripts 'Runtime scripts dir'
Copy-Item -LiteralPath $shimInitHistory -Destination (Join-Path $runtimeScripts 'jm-init-commitment-history.py') -Force
Write-Host "Installed scripts\jm-init-commitment-history.py"

# Upstream jmwalletd has no __main__.py (console entry is jmwalletd.cli:main).
$jmPkgDir = Join-Path $sitePackages 'jmwalletd'
if (-not (Test-Path -LiteralPath $jmPkgDir -PathType Container)) {
  throw "jmwalletd package not found at $jmPkgDir (pip install failed?)"
}
Set-Content -LiteralPath (Join-Path $jmPkgDir '__main__.py') -Encoding ASCII -Value @"
import sys

from jmwalletd.cli import main

if __name__ == '__main__':
    sys.exit(main())
"@
Write-Host "Installed jmwalletd\__main__.py (python -m jmwalletd shim)"

$jmwalletdCmd = Join-Path $scriptsDir 'jmwalletd.exe'
$obWatcherCmd = Join-Path $scriptsDir 'jm-orderbook-watcher.exe'
foreach ($launcher in @($jmwalletdCmd, $obWatcherCmd)) {
  if (-not (Test-Path -LiteralPath $launcher -PathType Leaf)) {
    throw "Console launcher missing after install: $launcher"
  }
  Write-Host "Rewriting portable shebang: $launcher"
  & $python $shimRewrite --rewrite $launcher
  if ($LASTEXITCODE -ne 0) { throw "shebang rewrite failed for $launcher" }
}
& $python $shimRewrite --check $jmwalletdCmd $obWatcherCmd
if ($LASTEXITCODE -ne 0) {
  throw "Scripts launchers still embed an absolute shebang after rewrite"
}

# Licenses: replace wholesale so stale license files cannot linger.
$licDst = Join-Path $RuntimeDir 'licenses'
New-FreshEmptyDir $licDst 'Runtime licenses dir'
Copy-Item -Path (Join-Path $licensesDir '*') -Destination $licDst -Recurse -Force
Set-Content -LiteralPath (Join-Path $RuntimeDir 'SOURCE.txt') -Encoding ASCII -Value @"
JoinMarket NG $JmVersion
commit $JmCommit
Corresponding source zip remains in the stage tree:
  source\$JmSourceZip
secp256k1 pin: $SecpCommit
python-bitcointx: 2.2.0 (LGPL-3.0) wheel in stage; keep the sdist with the
stage tree outside wheels\ for corresponding-source obligations.
This runtime is a SEPARATE program from the Velum Wallet GUI.
"@
Set-Content -LiteralPath (Join-Path $RuntimeDir 'ASSEMBLE-MANIFEST.txt') -Encoding ASCII -Value @"
Offline assemble provenance (no machine paths recorded).
Pinned inputs manifest SHA-256: $pinnedFileHash
Pinned input files verified: $($pinned.Count)
JoinMarket NG: $JmVersion commit $JmCommit
secp256k1 pin: $SecpCommit
CPython embeddable: 3.11.9
python-bitcointx: 2.2.0
pip installs: offline, --require-hashes (requirements-runtime.txt,
requirements-tooling.txt in the stage wheels directory).
"@

# Smoke import check (no network)
Write-Host "Smoke-import check..."
& $python -c "import bitcointx; import fcntl; import jmwalletd; import orderbook_watcher; print('bitcointx', getattr(bitcointx,'__version__', '?')); print('jmwalletd import OK'); print('orderbook_watcher import OK')"
if ($LASTEXITCODE -ne 0) { throw 'Smoke import failed (bitcointx/jmwalletd/orderbook_watcher)' }

# Helper start scripts for manual loopback debugging only. They are NOT
# part of the installer payload (the stage script excludes them), they run
# jmwalletd without TLS, and they write data under this runtime tree --
# never use them with a wallet holding real funds.
$startCmd = Join-Path $RuntimeDir 'start-jmwalletd-loopback.cmd'
Set-Content -LiteralPath $startCmd -Encoding ASCII -Value @"
@echo off
setlocal
REM MANUAL DEBUG ONLY: loopback, no TLS, data under %~dp0data.
REM Never use with a wallet holding real funds. The GUI starts its own
REM supervised daemon; this helper exists for offline smoke tests.
set PYTHONHOME=%~dp0python
set PATH=%~dp0python;%~dp0python\Scripts;%PATH%
"%~dp0python\python.exe" -m jmwalletd.cli --no-tls --data-dir "%~dp0data" %*
"@

$startOb = Join-Path $RuntimeDir 'start-orderbook-watcher-loopback.cmd'
Set-Content -LiteralPath $startOb -Encoding ASCII -Value @"
@echo off
setlocal
REM MANUAL DEBUG ONLY: loopback orderbook watcher. The GUI starts its own
REM supervised watcher after Tor; do not expose beyond 127.0.0.1.
set PYTHONHOME=%~dp0python
set PATH=%~dp0python;%~dp0python\Scripts;%PATH%
set ORDERBOOK_WATCHER__HTTP_HOST=127.0.0.1
set ORDERBOOK_WATCHER__HTTP_PORT=8000
"%~dp0python\python.exe" -m orderbook_watcher.main %*
"@

New-Item -ItemType Directory -Force -Path (Join-Path $RuntimeDir 'data') | Out-Null

Write-Host ""
Write-Host "DONE. Portable runtime at: $RuntimeDir"
Write-Host "Entry: $RuntimeDir\python\Scripts\jmwalletd.exe"
Write-Host "Orderbook: $RuntimeDir\python\Scripts\jm-orderbook-watcher.exe (loopback 127.0.0.1:8000)"
Write-Host "This script did not start the daemon and did not use the internet."
Write-Host "Note: data\ is empty now. If you smoke-run this runtime, data\ will"
Write-Host "hold wallet/JM state and the installer stage script will refuse it."
