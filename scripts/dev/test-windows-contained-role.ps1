[CmdletBinding()]
param([switch]$RunDisposableHosted)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Windows x64 is required.' }
if ($RunDisposableHosted -and ($env:GITHUB_ACTIONS -cne 'true' -or
    $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:RUNNER_OS -cne 'Windows')) {
    throw 'Runtime qualification requires a disposable GitHub-hosted Windows runner.'
}
# Default on a developer machine: compile only. Never register or launch an AppContainer.
$base = if ($RunDisposableHosted) { (Get-Item -LiteralPath $env:RUNNER_TEMP).FullName } else {
    (Get-Item -LiteralPath (Join-Path $PSScriptRoot '../..')).FullName
}
$path = Join-Path $base ('.aether-role-build-' + [guid]::NewGuid().ToString('N'))
$dir = New-Item -ItemType Directory -Path $path -ErrorAction Stop
function Assert-OwnedPeSubsystem([string]$name, [string]$expected) {
    $stream = [IO.File]::OpenRead((Join-Path $dir.FullName $name))
    try {
        $pe = [System.Reflection.PortableExecutable.PEReader]::new($stream)
        try {
            if ($pe.PEHeaders.PEHeader.Subsystem.ToString() -cne $expected) {
                throw 'Fixture PE subsystem does not match the requested role.'
            }
        } finally { $pe.Dispose() }
    } finally { $stream.Dispose() }
}
try {
    & (Join-Path $PSScriptRoot 'build-windows-contained-role.cmd') $dir.FullName
    if ($LASTEXITCODE) { throw 'Contained-role fixture compilation failed.' }
    Assert-OwnedPeSubsystem 'role.exe' 'WindowsCui'
    Assert-OwnedPeSubsystem 'role-child.exe' 'WindowsGui'
    if ($RunDisposableHosted) {
        Write-Output "owned Windows role fixture: checkout=$(git rev-parse HEAD); profile cleanup must confirm success"
        & (Join-Path $dir.FullName 'role.exe') --owned-hosted-role-test
        if ($LASTEXITCODE) { throw 'Contained-role qualification failed; do not authorize external networking.' }
    } else { Write-Output 'Contained-role fixture compiled only; OS enforcement Not Run.' }
} finally {
    $actual = Get-Item -LiteralPath $path
    if ($actual.FullName -ne $dir.FullName -or $actual.Parent.FullName -ne $base -or
        ($actual.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Unexpected output path; refusing cleanup.' }
    foreach ($name in @('role.obj', 'role.exe', 'role-child.exe')) {
        $file = Join-Path $actual.FullName $name
        if (Test-Path -LiteralPath $file) {
            $item = Get-Item -LiteralPath $file -Force
            if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Unexpected fixture output.' }
            Remove-Item -LiteralPath $file -ErrorAction Stop
        }
    }
    # Never recursively remove an unexpected file or directory.
    [IO.Directory]::Delete($actual.FullName, $false)
}
