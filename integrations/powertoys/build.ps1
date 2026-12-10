param(
    [string]$Configuration = "Release"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$project = Join-Path $root "VoiceDeck\VoiceDeck.PowerToys.csproj"
$output = Join-Path $root "VoiceDeck\bin\$Configuration\net9.0-windows10.0.26100.0"
$plugins = Join-Path $env:LOCALAPPDATA "Microsoft\PowerToys\PowerToys Run\Plugins"
$dest = Join-Path $plugins "VoiceDeck"

dotnet build $project -c $Configuration
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Remove-Item $dest -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Path $dest | Out-Null
Copy-Item "$output\*" $dest -Recurse -Force

Write-Host "Installed to $dest"
Write-Host "Restart PowerToys, then use Alt+Space and type: vd"
