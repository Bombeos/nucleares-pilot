# Nucleares Pilot

Tableau de bord et pilote automatique pour le jeu **Nucleares**, écrit en Rust (`eframe`/`egui`).
Il lit la centrale par le serveur web intégré au jeu et peut conduire à ta place les tâches pénibles,
élément par élément. Il est prévu pour le mode chimique (bore et xénon).

> **English:** an unofficial dashboard and autopilot for the game *Nucleares*. It talks to the game's
> built-in web server (`http://localhost:8785`) and can run the rods, boron, steam generators,
> condenser and turbines, each with its own OFF / TEST / AUTO switch. The interface and the docs are in
> French for now.

## Ce qu'il fait

- **Tableau de bord** : production et demande, cœur, barres, pressuriseur, vide du condenseur, alertes,
  et une page par élément de la centrale.
- **Un interrupteur OFF / ESSAI / AUTO par élément** : cœur (barres), production (turbines),
  générateurs de vapeur, condenseur, transformateur et bancs de résistances, bore, pompes primaires,
  pressuriseur, sécurités. Tout est sur OFF à chaque lancement.
- **Mode ESSAI** : le pilote calcule et montre ce qu'il ferait, sans rien envoyer au jeu.
- **Démarrage et arrêt du réacteur** sur ton ordre, par étapes, comme dans une vraie centrale.
- **Prévision du xénon** : jusqu'où il monte, et si les barres suffiront.
- **Journal** de chaque partie, enregistré sur ton PC dans `data/journaux/`.

Il te reste des choses à faire : allumer les pompes, coupler les alternateurs, manœuvrer les vannes
manuelles.

## À savoir avant de l'utiliser

- C'est un projet de joueur, **en cours de développement**. Les réglages ont surtout été mis au point
  sur un simulateur et sur les parties d'un seul joueur : ta centrale peut réagir autrement.
- **Travaille sur une copie de ta sauvegarde**, et commence chaque élément en ESSAI avant de passer en AUTO.
- La touche **Échap** remet tout sur OFF.
- Projet non officiel, sans lien avec les développeurs du jeu.

## Installer et lancer (Windows)

1. Installe **Rust** depuis [rustup.rs](https://rustup.rs). S'il te le propose, accepte aussi les outils
   C++ de Visual Studio : ils sont nécessaires pour compiler.
2. Télécharge ce dépôt : bouton vert **Code**, puis **Download ZIP**, et décompresse-le.
3. Dans Nucleares, charge ta partie et démarre le serveur web depuis la tablette du jeu (touche T,
   onglet Status, port 8785).
4. Double-clique sur `lancer.bat`. La première fois, la compilation prend quelques minutes ; ensuite le
   tableau de bord s'ouvre tout de suite.

Pour le voir travailler sans le jeu, double-clique sur `essai_faux_jeu.bat` : il lance une petite
centrale simulée et le pilote branché dessus.

## Aller plus loin

Le **[guide complet](docs/GUIDE.md)** explique chaque élément, les réglages, le journal et
l'organisation du code.

Un souci ou une idée ? Ouvre une « issue » sur ce dépôt, en disant ce que faisait la centrale. Le journal
de la partie (`data/journaux/journal_<date>_<heure>.jsonl.gz`) aide beaucoup.

## Licence

Code sous licence [MIT](LICENSE). Les polices et pictogrammes embarqués gardent leurs propres licences :
voir [LICENCES.txt](src/ui/fonts/LICENCES.txt).
