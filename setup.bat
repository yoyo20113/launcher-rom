@echo off
rem Installation du launcher : dependances (node_modules) et base de jaquettes (jaquettes\).
rem Double-clic pour tout installer ; "setup.bat --covers" refait aussi la base de jaquettes.
setlocal
cd /d "%~dp0"
title Installation du Launcher ROM

where npm >nul 2>nul
if errorlevel 1 (
  echo.
  echo [X] Node.js est introuvable. Installe-le depuis https://nodejs.org puis relance ce fichier.
  echo.
  pause
  exit /b 1
)

echo.
echo === 1/2  Dependances (node_modules) ===
call npm install
if errorlevel 1 goto :fail
rem npm recent peut ne pas lancer le script d'installation d'Electron : on telecharge le binaire nous-memes s'il manque
if not exist "node_modules\electron\dist\electron.exe" (
  echo Telechargement d'Electron...
  call node node_modules\electron\install.js
  if errorlevel 1 goto :fail
)

echo.
echo === 2/2  Jaquettes (dossier jaquettes) ===
set "HAS_COVERS="
if exist "jaquettes\" for /f %%i in ('dir /b "jaquettes" 2^>nul') do set "HAS_COVERS=1"
if defined HAS_COVERS if /i not "%~1"=="--covers" (
  echo Base de jaquettes deja presente : rien a telecharger. Pour la mettre a jour : setup.bat --covers
  goto :done
)
echo Telechargement de la base de jaquettes (environ 1,7 Go, ca peut prendre un moment)...
call npm run covers
if errorlevel 1 goto :fail

:done
echo.
echo [OK] Tout est pret. Lance le launcher avec : npm start
echo.
pause
exit /b 0

:fail
echo.
echo [X] Une etape a echoue (voir le message ci-dessus). Relance setup.bat apres avoir corrige le probleme.
echo.
pause
exit /b 1
