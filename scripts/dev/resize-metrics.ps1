# Measure only the resize process created here, never a browser discovered by PID.
param(
    [ValidateRange(1, 60)][int]$Cycles = 30,
    [ValidateSet('debug', 'release')][string]$Profile = 'debug'
)

function Assert-ResizeTrace([string]$Text, [int]$Count, [int]$Code) {
    if ($Code -ne 0) { throw "Servo resize failed (exit $Code)" }
    $lines = ($Text -replace '\r?\n\z', '') -split '\r?\n'
    if ($lines.Count -ne (3 * $Count + 1) -or $lines[-1] -cne 'shutdown complete') {
        throw 'Missing frames or clean shutdown marker'
    }
    $index = 0
    for ($cycle = 1; $cycle -le $Count; $cycle++) {
        foreach ($size in '320x180 scale=1', '640x360 scale=2', '480x270 scale=1.5') {
            if ($lines[$index] -cne "cycle=$cycle $size") {
                throw "Unexpected resize frame at cycle $cycle"
            }
            $index++
        }
    }
}

# The test imports only the validator; the probe always runs a local build.
if ($MyInvocation.InvocationName -eq '.') { return }
$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    throw 'Windows is required for this probe'
}
$binary = Join-Path $PSScriptRoot "../../apps/engine-host/target/$Profile/examples/resize.exe"
if (!(Test-Path -LiteralPath $binary -PathType Leaf)) { throw 'Build the resize example first' }

$child = [Diagnostics.Process]::new()
$child.StartInfo.FileName = (Resolve-Path -LiteralPath $binary).Path
$child.StartInfo.Arguments = "--cycles $Cycles"
$child.StartInfo.UseShellExecute = $false
$child.StartInfo.CreateNoWindow = $true
$child.StartInfo.RedirectStandardOutput = $true
$child.StartInfo.RedirectStandardError = $true
$child.StartInfo.EnvironmentVariables['AETHER_GPU'] = '0'
$started = $false
try {
    $started = $child.Start()
    if (!$started) { throw 'Could not start resize' }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $output = $child.StandardOutput.ReadToEndAsync()
    $discard = $child.StandardError.BaseStream.CopyToAsync([IO.Stream]::Null)
    $samples = 0
    $maxBytes = 0L
    $maxThreads = 0
    while (!$child.HasExited) {
        if ($timer.Elapsed.TotalSeconds -ge 60) { throw 'Resize exceeded 60 seconds' }
        $child.Refresh()
        try {
            $bytes = $child.WorkingSet64
            $threads = $child.Threads.Count
        } catch {
            if ($child.HasExited) { break }
            throw
        }
        if ($bytes -gt 0 -and $threads -gt 0) {
            $maxBytes = [Math]::Max($maxBytes, $bytes)
            $maxThreads = [Math]::Max($maxThreads, $threads)
            $samples++
        }
        if ($child.WaitForExit(25)) { break }
    }
    if (!$output.Wait(2000) -or !$discard.Wait(2000)) { throw 'Resize pipes did not close' }
    Assert-ResizeTrace -Text $output.Result -Count $Cycles -Code $child.ExitCode
    if (!$samples) { throw 'No working set or thread samples available' }
    [pscustomobject]@{
        Cycles = $Cycles
        Frames = 3 * $Cycles
        Samples = $samples
        MaxWorkingSetBytes = $maxBytes
        MaxThreads = $maxThreads
    }
} finally {
    try {
        if ($started -and !$child.HasExited) {
            $child.Kill()
            if (!$child.WaitForExit(5000)) { throw 'Resize did not stop' }
        }
    } finally {
        $child.Dispose()
    }
}
