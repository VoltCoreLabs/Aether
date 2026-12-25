@echo off
setlocal EnableExtensions DisableDelayedExpansion
if "%~1"=="" exit /b 2
if not exist "%~1\." exit /b 2
rem Keep the process-local VS environment under cmd's length limit.
set "PATH=%SystemRoot%\System32;%SystemRoot%;%SystemRoot%\System32\Wbem;%SystemRoot%\System32\WindowsPowerShell\v1.0"
set "CL="
set "_CL_="
set "finder=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
if not exist "%finder%" exit /b 2
set "vs="
for /f "usebackq delims=" %%i in (`"%finder%" -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do (
  if not defined vs if exist "%%i\VC\Tools\MSVC\14.44.*" set "vs=%%i"
)
if not defined vs exit /b 2
call "%vs%\VC\Auxiliary\Build\vcvarsall.bat" x64 -vcvars_ver=14.44 >nul
if errorlevel 1 exit /b 2
if not "%VCToolsVersion:~0,6%"=="14.44." exit /b 2
cl /nologo /std:c++20 /permissive- /W4 /WX /EHsc /MT /O2 /utf-8 /DUNICODE /D_UNICODE "%~dp0windows-contained-role.cpp" /Fo"%~1\role.obj" /Fe"%~1\role.exe" /link /INCREMENTAL:NO userenv.lib advapi32.lib ole32.lib ws2_32.lib
if errorlevel 1 exit /b 2
rem No console should be allocated for the contained child. Keep the parent console logger.
link /nologo /INCREMENTAL:NO /SUBSYSTEM:WINDOWS /ENTRY:wmainCRTStartup /OUT:"%~1\role-child.exe" "%~1\role.obj" userenv.lib advapi32.lib ole32.lib ws2_32.lib
exit /b %errorlevel%
