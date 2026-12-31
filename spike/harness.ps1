param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$OutDir,
    [Parameter(Mandatory)][string]$PresentMon,
    [string]$Only = 'all'
)

$ErrorActionPreference = 'Continue'
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path
$Exe = (Resolve-Path $Exe).Path
$results = [ordered]@{}

Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class Native {
    [StructLayout(LayoutKind.Sequential)] public struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)] public struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)] public struct InputUnion { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)] public struct INPUT { public uint type; public InputUnion u; }
    [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint count, INPUT[] inputs, int size);
    [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint mapType);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr wparam, IntPtr lparam);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr window, uint message, IntPtr wparam, IntPtr lparam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr LoadKeyboardLayout(string id, uint flags);
    [DllImport("imm32.dll")] public static extern IntPtr ImmGetDefaultIMEWnd(IntPtr window);

    public static void Key(ushort vk, bool up) {
        var input = new INPUT { type = 1 };
        input.u.ki = new KEYBDINPUT { wVk = vk, wScan = (ushort)MapVirtualKey(vk, 0), dwFlags = up ? 2u : 0u };
        SendInput(1, new[] { input }, Marshal.SizeOf(typeof(INPUT)));
    }
    public static void MouseMove(int dx, int dy) {
        var input = new INPUT { type = 0 };
        input.u.mi = new MOUSEINPUT { dx = dx, dy = dy, dwFlags = 1 };
        SendInput(1, new[] { input }, Marshal.SizeOf(typeof(INPUT)));
    }
    public static void Click() {
        var down = new INPUT { type = 0 };
        down.u.mi = new MOUSEINPUT { dwFlags = 2 };
        var up = new INPUT { type = 0 };
        up.u.mi = new MOUSEINPUT { dwFlags = 4 };
        SendInput(2, new[] { down, up }, Marshal.SizeOf(typeof(INPUT)));
    }
}
'@

function Save-Results {
    $results | ConvertTo-Json -Depth 8 | Set-Content (Join-Path $OutDir 'results.json')
}

function Save-Screenshot([string]$name) {
    try {
        $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $bitmap = [System.Drawing.Bitmap]::new($bounds.Width, $bounds.Height)
        $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
        $graphics.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
        $bitmap.Save((Join-Path $OutDir "$name.png"), [System.Drawing.Imaging.ImageFormat]::Png)
        $graphics.Dispose()
        $bitmap.Dispose()
    } catch {
        Write-Host "screenshot $name failed: $_"
    }
}

function Start-Spike([string]$name, [string[]]$arguments) {
    $events = Join-Path $OutDir "$name.events.jsonl"
    Remove-Item $events -ErrorAction SilentlyContinue
    $all = @($arguments) + @('--events', "`"$events`"")
    $env:SPIKE_SPAWNED_AT_MS = [string][DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    $process = Start-Process -FilePath $Exe -ArgumentList $all -PassThru `
        -RedirectStandardError (Join-Path $OutDir "$name.stderr.txt")
    foreach ($i in 1..300) {
        Start-Sleep -Milliseconds 100
        $process.Refresh()
        if ($process.HasExited -or $process.MainWindowHandle -ne 0) { break }
    }
    if ($process.HasExited) {
        Write-Host "$name exited early with code $($process.ExitCode)"
    } else {
        [Native]::SetForegroundWindow($process.MainWindowHandle) | Out-Null
    }
    $process
}

function Stop-Spike($process) {
    if (-not $process.HasExited) {
        Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue
        $process.WaitForExit(5000) | Out-Null
    }
}

function Read-Events([string]$name) {
    $path = Join-Path $OutDir "$name.events.jsonl"
    if (Test-Path $path) { Get-Content $path -Encoding utf8 | ForEach-Object { $_ | ConvertFrom-Json } }
}

function Get-Percentile([double[]]$sorted, [double]$p) {
    if ($sorted.Count -eq 0) { return $null }
    [math]::Round($sorted[[int][math]::Round(($sorted.Count - 1) * $p)], 2)
}

function Measure-Presents($process, [int]$seconds, [string]$name, [scriptblock]$during) {
    $csv = Join-Path $OutDir "$name.presentmon.csv"
    $monitor = Start-Process -FilePath $PresentMon -PassThru -NoNewWindow `
        -RedirectStandardOutput (Join-Path $OutDir "$name.presentmon.log") `
        -ArgumentList @('--process_id', $process.Id, '--output_file', "`"$csv`"", '--timed', $seconds,
            '--terminate_after_timed', '--stop_existing_session', '--v1_metrics', '--no_console_stats')
    Start-Sleep -Milliseconds 1500
    if ($during) { & $during }
    $monitor.WaitForExit(($seconds + 30) * 1000) | Out-Null
    if (-not (Test-Path $csv)) { return @{ presents = 0; seconds = $seconds } }
    $times = @(Import-Csv $csv | ForEach-Object { [double]$_.TimeInSeconds } | Sort-Object)
    $gaps = @()
    for ($i = 1; $i -lt $times.Count; $i++) { $gaps += ($times[$i] - $times[$i - 1]) * 1000 }
    $sorted = [double[]]@($gaps | Sort-Object)
    [ordered]@{
        presents = $times.Count
        seconds = $seconds
        p50_ms = Get-Percentile $sorted 0.5
        p95_ms = Get-Percentile $sorted 0.95
        p99_ms = Get-Percentile $sorted 0.99
        max_ms = Get-Percentile $sorted 1.0
        gaps_over_33ms = @($gaps | Where-Object { $_ -gt 33.4 }).Count
    }
}

# Simulates a held key (30 Hz repeat) plus a 125 Hz mouse, the input mix that
# starves WM_PAINT in gpui issue 126.
function Send-InputFlood([int]$seconds) {
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    $nextKey = 0
    $step = 1
    while ($watch.Elapsed.TotalSeconds -lt $seconds) {
        if ($watch.ElapsedMilliseconds -ge $nextKey) {
            [Native]::Key(0x41, $false)
            $nextKey += 33
        }
        [Native]::MouseMove($step, 0)
        $step = -$step
        [System.Threading.Thread]::Sleep(8)
    }
    [Native]::Key(0x41, $true)
}

function Press([int]$vk) {
    [Native]::Key($vk, $false)
    Start-Sleep -Milliseconds 30
    [Native]::Key($vk, $true)
    Start-Sleep -Milliseconds 60
}

function Want([string]$section) { $Only -eq 'all' -or ($Only -split ',') -contains $section }

$results.environment = [ordered]@{
    os = (Get-CimInstance Win32_OperatingSystem).Caption
    cpus = [Environment]::ProcessorCount
    video = @(Get-CimInstance Win32_VideoController | ForEach-Object { $_.Name })
    screen = [string][System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    session = (Get-Process -Id $PID).SessionId
}
$results.exe_mib = [math]::Round((Get-Item $Exe).Length / 1MB, 2)
Save-Results

if (Want 'startup') {
    $times = @()
    foreach ($run in 1..6) {
        $p = Start-Spike "startup$run" @('--scenario', 'idle', '--messages', '1')
        Start-Sleep -Seconds 3
        $times += (Read-Events "startup$run" | Where-Object event -eq 'first_frame' | Select-Object -First 1).since_spawn_ms
        if ($run -eq 1) { Save-Screenshot 'startup' }
        Stop-Spike $p
    }
    $results.startup_first_ms = $times[0]
    $results.startup_later_ms = @($times | Select-Object -Skip 1)
    Save-Results
}

if (Want 'idle') {
    foreach ($case in @(@{ name = 'empty'; messages = 1 }, @{ name = 'full'; messages = 50000 })) {
        $p = Start-Spike "idle_$($case.name)" @('--scenario', 'idle', '--messages', $case.messages)
        Start-Sleep -Seconds 12
        $p.Refresh()
        $cpu0 = $p.TotalProcessorTime.TotalMilliseconds
        $presents = Measure-Presents $p 10 "idle_$($case.name)" $null
        $p.Refresh()
        $cpu = $p.TotalProcessorTime.TotalMilliseconds - $cpu0
        $results["idle_$($case.name)"] = [ordered]@{
            cpu_percent_of_one_core = [math]::Round($cpu / 100, 2)
            working_set_mib = [math]::Round($p.WorkingSet64 / 1MB, 1)
            private_mib = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
            presents = $presents
        }
        Save-Screenshot "idle_$($case.name)"
        Stop-Spike $p
        Save-Results
    }
}

foreach ($scenario in 'stream', 'logscroll') {
    if (-not (Want $scenario)) { continue }
    $out = Join-Path $OutDir "$scenario.frames.json"
    $p = Start-Spike $scenario @('--scenario', $scenario, '--seconds', '20', '--out', "`"$out`"")
    Start-Sleep -Seconds 4
    $presents = Measure-Presents $p 10 $scenario $null
    Save-Screenshot $scenario
    $p.WaitForExit(30000) | Out-Null
    Stop-Spike $p
    $results[$scenario] = [ordered]@{
        presents = $presents
        frames = if (Test-Path $out) { Get-Content $out -Raw | ConvertFrom-Json }
    }
    Save-Results
}

foreach ($scenario in 'terminal', 'stream') {
    if (-not (Want "flood_$scenario")) { continue }
    foreach ($watchdog in $false, $true) {
        $name = "flood_${scenario}_$(if ($watchdog) { 'watchdog' } else { 'plain' })"
        $arguments = @('--scenario', $scenario)
        if ($watchdog) { $arguments += '--watchdog' }
        $p = Start-Spike $name $arguments
        Start-Sleep -Seconds 6
        $quiet = Measure-Presents $p 8 "${name}_noinput" $null
        [Native]::SetForegroundWindow($p.MainWindowHandle) | Out-Null
        $flood = Measure-Presents $p 13 $name { Send-InputFlood 10 }
        Save-Screenshot $name
        Start-Sleep -Seconds 1
        $last = Read-Events $name | Where-Object event -eq 'change' | Select-Object -Last 1
        $results[$name] = [ordered]@{
            without_input = $quiet
            with_input = $flood
            typed_characters = if ($last) { $last.text.Length } else { 0 }
            alive = -not $p.HasExited
        }
        Stop-Spike $p
        Save-Results
    }
}

if (Want 'dialog') {
    $p = Start-Spike 'dialog' @('--scenario', 'dialog')
    Start-Sleep -Seconds 4
    Save-Screenshot 'dialog'
    $scope = [System.Windows.Automation.TreeScope]::Descendants
    $any = [System.Windows.Automation.Condition]::TrueCondition
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($p.MainWindowHandle)
    $null = $root.FindAll($scope, $any)
    [Native]::MouseMove(3, 3)
    Start-Sleep -Seconds 2
    $elements = @($root.FindAll($scope, $any))
    $elements | ForEach-Object {
        "$($_.Current.ControlType.ProgrammaticName)`t$($_.Current.Name)"
    } | Set-Content (Join-Path $OutDir 'uia_tree.txt') -Encoding utf8
    $deny = $elements | Where-Object { $_.Current.Name -eq 'Deny' } | Select-Object -First 1
    $allow = $elements | Where-Object { $_.Current.Name -eq 'Allow once' } | Select-Object -First 1
    $last = $elements | Where-Object { $_.Current.Name -like 'Message 49999*' } | Select-Object -First 1
    $invoked = $false
    if ($allow) {
        try {
            $allow.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
            $invoked = $true
        } catch {
            Write-Host "invoke failed: $_"
        }
    }
    Start-Sleep -Seconds 2
    Save-Screenshot 'dialog_after_invoke'
    $results.uia = [ordered]@{
        elements = $elements.Count
        deny_found = [bool]$deny
        deny_type = if ($deny) { $deny.Current.ControlType.ProgrammaticName }
        allow_found = [bool]$allow
        last_message_readable = [bool]$last
        invoked = $invoked
        decision = (Read-Events 'dialog' | Where-Object event -eq 'decision' | Select-Object -First 1).value
    }
    Stop-Spike $p
    Save-Results
}

Save-Results
Get-Content (Join-Path $OutDir 'results.json')
