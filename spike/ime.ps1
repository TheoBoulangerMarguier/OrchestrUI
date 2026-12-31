param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$OutDir
)

# Changes the language list of the current user: run only on a disposable runner.
if ($env:CI -ne 'true') { throw 'ime.ps1 runs only on a disposable CI runner' }

$ErrorActionPreference = 'Continue'
. (Join-Path $PSScriptRoot 'harness.ps1') -Exe $Exe -OutDir $OutDir -PresentMon 'unused' -Only 'none'
$results = [ordered]@{}

$layouts = @{
    'ja-JP' = @{ layout = '00000411'; keys = 'NIHON'; conversion = 0x19; expect = '[\u3040-\u30ff\u4e00-\u9fff]' }
    'zh-CN' = @{ layout = '00000804'; keys = 'NIHAO'; conversion = 0x1; expect = '[\u4e00-\u9fff]' }
}

foreach ($language in 'ja-JP', 'zh-CN') {
    $entry = [ordered]@{}
    $results[$language] = $entry
    try {
        $capability = "Language.Basic~~~$language~0.0.1.0"
        $state = Add-WindowsCapability -Online -Name $capability -ErrorAction Stop
        $entry.capability_installed = [string]$state.RestartNeeded
        $list = Get-WinUserLanguageList
        $list.Add($language)
        Set-WinUserLanguageList $list -Force -ErrorAction Stop
        $entry.languages = @(Get-WinUserLanguageList | ForEach-Object { "$($_.LanguageTag): $($_.InputMethodTips -join ',')" })
    } catch {
        $entry.install_error = "$_"
        continue
    }

    $info = $layouts[$language]
    $name = "ime_$language"
    $p = Start-Spike $name @('--scenario', 'idle', '--messages', '3')
    Start-Sleep -Seconds 4
    $window = $p.MainWindowHandle
    $hkl = [Native]::LoadKeyboardLayout($info.layout, 1)
    [Native]::PostMessage($window, 0x50, [IntPtr]::Zero, $hkl) | Out-Null
    Start-Sleep -Seconds 2
    $ime = [Native]::ImmGetDefaultIMEWnd($window)
    [Native]::SendMessage($ime, 0x283, [IntPtr]6, [IntPtr]1) | Out-Null
    [Native]::SendMessage($ime, 0x283, [IntPtr]2, [IntPtr]$info.conversion) | Out-Null
    Start-Sleep -Seconds 1

    foreach ($key in $info.keys.ToCharArray()) { Press ([int]$key) }
    Start-Sleep -Seconds 2
    Save-Screenshot "${name}_composing"
    Press 0x20
    Start-Sleep -Seconds 2
    Save-Screenshot "${name}_candidates"
    Press 0x0D
    Start-Sleep -Seconds 2
    $events = @(Read-Events $name)
    $entry.text_after_commit = ($events | Where-Object event -eq 'change' | Select-Object -Last 1).text
    $entry.submitted_by_commit_enter = [bool]($events | Where-Object event -eq 'submit')
    $entry.composed_script_text = [bool]($entry.text_after_commit -match $info.expect)
    Save-Screenshot "${name}_committed"

    Press 0x0D
    Start-Sleep -Seconds 1
    $entry.submitted_by_second_enter = (Read-Events $name | Where-Object event -eq 'submit' | Select-Object -Last 1).text

    foreach ($key in $info.keys.ToCharArray()) { Press ([int]$key) }
    Start-Sleep -Seconds 1
    $other = Start-Process notepad.exe -PassThru
    Start-Sleep -Seconds 3
    Save-Screenshot "${name}_blurred"
    $entry.text_after_blur = (Read-Events $name | Where-Object event -eq 'change' | Select-Object -Last 1).text
    Stop-Process -Id $other.Id -Force -ErrorAction SilentlyContinue
    Stop-Spike $p
    $results | ConvertTo-Json -Depth 6 | Set-Content (Join-Path $OutDir 'ime.json') -Encoding utf8
}

$results | ConvertTo-Json -Depth 6 | Set-Content (Join-Path $OutDir 'ime.json') -Encoding utf8
Get-Content (Join-Path $OutDir 'ime.json') -Encoding utf8
