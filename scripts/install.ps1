# Per-user install. No admin rights.
param(
    [string]$Zip = ""
)
$ErrorActionPreference = "Stop"

$here = Split-Path -Parent $MyInvocation.MyCommand.Path
if (-not $Zip) {
    $beside = Join-Path (Split-Path -Parent $here) "orchestre-gui.exe"
    if (-not (Test-Path $beside)) {
        $beside = Join-Path $here "orchestre-gui.exe"
    }
    if (-not (Test-Path $beside)) {
        throw "pass -Zip with the path of orchestre-gui-windows-x64.zip"
    }
    $source = Split-Path -Parent $beside
} else {
    $source = Join-Path $env:TEMP "orchestre-gui-unpack"
    if (Test-Path $source) { Remove-Item -Recurse -Force $source }
    Expand-Archive -Path $Zip -DestinationPath $source -Force
    if (-not (Test-Path (Join-Path $source "orchestre-gui.exe"))) {
        $nested = Get-ChildItem $source -Directory | Select-Object -First 1
        if ($nested) { $source = $nested.FullName }
    }
}

$dest = Join-Path $env:LOCALAPPDATA "Orchestre\gui"
New-Item -ItemType Directory -Path $dest -Force | Out-Null
Copy-Item (Join-Path $source "orchestre-gui.exe") $dest -Force
if (Test-Path (Join-Path $source "orchestre-fake.exe")) {
    Copy-Item (Join-Path $source "orchestre-fake.exe") $dest -Force
}

$programs = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$shortcut = Join-Path $programs "Orchestre.lnk"
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut($shortcut)
$link.TargetPath = Join-Path $dest "orchestre-gui.exe"
$link.WorkingDirectory = $dest
$link.Save()

Write-Output "installed to $dest"
