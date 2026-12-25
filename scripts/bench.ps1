#requires -Version 5.1
<#
.SYNOPSIS
Measure what a running nouwall costs: processor, memory, graphics card, handles.

.DESCRIPTION
Works with every version from 0.1.0 on, so two versions can be compared on the
same computer. Everything is read from Windows' own counters and covers nouwall
together with the WebView2 processes it started. Start nouwall first.

Without -Apply nothing is changed: the script asks you to bring nouwall into each
state. With -Apply, and with -Soak, it switches wallpapers itself, puts your
config.toml back at the end and resumes nouwall. Only the case "locked" still
needs somebody at the keyboard.

Leave the computer alone while it measures, with the desktop visible: nouwall
stops behind a maximized window, and other programs change the numbers.

.EXAMPLE
scripts\bench.ps1
Ask for each state in turn and measure it for a minute.

.EXAMPLE
scripts\bench.ps1 -Apply @{ shader = 'aurora'; video = 'my-1080p30-video'; web = 'my-page' }
The same, but switch by itself. The ids are the ones "nouwallctl list" shows.

.EXAMPLE
scripts\bench.ps1 -Soak
Switch wallpapers 200 times and report what grows.

.EXAMPLE
scripts\bench.ps1 -Compare old.json, new.json
Show two results side by side.
#>
[CmdletBinding(DefaultParameterSetName = 'Measure')]
param(
    # States to measure, in this order.
    [Parameter(ParameterSetName = 'Measure')]
    [ValidateSet('shader', 'video', 'web', 'paused', 'locked', 'settings-open', 'settings-closed')]
    [string[]] $Case = @('shader', 'video', 'web', 'paused', 'locked', 'settings-open', 'settings-closed'),
    # Library ids for the cases shader, video and web.
    [Parameter(ParameterSetName = 'Measure')]
    [hashtable] $Apply,
    # How long to measure each state, and how long to wait before that.
    [Parameter(ParameterSetName = 'Measure')] [ValidateRange(5, 3600)] [int] $Seconds = 60,
    [Parameter(ParameterSetName = 'Measure')] [ValidateRange(0, 600)] [int] $Settle = 20,

    [Parameter(ParameterSetName = 'Soak', Mandatory)] [switch] $Soak,
    [Parameter(ParameterSetName = 'Soak')] [ValidateRange(20, 10000)] [int] $Switches = 200,
    # Seconds between two switches.
    [Parameter(ParameterSetName = 'Soak')] [ValidateRange(1, 600)] [int] $Every = 3,
    # Library ids to switch between; all of them when left out.
    [Parameter(ParameterSetName = 'Soak')] [string[]] $Wallpaper,

    [Parameter(ParameterSetName = 'Compare', Mandatory)] [ValidateCount(2, 2)] [string[]] $Compare,

    # Folder for the results.
    [Parameter(ParameterSetName = 'Measure')] [Parameter(ParameterSetName = 'Soak')] [string] $Out = '.',
    # Do not ask before wallpapers are switched.
    [Parameter(ParameterSetName = 'Measure')] [Parameter(ParameterSetName = 'Soak')] [switch] $Yes
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'

# --- reading -----------------------------------------------------------------

# WMI and not Get-Counter: the names of these are the same in every language.
function Read-Counters([string] $Class, [string[]] $Property, [string] $Where) {
    $query = "SELECT $($Property -join ',') FROM $Class"
    if ($Where) { $query += " WHERE $Where" }
    @(Get-CimInstance -Query $query -OperationTimeoutSec 30)
}

if (-not ('NouwallBench.Gui' -as [type])) {
    Add-Type -Namespace NouwallBench -Name Gui -MemberDefinition '[DllImport("user32.dll")] public static extern uint GetGuiResources(IntPtr process, uint kind);'
}

function Get-Engine {
    $found = @(Get-Process -Name nouwall -ErrorAction SilentlyContinue)
    if ($found.Count -ne 1) { throw "Expected one running nouwall.exe, found $($found.Count)." }
    $found[0]
}

# The engine and everything it started. A process id can be used again, so a
# child must be younger than its parent.
function Get-Tree([int] $Root) {
    $all = Read-Counters 'Win32_PerfRawData_PerfProc_Process' @(
        'Name', 'IDProcess', 'CreatingProcessID', 'ElapsedTime', 'PercentProcessorTime', 'PrivateBytes',
        'WorkingSetPrivate', 'HandleCount', 'Timestamp_Sys100NS')
    $all = @($all | Where-Object { $_.Name -ne '_Total' })
    $tree = @($all | Where-Object { $_.IDProcess -eq $Root })
    if (-not $tree) { throw 'nouwall is not running any more.' }
    for ($i = 0; $i -lt $tree.Count; $i++) {
        $parent = $tree[$i]
        $tree += @($all | Where-Object {
            $_.CreatingProcessID -eq $parent.IDProcess -and $_.IDProcess -ne $parent.IDProcess -and $_.ElapsedTime -ge $parent.ElapsedTime
        })
    }
    $session = (Get-Process -Id $Root).SessionId
    $dwm = @(Get-Process -Name dwm -ErrorAction SilentlyContinue | Where-Object SessionId -eq $session | ForEach-Object Id)
    [pscustomobject]@{ Tree = $tree; Dwm = @($all | Where-Object { $_.IDProcess -in $dwm }) }
}

function Get-Memory($Tree) {
    $ids = @($Tree | ForEach-Object { [int] $_.IDProcess })
    $gdi = 0; $user = 0
    foreach ($p in @(Get-Process -Id $ids -ErrorAction SilentlyContinue)) {
        try {
            $gdi += [NouwallBench.Gui]::GetGuiResources($p.Handle, 0)
            $user += [NouwallBench.Gui]::GetGuiResources($p.Handle, 1)
        } catch { Write-Verbose "process $($p.Id): $_" }
    }
    $gpu = @(Read-Counters 'Win32_PerfRawData_GPUPerformanceCounters_GPUProcessMemory' @('Name', 'DedicatedUsage', 'SharedUsage') |
        Where-Object { $_.Name -match '^pid_(\d+)_' -and [int] $Matches[1] -in $ids })
    [pscustomobject]@{
        private_mb        = Get-Sum $Tree 'PrivateBytes' 1MB
        working_set_mb    = Get-Sum $Tree 'WorkingSetPrivate' 1MB
        gpu_dedicated_mb  = Get-Sum $gpu 'DedicatedUsage' 1MB
        gpu_shared_mb     = Get-Sum $gpu 'SharedUsage' 1MB
        handles           = Get-Sum $Tree 'HandleCount'
        gdi_objects       = [double] $gdi
        user_objects      = [double] $user
        processes         = [double] $Tree.Count
    }
}

function Get-Sum($Items, [string] $Property, [double] $Unit = 1) {
    $sum = 0.0
    foreach ($i in @($Items)) { $sum += [double] $i.$Property }
    [math]::Round($sum / $Unit, 1)
}

# Running totals, by something that stays the same for as long as they grow.
function Get-GpuTime {
    $list = @{}
    foreach ($e in Read-Counters 'Win32_PerfRawData_GPUPerformanceCounters_GPUEngine' @('Name', 'UtilizationPercentage', 'Timestamp_Sys100NS')) {
        $list[$e.Name] = $e
    }
    $list
}

function Get-Switches($Tree) {
    $list = @{}
    $where = ($Tree | ForEach-Object { "IDProcess=$($_.IDProcess)" }) -join ' OR '
    foreach ($t in Read-Counters 'Win32_PerfRawData_PerfProc_Thread' @('IDProcess', 'IDThread', 'ContextSwitchesPersec') $where) {
        $list["$($t.IDProcess)/$($t.IDThread)"] = [double] $t.ContextSwitchesPersec
    }
    $list
}

# What the engine says about itself; 0.1.0 cannot.
function Get-EngineStats {
    try {
        $text = & $script:Ctl status --json 2>$null
        if ($LASTEXITCODE -eq 0) { return ($text -join [Environment]::NewLine | ConvertFrom-Json).stats }
    } catch { Write-Verbose "status: $_" }
    $null
}

# --- measuring ---------------------------------------------------------------

function Measure-State([string] $Name) {
    Write-Host "  ${Name}: measuring for $Seconds s ..."
    $first = @{}; $last = @{}; $dwmFirst = 0.0; $dwmLast = 0.0
    $memory = @(); $begin = 0; $end = 0
    $gpuFirst = Get-GpuTime
    $stop = (Get-Date).AddSeconds($Seconds)
    $switchesFirst = $null
    $watch = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        $now = Get-Tree $script:Engine.Id
        $begins = $memory.Count -eq 0
        foreach ($p in $now.Tree) {
            $key = "$($p.IDProcess)/$($p.ElapsedTime)"
            # One that starts later did all its work in here.
            if (-not $first.ContainsKey($key)) { $first[$key] = if ($begins) { [double] $p.PercentProcessorTime } else { 0.0 } }
            $last[$key] = [double] $p.PercentProcessorTime
        }
        $end = [double] $now.Tree[0].Timestamp_Sys100NS
        $dwmLast = Get-Sum $now.Dwm 'PercentProcessorTime'
        if ($begins) {
            $begin = $end; $dwmFirst = $dwmLast
            $switchesFirst = Get-Switches $now.Tree
            $watch.Restart()
        }
        $memory += Get-Memory $now.Tree
        $left = ($stop - (Get-Date)).TotalSeconds
        if ($left -le 0) { break }
        Start-Sleep -Seconds ([math]::Min(5, [math]::Ceiling($left)))
    }
    $switchesLast = Get-Switches $now.Tree
    $switchSeconds = $watch.Elapsed.TotalSeconds
    $gpuLast = Get-GpuTime

    $elapsed = $end - $begin
    $cpu = 0.0
    foreach ($key in $last.Keys) { $cpu += $last[$key] - $first[$key] }
    $switches = 0.0
    foreach ($key in $switchesLast.Keys) {
        $before = if ($switchesFirst.ContainsKey($key)) { $switchesFirst[$key] } else { 0.0 }
        $switches += [math]::Max(0.0, $switchesLast[$key] - $before)
    }
    $ids = @($last.Keys | ForEach-Object { [int] ($_ -split '/')[0] })
    $dwmIds = @($now.Dwm | ForEach-Object { [int] $_.IDProcess })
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
        case             = $Name
        seconds          = [math]::Round($elapsed / 1e7, 1)
        # 100 % is one processor core working all the time.
        cpu_percent      = [math]::Round(100 * $cpu / $elapsed, 2)
        switches_per_s   = [math]::Round($switches / $switchSeconds, 1)
        gpu_3d_percent   = Get-Type $gpu '^3D$'
        gpu_video_percent = Get-Type $gpu '^Video'
        gpu_other_percent = Get-Type $gpu '^(?!3D$|Video)'
        # The Windows compositor, which puts every new frame on the screen.
        dwm_cpu_percent  = [math]::Round(100 * ($dwmLast - $dwmFirst) / $elapsed, 2)
        dwm_gpu_percent  = [math]::Round($dwmGpu, 2)
    }
    foreach ($field in $memory[0].PSObject.Properties.Name) {
        $result[$field] = [math]::Round(($memory | Measure-Object -Property $field -Average).Average, 1)
    }
    $result.private_max_mb = ($memory | Measure-Object -Property private_mb -Maximum).Maximum
    $result.locked = [bool] (Get-Process -Name LogonUI -ErrorAction SilentlyContinue)
    # Last: asking wakes the engine up.
    $result.engine = Get-EngineStats
    [pscustomobject] $result
}

function Get-Type([hashtable] $Gpu, [string] $Pattern) {
    $sum = 0.0
    foreach ($type in $Gpu.Keys) { if ($type -match $Pattern) { $sum += $Gpu[$type] } }
    [math]::Round($sum, 2)
}

function Get-Machine {
    $os = Get-CimInstance Win32_OperatingSystem -OperationTimeoutSec 30
    $battery = @(Get-CimInstance Win32_Battery -OperationTimeoutSec 30)
    [ordered]@{
        windows    = "$($os.Version) ($($os.OSArchitecture))"
        processor  = (Get-CimInstance Win32_Processor -OperationTimeoutSec 30 | Select-Object -First 1).Name.Trim()
        cores      = [Environment]::ProcessorCount
        memory_mb  = [math]::Round($os.TotalVisibleMemorySize / 1KB)
        graphics   = @(Get-CimInstance Win32_VideoController -OperationTimeoutSec 30 | ForEach-Object {
            "$($_.Name), driver $($_.DriverVersion), $($_.CurrentHorizontalResolution)x$($_.CurrentVerticalResolution) @ $($_.CurrentRefreshRate) Hz"
        })
        on_battery = [bool] ($battery | Where-Object BatteryStatus -eq 1)
    }
}

# --- controlling nouwall ------------------------------------------------------

function Invoke-Ctl([string[]] $Arguments) {
    $text = & $script:Ctl @Arguments
    if ($LASTEXITCODE -ne 0) { throw "nouwallctl $Arguments failed: $text" }
    $text
}

# Run something that switches wallpapers, then put the settings back.
function Use-Wallpapers([scriptblock] $Work) {
    $file = Join-Path $env:APPDATA 'nouwall\config.toml'
    if (-not (Test-Path -LiteralPath $file)) { throw "$file is missing." }
    $before = [IO.File]::ReadAllBytes($file)
    if (-not $Yes) { Read-Host 'This switches wallpapers and restores your settings afterwards. Press Enter to start, Ctrl+C to stop' | Out-Null }
    try { & $Work } finally {
        [IO.File]::WriteAllBytes($file, $before)
        & $script:Ctl resume | Out-Null
        & $script:Ctl reload | Out-Null
        Write-Host 'Your settings are back.'
    }
}

$Ask = @{
    'shader'          = 'Show a shader wallpaper on every monitor and close the settings window.'
    'video'           = 'Show a 1080p30 video wallpaper and close the settings window.'
    'web'             = 'Show a web wallpaper and close the settings window.'
    'paused'          = 'Pause nouwall from its tray menu.'
    'locked'          = "Resume nouwall if it is paused. After Enter, lock the screen (Win+L) within $Settle s and wait $Seconds s more."
    'settings-open'   = 'Open the settings window of nouwall.'
    'settings-closed' = 'Close the settings window of nouwall.'
}

function Enter-State([string] $Name) {
    if (-not $Apply -or $Name -eq 'locked') {
        if ($Apply) { Invoke-Ctl 'resume' | Out-Null }
        Read-Host "${Name}: $($Ask[$Name]) Press Enter when ready" | Out-Null
        return
    }
    Write-Host "$Name"
    if ($Name -ne 'paused') { Invoke-Ctl 'resume' | Out-Null }
    switch ($Name) {
        'paused' { Invoke-Ctl 'pause' | Out-Null }
        'settings-open' { Invoke-Ctl 'settings' | Out-Null }
        'settings-closed' {
            $script:Engine.Refresh()
            if (-not $script:Engine.CloseMainWindow()) { Write-Warning 'The settings window was not open.' }
        }
        default { Invoke-Ctl 'apply', $Apply[$Name], '--force' | Out-Null }
    }
}

# --- results ------------------------------------------------------------------

$Columns = 'cpu_percent', 'switches_per_s', 'gpu_3d_percent', 'gpu_video_percent', 'gpu_other_percent', 'dwm_cpu_percent',
    'dwm_gpu_percent', 'private_mb', 'private_max_mb', 'working_set_mb', 'gpu_dedicated_mb', 'gpu_shared_mb', 'handles', 'gdi_objects',
    'user_objects', 'processes'

# One line per number and one column per case: that fits a normal window.
function Format-Cases($Cases) {
    $rows = foreach ($c in $Columns) {
        $row = [ordered]@{ value = $c }
        foreach ($r in $Cases) { $row[$r.case] = $r.$c }
        [pscustomobject] $row
    }
    $rows | Format-Table -AutoSize | Out-String -Width 220
}

function Save-Result($Result, [string] $Table) {
    $name = "bench-$($Result.kind)-$($Result.nouwall)-$(Get-Date -Format 'yyyyMMdd-HHmmss')"
    $path = Join-Path (Resolve-Path -LiteralPath $Out) $name
    $utf8 = New-Object Text.UTF8Encoding $false
    [IO.File]::WriteAllText("$path.json", ($Result | ConvertTo-Json -Depth 8), $utf8)
    [IO.File]::WriteAllText("$path.txt", $Table, $utf8)
    Write-Host $Table
    Write-Host "Saved $path.json and $path.txt"
}

if ($Compare) {
    $a, $b = $Compare | ForEach-Object { Get-Content -LiteralPath $_ -Raw -Encoding UTF8 | ConvertFrom-Json }
    if ($a.kind -ne $b.kind) { throw 'These are two different kinds of measurement.' }
    if (($a.machine | ConvertTo-Json) -ne ($b.machine | ConvertTo-Json)) { Write-Warning 'The computer or its state differs between the two.' }
    if ($a.kind -eq 'soak') {
        $a, $b | ForEach-Object { "nouwall $($_.nouwall), $($_.samples[-1].switches) switches"; $_.growth | Format-Table -AutoSize }
        return
    }
    $rows = foreach ($x in $a.cases) {
        $y = $b.cases | Where-Object case -eq $x.case
        if (-not $y) { continue }
        foreach ($c in $Columns) {
            if ($null -eq $x.PSObject.Properties[$c]) { continue }
            $change = if ($x.$c) { '{0:+0;-0;0} %' -f (100 * ($y.$c - $x.$c) / $x.$c) } else { '' }
            [pscustomobject][ordered]@{ case = $x.case; value = $c; $a.nouwall = $x.$c; "$($b.nouwall) " = $y.$c; change = $change }
        }
    }
    $rows | Format-Table -GroupBy case -Property * -AutoSize
    return
}

if (-not (Test-Path -LiteralPath $Out -PathType Container)) { throw "The folder $Out does not exist." }
$script:Engine = Get-Engine
$script:Ctl = Join-Path (Split-Path $script:Engine.Path) 'nouwallctl.exe'
if (-not (Test-Path -LiteralPath $script:Ctl)) { throw "$($script:Ctl) is missing." }
$version = ((& $script:Ctl version) -join '') -replace '^nouwall\s+', ''
$result = [ordered]@{
    kind    = if ($Soak) { 'soak' } else { 'cases' }
    nouwall = $version
    date    = Get-Date -Format 'yyyy-MM-ddTHH:mm:sszzz'
    machine = Get-Machine
}
if ($result.machine.on_battery) { Write-Warning 'On battery: nouwall and Windows both slow down.' }

if (-not $Soak) {
    foreach ($name in $Case | Where-Object { $Apply -and $_ -in 'shader', 'video', 'web' -and -not $Apply[$_] }) {
        throw "-Apply has no wallpaper for the case $name."
    }
    $work = {
        foreach ($name in $Case) {
            Enter-State $name
            Start-Sleep -Seconds $Settle
            Measure-State $name
            if ($Apply -and $name -eq 'locked') { Read-Host 'Unlock the screen and press Enter' | Out-Null }
        }
    }
    $result.cases = @(if ($Apply) { Use-Wallpapers $work } else { & $work })
    Save-Result $result (Format-Cases $result.cases)
    return
}

# Soak: the first tenth fills caches, growth counts from there.
$ids = @($Wallpaper | Where-Object { $_ })
if (-not $ids) {
    $ids = @(Invoke-Ctl 'list' | ForEach-Object { if ($_ -match '^[* ] (\S+)\s') { $Matches[1] } })
}
if ($ids.Count -lt 2) { throw 'This needs at least two wallpapers.' }
$result.wallpapers = $ids
$step = [math]::Max(1, [math]::Floor($Switches / 20))
$result.samples = @(Use-Wallpapers {
    for ($i = 1; $i -le $Switches; $i++) {
        Invoke-Ctl 'apply', $ids[$i % $ids.Count], '--force' | Out-Null
        Start-Sleep -Seconds $Every
        if ($i % $step -ne 0) { continue }
        # Always with the same wallpaper on screen, or the numbers cannot be compared.
        Invoke-Ctl 'apply', $ids[0], '--force' | Out-Null
        Start-Sleep -Seconds ([math]::Max(10, $Every))
        $sample = [ordered]@{ switches = $i }
        foreach ($p in (Get-Memory (Get-Tree $script:Engine.Id).Tree).PSObject.Properties) { $sample[$p.Name] = $p.Value }
        Write-Host "  $i of ${Switches}: $($sample.private_mb) MB, $($sample.handles) handles"
        [pscustomobject] $sample
    }
})
$warm = @($result.samples | Where-Object { $_.switches -ge $Switches / 10 })
$result.growth = @(foreach ($p in $warm[0].PSObject.Properties.Name | Where-Object { $_ -ne 'switches' }) {
    # Least squares: one odd sample at the end must not decide.
    $n = $warm.Count
    $mx = ($warm | Measure-Object switches -Average).Average
    $my = ($warm | Measure-Object $p -Average).Average
    $top = 0.0; $bottom = 0.0
    foreach ($s in $warm) {
        $top += ($s.switches - $mx) * ($s.$p - $my)
        $bottom += ($s.switches - $mx) * ($s.switches - $mx)
    }
    [pscustomobject][ordered]@{
        value           = $p
        first           = $warm[0].$p
        last            = $warm[$n - 1].$p
        per_100_switches = [math]::Round(100 * $top / [math]::Max(1.0, $bottom), 2)
    }
})
$table = ($result.samples | Format-Table -AutoSize | Out-String -Width 220) + ($result.growth | Format-Table -AutoSize | Out-String -Width 220)
Save-Result $result $table
