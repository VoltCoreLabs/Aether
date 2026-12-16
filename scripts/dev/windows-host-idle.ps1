# CPU of the owned Windows host only, not the desktop or GPU.
param(
    [ValidateSet('debug', 'release')] [string] $Profile = 'debug',
    [ValidateRange(1, 120)] [int] $Intervals = 30
)
$ErrorActionPreference = 'Stop'

function Read-IdleBytes([IO.Stream] $Stream, [int] $Count, [Diagnostics.Stopwatch] $Clock) {
    $buffer = [byte[]]::new($Count)
    $used = 0
    while ($used -lt $Count) {
        $left = 20000 - $Clock.ElapsedMilliseconds
        if ($left -le 0) { throw 'Timed out before the start page was ready' }
        $read = $Stream.ReadAsync($buffer, $used, ($Count - $used))
        if (-not $read.Wait([int]$left)) { throw 'Timed out reading the start page' }
        if ($read.Result -eq 0) { throw 'Incomplete start page stream' }
        $used += $read.Result
    }
    return ,$buffer
}

function Wait-IdlePage([IO.Stream] $Stream) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    # render-bridge accepts complete preamble lines before the AE01 line.
    $line = ''
    for ($i = 0; $i -lt 8192; $i++) {
        $byte = (Read-IdleBytes $Stream 1 $clock)[0]
        if ($byte -eq 10) {
            if ($line -ceq 'AE01') { break }
            $line = ''
        } else { $line += [char]$byte }
    }
    if ($i -eq 8192) { throw 'Missing AE01 handshake' }

    $title = $loaded = $frame = $false
    while (-not ($title -and $loaded -and $frame)) {
        $header = Read-IdleBytes $Stream 5 $clock
        $length = [BitConverter]::ToUInt32($header, 1)
        if ($header[0] -eq 69 -and $length -le 4096) {
            $event = [Text.Encoding]::UTF8.GetString((Read-IdleBytes $Stream $length $clock))
            if ($event.StartsWith('AETHER_ERROR=')) { throw 'Host reported a page error' }
            if ($event.StartsWith('AETHER_TITLE=')) { $title = $event -ceq 'AETHER_TITLE=Aether' }
            if ($event.StartsWith('AETHER_LOAD=')) { $loaded = $event -ceq 'AETHER_LOAD=Complete' }
        } elseif ($header[0] -eq 70 -and $length -eq (8 + 320 * 180 * 4)) {
            $data = Read-IdleBytes $Stream $length $clock
            if ([BitConverter]::ToUInt32($data, 0) -ne 320 -or [BitConverter]::ToUInt32($data, 4) -ne 180) {
                throw 'Unexpected frame dimensions'
            }
            $frame = $true
        } else { throw 'Unexpected start page packet' }
    }
}

function Get-IdleSummary([object[]] $Samples) {
    if (-not $Samples.Count) { throw 'No idle intervals' }
    $wall = $cpu = 0.0
    $rates = foreach ($sample in $Samples) {
        if ($sample.Wall -le 0 -or $sample.Cpu -lt 0) { throw 'Invalid counter delta' }
        $wall += $sample.Wall
        $cpu += $sample.Cpu
        100.0 * $sample.Cpu / $sample.Wall
    }
    $ranked = @($rates | Sort-Object)
    $n = $ranked.Count
    [pscustomobject]@{
        intervals = $n
        wall_ms = [math]::Round($wall, 3)
        cpu_ms = [math]::Round($cpu, 3)
        mean_pct = [math]::Round(100.0 * $cpu / $wall, 3)
        p50_pct = [math]::Round($ranked[[math]::Ceiling($n * 0.50) - 1], 3)
        p95_pct = [math]::Round($ranked[[math]::Ceiling($n * 0.95) - 1], 3)
        p99_pct = [math]::Round($ranked[[math]::Ceiling($n * 0.99) - 1], 3)
    }
}

if ($MyInvocation.InvocationName -eq '.') { return }
$binary = Join-Path $PSScriptRoot "../../apps/engine-host/target/$Profile/aether-engine-host.exe"
$info = [Diagnostics.ProcessStartInfo]::new()
$info.FileName = (Resolve-Path -LiteralPath $binary).Path
$info.Arguments = '--stream'
$info.UseShellExecute = $false
$info.CreateNoWindow = $true
$info.RedirectStandardInput = $true
$info.RedirectStandardOutput = $true
$info.RedirectStandardError = $true
$info.EnvironmentVariables['AETHER_GPU'] = '0'
$info.EnvironmentVariables['AETHER_THEME'] = 'light'
$child = [Diagnostics.Process]::Start($info)
try {
    $errors = $child.StandardError.BaseStream.CopyToAsync([IO.Stream]::Null)
    $stdout = $child.StandardOutput.BaseStream
    Wait-IdlePage $stdout
    # Keep both pipes flowing so the host cannot look idle due to backpressure.
    $drain = $stdout.CopyToAsync([IO.Stream]::Null)
    if ($child.WaitForExit(3000)) { throw 'Host exited during warm-up' }

    $clock = [Diagnostics.Stopwatch]::StartNew()
    $previousCpu = $child.TotalProcessorTime.TotalMilliseconds
    $previousWall = $clock.Elapsed.TotalMilliseconds
    $rows = foreach ($i in 1..$Intervals) {
        if ($child.WaitForExit(1000)) { throw 'Host exited during idle measurement' }
        $child.Refresh()
        $cpu = $child.TotalProcessorTime.TotalMilliseconds
        $wall = $clock.Elapsed.TotalMilliseconds
        @{ Wall = $wall - $previousWall; Cpu = $cpu - $previousCpu }
        $previousCpu = $cpu
        $previousWall = $wall
    }
    $child.StandardInput.Close()
    if (-not $child.WaitForExit(10000) -or $child.ExitCode -ne 0) { throw 'Host did not exit cleanly' }
    if (-not $drain.Wait(2000) -or -not $errors.Wait(2000)) { throw 'Host pipes did not close' }
    Get-IdleSummary $rows | ConvertTo-Json -Compress
} finally {
    if (-not $child.HasExited) {
        $child.StandardInput.Close()
        if (-not $child.WaitForExit(3000)) { $child.Kill() }
    }
    $child.Dispose()
}
