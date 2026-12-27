@echo off
rem Mesure la liaison avec le jeu (lecture seule, aucune commande) : temps de reponse,
rem rythme des valeurs. Le rapport est aussi ecrit dans data\mesure_liaison.txt.
cd /d "%~dp0"
cargo run --release -- --mesure
pause
