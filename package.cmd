@echo off
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\package-windows-release.ps1" %*
exit /b %ERRORLEVEL%
