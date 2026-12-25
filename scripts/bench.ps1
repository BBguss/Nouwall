#requires -Version 5.1
<#
.SYNOPSIS
Measure what one or more builds of nouwall cost: processor, memory, graphics card, handles.

.DESCRIPTION
Runs by itself on a computer nobody is using. It waits until there was no input
for a while, starts each build in turn with the same wallpapers and the same
settings, measures every case several times and saves the results after each
measurement. Works with every version from 0.1.0 on.

The first key press or mouse movement stops it. Whatever happened by then, also
after an error or Ctrl+C, it ends the nouwall it started and puts back what was
there: your nouwall if it was running, "start with Windows", the Windows
wallpaper, and %APPDATA%\nouwall. The builds never see that folder: they get a
copy of the wallpapers they need, in a folder of their own, and nothing is
written next to the programs. If the script itself is killed, the nouwall it
started ends too; -Restore puts the rest back.

It never locks the session and never switches the display off, so what nouwall
costs in those two states has to be measured by hand. Start it while the display
is on; it keeps it on.

The result says how it ended: "complete", "stopped" with the reason (such as
"laptop in use"), "not started" or "failed". The exit code is 0, 2, 3 or 1, and
4 when something could not be put back.

.EXAMPLE
scripts\bench.ps1 -Exe C:\nouwall, D:\nouwall-0.2.0 -DryRun
Print every step and change nothing.

.EXAMPLE
scripts\bench.ps1 -Exe C:\nouwall, D:\nouwall-0.2.0 -Out D:\results
Compare two versions. They take turns, so a warm computer is warm for both.

.EXAMPLE
scripts\bench.ps1 -Exe D:\nouwall-0.2.0 -Case switching -Switches 200
Switch wallpapers many times and report what grows.

.EXAMPLE
scripts\bench.ps1 -Restore
Put everything back after the script was killed.

.EXAMPLE
scripts\bench.ps1 -Compare old.json, new.json
Show the results of several runs side by side.
#>
[CmdletBinding(DefaultParameterSetName = 'Measure')]
param(
    # Folders with nouwall.exe and nouwallctl.exe.
    [Parameter(ParameterSetName = 'Measure', Mandatory, Position = 0)] [string[]] $Exe,
    # shader, video, web, paused, settings-open, settings-closed, switching.
    [Parameter(ParameterSetName = 'Measure')] [string[]] $Case = @('shader', 'video', 'web', 'paused', 'settings-open', 'settings-closed'),
    # Library ids: @{ shader = 'aurora'; video = 'my-video'; web = 'my-page' }.
    # Without it the first of each kind in your library.
    [Parameter(ParameterSetName = 'Measure')] [hashtable] $Wallpaper = @{},
    [Parameter(ParameterSetName = 'Measure')] [ValidateRange(1, 50)] [int] $Repeat = 3,
    # How long to measure, and how long to wait before that.
    [Parameter(ParameterSetName = 'Measure')] [ValidateRange(5, 3600)] [int] $Seconds = 30,
    [Parameter(ParameterSetName = 'Measure')] [ValidateRange(0, 600)] [int] $Settle = 15,
    # For the case switching: how often, and the seconds in between.
    [Parameter(ParameterSetName = 'Measure')] [ValidateRange(20, 10000)] [int] $Switches = 60,
    [Parameter(ParameterSetName = 'Measure')] [ValidateRange(1, 600)] [int] $Every = 3,
    # Start only after this long without input, and give up after waiting this long.
    [Parameter(ParameterSetName = 'Measure')] [ValidateRange(1, 1440)] [int] $IdleMinutes = 10,
    [Parameter(ParameterSetName = 'Measure')] [ValidateRange(1, 10080)] [int] $MaxWaitMinutes = 120,
    # Minimize all windows while measuring. A covered desktop costs less to draw.
    [Parameter(ParameterSetName = 'Measure')] [switch] $ShowDesktop,
    # Folder for the results.
    [Parameter(ParameterSetName = 'Measure')] [string] $Out = '.',
    [Parameter(ParameterSetName = 'Measure')] [switch] $DryRun,

    [Parameter(ParameterSetName = 'Restore', Mandatory)] [switch] $Restore,
    [Parameter(ParameterSetName = 'Compare', Mandatory)] [string[]] $Compare
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'

$RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run'
$AppData = Join-Path $env:APPDATA 'nouwall'
# Survives a restart of the computer, unlike the folder for temporary files.
$Root = Join-Path $env:LOCALAPPDATA 'nouwall-bench'
$StateFile = Join-Path $Root 'before.json'
$KnownCases = 'shader', 'video', 'web', 'paused', 'settings-open', 'settings-closed', 'switching'
$Utf8 = New-Object Text.UTF8Encoding $false

$script:Guard = $null    # watches for input
$script:Engine = $null   # the nouwall that is being measured
$script:Shell = $null    # set while the windows are minimized
$script:Boxes = @{}      # where each build keeps its settings, by its folder
$script:Code = 1

if (-not ('NouwallBench.Guard' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'bench-guard.cs') }

# --- stopping ----------------------------------------------------------------

function Assert-Quiet {
    if ($script:Guard.Stopped) { throw (New-Object OperationCanceledException $script:Guard.Stopped) }
}

function Wait-Quiet([double] $Duration) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        Assert-Quiet
        Start-Sleep -Milliseconds 100
    } while ($watch.Elapsed.TotalSeconds -lt $Duration)
}

# --- reading -----------------------------------------------------------------

# WMI and not Get-Counter: the names of these are the same in every language.
function Read-Counters([string] $Class, [string[]] $Property) {
    Assert-Quiet
    @(Get-CimInstance -Query "SELECT $($Property -join ',') FROM $Class" -OperationTimeoutSec 15)
}

# The engine and everything it started. A process id can be used again, so a
# child must be younger than its parent.
function Get-Tree([int] $Id) {
    Assert-Quiet
    $now = [DateTime]::UtcNow.ToFileTimeUtc()
    $all = [NouwallBench.Processes]::Read()
    $tree = @($all | Where-Object { $_.Id -eq $Id })
    if (-not $tree) { throw 'nouwall is not running any more.' }
    for ($i = 0; $i -lt $tree.Count; $i++) {
        $parent = $tree[$i]
        $tree += @($all | Where-Object { $_.Parent -eq $parent.Id -and $_.Id -ne $parent.Id -and $_.Created -ge $parent.Created })
    }
    [pscustomobject]@{ Time = $now; All = $all; Tree = $tree }
}

function Get-Sum($Items, [string] $Property, [double] $Unit = 1) {
    $sum = 0.0
    foreach ($i in @($Items)) { $sum += [double] $i.$Property }
    [math]::Round($sum / $Unit, 1)
}

function Get-Memory($Tree) {
    $ids = @($Tree | ForEach-Object Id)
    $gdi = 0; $user = 0
    foreach ($p in @(Get-Process -Id $ids -ErrorAction SilentlyContinue)) {
        try {
            $gdi += [NouwallBench.Native]::GetGuiResources($p.Handle, 0)
            $user += [NouwallBench.Native]::GetGuiResources($p.Handle, 1)
        } catch { Write-Verbose "process $($p.Id): $_" }
    }
    $gpu = @(Read-Counters 'Win32_PerfRawData_GPUPerformanceCounters_GPUProcessMemory' @('Name', 'DedicatedUsage', 'SharedUsage') |
        Where-Object { $_.Name -match '^pid_(\d+)_' -and [int] $Matches[1] -in $ids })
    [pscustomobject]@{
        private_mb       = Get-Sum $Tree 'PrivateBytes' 1MB
        working_set_mb   = Get-Sum $Tree 'WorkingSetPrivate' 1MB
        gpu_dedicated_mb = Get-Sum $gpu 'DedicatedUsage' 1MB
        gpu_shared_mb    = Get-Sum $gpu 'SharedUsage' 1MB
        handles          = Get-Sum $Tree 'Handles'
        gdi_objects      = [double] $gdi
        user_objects     = [double] $user
        processes        = [double] @($Tree).Count
    }
}

# Running totals, by something that stays the same for as long as they grow.
function Get-GpuTime {
    $list = @{}
    foreach ($e in Read-Counters 'Win32_PerfRawData_GPUPerformanceCounters_GPUEngine' @('Name', 'UtilizationPercentage', 'Timestamp_Sys100NS')) {
        $list[$e.Name] = $e
    }
    $list
}

function Get-Type([hashtable] $Gpu, [string] $Pattern) {
    $sum = 0.0
    foreach ($type in $Gpu.Keys) { if ($type -match $Pattern) { $sum += $Gpu[$type] } }
    [math]::Round($sum, 2)
}

function Measure-Engine([int] $Id) {
    $session = (Get-Process -Id $PID).SessionId
    $dwmIds = @(Get-Process -Name dwm -ErrorAction SilentlyContinue | Where-Object SessionId -eq $session | ForEach-Object { [int] $_.Id })
    $first = @{}; $last = @{}; $names = @{}; $ids = @()
    $memory = @(); $begin = 0.0; $end = 0.0; $switchesFirst = $null
    $gpuFirst = Get-GpuTime
    $watch = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        $now = Get-Tree $Id
        foreach ($p in $now.All) {
            $key = "$($p.Id)/$($p.Created)"
            # One that starts later did all its work in here.
            if (-not $first.ContainsKey($key)) { $first[$key] = if ($memory) { 0.0 } else { [double] $p.Cpu } }
            $last[$key] = [double] $p.Cpu
            $names[$key] = $p
        }
        $ids = @($ids + @($now.Tree | ForEach-Object Id) | Select-Object -Unique)
        $end = [double] $now.Time
        if (-not $memory) {
            $begin = $end
            $switchesFirst = [NouwallBench.Processes]::Switches($ids)
            $watch.Restart()
        }
        $memory += Get-Memory $now.Tree
        $left = $Seconds - $watch.Elapsed.TotalSeconds
        if ($left -le 0) { break }
        Wait-Quiet ([math]::Min(5, $left))
    }
    $switchesLast = [NouwallBench.Processes]::Switches($ids)
    $switchSeconds = $watch.Elapsed.TotalSeconds
    $gpuLast = Get-GpuTime

    $elapsed = $end - $begin
    $cpu = 0.0; $dwmCpu = 0.0; $own = 0.0; $others = @{}
    foreach ($key in $last.Keys) {
        # 100 % is one processor core working all the time.
        $percent = 100 * ($last[$key] - $first[$key]) / $elapsed
        $p = $names[$key]
        $name = $p.Name -replace '\.exe$', ''
        if ($p.Id -in $ids) { $cpu += $percent }
        elseif ($p.Id -in $dwmIds) { $dwmCpu += $percent }
        elseif ($p.Id -eq $PID -or $name -eq 'WmiPrvSE') { $own += $percent }
        else { $others[$name] = $percent + $(if ($others.ContainsKey($name)) { $others[$name] } else { 0.0 }) }
    }
    $switches = 0.0
    foreach ($key in $switchesLast.Keys) {
        $before = if ($switchesFirst.ContainsKey($key)) { $switchesFirst[$key] } else { 0.0 }
        $switches += [math]::Max(0.0, $switchesLast[$key] - $before)
    }
    $gpu = @{}; $dwmGpu = 0.0
    foreach ($e in $gpuLast.Values) {
        if ($e.Name -notmatch '^pid_(\d+)_.*_engtype_(.*)$') { continue }
        $owner = [int] $Matches[1]; $type = $Matches[2]
        if ($owner -notin $ids -and $owner -notin $dwmIds) { continue }
        $before = $gpuFirst[$e.Name]
        $busy = [double] $e.UtilizationPercentage
        $time = $elapsed
        if ($before) {
            $busy -= [double] $before.UtilizationPercentage
            $time = [double] $e.Timestamp_Sys100NS - [double] $before.Timestamp_Sys100NS
        }
        $percent = 100 * [math]::Max(0.0, $busy) / $time
        if ($owner -in $ids) { $gpu[$type] = $percent + $(if ($gpu.ContainsKey($type)) { $gpu[$type] } else { 0.0 }) }
        elseif ($type -eq '3D') { $dwmGpu += $percent }
    }
    $result = [ordered]@{
        measured_s        = [math]::Round($elapsed / 1e7, 1)
        cpu_percent       = [math]::Round($cpu, 2)
        switches_per_s    = [math]::Round($switches / $switchSeconds, 1)
        gpu_3d_percent    = Get-Type $gpu '^3D$'
        gpu_video_percent = Get-Type $gpu '^Video'
        gpu_other_percent = Get-Type $gpu '^(?!3D$|Video)'
        # The Windows compositor, which puts every new frame on the screen.
        dwm_cpu_percent   = [math]::Round($dwmCpu, 2)
        dwm_gpu_percent   = [math]::Round($dwmGpu, 2)
    }
    foreach ($field in $memory[0].PSObject.Properties.Name) {
        $result[$field] = [math]::Round(($memory | Measure-Object -Property $field -Average).Average, 1)
    }
    $result.private_max_mb = ($memory | Measure-Object -Property private_mb -Maximum).Maximum
    $result.others = @($others.GetEnumerator() | Where-Object Value -ge 3 | Sort-Object Value -Descending | Select-Object -First 5 |
        ForEach-Object { [pscustomobject]@{ name = $_.Key; cpu_percent = [math]::Round($_.Value, 1) } })
    $result.script_cpu_percent = [math]::Round($own, 1)
    $result
}

function Get-Power {
    $line, $percent, $saver, $mode = [NouwallBench.Native]::Power()
    [pscustomobject][ordered]@{
        source          = if ($line) { 'mains' } else { 'battery' }
        battery_percent = if ($percent -le 100) { $percent } else { $null }
        energy_saver    = $saver
        mode            = switch ($mode) {
            '00000000-0000-0000-0000-000000000000' { 'balanced' }
            '961cc777-2547-4f9d-8174-7d86181b8a7a' { 'best power efficiency' }
            'ded574b5-45a0-4f42-8737-46345c09c238' { 'best performance' }
            default { $mode }
        }
    }
}

function Get-Machine {
    $os = Get-CimInstance Win32_OperatingSystem -OperationTimeoutSec 30
    [ordered]@{
        windows   = "$($os.Version) ($($os.OSArchitecture))"
        processor = (Get-CimInstance Win32_Processor -OperationTimeoutSec 30 | Select-Object -First 1).Name.Trim()
        cores     = [Environment]::ProcessorCount
        memory_mb = [math]::Round($os.TotalVisibleMemorySize / 1KB)
        graphics  = @(Get-CimInstance Win32_VideoController -OperationTimeoutSec 30 | ForEach-Object {
            "$($_.Name), driver $($_.DriverVersion), $($_.CurrentHorizontalResolution)x$($_.CurrentVerticalResolution) @ $($_.CurrentRefreshRate) Hz"
        })
    }
}

# --- what was there before ----------------------------------------------------

function Get-RunValue {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($RunKey)
    if (-not $key) { return $null }
    try {
        if ('nouwall' -notin $key.GetValueNames()) { return $null }
        [pscustomobject]@{
            text = [string] $key.GetValue('nouwall', $null, 'DoNotExpandEnvironmentNames')
            kind = [string] $key.GetValueKind('nouwall')
        }
    } finally { $key.Close() }
}

function Test-RunValue($Want) {
    $now = Get-RunValue
    if (-not $Want -or -not $now) { return (-not $Want) -and (-not $now) }
    $now.text -ceq $Want.text -and $now.kind -eq $Want.kind
}

# Version 0.2.0 corrects "start with Windows" to itself on every start.
function Restore-RunValue($Want) {
    if (Test-RunValue $Want) { return }
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($RunKey)
    try {
        if ($Want) { $key.SetValue('nouwall', $Want.text, [Microsoft.Win32.RegistryValueKind] $Want.kind) } else { $key.DeleteValue('nouwall', $false) }
    } finally { $key.Close() }
}

function Get-WindowsWallpaper {
    [pscustomobject]@{
        monitors = @([NouwallBench.Wallpaper]::Monitors() | ForEach-Object {
            [pscustomobject]@{ id = $_; file = [NouwallBench.Wallpaper]::File($_) }
        })
        position = [NouwallBench.Wallpaper]::Position()
        color    = [NouwallBench.Wallpaper]::Color()
        shown    = Get-CopyMark
        # Also kept while a plain colour is shown.
        record   = [string] [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Control Panel\Desktop', 'WallPaper', '')
    }
}

function Test-WindowsWallpaper($Want, $Pictures) {
    $now = Get-WindowsWallpaper
    if ($now.position -ne $Want.position -or $now.color -ne $Want.color -or $now.record -ne $Want.record) { return $false }
    foreach ($m in $Want.monitors) {
        $same = @($now.monitors | Where-Object { $_.id -eq $m.id })
        if ($same -and $same[0].file -ne $m.file) { return $false }
    }
    foreach ($p in $Pictures) { if (-not $p.gone -and -not (Test-Path -LiteralPath $p.file)) { return $false } }
    $true
}

# The picture Windows itself keeps and shows, also when the chosen file is gone.
function Get-WindowsCopy([int] $Monitor) {
    foreach ($name in ('Transcoded_{0:000}' -f $Monitor), 'TranscodedWallpaper') {
        $file = Join-Path $env:APPDATA "Microsoft\Windows\Themes\$name"
        if (Test-Path -LiteralPath $file) { return $file }
    }
}

function Get-CopyMark {
    $folder = Join-Path $env:APPDATA 'Microsoft\Windows\Themes'
    @(if (Test-Path -LiteralPath $folder) {
        Get-ChildItem -LiteralPath $folder -Filter 'Transcoded*' -File | Sort-Object Name | ForEach-Object { "$($_.Name) $(Get-Content256 $_.FullName)" }
    }) -join '; '
}

function Restore-WindowsWallpaper($Want, $Pictures) {
    if ((Test-WindowsWallpaper $Want $Pictures) -and (Get-CopyMark) -eq $Want.shown) { return }
    $placed = @()
    try {
        foreach ($p in $Pictures) {
            if (Test-Path -LiteralPath $p.file) { continue }
            Copy-Item -LiteralPath $p.copy -Destination $p.file
            if ($p.gone) { $placed += $p.file }
        }
        $files = @($Want.monitors | ForEach-Object file | Select-Object -Unique)
        if ($files.Count -eq 1) { [NouwallBench.Wallpaper]::Set($null, $files[0]) }
        else { foreach ($m in $Want.monitors) { if ($m.file) { [NouwallBench.Wallpaper]::Set($m.id, $m.file) } } }
        [NouwallBench.Wallpaper]::SetPosition($Want.position)
        [NouwallBench.Wallpaper]::SetColor($Want.color)
        if ($placed) { Start-Sleep -Seconds 2 }
    } finally {
        # Windows only takes a file that exists. This one did not any more.
        foreach ($file in $placed) { Remove-Item -LiteralPath $file -Force }
    }
}

# Not Get-FileHash: PowerShell 5.1 does not find it when version 7 started it.
function Get-Content256([string] $File) {
    $sha = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::Open($File, 'Open', 'Read', 'ReadWrite, Delete')
    try { [BitConverter]::ToString($sha.ComputeHash($stream)) } finally { $stream.Dispose(); $sha.Dispose() }
}

# Every file with its size, time and, when it is small, its content.
function Get-Files([string] $Folder) {
    if (-not (Test-Path -LiteralPath $Folder)) { return }
    $skip = (Get-Item -LiteralPath $Folder).FullName.TrimEnd('\').Length + 1
    foreach ($f in Get-ChildItem -LiteralPath $Folder -Recurse -File -Force) {
        $content = if ($f.Length -le 1MB) { Get-Content256 $f.FullName } else { '' }
        [pscustomobject]@{ path = $f.FullName.Substring($skip); size = $f.Length; mark = "$($f.Length)|$($f.LastWriteTimeUtc.Ticks)|$content" }
    }
}

# Names of the files that are missing, changed or new.
function Compare-Files($Want, $Now) {
    $left = @{}
    foreach ($f in @($Now)) { $left[$f.path] = $f.mark }
    foreach ($f in @($Want)) {
        if (-not $left.ContainsKey($f.path)) { [pscustomobject]@{ path = $f.path; state = 'missing' } }
        elseif ($left[$f.path] -ne $f.mark) { [pscustomobject]@{ path = $f.path; state = 'changed' } }
        $left.Remove($f.path)
    }
    foreach ($path in $left.Keys) { [pscustomobject]@{ path = $path; state = 'new' } }
}

# Files that were not there before are moved away and not deleted. Returns their
# names.
function Restore-Files($Want, [string] $Backup, [string] $Folder, [string] $Aside) {
    foreach ($d in @(Compare-Files $Want @(Get-Files $Folder))) {
        $file = Join-Path $Folder $d.path
        if ($d.state -eq 'new') { $from = $file; $to = Join-Path $Aside $d.path } else { $from = Join-Path $Backup $d.path; $to = $file }
        New-Item -ItemType Directory -Force (Split-Path $to) | Out-Null
        if ($d.state -eq 'new') { Move-Item -LiteralPath $from -Destination $to -Force; $d.path } else { Copy-Item -LiteralPath $from -Destination $to -Force }
    }
}

function Get-Nouwall {
    $session = (Get-Process -Id $PID).SessionId
    @(Get-Process -Name nouwall, nouwallctl -ErrorAction SilentlyContinue | Where-Object SessionId -eq $session)
}

function Save-Before($Folders) {
    $running = @(Get-Nouwall | Where-Object ProcessName -eq 'nouwall')
    $paused = $false
    if ($running) {
        $answer = Invoke-Ctl (Split-Path $running[0].Path) @('status', '--json') -Yours -Any
        # 0.1.0 cannot tell.
        $paused = if ($answer.code -eq 0) { [bool] ($answer.text | ConvertFrom-Json).paused } else { $null }
    }
    New-Item -ItemType Directory $Root | Out-Null
    $wallpaper = Get-WindowsWallpaper
    $pictures = @(); $n = 0
    foreach ($file in @($wallpaper.monitors | ForEach-Object file | Where-Object { $_ } | Select-Object -Unique)) {
        $gone = -not (Test-Path -LiteralPath $file)
        $from = if ($gone) { Get-WindowsCopy $n } else { $file }
        if (-not $from -or ($gone -and -not (Test-Path -LiteralPath (Split-Path $file)))) {
            throw "The Windows wallpaper $file does not exist any more, so it could not be put back. Choose a picture first."
        }
        $copy = Join-Path $Root "picture-$n$([IO.Path]::GetExtension($file))"
        Copy-Item -LiteralPath $from -Destination $copy
        $pictures += [pscustomobject]@{ file = $file; copy = $copy; gone = $gone }
        $n++
    }
    $backup = Join-Path $Root 'backup'
    if (Test-Path -LiteralPath $AppData) { Copy-Item -LiteralPath $AppData -Destination $backup -Recurse -Force }
    $files = @(Get-Files $AppData)
    if (@(Compare-Files $files @(Get-Files $backup))) { throw 'The copy of your settings and wallpapers is not complete.' }
    $before = [ordered]@{
        date      = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
        running   = if ($running) { $running[0].Path } else { $null }
        paused    = $paused
        run       = Get-RunValue
        wallpaper = $wallpaper
        pictures  = $pictures
        files     = $files
        programs  = @($Folders | ForEach-Object { [pscustomobject]@{ folder = $_; files = @(Get-Files $_) } })
    }
    # The file comes last: when it exists, everything in it can be put back.
    [IO.File]::WriteAllText($StateFile, ($before | ConvertTo-Json -Depth 6), $Utf8)
    Read-Before
}

function Read-Before { [IO.File]::ReadAllText($StateFile) | ConvertFrom-Json }

# Every step runs, whatever happened to the ones before it. Returns what is not
# as it was. With -Late this is another run, maybe days later: what is in
# %APPDATA%\nouwall now is newer than the copy and stays.
function Restore-Before($Before, [switch] $Late) {
    $problems = New-Object Collections.Generic.List[string]
    function Step([string] $What, [scriptblock] $Do) {
        try { & $Do | Out-Null } catch { $problems.Add("$($What): $($_.Exception.Message)") }
    }
    Step 'end the measured nouwall' { Stop-Engine }
    Step 'show the windows again' {
        if ($script:Shell) { $script:Shell.UndoMinimizeAll(); $script:Shell = $null }
    }
    Step 'start with Windows' {
        Restore-RunValue $Before.run
        if (-not (Test-RunValue $Before.run)) { throw 'not as before' }
    }
    Step 'Windows wallpaper' {
        Restore-WindowsWallpaper $Before.wallpaper $Before.pictures
        if (-not (Test-WindowsWallpaper $Before.wallpaper $Before.pictures)) { throw 'not as before' }
    }
    Step 'settings and library' {
        $aside = "$Root-kept-$(Get-Date -Format 'yyyyMMdd-HHmmss')"
        $moved = @(if (-not $Late) { Restore-Files $Before.files (Join-Path $Root 'backup') $AppData $aside })
        if ($moved) { $problems.Add("$($moved.Count) new files in $AppData were moved to $aside") }
        $changed = @(Compare-Files $Before.files @(Get-Files $AppData))
        if ($changed) { throw "$($changed.Count) files are not as before, such as $($changed[0].path)" }
    }
    foreach ($p in $Before.programs) {
        Step "programs in $($p.folder)" {
            $changed = @(Compare-Files $p.files @(Get-Files $p.folder))
            if ($changed) { throw "$($changed.Count) files changed, such as $($changed[0].path)" }
        }
    }
    Step 'your nouwall' {
        $now = @(Get-Nouwall | Where-Object ProcessName -eq 'nouwall')
        if ($Before.running -and -not $now) {
            # Through Explorer, so that it does not end together with this console.
            Start-Process explorer.exe -ArgumentList ('"{0}"' -f $Before.running)
            if (-not (Wait-Engine 20)) {
                [Diagnostics.Process]::Start((New-Start $Before.running @() -Yours)).Dispose()
                if (-not (Wait-Engine 20)) { throw "$($Before.running) does not answer" }
            }
            if ($Before.paused) { Invoke-Ctl (Split-Path $Before.running) @('pause') -Yours }
            if (-not (Test-RunValue $Before.run)) { throw 'it changed "start with Windows"' }
        } elseif (-not $Before.running -and $now) { throw "$($now[0].Path) runs and did not before" }
    }
    if ($problems.Count -eq 0) {
        Step 'remove the copies' { Remove-Root }
    }
    , $problems.ToArray()
}

function Wait-Engine([double] $Limit) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    while (-not [NouwallBench.Native]::Engine(500)) {
        if ($watch.Elapsed.TotalSeconds -gt $Limit) { return $false }
        Start-Sleep -Milliseconds 200
    }
    $true
}

function Remove-Root {
    if (-not (Test-Path -LiteralPath $Root)) { return }
    # WebView2 closes its files a little after nouwall is gone.
    for ($try = 1; ; $try++) {
        try { Remove-Item -LiteralPath $Root -Recurse -Force; return } catch { if ($try -ge 20) { throw } }
        Start-Sleep -Milliseconds 500
    }
}

# --- controlling nouwall ------------------------------------------------------

# The measured nouwall and its commands get folders of their own, yours does not.
function New-Start([string] $File, [string[]] $Arguments, [switch] $Yours) {
    $info = New-Object Diagnostics.ProcessStartInfo $File
    $info.Arguments = @($Arguments | ForEach-Object { '"{0}"' -f $_ }) -join ' '
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.WorkingDirectory = $env:SystemRoot
    if (-not $Yours) {
        $box = $script:Boxes[(Split-Path $File)]
        if (-not $box) { throw "$File has no settings folder of its own." }
        $info.EnvironmentVariables['APPDATA'] = Join-Path $box 'roaming'
        $info.EnvironmentVariables['LOCALAPPDATA'] = Join-Path $box 'local'
    }
    $info
}

function Invoke-Ctl([string] $Folder, [string[]] $Arguments, [switch] $Yours, [switch] $Any) {
    $info = New-Start (Join-Path $Folder 'nouwallctl.exe') $Arguments -Yours:$Yours
    $info.RedirectStandardOutput = $true
    $info.StandardOutputEncoding = $Utf8
    $process = [Diagnostics.Process]::Start($info)
    try {
        $text = $process.StandardOutput.ReadToEndAsync()
        if (-not $process.WaitForExit(15000)) { $process.Kill(); throw "nouwallctl $Arguments does not end." }
        $answer = [pscustomobject]@{ code = $process.ExitCode; text = $text.Result.Trim() }
    } finally { $process.Dispose() }
    if (-not $Any -and $answer.code -ne 0) { throw "nouwallctl $Arguments failed: $($answer.text)" }
    $answer
}

# Same settings for every version: nothing that slows down, pauses or asks by itself.
function New-Config([string] $Id) {
    @(
        '[general]', 'fps_cap = 60', 'pause_on_fullscreen = false', 'pause_on_maximized = false', 'pause_on_battery = false',
        'battery_saver = false', 'mute = true', 'auto_downgrade = false', 'suppress_warnings = true', 'check_updates = false',
        'still_on_quit = false', '', '[[assign]]', 'monitor = "all"', ('wallpaper = "{0}"' -f $Id), ''
    ) -join [Environment]::NewLine
}

function New-Box([string] $Folder, [string[]] $Ids) {
    $box = Join-Path $Root "run-$($script:Boxes.Count)"
    $library = Join-Path $box 'roaming\nouwall\library'
    New-Item -ItemType Directory -Force $library, (Join-Path $box 'local') | Out-Null
    foreach ($id in $Ids) { Copy-Item -LiteralPath (Join-Path $AppData "library\$id") -Destination $library -Recurse }
    $marker = Join-Path $AppData 'library\.builtin'
    if (Test-Path -LiteralPath $marker) { Copy-Item -LiteralPath $marker -Destination $library }
    $script:Boxes[$Folder] = $box
}

function Start-Engine([string] $Folder, [string] $Id, $Before) {
    [IO.File]::WriteAllText((Join-Path $script:Boxes[$Folder] 'roaming\nouwall\config.toml'), (New-Config $Id), $Utf8)
    Assert-Quiet
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $job = New-Object NouwallBench.Job
    $script:Engine = [pscustomobject]@{ Folder = $Folder; Job = $job; Process = $null; StartMs = 0 }
    $process = [Diagnostics.Process]::Start((New-Start (Join-Path $Folder 'nouwall.exe') @()))
    $script:Engine.Process = $process
    try { $job.Add($process.Handle) } catch { $process.Kill(); throw }
    while ([NouwallBench.Native]::Engine(200) -ne $process.Id) {
        Assert-Quiet
        if ($process.HasExited) { throw "nouwall ended right after the start with code $($process.ExitCode)." }
        if ($watch.Elapsed.TotalSeconds -gt 60) { throw 'nouwall does not answer.' }
        Start-Sleep -Milliseconds 20
    }
    $script:Engine.StartMs = [math]::Round($watch.Elapsed.TotalMilliseconds)
    Restore-RunValue $Before.run
}

# Asks first. What is still there after that ends with the job. Must also work
# after the script was stopped, so nothing in here asks the guard.
function Stop-Engine {
    $engine = $script:Engine
    if (-not $engine) { return }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $clean = $false; $left = 0
    try {
        if ($engine.Process -and -not $engine.Process.HasExited) {
            Invoke-Ctl $engine.Folder @('quit') -Any | Out-Null
            $clean = $engine.Process.WaitForExit(10000)
        }
        while ($engine.Job.Active() -and $watch.Elapsed.TotalSeconds -lt 15) { Start-Sleep -Milliseconds 100 }
        $left = $engine.Job.Active()
    } finally {
        $engine.Job.Dispose()
        $script:Engine = $null
    }
    [pscustomobject]@{ clean = $clean; seconds = [math]::Round($watch.Elapsed.TotalSeconds, 1); left = [int] $left }
}

# --- cases --------------------------------------------------------------------

function Measure-Case([string] $Folder, [string] $Name, $Ids, $Before) {
    $id = if ($Name -in 'video', 'web') { $Ids[$Name] } else { $Ids['shader'] }
    Start-Engine $Folder $id $Before
    $process = $script:Engine.Process.Id
    $extra = [ordered]@{}
    Wait-Quiet $Settle
    switch ($Name) {
        'paused' { Invoke-Ctl $Folder @('pause') | Out-Null }
        { $_ -in 'settings-open', 'settings-closed' } {
            Invoke-Ctl $Folder @('settings') | Out-Null
            Wait-Quiet 10
            if (-not [NouwallBench.Native]::SettingsOpen()) { throw 'The settings window did not open.' }
        }
        'settings-closed' {
            [NouwallBench.Native]::CloseSettings() | Out-Null
            Wait-Quiet 2
            if ([NouwallBench.Native]::SettingsOpen()) { throw 'The settings window did not close.' }
        }
        'switching' {
            # The first round through all of them fills caches; growth counts from there.
            $list = @($Ids.Values | Select-Object -Unique)
            $warm = [math]::Max($list.Count, [math]::Floor($Switches / 10))
            for ($i = 1; $i -le $warm + $Switches; $i++) {
                Invoke-Ctl $Folder @('apply', $list[$i % $list.Count], '--force') | Out-Null
                Wait-Quiet $Every
                if ($i -ne $warm -and $i -ne $warm + $Switches) { continue }
                # Always with the same wallpaper on screen, or the two cannot be compared.
                Invoke-Ctl $Folder @('apply', $id, '--force') | Out-Null
                Wait-Quiet ([math]::Max(10, $Settle))
                $memory = Get-Memory (Get-Tree $process).Tree
                if ($i -eq $warm) { $start = $memory }
                else { foreach ($p in $memory.PSObject.Properties) { $extra["grown_$($p.Name)"] = [math]::Round($p.Value - $start.($p.Name), 1) } }
            }
        }
    }
    if ($Name -in 'paused', 'settings-open', 'settings-closed') { Wait-Quiet $Settle }
    $sample = [ordered]@{ wallpaper = $id; start_ms = $script:Engine.StartMs }
    $sample.power = Get-Power
    $sample.maximized_window = [NouwallBench.Native]::MaximizedWindow()
    foreach ($e in (Measure-Engine $process).GetEnumerator()) { $sample[$e.Key] = $e.Value }
    foreach ($e in $extra.GetEnumerator()) { $sample[$e.Key] = $e.Value }
    # Last: asking wakes the engine up. 0.1.0 cannot answer.
    $answer = Invoke-Ctl $Folder @('status', '--json') -Any
    $sample.engine = if ($answer.code -eq 0) { ($answer.text | ConvertFrom-Json).stats } else { $null }
    $sample.quit = Stop-Engine
    $sample
}

# --- results ------------------------------------------------------------------

$Columns = 'start_ms', 'cpu_percent', 'switches_per_s', 'gpu_3d_percent', 'gpu_video_percent', 'gpu_other_percent', 'dwm_cpu_percent',
    'dwm_gpu_percent', 'private_mb', 'private_max_mb', 'working_set_mb', 'gpu_dedicated_mb', 'gpu_shared_mb', 'handles', 'gdi_objects',
    'user_objects', 'processes', 'grown_private_mb', 'grown_gpu_shared_mb', 'grown_handles', 'grown_gdi_objects', 'grown_user_objects'

function Get-Median([double[]] $Values) {
    $sorted = @($Values | Sort-Object)
    $half = [math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2) { $sorted[$half] } else { ($sorted[$half - 1] + $sorted[$half]) / 2 }
}

# Median, lowest and highest of every number, per case and build.
function Get-Summary($Samples) {
    $good = @($Samples | Where-Object { -not $_.PSObject.Properties['error'] })
    foreach ($case in @($good | ForEach-Object case | Select-Object -Unique)) {
        foreach ($build in @($good | ForEach-Object build | Select-Object -Unique)) {
            $some = @($good | Where-Object { $_.case -eq $case -and $_.build -eq $build })
            if (-not $some) { continue }
            foreach ($c in $Columns) {
                if (-not $some[0].PSObject.Properties[$c]) { continue }
                $values = @($some | ForEach-Object { [double] $_.$c })
                $range = $values | Measure-Object -Minimum -Maximum
                [pscustomobject][ordered]@{
                    case = $case; build = $build; value = $c; median = [math]::Round((Get-Median $values), 2)
                    lowest = $range.Minimum; highest = $range.Maximum; samples = $values.Count
                }
            }
        }
    }
}

# One table per case, one line per number, one column per build.
function Format-Summary($Summary) {
    foreach ($case in @($Summary | ForEach-Object case | Select-Object -Unique)) {
        $rows = foreach ($c in $Columns) {
            $row = [ordered]@{ value = $c }
            foreach ($s in @($Summary | Where-Object { $_.case -eq $case -and $_.value -eq $c })) {
                $row[$s.build] = '{0} ({1} - {2}, n={3})' -f $s.median, $s.lowest, $s.highest, $s.samples
            }
            if ($row.Count -gt 1) { [pscustomobject] $row }
        }
        "$($case): median (lowest - highest, number of samples)"
        ($rows | Format-Table -Property * -AutoSize | Out-String -Width 240).TrimEnd()
        ''
    }
}

# What makes numbers hard to compare.
function Get-Notes($Samples) {
    $good = @($Samples | Where-Object { -not $_.PSObject.Properties['error'] })
    $power = @($good | ForEach-Object { "$($_.power.source), $($_.power.mode)$(if ($_.power.energy_saver) { ', energy saver' })" } | Select-Object -Unique)
    if ($power) { "Power: $($power -join ' / ')$(if ($power.Count -gt 1) { ' (it changed between the measurements)' })" }
    $covered = @($good | Where-Object { $_.maximized_window }).Count
    if ($covered) { "A maximized window covered the desktop in $covered of $($good.Count) measurements." }
    foreach ($o in @($good | ForEach-Object { $_.others } | Group-Object name | Sort-Object Count -Descending | Select-Object -First 5)) {
        "Also busy: $($o.Name), up to $(($o.Group | Measure-Object cpu_percent -Maximum).Maximum) % of a core, in $($o.Count) of $($good.Count) measurements."
    }
    foreach ($s in @($good | Where-Object { -not $_.quit.clean -or $_.quit.left })) { "$($s.build) did not end cleanly after $($s.case), round $($s.round)." }
    foreach ($s in @($Samples | Where-Object { $_.PSObject.Properties['error'] })) { "$($s.build), $($s.case), round $($s.round) failed: $($s.error)" }
}

function Save-Result($Result, [string] $Path) {
    $Result.summary = @(Get-Summary $Result.samples)
    $Result.notes = @(Get-Notes $Result.samples)
    [IO.File]::WriteAllText("$Path.json", ($Result | ConvertTo-Json -Depth 8), $Utf8)
    [IO.File]::WriteAllText("$Path.txt", (@(Format-Summary $Result.summary) + $Result.notes -join [Environment]::NewLine), $Utf8)
}

# --- plan ---------------------------------------------------------------------

# Kind of a wallpaper, or nothing.
function Get-Kind([string] $Folder) {
    $file = Join-Path $Folder 'wallpaper.toml'
    if ((Test-Path -LiteralPath $file) -and [IO.File]::ReadAllText($file) -match '(?m)^kind\s*=\s*"(\w+)"') { $Matches[1] }
}

function Get-Wallpapers([hashtable] $Wanted) {
    $found = [ordered]@{}
    $library = Join-Path $AppData 'library'
    $folders = @(if (Test-Path -LiteralPath $library) { Get-ChildItem -LiteralPath $library -Directory | Sort-Object Name })
    foreach ($kind in 'shader', 'video', 'web') {
        if ($Wanted[$kind]) {
            $folder = Join-Path $library $Wanted[$kind]
            if ((Get-Kind $folder) -ne $kind) { throw "$($Wanted[$kind]) is not a $kind wallpaper in your library." }
            $found[$kind] = (Get-Item -LiteralPath $folder).Name
            continue
        }
        $first = $folders | Where-Object { (Get-Kind $_.FullName) -eq $kind } | Select-Object -First 1
        if ($first) { $found[$kind] = $first.Name }
    }
    $found
}

function Get-Busy {
    if (-not [NouwallBench.Native]::Unlocked()) { return 'the session is locked' }
    if ($script:Guard -and -not $script:Guard.DisplayOn) { return 'the display is off' }
    if ([NouwallBench.Native]::FullScreen()) { return 'a full-screen program is running' }
    if ([NouwallBench.Native]::IdleSeconds() -lt 60 * $IdleMinutes) { return 'the laptop is in use' }
}

function Get-Plan {
    $identity = New-Object Security.Principal.WindowsPrincipal ([Security.Principal.WindowsIdentity]::GetCurrent())
    if ($identity.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Run this without administrator rights, as nouwall itself runs.' }
    if ((Get-Process -Id $PID).SessionId -ne [NouwallBench.Native]::WTSGetActiveConsoleSessionId()) { throw 'Run this in the session that is on the screen.' }
    if (Test-Path -LiteralPath $StateFile) { throw "An earlier run was killed and did not put everything back. Run this script with -Restore first." }
    if (Test-Path -LiteralPath $Root) { throw "$Root is left from an earlier run that did not get to change anything. Delete it first." }

    # powershell -File hands over a list as one text.
    $folders = @(foreach ($e in $Exe -split ',') {
        $e = $e.Trim()
        foreach ($name in 'nouwall.exe', 'nouwallctl.exe') {
            if (-not (Test-Path -LiteralPath (Join-Path $e $name) -PathType Leaf)) { throw "$name is missing in $e." }
        }
        (Get-Item -LiteralPath $e).FullName.TrimEnd('\')
    })
    if (@($folders | Select-Object -Unique).Count -ne $folders.Count) { throw 'The same folder is given twice.' }
    $names = @(foreach ($c in $Case -split ',') {
        $c = $c.Trim()
        if ($c -in 'locked', 'display-off') { continue }
        if ($c -notin $KnownCases) { throw "There is no case $c. Known: $($KnownCases -join ', ')." }
        $c
    })
    if (-not (Test-Path -LiteralPath $Out -PathType Container)) { throw "The folder $Out does not exist." }
    $results = (Get-Item -LiteralPath $Out).FullName.TrimEnd('\')
    foreach ($f in @($folders) + $AppData) {
        if ("$results\".StartsWith("$f\", [StringComparison]::OrdinalIgnoreCase)) { throw "The results must not go into $f. Use -Out." }
    }
    $running = @(Get-Nouwall | Where-Object ProcessName -eq 'nouwall')
    if ($running.Count -gt 1) { throw 'More than one nouwall is running.' }
    if ($running -and -not (Test-Path -LiteralPath (Join-Path (Split-Path $running[0].Path) 'nouwallctl.exe'))) { throw 'The nouwall that is running has no nouwallctl.exe next to it.' }
    if ([NouwallBench.Wallpaper]::Slideshow()) { throw 'Windows shows a slideshow of pictures. That ends when nouwall quits, and this script could not put it back. Choose one picture first.' }

    $ids = Get-Wallpapers $Wallpaper
    if (-not $ids['shader']) { throw 'There is no shader wallpaper in your library.' }
    $missing = @($names | Where-Object { $_ -in 'video', 'web' -and -not $ids[$_] })
    $names = @($names | Where-Object { $_ -notin $missing })
    if (-not $names) { throw 'No case is left to measure.' }

    $label = @{}
    foreach ($f in $folders) { $label[$f] = [Diagnostics.FileVersionInfo]::GetVersionInfo((Join-Path $f 'nouwall.exe')).ProductVersion }
    foreach ($f in $folders) { if (-not $label[$f] -or @($folders | Where-Object { $label[$_] -eq $label[$f] }).Count -gt 1) { $label[$f] = "$($label[$f]) $(Split-Path $f -Leaf)".Trim() } }

    $settings = @(Get-Files $AppData)
    $size = Get-Sum $settings 'size'
    $copied = 0.0
    foreach ($id in @($ids.Values | Select-Object -Unique)) { $copied += Get-Sum @(Get-ChildItem -LiteralPath (Join-Path $AppData "library\$id") -Recurse -File -Force) 'Length' }
    $copied *= $folders.Count
    $free = (New-Object IO.DriveInfo ([IO.Path]::GetPathRoot($Root))).AvailableFreeSpace
    if ($free -lt $size + $copied + 1GB) { throw "Not enough free space for the copies: $([math]::Round(($size + $copied) / 1MB)) MB and 1 GB to spare." }

    $each = 10 + $Settle + $Seconds
    $time = 0
    foreach ($n in $names) {
        $time += $each + $(switch ($n) { 'paused' { $Settle } { $_ -like 'settings-*' } { 12 + $Settle } 'switching' { 1.1 * $Switches * ($Every + 1) + 2 * [math]::Max(10, $Settle) } default { 0 } })
    }
    [pscustomobject]@{
        Folders = $folders; Label = $label; Cases = $names; Missing = $missing; Ids = $ids; Out = $results
        Running = if ($running) { $running[0].Path } else { $null }; CopyMb = [math]::Round(($size + $copied) / 1MB)
        Files = $settings.Count; Minutes = [math]::Ceiling($time * $Repeat * $folders.Count / 60)
    }
}

function Show-Plan($Plan) {
    $run = Get-RunValue
    $windows = Get-WindowsWallpaper
    $power = Get-Power
    $n = $Plan.Cases.Count * $Plan.Folders.Count * $Repeat
    'What this does:'
    " 1. Wait until there was no input for $IdleMinutes minutes, the session is unlocked, the display is on and no full-screen program runs."
    "    Give up after $MaxWaitMinutes minutes. Keep the display on from the start to the end. Nothing else is changed while it waits."
    " 2. Copy $AppData ($($Plan.Files) files) and what the tests need to $Root, $($Plan.CopyMb) MB together."
    "    Write down: start with Windows = $(if ($run) { $run.text } else { 'off' });"
    "    Windows wallpaper = $(@($windows.monitors | ForEach-Object { if (-not $_.file) { 'plain colour' } elseif (Test-Path -LiteralPath $_.file) { $_.file } else { "$($_.file) (that file is gone; the copy Windows shows is saved instead)" } } | Select-Object -Unique) -join ', ')."
    if ($Plan.Running) { " 3. Quit the running $($Plan.Running) with its own nouwallctl." } else { ' 3. No nouwall is running, so there is none to quit.' }
    if ($ShowDesktop) { '    Minimize all windows.' } else { '    Leave the windows as they are. -ShowDesktop minimizes them, so the wallpaper is really drawn.' }
    " 4. Measure $n times, about $($Plan.Minutes) minutes. Each time: start nouwall with a settings folder of its own, put back"
    "    start with Windows if it changed it, wait $Settle s, measure for $Seconds s, quit it."
    foreach ($f in $Plan.Folders) { "      build $($Plan.Label[$f]) in $f" }
    foreach ($c in $Plan.Cases) {
        $what = if ($c -in 'video', 'web') { $Plan.Ids[$c] } elseif ($c -eq 'switching') { "$Switches switches between $(@($Plan.Ids.Values) -join ', ')" } else { $Plan.Ids['shader'] }
        "      case $c with $what, $Repeat times"
    }
    foreach ($c in $Plan.Missing) { "      skipped: $c, there is no $c wallpaper in your library" }
    '      skipped: locked and display-off, because this script never locks the session or switches the display off'
    "    Save the results in $($Plan.Out) after each one."
    ' 5. At the first key press or mouse movement, when the session is locked, after an error and at the end:'
    '    quit the measured nouwall (or end it after 10 s), show the windows again, put back start with Windows, the Windows'
    "    wallpaper and $AppData if anything differs$(if ($Plan.Running) { ', start your nouwall again' }), check all of it and delete the copies."
    "Now: $(if ($busy = Get-Busy) { $busy } else { 'ready' }), idle for $([math]::Round([NouwallBench.Native]::IdleSeconds() / 60, 1)) minutes, on $($power.source), power mode $($power.mode)."
}

# --- run ----------------------------------------------------------------------

function Wait-UntilIdle {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $said = ''
    while ($true) {
        Assert-Quiet
        $tick = [NouwallBench.Native]::LastInputTick()
        $busy = Get-Busy
        if (-not $busy) { $script:Guard.Arm($tick); return $null }
        if ($watch.Elapsed.TotalMinutes -ge $MaxWaitMinutes) { return $busy }
        if ($busy -ne $said) { Write-Host "Waiting, $busy."; $said = $busy }
        Start-Sleep -Seconds 1
    }
}

function Invoke-Bench($Plan) {
    $path = Join-Path $Plan.Out "bench-$(Get-Date -Format 'yyyyMMdd-HHmmss')"
    $result = [ordered]@{
        result = 'not started'; reason = $null; put_back = $null
        started = $null; ended = $null
        repeat = $Repeat; seconds = $Seconds; settle = $Settle; show_desktop = [bool] $ShowDesktop
        skipped = @('locked', 'display-off') + $Plan.Missing
        builds = @($Plan.Folders | ForEach-Object { [ordered]@{ build = $Plan.Label[$_]; folder = $_; bytes = (Get-Item -LiteralPath (Join-Path $_ 'nouwall.exe')).Length } })
        machine = Get-Machine; samples = @(); summary = @(); notes = @()
    }
    $total = $Plan.Cases.Count * $Plan.Folders.Count * $Repeat
    $before = $null
    $only = New-Object Threading.Mutex $false, 'Local\nouwall-bench'
    if (-not $only.WaitOne(0)) { throw 'This script is already running.' }
    $script:Guard = New-Object NouwallBench.Guard
    try {
        if (-not $script:Guard.KeepsDisplayOn) { throw 'Windows does not let this script keep the display on.' }
        $busy = Wait-UntilIdle
        if ($busy) {
            $result.reason = $busy; $script:Code = 3
        } else {
            $result.started = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
            # Things may have changed since the start.
            $Plan = Get-Plan
            $total = $Plan.Cases.Count * $Plan.Folders.Count * $Repeat
            Assert-Quiet
            $before = Save-Before $Plan.Folders
            Assert-Quiet
            if ($before.running) {
                Invoke-Ctl (Split-Path $before.running) @('quit') -Yours | Out-Null
                for ($i = 0; Get-Nouwall; $i++) {
                    if ($i -ge 100) { throw 'Your nouwall does not quit.' }
                    Start-Sleep -Milliseconds 100
                }
            }
            if ($ShowDesktop) { $script:Shell = New-Object -ComObject Shell.Application; $script:Shell.MinimizeAll() }
            foreach ($f in $Plan.Folders) { New-Box $f @($Plan.Ids.Values | Select-Object -Unique) }
            $failed = 0
            foreach ($round in 1..$Repeat) {
                foreach ($case in $Plan.Cases) {
                    foreach ($folder in $Plan.Folders) {
                        $build = $Plan.Label[$folder]
                        $sample = [ordered]@{ case = $case; build = $build; round = $round; time = Get-Date -Format 'HH:mm:ss' }
                        try {
                            foreach ($e in (Measure-Case $folder $case $Plan.Ids $before).GetEnumerator()) { $sample[$e.Key] = $e.Value }
                            $failed = 0
                        } catch {
                            Assert-Quiet
                            $sample.error = $_.Exception.Message
                            $log = Join-Path $script:Boxes[$folder] 'local\nouwall\nouwall.log'
                            if (Test-Path -LiteralPath $log) { Copy-Item -LiteralPath $log -Destination "$path.log" -Force }
                            Stop-Engine | Out-Null
                            $failed++
                        }
                        $result.samples += [pscustomobject] $sample
                        Save-Result $result $path
                        Write-Host "$($result.samples.Count) of $($total): $case, $build, $(if ($sample['error']) { $sample.error } else { "$($sample.cpu_percent) % CPU, $($sample.private_mb) MB" })"
                        if ($failed -ge 3) { throw 'Three measurements in a row failed.' }
                    }
                }
            }
            $result.result = 'complete'; $script:Code = 0
        }
    } catch {
        if ($script:Guard.Stopped) { $result.result = 'stopped'; $result.reason = $script:Guard.Stopped; $script:Code = 2 }
        else { $result.result = 'failed'; $result.reason = "$($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))"; $script:Code = 1 }
    } finally {
        try {
            if ($before) {
                Write-Host 'Putting everything back ...'
                $result.put_back = Restore-Before $before
                if ($result.put_back) { $script:Code = 4 }
            } elseif ((Test-Path -LiteralPath $Root) -and -not (Test-Path -LiteralPath $StateFile)) { Remove-Root }
        } finally {
            $script:Guard.Dispose()
            $only.ReleaseMutex()
        }
    }
    $result.ended = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
    Save-Result $result $path
    @(Format-Summary $result.summary) + $result.notes | Write-Host
    $good = @($result.samples | Where-Object { -not $_.PSObject.Properties['error'] }).Count
    Write-Host "Result: $($result.result)$(if ($result.reason) { ", $($result.reason)" }). $good of $total measurements finished. Saved $path.json and $path.txt"
    if ($before) {
        if ($result.put_back) {
            Write-Host "Not as before: $($result.put_back -join '; '). The copies are in $Root; -Restore tries again."
        } else {
            Write-Host 'Everything is as it was before.'
            if ($before.running -and $null -eq $before.paused) { Write-Host 'Your nouwall runs again. Its version does not tell whether it was paused, so it is not.' }
        }
    }
}

if ($Compare) {
    $samples = @(foreach ($file in $Compare -split ',') {
        $run = [IO.File]::ReadAllText((Resolve-Path -LiteralPath $file.Trim())) | ConvertFrom-Json
        "$(Split-Path $file -Leaf): $($run.result), $($run.machine.processor), $($run.machine.windows)" | Write-Host
        foreach ($s in $run.samples) { $s.build = "$($s.build) [$([IO.Path]::GetFileNameWithoutExtension($file))]"; $s }
    })
    Format-Summary @(Get-Summary $samples)
    exit 0
}

if ($Restore) {
    if (-not (Test-Path -LiteralPath $StateFile)) { 'There is nothing to put back.'; exit 0 }
    $before = Read-Before
    "Putting back what was there on $($before.date) ..."
    $problems = Restore-Before $before -Late
    if ($problems) { "Not as before: $($problems -join '; '). The copies stay in $Root."; exit 4 }
    'Everything is as it was before.'
    exit 0
}

$plan = Get-Plan
Show-Plan $plan
if ($DryRun) { 'This was a dry run: nothing was started, written or changed.'; exit 0 }
Invoke-Bench $plan | Out-Null
exit $script:Code
