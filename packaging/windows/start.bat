@echo off
rem Portable launcher for the Windows package.
rem Use SPAPH_LOG_LEVEL / SPAPH_WEB_PORT to override the defaults below.
setlocal
cd /d "%~dp0"

if not defined SPAPH_LOG_LEVEL set "SPAPH_LOG_LEVEL=debug"
if not defined SPAPH_WEB_PORT set "SPAPH_WEB_PORT=8090"

spaph.exe --log-level "%SPAPH_LOG_LEVEL%" --web --web-port "%SPAPH_WEB_PORT%" %*
