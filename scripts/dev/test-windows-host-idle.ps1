$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'windows-host-idle.ps1')

function Assert-Rejected([scriptblock] $Action) {
    try { & $Action } catch { return }
    throw 'Expected rejection'
}

function Test-Stream([string] $Title, [string] $Load, [int] $Width, [int] $Bytes) {
    $stream = [IO.MemoryStream]::new()
    $writer = [IO.BinaryWriter]::new($stream)
    $writer.Write([Text.Encoding]::ASCII.GetBytes("prefix`nAE01`n"))
    foreach ($event in @($Title, $Load)) {
        $value = [Text.Encoding]::ASCII.GetBytes($event)
        $writer.Write([byte]69)
        $writer.Write($value.Length)
        $writer.Write($value)
    }
    $writer.Write([byte]70)
    $writer.Write([int]230408)
    $writer.Write($Width)
    $writer.Write([int]180)
    $writer.Write([byte[]]::new($Bytes))
    $stream.Position = 0
    try { Wait-IdlePage $stream } finally { $writer.Dispose() }
}

Test-Stream 'AETHER_TITLE=Aether' 'AETHER_LOAD=Complete' 320 230400
Assert-Rejected { Test-Stream 'AETHER_TITLE=Other' 'AETHER_LOAD=Complete' 320 230400 }
Assert-Rejected { Test-Stream 'AETHER_TITLE=Aether' 'AETHER_LOAD=Started' 320 230400 }
Assert-Rejected { Test-Stream 'AETHER_TITLE=Aether' 'AETHER_LOAD=Complete' 640 230400 }
Assert-Rejected { Test-Stream 'AETHER_TITLE=Aether' 'AETHER_LOAD=Complete' 320 500 }

# CPU is measured in units of one logical CPU; it may exceed 100%.
$summary = Get-IdleSummary @(
    @{Wall = 1000; Cpu = 1500}, @{Wall = 2000; Cpu = 0},
    @{Wall = 1000; Cpu = 500}, @{Wall = 1000; Cpu = 1000}
)
if ($summary.intervals -ne 4 -or $summary.wall_ms -ne 5000 -or $summary.cpu_ms -ne 3000 -or
    $summary.mean_pct -ne 60 -or $summary.p50_pct -ne 50 -or
    $summary.p95_pct -ne 150 -or $summary.p99_pct -ne 150) { throw 'Incorrect idle CPU summary' }
$hundred = foreach ($i in 100..1) { @{Wall = 1000; Cpu = 10 * $i} }
$percentiles = Get-IdleSummary $hundred
if ($percentiles.p50_pct -ne 50 -or $percentiles.p95_pct -ne 95 -or $percentiles.p99_pct -ne 99) {
    throw 'Unexpected nearest-rank percentiles'
}
$zero = Get-IdleSummary @(@{Wall = 1000; Cpu = 0})
if ($zero.intervals -ne 1 -or $zero.cpu_ms -ne 0 -or $zero.p99_pct -ne 0) { throw 'Zero CPU is valid' }
Assert-Rejected { Get-IdleSummary @() }
Assert-Rejected { Get-IdleSummary @(@{Wall = 0; Cpu = 1}) }
Assert-Rejected { Get-IdleSummary @(@{Wall = 1000; Cpu = -1}) }
'Windows host idle checks passed'
