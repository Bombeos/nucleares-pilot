# Guide complet de Nucleares Pilot

This guide is also available [in English](GUIDE.md).

Pour installer et lancer le pilote : voir la [page d'accueil](../README.fr.md).

Tableau de bord et pilote automatique pour le jeu **Nucleares** (mode chimique : bore + xénon),
écrit en Rust (`eframe`/`egui`). Il dialogue avec le serveur web intégré au jeu (`http://localhost:8785`).

## État d'avancement

| Étape | Contenu | État |
|---|---|---|
| 1 | Télémétrie : lecture de toutes les variables, fenêtre sombre | faite et validée |
| 2 | PID générique + automatismes, interrupteur OFF / ESSAI / AUTO par élément, consignes, alertes | **faite, testée sur le faux jeu, en attente de validation dans le vrai jeu** |
| + | Composants améliorés : le pilote mesure l'effet réel des pompes, turbines et du bore et adapte ses réglages | **fait, testé sur le faux jeu, à valider dans le vrai jeu** |
| + | Journal complet de chaque partie (toutes les variables, état du pilote, commandes), pour analyser et améliorer les réglages | **fait, testé sur le faux jeu, à essayer dans le vrai jeu** |
| + | Cœur piloté avec un modèle appris (position d'allumage, effet du bore, du xénon et de l'iode) : démarrage rapide puis fin, sans yo-yo ni pic de puissance | **fait, testé sur le faux jeu, à valider dans le vrai jeu** |
| + | Circuits en service (un seul au début d'une partie) ; GV et condenseur démarrés dans l'ordre de la procédure du jeu (GV à 60 %, rétention à 45 % puis pompe à vide) | **fait, testé sur le faux jeu, à valider dans le vrai jeu** |
| + | Capacité de la centrale déduite du jeu (alternateurs, circuits, bancs, volumes des cuves) : réglages en % de cette capacité, du début à la fin de la partie | **fait, testé sur le faux jeu, à valider dans le vrai jeu** |
| + | Prévision du xénon : jusqu'où il monte, dans combien de temps, si les barres suffiront ou s'il faudra filtrer du bore | **fait, vérifié sur un journal du 22/12, à essayer dans le vrai jeu** |
| + | Tenir le plus longtemps au xénon : niveau de bore choisi par le pilote (avant l'allumage, puis en puissance) et chaleur du cœur au plus juste | **fait, testé sur le faux jeu, à essayer dans le vrai jeu** |
| + | Mise à jour en un clic : le pilote voit que son code a changé, se recompile et redémarre avec les mêmes modes | **fait, testé sur le faux jeu, à essayer en vrai** |
| + | Mise à jour depuis GitHub : le pilote installé voit qu'une nouvelle version est publiée, la télécharge et redémarre avec les mêmes modes | **fait, essayé en vrai avec le faux jeu** |
| + | Mode maintenance : la centrale entière, ou un seul circuit pendant que les autres produisent, mis et tenus dans l'état que le jeu exige pour réparer | **fait, testé sur le faux jeu, à essayer dans le vrai jeu** |
| + | Plusieurs cellules de combustible : de 1 à 9 cellules dans le cœur, neuves ou usées, chacune avec ses barres | **fait, testé sur le faux jeu, à essayer dans le vrai jeu** |

## Lancer le programme

1. Lance Nucleares, charge ta partie, et démarre le serveur web depuis la tablette du jeu
   (touche T, onglet Status, port 8785 par défaut).
2. Ouvre **Nucleares Pilot** depuis le menu Démarrer ou le bureau. Si tu travailles sur le code, voir
   [Compiler le pilote soi-même](#compiler-le-pilote-soi-même).

Le tableau de bord s'ouvre sans fenêtre console. Si le pilote ne peut pas démarrer ou s'il plante,
une boîte de message le signale et le détail est noté, avec la date et l'heure, dans
`data/erreurs.txt`.

### Où le setup range le pilote

Le setup (`nucleares-pilot-setup-0.1.3.exe`, avec le numéro de la version) installe le pilote pour ton compte Windows seulement, par défaut
dans `%LOCALAPPDATA%\Programs\Nucleares Pilot`. Le dossier `data` dont parle ce guide est à l'intérieur.
Le pilote y remplace son propre programme quand il se met à jour : le setup refuse donc les dossiers que
Windows protège, comme Program Files.

Relancer un setup plus récent par-dessus garde tes réglages. Si le pilote est ouvert, le setup te demande
de le fermer d'abord : il ne le ferme jamais à ta place, car il conduit peut-être la centrale. La
désinstallation (Paramètres de Windows, **Applications installées**) demande s'il faut aussi effacer
`data` ; réponds Non pour retrouver tes réglages plus tard.

## Mettre à jour le pilote

Le pilote ouvert affiche un bandeau avec un bouton **« Mettre à jour »** :

- **pilote installé** : quand une version plus récente est publiée sur GitHub. Il vérifie toutes les heures.
  Pour vérifier tout de suite : **Réglages**, carte « Mises à jour », **« Vérifier maintenant »**. L'heure de la
  dernière vérification est gardée d'un lancement à l'autre : rouvert dans l'heure, le pilote attend la fin de
  celle-ci, sauf si une version plus récente attend d'être installée ;
- **pilote compilé avec `lancer.bat`** : quand le code du dossier change (il attend 10 s sans
  changement, pour laisser arriver tous les fichiers). Il ne regarde pas GitHub : récupère d'abord le
  nouveau code (`git pull`).

Un clic suffit :

1. il télécharge ou compile la nouvelle version **pendant que le pilote continue de conduire la
   centrale** ;
2. il se ferme et ouvre la nouvelle version au même endroit de l'écran, avec les mêmes éléments en
   AUTO et en ESSAI. La centrale reste une à deux secondes sans pilote et garde ses dernières
   consignes ; chaque automatisme repart ensuite sans à-coup des valeurs du jeu. Une mise à l'arrêt ou
   un démarrage du cœur en cours continue.

Un téléchargement n'est mis en place que si son empreinte SHA-256 est celle donnée par GitHub et si le
nouveau programme répond par le bon numéro de version. Le pilote n'envoie rien à GitHub, à part son
propre numéro de version. Hors ligne, il continue normalement et redemande plus tard.

Ce qui peut arriver :

- **La compilation ou le téléchargement échoue** : rien ne change, la version ouverte continue. Le bandeau montre l'erreur,
  notée aussi dans `data/mise_a_jour.txt`. « Réessayer » recommence ; un nouveau changement du code ou
  une autre version publiée repropose la mise à jour.
- **Une alerte critique est en cours** quand la nouvelle version est prête : elle attend la fin de
  l'alerte, une minute au plus. « Redémarrer maintenant » n'attend pas.
- **La nouvelle version s'arrête sur une erreur au démarrage** : l'ancienne est relancée à sa place, et
  l'erreur notée dans `data/erreurs.txt`.
- **Une turbine est déclenchée, ou le pilote est en pause** : les turbines (ou tout) restent sur OFF
  après la mise à jour, et le bandeau le dit.

Un lancement normal repart toujours avec tout sur OFF. L'ancienne version reste à côté du programme,
sous le nom `nucleares-pilot-ancien.exe` (dans `target\release` avec `lancer.bat`), jusqu'à la mise à
jour suivante. Avec `essai_faux_jeu.bat`, une mise à jour arrête le faux jeu : relance le fichier.

### Si la fenêtre se ferme ou plante

- **Tu fermes la fenêtre alors que le pilote conduit** (au moins un élément en AUTO et le jeu qui répond) :
  il demande confirmation. Échap ou un clic à côté : il reste ouvert. Fermer la fenêtre une deuxième fois la
  ferme sans attendre la réponse.
- **L'affichage de Windows ou le pilote de la carte graphique plante** : la fenêtre du pilote plante avec lui,
  mais la régulation continue pendant que l'affichage revient (la fenêtre reste figée). Après 3 s le pilote se
  relance tout seul, au même endroit et avec les mêmes éléments en AUTO et en ESSAI, comme après une mise à
  jour ; un bandeau le dit, et l'erreur est notée dans `data/erreurs.txt`. S'il plante encore, il laisse plus de
  temps à la carte graphique : 10 s, puis 30 s.
- **La fenêtre plante une 4e fois en 10 minutes** : la régulation continue sans fenêtre, et un message Windows
  propose de rouvrir la fenêtre ou d'arrêter le pilote. N'ouvre pas un deuxième pilote pendant ce temps : ils
  commanderaient la centrale tous les deux.
- **Pour savoir pourquoi il s'est fermé** : la dernière ligne du journal complet (`"type":"fin"`) donne la
  raison : mise à jour, plantage, ou fenêtre fermée. Dans ce dernier cas, elle dit si la souris était sur la croix,
  ailleurs dans la fenêtre ou en dehors (barre des tâches, autre programme). Sans cette ligne, le programme a été
  arrêté brutalement.

### Publier une nouvelle version

Envoyer du code sur la branche `main` suffit : GitHub lance les tests, compile le programme, fabrique le
setup, l'essaie (installation, lancement, désinstallation) et publie la version suivante
(`.github/workflows/release.yml`). Si quelque chose échoue, rien n'est publié. La première
ligne de chaque commit devient une ligne des nouveautés affichées aux joueurs. Le programme publié range
ses données dans le dossier `data`, à côté de lui.

Une version contient deux fichiers : le setup, pour les joueurs, et `update.bin`, le programme seul, que les
pilotes installés téléchargent pour se mettre à jour.

Chaque version augmente le dernier chiffre : 0.1.1, 0.1.2, 0.1.3… Pour une grosse nouveauté, mets la
version à `0.2.0` dans `Cargo.toml` et lance `cargo check` (il met `Cargo.lock` à jour) avant l'envoi : les
suivantes seront 0.2.1, 0.2.2…

## Essayer sans risque avec le faux jeu

Il faut le code source et Rust : voir [Compiler le pilote soi-même](#compiler-le-pilote-soi-même).

Avec ta vraie partie, le mode ESSAI suffit pour voir ce que ferait le pilote. Pour le voir
vraiment agir sans risque, double-clique sur `essai_faux_jeu.bat` : il lance une petite centrale
simulée (port 8786) et le pilote branché dessus. Tu peux tout passer en AUTO. Le faux jeu n'est
**pas** la physique de Nucleares : il sert à vérifier que tout fonctionne, pas à régler les gains.

Pour essayer le bouton « Démarrer le réacteur », lance le faux jeu à l'arrêt à froid avec
l'option `--arret` (par exemple `target\release\faux_jeu.exe --port 8786 --arret`), puis le
pilote avec `--url http://127.0.0.1:8786 --data-dir data\essai`. L'option `--arret-complet` part
d'un arrêt à froid comme dans une vraie partie (condenseur à l'air sans vide, pompes du condenseur arrêtées, GV
vides) pour essayer la mise en service du condenseur et le remplissage des GV.

Pour voir le pilote s'adapter à des **composants améliorés**, ajoute `--ameliore 2` : au bout de
5 minutes de jeu, tous les composants du faux jeu donnent deux fois plus d'effet (pompes, turbines,
condenseur, bore), et la capacité annoncée des pompes double. La carte « Composants améliorés » de
la page Réglages montre alors les facteurs mesurés passer à ×2.

Pour voir un cœur à **plusieurs cellules**, ajoute `--cellules 95,88,80` : le combustible restant (%) de chaque
cellule, de 1 à 9 cellules.

Dans le faux jeu, un **joueur simulé** couple tout seul un alternateur resté 5 s à 3 060 tr/min, et
le découple quand sa turbine est déchargée (sous 8 MW pendant 20 s) : c'est ce que tu feras à la
main dans le vrai jeu.

## L'écran

- **Menu à gauche** : la vue d'ensemble, une page par élément de la centrale et la Maintenance (voir
  « État des composants » plus bas), puis Commandes (les dernières commandes calculées), Variables (tout ce que le jeu donne) et Réglages (langue, mises à jour, adresse du jeu,
  composants améliorés, journal complet, format des commandes). Le point vert ou orange à droite
  d'un nom : l'élément est en AUTO ou en ESSAI ; un triangle : il a une alerte. Le point de la Maintenance
  suit l'usure : vert, tout va bien ; orange, un entretien est à prévoir ; rouge, il ne peut plus attendre. Fenêtre étroite
  (moins de 1 120 px) : le menu ne garde que ses pictogrammes, le nom s'affiche au survol.
- **Vue d'ensemble** : production et demande (0 tant que la ville n'attend pas de courant) avec leur courbe
  des 10 dernières minutes (valeurs au survol), quatre cadrans (cœur, barres, pressuriseur, vide du condenseur), les alertes, et une carte
  par élément avec ses trois mesures les plus utiles. Un clic sur une carte ou une alerte ouvre la
  page de l'élément.
- **Page d'un élément** : ses alertes, ses mesures détaillées, ce que fait le pilote, et ses réglages ;
  « Réglages avancés » donne les gains des PID et les seuils fins. Ils sont grisés : ces valeurs sont déjà
  réglées pour le jeu, et mieux vaut ne pas y toucher. Pour les changer quand même, coche « Modifier ces
  réglages » en haut de la liste ; chaque page a sa case, décochée à chaque lancement du pilote. Tout est
  enregistré dans `data/reglages_pilote.json` (sauf les modes). Dans la suite de ce guide, « la carte » d'un élément
  veut dire cette page.
- **Un interrupteur à trois positions par élément**, sur sa carte et sur sa page, indépendants les
  uns des autres :
  - **OFF** : le pilote est coupé pour cet élément, tu gardes la main et il n'envoie rien. Tout
    repart sur OFF à chaque lancement.
  - **ESSAI** : le pilote calcule comme en AUTO et note ce qu'il ferait dans la page « Commandes »,
    sans rien envoyer au jeu. Pratique pour le regarder faire dans ta vraie partie.
  - **AUTO** : le pilote régule et envoie ses commandes.
- Passer d'ESSAI à AUTO se fait sans à-coup : le pilote repart des valeurs actuelles du jeu.
- **Tout sur OFF** (ou la touche Échap), en haut à droite de toutes les pages, coupe le pilote
  partout d'un coup.
- **Couleurs** : ivoire et champagne, tout est normal ; orange, à surveiller ; rouge, à traiter tout
  de suite. Vert, orange et gris servent aussi aux modes AUTO, ESSAI et OFF.
- **Ordre des éléments** : cœur, production, GV, condenseur, poste électrique (transformateurs et
  bancs de résistances), bore, pompes primaires, puis **pressuriseur et sécurités (SCRAM) toujours en
  dernier**. Les cartes se rangent sur une à trois colonnes selon la largeur de la fenêtre.
- **Écran qui ne saute pas** : sur la vue d'ensemble, chaque zone a une taille fixe qui ne dépend que
  de la fenêtre, et les alertes défilent dans leur cadre. Sur la page d'un élément, quand une valeur
  raccourcit (texte qui repasse de deux lignes à une, mesure ou alerte qui disparaît), sa place est
  gardée 10 s avant de se libérer ; quand elle s'allonge, la place suit tout de suite. Un clic, une
  touche ou une fenêtre redimensionnée resserrent tout aussitôt.

### Langue

Le pilote démarre en anglais. Pour le passer en français, ouvre **« Settings »** dans le menu : la carte
**« Language »** est en haut de la page, et les textes changent tout de suite. Le choix est gardé dans
`data/reglages_pilote.json`.

Il y a 15 langues : anglais, français, allemand, espagnol, portugais (Brésil), italien, néerlandais,
polonais, tchèque, turc, russe, ukrainien, chinois (simplifié), japonais et coréen. À part le français,
elles n'ont pas encore été relues par des joueurs : si une phrase est fausse ou sonne mal, le lien de la
carte « Langue » permet de la signaler. Le russe, l'ukrainien, le chinois, le japonais et le coréen
s'écrivent avec les polices de Windows : une langue dont la police manque sur le PC ne peut pas être
choisie.

Les journaux (`data/journaux/`, `coeur.csv`, `commandes.csv`) restent en français quelle que soit la
langue, pour comparer les parties d'un joueur à l'autre.

### Ce que le pilote peut gérer pour toi

| Élément | En AUTO |
|---|---|
| Cœur (barres) | Conduit les barres (`RODS_ALL_POS_ORDERED`) comme dans une vraie centrale : **démarrage** et **mise à l'arrêt** sur tes ordres (boutons sur la carte, voir plus bas), et **en production** un PID tient la température visée (350 °C par défaut) pendant que les turbines tirent la vapeur. Les régulateurs demandent une **chaleur** (`CORE_FACTOR`), que le **modèle du cœur** traduit en position des barres (voir « Modèle du cœur » plus bas) : le bore, le xénon et l'iode sont pris en compte tout seuls. Contre le « claquement » et le yo-yo : pas de mouvement plus petit que 0,1 % (moins à faible puissance), pas de correction tant que la température tenue est à moins de 0,3 °C de la consigne, 3 s au moins entre deux mouvements (sauf pour enfoncer franchement), le double du plus petit mouvement pour changer de sens. Quand la température est tenue (à moins de 1,5 °C de la consigne), les barres font peu de mouvements francs (environ 0,4 %) au lieu de beaucoup de petits, et attendent de voir l'effet du précédent : en vitesse accélérée, le jeu montre la nouvelle chaleur avant la nouvelle position des barres. Une température trop haute pendant une seule lecture est ignorée. Contre les pics de puissance (qui font produire du xénon) : la chaleur demandée ne monte pas de plus de 0,25 par seconde, ni de plus de 60 % du seuil du jeu en un mouvement (seuil +0,5 par cycle en difficulté Normale, +0,2 au-delà). Les barres ne descendent jamais plus bas qu'un peu avant la position d'allumage (plus bas, elles n'ont plus d'effet). |
| Bore | Suit la phase de la centrale (voir plus bas), comme dans une vraie centrale : **à l'arrêt**, il prépare par injection continue la dose de bore avec laquelle le cœur tiendra le plus longtemps ; **au démarrage**, il dilue par petits à-coups tant que les barres sont hautes (insertion < 20 %) et que le cœur ne chauffe pas, et s'arrête dès qu'il chauffe ; **en puissance**, il amène le bore au meilleur niveau par petites doses (voir « Tenir le plus longtemps au xénon » plus bas) ; si tu décoches ce réglage, ou en difficulté Avancée, la dose à l'arrêt est fixe (700 ppm par défaut) et le bore garde les barres dans la plage idéale (insertion 30-40 %) : petites injections si elles sont trop enfoncées (> 60 %), sans attendre que le cœur soit stable (sauf s'il refroidit déjà vite), petites dilutions si elles sont trop sorties (< 20 %) mais seulement quand le cœur est stable depuis 1 min, ce qui compense le xénon au fil des heures ; **borication d'urgence**, dans toutes les phases sauf l'arrêt : injection continue dès que le cœur dépasse l'alarme (390 °C) sans redescendre, ou que les barres sont au plus bas et que le cœur chauffe encore (plus de 5 °C au-dessus de la consigne, ou chauffe deux fois trop vite), jusqu'au retour à la normale ; **en baisse de puissance**, il ne fait rien, puis remet la dose (reborication) une fois les barres enfoncées à fond. |
| GV | Pilote l'alimentation de chaque générateur de vapeur par sa pompe secondaire (`COOLANT_SEC_CIRCULATION_PUMP_x_ORDERED_SPEED`), comme dans un vrai REP (voir « Générateurs de vapeur » plus bas) : niveau visé selon la phase, régulation à trois éléments (vapeur sortante, eau entrante, niveau), sauvegardes niveau bas / haut, évents et purge. |
| Production | Conduit les turbines comme dans une vraie centrale (voir « Turbines et production » plus bas) : vapeur admise seulement si le condenseur a son vide, **montée en vitesse** jusqu'à 3 060 tr/min, puis **c'est toi qui couples** l'alternateur (synchroscope + disjoncteur) ; ensuite les vannes MSCV suivent la demande du réseau (+2 % de marge) en rampe, au cran de 1 % le plus juste **au-dessus de la demande**, le contournement tient la pression des GV en laissant d'avance sa place à l'admission, et à l'arrêt la charge baisse avant que tu découples. Survitesse surveillée. |
| Condenseur | Suit la phase, comme dans une vraie centrale (voir « Condenseur » plus bas) : appoint d'eau qui suit le remplissage des GV, pompe de circulation avant la pompe à vide, vide fait **avant** que la vapeur arrive puis tenu en économie, éjecteurs de vapeur, vidange du réservoir de rétention. |
| Transformateur & bancs de résistances | Garde l'interrupteur principal des bancs et celui de chaque banc en marche, et **réarme** (coupe puis remet) un banc resté débranché alors que son interrupteur est sur marche. Affiche la capacité max et actuelle des résistances, ce qu'elles absorbent, chaque banc, les disjoncteurs et la charge estimée des transformateurs (voir « Transformateur et bancs de résistances » plus bas). |

### Autres éléments

| Élément | En AUTO |
|---|---|
| Sécurités | Alarme à 390 °C. Enfonce les barres par paliers si le cœur dépasse 400 °C, monte trop vite, ou si le jeu affiche une alarme de température du cœur ou du combustible (celles des autres équipements ne comptent pas). **SCRAM automatique à 420 °C** (option cochée par défaut, décochable sur la carte du cœur). Pompe GV à fond si un GV se vide. Vanne de décharge du pressuriseur en surpression. Prévient quand la centrale n'a plus ni turbine ni alimentation externe. Si « Sécurités » est sur OFF, le pilote n'appuie jamais sur le SCRAM : une alerte rouge te demande de le faire. |
| Pressuriseur | Le jeu tient déjà la pression avec son thermostat. En plus, en surpression : vanne de refroidissement puis vanne de purge, refermées ensuite. |
| Pompes primaires | En production, règle la vitesse de chaque pompe sur la vapeur que prend sa turbine (« Vitesse automatique », cochée par défaut). Le reste du temps, ou case décochée, amène les pompes à la vitesse voulue (50 %), en rampe douce. |

Les **alertes** (alarmes du jeu, cœur chaud, vide faible, niveaux, pompes à sec…) s'affichent
toujours, même sur OFF.

### La phase de la centrale

Affichée en premier en haut de la fenêtre, déduite des mesures (même quand tout est sur OFF) :

| Phase | Quand |
|---|---|
| Arrêt | barres enfoncées à fond |
| Démarrage | barres qui sortent, cœur pas encore à sa température (consigne − 20 °C) |
| Puissance | cœur à sa température ; « stable » au bout d'1 min |
| Baisse / mise à l'arrêt | on vient de la puissance et le cœur est retombé 30 °C sous la température qu'il devait avoir, barres pas encore à fond. Monter la température cible n'en est pas une : le cœur reste en puissance pendant qu'il chauffe, et les turbines gardent leur charge |
| Maintenance, puis Remise en service | toute la centrale est en maintenance : l'étape en cours s'affiche à la place de la demande. Sortir les barres pour les changer ne compte pas comme un démarrage |

Les seuils se règlent dans « Réglages avancés » de la carte du bore (partie « Phases »). Le bore,
le cœur, les GV et le condenseur s'en servent ; les autres éléments suivront, chacun dans son propre bloc.

### Démarrage et arrêt du cœur

Comme dans un vrai REP, c'est **toi** qui décides de démarrer ou d'arrêter : le pilote déroule
ensuite la procédure. La carte du cœur affiche le programme en cours et un bouton.

| Programme | Ce que fait le pilote |
|---|---|
| Arrêt | Rien : les barres restent enfoncées. Bouton **« ▶ Démarrer le réacteur »**. |
| Démarrage et production | 1. **Vérifications** (ordre du jeu) : au moins une pompe primaire en marche ; pour chaque circuit en service, pompe secondaire allumée et GV rempli à 60 % ; pompe de circulation du condenseur en marche ; dose de bore prête si le bore est en AUTO. 2. **Approche de la criticité** : sortie **rapide** jusqu'un peu avant la position d'allumage prévue par le modèle (0,8 % avant, le double tant que le modèle n'a rien appris), puis approche **fine** (0,05 % par seconde) en surveillant `CORE_FACTOR` ; sans `CORE_FACTOR`, paliers de 1 % avec 20 s d'observation comme avant ; si les barres arrivent au maximum sans que le cœur chauffe, le bore (en AUTO) dilue. 3. **Montée en température** : dès que le cœur s'allume, les barres tiennent une **vitesse de chauffe** (0,25 °C/s ≈ 120 °C par heure de jeu, réglable), en ralentissant à l'approche de la cible. 4. **Maintien** (dès la phase « puissance », cible − 20 °C, pour suivre les turbines qui prennent la vapeur) : PID sur la température ; la puissance suit ce que les turbines prélèvent ; à faible puissance (cœur chaud sans turbines), le cœur reste allumé au minimum tant qu'il ne dépasse pas sa cible de 4 °C. Bouton **« ⏹ Mettre à l'arrêt »**. |
| Mise à l'arrêt | 1. **Découplage** : les barres tiennent la température pendant que les turbines baissent leur charge, et la carte te dit ce que toi seul peux faire (demander l'arrêt de maintenance à la ville, vérifier l'alimentation externe, ouvrir les disjoncteurs). 2. **Insertion de toutes les barres**, d'un coup, dès que la dernière turbine est découplée. Bouton **« ▶ Annuler et reprendre la production »** ; sur la page du cœur, **« Enfoncer les barres sans attendre »** passe l'étape 1. |
| Refroidissement | Barres enfoncées : pompes primaires, circulation du condenseur et contournement **à 100 %** (une pompe plus forte que sa tuyauterie : à la vitesse qui la remplit), GV gardés à leur niveau, jusqu'à ce que le jeu dise le cœur froid (`CORE_TEMP_RESIDUAL`, 55 °C). Si le cœur reste allumé barres à fond, le bore finit l'arrêt (voir plus bas). Tout revient ensuite à sa vitesse normale et le programme repasse à « Arrêt ». Le bore remet la dose d'arrêt. Bouton **« ▶ Démarrer le réacteur »** pour repartir avant la fin ; sur la page du cœur, **« Arrêter de refroidir »** garde le cœur chaud. |

**Pourquoi cet ordre.** Il suit l'arrêt automatique du jeu lui-même :

- **Les pompes d'abord assurées, les barres ensuite.** Les pompes vivent du courant d'une turbine ou de
  l'**alimentation externe** (interrupteur du panneau de l'alimentation interne, que l'API ne commande pas).
  Si tu découples la dernière turbine sans elle, les pompes primaires s'effondrent alors que le cœur est
  allumé (vu dans la partie de référence : de 53 à 3 % en quelques secondes). La **dernière turbine
  découplée garde donc sa vitesse** et alimente la centrale tant que son GV est au-dessus de 33 bar, le temps
  d'enfoncer les barres ; dès que l'alimentation externe donne du courant, elle s'arrête et laisse sa vapeur au
  contournement. Si la centrale n'a plus ni turbine ni alimentation externe, les Sécurités le disent.
- **Pas de baisse lente avant les barres.** Refroidir vite n'abîme rien dans le jeu ; un cœur qu'on laisse
  allumé continue seulement de chauffer.
- **Ce que gagne le refroidissement à fond.** En difficulté normale, un cœur éteint perd surtout sa chaleur
  tout seul, mais les GV, vite plus chauds que lui, la lui rendent. Le contournement et la circulation du
  condenseur évacuent cette chaleur ; la vitesse des pompes primaires y change peu. En difficulté avancée, le
  cœur ne perd presque rien tout seul : ce sont les pompes qui le refroidissent. Sur le faux jeu réglé sur la
  partie de référence (difficulté normale), le cœur est froid 7 min après les barres au lieu de 10 avec un
  circuit, 12 au lieu de 19 avec trois.

**Quand le cœur reste allumé barres à fond.** Des barres usées n'absorbent plus toute la chaleur d'une cellule
neuve : le cœur chauffe encore un peu et ne passe pas sous 55 °C. Le pilote le voit à `CORE_FACTOR`, qui ne tombe
pas à zéro. C'est alors une étape de plus de l'arrêt : il te prévient et ajoute du bore, 40 ppm à la fois, juste
assez pour que le cœur devienne froid et le reste (le bore calme la chaleur, mais ne l'éteint pas tout à fait). S'il
se réchauffe plus tard, quand le xénon s'en va, il en remet un peu. Pour l'éteindre vraiment : cœur en mode
SHUTDOWN, remonte la cellule (le jeu ne le permet que sous 60 °C) et change ses barres. D'ici là, garde une pompe
primaire en marche : le jeu refuse les réparations tant que le cœur est allumé. Tes réglages restent respectés : si
le bore n'est pas en AUTO, si la dose à l'arrêt est décochée ou si le bore maximal est trop bas, l'alerte dit quoi
changer et combien de ppm il faut. Sans ordre d'arrêt, le pilote prévient seulement. En difficulté avancée, où le cœur
ne perd presque rien tout seul, le bore peut ne pas suffire : l'alerte le dit.

**Ce que montre l'écran pendant un arrêt.** En haut de la fenêtre, sur toutes les pages, « Mise à l'arrêt » et ce
qu'elle attend. Quand il ne manque plus que toi, « à toi : ouvre le disjoncteur, turbine n » s'y affiche en orange, et
la même demande passe en tête des alertes. C'est bien le **disjoncteur de la turbine** qu'il faut ouvrir : couper la
ligne vers la ville ou un transformateur affiche « Déconnecté du réseau » dans le jeu, mais la turbine reste couplée et
les barres attendent. Tant que la ville attend encore du courant, l'écran dit « Demande non suivie » ; ensuite, sa
demande passe à 0.

**Demande à 0 tant que la ville n'attend rien.** Le jeu annonce toujours la demande habituelle (`POWER_DEMAND_MW`), même
quand tu n'as pas encore demandé le démarrage à la ville, après un arrêt accordé, ou pendant une coupure de son réseau.
Le pilote sait si elle attend du courant grâce au seuil de dérivation des bancs de résistances
(`RES_DIVERT_SURPLUS_FROM_MW`) : 0 quand elle n'attend rien, la demande sinon. L'écran affiche alors « Demande 0 MW »,
et la vraie demande revient à l'heure annoncée par la ville, même si aucune turbine n'est encore couplée.

- **Turbine prête trop tôt** : la carte te dit de demander d'abord le démarrage à la ville. Si tu la couples quand même,
  elle reste à sa charge minimale, car tout ce qu'elle produit part aux bancs de résistances. Elle monte dès que la ville
  attend du courant.
- **Dérivation des bancs réglée à la main** : ce seuil ne dit plus rien de la ville, et la demande du jeu reste affichée et
  suivie.

Le refroidissement forcé se décoche dans « Réglages avancés » (un cœur encore chaud redémarre plus vite).
Le même bouton existe après un SCRAM : **« Refroidir le cœur »** sur la page du cœur. Le pilote ne le fait
jamais de lui-même. À la fin, le chauffage du pressuriseur, les pompes et l'alimentation restent à toi.

- En prenant la main, le pilote garde l'état trouvé : barres enfoncées → « Arrêt » (il ne
  démarre rien seul) ; réacteur chaud → « Production ».
- Si tu sors toi-même les barres alors qu'il est à l'arrêt, il considère que c'est un démarrage
  et prend la suite (approche par paliers puis chauffe limitée).
- Après un **SCRAM** (ou des barres enfoncées sans son ordre), il passe à « Arrêt », te prévient
  et **ne redémarre jamais tout seul**.
- Un ordre donné pendant que le cœur est sur OFF est oublié. En ESSAI, la procédure est calculée
  et notée dans le journal, rien n'est envoyé.
- Réglages : profil de fonctionnement et profil de démarrage sur la carte ; vitesses de chaque profil, températures d'alarme, écarts tolérés, refroidissement une fois
  les barres enfoncées, correction de la vitesse de chauffe et de la température (PID), exigence des pompes primaires, exigence
  des GV remplis et de la circulation du condenseur, modèle du cœur dans « Réglages avancés ».

#### Profils de démarrage

Sur la carte du cœur, **Profil de démarrage** : **Lent**, **Moyen** ou **Rapide** (enregistré avec
les réglages ; Lent par défaut). Le profil se change à tout moment, même pendant une montée.

| Profil | Approche fine | Vitesse de chauffe | Dilution au démarrage | 20 → 350 °C (simulateur, de l'ordre « Démarrer » à la cible) |
|---|---|---|---|---|
| Lent | 0,05 %/s | 0,25 °C/s | à-coup toutes les 60 s | ≈ 23 min |
| Moyen | 0,10 %/s | 0,50 °C/s | attente 45 s | ≈ 12 min |
| Rapide | 0,15 %/s | 0,75 °C/s | attente 30 s | ≈ 8,5 min |

- Ces valeurs se modifient profil par profil dans « Réglages avancés » (tableau « Profils de chauffe ») :
  en changer un ne change pas les autres.
- La chauffe de Moyen et de Rapide est plafonnée à 40 % du seuil de l'insertion de sécurité (0,8 °C/s
  pour 2 °C/s), ou à la vitesse de Lent si tu l'as réglée plus haut.
- Ce qui **ne change pas**, exprès : la limite de hausse de la chaleur demandée (pas de pic de
  puissance, donc pas de surplus d'iode puis de xénon), les seuils de sécurité, la dose de bore à
  l'arrêt (le bore ne déplace pas la position d'allumage, il change seulement la chaleur par % de
  barres) et toute la conduite une fois en puissance (maintien, bore dans sa plage, mise à l'arrêt).

### État des composants

La page **« Maintenance »** du menu montre chaque composant de la centrale : son usure, son intégrité, et à droite ce
qu'il faut en faire, pourquoi, combien de temps il reste, ce que le jeu signale sur lui, et ce qui manque encore pour
que le jeu accepte sa réparation. Le chiffre change de couleur aux seuils marqués sur sa barre :

| Composant | Orange : à prévoir | Rouge : sans attendre | Au-dessus du seuil rouge, dans le jeu |
|---|---|---|---|
| Pompes primaires, pompe de circulation | 50 % d'usure | 70 % | une panne peut les arrêter à tout moment |
| Chauffage du pressuriseur | 50 % | 70 % | il s'abîme en continu : détruit en ≈ 167 h de jeu |
| Pompe à vide | 30 % | 50 % | elle s'abîme en continu : détruite en ≈ 83 h de jeu |
| Éjecteurs | 30 % | 50 % | ils s'abîment en continu : détruits en ≈ 17 h de jeu |
| Colonne d'ions | 80 % | 95 % | sa résine est pleine, le bore n'est plus filtré |
| Barres de contrôle | 2,4 % | 3,8 % | à fond, elles n'éteignent plus une cellule neuve |
| Tous les autres | 50 % | 90 % | l'usure abîme leur intégrité |
| Intégrité (tous) | sous 90 % | sous 50 % | fuites, moins de débit ou de puissance |
| Intégrité du cœur | sous 98 % | sous 95 % | il laisse sortir sa radioactivité |

- **Ce sont des conseils** : le pilote dit s'il faut arrêter toute la centrale, un seul circuit, ou rien du tout, et
  affiche une alerte pour chaque composant en rouge. Il n'arrête jamais la centrale de lui-même pour une usure.
- **L'usure date de la dernière analyse** : le jeu ne la mesure que pendant une « analyse de maintenance préventive »,
  que tu demandes à l'AO. Entre deux analyses, les chiffres ne bougent pas. La page dit de quand ils datent, et le signale en
  orange au bout d'un jour de jeu.
- **Le temps restant** (« ≈ 8 h de jeu avant 50 % d'usure ») est mesuré d'une analyse à l'autre : il apparaît à partir de
  la deuxième que le pilote connaît.
- **Barres de contrôle** : le jeu ne donne leur usure nulle part, le pilote la lit dans la sauvegarde de la partie en
  cours, sur ce PC. Elles perdent ≈ 0,6 % par jour de marche et ne se réparent pas : elles se changent. Le serveur web
  donne seulement le nombre de barres posées : quand tu les sors, le pilote oublie aussitôt les anciennes, et lit l'usure
  des nouvelles à la sauvegarde suivante (la tienne, ou l'automatique de minuit).
- **Filtre de la tablette** : si « seulement les dangers » est coché dans le rapport de maintenance du jeu, le pilote ne
  reçoit que les composants à réparer. La page le dit.
- **Titres du rapport** : le pilote reconnaît chaque partie du rapport du jeu à son titre, dans les sept langues du jeu,
  avant et après sa version 2.2.26.230 qui en a renommé. Si une mise à jour en renomme d'autres, la page donne les titres
  inconnus et marque leurs composants « état inconnu », jamais « rien à réparer ».
- Le jeu accepte l'entretien au-dessus de 10 % d'usure.

### Mode maintenance

Le jeu ne laisse réparer ou remplacer un composant que dans un état précis : cœur froid, pompe arrêtée,
vannes fermées… et la réparation échoue si cet état change en route. La page **« Maintenance »** du menu
amène la centrale dans cet état, l'y tient aussi longtemps que tu veux, puis remet en service ce que le
pilote a arrêté. Tu choisis **toute la centrale** ou **un seul circuit** ; un bouton de confirmation dit ce
qui va se passer, et les éléments concernés passent en AUTO.

| Étape | Toute la centrale | Un seul circuit |
|---|---|---|
| 1. Arrêt | Le cœur s'arrête et refroidit avec sa propre procédure (voir « Démarrage et arrêt du cœur ») ; **tu découples les turbines** une fois déchargées. Rien d'autre ne s'arrête avant que le cœur soit froid. | La turbine se décharge pendant que les autres prennent le relais, puis **tu ouvres son disjoncteur**. Le cœur reste allumé. |
| 2. Mise en sécurité | Cœur en mode SHUTDOWN, puis arrêt du vide et de l'appoint, du bore, des turbines, des pompes des GV, de la circulation, et **des pompes primaires en dernier** ; ensuite, vannes des GV fermées, bancs de résistances débranchés, puis **circuits vidés** (voir plus bas). | Admission fermée, pompe primaire ralentie doucement (0,5 % par seconde), pompe du GV arrêtée, GV isolé du cœur et du condenseur, vapeur restante envoyée au condenseur, puis sa turbine et son GV vidés. |
| 3. Prêt | « Prêt, tu peux réparer et remplacer », même si les circuits finissent de se vider. Le pilote garde tout à l'arrêt. | Pareil, pour ce circuit seulement. |
| 4. **Remettre en service** | Évents et vidanges refermés, vannes remises comme avant, **circuits remplis**, barres contrôlées enfoncées à fond, cœur en mode NOMINAL, bancs rebranchés, pompes des GV puis pompes primaires relancées, bore remis. Le cœur reste à l'arrêt : tu le démarres ensuite sur sa page. | Le GV se remplit, sa pompe primaire repart doucement, puis la turbine monte en vitesse et tu la couples. |

- **Durée** : sur le faux jeu réglé sur la partie de référence, toute la centrale est prête 17 minutes de jeu
  après la pleine puissance. **Annuler la maintenance** est possible tant que l'étape 2 n'a pas commencé.
- **Un circuit seul est refusé** si aucune autre turbine n'est couplée (la dernière donne le courant de la
  centrale), si aucun autre circuit ne refroidit le cœur, ou s'il n'est pas construit. La page dit pourquoi.
- **Chaque étape est affichée**, avec les gestes qui t'attendent (en orange, et en alerte sur toutes les pages).
  Un élément remis sur OFF n'est plus commandé : son étape te revient.
- **Vider les circuits** (option active par défaut, à décocher avant l'étape 2 si tu veux garder l'eau) : une fois tout
  arrêté, le pilote ouvre les évents des turbines, les vidanges des GV et du condenseur, l'évent du cœur, sa vidange
  (« RCV Valve ») et celle de son réservoir de stockage (CST). Il **referme chaque vanne dès que ce qu'elle vide est lu
  à 0** : l'eau du GV, du condenseur, du cœur ou du CST ; pour une turbine, sa vitesse à 0 et sa vapeur à 1 bar. Une
  vanne dont le circuit est déjà vide ne s'ouvre pas. Ce que ça implique :
  - **tu peux réparer sans attendre** : le jeu n'exige pas que l'eau soit partie. En vitesse ×1, tout vider prend environ
    45 minutes, surtout pour le cœur et le CST, que le jeu vide à 100 litres par seconde ;
  - le **cœur se vide en dernier**, quand son combustible ne chauffe plus : 30 minutes de jeu après son extinction, 2 h en
    difficulté avancée, ou tout de suite si le combustible est remonté. Juste après son lancement, le pilote ne sait pas
    depuis quand le cœur est éteint : il compte à partir de là ;
  - l'eau du cœur passe par le CST, qui se vide après lui. Décoche « Vider aussi la réserve d'eau du cœur (CST) » pour la
    garder : le retour est plus rapide d'une dizaine de minutes en vitesse ×1.
- **Remettre en service** remplit ce qui a été vidé, dans cet ordre :
  1. vannes de vidange refermées ;
  2. CST rempli depuis le réservoir extérieur par la pompe de charge interne : vanne M03 ouverte, M01 et M02 fermées, puis
     remises comme avant. Si le réservoir extérieur n'a pas assez d'eau, sa propre pompe le remplit aussi ;
  3. cœur rempli depuis le CST **jusqu'à environ 2300 sur le cadran « Cuve du cœur »** du jeu (110 350 L), pour laisser la
     place à l'acide borique, et condenseur par son appoint en même temps ;
  4. combustible redescendu, s'il avait été remonté : **les barres descendent dès le début, le pilote contrôle qu'elles sont
     enfoncées à fond, et aucune cellule ne descend avant** ;
  5. pompes des GV puis pompes primaires relancées ;
  6. **« Tu peux redémarrer le cœur »** (environ 25 minutes en vitesse ×1, 15 si le CST a été gardé) : les automatismes
     remplissent les GV, remettent le bore parti avec l'eau du cœur, et le CST finit de se remplir ;
  7. **cuve du cœur ramenée entre 2300 et 2350 sur le cadran du jeu**, que les circuits aient été vidés ou non. Trop haute
     (le jeu la remplit à 2428 en la réparant), le pilote ouvre la vanne « RCV Valve » : le trop-plein part dans le CST, à
     100 litres par seconde. Si le CST est plein, il ouvre aussi sa vidange. Trop basse (les pompes primaires remplissent
     leur circuit), la pompe du cœur en rajoute, tant que tu n'as pas redémarré le cœur. Il attend chaque fois que le niveau
     soit stable, et ne vide plus rien une fois le cœur au-dessus de 130 °C.

  Pendant ce temps, il **remplit la piscine du cœur**, si elle a été vidée pour ouvrir les trappes. Referme d'abord toutes ses
  trappes et ses portes : le jeu ne laisse pas tourner sa pompe sinon. Une piscine vide prend environ 6 minutes en vitesse
  ×1, et l'eau vient de sa propre réserve (150 000 L), pas du CST. Le pilote
  la sait pleine quand sa réserve ne baisse plus, et arrête alors la pompe. Il la remplit entièrement, car en cas de
  surchauffe un cœur s'abîme deux fois plus vite sous une piscine vide.

  **Chaque pompe attend que la cuve où elle puise ait assez d'eau**, au lieu de s'arrêter et de repartir : celle du cœur
  démarre une fois que le CST contient tout ce qu'il manque au cœur. L'étape affiche alors le volume atteint et le volume
  nécessaire. Une pompe qui tourne à sec, ou vers une cuve pleine, s'use dans le jeu.

  **La pompe du cœur verse encore plusieurs secondes une fois coupée** (2 400 L en vitesse ×1, environ 1 500 L en ×4) : le
  pilote la coupe d'avance. Pendant que tu dors, le jeu va trop vite pour l'arrêter à temps : elle attend ton réveil. Si tu
  t'endors alors qu'elle tourne déjà, le pilote la coupe, le cœur dépasse 2350 et le trop-plein part à ton réveil. La pompe
  de la piscine attend aussi ton réveil : elle tournerait à vide, la piscine une fois pleine. Celle du condenseur attend
  30 s de plus, et si tu t'es endormi pendant qu'elle tournait, le pilote évacue le trop-plein par la purge.

  Le pilote te dit quoi faire s'il ne peut pas remplir une cuve lui-même : CST ou réservoir extérieur qui ne monte pas,
  pompe de charge allumée qui ne tourne pas, condenseur vide alors que son élément est sur OFF, plus d'acide borique pour
  remettre le bore, trappe restée ouverte ou réserve de la piscine presque vide. Fermer le pilote arrête les pompes de
  remplissage qu'il avait lancées.
- **Cinq autres options**, désactivées par défaut car le jeu ne les exige pas : faire tomber la pression du
  circuit primaire, vider seulement les générateurs de vapeur (inutile avec l'option précédente), remonter le
  combustible, remonter les barres pour les changer, vider la piscine du cœur à 50 %. À choisir avant l'étape 2, sauf les trois
  dernières, possibles jusqu'à la remise en service. Vider les générateurs de vapeur sert aussi pour un seul circuit, les autres pour toute la centrale.
- **Changer une cellule** : coche « Remonter le combustible » et **« Vider la piscine du cœur à 50 % »**. La cellule remonte
  même piscine pleine, mais le jeu n'ouvre sa trappe que piscine à moitié vide. Le pilote renvoie l'eau dans la réserve de la
  piscine et coupe la pompe un peu sous 50 % (environ 3 minutes et demie en vitesse ×1), pendant que le reste s'arrête. Tu
  ouvres ensuite la trappe et tu changes la cellule avec le pont roulant. Si le jeu remplit la piscine en réparant le cœur, il
  la vide de nouveau. Sans cette option, la piscine reste pleine. Si tu dors, la pompe attend ton réveil.
- **Changer les barres** : coche **« Remonter les barres pour les changer »**. Le pilote remonte d'abord tout le combustible,
  puis les barres à fond (environ 2 minutes en vitesse ×1). L'ordre compte : dans le jeu, une cellule restée dans le cœur se
  rallume dès que ses barres sortent, même en mode SHUTDOWN. Tu changes ensuite les barres avec le pont roulant ; le pilote ne
  leur envoie plus rien, car un moteur de barres en marche s'abîme si le pont roulant y travaille. Les barres neuves restent en haut :
  « Remettre en service » les descend, contrôle qu'elles sont enfoncées à fond, puis seulement redescend le combustible. Si un
  banc ne bouge pas, le pilote te demande de l'activer sur le panneau des barres et garde le combustible en haut.
- **Surveillance** : si le cœur se réchauffe pendant la maintenance, une alerte le dit. Si des barres sortent alors que leur
  cellule est dans le cœur, une alerte le dit et le pilote les renfonce (élément « Barres » sur AUTO). Les Sécurités ne sont pas suspendues.
- **Une mise à jour du pilote** pendant une maintenance ne l'interrompt pas. Si tu fermes le programme pendant
  une maintenance, la page reconnaît au retour une centrale restée arrêtée et propose de la remettre en service.

**Ce que le pilote ne peut pas faire**, parce que l'API du jeu ne le permet pas :

- lancer et payer une réparation ou un remplacement (sur la tablette du jeu) ;
- brancher l'**alimentation externe**, à faire avant l'arrêt : sans turbine, elle seule fait tourner les pompes ;
- demander à la ville un **arrêt de maintenance** (centre de communications). Sans cette demande, le jeu retire
  une licence après 12 h de jeu sans fournir d'énergie ; le pilote prévient à partir de 9 h ;
- ouvrir et refermer les disjoncteurs des turbines, et allumer une pompe dont l'interrupteur est coupé ;
- couper le chauffage et le thermostat du pressuriseur, débrancher un transformateur, arrêter un groupe diesel ;
- ouvrir les trappes et sortir le combustible avec le pont roulant.

### Modèle du cœur

D'après le code du jeu (lu en lecture seule) et un journal du 2026-12-17 : la chaleur du cœur
(`CORE_FACTOR`) vaut environ **pente × (1 − ppm/3500) × facteur xénon × facteur iode ×
(extraction − position d'allumage)**, et zéro en dessous de la position d'allumage. Dans la partie de référence, le
cœur s'allume à **96,46 % d'insertion quel que soit le bore** : le bore ne change que la force des
barres (0,73 de `CORE_FACTOR` par % à 705 ppm, 0,91 sans bore). En difficulté Normale
(`GAME_DIFFICULTY` 1) le xénon pèse 1,25 et l'iode 0,5.

Le pilote apprend en marche la position d'allumage et la pente (moyennes sur des mesures où les
barres sont immobiles), note chaque allumage (date, bore, xénon, iode, position) et garde tout
dans `data/modele_coeur.json`. Au démarrage suivant, la sortie rapide va directement près de la
bonne position. La carte du cœur affiche « Le cœur s'allume à », la sensibilité des barres et le
dernier allumage ; « Oublier le modèle appris » (réglages avancés) repart des valeurs du jeu.
Ces nombres sont ceux d'un cœur à une cellule neuve ; avec d'autres cellules, voir ci-dessous.

**Barres dans leur plage idéale** (niveau de bore choisi par le pilote décoché, ou difficulté Avancée ; ce paragraphe et le
suivant). Bore et barres travaillent ensemble : la carte du bore affiche le bore qu'il faudrait pour
ramener les barres au milieu de la plage idéale (calculé par le modèle). En puissance, les
à-coups de bore sont plus longs quand les barres sont loin de la plage (jusqu'à 6 fois), car dans
le jeu ramener des barres de 35 à 65 % de sortie demande des centaines de ppm. Pas d'injection à
faible puissance : le pilote calcule (modèle du cœur, sans xénon ni iode) le bore qu'il faudrait
pour ramener les barres au bord de la plage idéale (40 % d'insertion par défaut) ; s'il dépasse le
maximum réglé (3 000 ppm), il n'injecte pas et la carte l'explique (« il faudrait ≈ 3 260 ppm… »).
Ce critère se déduit de la chaleur que ta centrale demande au cœur, pas d'un seuil fixe : il marche
pareil avec une seule turbine non améliorée ou une centrale améliorée à fond, et il ne bascule pas
à mesure que le bore ou le xénon montent. Dès que la demande remonte assez, le bore reprend tout seul.

**Xénon en hausse** : le xénon fait sortir les barres tout seul. Tant qu'il monte (plus de 0,05 % de
sa valeur par minute, mesuré en marche), le pilote n'injecte pas de bore, à toute puissance : il
faudrait le retirer ensuite. Si les barres passent sous 20 % d'insertion, il dilue pour les ramener
dans la plage. La borication d'urgence (cœur trop chaud) n'attend jamais.

**Prévision du xénon** (carte du bore, même sur OFF, et carte « Bore et xénon » de la vue d'ensemble) : dès que la chaleur
du cœur est stable (1 min), le pilote calcule où va le xénon si la demande et le bore ne changent pas,
et refait le calcul toutes les 10 s.

- « Xénon prévu » : jusqu'où il monte et dans combien de temps, en heures de jeu et en temps réel à la
  vitesse actuelle du jeu. Après un arrêt : le maximum, puis la baisse.
- « Barres prévues » : la position la plus sortie à venir. Soit elles suffiront, soit elles passeront
  sous 20 % d'insertion (seuil de dilution), avec le délai et le bore à viser, soit filtrer n'y
  suffirait pas et il faudra baisser la température visée du cœur, ou prévoir un arrêt. Quand le pilote choisit le niveau de
  bore : le temps avant que les barres arrivent en bout de course, et le meilleur niveau de bore.
- « Prévision vérifiée » : la hausse prévue une heure de jeu plus tôt, comparée à la hausse mesurée.

Si la filtration est prévue dans moins de 24 h de jeu, une alerte l'annonce : le temps d'allumer
la pompe du filtre au bore et d'ouvrir à la main les vannes de la colonne à ions (salle chimie), ou de remettre la carte Bore sur AUTO. La
position réelle des barres déclenche la dilution, pas la prévision ; seul le niveau de bore choisi par le pilote s'appuie
sur elle.

Les lois de l'iode et du xénon viennent du code du jeu et des journaux de vraies parties (du 17 au 28/12). Sur celui du 22/12, à bore
constant, le calcul retrouve le xénon à 0,4 point près et les barres à 1 % près, jusqu'à 7 h de jeu
plus tard. À CORE_FACTOR ≈ 3,7 (réseau à 20 MW) et 2 447 ppm, il donne environ 57 % de xénon, presque
atteints après une trentaine d'heures de jeu, avec des barres vers 29 % d'insertion. Au-delà des
puissances vues dans ces journaux (CORE_FACTOR ≈ 5), la carte dit qu'elle ne sait pas prévoir, et le bore garde les barres dans leur plage idéale. À savoir : dans le jeu,
moins de bore donne plus de xénon ensuite, donc filtrer trop finit par faire ressortir les barres ; la
quantité proposée en tient compte (le bore ne descend jamais plus que nécessaire).

### Tenir le plus longtemps au xénon

Avec le temps, le xénon prend de la chaleur au cœur, le combustible s'use et les barres sortent pour compenser. Quand elles
arrivent en bout de course, le cœur refroidit. Deux réglages, cochés d'origine, retardent ce moment (difficulté Normale ou
plus facile ; en Avancée, le bore n'agit pas sur le xénon et rien ne change).

**Niveau de bore choisi par le pilote** (page du bore, « Réglages »). Le bore prend un peu de chaleur, mais il freine aussi la
production d'iode et de xénon, qui en prennent bien plus. Le pilote calcule, à partir de l'iode, du xénon, du combustible et
de la chaleur du moment, le niveau avec lequel les barres mettent le plus de temps à arriver en bout de course : souvent entre
1 500 et 1 900 ppm.

- **À l'arrêt**, il prépare cette dose avant l'allumage. Avec un cœur propre, elle est plus forte ; s'il reste du xénon, elle
  est limitée à ce que les barres peuvent compenser tout de suite.
- **En puissance**, il refait le calcul chaque minute et corrige par petites doses suivies d'une attente, seulement si le gain
  en vaut la peine (au moins 3 % et 2 h de jeu, 10 % pour revenir en arrière). Il attend si le cœur est trop froid ou pas stable.
- Les barres n'ont alors plus de plage idéale : elles vont où il faut, jusqu'au bout.

**Chaleur au plus juste** (page du cœur, « Réglages »). Le jeu garde la température du cœur immobile sur toute une plage de
chaleur : à 350 °C, `CORE_FACTOR` peut aller d'environ 3,4 à 3,9 sans qu'elle bouge. Or l'iode et le xénon ne dépendent que de
cette chaleur. Le pilote la baisse donc doucement jusqu'à ce que la température commence à céder (quelques dixièmes de degré),
remonte juste au-dessus et s'y tient ; il vérifie de temps en temps. Chaque vérification coûte un peu de température, qui ne
revient pas toute seule : dès que le cœur est à plus de 0,5 °C sous la consigne, le pilote l'y ramène en quelques grands
mouvements de barres, puis revient à la chaleur la plus basse. La température reste donc à environ 0,5 °C de la consigne,
jusqu'à 1 °C juste après un tel retour ; à plus de 1,5 °C en dessous, le régulateur habituel reprend.

Sur le faux jeu réglé comme la partie de l'auteur (cœur propre, 732 ppm, réseau faible), l'ancienne conduite perd la température
au bout de 3 jours et demi de jeu ; avec ces deux réglages, il reste 29 % d'insertion après 7 jours. C'est un calcul : la durée
réelle dépend de ta demande, de ta température et de ton combustible.

**Profil de fonctionnement** (page du cœur, « Réglages », Normal par défaut). Il dit ce que le pilote cherche en production :

| Profil | Température du cœur | Vapeur en réserve |
|---|---|---|
| **Éco** | la plus basse qui suffit aux turbines, de 320 °C à la température que tu règles | 10 % de contournement |
| **Normal** | celle que tu règles (350 °C), sans changer | 10 % de contournement, pompes primaires ralenties quand la demande est faible |
| **Puissance** | celle que tu règles, sans changer | 25 % de contournement, pompes primaires jamais sous leur vitesse réglée |

Dans les trois profils, la vitesse des pompes primaires ajuste ensuite la vapeur (voir « Vitesse automatique des pompes primaires »
plus bas). Cette case décochée, Normal et Puissance sont identiques.

Puissance ne chauffe pas plus : vers 361 °C (355 °C en difficulté avancée), la pression du cœur est telle que le jeu demande un
arrêt d'urgence. Le panneau « Niveau opérationnel » du jeu ne regarde que la température du cœur : Faible sous 324 °C, Normal
jusqu'à 385 °C, Excès au-dessus. C'est un affichage, sans effet trouvé dans le code du jeu ; à faible demande, Éco descend à
320 °C, donc en Faible. Ce minimum est dans les réglages avancés : 325 °C pour rester dans Normal.

**Normal ou Puissance ?** Le cœur est à la même température ; ce sont les pompes primaires qui changent. En Normal, elles vont
juste assez vite pour la turbine et 10 % de réserve : moins de vapeur au condenseur, moins d'usure. En Puissance, elles gardent
25 % de réserve et ne descendent jamais sous leur vitesse réglée : plus de vapeur d'avance quand la demande monte d'un coup, mais
elles s'usent plus vite. Sous les boutons, la page du cœur dit ce que fait le profil choisi ; survole un autre profil pour comparer.
Sur le faux jeu réglé comme la partie de l'auteur, une turbine :

| Production | Normal | Puissance |
|---|---|---|
| 30 MW | pompe à 25 %, contournement à 32 % | pompe à 50 %, contournement à 70 % |
| 140 MW | pompe à 25 %, contournement à 14 % | pompe à 50 %, contournement à 52 % |
| 370 MW | pompe à 50 %, contournement à 12 % | pompe à 60 %, contournement à 29 % |

Dans ces essais, la production monte aussi vite dans les deux profils : la réserve de Puissance est une marge, elle ne fait pas
gagner de temps tant que Normal suit.

**Profil Éco, en détail.** À 350 °C, un seul GV fait bien plus de vapeur qu'il n'en faut pour une faible demande : dans la partie
de l'auteur, pompe primaire à 50 %, le contournement en envoyait 70 % au condenseur pour 30 MW produits. La vapeur d'un GV suit
l'écart entre la température du cœur et celle de son eau (281 °C à 65 bar). Le pilote choisit donc la température la plus basse
qui suffit, par pas de 5 °C :

- le cœur démarre à la plus basse (320 °C) et n'en monte que si les turbines, une fois en charge, manquent de vapeur, ou si les GV
  n'ont pas la pression qu'il faut pour les lancer ;
- il compte la vapeur de chaque turbine pour la production visée, plus la réserve, qui sert tout de suite quand la demande monte ;
- il réchauffe le cœur dès que la moitié de cette réserve manque, ou si la pression d'un GV baisse ; il ne le refroidit
  qu'après 5 min de vapeur en trop (à vitesse normale), pour ne pas bouger les barres sans arrêt ;
- condenseur trop chaud ou qui perd son vide : plus de réserve, il reçoit le moins de vapeur possible ;
- pendant la Demande totale, le cœur va à la température que tu as réglée ; pendant ton sommeil, il ne descend pas.

La ligne « Température adaptée » de la carte dit ce que le pilote fait et pourquoi. Sur le faux jeu réglé comme cette partie, le
cœur descend à 320 °C pour 30 MW et le contournement passe de 70 % à 36 % avec la pompe tenue à 50 %, 15 % avec la vitesse
automatique ; à 300 MW il remonte à 335 °C, et la production monte aussi vite que si le cœur était resté à 350 °C. La température
se choisit pour des pompes primaires à leur vitesse réglée, pas à celle du moment : les deux réglages ne se courent pas après.

Avant, le cœur montait d'abord à la température réglée, puis redescendait. Dans la partie de l'auteur du 31 décembre (deux circuits),
à 350 °C, les GV sont montés à 80 bar, avant comme après le couplage, et le pilote a dû ouvrir leur évent 9 fois en 8 minutes ; à
320 °C, les mêmes 158 MW, et jusqu'à 241 MW, ont tenu à 65 bar.

**Vitesse automatique des pompes primaires** (page des pompes primaires, « Réglages », cochée par défaut). La vapeur d'un GV suit le
débit de sa pompe primaire (mesuré dans les journaux de l'auteur, de 250 à 750 L/min), et l'usure d'une pompe suit sa vitesse. En
production, pour chaque circuit dont la turbine est en charge, le pilote choisit la vitesse la plus basse qui donne la vapeur de la
turbine et la réserve du profil, par pas de 5 % (moins pour une grosse pompe) :

- il accélère après 5 s quand la vapeur manque, sans attendre le cœur ; il ne ralentit qu'après 5 min de vapeur en trop, doucement
  (0,1 % par seconde), pour que le cœur garde sa température avec peu de mouvements de barres ;
- il ne descend pas sous 300 L/min, ou 25 % pour une petite pompe, ni sous 10 % (réglages avancés ; 12 % en difficulté avancée) :
  le jeu demande un arrêt d'urgence si aucune pompe primaire n'atteint 7,5 % (10 % en difficulté avancée). Une pompe abîmée
  tourne moins vite que demandé : le pilote lui demande plus ;
- il ne dépasse pas ce que la tuyauterie laisse passer (tableau plus bas) ;
- il n'accélère pas si la pompe du GV est déjà à fond ou si le GV manque d'eau : plus de vapeur le viderait ;
- profil Puissance, Demande totale, ou cœur trop chaud de plus de 10 °C : jamais sous la vitesse que tu as réglée ;
- hors production, ou 30 s après le découplage d'une turbine : retour à la vitesse réglée, sans dépasser celle qui remplit la
  tuyauterie. Pendant ton sommeil, il ne ralentit pas.

**Pompes primaires améliorées.** Le pilote lit dans le jeu le débit de chaque pompe, améliorations comprises, et ce que passe la
tuyauterie de son circuit : 1 000 L/min, 1 200 avec un générateur de vapeur amélioré à fond. Au-delà, tourner plus vite n'apporte pas
de débit et use la pompe :

| Pompe primaire | Débit à fond | 1 000 L/min atteints à |
|---|---|---|
| Classe A, d'origine / améliorée à fond | 1 000 / 1 500 L/min | 100 % / 67 % |
| Classe B | 1 500 / 2 250 L/min | 67 % / 45 % |
| Classe C | 3 000 / 4 500 L/min | 34 % / 23 % |

Avec 50 % réglés, une pompe de 4 500 L/min tourne donc à 23 % au plus : même débit, moitié moins d'usure. La vitesse réglée reste la
tienne : baisse-la, le pilote suit. Pour qu'il l'applique telle quelle quelle que soit la pompe, décoche « Vitesse automatique ».

Les lignes « Vitesse automatique » de la carte disent ce que le pilote fait et pourquoi. Sur le faux jeu réglé comme la partie de
l'auteur, à 30 MW et 350 °C, la pompe passe de 50 à 25 % et le contournement de 70 à 33 %, le cœur restant à 1 °C près ; de 30 à
300 MW, la production monte aussi vite qu'avec la pompe à 50 %. Avec une pompe de 4 500 L/min, le contournement passe de 90 à 40 %.
Dans la partie de l'auteur, une pompe de 1 500 L/min est ainsi descendue à 20 % (300 L/min) et le contournement de 79 à 27 %.

Quand même le meilleur niveau de bore ne suffit plus, une alerte le dit un jour de jeu à l'avance : il faut prévoir un arrêt. Une
cellule neuve rend de la marge, et dans le code du jeu réparer le cœur (maintenance) remet l'iode et le xénon à zéro.

### Plusieurs cellules de combustible

Le cœur a 9 emplacements. Chacun reçoit une cellule de combustible et son propre banc de 8 barres. Le pilote lit
chaque cellule (combustible restant, température, position de ses barres) et calcule la chaleur de l'ensemble,
d'après le code du jeu :

- **plus il y a de cellules, plus les barres sont sensibles** : avec N cellules pareilles, le cœur s'allume à la même
  position, mais chaque % de barres change la chaleur N fois plus. Le pilote fait donc des pas N fois plus petits et
  s'approche plus doucement de l'allumage ;
- **une cellule usée s'allume plus tard**, barres plus sorties ;
- ce que le pilote a appris (l'effet d'une barre, la chaleur d'une cellule) vaut pour n'importe quel nombre de cellules :
  il n'a rien à réapprendre quand tu en ajoutes une ;
- **quand une cellule arrive ou s'en va en marche**, il recalcule la position des barres. S'il y a trop de chaleur, il
  les enfonce tout de suite pour garder la même ; la température peut baisser un moment. S'il en manque, il les sort
  doucement, comme d'habitude.

La page du cœur montre les 9 emplacements, rangés comme sur la carte de puissance du jeu (9 2 3, 8 1 4, 7 6 5).

Deux choses restent à ta charge, car l'API du jeu ne les permet pas :

- **installer les barres** d'une cellule avant de la descendre. Sans barres, elle chauffe à fond, même après un SCRAM,
  et seul le bore la freine : le pilote donne une alerte critique et refuse de démarrer le cœur. Une cellule encore
  remontée sans barres est signalée aussi ;
- **activer le banc de barres** de chaque cellule sur le panneau des barres. Un banc pas activé n'obéit pas au pilote : si
  ses barres ne suivent pas les autres, il le dit, et refuse de démarrer si elles sont plus sorties qu'elles.

À savoir : plus de cellules donnent plus de chaleur, mais la production reste limitée par les circuits, les turbines
et les alternateurs. Le pilote suit la demande de la même façon.

### Capacité de la centrale (tout s'adapte)

Au fil de la partie, la centrale grandit (circuits, turbines, améliorations) et la ville demande
plus. Le pilote **déduit la capacité de la centrale de ce que le jeu remonte**, à chaque lecture, et
y rapporte ses réglages : ils sont en **% de cette capacité**, pas en MW fixes. La même conduite
vaut pour une nouvelle partie à une turbine non améliorée et pour une centrale améliorée à fond.

- **Puissance installée** (ce que les turbines peuvent produire) :
  `POWER_MAX_THEORETICAL_PLANT_OUTPUT_MW`, somme des alternateurs installés : 400 MW par alternateur de
  base, plus s'il est amélioré. L'inventaire du jeu (`INVENTORY_HTML`) donne chaque alternateur.
  `POWER_MAX_THEORETICAL_FINAL_PLANT_OUTPUT_MW` donne la centrale complète (1 200 MW).
- **Transformateurs** (ce qui peut partir vers le réseau, une limite à part) : leur nombre et la
  capacité de **chacun**, améliorations comprises, lus dans l'inventaire du jeu, relu toutes les 30 s. Le
  jeu réduit la capacité d'un transformateur usé : son intégrité vient du rapport d'entretien. Un
  alternateur de 400 MW avec un seul transformateur de 150 MW ne doit pas envoyer plus de 150 MW au réseau.
- **Circuits** installés et en service, alternateurs **couplés**, **demande** de la ville, et
  **capacité d'un banc de résistances** mesurée (`RES_ABSORPTION_CAPACITY_MW` ÷ bancs branchés, une
  fois stable 5 s). La capacité de chaque banc posé vient aussi de l'inventaire.
- **Volumes des cuves** (GV, condenseur, réservoir de rétention) : lus dans `VALVE_PANEL_JSON`
  (`"Volume": [actuel, max]`). Les capacités des réglages ne servent plus qu'en secours.
- Ce qui en découle : rampe de charge en **% de l'alternateur par seconde** (0,5 %/s, soit 2 MW/s pour
  400 MW), montée de la Demande totale en **% des alternateurs couplés par seconde** (0,25 %/s), puis
  descente à 2 %/s ; seuils des crans d'admission, perte de charge (5 % de couple), décrochage,
  écart de production, consommation de la centrale, tous rapportés à l'alternateur ; anticipation du
  niveau des GV en **% de vapeur** (pleine à 25 %).
- Ligne **« Capacité »** sur la carte Production : puissance installée, circuits, alternateurs
  couplés et leur maximum, transformateurs et ce qu'ils peuvent porter. Si la demande dépasse 90 % de ce que les alternateurs couplés peuvent
  donner (30 s), une alerte dit quoi faire : coupler la turbine qui tourne, mettre en service un
  circuit, cocher la turbine sous « Turbines en service », ou, tout étant couplé, ajouter une turbine
  ou améliorer les alternateurs. La ligne « Charge minimale » propose de découpler une turbine quand la demande est
  trop basse pour plusieurs.
- **Restent réglés à la main** : aucune capacité. Les réglages « (secours) » ne servent que si le jeu ne
  donne pas son inventaire. Ce qui reste à toi : les températures et pressions de conduite (elles ne
  dépendent pas de la taille de la centrale), les seuils d'alerte et la vitesse des pompes primaires hors production.

### Circuits en service

Une partie commence avec **un seul circuit** (pompe primaire, GV, pompe secondaire, turbine) ; les
autres arrivent plus tard. Le pilote ne conduit que les circuits **en service**, c'est-à-dire ceux
où il voit, dans l'ordre : la pompe primaire allumée, la pompe secondaire allumée, la turbine qui
tourne, ou le GV sous pression (plus de 5 bar). Un circuit reste en service 30 s après que tout s'y
est arrêté, pour ne pas sauter sur un à-coup. Les autres circuits sont affichés « circuit pas en
service » et ne reçoivent **aucune commande** (ni GV, ni turbine), sauf 1 % à une pompe primaire trouvée à 0 % (voir
plus bas).

- **Les interrupteurs des pompes sont à toi.** Dans le jeu, l'API règle la vitesse des pompes
  primaires et secondaires mais ne peut pas les allumer : allume au panneau des pompes de
  circulation la pompe primaire **et** la pompe secondaire du circuit que tu utilises. Si une pompe
  d'un circuit en service est arrêtée, la carte dit pourquoi (interrupteur, pas de courant, en
  construction, maintenance, détruite, noyée), d'après le tableau des pompes du jeu.
- **Pompe primaire allumée mais à 0 %** (neuve ou remplacée, par exemple) : le jeu la dit arrêtée, comme si son
  interrupteur était coupé. Pompes primaires en AUTO, le pilote lui demande 1 % : si elle part, il l'amène à sa vitesse ;
  sinon il te demande de l'allumer. Pour garder une pompe arrêtée, coupe son interrupteur ou passe l'élément sur OFF.
- **Alarme « faible volume GV » sur un circuit pas utilisé** : le jeu la donne pour **tout** GV
  installé qui a moins de 750 L dès que le cœur est critique, même s'il ne sert pas. Le pilote
  l'explique en info ; pour qu'elle disparaisse, allume un moment la pompe secondaire de ce circuit
  (le pilote le remplit alors à 65 %).

### Générateurs de vapeur

D'après la procédure de démarrage et le superviseur du jeu (bande normale 60-70 %, 65 % visés,
danger sous 55 % et au-dessus de 75 %). L'eau des GV vient du condenseur par les **pompes
secondaires** : c'est elles que le pilote règle. Il ne touche jamais à `FREIGHT_PUMP_FEEDWATER`,
qui est la pompe de charge du **circuit primaire**.

| Phase | Niveau visé | Ce que fait le pilote |
|---|---|---|
| Arrêt | 65 % | Remplit (pompe limitée à 60 %) : le GV doit être à **60 % au moins avant que le réacteur démarre**. Ne touche pas aux évents. |
| Démarrage | 62 % | Un peu plus bas, car l'eau gonfle quand la vapeur part vers les turbines. Referme les évents. |
| Puissance | 65 % | Trois éléments : la pompe suit le débit de vapeur, le PID corrige le niveau. La pompe ne descend pas sous 5 % tant que de la vapeur sort. |
| Baisse | 67 % | Un peu plus haut, car l'eau se tasse quand la vapeur se coupe. |

- **Pompe secondaire arrêtée** dans un circuit en service : alerte (critique si le cœur est chaud
  et le GV sous 60 %), avec la raison, et le démarrage du réacteur attend. Le pilote prépare déjà
  la vitesse : dès que tu l'allumes, le GV se remplit.
- **Trois éléments** : le pilote apprend tout seul combien d'eau donne 1 % de pompe
  (`STEAM_GEN_x_INLET` / vitesse), puis règle la pompe pour faire entrer autant d'eau que de vapeur
  sort (`STEAM_GEN_x_OUTLET`). Le PID sur le niveau ne fait plus que corriger. À faible débit de
  vapeur (< 15 % de pompe), il revient au niveau seul, comme une vraie centrale à faible charge.
- **Sauvegardes** : sous 55 % (centrale chaude), la pompe monte progressivement jusqu'à 100 % ;
  au-dessus de 75 %, elle est réduite jusqu'à l'arrêt.
- **Évents** (`STEAM_GEN_x_VENT_SWITCH`) : refermés au démarrage et en puissance ; ouverts par le
  pilote seulement en surpression (au-delà de 80 bar), refermés sous 70 bar. Pression repère 60 bar.
- **Alerte « pression haute »** : au-delà de 80 bar en puissance (réglable). Le cadran du jeu est vert
  jusqu'à 72 bar environ et rouge à partir de 96, l'alarme du jeu sonne à 100 bar et le GV s'abîme
  au-delà de 105. Avant le 29/12, elle s'affichait dès 70 bar ; un ancien seuil enregistré est remplacé
  une fois par 80 bar.
- **Purge** (`VALVULA_DRAIN_EVA01..03`) : ouverte si le niveau dépasse 82 %, refermée sous 72 %.
- **Vannes du circuit** (`VALVULA_SALIDA_CONDENSADOR_0x` / `VALVULA_ENTRADA_CONDENSADOR_0x`,
  motorisées) : ouvertes si elles sont fermées, comme le fait le jeu (décochable).
- En ESSAI, rien n'est envoyé. En passant sur OFF, le pilote referme les évents et purges qu'il
  avait ouverts. Si un GV d'un circuit en service se vide alors que le cœur est chaud, les sécurités
  (en AUTO) mettent sa pompe à fond, même si les GV sont sur OFF.
- Les anciens réglages enregistrés des niveaux (45/50/55 %) et des limites (30/70 %) sont remplacés
  une fois par ces nouvelles valeurs.

### Condenseur

Dans l'ordre de la procédure de démarrage du jeu (lue dans son code) :

1. **Eau** : l'appoint (`FREIGHT_PUMP_CONDENSER_SWITCH`, marche/arrêt seulement) se met en marche
   sous 45 % et s'arrête au-dessus de 60 % ; alerte hors de 35-65 %, purge au-delà de 70 %. Les GV
   des circuits en service prennent leur eau dans le condenseur : le pilote compte l'eau qu'il leur
   manque encore et relance l'appoint plus tôt. **Quand tu dors dans le jeu**, tout va trop vite pour arrêter
   l'appoint à temps : coupé, il peut encore verser la moitié du condenseur. Le pilote le coupe donc dès que tu
   t'endors et ne le lance que 30 s après ton réveil. Si tu t'es endormi pendant qu'il tournait, le niveau peut dépasser
   65 %, jusqu'à 100 % : la purge évacue le trop-plein dès le réveil (de 85 à 62 % en 5 minutes environ, en vitesse ×1).
2. **Circulation** (eau de refroidissement) : mise en marche dès qu'un circuit est en service, à
   **33 % au moins** comme le jeu ; au-dessus, sa vitesse suit la température (40 °C visés).
   Le pilote lit la **capacité de la pompe** dans le jeu, améliorations comprises. La tuyauterie ne passe que
   60 000 L/min, le débit d'une pompe de classe A à fond : une pompe plus forte qui tourne plus vite s'use et consomme
   sans rien refroidir de plus. Donc, une fois le cœur en puissance et le vide fait :

   | Pompe | Débit à fond (L/min) | Vitesse min en production | Vitesse max |
   |---|---|---|---|
   | Classe A | 60 000 | 33 % | 100 % |
   | Classe A améliorée à fond | 90 000 | 22 % | 67 % |
   | Classe B | 90 000 | 22 % | 67 % |
   | Classe B améliorée à fond | 135 000 | 15 % | 45 % |
   | Classe C | 180 000 | 11 % | 34 % |
   | Classe C améliorée à fond | 270 000 | 10 % | 23 % |

   La vitesse min garde le débit d'une classe A à 33 % ; le pilote accélère si le condenseur chauffe. La vitesse max
   sert aussi à refroidir le cœur à l'arrêt. Une pompe abîmée tourne moins vite qu'on ne le lui demande : le pilote lui
   en demande plus. Les améliorations du refroidissement et de la condensation ne demandent aucun réglage : à ce débit,
   le condenseur est loin de leurs limites.
3. **Vide**. Dans le jeu, la pompe à vide **tire son eau du réservoir de rétention** (2 000 L) et ne
   fait le vide qu'en le vidant ; seuls les éjecteurs le remplissent, avec de la vapeur. C'est ce qui
   vidait ta rétention (alarme « réservoir de rétention faible » sous 25 %). Donc :
   - **pas de vapeur, pas de pompe à vide** : elle reste arrêtée tant que les GV n'ont pas de vapeur ;
   - dès qu'un GV en service a de la vapeur, la **SMSI** (`STEAM_EJECTOR_STARTUP_MOTIVE_VALVE`,
     vapeur des GV) s'ouvre à 100 % et remplit la rétention jusqu'à **45 %** ;
   - **la SMSI prend sa vapeur sur la ligne du contournement** des turbines (lu dans le code du
     jeu, et c'est ce que fait l'autopilote du jeu : GV tenus à 35-40 bar au contournement pendant
     ce remplissage, admission fermée). Contournement fermé, rien n'arrive à l'éjecteur
     (« vapeur motrice 0 ») et le vide ne se fait jamais : c'était la panne du 17/12 à 22h44, où les
     turbines en AUTO gardaient le contournement fermé en attendant un vide qui ne pouvait pas se
     faire. Désormais, tant que la SMSI est ouverte, **les turbines en AUTO ouvrent le contournement**
     au moins à 25 % pour une SMSI grande ouverte (au prorata sinon, réglage « Éjecteur SMSI :
     ouverture min du contournement »), même sans vide. Turbines sur OFF : la carte du condenseur te dit d'ouvrir le
     contournement si la vapeur motrice reste à 0 ;
   - la pompe à vide démarre alors en `STARTUP` jusqu'à **0,1 bar** (vide opérationnel du jeu), puis
     passe en `OPERATIONAL` ;
   - ensuite la rétention est tenue à **50 %** par la vapeur motrice, comme le régulateur du jeu :
     SMSI jusqu'à 50 %, **OMSI** (`STEAM_EJECTOR_OPERATIONAL_MOTIVE_VALVE`, vapeur des turbines) de
     15 à 30 % (60 % tant que le vide n'est pas fait). Quand les turbines tournent, l'OMSI passe en
     premier et la SMSI se referme. Le jeu ne prend que des % entiers : chaque vanne garde son cran
     tant que la demande ne s'en écarte pas d'au moins 0,8 %, avec 5 s au moins entre deux crans
     voisins (un grand écart passe tout de suite). Avant, l'OMSI battait entre 15 et 16 % à chaque
     lecture quand l'équilibre tombait entre les deux ;
   - la **vanne de retour** (`STEAM_EJECTOR_CONDENSER_RETURN_VALVE`) reste fermée : le jeu donne une
     alarme si elle est ouverte pendant que la pompe tourne ;
   - si la rétention tombe sous 20 % (plus de vapeur), la pompe à vide est arrêtée et repart à 45 %.

| Phase | Condenseur |
|---|---|
| Arrêt à froid, aucun circuit en service | Le pilote ne touche à rien (tu prépares la centrale). |
| Circuit en service, pas encore de vapeur | Circulation à 33 % quelle que soit la pompe, appoint ; pompe à vide arrêtée, SMSI fermée. |
| Vapeur dans les GV | SMSI à 100 % (contournement ouvert pour elle) → rétention à 45 % → pompe à vide `STARTUP` → 0,1 bar → `OPERATIONAL`. |
| Puissance | Vide tenu, rétention à 50 % par l'OMSI d'abord. Si le vide n'est pas encore fait, la carte le dit (« vide PAS ENCORE FAIT ») : la phase affichée est celle du cœur. |

- **« Prêt pour la vapeur »** = pompe de circulation en marche et vide établi (0,1 bar ; perdu
  au-dessus de 0,2 bar) : affiché sur la carte et sous le cadran « Vide du condenseur ». La carte du
  condenseur ne touche pas aux turbines ni au contournement (c'est la carte des turbines qui s'en
  charge), mais elle prévient (même sur OFF) si de la vapeur part au condenseur alors qu'il n'est
  pas prêt (vers une turbine, ou au contournement sans que la SMSI s'en serve pour faire le vide).
- **Vannes manuelles** du train de vide : aspiration du condenseur (`VALVULA_VACIO_CONDENSADOR`),
  aspiration de la pompe (`VALVULA_ENTRADA_BOMBA_VACIO`), casse-vide (`VALVULA_CON_VACIO_RELIEF`).
  Le pilote vérifie leur position et prévient, il ne les manœuvre jamais.
- En ESSAI, rien n'est envoyé. En passant sur OFF, le pilote referme la purge et la SMSI qu'il avait
  ouvertes ; l'OMSI reste telle quelle (elle tient le vide en production).
- Les anciens réglages enregistrés du vide (en % de vide), de la circulation minimale et de la
  rétention sont remplacés une fois par ces nouvelles valeurs.

### Turbines et production

Inspiré de la conduite réelle des turbines d'un REP, adapté au jeu. Chaque turbine suit ces étapes,
affichées sur la carte :

| Étape | Ce que fait le pilote |
|---|---|
| Arrêtée | Admission fermée (`MSCV_x_OPENING_ORDERED` à 0). Le **contournement** (`STEAM_TURBINE_x_BYPASS_ORDERED`) envoie la vapeur au condenseur pour tenir les GV sous 65 bar. |
| Montée en vitesse | Seulement **en puissance**, pour les circuits **en service**, condenseur **prêt** (circulation + vide établi à 0,1 bar) et GV à 50 bar au moins. Un PID règle l'admission (20 % au plus) pour suivre une rampe de 10 tr/min par seconde jusqu'à 3 060 tr/min, en ralentissant sur la fin pour ne pas dépasser. Le **couple** (`STEAM_TURBINE_x_TORQUE`) encadre l'admission : jamais refermée sous 4 % de couple (dans le jeu, sous ≈ 2 % une turbine ralentit d'un coup), rouverte si le couple passe sous 3 %, et pas plus de **15 % de couple** (réglage « Couple max » de la montée), car l'alternateur découplé produit déjà ≈ 400 MW × couple × vitesse / 3 060, qui ne vont que dans les **bancs de résistances**. Ce couple est aussi **bridé par la capacité des bancs** (voir plus bas) : avec de petits bancs, la turbine monte plus lentement mais sans les dépasser. La consigne de vitesse ne court jamais plus de 100 tr/min devant la turbine. Montée en 5 à 6 minutes environ à ×1 avec de grands bancs, plus longue avec de petits. |
| À la synchro | La turbine est tenue à 3 060 tr/min ± 10. La carte te dit **« à toi : coupler la turbine n »** : amène le point du synchroscope en haut, puis ferme son disjoncteur. Le pilote ne peut pas le faire : `GENERATOR_x_BREAKER` est en lecture seule. Si la turbine plafonne plus bas (vitesse max = 3 060 + le réglage du synchroscope), la carte te demande de régler sa vitesse au synchroscope. Si la ville n'attend pas encore de courant, la carte te dit de lui demander d'abord le démarrage. |
| Couplée | Le pilote le sait par le **disjoncteur** (`GENERATOR_x_BREAKER` : `True` = ouvert), jamais par les kW : dans le jeu, un alternateur découplé qui tourne affiche déjà des kW. La charge monte en rampe (0,5 % de l'alternateur par seconde, 2 MW/s pour 400 MW) jusqu'à la **demande de la ville + 2 % + la consommation de la centrale** (`POWER_FROM_TURBINE_KW` + `POWER_FROM_EXTERNAL_KW`, ≈ 0,3 MW), partagée entre les turbines couplées, et ne descend jamais sous **4 % de couple** (≈ 16 MW pour un alternateur de 400 MW) : sous ≈ 2 %, le jeu fait décrocher l'alternateur. Si la demande est plus basse, ou si la ville n'attend rien, la carte le dit ; l'excédent part aux bancs de résistances. La vanne d'admission du jeu ne bouge que **par crans de 1 %** (≈ 6,4 MW par cran à 73 bar dans la partie de référence : 3 % → 19,2 MW, 4 % → 25,6 MW, 5 % → 31,9 MW). Près de la consigne, le pilote **choisit le cran lui-même** : le plus proche de demande + marge parmi ceux qui gardent la production **au-dessus de la demande plus la consommation de la centrale** (20 MW demandés → 4 % = 25,6 MW, car 3 % = 19,2 MW laisserait la ville sous sa demande ; le surplus part aux bancs de résistances). Il ne change de cran qu'une fois la production stable (8 s après le précédent), n'en descend que si le cran du dessous garde 0,2 MW au-dessus de la demande, remonte d'un cran si la production passe 2 s sous la demande, et ne reprend plus pendant 10 minutes un cran qui y est passé (pas d'aller-retour). Ligne « Au cran près » sur la carte. Avant le 18/12, la production était tenue jusqu'à un tiers de cran sous la visée : 19,2 MW pour 20 MW demandés. L'admission n'ouvre plus si son GV passe sous 45 bar. Si le cœur repasse un moment sous sa température de puissance, la charge est tenue (pas de charge en plus). |
| Baisse | Sur « Mettre à l'arrêt » (ou en baisse de puissance), ou si le condenseur perd son vide (baisse 5 fois plus rapide) : la charge descend à la charge minimale (4 % de couple), puis la carte te dit **d'ouvrir son disjoncteur**. Une fois découplée, l'admission se ferme ; pendant une mise à l'arrêt, la dernière garde sa vitesse pour donner du courant aux pompes. |

- **Contournement et vide** : tant que la SMSI est ouverte, le contournement reste ouvert au moins
  au prorata de la SMSI (25 % pour une SMSI à 100 %), **même sans vide**, et tient la pression : la
  SMSI prend sa vapeur sur cette ligne, sans elle le vide ne se fait pas (panne du 17/12 à 22h44).
- **Contournement** : un PID par boucle l'ouvre quand la pression du GV dépasse 65 bar. Il reste
  **fermé si le condenseur n'a pas son vide** (comme l'interdiction réelle d'envoyer la vapeur à un
  condenseur sans vide) : les évents des GV prennent alors le relais en surpression. Pendant le
  refroidissement du cœur, il s'ouvre à fond, même sans vide, tant que la circulation du condenseur
  tourne : aucune turbine ne reçoit plus de vapeur. Une info s'affiche s'il
  reste ouvert à plus de 20 % turbines en charge : de la vapeur part au condenseur au lieu des
  turbines. **Dans le jeu, le contournement se sert avant la turbine** (la sortie d'un GV est
  plafonnée) : grand ouvert, il peut lui prendre toute la vapeur. Donc **tant que la turbine de son
  GV tourne, le contournement reste à 90 % au plus**, et si elle manque de vapeur (couple sous 4 %
  avec au moins 10 % d'admission, admission au maximum, ou en charge production sous sa consigne
  avec au moins 10 % d'admission et qui ne monte plus) pendant 2 s, le plafond de son
  contournement baisse (d'un coup de 5 % puis 5 %/s sous 3 % de couple, 1 %/s entre 3 et 4 %)
  jusqu'à ce qu'elle reprenne ; il remonte doucement quand elle a de nouveau de la marge (ligne
  « Vapeur aux turbines » sur la carte). Turbine pas encore lancée : seulement sous 2 % de couple,
  pendant 6 s. Si le GV dépasse de 10 bar la pression tenue (75 bar), c'est une **info** : sa sortie
  est au plafond, c'est la température du cœur qui fixe sa pression (cœur à 350 °C : GV vers 75 bar),
  et rouvrir le contournement ne le ferait pas baisser. Baisse la température cible du cœur pour des
  GV plus bas (ou choisis le profil « Éco ») ; l'évent du GV reste la soupape. Avant le 18/12, le GV passait avant : le 17/12 à
  23h53, le contournement est monté à 100 % et a pris toute la vapeur de la turbine 1 à 1 250 tr/min,
  qui est retombée à 0 avant de repartir deux minutes plus tard.
- **Contournement et turbine couplée** : dans le jeu, la sortie d'un GV vaut 0,5 × (contournement +
  admission), 50 au plus (journal du 18/12 à 12h13). Le contournement laisse donc **d'avance** à une
  turbine couplée la place de son admission : contournement ≤ 98 % − admission. Quand la demande
  monte, la turbine prend la vapeur que le contournement jetait au condenseur, la sortie du GV ne
  change pas : ni la pression du GV, ni son niveau, ni le cœur, ni le condenseur ne bougent (testé
  sur le faux jeu réglé comme le jeu : 20 → 150 MW, GV entre 69,1 et 69,8 bar). Avant, le
  contournement ne cédait qu'une fois la turbine à court de vapeur, et il cédait aussi pendant une
  simple rampe de charge (production en retard sur la consigne), ce qui faisait monter le GV.
- **Bancs de résistances** : un alternateur découplé envoie son courant dans les bancs de résistances
  (code du jeu) ; ce qu'ils n'absorbent pas, au-delà de 1 MW, **use l'alternateur** (alarme « faible
  intégrité alternateur »). La ligne « Courant à vide » de la carte montre ces MW et la capacité
  annoncée par le jeu (`RES_ABSORPTION_CAPACITY_MW`). La montée est **bridée par cette capacité** :
  une turbine découplée ne produit pas plus que la « Part des bancs de résistances » (80 % par défaut,
  réglable) de la capacité, partagée entre les turbines découplées qui tournent. Le pilote apprend
  combien de MW donne chaque % de couple et chaque % de vanne : au-dessus de la limite il referme,
  près d'elle il n'ouvre plus, à mi-chemin il ouvre doucement (1 % toutes les 10 s). Le couple ne
  descend pas sous 4 % (en dessous la turbine ne monte plus) : si 80 % des bancs ne couvrent pas ce
  minimum (≈ 16 MW à la synchro), une alerte demande d'ajouter ou de réparer des bancs. Avec de petits
  bancs, **une seule turbine se lance à la fois** : la suivante attend le couplage de la première.
  Si le jeu annonce **0 MW** (barres de résistance pas activées après un remplacement, interrupteurs
  coupés), **aucune turbine n'est lancée** : la carte dit « Lancement en attente » et une alerte
  demande de les brancher ; une turbine déjà lancée reste tenue au plancher. Après une perte de
  charge, la turbine est retenue avec un couple adapté aux bancs.
- **Perte de charge** (disjoncteur ouvert en charge) : l'admission se referme, le contournement
  s'ouvre d'un coup pour prendre la vapeur, et la turbine est retenue à 3 060 tr/min, prête à être
  recouplée.
- **Survitesse** : une turbine découplée au-dessus de 3 150 tr/min voit son admission fermée ;
  au-dessus de 3 300 tr/min, le pilote envoie **`STEAM_TURBINE_TRIP`** une seule fois (déclenchement
  des turbines, en dernier recours, décochable). Les turbines restent alors arrêtées jusqu'à ce que
  tu appuies sur **« ↺ Réarmer les turbines »** sur la carte, après avoir vérifié.
- **Circuit pas en service** : sa turbine est laissée au joueur (« circuit pas en service »), comme
  si sa case était décochée.
- **Turbine laissée au joueur** : décoche-la sous « Turbines en service » ; le pilote ne touche
  plus à son admission ni à son contournement, et les autres turbines complètent la production.
- En ESSAI, rien n'est envoyé. Réglages fins (montée en vitesse, gains, contournement, survitesse)
  dans « Réglages avancés ». Les anciens réglages enregistrés des turbines (`gains`, `bypass_auto`,
  `min_opening`, `steam_pressure_low`, et depuis le 17/12 au soir les gains de vitesse
  `speed_gains`, remplacés par `roll_gains`) ne sont plus lus.

### Demande totale (événement du jeu)

Événement du jeu (code lu le 18/12) : à partir du jour 5, 15 % de chances par jour qu'il soit
programmé (fenêtre « Demande totale » au changement de jour), il commence le jour même entre 6 h et
10 h et dure 1 à 3 jours. Pendant ce temps la ville prend **tout** ce que la centrale produit,
chaque MW est payé, et ce qui dépasse la **puissance installée** (`POWER_MAX_THEORETICAL_PLANT_OUTPUT_MW`,
la somme des alternateurs des turbines installées) rapporte plus : ×2 à 110 %, ×4 à 120 %, ×8 à
130 %, ×16 au plus. Le jeu cesse alors d'envoyer le surplus aux bancs de résistances (en dérivation
automatique), et la ville ne pénalise plus l'excès.

- **Réglage** sur la carte des turbines, ligne « Demande totale » : **Non** (la production suit
  toujours la demande), **Auto** (par défaut : production au maximum tant que le pilote voit
  l'événement en cours), **Forcé** (production au maximum tout de suite, événement repéré ou non ;
  sans l'événement le surplus part aux bancs et une alerte te prévient).
- **Lecture dans la sauvegarde** : l'API ne dit pas si l'événement est en cours (« MAXIMALE » n'est
  écrit que sur l'écran du jeu), mais la sauvegarde contient ses heures exactes de début et de fin. Le
  pilote lit donc les sauvegardes du jeu sur ce PC (`AppData\LocalLow\Aerilian\Nucleares\Savegames`),
  sans jamais les modifier. Celle de la partie en cours se reconnaît à son heure de jeu, au moment où la
  partie est chargée ou enregistrée. Le jeu programme l'événement à minuit et sa sauvegarde automatique
  passe juste après : le pilote peut le connaître avant qu'il commence. Si le jeu envoie quand même le
  surplus aux bancs pendant 48 s, ce n'était pas la bonne sauvegarde et le pilote revient à la demande.
- **Repérage sans sauvegarde** (pilote ouvert longtemps après le chargement, jeu sur un autre PC,
  sauvegarde automatique coupée) : le pilote compare ce que les bancs
  absorbent (`RES_EFFECTIVELY_DERIVED_ENERGY_MW`) à ce qu'ils devraient absorber sans l'événement
  (production couplée au-dessus de la demande + courant des alternateurs découplés). Il faut au moins
  0,3 MW de surplus pour trancher, donc la production tenue au cran au-dessus de la demande suffit.
  Le jeu annonce ce que les bancs absorbent avec 20 à 34 s de retard : le pilote le compare donc à la
  plus basse production et à la plus forte demande des 40 dernières secondes. Sans cela, une hausse
  de la demande passait pour l'événement et la production s'emballait (97 MW pour 30 demandés, le
  27/12). Événement repéré en 45 s environ, fin repérée en moins d'une minute (secondes de
  jeu). Sans alternateur couplé, sans bancs branchés ou en dérivation réglée à la main, le pilote ne
  peut pas le voir (la carte dit pourquoi) ; s'il ne voit plus rien pendant 60 s, il revient à la
  demande.
- **Pilote démarré ou partie rechargée en plein événement** : si la centrale produit bien plus que la
  demande sans que le surplus parte aux bancs, le pilote garde la production pendant ces 45 s au lieu de
  redescendre vers la demande. La vue d'ensemble affiche l'avancement de la vérification.
- **Pendant l'événement** : la visée monte de **0,25 % par seconde** des alternateurs couplés
  (1 MW/s pour un alternateur de 400 MW, réglable) jusqu'à
  la **limite** (100 % de la puissance installée par défaut, de 10 à 150 %), jamais au-delà de la
  capacité des transformateurs lue dans le jeu (seuil d'alerte compris). Chaque alternateur va
  au plus à la limite en % de couple, jamais moins de 100 % (au-delà de 100 % de couple, le jeu l'use
  plus vite) : la production reste au dernier cran d'admission sous ces limites. Le couple affiché ne
  suffit pas à connaître le maximum de la turbine : avec son compensateur, le jeu le garde figé tant que
  l'admission bouge peu, alors que les MW suivent. Le pilote ne le mesure que quand le couple vient de
  rejoindre sa valeur (avant le 30/12, la production allait et venait de 329 à 348 MW). La montée est **suspendue** si le cœur passe 8 °C sous sa cible ou à 10 °C de l'alarme
  (390 °C), si un GV approche du seuil « admission bloquée » ou manque d'eau, ou si le vide du
  condenseur se dégrade ; la visée **redescend** si le cœur atteint l'alarme, passe 16 °C sous sa
  cible, si un GV passe sous ce seuil ou si le condenseur perd son vide. Les sécurités ne changent
  pas (SCRAM automatique à 420 °C).
- **Si le jeu allume quand même son alarme « transfos surchargés »** (un levier baissé ou un
  transformateur en construction ne se voit pas dans l'API), la production baisse aussitôt sous ce qui
  l'a allumée, et y reste jusqu'à ce que la capacité augmente ou que l'événement finisse. Une alerte te
  prévient.
- **Sur la vue d'ensemble**, la carte Production affiche « Demande MAX » et le maximum visé, avec ce qui
  le fixe (turbines ou transformateurs), à la place de l'écart à la demande habituelle.
- **Fin** : retour à la visée habituelle à 2 % par seconde des alternateurs couplés (8 MW/s pour
  400 MW) ; le surplus de la descente part aux bancs.
- La carte affiche la visée, la production livrée en % de la puissance installée et la prime du jeu
  à ce niveau. Avec un seul circuit en service, la production plafonne vers 345 MW (un alternateur)
  pour 1 200 MW installés : les primes au-delà de 110 % ne sont pas atteignables.

### Transformateur et bancs de résistances

D'après le code du jeu : le courant des alternateurs couplés passe par les transformateurs vers le
réseau ; ce qui dépasse la demande (seuil de dérivation) et **tout le courant des alternateurs
découplés** partent dans les bancs de résistances branchés. Sans banc branché, ce courant use les
alternateurs.

- **Capacité max** : somme des bancs posés, lue dans l'inventaire du jeu (classe A = 90, B = 120,
  C = 250, +10 % par amélioration). Si le jeu ne la donne pas : nombre de bancs × capacité d'un banc,
  mesurée (capacité annoncée ÷ bancs branchés) ;
  tant qu'aucun banc n'est branché, le réglage « Capacité d'un banc (secours) » sert (250 MW). **Capacité actuelle** : ce que le jeu annonce pour les bancs
  branchés (`RES_ABSORPTION_CAPACITY_MW`), 0 MW si les barres de résistance manquent ou sont
  grillées. **Absorbé maintenant** : `RES_EFFECTIVELY_DERIVED_ENERGY_MW`, en MW et en % de la
  capacité actuelle. Jauges sur la carte « Poste électrique ».
- **Chaque banc** (relu dans `RESISTOR_BANKS_JSON` toutes les secondes, à part du reste) : branché,
  débranché, détruit ou absent, sa température et son interrupteur. Juste après un réarmement, la
  capacité suit tout de suite mais l'état des bancs a une seconde ou deux de retard : la carte
  affiche alors « réarmé, état relu dans un instant » et « état des bancs en cours de relecture »,
  et ne conclut « sans effet » qu'une fois l'état relu.
- **Le piège du jeu** : l'interrupteur d'un banc ne le branche qu'au moment où on l'actionne. Un banc
  construit, réparé ou regarni pendant que son interrupteur était déjà sur marche reste débranché
  (0 MW alors que tout est sur marche). En AUTO, le pilote le coupe puis le remet après 10 s
  (2 essais, une minute d'écart) ; ensuite une alerte te demande de regarder dans le jeu (barres,
  maintenance, levier de dérivation du banc). Sur OFF, une alerte te dit de le faire à la main. Un
  banc détruit n'est pas touché. Repasser sur OFF pendant un réarmement remet l'interrupteur.
- **Transformateurs** : une ligne pour chacun (capacité, améliorations comprises, et intégrité). Un
  transformateur détruit ou en maintenance ne compte pas. Le jeu partage la puissance entre eux en
  proportion de leur capacité (A = 150, B = 250, C = 350, +10 % par amélioration, réduite par l'usure) :
  c'est donc le total qui compte. Leur charge est **estimée** : production couplée moins le surplus parti
  dans les bancs. Le jeu les abîme au-delà de 120 % : alerte au-delà de 100 % pendant 30 s (réglable). Si
  le jeu ne donne pas son inventaire, les réglages de secours servent (1 × 150 MW, le transformateur du
  début d'une partie). Leur levier ne se voit pas dans l'API.
- Alertes : bancs chargés à plus de 90 % pendant 20 s (ils s'usent et grillent leurs barres vers
  90-100 %), interrupteur principal coupé alors qu'une turbine tourne, bancs branchés mais 0 MW.
- Les **disjoncteurs des alternateurs** et les **leviers des transformateurs** ne se commandent pas
  par l'API : ils restent au joueur.

### Seuils du cœur (« Réglages avancés » de la carte du cœur)

Visée 350 °C (zone verte du cadran : 300-400 °C), **alarme 390 °C** (cadran en rouge, borication
d'urgence si le bore est en AUTO), **insertion de sécurité 400 °C**, **SCRAM automatique 420 °C**.
Ce sont les crans d'alarme du jeu : mieux vaut les garder.
Les anciens seuils enregistrés (420 / 450 / 550 °C), l'ancien plancher des barres (94 %
d'insertion) et les anciens paliers de 5 % ne sont plus lus : les nouvelles valeurs s'appliquent.

## Composants améliorés

Dans le jeu, améliorer un composant change son effet : une pompe améliorée à fond donne bien plus
de débit à la même vitesse, une turbine améliorée plus de MW pour la même ouverture… Les réglages
du pilote ont été faits pour un certain effet : s'il double, la régulation réagit deux fois trop
fort et se met à osciller. L'API du jeu ne donne pas les niveaux d'amélioration, sauf la
**capacité des pompes** (`COOLANT_SEC_CIRCULATION_PUMP_x_CAPACITY` et
`COOLANT_CORE_CIRCULATION_PUMP_x_CAPACITY`, et `VALVE_PANEL_JSON` pour celle du condenseur). Le pilote **mesure donc lui-même**, en marche, ce que
donne chaque actionneur, et le compare à un effet de **référence** : la première mesure sûre (une
minute de mesure), enregistrée dans `data/composants.json`. Il en tire un **facteur** (×2 =
composant deux fois plus fort, borné entre ×0,2 et ×5) :

| Composant | Ce que le pilote mesure | Ce qu'il adapte |
|---|---|---|
| Pompes secondaires (GV) | eau entrée dans le GV par % de vitesse, et la capacité annoncée par le jeu | gains du PID de niveau divisés par le facteur, anticipation avec le débit mesuré, pas de commande plus fin |
| Turbines | MW par % d'admission et par bar de vapeur, une fois couplée | gains des PID de puissance et de vitesse divisés par le facteur, pas de commande plus fin |
| Pompes primaires | capacité annoncée par le jeu | vitesse des pompes (voir « Vitesse automatique des pompes primaires ») ; option pour garder le débit d'origine |
| Dosage du bore | ppm gagnés par g/min injecté, sur chaque injection | à-coups d'injection raccourcis d'autant |
| Filtration du bore | part du bore retirée par % de filtre, sur chaque dilution | à-coups de dilution raccourcis d'autant |
| Circulation du condenseur | capacité annoncée par le jeu, comparée à une pompe de classe A | vitesse de la pompe (voir « Condenseur ») et gains du PID de température divisés par le facteur |
| Barres | effet appris par le modèle du cœur | chaleur demandée traduite en position des barres |

Quand la capacité d'une pompe change, le pilote adapte **tout de suite**, sans attendre la mesure,
puis l'affine, et l'annonce dans les alertes (en bleu). Un facteur qui change de plus de 15 % est
aussi annoncé.

Dans la page Réglages, la carte **« Composants améliorés »** montre pour chaque composant son
facteur, d'où il vient (mesuré, capacité du jeu, à la main…) et ce qu'il adapte. En dessous,
**« Réglages des composants (secours) »** permet, par groupe, de choisir « mesuré » (conseillé),
« à la main » (tu donnes le facteur, si la mesure se trompe dans ton jeu) ou « ignoré » (réglages
d'origine). Le bouton **« Prendre l'état actuel comme référence »** sert après avoir réglé des gains
à la main pour tes composants actuels : tous les facteurs repartent de ×1, sauf celui de la circulation du condenseur,
toujours comparée à une pompe de classe A.

Sur le faux jeu, des turbines deux fois plus efficaces font battre les vannes d'admission en
permanence sans compensation (4 800 % de mouvements cumulés en 40 minutes) ; avec, elles bougent
comme avec les turbines d'origine (moins de 100 %) et la production suit la demande.

## Journaux sur disque

À chaque lancement, le pilote écrit dans `data/journaux/` (bouton **« Ouvrir le dossier des
journaux »** dans la page Réglages, carte « Journal complet ») :

- **`journal_<date>_<heure>.jsonl.gz`** : le **journal complet** de la partie, un fichier par
  lancement du pilote (ex. `journal_2026-12-17_15h32m10.jsonl.gz`). Il contient :
  - **toutes les variables lues dans le jeu** (les 320), et le tableau des vannes quand il change ;
  - **l'état du pilote** : mode de chaque élément (OFF / ESSAI / AUTO), état et lignes de chaque
    carte (phase, étape, programme du cœur, consignes effectives…), chaque **PID** (consigne, mesure,
    termes P, I, D, sortie et gains), les **facteurs des composants améliorés**, les **alertes** du
    pilote, les alarmes du jeu, la santé de la liaison (lectures par seconde, temps de réponse) ;
  - **à l'instant près** : chaque **commande** (envoyée, ESSAI ou refusée, avec le temps de réponse
    du jeu), chaque **changement de réglage ou de mode** et chaque bouton (démarrer, arrêter,
    réarmer…), chaque changement de **phase**, les **pauses** et les **coupures** de liaison.
- `coeur.csv` : une ligne par seconde avec l'heure du jeu, la vitesse du jeu, la phase, le
  programme du cœur, la température, la vitesse de chauffe, la consigne, les barres (position et
  ordre), le bore, la sécurité, les modes et les alertes ;
- `commandes.csv` : chaque commande du pilote, avec « envoyée », « ESSAI » ou « REFUSÉE ».

Avec le faux jeu (`essai_faux_jeu.bat`), tout va dans `data/essai/journaux/`, à part.

Les deux tableurs (5 lancements gardés : `coeur-1.csv`, `coeur-2.csv`…) s'ouvrent directement dans
Excel ou LibreOffice. Le journal complet, lui, est fait pour être analysé (une ligne JSON par
enregistrement, compressé ; son format est décrit en tête de chaque fichier).

### Réglages du journal complet (carte « Journal complet »)

- **Une ligne toutes les 0,5 s de jeu** par défaut (au choix : à chaque lecture, 0,2 s, 0,5 s,
  1 s, 2 s ou 5 s de jeu). En pause, rien n'est écrit. Pendant une **alerte critique**, une ligne à
  chaque lecture (case à cocher), pour voir un incident en détail.
- **Taille maîtrisée** : chaque ligne ne garde que les valeurs qui ont changé (avec un état
  complet toutes les minutes), le tout compressé. Mesuré sur le faux jeu : environ 5 Mo par heure de
  jeu à 0,5 s ; le vrai jeu a plus de variables, compte 5 à 15 Mo. Au-delà de **25 Mo**, le journal
  continue dans `…_suite2.jsonl.gz`, `…_suite3`… ; au-delà de **2 000 Mo** pour tous les journaux
  complets, les plus anciens sont effacés (deux réglages modifiables).
- **Aucun ralentissement de la lecture** : le thread de lecture se contente de copier les valeurs
  (moins de 0,02 ms par lecture, mesuré) et les passe à un thread « journal » qui compresse et
  écrit. Si le disque ne suit pas, des lignes sont perdues et comptées, la lecture n'attend jamais.
  Les tableurs passent aussi par ce thread.
- Le fichier est complété par blocs toutes les 10 s : si le pilote est fermé brutalement, on perd
  au plus les 10 dernières secondes.
- Case « Enregistrer le journal complet » : décochée, plus rien n'est écrit (les tableurs
  continuent) ; recochée, un nouveau fichier `_suite` commence.

### Envoyer un journal pour signaler un problème

1. Clique sur **« Ouvrir le dossier des journaux »** (page Réglages, carte « Journal complet »).
2. Prends le fichier `journal_<date>_<heure>.jsonl.gz` de la partie qui t'intéresse (la date et
   l'heure sont celles du lancement du pilote), et ses `_suite2`, `_suite3`… s'il y en a.
3. Joins-le à une « issue » du dépôt GitHub en disant à peu près quand le souci est arrivé
   (heure du PC ou heure du jeu). Pas besoin de le décompresser.

Après un incident sur le cœur, `coeur.csv` reste utile aussi (il est remplacé au lancement suivant,
les 5 précédents sont gardés en `coeur-1.csv`…).

## Choses à vérifier dans le vrai jeu

- Le pilote suppose que 100 % = barres enfoncées (manuel du jeu). Modifiable dans « Format des
  commandes et sens des barres », dans la page Réglages.
- Les booléens sont envoyés en `True` / `False` et les décimales avec un point : si le jeu refuse
  une commande, le journal l'indique et le format se change au même endroit.
- La filtration du bore demande deux choses **à la main** : l'interrupteur de la pompe du filtre au bore sur marche
  (en salle de contrôle ou en salle chimie) et les vannes d'entrée et de sortie de la colonne à ions ouvertes (salle
  chimie). Le pilote ne règle que la vitesse de la pompe, et la laisse à 0 % quand il n'a rien à filtrer : tu peux
  laisser l'interrupteur sur marche. Il dit ce qui manque : pompe qui ne démarre pas, ou vanne fermée. Tant que la
  pompe ne démarre pas, il lui demande 1 % pour la voir repartir dès que tu l'allumes.
- L'injection de bore ne demande rien à la main : la pompe de dosage n'a pas d'interrupteur, c'est la dose demandée
  qui l'allume. Le jeu met jusqu'à 2 s réelles environ à lui donner du courant, à toute vitesse : une injection ne se
  décompte qu'une fois la pompe en marche. Le pilote prévient si elle ne démarre pas en 5 s réelles (6 s en ×1).
- Les gains des PID n'ont été réglés que sur le faux jeu : commence un élément à la fois, en
  regardant la courbe dans le jeu.
- Cœur : fais d'abord un démarrage avec le cœur en ESSAI (le journal montre les positions que le
  pilote enverrait), puis en AUTO, avec le bore et les sécurités en AUTO aussi (c'est le bore qui
  freine si les barres arrivent au plus bas). Surveille la vitesse de chauffe et la ligne « Le cœur
  s'allume à » sur la carte : si la vitesse oscille, baisse la « Force de la correction (Kp) » de
  la « Correction de la vitesse de chauffe (PID) » ; si les barres bougent encore trop souvent, augmente le
  « Plus petit mouvement des barres » (réglages avancés). Les gains n'ont
  été réglés que sur le faux jeu, qui imite le cœur du jeu d'après son code et un journal de partie.
- GV : mets-les d'abord en ESSAI et compare dans le journal ce que le pilote enverrait.
  Points à confirmer : `STEAM_GEN_x_VENT_SWITCH` à `True` veut bien dire « évent ouvert » (c'est
  le cas à l'arrêt à froid dans la partie de référence) ; les unités de `STEAM_GEN_x_OUTLET` et `_INLET` sont
  les mêmes (sinon la ligne « anticipation » de la carte sera fausse : décoche-la dans les
  réglages avancés) ; les GV sont vides à l'arrêt à froid, le remplissage à 25 % de pompe prend
  du temps et vide le condenseur, qui doit avoir son appoint en marche.
- Bore : le débit d'injection (`CHEM_BORON_DOSAGE_ORDERED_RATE`) et la vitesse du filtre n'ont pas
  encore été vus en action dans le jeu. Mets d'abord le bore en ESSAI pendant une préborication et
  un démarrage, puis en AUTO. Le pilote prévient si la pompe de dosage ou de filtration reste
  arrêtée. La carte du bore affiche aussi `CORE_STATE_CRITICALITY` et `CORE_FACTOR` (−5 et 0 à
  l'arrêt) pour apprendre leur sens au démarrage.

- Circuits : allume toi-même la pompe primaire et la pompe secondaire du circuit que tu utilises
  (l'API ne peut pas). La ligne « Circuits en service » de la carte des GV doit montrer ce circuit
  seul ; les autres « pas en service ».
- Condenseur : la rétention ne doit plus se vider à froid. Points à confirmer : la pompe à vide
  démarre seulement quand la rétention atteint 45 % avec de la vapeur dans le GV ; la pression du
  condenseur (`CONDENSER_PRESSURE`) descend bien à 0,1 bar quand le vide est fait ; la pompe à vide
  accepte `START` (sinon coche « commande True / False » dans ses réglages avancés) ; les vannes `STEAM_EJECTOR_*` sont
  bien celles que le tableau des vannes montre (`VALVULA_ENTRADA_EJECTOR_EVA` / `_TUR`,
  `VALVULA_RETORNO_CONDENSADOR`) : si le pilote prévient qu'une de ces vannes « reste fermée »,
  ouvre-la à la main ; la capacité de la rétention (2 000 dans la partie de référence, 40 000 chez NuCon) ; le
  temps que met le vide à se faire dans le jeu.
- Turbines : mets-les d'abord en ESSAI pendant un démarrage. Points à confirmer :
  `MSCV_x_OPENING_ORDERED` et `STEAM_TURBINE_x_BYPASS_ORDERED` vont bien de 0 à 100 % (la partie de référence à
  l'arrêt montre les deux à 100 % : le pilote les fermera) ; la pression de 50 bar pour lancer et
  la consigne du contournement (65 bar) collent à ton jeu (si le contournement reste ouvert en
  production, monte sa consigne) ; pendant que tu règles le synchroscope, si ses boutons et le
  pilote se gênent, passe les turbines sur OFF le temps du couplage, puis remets AUTO (le pilote
  reprend la turbine couplée sans à-coup) ; `STEAM_TURBINE_TRIP` n'a jamais été essayé : on ne sait
  pas s'il se réarme seul dans le jeu. Les vannes manuelles des turbines (`VALVULA_ENTRADA_TURBINA_*`,
  ouvertes dans la partie de référence) ne sont pas touchées.

- Composants améliorés : regarde la carte « Composants améliorés » après une première montée en
  puissance. Points à confirmer : la capacité des pompes (`..._CAPACITY`, 90 pour les pompes des
  GV et 3 000 pour les primaires dans la partie de référence) change bien quand tu les améliores ; les facteurs
  restent près de ×1 tant que tu n'améliores rien (sinon, mets le groupe concerné « à la main » à 1
  ou « ignoré », et signale-le) ; la mesure du bore a besoin d'injections ou de dilutions assez
  longues pour que la concentration bouge d'au moins quelques dixièmes de ppm.

- Mode maintenance : jamais essayé dans le vrai jeu. Travaille sur une copie de ta sauvegarde la première
  fois. Points à confirmer : `CORE_OPERATION_MODE` accepte bien `SHUTDOWN` puis `NOMINAL` ; les vannes
  `VALVULA_ENTRE_BC_Y_EVA_*` et `VALVULA_SALIDA_NUCLEO_*` se ferment et se rouvrent ; une pompe primaire
  descendue à 0 % repart quand on lui redonne une vitesse (sinon le pilote te demande de remettre son
  interrupteur) ; `CORE_BAY_x_FUEL_LOADING` remonte et redescend le combustible ; le tableau des composants dit
  « prêt » quand la tablette du jeu accepte la réparation.

## Mode console

```powershell
cargo run --release -- --dump
```

Interroge le jeu une fois, affiche toutes les variables dans la console et enregistre les fichiers
dans `data/`. Autres options : `--port 8785`, `--url http://localhost:8785`, `--interval-ms 100`,
`--data-dir data`, `--help`.

Le pilote optimisé (`--release`) n'a pas de console à lui : ces modes écrivent dans celle qui les
a lancés (PowerShell, invite de commandes, `cargo run`, fichier .bat).

```powershell
cargo run --release -- --mesure
```

(ou double-clique sur `mesure_liaison.bat`). Mesure la liaison avec le jeu en lecture seule (aucune commande) : temps de réponse de
`WEBSERVER_BATCH_GET`, connexion gardée ou non, deux lectures à la fois, tableau des vannes, et
pendant 10 s le rythme auquel le jeu change ses valeurs. Le rapport est écrit dans
`data/mesure_liaison.txt`.

## Vitesse de lecture et vitesse du jeu

- Le pilote lit tout le jeu **10 fois par seconde** à vitesse ×1 (`--interval-ms`, 100 ms par
  défaut), avec une connexion gardée ouverte. En ×2 ou ×3, il lit 2 ou 3 fois plus souvent (jamais
  plus vite que toutes les 40 ms) : il voit le jeu au même rythme en temps de jeu.
- Les commandes partent dans leur propre file, sans retarder la lecture suivante ; une commande pas
  encore partie est remplacée par une plus récente sur la même variable, et celles des sécurités
  passent devant. Le tableau des vannes (réponse volumineuse) est relu à part toutes les 5 s, l'état
  des bancs de résistances (petite réponse) toutes les secondes.
- Tous les automatismes comptent en **temps de jeu** (temps réel × `GAME_SIM_SPEED`) : à ×3, une
  rampe, une attente de 60 s ou une vitesse de chauffe valent la même chose en temps de jeu qu'à ×1.
- Jeu en pause (`GAME_SIM_SPEED` = 0) : tout est gelé dès la première lecture (intégrales, rampes,
  minuteries), et le pilote ne lit plus que 2 fois par seconde.
- En haut de la fenêtre : lectures par seconde, temps de réponse du jeu, âge des valeurs affichées,
  durée du calcul du pilote et commandes en attente. La case « Jeu », en haut de la fenêtre, montre ×1, ×2, ×3
  ou « pause ».

## Compiler le pilote soi-même

Utile seulement pour changer le code, ou pour le faux jeu.

1. Installe **Rust** depuis [rustup.rs](https://rustup.rs). S'il te propose les outils C++ de Visual
   Studio, accepte : ils sont nécessaires pour compiler.
2. Télécharge le dépôt : bouton vert **Code**, puis **Download ZIP**, et décompresse-le (ou utilise
   `git clone`).
3. Double-clique sur `lancer.bat` : il compile le pilote si besoin, ouvre le tableau de bord puis se
   ferme tout seul (s'il y a une erreur de compilation, il reste ouvert pour la montrer). La première
   fois, la compilation prend plusieurs minutes. Ou, dans un terminal ouvert dans ce dossier :

```powershell
cargo run --release
```

## Tests

```powershell
cargo test --release
```

330 tests (328 dans la bibliothèque, 2 de robustesse), dont des essais en boucle fermée où le pilote conduit le faux jeu (suivi de la demande
pendant une heure de jeu, bore par phases avec un démarrage complet depuis l'arrêt à froid,
démarrage et mise à l'arrêt du cœur sur ordre, arrêt complet jusqu'au cœur froid (découplage, barres, pompes à
fond), avec un ou trois circuits, avec ou sans alimentation externe, annulé, accéléré ou repris après une mise à jour, arrêt fini par le bore avec des barres usées, pas de redémarrage après un SCRAM, préborication
et reborication, dilution, emballement du cœur, cœur qui réagit comme dans le vrai jeu (allumage à 96,46 %
d'insertion, d'après le code du jeu) démarré sans yo-yo ni pic de puissance à 700 et 2000 ppm et
tenu à 350 °C, modèle du cœur appris puis réutilisé au démarrage suivant, démarrage sans
`CORE_FACTOR`, démarrage avec 2, 3, 7 et 9 cellules et une heure de production avec 3 et 9, cellule ajoutée en pleine puissance, cellule sans barres, banc de barres pas activé, barres calmes sans bore, borication d'urgence au-dessus de l'alarme, SCRAM automatique à 420 °C, pressuriseur, GV sur une procédure complète démarrage → puissance → arrêt,
régulation à trois éléments, surpression avec évent, trop-plein avec purge, démarrage complet
depuis l'arrêt à froid avec un seul circuit en service (GV à 60 % et circulation avant la criticité,
rétention à 45 % avant la pompe à vide, vide puis turbine 1, circuits 2 et 3 jamais commandés),
pompe secondaire éteinte signalée et démarrage qui l'attend, condenseur qui ne vide plus la
rétention à froid, rétention tenue à 50 % par l'OMSI d'abord sans battre entre deux crans, vannes manuelles vérifiées, turbines sur une procédure
complète arrêt à froid → montée en vitesse → couplage → charge → arrêt sans dépasser 3 060 tr/min,
attente du vide, turbine découplée qui affiche des kW sans se croire couplée et qui garde sa vapeur
face au contournement (les incidents du 17/12 à 20h19 et 23h53 : GV au plafond vers 76-81 bar,
contournement jamais au-delà de 33 %, montée jusqu'à 3 060 tr/min avec 52 MW découplés au plus,
alors que l'ancien code ouvrait le contournement à 100 % et laissait la turbine à 0), charge minimale de 4 % de couple, production couplée au cran d'admission le plus juste au-dessus de la demande plus la consommation de la centrale (20, 25, 18, 30 puis 20 MW demandés : jamais dessous, un seul cran par palier), forte hausse de la demande (20 → 150 MW) avec le contournement qui cède d'avance et un GV qui ne bouge pas, montée bridée par de petits bancs de résistances (25 MW : 21 MW découplés au plus), une turbine à la fois avec des bancs de 30 MW, montée à 15 % de couple avec 1 000 MW de bancs, Demande totale repérée puis poussée au maximum (≈ 390 MW sur un alternateur, cœur sous 310 °C, GV au-dessus de 60 bar) et retour à la demande à sa fin, sans fausse alerte avant, limite réglée et capacité des transformateurs respectées, transformateur seul de 150 MW jamais surchargé, transformateurs différents et améliorés dont un ajouté pendant l'événement, production baissée quand le jeu les dit surchargés, jeu sans inventaire, mode forcé sans événement signalé, rien de repéré sans bancs ni en dérivation réglée à la main, pas de lancement avec des bancs à 0 MW, perte de charge et recouplage, survitesse avec déclenchement et réarmement,
turbine laissée au joueur, mode ESSAI qui n'envoie rien, passage ESSAI → AUTO sans à-coup, PID qui
va jusqu'à sa limite même avec une erreur constante, pompes des GV vraiment à 0 à l'arrêt, même
conduite à ×1 et à ×3, tout gelé pendant la pause, boucle de lecture complète sur le faux jeu,
composants améliorés : turbines ×2 sans battement, pompes des GV ×3 prises en compte dès que leur
capacité change, pompe de bore ×2 aux à-coups raccourcis, débit primaire gardé sur option, réglages
à la main, ignoré et nouvelle référence, journal complet relu à l'identique, suite dans un nouveau
fichier et place limitée, disque trop lent sans blocage de la lecture, journal désactivé puis
réactivé, bancs de résistances réarmés en AUTO mais pas sur OFF ni en ESSAI, interrupteur principal
remis, banc détruit laissé et banc en maintenance abandonné après deux essais, réarmement réussi jamais
annoncé « sans effet » quand l'état des bancs est relu en retard, bancs trop chargés, charge estimée
des transformateurs, vue d'ensemble : zones sans recouvrement ni
débordement, de 520 à 2 600 px de large, valeurs absentes ou folles affichées sans planter, textes
lisibles sur tous les fonds, consignes et réglages qui tiennent dans la colonne la plus
étroite dans chaque langue, tous les textes du code traduits en anglais, production et mise à l'arrêt qui continuent après une mise à jour, mise à jour proposée
seulement quand le contenu du code a changé ou qu'une version plus récente est publiée, vérification
chaque heure même si le pilote est relancé, téléchargement abîmé refusé, mode maintenance : centrale entière depuis la pleine puissance jusqu'à l'état exigé pour réparer puis
remise en service, rien d'arrêté avant que le cœur soit froid, ce qui est arrêté gardé à l'arrêt, un circuit retiré
pendant que les autres produisent, dernière turbine jamais retirée, circuits vidés sans danger, vannes refermées à 0, puis eau remise avant les pompes, autres options, élément sur OFF laissé au joueur,
reprise après une mise à jour ou une fermeture du programme, état des composants : couleurs et conseils aux seuils du jeu,
rapport lu dans les sept langues du jeu et dans tous les ordres, âge du rapport, temps restant, usure des barres…). La taille du journal sur une heure de faux jeu se mesure à part :

```powershell
cargo test --release -- --ignored --nocapture taille_du_journal
```

## Organisation du code

```
installer/             le setup : script Inno Setup (nucleares-pilot.iss), icône et images (dessinées par images.py)
src/
  main.rs              point d'entrée (fenêtre sans console, mode --dump ou --mesure, data/erreurs.txt)
  update/              mise à jour en un clic : versions publiées sur GitHub, empreinte des sources (aussi
                       utilisée par build.rs), compilation par cargo, relais entre l'ancien programme et
                       le nouveau
  lib.rs               modules partagés par le pilote et le faux jeu
  config.rs            adresse du jeu, cadence, options de la ligne de commande
  lang/                langues de l'écran : un fichier <code>.json par langue, macros tr! et text!
  pid.rs               régulateur PID générique (anti-emballement, reprise sans à-coup)
  telemetry/           lecture du jeu, envoi des commandes, relecture des vannes et journal (journal.rs, logbook.rs), chacun dans son thread
  control/
    mod.rs             le pilote : un cycle de régulation par lecture du jeu
    settings.rs        modes OFF / ESSAI / AUTO, consignes et réglages
    plant.rs           vue typée de la centrale à partir des variables du jeu
    phase.rs           phase de conduite (arrêt, démarrage, puissance, baisse)
    city.rs            la ville attend-elle du courant ? Sinon, sa demande compte pour 0
    capacity.rs        capacité de la centrale déduite du jeu (alternateurs, transformateurs, circuits, bancs)
    inventory.rs       capacité de chaque transformateur, banc et alternateur, lue dans l'inventaire du jeu
    savegame.rs        événement « Demande totale », usure des barres, date du rapport et dérivation des bancs, lus dans la sauvegarde
    outbox.rs          commandes à envoyer (sans submerger le jeu, avec relecture)
    safety.rs          sécurités anti-SCRAM
    reactor.rs         cœur (démarrage, production, mise à l'arrêt) et bore (par phases)
    core_model.rs      modèle du cœur appris (allumage, pente, chimie), data/modele_coeur.json
    quench.rs          cœur qui reste allumé barres à fond : le bore finit l'arrêt
    cells.rs           cellules de combustible et leurs bancs de barres : chaleur de l'ensemble, bancs qui suivent
    xenon.rs           prévision du xénon (équilibre, délai, barres suffisantes ou bore à filtrer), meilleur niveau de bore
    lowest_heat.rs     chaleur la plus basse qui tient la température du cœur
    core_target.rs     température du cœur visée : la tienne, ou adaptée à la vapeur qu'il faut
    primary.rs         pompes primaires et pressuriseur
    pump_speed.rs      vitesse automatique des pompes primaires
    secondary.rs       générateurs de vapeur (par phase, trois éléments, évents)
    turbine.rs         turbines et production (lancement, synchro, charge, baisse, survitesse)
    circulation.rs     vitesses utiles de la pompe de circulation du condenseur
    condenser.rs       condenseur (par phase : appoint, circulation, vide, éjecteurs, rétention)
    handover.rs        passage de relais au pilote relancé par une mise à jour (modes, ordre au cœur)
    grid.rs            transformateur et bancs de résistances (réarmement, capacité, charge estimée)
    maintenance.rs     mode maintenance : arrêt dans l'ordre, maintien, remise en service
    wear.rs            usure des composants, lue dans le rapport de maintenance du jeu
    condition.rs       état des composants : seuils, conseils, temps restant
    components.rs      composants améliorés : mesure de l'effet réel, facteurs, data/composants.json
  sim/                 faux jeu (modèle simplifié + serveur HTTP) et tests en boucle fermée
  bin/faux_jeu.rs      programme du faux jeu
  ui/                  fenêtre
    app.rs             menu, bandeau du haut, page Réglages, page Variables
    overview.rs        vue d'ensemble : production, cadrans, alertes, cartes des éléments
    element_view.rs    page d'un élément : alertes, mesures, réglages
    cells_view.rs      carte des 9 cellules de combustible, sur la page du cœur
    maintenance_view.rs  page Maintenance : boutons, étapes, état des composants, options
    pilot_view.rs      consignes, réglages avancés, outils, page Commandes
    trend.rs           courbe de production des 10 dernières minutes
    widgets.rs         briques : carte, cadran, jauge, interrupteur OFF / ESSAI / AUTO
    theme.rs, icons.rs, fonts/   couleurs, pictogrammes, polices embarquées et leurs licences
    steady.rs          hauteurs gardées 10 s : l'écran ne saute pas
    update_view.rs     bandeau « Mettre à jour », carte « Mises à jour » des réglages
    close_view.rs      question avant de fermer un pilote qui conduit
```

### Textes et langues

Les textes s'écrivent en français dans le code, à l'endroit où ils servent, avec deux macros qui
s'emploient comme `format!` : `tr!("…")` pour l'écran, et `text!("…")` pour ce qui va à la fois à l'écran
et dans les journaux, qui restent en français.

- **Changer ou ajouter un texte** : ajoute sa traduction dans `src/lang/en.json`
  (`"texte français": "traduction"`). Les tests donnent la liste de ce qui manque. Dans les autres
  langues, un texte absent s'affiche en anglais.
- **Les places** (`{}`, `{level:.0}`) se recopient telles quelles dans la traduction. Pour changer leur
  ordre, donne leur numéro à celles qui n'ont pas de nom : `{0}`, `{1:.0}`.
- **Ajouter une langue** : son fichier `.json`, une ligne dans chaque liste de `src/lang/mod.rs`, et sa
  police de Windows dans `src/ui/theme.rs` si elle n'utilise pas l'alphabet latin. Les langues qui
  s'écrivent de droite à gauche ne sont pas gérées par la bibliothèque de la fenêtre (`egui`).
