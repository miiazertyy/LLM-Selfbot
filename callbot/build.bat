@echo off
rem build.bat build --release    makes target\release\callbot.exe. Low priority, so games keep running fine.
cd /d "%~dp0"
set SHERPA_ONNX_ARCHIVE_DIR=%~dp0build-libs
set CARGO_TERM_COLOR=never
if "%JOBS%"=="" set JOBS=6
start "" /b /low /wait cargo +stable-x86_64-pc-windows-msvc %* -j %JOBS%
exit /b %errorlevel%
