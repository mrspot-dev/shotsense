@echo off
title ShotSense
echo.
echo   ============================================
echo    ShotSense - Ultrafast Screenshot-to-Claude
echo   ============================================
echo.

:: Check for Node.js
where node >nul 2>&1
if %errorlevel% neq 0 (
    echo   [ERROR] Node.js not found. Install from https://nodejs.org
    pause
    exit /b 1
)

:: Check for Rust/Cargo
where cargo >nul 2>&1
if %errorlevel% neq 0 (
    echo   [ERROR] Rust not found. Install from https://rustup.rs
    pause
    exit /b 1
)

echo   Installing dependencies...
echo.
call npm install >nul 2>&1

echo   Starting ShotSense...
echo   (App will appear in your system tray)
echo.
echo   Hotkey: Ctrl+Shift+S to capture
echo   Right-click tray icon for menu
echo.
call npm run tauri dev
pause
