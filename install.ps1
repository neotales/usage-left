<#
.SYNOPSIS
  Install usage-left from GitHub Releases.
.DESCRIPTION
  Supports Windows (PowerShell 5.1+ and 7+) as well as Linux and macOS (PowerShell 7+).
  Downloads over HTTPS (TLS 1.2+), verifies SHA256SUMS.txt before extraction, rejects
  zip-slip paths and symlinks, installs to <BinDir>\usage-left.exe (default:
  ~/AppData/Local/Programs/bin on Windows, ~/.local/bin on Unix; respects XDG_BIN_HOME
  and legacy -InstallDir <prefix>\bin), and optionally updates the Windows User Path
  without expanding %VAR% entries.
#>
[CmdletBinding()]
param(
  [string]$Version,
  [string]$BinDir,
  [string]$InstallDir,
  [ValidateSet('', 'glibc', 'musl')]
  [string]$Libc = '',
  [string]$ReleaseBase,
  [string]$LatestUrl,
  [switch]$NoModifyPath,
  [switch]$Help
)

# Save caller's preferences so `irm ... | iex` never permanently mutates the
# interactive shell; restored in the top-level finally block below.
$script:SavedErrorActionPreference = $ErrorActionPreference
$script:SavedProgressPreference = $ProgressPreference
$script:SavedPSNativeCommandUseErrorActionPreference = $null
$script:HasPSNativeCommandUseErrorActionPreference = $false
$nativePrefVar = Get-Variable -Name PSNativeCommandUseErrorActionPreference -ErrorAction SilentlyContinue
if ($null -ne $nativePrefVar) {
  $script:HasPSNativeCommandUseErrorActionPreference = $true
  $script:SavedPSNativeCommandUseErrorActionPreference = $nativePrefVar.Value
}
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
if ($script:HasPSNativeCommandUseErrorActionPreference) {
  $PSNativeCommandUseErrorActionPreference = $true
}

$DefaultReleaseBase = 'https://github.com/vaelworks/usage-left/releases/download'
$DefaultLatestUrl = 'https://raw.githubusercontent.com/vaelworks/usage-left/dev/latest.txt'
$BinName = 'usage-left'
$MaxTagLen = 80
$MaxArchiveBytes = 104857600
$MaxExtractedBytes = 134217728
$MaxEntries = 256

function Write-Usage {
  Write-Host @'
Usage: install.ps1 [options]

Install usage-left from GitHub Releases into your bin directory.
Windows: PowerShell 5.1+ and 7+. Linux / macOS: PowerShell 7+.
Downloads use HTTPS (TLS 1.2+) and verify SHA256SUMS.txt before extraction.

Options:
  -Version <tag>         Release tag (e.g. v0.0.0-alpha.1 or 0.0.0-alpha.1).
                         Default: latest.txt
  -BinDir <dir>          Direct bin directory (overrides -InstallDir and XDG_BIN_HOME;
                         default: ~/AppData/Local/Programs/bin on Windows, ~/.local/bin on Unix)
  -InstallDir <dir>      Install prefix; binary goes into <dir>/bin
  -Libc <glibc|musl>     Linux libc flavor (default: auto-detect)
  -ReleaseBase <url>     Override release download base URL
  -LatestUrl <url>       Override latest.txt URL
  -NoModifyPath          Do not modify User Path (Windows) or print PATH hint (Unix)
  -Help                  Show this help and exit

Environment overrides:
  USAGE_LEFT_VERSION          Same as -Version
  USAGE_LEFT_BIN_DIR          Same as -BinDir (direct bin directory)
  USAGE_LEFT_INSTALL_DIR      Same as -InstallDir (prefix; installs to <dir>/bin)
  XDG_BIN_HOME                Fallback bin directory when -BinDir/-InstallDir are unset
  USAGE_LEFT_LIBC             Same as -Libc (glibc or musl)
  USAGE_LEFT_RELEASE_BASE     Same as -ReleaseBase
  USAGE_LEFT_LATEST_URL       Same as -LatestUrl
  USAGE_LEFT_NO_MODIFY_PATH=1 Same as -NoModifyPath

Examples:
  irm https://raw.githubusercontent.com/vaelworks/usage-left/dev/install.ps1 | iex
  & ([scriptblock]::Create((irm https://raw.githubusercontent.com/vaelworks/usage-left/dev/install.ps1))) -Version v0.0.0-alpha.1
'@
}

function Test-OnWindows {
  if ($env:OS -eq 'Windows_NT') { return $true }
  if ($PSVersionTable.PSEdition -eq 'Desktop') { return $true }
  $isWin = Get-Variable -Name IsWindows -ErrorAction SilentlyContinue
  return ($null -ne $isWin -and [bool]$isWin.Value)
}

function Enable-Tls12 {
  # PS 5.1 path: ServicePointManager is honoured. PS 7+ HttpClient ignores it,
  # so Invoke-DownloadFile additionally passes -SslProtocol when available.
  $protocols = [Net.SecurityProtocolType]::Tls12
  foreach ($name in [enum]::GetNames([Net.SecurityProtocolType])) {
    if ($name -eq 'Tls13') {
      $protocols = $protocols -bor [Net.SecurityProtocolType]::Tls13
    }
  }
  try { [Net.ServicePointManager]::SecurityProtocol = $protocols } catch {}
}

function Assert-SafeUrl([string]$Url) {
  if ($Url -match '^https://') { return }
  if ($Url -match '^http://(127\.0\.0\.1|localhost)(:\d+)?/') { return }
  throw "usage-left: refusing non-HTTPS URL: $Url"
}

function Invoke-DownloadFile([string]$Url, [string]$OutFile, [int64]$MaxBytes) {
  Assert-SafeUrl $Url
  $params = @{
    Uri     = $Url
    OutFile = $OutFile
  }
  if ($PSVersionTable.PSVersion.Major -lt 6) {
    $params['UseBasicParsing'] = $true
  }
  # PS 7+ uses HttpClient and ignores ServicePointManager; use -SslProtocol
  # on HTTPS URLs when Invoke-WebRequest supports it. Resolve the parameter's
  # actual enum type (it may be non-[Flags] or Nullable<T>).
  $iwrParams = (Get-Command Invoke-WebRequest -ErrorAction SilentlyContinue).Parameters
  if ($Url -match '^https://' -and $null -ne $iwrParams -and $iwrParams.ContainsKey('SslProtocol')) {
    $paramType = $iwrParams['SslProtocol'].ParameterType
    $underlying = [System.Nullable]::GetUnderlyingType($paramType)
    if ($null -ne $underlying) {
      $paramType = $underlying
    }
    $hasFlags = $paramType.IsDefined([System.FlagsAttribute], $false)
    $sslNames = [enum]::GetNames($paramType)
    $tls12 = [enum]::Parse($paramType, 'Tls12')
    if ($hasFlags -and ($sslNames -contains 'Tls13')) {
      $tls13 = [enum]::Parse($paramType, 'Tls13')
      $params['SslProtocol'] = [enum]::ToObject($paramType, ($tls12 -bor $tls13))
    } else {
      $params['SslProtocol'] = $tls12
    }
  }
  Invoke-WebRequest @params
  $len = (Get-Item -LiteralPath $OutFile).Length
  if ($len -gt $MaxBytes) {
    throw "usage-left: downloaded file from $Url exceeds size limit ($MaxBytes bytes)"
  }
}

function Resolve-Tag([string]$Raw) {
  $trimmed = $Raw.Trim()
  if ([string]::IsNullOrWhiteSpace($trimmed)) {
    throw 'usage-left: release version is empty'
  }
  if ($trimmed.Length -gt $MaxTagLen) {
    throw 'usage-left: release version is too long'
  }
  if (-not $trimmed.StartsWith('v')) {
    $trimmed = "v$trimmed"
  }
  if ($trimmed -notmatch '^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$') {
    throw "usage-left: invalid release version: $trimmed"
  }
  return $trimmed
}

function Get-TargetInfo([bool]$OnWindows, [string]$LibcChoice) {
  $os = ''
  $ext = 'tar.gz'
  $binSuffix = ''
  $isMacOSVar = Get-Variable -Name IsMacOS -ErrorAction SilentlyContinue
  $isMacOSPlatform = ($null -ne $isMacOSVar -and [bool]$isMacOSVar.Value)
  if ($OnWindows) {
    $os = 'windows'
    $ext = 'zip'
    $binSuffix = '.exe'
  } elseif ($isMacOSPlatform) {
    $os = 'macos'
  } else {
    $os = 'linux'
  }

  $rawArch = ''
  try {
    $rawArch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
  } catch {
    $rawArch = $env:PROCESSOR_ARCHITECTURE
  }

  $arch = switch -Regex ($rawArch.ToLowerInvariant()) {
    '^(x64|amd64|x86_64)$' { 'amd64' }
    '^(x86|i686|i386)$'    { 'amd32' }
    '^(arm64|aarch64)$'    { 'arm64' }
    '^(arm|armv7.*)$'      { 'arm32' }
    default { throw "usage-left: unsupported architecture: $rawArch" }
  }

  $libcSuffix = ''
  if ($os -eq 'linux') {
    $resolvedLibc = $LibcChoice
    if ([string]::IsNullOrWhiteSpace($resolvedLibc)) {
      $resolvedLibc = 'glibc'
      if (Test-Path -LiteralPath '/etc/alpine-release') {
        $resolvedLibc = 'musl'
      }
      if ($resolvedLibc -eq 'glibc') {
        try {
          $lddOut = & ldd --version 2>$null | Out-String
          if ($lddOut -match 'musl') { $resolvedLibc = 'musl' }
        } catch {}
      }
    }
    if ($resolvedLibc -eq 'musl' -and $arch -ne 'amd64' -and $arch -ne 'arm64') {
      throw "usage-left: musl artifacts are published for linux amd64/arm64; use -Libc glibc on $arch"
    }
    $libcSuffix = "-$resolvedLibc"
  }

  return @{
    Os         = $os
    Arch       = $arch
    LibcSuffix = $libcSuffix
    Ext        = $ext
    BinSuffix  = $binSuffix
  }
}

function Assert-Checksum([string]$SumsPath, [string]$ArchivePath, [string]$AssetName) {
  $expected = $null
  foreach ($line in Get-Content -LiteralPath $SumsPath) {
    if ($line -match '^\s*([0-9A-Fa-f]{64})\s+\*?(.+?)\s*$') {
      if ($Matches[2] -eq $AssetName) {
        $expected = $Matches[1].ToLowerInvariant()
        break
      }
    }
  }
  if (-not $expected) {
    throw "usage-left: checksum for $AssetName not found in SHA256SUMS.txt"
  }
  $actual = (Get-FileHash -LiteralPath $ArchivePath -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($actual -ne $expected) {
    throw "usage-left: SHA-256 mismatch for $AssetName (expected $expected, got $actual)"
  }
}

function Expand-SafeZip([string]$ZipPath, [string]$DestDir) {
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $destFull = [System.IO.Path]::GetFullPath($DestDir)
  if (-not $destFull.EndsWith([System.IO.Path]::DirectorySeparatorChar)) {
    $destFull += [System.IO.Path]::DirectorySeparatorChar
  }

  $zip = [System.IO.Compression.ZipFile]::OpenRead($ZipPath)
  try {
    if ($zip.Entries.Count -gt $MaxEntries) {
      throw "usage-left: zip contains too many entries (>$MaxEntries)"
    }
    [int64]$totalBytes = 0
    $buffer = New-Object byte[] 65536
    foreach ($entry in $zip.Entries) {
      if ([string]::IsNullOrEmpty($entry.Name)) { continue }
      $entryPath = $entry.FullName
      # Refuse absolute, drive-qualified, or traversal paths (zip-slip).
      if ($entryPath -match '^[/\\]' -or $entryPath -match '^[A-Za-z]:' -or $entryPath -match '(^|[/\\])\.\.([/\\]|$)') {
        throw "usage-left: refusing unsafe zip path: $($entry.FullName)"
      }
      # Refuse Unix symlink entries (file type 0xA000 in external attributes).
      $unixMode = ($entry.ExternalAttributes -shr 16) -band 0xF000
      if ($unixMode -eq 0xA000) {
        throw "usage-left: refusing zip symlink entry: $($entry.FullName)"
      }
      $targetPath = [System.IO.Path]::GetFullPath((Join-Path $DestDir $entry.FullName))
      if (-not $targetPath.StartsWith($destFull, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "usage-left: refusing unsafe zip path: $($entry.FullName)"
      }
      $parent = [System.IO.Path]::GetDirectoryName($targetPath)
      if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
      }
      if ((Get-Item -LiteralPath $parent).Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
        throw "usage-left: refusing zip entry under reparse point: $($entry.FullName)"
      }
      if (Test-Path -LiteralPath $targetPath) {
        if ((Get-Item -LiteralPath $targetPath).Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
          throw "usage-left: refusing zip entry overwriting reparse point: $($entry.FullName)"
        }
      }
      $inStream = $entry.Open()
      try {
        $outStream = [System.IO.File]::Open($targetPath, [System.IO.FileMode]::Create, [System.IO.FileAccess]::Write)
        try {
          # Enforce the cap on ACTUAL bytes copied, not only declared Length.
          while (($read = $inStream.Read($buffer, 0, $buffer.Length)) -gt 0) {
            $totalBytes += $read
            if ($totalBytes -gt $MaxExtractedBytes) {
              throw "usage-left: extracted zip size exceeds cap ($MaxExtractedBytes bytes)"
            }
            $outStream.Write($buffer, 0, $read)
          }
        } finally {
          $outStream.Dispose()
        }
      } finally {
        $inStream.Dispose()
      }
    }
  } finally {
    $zip.Dispose()
  }
}

function Assert-SafeTar([string]$ArchivePath) {
  $names = @(& tar -tzf $ArchivePath)
  if ($LASTEXITCODE -ne 0) { throw 'usage-left: tar listing failed' }
  if ($names.Count -gt $MaxEntries) {
    throw "usage-left: tar contains too many entries (>$MaxEntries)"
  }
  foreach ($name in $names) {
    if ([string]::IsNullOrWhiteSpace($name)) { continue }
    if ($name -match '^[/\\]' -or $name -match '^[A-Za-z]:' -or $name -match '(^|[/\\])\.\.([/\\]|$)') {
      throw "usage-left: refusing unsafe tar path: $name"
    }
  }
  $verbose = @(& tar -tvzf $ArchivePath)
  if ($LASTEXITCODE -ne 0) { throw 'usage-left: tar listing failed' }
  foreach ($line in $verbose) {
    if ([string]::IsNullOrWhiteSpace($line)) { continue }
    $first = $line.Substring(0, 1)
    if ($first -ne '-' -and $first -ne 'd') {
      throw "usage-left: refusing tar containing non-regular entry: $line"
    }
  }
}

function Add-WindowsUserPath([string]$BinDir) {
  $normalizedTarget = $BinDir.TrimEnd('\')
  $regKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
  if ($null -ne $regKey) {
    try {
      # DoNotExpandEnvironmentNames preserves literal %VAR% entries.
      $current = $regKey.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
      $parts = @($current -split ';' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
      $inRegistry = $false
      foreach ($p in $parts) {
        if ($p.TrimEnd('\').Equals($normalizedTarget, [System.StringComparison]::OrdinalIgnoreCase)) {
          $inRegistry = $true
          break
        }
      }
      if (-not $inRegistry) {
        $updated = if ([string]::IsNullOrEmpty($current)) { $BinDir } else { "$current;$BinDir" }
        $regKey.SetValue('Path', $updated, [Microsoft.Win32.RegistryValueKind]::ExpandString)
        Write-Host "usage-left: added $BinDir to User Path (restart terminal to pick it up)"
      }
    } finally {
      $regKey.Dispose()
    }
  }
  # Update the current process too, so the binary is usable immediately.
  $inProcess = $false
  foreach ($p in @($env:Path -split ';')) {
    if (-not [string]::IsNullOrWhiteSpace($p) -and $p.TrimEnd('\').Equals($normalizedTarget, [System.StringComparison]::OrdinalIgnoreCase)) {
      $inProcess = $true
      break
    }
  }
  if (-not $inProcess) {
    $env:Path = if ([string]::IsNullOrEmpty($env:Path)) { $BinDir } else { "$($env:Path);$BinDir" }
  }
  # Broadcast WM_SETTINGCHANGE so new shells pick up the User Path. Best-effort:
  # a broadcast failure must never fail the install.
  try {
    if ($null -eq ([System.Management.Automation.PSTypeName]'UsageLeft.NativeMethods').Type) {
      Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace UsageLeft {
  public static class NativeMethods {
    [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Auto)]
    public static extern IntPtr SendMessageTimeout(IntPtr hWnd, uint msg, UIntPtr wParam, string lParam, uint fuFlags, uint uTimeout, out UIntPtr lpdwResult);
  }
}
'@
    }
    $result = [UIntPtr]::Zero
    [void][UsageLeft.NativeMethods]::SendMessageTimeout([IntPtr]0xFFFF, 0x001A, [UIntPtr]::Zero, 'Environment', 2, 5000, [ref]$result)
  } catch {}
}

try {
if ($Help) {
  Write-Usage
  return
}

$onWindows = Test-OnWindows
Enable-Tls12

if ([string]::IsNullOrWhiteSpace($Version)) { $Version = $env:USAGE_LEFT_VERSION }
if ([string]::IsNullOrWhiteSpace($BinDir)) { $BinDir = $env:USAGE_LEFT_BIN_DIR }
if ([string]::IsNullOrWhiteSpace($InstallDir)) { $InstallDir = $env:USAGE_LEFT_INSTALL_DIR }
if ([string]::IsNullOrWhiteSpace($Libc)) { $Libc = $env:USAGE_LEFT_LIBC }
if ([string]::IsNullOrWhiteSpace($ReleaseBase)) {
  $ReleaseBase = if (-not [string]::IsNullOrWhiteSpace($env:USAGE_LEFT_RELEASE_BASE)) { $env:USAGE_LEFT_RELEASE_BASE } else { $DefaultReleaseBase }
}
if ([string]::IsNullOrWhiteSpace($LatestUrl)) {
  $LatestUrl = if (-not [string]::IsNullOrWhiteSpace($env:USAGE_LEFT_LATEST_URL)) { $env:USAGE_LEFT_LATEST_URL } else { $DefaultLatestUrl }
}
if (-not $NoModifyPath -and ($env:USAGE_LEFT_NO_MODIFY_PATH -eq '1' -or $env:USAGE_LEFT_NO_MODIFY_PATH -eq 'true')) {
  $NoModifyPath = $true
}

if (-not [string]::IsNullOrWhiteSpace($BinDir)) {
  $resolvedBinDir = $BinDir
} elseif (-not [string]::IsNullOrWhiteSpace($InstallDir)) {
  $resolvedBinDir = Join-Path $InstallDir 'bin'
} elseif (-not [string]::IsNullOrWhiteSpace($env:XDG_BIN_HOME)) {
  $resolvedBinDir = $env:XDG_BIN_HOME
} elseif ($onWindows) {
  $localAppData = if (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) { $env:LOCALAPPDATA } else { Join-Path $HOME 'AppData\Local' }
  $resolvedBinDir = Join-Path $localAppData 'Programs\bin'
} else {
  $resolvedBinDir = Join-Path (Join-Path $HOME '.local') 'bin'
}

$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("usage-left-install-" + [System.Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null

try {
  if ([string]::IsNullOrWhiteSpace($Version)) {
    $latestFile = Join-Path $tmpDir 'latest.txt'
    Invoke-DownloadFile -Url $LatestUrl -OutFile $latestFile -MaxBytes 128
    $Version = Get-Content -LiteralPath $latestFile -Raw
  }

  $tag = Resolve-Tag $Version
  $bareVersion = $tag.Substring(1)
  $target = Get-TargetInfo -OnWindows $onWindows -LibcChoice $Libc

  $assetName = "$BinName-$bareVersion-$($target.Os)-$($target.Arch)$($target.LibcSuffix).$($target.Ext)"
  $baseTrimmed = $ReleaseBase.TrimEnd('/')
  $archiveUrl = "$baseTrimmed/$tag/$assetName"
  $sumsUrl = "$baseTrimmed/$tag/SHA256SUMS.txt"

  $sumsFile = Join-Path $tmpDir 'SHA256SUMS.txt'
  $archiveFile = Join-Path $tmpDir $assetName
  $extractDir = Join-Path $tmpDir 'extract'
  New-Item -ItemType Directory -Path $extractDir -Force | Out-Null

  Write-Host "usage-left: downloading $assetName ($tag)"
  Invoke-DownloadFile -Url $sumsUrl -OutFile $sumsFile -MaxBytes 1048576
  Invoke-DownloadFile -Url $archiveUrl -OutFile $archiveFile -MaxBytes $MaxArchiveBytes

  Write-Host 'usage-left: verifying SHA-256 checksum'
  Assert-Checksum -SumsPath $sumsFile -ArchivePath $archiveFile -AssetName $assetName

  if ($onWindows -and (Get-Command Unblock-File -ErrorAction SilentlyContinue)) {
    Unblock-File -LiteralPath $archiveFile -ErrorAction SilentlyContinue
  }

  if ($target.Ext -eq 'zip') {
    Expand-SafeZip -ZipPath $archiveFile -DestDir $extractDir
  } else {
    Assert-SafeTar -ArchivePath $archiveFile
    & tar -xzf $archiveFile -C $extractDir
    if ($LASTEXITCODE -ne 0) { throw "usage-left: tar extraction failed ($LASTEXITCODE)" }
  }

  $binFileName = "$BinName$($target.BinSuffix)"
  $found = Get-ChildItem -LiteralPath $extractDir -Recurse -File -Filter $binFileName | Select-Object -First 1
  if ($null -eq $found) {
    throw "usage-left: expected binary '$binFileName' not found in archive"
  }

  if ($found.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
    throw "usage-left: refusing to install reparse-point binary: $($found.FullName)"
  }

  New-Item -ItemType Directory -Path $resolvedBinDir -Force | Out-Null
  $destBin = Join-Path $resolvedBinDir $binFileName
  Copy-Item -LiteralPath $found.FullName -Destination $destBin -Force

  if ($onWindows -and (Get-Command Unblock-File -ErrorAction SilentlyContinue)) {
    Unblock-File -LiteralPath $destBin -ErrorAction SilentlyContinue
  }

  Write-Host "usage-left: installed $destBin ($tag)"

  if (-not $NoModifyPath) {
    if ($onWindows) {
      Add-WindowsUserPath -BinDir $resolvedBinDir
    } else {
      Write-Host "Add $resolvedBinDir to your PATH: export PATH=`"${resolvedBinDir}:`$PATH`""
    }
  }
} finally {
  if (Test-Path -LiteralPath $tmpDir) {
    Remove-Item -LiteralPath $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
  }
}
} finally {
  # Restore caller's preferences (never permanently mutate an irm|iex shell).
  if ($null -ne $script:SavedErrorActionPreference) {
    $ErrorActionPreference = $script:SavedErrorActionPreference
  }
  if ($null -ne $script:SavedProgressPreference) {
    $ProgressPreference = $script:SavedProgressPreference
  }
  if ($script:HasPSNativeCommandUseErrorActionPreference) {
    $PSNativeCommandUseErrorActionPreference = $script:SavedPSNativeCommandUseErrorActionPreference
  }
}
