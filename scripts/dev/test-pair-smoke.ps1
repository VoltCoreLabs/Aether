$ErrorActionPreference = 'Stop'
$previous = $env:AETHER_ENGINE_HOST
Push-Location $PSScriptRoot
try {
    foreach ($value in @('sentinel', $null)) {
        $env:AETHER_ENGINE_HOST = $value
        $expected = $env:AETHER_ENGINE_HOST
        & ./pair-smoke.ps1
        if ($env:AETHER_ENGINE_HOST -cne $expected) { throw 'Changed engine host environment' }
        if ($PWD.Path -ne $PSScriptRoot) { throw 'Changed working directory' }
    }
} finally {
    $env:AETHER_ENGINE_HOST = $previous
    Pop-Location
}
