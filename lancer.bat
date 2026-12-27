@echo off
rem Compile (si besoin) puis ouvre le tableau de bord Nucleares Pilot ; cette fenetre se ferme ensuite.
rem En cas d'erreur de compilation, elle reste ouverte pour la lire.
cd /d "%~dp0"
cargo build --release --bin nucleares-pilot
if errorlevel 1 (
  pause
  exit /b 1
)
start "" "target\release\nucleares-pilot.exe"
