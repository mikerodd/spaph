@echo off
rem Portable launcher for the Windows package.
rem Use SPAPH_LOG_LEVEL / SPAPH_WEB_PORT to override the defaults below.
setlocal
cd /d "%~dp0"

if not defined SPAPH_LOG_LEVEL set "SPAPH_LOG_LEVEL=info"
if not defined SPAPH_WEB_PORT set "SPAPH_WEB_PORT=8090"

spaph.exe --log-level "%SPAPH_LOG_LEVEL%" --web --web-port "%SPAPH_WEB_PORT%" %*

rem Keep the window open when spaph fails, so a crash is not a silent exit.
set "SPAPH_EXIT=%errorlevel%"
if not "%SPAPH_EXIT%"=="0" (
    echo.
    echo spaph exited with code %SPAPH_EXIT%.
    echo If a plugin caused it, run: spaph.exe --probe "path\to\plugin.vst3"
    pause
)
