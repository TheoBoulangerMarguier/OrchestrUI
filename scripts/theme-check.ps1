# Launch the product window in light and dark, then check that the window pixels change.
# The runner console can cover the window, so the shot is taken from the Orchestre window itself.

param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$OutDir
)

$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path
$Exe = (Resolve-Path $Exe).Path

Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class ThemeNative {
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

function Write-GuiSettings([string]$theme) {
    $dir = Join-Path $env:APPDATA 'Orchestre'
    New-Item -ItemType Directory -Force $dir | Out-Null
    $text = @"
theme = "$theme"
font_px = 13.0
connect = "fake"
workspace = ""
terminal_scrollback = 10000
"@
    # A BOM would make the settings file unreadable and leave the theme at the default.
    $utf8 = New-Object System.Text.UTF8Encoding $false
    [System.IO.File]::WriteAllText((Join-Path $dir 'gui.toml'), $text, $utf8)
}

function Wait-Window([System.Diagnostics.Process]$process) {
    for ($i = 0; $i -lt 80; $i++) {
        Start-Sleep -Milliseconds 250
        $process.Refresh()
        if ($process.HasExited) {
            throw "the GUI exited with code $($process.ExitCode)"
        }
        $window = [ThemeNative]::FindByProcessAndTitle([uint32]$process.Id, 'Orchestre')
        if ($window -ne [IntPtr]::Zero) {
            return $window
        }
    }
    throw 'the Orchestre window did not appear'
}

function Save-WindowShot([IntPtr]$window, [string]$name) {
    $topmost = [IntPtr](-1)
    [void][ThemeNative]::ShowWindow($window, 9)
    [void][ThemeNative]::SetWindowPos($window, $topmost, 0, 0, 0, 0, 0x0001 -bor 0x0002 -bor 0x0040)
    [void][ThemeNative]::SetForegroundWindow($window)
    # GPUI paints after the window exists. A short wait keeps the first shot from being blank.
    Start-Sleep -Seconds 2
    $rect = New-Object ThemeNative+RECT
    if (-not [ThemeNative]::GetWindowRect($window, [ref]$rect)) {
        throw "could not read the window rectangle for $name"
    }
    $width = [Math]::Max(1, $rect.Right - $rect.Left)
    $height = [Math]::Max(1, $rect.Bottom - $rect.Top)
    $bitmap = [System.Drawing.Bitmap]::new($width, $height)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $hdc = $graphics.GetHdc()
    # 2 is PW_RENDERFULLCONTENT, which includes DirectComposition windows.
    $printed = [ThemeNative]::PrintWindow($window, $hdc, 2)
    $graphics.ReleaseHdc($hdc)
    if (-not $printed) {
        $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
    }
    $path = Join-Path $OutDir "$name.png"
    $bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $graphics.Dispose()
    $bitmap.Dispose()
    return $path
}

function Measure-Shot([string]$path) {
    $bitmap = [System.Drawing.Bitmap]::FromFile($path)
    try {
        $x0 = [int]($bitmap.Width * 0.15)
        $y0 = [int]($bitmap.Height * 0.20)
        $x1 = [int]($bitmap.Width * 0.70)
        $y1 = [int]($bitmap.Height * 0.70)
        $total = 0.0
        $count = 0
        $dark = 0
        for ($y = $y0; $y -lt $y1; $y += 4) {
            for ($x = $x0; $x -lt $x1; $x += 4) {
                $pixel = $bitmap.GetPixel($x, $y)
                $lum = ($pixel.R + $pixel.G + $pixel.B) / 3.0
                $total += $lum
                $count++
                if ($lum -lt 80) { $dark++ }
            }
        }
        return [ordered]@{
            mean = [Math]::Round($total / $count, 1)
            dark_fraction = [Math]::Round($dark / $count, 3)
        }
    }
    finally {
        $bitmap.Dispose()
    }
}

function Start-Gui {
    $process = Start-Process -FilePath $Exe -ArgumentList '--demo' -PassThru
    $window = Wait-Window $process
    return @{ Process = $process; Window = $window }
}

function Stop-Gui($session) {
    if ($null -ne $session -and -not $session.Process.HasExited) {
        Stop-Process -Id $session.Process.Id -Force
        $session.Process.WaitForExit(5000) | Out-Null
    }
}

$results = [ordered]@{
    light = $null
    dark = $null
    dark_button = 'not tried'
}

$lightSession = $null
$darkSession = $null
try {
    Write-GuiSettings 'light'
    $lightSession = Start-Gui
    $lightPath = Save-WindowShot $lightSession.Window 'theme-light'
    $results.light = Measure-Shot $lightPath

    # Record whether the Dark control is reachable. The pass/fail check uses the settings file.
    try {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($lightSession.Window)
        $settings = $root.FindFirst(
            [System.Windows.Automation.TreeScope]::Descendants,
            (New-Object System.Windows.Automation.PropertyCondition(
                [System.Windows.Automation.AutomationElement]::NameProperty, 'Settings')))
        if ($null -ne $settings) {
            $invoke = $settings.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
            $invoke.Invoke()
            Start-Sleep -Milliseconds 500
            $darkButton = $root.FindFirst(
                [System.Windows.Automation.TreeScope]::Descendants,
                (New-Object System.Windows.Automation.PropertyCondition(
                    [System.Windows.Automation.AutomationElement]::NameProperty, 'Dark')))
            if ($null -ne $darkButton) {
                $darkButton.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
                Start-Sleep -Milliseconds 800
                $clicked = Save-WindowShot $lightSession.Window 'theme-dark-button'
                $results.dark_button = Measure-Shot $clicked
            }
            else {
                $results.dark_button = 'Dark button not in the UI Automation tree'
            }
        }
        else {
            $results.dark_button = 'Settings button not in the UI Automation tree'
        }
    }
    catch {
        $results.dark_button = "button check failed: $($_.Exception.Message)"
    }
    Stop-Gui $lightSession
    $lightSession = $null

    Write-GuiSettings 'dark'
    $darkSession = Start-Gui
    $darkPath = Save-WindowShot $darkSession.Window 'theme-dark'
    $results.dark = Measure-Shot $darkPath
}
finally {
    Stop-Gui $lightSession
    Stop-Gui $darkSession
}

$results | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $OutDir 'theme-results.json')
Write-Host ($results | ConvertTo-Json -Depth 5)

if ($results.light.mean -lt 90) {
    throw "light theme window was not light: mean $($results.light.mean)"
}
if ($results.dark.mean -gt 60) {
    throw "dark theme window was not dark: mean $($results.dark.mean)"
}
if (($results.light.mean - $results.dark.mean) -lt 40) {
    throw "dark theme did not darken the window: light $($results.light.mean), dark $($results.dark.mean)"
}
