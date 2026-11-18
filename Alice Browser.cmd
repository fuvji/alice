@echo off
setlocal
cd /d "%~dp0"

rem The native window embeds WebView2. Build it if it is missing.
if not exist "target\release\alice-app.exe" (
  echo Building Alice for the first time...
  cargo build --release --workspace
  if errorlevel 1 (
    echo.
    echo Build failed. Run this window from the alice folder and read the error above.
    pause
    exit /b 1
  )
)

start "" "target\release\alice-app.exe" %*
