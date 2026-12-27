param(
    [string]$Version = "0.1.0"
)
$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$Dist = Join-Path $Root "dist"
New-Item -ItemType Directory -Force -Path $Dist | Out-Null

Write-Host "Building PrismLab v$Version (release)..."
cargo build --manifest-path (Join-Path $Root "Cargo.toml") --release -p nle-desktop --bin PrismLab
if ($LASTEXITCODE -ne 0) { throw "Release build failed" }

$Exe = Join-Path $Root "target\release\PrismLab.exe"
$Zip = Join-Path $Dist "PrismLab-v$Version-windows.zip"
if (Test-Path $Zip) { Remove-Item $Zip -Force }
Compress-Archive -Path $Exe -DestinationPath $Zip -CompressionLevel Optimal

$Hash = (Get-FileHash -Path $Zip -Algorithm SHA256).Hash
Set-Content -Path "$Zip.sha256" -Value "$Hash  $(Split-Path -Leaf $Zip)"
Write-Host "Packaged: $Zip"
Write-Host "SHA-256 : $Hash"
