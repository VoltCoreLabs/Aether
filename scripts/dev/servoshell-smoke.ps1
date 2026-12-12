# Windows-only pixel check against a locally built upstream servoshell.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ServoRoot,
    [ValidateRange(1, 180)][int]$TimeoutSeconds = 45
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $ServoRoot).Path
$exe = Join-Path $root 'target\debug\servoshell.exe'
$gst = Join-Path $root 'target\dependencies\gstreamer\1.0\msvc_x86_64\bin'
if (!(Test-Path -LiteralPath $exe -PathType Leaf)) { throw "Missing servoshell: $exe" }
$fixture = (Resolve-Path -LiteralPath "$PSScriptRoot\..\..\tests\fixtures\smoke.html").Path
$url = ([Uri]$fixture).AbsoluteUri
$out = Join-Path $root ("target\aether-smoke-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $out | Out-Null
$png = Join-Path $out 'frame.png'
$oldPath = $env:PATH
try {
    if (Test-Path -LiteralPath $gst) { $env:PATH = "$gst;$oldPath" }
    $process = Start-Process -FilePath $exe -WindowStyle Hidden -WorkingDirectory $root `
        -ArgumentList @('--headless', '--exit', '--window-size', '320x180', '--output', ('"' + $png + '"'), $url) `
        -RedirectStandardOutput "$out\stdout.txt" -RedirectStandardError "$out\stderr.txt" -PassThru
    # Cache the handle before exit so Windows PowerShell 5.1 can read the status.
    $null = $process.Handle
    if (!$process.WaitForExit($TimeoutSeconds * 1000)) {
        $process.Kill()
        throw "Timed out waiting for servoshell. Logs: $out"
    }
    $process.WaitForExit()
    if ($process.ExitCode -ne 0 -or !(Test-Path -LiteralPath $png)) {
        throw "servoshell exit $($process.ExitCode). Logs: $out"
    }
    Add-Type -AssemblyName System.Drawing
    $image = [System.Drawing.Bitmap]::new($png)
    try {
        if ($image.Width -ne 320 -or $image.Height -ne 180) { throw "Unexpected size: $png" }
        $background = 0
        $text = 0
        for ($y = 0; $y -lt 180; $y++) {
            for ($x = 0; $x -lt 320; $x++) {
                $rgb = $image.GetPixel($x, $y).ToArgb() -band 0xffffff
                if ($rgb -eq 0x121827) { $background++ }
                if ($rgb -eq 0xc8f4eb) { $text++ }
            }
        }
        if ($background -le 28800 -or $text -lt 20) { throw "Fixture colors missing: $png" }
        "servoshell: 320x180 background=$background foreground=$text path=$png"
    } finally { $image.Dispose() }
} finally { $env:PATH = $oldPath }
