@echo off
rem Construit l'app Android et l'installe sur ton telephone (cable USB ou Wi-Fi).
rem Details : scripts\installer-telephone.ps1 et README.md
chcp 65001 >nul
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\installer-telephone.ps1"
echo.
pause
