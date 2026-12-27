@echo off
rem Essai sans risque : lance le faux jeu (port 8786) puis le pilote branche dessus.
rem Les reglages de cet essai sont gardes a part, dans data\essai, pour ne pas toucher ceux du vrai jeu.
cd /d "%~dp0"
cargo build --release --bins
if errorlevel 1 (
  pause
  exit /b 1
)
start "Faux jeu Nucleares" "target\release\faux_jeu.exe" --port 8786
timeout /t 2 /nobreak >nul
"target\release\nucleares-pilot.exe" --url http://127.0.0.1:8786 --data-dir data\essai
taskkill /fi "WINDOWTITLE eq Faux jeu Nucleares*" >nul 2>&1
