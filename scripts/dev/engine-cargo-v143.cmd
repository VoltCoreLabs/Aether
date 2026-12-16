@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "MSYS2_ARG_CONV_EXCL="
rem The runner's LLVM 20 can parse v143 headers, not the default v145 STL.
rem Configure only this Cargo invocation. Never suppress the STL version check.
set "finder=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
if not exist "%finder%" goto missing
set "toolsetRoot="
for /f "usebackq delims=" %%i in (`"%finder%" -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do (
    if not defined toolsetRoot if exist "%%i\VC\Tools\MSVC\14.44.*" set "toolsetRoot=%%i"
)
if not defined toolsetRoot goto missing
call "%toolsetRoot%\VC\Auxiliary\Build\vcvarsall.bat" x64 -vcvars_ver=14.44
if errorlevel 1 goto missing
if not "%VCToolsVersion:~0,6%"=="14.44." goto missing
if /i not "%VSCMD_ARG_TGT_ARCH%"=="x64" goto missing
if not exist "%VCToolsInstallDir%\include\yvals_core.h" goto missing
if not exist "%VCToolsInstallDir%\bin\Hostx64\x64\cl.exe" goto missing
echo Aether engine checks: MSVC %VCToolsVersion% x64
cargo %*
exit /b %errorlevel%

:missing
echo Aether engine checks require Visual Studio MSVC v143 14.44 x64 and vswhere. 1>&2
exit /b 1
