# Start orchestre serve --fake, open the window on Auto, and confirm the window stays up.
# The protocol test proves hello. This check proves the window can open while that pipe exists.

param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Serve,
    [Parameter(Mandatory)][string]$OutDir
)

$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path
$Exe = (Resolve-Path $Exe).Path
$Serve = (Resolve-Path $Serve).Path

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class ServeNative {
    public delegate bool EnumProc(IntPtr window, IntPtr state);
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc callback, IntPtr state);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr window, StringBuilder text, int count);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out RECT rect);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int command);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr window, IntPtr insertAfter, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr hdc, uint flags);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern bool WaitNamedPipe(string name, uint timeout);

    public static IntPtr FindByProcessAndTitle(uint processId, string title) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((window, state) => {
            uint owner;
            GetWindowThreadProcessId(window, out owner);
            if (owner != processId || !IsWindowVisible(window)) {
                return true;
            }
            var text = new StringBuilder(256);
            GetWindowText(window, text, text.Capacity);
            if (text.ToString() == title) {
                found = window;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
'@

$dir = Join-Path $env:APPDATA 'Orchestre'
New-Item -ItemType Directory -Force $dir | Out-Null
$settings = @"
theme = "light"
font_px = 13.0
connect = "auto"
workspace = ""
terminal_scrollback = 10000
"@
$utf8 = New-Object System.Text.UTF8Encoding $false
[System.IO.File]::WriteAllText((Join-Path $dir 'gui.toml'), $settings, $utf8)

# $HOME is a read-only automatic variable on the Windows runner.
$serveHome = Join-Path $env:RUNNER_TEMP 'orchestre-serve-home'
if (Test-Path $serveHome) { Remove-Item -Recurse -Force $serveHome }
New-Item -ItemType Directory -Force $serveHome | Out-Null
$env:ORCHESTRE_HOME = $serveHome
$env:ORCHESTRE_FAKE = '1'
$env:ORCHESTRE_BIN = $Serve

$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$pipe = "\\.\pipe\orchestre-$sid"
# $Serve is a [string] parameter. PowerShell names are case-insensitive, so a
# variable named $serve would be converted back to that string and lose Id.
$serveProcess = Start-Process -FilePath $Serve -ArgumentList @('serve', '--fake') -PassThru -WindowStyle Hidden
$servePid = $serveProcess.Id
$ready = $false
for ($i = 0; $i -lt 80; $i++) {
    if ($serveProcess.HasExited) {
        throw "orchestre serve exited with code $($serveProcess.ExitCode)"
    }
    if ([ServeNative]::WaitNamedPipe($pipe, 100)) {
        $ready = $true
        break
    }
    Start-Sleep -Milliseconds 100
}
if (-not $ready) {
    throw "named pipe $pipe did not appear"
}

$gui = $null
try {
    $gui = Start-Process -FilePath $Exe -PassThru
    $window = [IntPtr]::Zero
    for ($i = 0; $i -lt 80; $i++) {
        Start-Sleep -Milliseconds 250
        $gui.Refresh()
        if ($gui.HasExited) {
            throw "the GUI exited with code $($gui.ExitCode)"
        }
        $window = [ServeNative]::FindByProcessAndTitle([uint32]$gui.Id, 'Orchestre')
        if ($window -ne [IntPtr]::Zero) { break }
    }
    if ($window -eq [IntPtr]::Zero) {
        throw 'the Orchestre window did not appear'
    }
    # serve accepts one client. If the window connected, no pipe instance is left waiting.
    Start-Sleep -Seconds 2
    if ([ServeNative]::WaitNamedPipe($pipe, 300)) {
        throw "the window did not connect to $pipe"
    }
    $topmost = [IntPtr](-1)
    [void][ServeNative]::ShowWindow($window, 9)
    [void][ServeNative]::SetWindowPos($window, $topmost, 0, 0, 0, 0, 0x0001 -bor 0x0002 -bor 0x0040)
    [void][ServeNative]::SetForegroundWindow($window)
    Start-Sleep -Seconds 2
    $rect = New-Object ServeNative+RECT
    if (-not [ServeNative]::GetWindowRect($window, [ref]$rect)) {
        throw 'could not read the window rectangle'
    }
    $width = [Math]::Max(1, $rect.Right - $rect.Left)
    $height = [Math]::Max(1, $rect.Bottom - $rect.Top)
    $bitmap = [System.Drawing.Bitmap]::new($width, $height)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $hdc = $graphics.GetHdc()
    $printed = [ServeNative]::PrintWindow($window, $hdc, 2)
    $graphics.ReleaseHdc($hdc)
    if (-not $printed) {
        $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
    }
    $shot = Join-Path $OutDir 'serve-window.png'
    $bitmap.Save($shot, [System.Drawing.Imaging.ImageFormat]::Png)
    $graphics.Dispose()
    $bitmap.Dispose()
    if ($gui.HasExited) {
        throw 'the GUI exited after connecting'
    }
    if ($serveProcess.HasExited) {
        throw 'orchestre serve exited while the window was open'
    }
    @{ pipe = $pipe; screenshot = $shot } | ConvertTo-Json | Set-Content (Join-Path $OutDir 'serve-results.json')
    Write-Host "serve window stayed open on $pipe"
}
finally {
    if ($null -ne $gui -and -not $gui.HasExited) {
        Stop-Process -Id $gui.Id -Force
    }
    if ($null -ne $serveProcess -and -not $serveProcess.HasExited) {
        Stop-Process -Id $servePid -Force
    }
}
