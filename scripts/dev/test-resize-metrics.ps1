$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/resize-metrics.ps1"

$frames = @(
    'cycle=1 320x180 scale=1',
    'cycle=1 640x360 scale=2',
    'cycle=1 480x270 scale=1.5'
)
$success = ($frames + 'shutdown complete') -join "`r`n"
Assert-ResizeTrace -Text "$success`r`n" -Count 1 -Code 0
Assert-ResizeTrace -Text ($success.Replace("`r`n", "`n")) -Count 1 -Code 0

function Assert-Rejected([string]$Text, [int]$Count = 1, [int]$Code = 0) {
    try {
        Assert-ResizeTrace -Text $Text -Count $Count -Code $Code
    } catch {
        if ($_.Exception.Message -like '*private-data*') { throw 'Reported raw process output' }
        return
    }
    throw 'Accepted an incomplete or invalid resize run'
}
Assert-Rejected $success -Code 1
Assert-Rejected $success -Count 2
Assert-Rejected ($frames -join "`n")
Assert-Rejected ($success.Replace($frames[1], $frames[0]))
Assert-Rejected ($success.Replace('scale=1.5', 'scale=1'))
Assert-Rejected ($success.Replace($frames[0], 'private-data'))
Assert-Rejected "$success`n$success"
$first = $frames -join "`n"
$second = $success.Replace("cycle=1", "cycle=2")
Assert-ResizeTrace -Text "$first`n$second" -Count 2 -Code 0
Assert-Rejected "$first`n$success" -Count 2

foreach ($invalid in 0, 61) {
    try {
        & "$PSScriptRoot/resize-metrics.ps1" -Cycles $invalid
        throw 'Out-of-range cycle count accepted'
    } catch [System.Management.Automation.ParameterBindingException] {
        # Rejected before starting a process.
    }
}

# Exercise the real child process without changing the caller's GPU preference.
$previous = $env:AETHER_GPU
try {
    $env:AETHER_GPU = '1'
    $result = & "$PSScriptRoot/resize-metrics.ps1" -Cycles 3
    if ($env:AETHER_GPU -ne '1') { throw 'Changed the caller environment' }
    if ($result.Frames -ne 9 -or $result.Cycles -ne 3 -or $result.Samples -lt 1 -or
        $result.MaxWorkingSetBytes -lt 1 -or $result.MaxThreads -lt 1) {
        throw 'Missing or invalid resize measurements'
    }
} finally {
    $env:AETHER_GPU = $previous
}
'Windows resize metrics tests passed'
