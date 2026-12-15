$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '../..')
try {
    $vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (!$vs) { throw 'MSVC x64 required' }
    $env:AETHER_VC = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
    New-Item -ItemType Directory -Force target | Out-Null
    cmd.exe /d /c 'call "%AETHER_VC%" >nul && cl /nologo /std:c++17 /EHsc /W4 /WX /Fo:target\interop.obj /Fe:target\interop.exe tools\gpu-probe\interop.cpp d3d11.lib dxgi.lib opengl32.lib user32.lib gdi32.lib'
    if ($LASTEXITCODE) { throw 'Probe compilation failed' }
    $output = & ./target/interop.exe
    $output
    if ($LASTEXITCODE -or ($output -join ',') -ne '320x180 red,320x180 green,640x360 red,640x360 green') {
        throw 'Unexpected texture sequence'
    }
} finally { Pop-Location }
