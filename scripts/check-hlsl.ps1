#requires -Version 5.1
<#
.SYNOPSIS
Check that the shader compiler of Windows accepts the HLSL nouwall generates.

.DESCRIPTION
Only compiles, with the settings nouwall uses: no window, no graphics device, and
nouwall itself is not started. First write the files, on any computer with Rust:

    cargo run -p nouwall-core --example dump_hlsl -- hlsl

nouwall has two forms of a shader (name.0.hlsl and name.1.hlsl) and takes the
first one that compiles; so does this script. It stops when one form takes
longer than -Timeout. The exit code is 1 when a shader has no form that compiles.
#>
[CmdletBinding()]
param(
    # Folder with the .hlsl files.
    [Parameter(Mandatory)] [string] $Path,
    # Seconds for one compile, and for all of them.
    [ValidateRange(1, 600)] [int] $Timeout = 60,
    [ValidateRange(1, 3600)] [int] $Total = 300
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
(Get-Process -Id $PID).PriorityClass = 'BelowNormal'

if (-not ('NouwallCheck.Compiler' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace NouwallCheck {
    [ComImport, Guid("8BA5FB08-5195-40e2-AC58-0D989C3A0102"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IBlob {
        [PreserveSig] IntPtr GetBufferPointer();
        [PreserveSig] UIntPtr GetBufferSize();
    }

    public class Result {
        public bool Ok, TimedOut;
        public double Milliseconds;
        public long Bytes;
        public string Message = "";
    }

    public static class Compiler {
        [DllImport("d3dcompiler_47.dll", CharSet = CharSet.Ansi), DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        static extern int D3DCompile(byte[] source, UIntPtr size, string name, IntPtr defines, IntPtr include, string entry,
            string target, uint flags, uint effectFlags, out IBlob code, out IBlob messages);

        // D3DCOMPILE_ENABLE_STRICTNESS, as in render/hlsl.rs.
        const uint Flags = 1u << 11;

        public static Result Run(string source, string entry, string target, int timeout) {
            var result = new Result();
            byte[] text = Encoding.UTF8.GetBytes(source);
            var thread = new Thread(() => {
                IBlob code = null, messages = null;
                try {
                    var watch = Stopwatch.StartNew();
                    int hr = D3DCompile(text, (UIntPtr)text.Length, null, IntPtr.Zero, IntPtr.Zero, entry, target, Flags, 0, out code, out messages);
                    result.Milliseconds = watch.Elapsed.TotalMilliseconds;
                    if (messages != null) result.Message = Marshal.PtrToStringAnsi(messages.GetBufferPointer(), (int)messages.GetBufferSize()).TrimEnd('\0', '\n');
                    if (hr >= 0 && code != null) { result.Bytes = (long)code.GetBufferSize(); result.Ok = true; }
                    else if (result.Message == "") result.Message = "0x" + hr.ToString("X8");
                } catch (Exception e) {
                    result.Message = e.Message;
                } finally {
                    if (code != null) Marshal.ReleaseComObject(code);
                    if (messages != null) Marshal.ReleaseComObject(messages);
                }
            }, 16 * 1024 * 1024);
            thread.IsBackground = true;
            thread.Priority = ThreadPriority.BelowNormal;
            thread.Start();
            if (thread.Join(timeout)) return result;
            return new Result { TimedOut = true, Milliseconds = timeout, Message = "took too long" };
        }
    }
}
'@
}

$files = @(Get-ChildItem -LiteralPath $Path -Filter '*.hlsl' | Sort-Object Name)
if (-not $files) { throw "No .hlsl files in $Path." }
$clock = [Diagnostics.Stopwatch]::StartNew()
$rows = @()
$stopped = ''
foreach ($shader in $files | Group-Object { $_.Name -replace '\.\d+\.hlsl$', '' }) {
    $row = [pscustomobject][ordered]@{ shader = $shader.Name; ok = $false; form = ''; ms = 0.0; all_ms = 0.0; bytes = 0; message = '' }
    foreach ($file in $shader.Group) {
        if ($clock.Elapsed.TotalSeconds -ge $Total) { $stopped = "more than $Total s in total"; break }
        $text = [IO.File]::ReadAllText($file.FullName)
        if ($text -notmatch '^// ([pv]s_5_0) (\w+)\r?\n') { throw "$($file.Name) does not say what to compile." }
        $r = [NouwallCheck.Compiler]::Run($text, $Matches[2], $Matches[1], 1000 * $Timeout)
        $row.all_ms = [math]::Round($row.all_ms + $r.Milliseconds, 1)
        if ($r.TimedOut) { $stopped = "$($file.Name) took more than $Timeout s"; break }
        if (-not $r.Ok) {
            Write-Verbose "$($file.Name): $($r.Message)"
            # Of the first form: the others only avoid limits of the compiler.
            if (-not $row.message) { $row.message = @($r.Message -split "\n" | Where-Object { $_ -match 'error' })[0] }
            continue
        }
        $row.ok = $true
        $row.form = $file.Name -replace '^.*\.(\d+)\.hlsl$', '$1'
        $row.ms = [math]::Round($r.Milliseconds, 1)
        $row.bytes = $r.Bytes
        break
    }
    $rows += $row
    if ($stopped) { break }
}
$rows | Format-Table -AutoSize -Wrap | Out-String -Width 200 | Write-Output
"$(@($rows | Where-Object ok).Count) of $($rows.Count) shaders compile, slowest $(($rows | Measure-Object all_ms -Maximum).Maximum) ms."
if ($stopped) { "Stopped: $stopped." }
if ($stopped -or @($rows | Where-Object { -not $_.ok })) { exit 1 }
