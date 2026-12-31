# Build the Windows zip. Run from the repository root.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

cargo build --release --locked --bins
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$stage = Join-Path $root "dist\orchestre-gui-windows-x64"
$zip = Join-Path $root "dist\orchestre-gui-windows-x64.zip"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Path $stage | Out-Null
New-Item -ItemType Directory -Path (Join-Path $stage "scripts") | Out-Null

Copy-Item (Join-Path $root "target\release\orchestre-gui.exe") $stage
Copy-Item (Join-Path $root "target\release\orchestre-fake.exe") $stage
Copy-Item (Join-Path $root "docs\install.md") $stage
Copy-Item (Join-Path $root "scripts\install.ps1") (Join-Path $stage "scripts")
Copy-Item (Join-Path $root "LICENSE") $stage

if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip
Write-Output "wrote $zip"
