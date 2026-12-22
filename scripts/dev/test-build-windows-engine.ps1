$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'build-windows-engine.ps1')

function Assert-AetherBundleFailure {
    param([scriptblock]$Action, [string]$Expected)
    try { & $Action | Out-Null } catch {
        if ($_.Exception.Message -notlike "*$Expected*") { throw }
        return
    }
    throw "Expected failure containing: $Expected"
}

function New-AetherFixtureDirectory {
    param([string]$Path)
    (New-Item -ItemType Directory -Path $Path -Force).FullName
}

function New-AetherFixtureFile {
    param([string]$Path, [string]$Value)
    [IO.File]::WriteAllText($Path, $Value)
    $Path
}

function New-AetherCargoArtifacts {
    param([string]$Executable, [string]$Manifest, [string]$OutDir)
    @(
        'Fixture preamble, no native build'
        (@{ reason = 'compiler-artifact'; target = @{ name = 'aether-engine-host'; kind = @('bin') }
            manifest_path = $Manifest; executable = $Executable; profile = @{ test = $false } } |
            ConvertTo-Json -Depth 4 -Compress)
        (@{ reason = 'build-script-executed'; out_dir = $OutDir
            package_id = 'registry+https://github.com/rust-lang/crates.io-index#mozangle@0.7.1' } |
            ConvertTo-Json -Compress)
        '{"reason":"build-finished","success":true}'
    )
}

$root = New-AetherFixtureDirectory (Join-Path ([IO.Path]::GetTempPath()) "aether-angle-$([guid]::NewGuid().ToString('N'))")
try {
    $target = New-AetherFixtureDirectory (Join-Path $root 'target сборки with spaces')
    $manifest = New-AetherFixtureFile (Join-Path $root 'Cargo.toml') 'fixture'
    foreach ($profile in @('debug', 'release')) {
        $profileDir = New-AetherFixtureDirectory (Join-Path $target $profile)
        $outDir = New-AetherFixtureDirectory (Join-Path $profileDir 'build/mozangle-fixture/out')
        $exe = New-AetherFixtureFile (Join-Path $profileDir 'aether-engine-host.exe') 'local fixture, not a Windows binary'
        $egl = New-AetherFixtureFile (Join-Path $outDir 'libEGL.dll') "EGL fixture $profile"
        $gles = New-AetherFixtureFile (Join-Path $outDir 'libGLESv2.dll') "GLES fixture $profile"
        $records = New-AetherCargoArtifacts $exe $manifest $outDir
        $selection = Resolve-AetherEngineBuildOutputs $records $target $exe $manifest
        Assert-AetherBundleFailure {
            Resolve-AetherEngineBuildOutputs $records $target $exe $manifest -RequireSplitV2
        } 'split-v2'
        $featureArtifact = $records[1] | ConvertFrom-Json -AsHashtable
        $featureArtifact.features = @('split-v2')
        $featureRecord = $featureArtifact | ConvertTo-Json -Depth 4 -Compress
        $featureSelection = Resolve-AetherEngineBuildOutputs (
            $records[0..0] + $featureRecord + $records[2..3]
        ) $target $exe $manifest -RequireSplitV2
        if ($featureSelection.EngineHost -cne $selection.EngineHost -or $featureSelection.AngleDir -cne $selection.AngleDir) {
            throw 'The feature host must use the same exact artifact and ANGLE guards.'
        }
        Install-AetherAngleRuntime $selection
        foreach ($source in @($egl, $gles)) {
            $destination = Join-Path $profileDir (Split-Path -Leaf $source)
            if ((Get-FileHash -LiteralPath $source).Hash -cne (Get-FileHash -LiteralPath $destination).Hash) {
                throw 'Staged dependency differs from the selected Cargo output.'
            }
        }
        Assert-AetherBundleFailure {
            Resolve-AetherEngineBuildOutputs ($records + $records[2]) $target $exe $manifest
        } 'one mozangle'
        $wrongPackage = $records[2].Replace('mozangle@0.7.1', 'mozangle@0.7.2')
        Assert-AetherBundleFailure {
            Resolve-AetherEngineBuildOutputs ($records[0..1] + $wrongPackage + $records[3]) $target $exe $manifest
        } 'one mozangle'
        Assert-AetherBundleFailure {
            Resolve-AetherEngineBuildOutputs ($records + $records[1]) $target $exe $manifest
        } 'one host executable'
        Assert-AetherBundleFailure {
            Resolve-AetherEngineBuildOutputs ($records[0..2] + '{"reason":"build-finished","success":false}') $target $exe $manifest
        } 'build-finished'

        $outside = New-AetherFixtureDirectory (Join-Path $root 'outside-target')
        Assert-AetherBundleFailure {
            Resolve-AetherEngineBuildOutputs (New-AetherCargoArtifacts $exe $manifest $outside) $target $exe $manifest
        } 'outside the target'
        $wrongProfile = New-AetherFixtureDirectory (Join-Path $target 'other-profile/build/mozangle-fixture/out')
        Assert-AetherBundleFailure {
            Resolve-AetherEngineBuildOutputs (New-AetherCargoArtifacts $exe $manifest $wrongProfile) $target $exe $manifest
        } 'outside the target'
        $wrongExe = New-AetherFixtureFile (Join-Path $outDir 'aether-engine-host.exe') 'wrong executable'
        Assert-AetherBundleFailure {
            Resolve-AetherEngineBuildOutputs (New-AetherCargoArtifacts $wrongExe $manifest $outDir) $target $exe $manifest
        } 'expected host executable'

        Remove-Item -LiteralPath (Join-Path $profileDir 'libEGL.dll'), (Join-Path $profileDir 'libGLESv2.dll'), $gles
        Assert-AetherBundleFailure { Install-AetherAngleRuntime $selection } 'libGLESv2.dll'
        if (Test-Path -LiteralPath (Join-Path $profileDir 'libEGL.dll')) {
            throw 'An incomplete pair must not start staging.'
        }
    }
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}
Write-Output 'ANGLE staging: debug/release fixtures and negative cases passed; no native host was run.'
