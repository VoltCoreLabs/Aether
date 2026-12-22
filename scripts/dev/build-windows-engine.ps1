[CmdletBinding()]
param([switch]$Release, [switch]$LocalAe02)

function Get-AetherBuildPath {
    param([string]$Path, [switch]$Directory)
    if (![IO.Path]::IsPathFullyQualified($Path)) { throw 'Expected an absolute Cargo build path.' }
    $item = Get-Item -LiteralPath ([IO.Path]::GetFullPath($Path)) -Force -ErrorAction Stop
    if ($item.PSProvider.Name -ne 'FileSystem' -or $item.PSIsContainer -ne $Directory.IsPresent) {
        throw 'Cargo output has the wrong file type.'
    }
    $fullPath = $item.FullName
    while ($null -ne $item) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw 'Cargo output and its parents must not be links or reparse points.'
        }
        $item = if ($item.PSIsContainer) { $item.Parent } else { $item.Directory }
    }
    $fullPath
}

function Assert-AetherBuildPathUnderTarget {
    param([string]$Path, [string]$Target)
    $prefix = [IO.Path]::TrimEndingDirectorySeparator($Target) + [IO.Path]::DirectorySeparatorChar
    if (!$Path.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Cargo output is outside the target directory.'
    }
}

function Resolve-AetherEngineBuildOutputs {
    param(
        [string[]]$Records, [string]$TargetDirectory, [string]$ExpectedHost,
        [string]$ExpectedManifest, [switch]$RequireSplitV2
    )
    $hostArtifacts = [Collections.Generic.List[object]]::new()
    $angleOutputs = [Collections.Generic.List[string]]::new()
    $finished = [Collections.Generic.List[object]]::new()
    # This Cargo package ID is verified against the locked engine graph.
    $packageId = 'registry+https://github.com/rust-lang/crates.io-index#mozangle@0.7.1'
    foreach ($line in $Records) {
        if (!$line.StartsWith('{')) {
            if ($line.StartsWith('Aether engine checks: MSVC ')) { Write-Host $line }
            continue
        }
        $message = ConvertFrom-Json -InputObject $line -ErrorAction Stop
        switch ($message.reason) {
            'compiler-artifact' {
                if ($message.target.name -ceq 'aether-engine-host' -and
                    $message.target.kind -ccontains 'bin' -and $message.profile.test -eq $false) {
                    $hostArtifacts.Add($message)
                }
            }
            'build-script-executed' {
                if ($message.package_id -ceq $packageId) { $angleOutputs.Add($message.out_dir) }
            }
            'build-finished' { $finished.Add($message.success) }
        }
    }
    if ($finished.Count -ne 1 -or $finished[0] -isnot [bool] -or !$finished[0]) {
        throw 'Expected one successful Cargo build-finished record.'
    }
    if ($hostArtifacts.Count -ne 1) { throw 'Expected one host executable Cargo artifact.' }
    if ($RequireSplitV2 -and $hostArtifacts[0].features -cnotcontains 'split-v2') {
        throw 'The expected local AE02 host artifact lacks split-v2.'
    }
    if ($angleOutputs.Count -ne 1) { throw 'Expected one mozangle 0.7.1 Cargo build-script out_dir.' }
    $target = Get-AetherBuildPath $TargetDirectory -Directory
    $manifest = Get-AetherBuildPath $hostArtifacts[0].manifest_path
    if ($manifest -ine (Get-AetherBuildPath $ExpectedManifest)) {
        throw 'Cargo reported an engine-host artifact from an unexpected manifest.'
    }
    $engineHost = Get-AetherBuildPath $hostArtifacts[0].executable
    if ($engineHost -ine (Get-AetherBuildPath $ExpectedHost)) {
        throw 'Cargo did not report the expected host executable for the selected profile.'
    }
    $angleDir = Get-AetherBuildPath $angleOutputs[0] -Directory
    Assert-AetherBuildPathUnderTarget $engineHost $target
    Assert-AetherBuildPathUnderTarget $angleDir $target
    Assert-AetherBuildPathUnderTarget $angleDir (Split-Path -Parent $engineHost)
    [pscustomobject]@{ EngineHost = $engineHost; AngleDir = $angleDir }
}

function Install-AetherAngleRuntime {
    param([psobject]$Outputs)
    $hostDirectory = Split-Path -Parent $Outputs.EngineHost
    # Validate both inputs and existing destinations before writing either one.
    $copies = foreach ($name in @('libEGL.dll', 'libGLESv2.dll')) {
        $source = Get-AetherBuildPath (Join-Path $Outputs.AngleDir $name)
        $destination = Join-Path $hostDirectory $name
        if ((Get-Item -LiteralPath $source).Length -eq 0) { throw "Cargo produced an empty $name." }
        if (Test-Path -LiteralPath $destination) { Get-AetherBuildPath $destination | Out-Null }
        [pscustomobject]@{ Source = $source; Destination = $destination; Name = $name }
    }
    foreach ($copy in $copies) {
        $sha256 = (Get-FileHash -LiteralPath $copy.Source -Algorithm SHA256).Hash
        Copy-Item -LiteralPath $copy.Source -Destination $copy.Destination -Force -ErrorAction Stop
        if ((Get-FileHash -LiteralPath $copy.Destination -Algorithm SHA256).Hash -cne $sha256) {
            throw "The staged $($copy.Name) differs from its Cargo artifact."
        }
        Write-Output "Aether staged $($copy.Name) sha256=$sha256"
    }
}

# The fixture test can dot-source the selector and copy logic without Cargo.
if ($MyInvocation.InvocationName -eq '.') { return }
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'The Servo ANGLE bundle builder requires Windows.' }
$workspace = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../apps/engine-host')).Path
# Keep the feature host outside the ordinary AE01 profile directory.
$targetDirectory = Join-Path $workspace $(if ($LocalAe02) { 'target/local-ae02' } else { 'target' })
$manifest = Join-Path $workspace 'Cargo.toml'
$profileDirectory = if ($Release) { 'release' } else { 'debug' }
$expectedHost = Join-Path $targetDirectory "$profileDirectory/aether-engine-host.exe"
if ($LocalAe02) {
    # Refuse pre-existing redirected directories before Cargo can write through them.
    foreach ($directory in @($workspace, (Join-Path $workspace 'target'), $targetDirectory,
            (Join-Path $targetDirectory $profileDirectory))) {
        if (Test-Path -LiteralPath $directory) { Get-AetherBuildPath $directory -Directory | Out-Null }
    }
    if (Test-Path -LiteralPath $expectedHost) { Get-AetherBuildPath $expectedHost | Out-Null }
}
$wrapper = Join-Path $PSScriptRoot 'engine-cargo-v143.cmd'
$toolchainToml = Get-Content -Raw -LiteralPath (Join-Path $workspace 'rust-toolchain.toml')
$channel = [regex]::Matches($toolchainToml, '(?m)^channel\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"\s*$')
if ($channel.Count -ne 1) { throw 'Expected a pinned Rust version in the Servo workspace.' }
$toolchain = '+' + $channel[0].Groups[1].Value
$previousTarget = $env:CARGO_TARGET_DIR
Push-Location -LiteralPath $workspace
try {
    # Explicitly select the host workspace's pin, even when invoked by desktop Cargo.
    $rustInfo = @(& rustc $toolchain -vV)
    if ($LASTEXITCODE -ne 0 -or $rustInfo -cnotcontains 'host: x86_64-pc-windows-msvc') {
        throw 'The Servo builder requires native x86_64-pc-windows-msvc Rust.'
    }
    $env:CARGO_TARGET_DIR = $targetDirectory
    $cargoArguments = @($toolchain, 'build', '--locked', '-p', 'aether-engine-host',
        '--bin', 'aether-engine-host', '--message-format=json-render-diagnostics')
    if ($LocalAe02) { $cargoArguments += @('--features', 'split-v2') }
    if ($Release) { $cargoArguments += '--release' }
    $records = @(& $wrapper @cargoArguments)
    if ($LASTEXITCODE -ne 0) { throw 'The ordinary Windows Servo build failed.' }
    $outputs = Resolve-AetherEngineBuildOutputs $records $targetDirectory $expectedHost $manifest `
        -RequireSplitV2:$LocalAe02
    Install-AetherAngleRuntime $outputs
} finally {
    $env:CARGO_TARGET_DIR = $previousTarget
    Pop-Location
}
