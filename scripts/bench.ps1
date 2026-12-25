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

With -DryRun it prints every step and does none of them. Nouwall need not run
for that.

A case that cannot be measured does not end the others; the result says why.

The settings window has three cases: with the web wallpaper selected in the
library, with the shader selected (settings-shader), and on the screen Settings,
which has no preview (settings-idle, from 0.2.0 on). The last two only run when
-Case names them.

Leave the computer alone while it measures, with the desktop visible: nouwall
stops behind a maximized window, and other programs change the numbers. The
settings window has to stay in front, because from 0.2.0 on it rests behind other
windows; the result says when it did not (settings_in_front).

.EXAMPLE
scripts\bench.ps1
Ask for each state in turn and measure it for a minute.

.EXAMPLE
scripts\bench.ps1 -Apply @{ shader = 'aurora'; video = 'my-1080p30-video'; web = 'my-page' }
The same, but switch by itself. The ids are the ones "nouwallctl list" shows.

.EXAMPLE
scripts\bench.ps1 -Case shader, web, paused -Apply @{ shader = 'aurora'; web = 'my-page' } -Yes -DryRun
Show what that would do. With -Apply and -Yes only the case "locked" waits for a key.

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
    [ValidateSet('shader', 'video', 'web', 'paused', 'locked', 'settings-open', 'settings-closed', 'settings-shader', 'settings-idle')]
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
    [Parameter(ParameterSetName = 'Measure')] [Parameter(ParameterSetName = 'Soak')] [switch] $Yes,
    # Print every step and do none of them.
    [Parameter(ParameterSetName = 'Measure')] [Parameter(ParameterSetName = 'Soak')] [switch] $DryRun
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
$script:Problems = @()

# --- reading -----------------------------------------------------------------

if (-not ('NouwallBench.Processes' -as [type])) {
    Add-Type -TypeDefinition @'
// Windows PowerShell 5.1 compiles this too, so only C# 5.
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

namespace NouwallBench
{
    public sealed class ProcessRow
    {
        public string Name; public int Id; public int Parent; public int Session;
        // 100 ns units: when it started, and the processor time it used since then.
        public long Created; public long Cpu;
        public long PrivateBytes; public long WorkingSetPrivate; public int Handles;
    }

    // The list Task Manager shows, in one quick call. Asking WMI for the threads
    // of all programs takes seconds and keeps the processor busy meanwhile.
    public static class Processes
    {
        [DllImport("user32.dll")] public static extern uint GetGuiResources(IntPtr process, uint kind);
        [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out int process);
        [DllImport("user32.dll")] static extern bool ShowWindowAsync(IntPtr window, int how);
        [DllImport("ntdll.dll")] static extern int NtQuerySystemInformation(int kind, IntPtr buffer, int size, out int needed);

        delegate void Visitor(IntPtr row);

        static void Visit(Visitor visitor)
        {
            if (IntPtr.Size != 8) throw new PlatformNotSupportedException("This needs a 64-bit PowerShell.");
            int size = 1 << 20;
            while (true)
            {
                IntPtr buffer = Marshal.AllocHGlobal(size);
                try
                {
                    int needed;
                    int status = NtQuerySystemInformation(5, buffer, size, out needed);
                    if (status == unchecked((int)0xC0000004)) { size = Math.Max(size * 2, needed); continue; }
                    if (status != 0) throw new InvalidOperationException("Windows does not list the processes: " + status);
                    for (IntPtr row = buffer; ; row = IntPtr.Add(row, Marshal.ReadInt32(row)))
                    {
                        visitor(row);
                        if (Marshal.ReadInt32(row) == 0) return;
                    }
                }
                finally { Marshal.FreeHGlobal(buffer); }
            }
        }

        public static ProcessRow[] Read()
        {
            List<ProcessRow> list = new List<ProcessRow>();
            Visit(delegate(IntPtr row)
            {
                ProcessRow p = new ProcessRow();
                p.Id = (int)Marshal.ReadInt64(row, 0x50);
                if (p.Id == 0) return; // the idle time
                int length = Marshal.ReadInt16(row, 0x38) / 2;
                p.Name = length > 0 ? Marshal.PtrToStringUni(Marshal.ReadIntPtr(row, 0x40), length) : "";
                p.Parent = (int)Marshal.ReadInt64(row, 0x58);
                p.Session = Marshal.ReadInt32(row, 0x64);
                p.Created = Marshal.ReadInt64(row, 0x20);
                p.Cpu = Marshal.ReadInt64(row, 0x28) + Marshal.ReadInt64(row, 0x30);
                p.PrivateBytes = Marshal.ReadInt64(row, 0xC8);
                p.WorkingSetPrivate = Marshal.ReadInt64(row, 0x08);
                p.Handles = Marshal.ReadInt32(row, 0x60);
                list.Add(p);
            });
            return list.ToArray();
        }

        // The process of the window that is in front.
        public static int Front()
        {
            int id;
            GetWindowThreadProcessId(GetForegroundWindow(), out id);
            return id;
        }

        // Minimise and restore a window, which gives it the front.
        public static void BringUp(IntPtr window)
        {
            ShowWindowAsync(window, 6);
            System.Threading.Thread.Sleep(500);
            ShowWindowAsync(window, 9);
        }

        // How often each thread of these processes got the processor so far.
        public static Dictionary<string, long> Switches(int[] ids)
        {
            Dictionary<string, long> list = new Dictionary<string, long>();
            Visit(delegate(IntPtr row)
            {
                int id = (int)Marshal.ReadInt64(row, 0x50);
                if (id == 0 || Array.IndexOf(ids, id) < 0) return;
                int count = Marshal.ReadInt32(row, 0x04);
                for (int i = 0; i < count; i++)
                {
                    IntPtr thread = IntPtr.Add(row, 0x100 + 0x50 * i);
                    list[id + "/" + Marshal.ReadInt64(thread, 0x30) + "/" + Marshal.ReadInt64(thread, 0x10)] = (uint)Marshal.ReadInt32(thread, 0x40);
                }
            });
            return list;
        }
    }
}
'@
}

function Add-Problem([string] $Text) {
    if ($Text -in $script:Problems) { return }
    $script:Problems += $Text
    Write-Warning $Text
}

# WMI and not Get-Counter: the names of these are the same in every language.
# Returns nothing when Windows does not answer: a missing number must not end the
# measurement.
function Read-Counters([string] $Class, [string[]] $Property) {
    $problem = ''
    for ($try = 1; $try -le 2; $try++) {
        # All of it or nothing: half a list would count twice.
        try { $rows = @(Get-CimInstance -Query "SELECT $($Property -join ',') FROM $Class" -OperationTimeoutSec 15); return $rows }
        catch { $problem = $_.Exception.Message }
    }
    Add-Problem "${Class}: $problem"
}

function Get-Engine {
    $found = @(Get-Process -Name nouwall -ErrorAction SilentlyContinue)
    if ($found.Count -ne 1) { throw "Expected one running nouwall.exe, found $($found.Count)." }
    $found[0]
}

# The engine and everything it started. A process id can be used again, so a
# child must be younger than its parent.
function Get-Tree([int] $Root) {
    $now = [DateTime]::UtcNow.ToFileTimeUtc()
    $all = [NouwallBench.Processes]::Read()
    $tree = @($all | Where-Object { $_.Id -eq $Root })
    if (-not $tree) { throw 'nouwall is not running any more.' }
    for ($i = 0; $i -lt $tree.Count; $i++) {
        $parent = $tree[$i]
        $tree += @($all | Where-Object { $_.Parent -eq $parent.Id -and $_.Id -ne $parent.Id -and $_.Created -ge $parent.Created })
    }
    $dwm = @($all | Where-Object { $_.Name -eq 'dwm.exe' -and $_.Session -eq $tree[0].Session })
    [pscustomobject]@{ Time = $now; Tree = $tree; Dwm = $dwm }
}

function Get-Memory($Tree) {
    $ids = @($Tree | ForEach-Object Id)
    $gdi = 0; $user = 0
    foreach ($p in @(Get-Process -Id $ids -ErrorAction SilentlyContinue)) {
        try {
            $gdi += [NouwallBench.Processes]::GetGuiResources($p.Handle, 0)
            $user += [NouwallBench.Processes]::GetGuiResources($p.Handle, 1)
        } catch { Write-Verbose "process $($p.Id): $_" }
    }
    $all = @(Read-Counters 'Win32_PerfRawData_GPUPerformanceCounters_GPUProcessMemory' @('Name', 'DedicatedUsage', 'SharedUsage'))
    $gpu = @($all | Where-Object { $_.Name -match '^pid_(\d+)_' -and [int] $Matches[1] -in $ids })
    [pscustomobject]@{
        private_mb        = Get-Sum $Tree 'PrivateBytes' 1MB
        working_set_mb    = Get-Sum $Tree 'WorkingSetPrivate' 1MB
        gpu_dedicated_mb  = if ($all.Count) { Get-Sum $gpu 'DedicatedUsage' 1MB } else { $null }
        gpu_shared_mb     = if ($all.Count) { Get-Sum $gpu 'SharedUsage' 1MB } else { $null }
        handles           = Get-Sum $Tree 'Handles'
        gdi_objects       = [double] $gdi
        user_objects      = [double] $user
        processes         = [double] @($Tree).Count
    }
}

function Get-Sum($Items, [string] $Property, [double] $Unit = 1) {
    $sum = 0.0
    foreach ($i in @($Items)) { $sum += [double] $i.$Property }
    [math]::Round($sum / $Unit, 1)
}

# Without the looks at which Windows did not answer.
function Get-Average($Items, [string] $Property) {
    $known = @($Items | ForEach-Object { $_.$Property } | Where-Object { $null -ne $_ })
    if ($known.Count) { [math]::Round(($known | Measure-Object -Average).Average, 1) } else { $null }
}

# Running totals, by something that stays the same for as long as they grow.
function Get-GpuTime {
    $list = @{}
    foreach ($e in Read-Counters 'Win32_PerfRawData_GPUPerformanceCounters_GPUEngine' @('Name', 'UtilizationPercentage', 'Timestamp_Sys100NS')) {
        $list[$e.Name] = $e
    }
    $list
}

# Running totals of how fast the processor went while it worked, in percent of
# its normal clock.
function Get-Clock {
    Read-Counters 'Win32_PerfRawData_Counters_ProcessorInformation' @('Name', 'PercentProcessorPerformance', 'PercentProcessorPerformance_Base') |
        Where-Object Name -eq '_Total' | Select-Object -First 1
}

function Get-ClockPercent($First, $Last) {
    if (-not $First -or -not $Last) { return $null }
    $count = [double] $Last.PercentProcessorPerformance_Base - [double] $First.PercentProcessorPerformance_Base
    if ($count -lt 0) { $count += 4294967296.0 } # a 32-bit counter that started again
    if ($count -eq 0) { return $null }
    [math]::Round(([double] $Last.PercentProcessorPerformance - [double] $First.PercentProcessorPerformance) / $count, 1)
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
    $memory = @(); $begin = 0.0; $end = 0.0; $ids = @(); $switchesFirst = $null; $front = $true
    $gpuFirst = Get-GpuTime
    $clockFirst = Get-Clock
    $watch = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
        $now = Get-Tree $script:Engine.Id
        $begins = $memory.Count -eq 0
        foreach ($p in $now.Tree) {
            $key = "$($p.Id)/$($p.Created)"
            # One that starts later did all its work in here.
            if (-not $first.ContainsKey($key)) { $first[$key] = if ($begins) { [double] $p.Cpu } else { 0.0 } }
            $last[$key] = [double] $p.Cpu
        }
        $ids = @($ids + @($now.Tree | ForEach-Object Id) | Select-Object -Unique)
        $end = [double] $now.Time
        $dwmLast = Get-Sum $now.Dwm 'Cpu'
        if ($begins) {
            $begin = $end; $dwmFirst = $dwmLast
            $switchesFirst = [NouwallBench.Processes]::Switches($ids)
            $watch.Restart()
        }
        $memory += Get-Memory $now.Tree
        if ([NouwallBench.Processes]::Front() -ne $script:Engine.Id) { $front = $false }
        $left = $Seconds - $watch.Elapsed.TotalSeconds
        if ($left -le 0) { break }
        Start-Sleep -Milliseconds ([int] (1000 * [math]::Min(5.0, $left)))
    }
    $switchesLast = [NouwallBench.Processes]::Switches($ids)
    $switchSeconds = $watch.Elapsed.TotalSeconds
    $gpuLast = Get-GpuTime
    $clock = Get-ClockPercent $clockFirst (Get-Clock)

    $elapsed = $end - $begin
    $cpu = 0.0
    foreach ($key in $last.Keys) { $cpu += $last[$key] - $first[$key] }
    $switches = 0.0
    foreach ($key in $switchesLast.Keys) {
        $before = if ($switchesFirst.ContainsKey($key)) { $switchesFirst[$key] } else { 0.0 }
        $switches += [math]::Max(0.0, $switchesLast[$key] - $before)
    }
    $dwmIds = @($now.Dwm | ForEach-Object Id)
    $gpu = @{}; $dwmGpu = 0.0
    $gpuKnown = $gpuFirst.Count -gt 0 -and $gpuLast.Count -gt 0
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
        if ($time -le 0) { continue }
        $percent = 100 * [math]::Max(0.0, $busy) / $time
        if ($owner -in $ids) { $gpu[$type] = $percent + $(if ($gpu.ContainsKey($type)) { $gpu[$type] } else { 0.0 }) }
        elseif ($type -eq '3D') { $dwmGpu += $percent }
    }
    $result = [ordered]@{
        case             = $Name
        seconds          = [math]::Round($elapsed / 1e7, 1)
        # 100 % is one processor core working all the time.
        cpu_percent      = [math]::Round(100 * $cpu / $elapsed, 2)
        # The same work at the normal clock: a processor that runs slower needs
        # more time for it.
        cpu_percent_at_100_clock = if ($null -ne $clock) { [math]::Round($cpu / $elapsed * $clock, 2) } else { $null }
        clock_percent    = $clock
        switches_per_s   = [math]::Round($switches / $switchSeconds, 1)
        gpu_3d_percent   = if ($gpuKnown) { Get-Type $gpu '^3D$' } else { $null }
        gpu_video_percent = if ($gpuKnown) { Get-Type $gpu '^Video' } else { $null }
        gpu_other_percent = if ($gpuKnown) { Get-Type $gpu '^(?!3D$|Video)' } else { $null }
        # The Windows compositor, which puts every new frame on the screen.
        dwm_cpu_percent  = [math]::Round(100 * ($dwmLast - $dwmFirst) / $elapsed, 2)
        dwm_gpu_percent  = if ($gpuKnown) { [math]::Round($dwmGpu, 2) } else { $null }
    }
    foreach ($field in $memory[0].PSObject.Properties.Name) {
        $result[$field] = Get-Average $memory $field
    }
    $result.private_max_mb = ($memory | Measure-Object -Property private_mb -Maximum).Maximum
    $result.locked = [bool] (Get-Process -Name LogonUI -ErrorAction SilentlyContinue)
    if ($Name -in 'settings-open', 'settings-shader', 'settings-idle') {
        $result.settings_in_front = $front
        if (-not $front) { Add-Problem "${Name}: the settings window was not in front all the time. From 0.2.0 on it rests then, so this cannot be compared." }
    }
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

# Everything that changes something or waits goes through these, so that -DryRun
# can tell it instead.
function Write-Step([string] $Text) { Write-Host "  would $Text" }

function Wait-Seconds([int] $Count) {
    if ($DryRun) { Write-Step "wait $Count s" } else { Start-Sleep -Seconds $Count }
}

function Wait-Key([string] $Text) {
    if ($DryRun) { Write-Step "wait for Enter: $Text" } else { Read-Host $Text | Out-Null }
}

function Invoke-Ctl([string[]] $Arguments) {
    if ($DryRun) { Write-Step "run nouwallctl $Arguments"; return }
    $text = & $script:Ctl @Arguments
    if ($LASTEXITCODE -ne 0) { throw "nouwallctl $Arguments failed: $text" }
    $text
}

# False when it was not open.
function Close-Settings {
    if ($DryRun) { Write-Step 'close the settings window of nouwall'; return $true }
    $script:Engine.Refresh()
    $script:Engine.CloseMainWindow()
}

function Open-Settings([string] $Screen, [string] $Id) {
    $where = @('settings', $Screen) + @($Id | Where-Object { $_ })
    if ($DryRun -or (& $script:Ctl help) -match 'nouwallctl settings \[') {
        Invoke-Ctl $where | Out-Null
    } else {
        # 0.1.0 cannot be told what to show. A window that opens anew selects the
        # wallpaper of the main monitor, unless somebody picked one there before.
        if ($Screen -ne 'library') { throw "this version cannot open the screen $Screen by itself." }
        if (Close-Settings) { Start-Sleep -Seconds 3 }
        Invoke-Ctl 'settings' | Out-Null
    }
    if ($DryRun) { Write-Step 'bring the settings window to the front'; return }
    Start-Sleep -Seconds 3
    # Windows may keep a window behind the others when a script opened it.
    if ([NouwallBench.Processes]::Front() -ne $script:Engine.Id) {
        $script:Engine.Refresh()
        [NouwallBench.Processes]::BringUp($script:Engine.MainWindowHandle)
    }
}

# Run something that switches wallpapers, then put the settings back.
function Use-Wallpapers([scriptblock] $Work) {
    $file = Join-Path $env:APPDATA 'nouwall\config.toml'
    $question = 'This switches wallpapers and restores your settings afterwards. Press Enter to start, Ctrl+C to stop'
    if ($DryRun) {
        Write-Step "remember the content of $file"
        if (-not $Yes) { Wait-Key $question }
        & $Work
        Write-Step "write that content back to $file"
        foreach ($command in 'resume', 'reload') { Invoke-Ctl $command }
        return
    }
    if (-not (Test-Path -LiteralPath $file)) { throw "$file is missing." }
    $before = [IO.File]::ReadAllBytes($file)
    if (-not $Yes) { Wait-Key $question }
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
    'settings-open'   = "Show a web wallpaper and select it in the settings window. After Enter, click into that window within $Settle s."
    'settings-closed' = 'Close the settings window of nouwall.'
    'settings-shader' = "Show a shader wallpaper and select it in the settings window. After Enter, click into that window within $Settle s."
    'settings-idle'   = "Open the screen Settings in the settings window. After Enter, click into that window within $Settle s."
}

function Enter-State([string] $Name) {
    if (-not $Apply -or $Name -eq 'locked') {
        if ($Apply) { Invoke-Ctl 'resume' | Out-Null }
        Wait-Key "${Name}: $($Ask[$Name]) Press Enter when ready"
        return
    }
    Write-Host "$Name"
    if ($Name -ne 'paused') { Invoke-Ctl 'resume' | Out-Null }
    switch ($Name) {
        'paused' { Invoke-Ctl 'pause' | Out-Null }
        'settings-open' {
            if ($Apply['web']) { Invoke-Ctl 'apply', $Apply['web'], '--force' | Out-Null }
            Open-Settings 'library' $Apply['web']
        }
        'settings-shader' {
            Invoke-Ctl 'apply', $Apply['shader'], '--force' | Out-Null
            Open-Settings 'library' $Apply['shader']
        }
        'settings-idle' { Open-Settings 'settings' }
        'settings-closed' { if (-not (Close-Settings)) { Write-Warning 'The settings window was not open.' } }
        default { Invoke-Ctl 'apply', $Apply[$Name], '--force' | Out-Null }
    }
}

# --- results ------------------------------------------------------------------

$Columns = 'cpu_percent', 'cpu_percent_at_100_clock', 'clock_percent', 'switches_per_s', 'gpu_3d_percent', 'gpu_video_percent', 'gpu_other_percent', 'dwm_cpu_percent',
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
            if (-not ($x.PSObject.Properties[$c] -and $y.PSObject.Properties[$c])) { continue }
            $change = if ($x.$c -and $null -ne $y.$c) { '{0:+0;-0;0} %' -f (100 * ($y.$c - $x.$c) / $x.$c) } else { '' }
            [pscustomobject][ordered]@{ case = $x.case; value = $c; $a.nouwall = $x.$c; "$($b.nouwall) " = $y.$c; change = $change }
        }
    }
    $rows | Format-Table -GroupBy case -Property * -AutoSize
    return
}

if (-not (Test-Path -LiteralPath $Out -PathType Container)) { throw "The folder $Out does not exist." }
$result = [ordered]@{ kind = if ($Soak) { 'soak' } else { 'cases' } }
$files = "bench-$($result.kind)-<version>-<time>.json and .txt in $(Resolve-Path -LiteralPath $Out)"
if ($DryRun) {
    $found = @(Get-Process -Name nouwall -ErrorAction SilentlyContinue).Count
    Write-Host "Dry run: these are the steps, and none of them is done. It needs one running nouwall.exe; there is $found now."
} else {
    $script:Engine = Get-Engine
    $script:Ctl = Join-Path (Split-Path $script:Engine.Path) 'nouwallctl.exe'
    if (-not (Test-Path -LiteralPath $script:Ctl)) { throw "$($script:Ctl) is missing." }
    $result.nouwall = ((& $script:Ctl version) -join '') -replace '^nouwall\s+', ''
    $result.date = Get-Date -Format 'yyyy-MM-ddTHH:mm:sszzz'
    $result.machine = Get-Machine
    if ($result.machine.on_battery) { Write-Warning 'On battery: nouwall and Windows both slow down.' }
}

if (-not $Soak) {
    foreach ($name in $Case | Where-Object { $Apply -and $_ -in 'shader', 'video', 'web', 'settings-shader' -and -not $Apply[($_ -replace '^settings-')] }) {
        throw "-Apply has no wallpaper for the case $name."
    }
    $work = {
        foreach ($name in $Case) {
            try {
                Enter-State $name
                Wait-Seconds $Settle
                if ($DryRun) { Write-Step "measure $name for $Seconds s" } else { Measure-State $name }
                if ($Apply -and $name -eq 'locked') { Wait-Key 'Unlock the screen and press Enter' }
            } catch {
                # The other cases are still worth having.
                Add-Problem "${name}: $($_.Exception.Message) ($($_.ScriptStackTrace -replace '\r?\n', '; '))"
                if ($script:Engine.HasExited) { break }
            }
        }
    }
    $result.cases = @(if ($Apply) { Use-Wallpapers $work } else { & $work })
    if ($DryRun) { Write-Step "save $files"; return }
    $result.problems = @($script:Problems)
    $why = $script:Problems -join [Environment]::NewLine
    if ($result.cases.Count) { Save-Result $result ((Format-Cases $result.cases) + $why) }
    if ($result.cases.Count -lt $Case.Count) { throw "$($Case.Count - $result.cases.Count) of $($Case.Count) cases could not be measured. $why" }
    return
}

# Soak: the first tenth fills caches, growth counts from there.
$ids = @($Wallpaper | Where-Object { $_ })
$step = [math]::Max(1, [math]::Floor($Switches / 20))
if ($DryRun) {
    $between = if ($ids) { $ids -join ', ' } else { 'all wallpapers in the library' }
    Use-Wallpapers { Write-Step "switch $Switches times, every $Every s, between ${between}, and read the memory after every $step switches" }
    Write-Step "save $files"
    return
}
if (-not $ids) {
    $ids = @(Invoke-Ctl 'list' | ForEach-Object { if ($_ -match '^[* ] (\S+)\s') { $Matches[1] } })
}
if ($ids.Count -lt 2) { throw 'This needs at least two wallpapers.' }
$result.wallpapers = $ids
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
$all = @($result.samples | Where-Object { $_.switches -ge $Switches / 10 })
$result.growth = @(foreach ($p in $all[0].PSObject.Properties.Name | Where-Object { $_ -ne 'switches' }) {
    $warm = @($all | Where-Object { $null -ne $_.$p })
    if (-not $warm.Count) { continue }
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
