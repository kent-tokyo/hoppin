@echo off
rem Hoppin web UI launcher for Windows.
rem Double-click this file. It starts hoppin.exe from the same folder and
rem opens the UI in the default browser. Close this window to stop Hoppin.
rem Optional: start-hoppin.bat 4581   (use another port)
rem This file is ASCII only on purpose: cmd.exe reads .bat files in the
rem console code page, so non-ASCII text here would show as mojibake.

setlocal
chcp 65001 >nul
title Hoppin
cd /d "%~dp0"

if not exist "%~dp0hoppin.exe" goto :noexe

set "PORT=4580"
if not "%~1"=="" set "PORT=%~1"

echo Hoppin web UI: http://localhost:%PORT%/
echo Close this window or press Ctrl+C to stop Hoppin.
echo.
"%~dp0hoppin.exe" serve --port %PORT% --open
set "CODE=%ERRORLEVEL%"
if "%CODE%"=="0" exit /b 0
if "%CODE%"=="3" goto :inuse
echo.
echo Hoppin stopped with exit code %CODE%. See the message above.
pause
exit /b %CODE%

:inuse
echo.
echo Port %PORT% is already in use.
echo If Hoppin is already running, the browser now opens it.
echo Otherwise start Hoppin on another port, for example:
echo     start-hoppin.bat 4581
start "" "http://localhost:%PORT%/"
pause
exit /b 3

:noexe
echo hoppin.exe was not found in this folder:
echo     %~dp0
echo Keep start-hoppin.bat in the same folder as hoppin.exe.
pause
exit /b 1
