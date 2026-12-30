@echo off
rem Portable launcher for the Windows package.
rem Use SPAPH_LOG_LEVEL / SPAPH_WEB_PORT to override the defaults below.
setlocal
cd /d "%~dp0"

if not defined SPAPH_LOG_LEVEL set "SPAPH_LOG_LEVEL=info"
if not defined SPAPH_WEB_PORT set "SPAPH_WEB_PORT=8090"

rem Supervise spaph: a web restart ends it with exit code 75, and only that
rem code relaunches it. `quit` (0) and crashes fall through unchanged below.
set "SPAPH_SUPERVISED=1"
:restart
spaph.exe --log-level "%SPAPH_LOG_LEVEL%" --web --web-port "%SPAPH_WEB_PORT%" %*

set "SPAPH_EXIT=%errorlevel%"
if "%SPAPH_EXIT%"=="75" goto restart

rem Keep the window open when spaph fails, so a crash is not a silent exit.
if not "%SPAPH_EXIT%"=="0" (
    echo.
    echo spaph exited with code %SPAPH_EXIT%.
    echo If a plugin caused it, run: spaph.exe --probe "path\to\plugin.vst3"
    pause
)
exit /b %SPAPH_EXIT%
