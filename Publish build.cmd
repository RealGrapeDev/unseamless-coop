@echo off
rem Build, check, sign and publish a new test build for friends (see scripts\win\publish.ps1).
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\win\publish.ps1" %*
echo.
pause
