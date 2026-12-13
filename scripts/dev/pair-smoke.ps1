param([string]$Report = 'target/pair-smoke.txt')
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
Set-Location $root
$ui = Join-Path $root 'target/debug/aether.exe'
$engine = Join-Path $root 'apps/engine-host/target/debug/aether-engine-host.exe'
foreach ($file in @($ui, $engine)) {
    if (!(Test-Path -LiteralPath $file -PathType Leaf)) { throw "Missing binary: $file" }
}
$records = @()
foreach ($file in @($ui, $engine)) {
    $item = Get-Item -LiteralPath $file
    $records += "$($item.FullName) bytes=$($item.Length) sha256=$((Get-FileHash -LiteralPath $file).Hash)"
}
$process = Start-Process -FilePath $ui -WindowStyle Hidden -PassThru
$null = $process.Handle
try {
    Start-Sleep -Seconds 2
    $process.Refresh()
    if ($process.HasExited -or !$process.MainWindowHandle) { throw 'GPUI window did not remain open' }
    $records += 'GPUI window remained open for 2 seconds'
    $records += "GPUI working_set_bytes=$($process.WorkingSet64)"
} finally {
    if (!$process.HasExited) { $process.Kill(); $null = $process.WaitForExit(5000) }
}
if (!$process.HasExited) { throw 'GPUI test process did not stop' }
$records += 'GPUI test process stopped by harness'
$env:AETHER_ENGINE_HOST = $engine
try {
    $output = & $ui --engine-smoke 2>&1
    if ($LASTEXITCODE -ne 0 -or ($output -join "`n") -notmatch 'launcher reached Servo host') {
        throw "Servo host failed: $output"
    }
} finally {
    Remove-Item Env:AETHER_ENGINE_HOST -ErrorAction SilentlyContinue
}
$records += 'GPUI launcher -> Servo host lifecycle exit=0'
$records += "disk_free_bytes=$((Get-PSDrive -Name ((Get-Item $root).PSDrive.Name)).Free)"
$reportPath = Join-Path $root $Report
$dir = Split-Path -Parent $reportPath
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$records | Set-Content -LiteralPath $reportPath -Encoding utf8
$records
