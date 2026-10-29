@echo off
rem Pont Matter lance sans fenetre par la tache planifiee (npm run windows:install).
rem Recompile le pont, le lance avec le .env du tableau de bord et le relance
rem apres un arret inattendu. Journal : .matter\pont.log
cd /d "%~dp0.."
if not exist .matter mkdir .matter
:demarrage
call npm run build >> .matter\pont.log 2>&1
node --env-file=..\.env "%CD%\dist\main.js" >> .matter\pont.log 2>&1
if %errorlevel% equ 0 exit /b 0
echo [%date% %time%] pont arrete (code %errorlevel%), relance dans 30 s >> .matter\pont.log
ping -n 31 127.0.0.1 > nul
goto demarrage
