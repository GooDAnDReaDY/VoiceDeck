# VoiceDeck one-command installer for Windows.
#
#   irm https://raw.githubusercontent.com/GooDAnDReaDY/VoiceDeck/main/scripts/install.ps1 | iex
#
# Downloads the latest NSIS installer from GitHub Releases, verifies its
# SHA-256 against the release SHA256SUMS, and runs the per-user silent
# installer. No administrator rights are required.
param(
  [string]$Version = $env:VOICEDECK_VERSION
)

$ErrorActionPreference = "Stop"
$repo = "GooDAnDReaDY/VoiceDeck"

function Say([string]$Message) { Write-Host "==> $Message" }
function Fail([string]$Message) { throw "VoiceDeck install failed: $Message" }
function Download([string]$Uri, [string]$OutFile) {
  if ($PSVersionTable.PSVersion.Major -lt 6) {
    Invoke-WebRequest -Uri $Uri -OutFile $OutFile -UseBasicParsing
  } else {
    Invoke-WebRequest -Uri $Uri -OutFile $OutFile
  }
}

try {
  [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
} catch {
  # PowerShell 7 already negotiates TLS correctly.
}

if ($Version) {
  $cleanVersion = $Version.TrimStart("v")
  if ($cleanVersion -notmatch '^\d+\.\d+\.\d+$') {
    throw "invalid VoiceDeck version: $Version"
  }
  $tag = "v$cleanVersion"
  $releaseApi = "https://api.github.com/repos/$repo/releases/tags/$tag"
} else {
  $releaseApi = "https://api.github.com/repos/$repo/releases/latest"
}

$headers = @{
  "User-Agent" = "VoiceDeck-install"
  "Accept" = "application/vnd.github+json"
}

Say "Resolving the latest VoiceDeck release"
$release = Invoke-RestMethod -Uri $releaseApi -Headers $headers
$tagName = [string]$release.tag_name
if ($tagName -notmatch '^v\d+\.\d+\.\d+$') { Fail "unexpected release tag: $tagName" }

$expectedInstaller = "VoiceDeck_$($tagName.TrimStart('v'))_x64-setup.exe"
$installerAsset = $release.assets |
  Where-Object { $_.name -eq $expectedInstaller } |
  Select-Object -First 1
$checksumAsset = $release.assets |
  Where-Object { $_.name -eq 'SHA256SUMS' } |
  Select-Object -First 1
if (-not $installerAsset) { Fail "no x64 Windows installer found in release $tagName" }
if (-not $checksumAsset) { Fail "SHA256SUMS not found in release $tagName" }

$work = Join-Path ([IO.Path]::GetTempPath()) ("voicedeck-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $work -Force | Out-Null
$installer = Join-Path $work $installerAsset.name
$checksums = Join-Path $work "SHA256SUMS"

try {
  Say "Downloading VoiceDeck $tagName ($($installerAsset.name))"
  Download $installerAsset.browser_download_url $installer
  Download $checksumAsset.browser_download_url $checksums

  Say "Verifying SHA-256"
  $line = Get-Content -LiteralPath $checksums |
    Where-Object { ($_ -split '\s+')[1] -eq $installerAsset.name } |
    Select-Object -First 1
  if (-not $line) { Fail "installer is not listed in SHA256SUMS" }
  $expected = ($line.Trim() -split '\s+')[0].ToLowerInvariant()
  $actual = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($expected -ne $actual) {
    Fail "SHA-256 mismatch for $($installerAsset.name)"
  }

  Say "Running the per-user installer"
  $process = Start-Process -FilePath $installer -ArgumentList "/S" -Wait -PassThru
  if ($process.ExitCode -ne 0) {
    Fail "installer exited with code $($process.ExitCode)"
  }
  Say "VoiceDeck $tagName installed. Launch it from the Start menu or the tray icon."
} finally {
  Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
