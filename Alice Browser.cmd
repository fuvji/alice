@echo off
setlocal
cd /d "%~dp0"

rem rustup keeps dlltool off PATH on the GNU toolchain; add it for the build.
set "SELF=%USERPROFILE%\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained"
if exist "%SELF%" set "PATH=%SELF%;%PATH%"

if not exist "target\release\alice.exe" (
  echo Building Alice for the first time...
  cargo build --release --workspace
  if errorlevel 1 (
    echo.
    echo Build failed. Run this window from the alice folder and read the error above.
    pause
    exit /b 1
  )
)

set "TARGET=%~1"
if "%TARGET%"=="" set "TARGET=https://alice-nb1tvs.freebuff.site"

"target\release\alice.exe" "%TARGET%"
if errorlevel 1 pause
