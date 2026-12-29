# Nucleares Pilot

[English](README.md) | **Français**

Tableau de bord et pilote automatique non officiels pour le jeu **Nucleares**, écrits en Rust
(`eframe`/`egui`). Le pilote lit la centrale par le serveur web intégré au jeu et peut se charger des tâches
pénibles, élément par élément. Il est prévu pour le mode chimique (bore et xénon).

Fait avec l'aide de Claude (une IA).

![Vue d'ensemble du pilote : production et demande, cadrans, alertes et une carte par élément de la centrale](docs/images/overview.png)

## Ce qu'il fait

- **Tableau de bord** : production et demande, cœur, barres, pressuriseur, vide du condenseur, alertes, et
  une page par élément de la centrale.
- **Un interrupteur OFF / ESSAI / AUTO par élément** : cœur (barres), production (turbines), générateurs de
  vapeur, condenseur, transformateur et bancs de résistances, bore, pompes primaires, pressuriseur,
  sécurités. Tout est sur OFF à chaque lancement.
- **Mode ESSAI** : le pilote calcule et montre ce qu'il ferait, sans rien envoyer au jeu.
- **Démarrage et arrêt du réacteur** sur ton ordre, par étapes, comme dans une vraie centrale.
- **Plusieurs cellules de combustible** : de 1 à 9 cellules dans le cœur, neuves ou usées, chacune avec ses barres.
- **État des composants** : l'usure de chacun, en couleur, avec ce qu'il faut en faire et le temps qu'il reste.
- **Mode maintenance** : la centrale entière, ou un seul circuit pendant que les autres produisent, amenée et
  tenue dans l'état que le jeu exige pour réparer, puis remise en service.
- **Prévision du xénon** : jusqu'où il montera, et si les barres suffiront.
- **Un journal** de chaque partie, enregistré sur ton PC dans `data/journaux/`.
- **En 15 langues** : le pilote démarre en anglais, la langue se change en haut de la page Réglages
  (« Settings »). Il existe en français, anglais, allemand, espagnol, portugais (Brésil), italien,
  néerlandais, polonais, tchèque, turc, russe, ukrainien, chinois (simplifié), japonais et coréen.

![Les trois positions de l'interrupteur : OFF, TEST (ESSAI en français) et AUTO](docs/images/off-test-auto.png)

| Démarrage du réacteur | Prévision du xénon |
|---|---|
| ![Page du cœur pendant un démarrage du réacteur](docs/images/reactor-start-up.png) | ![Page du bore et du xénon, avec la prévision du xénon](docs/images/boron-xenon.png) |

Les images montrent l'interface en anglais, sur la centrale simulée fournie avec le code.

Il te reste des choses à faire : allumer les pompes, coupler les alternateurs, manœuvrer les vannes
manuelles.

## À savoir avant de l'utiliser

- C'est un projet de joueur, **en cours de développement**. Les réglages ont surtout été mis au point sur un
  simulateur et sur les parties d'un seul joueur : ta centrale peut réagir autrement.
- **Travaille sur une copie de ta sauvegarde**, et commence chaque élément en ESSAI avant de le passer en
  AUTO.
- La touche **Échap** remet tout sur OFF.
- Projet non officiel, sans lien avec les développeurs du jeu.

## Installer et lancer (Windows)

1. Télécharge le programme d'installation :
   **nucleares-pilot-setup** dans la **[dernière version](https://github.com/Bombeos/nucleares-pilot/releases/latest)**.
2. Lance-le. Il n'y a rien d'autre à installer, et il ne demande pas les droits d'administrateur. Il n'est pas
   signé : Windows peut afficher une fenêtre bleue « Windows a protégé votre ordinateur ». Clique alors sur
   **Informations complémentaires**, puis sur **Exécuter quand même**.
3. Dans Nucleares, charge ta partie et démarre le serveur web depuis la tablette du jeu (touche T, onglet
   Status, port 8785).
4. Ouvre **Nucleares Pilot** depuis le menu Démarrer ou le bureau.

Quand une nouvelle version est publiée, le pilote affiche un bouton de mise à jour en haut de sa fenêtre : un
clic la télécharge et le redémarre, et tes réglages sont gardés. Tu n'as plus besoin du programme
d'installation.

Pour le supprimer, passe par **Applications installées** dans les paramètres de Windows. Il te demande s'il
faut aussi effacer tes réglages et tes journaux.

## En savoir plus

Le **[guide complet](docs/GUIDE.fr.md)** explique chaque élément, les réglages, les journaux et
l'organisation du code. Il existe aussi [en anglais](docs/GUIDE.md).

Tu veux modifier le code ? Le guide explique [comment compiler le pilote](docs/GUIDE.fr.md#compiler-le-pilote-soi-même).

Un souci ou une idée ? Ouvre une « issue » sur ce dépôt, en disant ce que faisait la centrale. Le journal de la
partie (`data/journaux/journal_<date>_<heure>.jsonl.gz`) aide beaucoup.

Les commentaires du code et les journaux de partie sont en français.

## Licence

Le code est sous [licence MIT](LICENSE). Les polices et pictogrammes embarqués gardent leurs propres
licences : voir [LICENCES.txt](src/ui/fonts/LICENCES.txt).
