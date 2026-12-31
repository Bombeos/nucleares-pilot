//! Réglages du pilote : modes OFF / ESSAI / AUTO, consignes et paramètres de chaque sous-système.
//!
//! Les consignes et paramètres sont enregistrés dans `data/reglages_pilote.json` et rechargés au
//! démarrage. Les modes, eux, ne sont jamais enregistrés : au lancement, tout est sur OFF (MANUEL dans le code).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::lang::{Lang, Text, text, tr};
use super::phase::SHUTDOWN_EXTRACTION;
use crate::pid::{PidGains, SafeClamp};

/// Nom du fichier des réglages, dans le dossier de données.
pub const SETTINGS_FILE: &str = "reglages_pilote.json";

/// Les sous-systèmes pilotables, chacun avec son interrupteur OFF / ESSAI / AUTO.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Subsystem {
    Safety,
    Rods,
    Boron,
    Primary,
    Pressurizer,
    SteamGen,
    Turbine,
    Condenser,
    /// Poste électrique : disjoncteurs, transformateurs et bancs de résistances.
    Grid,
}

/// Nombre de sous-systèmes (taille des tableaux de modes).
pub const SUBSYSTEMS: usize = 9;

impl Subsystem {
    pub const ALL: [Subsystem; SUBSYSTEMS] = [
        Subsystem::Safety,
        Subsystem::Rods,
        Subsystem::Boron,
        Subsystem::Primary,
        Subsystem::Pressurizer,
        Subsystem::SteamGen,
        Subsystem::Turbine,
        Subsystem::Condenser,
        Subsystem::Grid,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn label(self) -> Text {
        match self {
            Subsystem::Safety => text!("Sécurités anti-SCRAM"),
            Subsystem::Rods => text!("Cœur : barres de contrôle"),
            Subsystem::Boron => text!("Chimie : bore"),
            Subsystem::Primary => text!("Circuit primaire : pompes"),
            Subsystem::Pressurizer => text!("Pressuriseur"),
            Subsystem::SteamGen => text!("Générateurs de vapeur"),
            Subsystem::Turbine => text!("Production : turbines"),
            Subsystem::Condenser => text!("Condenseur"),
            Subsystem::Grid => text!("Transformateur & bancs de résistances"),
        }
    }

    pub fn short(self) -> Text {
        match self {
            Subsystem::Safety => text!("Sécurités"),
            Subsystem::Rods => text!("Barres"),
            Subsystem::Boron => text!("Bore"),
            Subsystem::Primary => text!("Primaire"),
            Subsystem::Pressurizer => text!("Pressuriseur"),
            Subsystem::SteamGen => text!("GV"),
            Subsystem::Turbine => text!("Turbines"),
            Subsystem::Condenser => text!("Condenseur"),
            Subsystem::Grid => text!("Transfo"),
        }
    }

    /// Ce que fait le mode AUTO, en une phrase.
    pub fn description(self) -> Text {
        match self {
            Subsystem::Safety => {
                text!("Surveille en permanence. En AUTO : enfonce les barres par paliers si le cœur chauffe trop ou trop vite, \
                 pompes GV à fond si un GV se vide, vanne de décharge du pressuriseur en surpression.")
            }
            Subsystem::Rods => {
                text!("Conduit le cœur comme dans une vraie centrale, sur ton ordre : au démarrage, retrait des barres par \
                 paliers jusqu'à ce que le cœur chauffe, puis montée en température à vitesse limitée ; en puissance, \
                 maintien de la température (le réacteur suit la vapeur tirée par les turbines) ; à la mise à l'arrêt, \
                 attend que tu aies découplé les turbines, enfonce toutes les barres, puis refroidit le cœur avec pompes et \
                 condenseur à fond. Il ne redémarre jamais seul après un arrêt.")
            }
            Subsystem::Boron => {
                text!("Suit la phase, comme dans une vraie centrale : à l'arrêt, prépare la dose de bore ; au démarrage, \
                 dilue peu à peu si les barres sont hautes et que le cœur ne chauffe pas ; en puissance, amène le \
                 bore au niveau qui fait tenir le cœur le plus longtemps malgré le xénon, ou garde les barres dans la plage \
                 idéale, selon le réglage ; à l'arrêt suivant, remet la dose.")
            }
            Subsystem::Primary => text!("Règle la vitesse de chaque pompe primaire sur la vapeur que prend sa turbine. Hors production, l'amène à la vitesse réglée, en rampe douce."),
            Subsystem::Pressurizer => {
                text!("Le jeu tient déjà la pression avec son thermostat. En plus, en cas de surpression, ouvre \
                 la vanne de refroidissement (aspersion) puis la vanne de purge (évent), puis les referme.")
            }
            Subsystem::SteamGen => {
                text!("Suit la phase, comme dans une vraie centrale : niveau visé selon la phase (plus bas au démarrage, \
                 plus haut en baisse), pompe secondaire réglée sur la vapeur qui sort (trois éléments) et corrigée \
                 par le niveau, sauvegardes aux limites, évents fermés au démarrage et en production, ouverts en surpression.")
            }
            Subsystem::Turbine => {
                text!("Suit la phase, comme dans une vraie centrale : admission fermée tant que le réacteur n'est pas en \
                 puissance (la vapeur passe par le contournement au condenseur), puis montée en vitesse jusqu'à \
                 3 060 tr/min si le condenseur a son vide ; tu couples l'alternateur (synchroscope et disjoncteur), \
                 le pilote suit ensuite la demande du réseau en rampe ; à la mise à l'arrêt, il baisse la charge et \
                 te demande de découpler.")
            }
            Subsystem::Condenser => {
                text!("Suit la phase, comme dans une vraie centrale : niveau d'eau tenu par l'appoint (qui démarre tôt quand \
                 les GV se remplissent), pompe de circulation en marche avant la mise sous vide, vide fait avant que \
                 la vapeur arrive (pompe à vide à fond, éjecteur de démarrage sur la vapeur des GV), puis tenu en \
                 économie (éjecteur de fonctionnement sur la vapeur des turbines), rétention vidangée vers le condenseur.")
            }
            Subsystem::Grid => {
                text!("Surveille le poste électrique : disjoncteurs des alternateurs, charge des transformateurs (estimée) et bancs \
                 de résistances (capacité, puissance absorbée, température). En AUTO : garde l'interrupteur principal et les \
                 bancs en marche, et rebranche un banc resté débranché alors que son interrupteur est sur marche (coupé puis \
                 remis). Les disjoncteurs et les leviers des transformateurs restent à toi : le jeu ne les laisse pas commander.")
            }
        }
    }
}

/// Mode d'un sous-système.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// « OFF » à l'écran : le joueur garde la main, le pilote n'envoie rien.
    #[default]
    Manual,
    /// Le pilote calcule comme en AUTO et note ses commandes dans le journal, sans les envoyer.
    Trial,
    /// Le pilote régule et envoie ses commandes au jeu.
    Auto,
}

/// Mode de chaque sous-système (indexé par [`Subsystem::index`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modes(pub [Mode; SUBSYSTEMS]);

impl Modes {
    pub fn get(&self, s: Subsystem) -> Mode {
        self.0[s.index()]
    }
    pub fn set(&mut self, s: Subsystem, mode: Mode) {
        self.0[s.index()] = mode;
    }
    pub fn is_auto(&self, s: Subsystem) -> bool {
        self.get(s) == Mode::Auto
    }
    /// En AUTO ou en ESSAI : l'automatisme calcule.
    pub fn is_active(&self, s: Subsystem) -> bool {
        self.get(s) != Mode::Manual
    }
    pub fn any_active(&self) -> bool {
        self.0.iter().any(|m| *m != Mode::Manual)
    }
    pub fn all_manual(&mut self) {
        self.0 = [Mode::Manual; SUBSYSTEMS];
    }
    pub fn any_auto(&self) -> bool {
        self.0.contains(&Mode::Auto)
    }
}

/// Séparateur décimal utilisé dans les commandes envoyées au jeu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DecimalStyle {
    /// `65.5` (format attendu par le jeu d'après les bibliothèques existantes).
    #[default]
    Point,
    /// `65,5`
    Comma,
}

/// Écriture des booléens dans les commandes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BoolStyle {
    /// `True` / `False` (comme la bibliothèque NuCon, testée sur le jeu).
    #[default]
    Capitalized,
    /// `true` / `false`
    Lower,
    /// `1` / `0`
    Digit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandSettings {
    pub decimal: DecimalStyle,
    pub bools: BoolStyle,
    /// Vrai si le jeu compte la position des barres en « % d'insertion » (100 = enfoncées à fond).
    /// Constaté le 2026-12-17 : réacteur à l'arrêt avec RODS_POS_ACTUAL = 100.
    pub rods_100_is_inserted: bool,
}

impl Default for CommandSettings {
    fn default() -> Self {
        Self { decimal: DecimalStyle::Point, bools: BoolStyle::Capitalized, rods_100_is_inserted: true }
    }
}

/// Ordre donné au cœur depuis sa carte, comme un opérateur en salle de commande.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreOrder {
    /// Démarrer le réacteur (ou annuler une mise à l'arrêt en cours).
    Start,
    /// Mise à l'arrêt : attend que les turbines soient découplées, enfonce toutes les barres, puis
    /// refroidit. Cœur déjà arrêté mais encore chaud : le refroidit.
    Stop,
    /// Mise à l'arrêt sans attendre le découplage : toutes les barres enfoncées tout de suite.
    Insert,
    /// Arrêter le refroidissement et rester à l'arrêt, cœur chaud.
    KeepHot,
}

/// Dernier ordre donné au cœur, numéroté : le pilote applique chaque numéro une seule fois.
/// Jamais enregistré : au lancement, il n'y a aucun ordre en attente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CoreRequest {
    pub seq: u64,
    pub order: Option<CoreOrder>,
}

/// Ce que le joueur met en maintenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaintenanceTarget {
    /// Toute la centrale, cœur arrêté et froid.
    Plant,
    /// Un seul circuit (0 à 2), pendant que les autres produisent.
    Loop(usize),
}

impl MaintenanceTarget {
    /// Éléments que le pilote conduit pendant cette maintenance. Les sécurités n'en sont pas : elles
    /// veillent, dans le mode choisi par le joueur.
    pub fn elements(self) -> &'static [Subsystem] {
        match self {
            MaintenanceTarget::Plant => &[
                Subsystem::Rods,
                Subsystem::Boron,
                Subsystem::Primary,
                Subsystem::Pressurizer,
                Subsystem::SteamGen,
                Subsystem::Turbine,
                Subsystem::Condenser,
                Subsystem::Grid,
            ],
            MaintenanceTarget::Loop(_) => &[Subsystem::Primary, Subsystem::SteamGen, Subsystem::Turbine],
        }
    }
}

/// Dernière demande au mode maintenance, numérotée comme [`CoreRequest`] ; `None` : remettre en service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MaintenanceRequest {
    pub seq: u64,
    pub target: Option<MaintenanceTarget>,
}

/// Étapes en plus que le jeu n'exige pas pour réparer : au choix du joueur.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaintenanceSettings {
    /// Vider les circuits par leurs évents et leurs vidanges : turbines, GV, condenseur et cœur (demandé par
    /// l'auteur, donc par défaut). Chaque vanne se referme une fois son circuit à 0. Pour un seul circuit,
    /// sa turbine et son GV.
    pub empty_circuits: bool,
    /// Avec `empty_circuits` : vider aussi la réserve d'eau du cœur (CST), remplie au retour depuis le réservoir
    /// extérieur.
    pub empty_store: bool,
    /// Faire tomber la pression du circuit primaire (aspersion et évent du pressuriseur ouverts).
    pub depressurize: bool,
    /// Vider les générateurs de vapeur par leurs purges, refermées ensuite. Compris dans
    /// `empty_circuits`.
    pub drain: bool,
    /// Remonter le combustible hors du cœur.
    pub lift_fuel: bool,
    /// Remonter les barres à fond pour les changer. Le combustible est remonté avant, même sans `lift_fuel` : dans le
    /// jeu, il se rallume dès que ses barres sortent.
    pub lift_rods: bool,
    /// Vider la piscine du cœur à moitié, pour ouvrir une trappe et changer une cellule. Jamais sans cette option :
    /// une piscine pleine protège mieux le cœur, et la remise en service n'a rien à y remettre.
    pub half_pool: bool,
    #[serde(skip)]
    pub request: MaintenanceRequest,
}

impl Default for MaintenanceSettings {
    fn default() -> Self {
        Self { empty_circuits: true, empty_store: true, depressurize: false, drain: false, lift_fuel: false, lift_rods: false, half_pool: false, request: MaintenanceRequest::default() }
    }
}

impl MaintenanceSettings {
    pub fn enter(&mut self, target: MaintenanceTarget) {
        self.request = MaintenanceRequest { seq: self.request.seq.wrapping_add(1), target: Some(target) };
    }

    /// Remettre en service ce qui est en maintenance.
    pub fn leave(&mut self) {
        self.request = MaintenanceRequest { seq: self.request.seq.wrapping_add(1), target: None };
    }
}

/// Profil de démarrage du cœur, choisi sur sa carte : il règle ensemble l'approche de la
/// criticité, la vitesse de chauffe et la cadence de la dilution au démarrage.
///
/// Chaque profil a ses propres vitesses ([`StartupSpeeds`]), modifiables dans les réglages avancés du
/// cœur. Au départ, **Moyen** et **Rapide** vont 2 et 3 fois plus vite que **Lent**, le démarrage
/// d'avant les profils. Ce qui ne change pas, exprès : la limite de hausse de la chaleur demandée (pas
/// de pic de puissance, donc pas de surplus d'iode puis de xénon), les seuils de sécurité, la dose de
/// bore à l'arrêt (dans le jeu, le bore ne déplace pas la position d'allumage) et tout ce qui se passe
/// une fois en puissance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StartupProfile {
    #[default]
    Slow,
    Medium,
    Fast,
}

/// Profil de fonctionnement en production. **Normal** tient la température réglée. **Éco** garde le cœur aussi peu
/// chaud que les turbines le permettent : moins de vapeur perdue au condenseur, moins de xénon. **Puissance** tient
/// la température réglée, avec beaucoup de vapeur d'avance grâce aux pompes primaires : elles vont plus vite quand les
/// turbines en prennent beaucoup.
///
/// Puissance ne chauffe pas davantage : au-dessus de ≈ 361 °C (355 °C en difficulté avancée), le jeu demande un arrêt
/// d'urgence, à cause de la pression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OperatingProfile {
    Eco,
    #[default]
    Normal,
    Power,
}

impl OperatingProfile {
    pub const ALL: [OperatingProfile; 3] = [OperatingProfile::Eco, OperatingProfile::Normal, OperatingProfile::Power];

    pub fn label(self) -> Text {
        match self {
            OperatingProfile::Eco => text!("Éco"),
            OperatingProfile::Normal => text!("Normal"),
            OperatingProfile::Power => text!("Puissance"),
        }
    }
}

/// Réserve de vapeur gardée au contournement, profils Éco et Normal, puis Puissance (% d'ouverture : ≈ 6 MW par %
/// dans la partie de l'auteur).
const RESERVE_PCT: f64 = 10.0;
const POWER_RESERVE_PCT: f64 = 25.0;

/// Ce qu'un profil de fonctionnement demande à la centrale ([`Settings::plan`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OperatingPlan {
    pub profile: OperatingProfile,
    /// Température du cœur la plus basse et la plus haute (°C) : le pilote choisit entre les deux selon la vapeur
    /// qu'il faut ([`super::core_target`]). Égales : température fixe.
    pub core_min: f64,
    pub core_max: f64,
    /// Réserve de vapeur en cas de hausse de la demande (% d'ouverture du contournement).
    pub reserve_pct: f64,
    /// Les pompes primaires vont au moins à leur vitesse réglée, même si la turbine prend peu de vapeur
    /// ([`super::pump_speed`]).
    pub pumps_never_slower: bool,
}

impl OperatingPlan {
    /// Le pilote choisit la température du cœur.
    pub fn adapts_core(&self) -> bool {
        self.core_min < self.core_max
    }
}

/// Vitesse de chauffe plafonnée, profils Moyen et Rapide, à cette fraction du seuil de
/// l'insertion de sécurité (°C/s) : même en rattrapant un retard, le cœur reste loin de ce seuil.
const HEATUP_SAFETY_SHARE: f64 = 0.4;

impl StartupProfile {
    pub const ALL: [StartupProfile; 3] = [StartupProfile::Slow, StartupProfile::Medium, StartupProfile::Fast];

    pub fn label(self) -> Text {
        match self {
            StartupProfile::Slow => text!("Lent"),
            StartupProfile::Medium => text!("Moyen"),
            StartupProfile::Fast => text!("Rapide"),
        }
    }

    /// Accélération du démarrage par rapport au profil Lent, avant toute modification par le joueur.
    fn speed(self) -> f64 {
        match self {
            StartupProfile::Slow => 1.0,
            StartupProfile::Medium => 2.0,
            StartupProfile::Fast => 3.0,
        }
    }

    /// Attente entre deux à-coups de dilution au démarrage, en part de celle du profil Lent.
    fn dilution_wait_share(self) -> f64 {
        match self {
            StartupProfile::Slow => 1.0,
            StartupProfile::Medium => 0.75,
            StartupProfile::Fast => 0.5,
        }
    }

    /// Vitesses de ce profil avant toute modification, déduites de celles du profil Lent.
    fn speeds_from(self, slow: StartupSpeeds) -> StartupSpeeds {
        StartupSpeeds {
            heatup_rate: self.speed() * slow.heatup_rate,
            approach_rate: self.speed() * slow.approach_rate,
            dilution_wait_s: self.dilution_wait_share() * slow.dilution_wait_s,
        }
    }
}

/// Vitesses d'un profil de démarrage.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StartupSpeeds {
    /// Vitesse de chauffe visée (°C/s).
    pub heatup_rate: f64,
    /// Approche fine de la criticité (%/s).
    pub approach_rate: f64,
    /// Bore : attente après chaque à-coup de dilution au démarrage (s).
    pub dilution_wait_s: f64,
}

/// Profil Lent d'origine.
const SLOW_SPEEDS: StartupSpeeds = StartupSpeeds { heatup_rate: 0.25, approach_rate: 0.05, dilution_wait_s: 60.0 };

/// Réglages de démarrage en service, selon le profil choisi ([`Settings::startup`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StartupTuning {
    pub profile: StartupProfile,
    /// Vitesse de chauffe visée (°C/s).
    pub heatup_rate: f64,
    /// Approche fine de la criticité (%/s).
    pub approach_rate: f64,
    /// Secours sans CORE_FACTOR : observation après chaque palier (s).
    pub approach_wait_s: f64,
    /// Bore : attente après chaque à-coup de dilution au démarrage (s).
    pub dilution_wait_s: f64,
}

/// Barres de contrôle (boucle rapide). Les positions sont en % d'extraction : 0 = enfoncées, 100 = sorties.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RodsSettings {
    /// Température du cœur visée (°C).
    pub target_temp: f64,
    /// Température la plus basse du profil Éco (°C). Sous 324 °C, le panneau « Niveau opérationnel » du jeu passe de
    /// Normal à Faible (0,9 × 360 °C, lu dans le code du jeu ; c'est un affichage, sans autre effet) : l'auteur veut
    /// qu'Éco aille jusque-là. Nouveau nom (2026-12-31) : `eco_min_temp`, enregistré à 325 °C par la 0.1.18, n'est
    /// repris que si le joueur l'avait changé ([`Settings::load`]).
    pub eco_lowest_temp: f64,
    /// En puissance, vitesse maximale de la consigne effective quand la cible change (°C/s).
    pub temp_ramp: f64,
    /// Profil de démarrage : Lent, Moyen ou Rapide.
    pub startup_profile: StartupProfile,
    /// Démarrage, profil Lent : vitesse de chauffe du cœur (°C/s), comme la limite de chauffe d'un
    /// vrai REP. Ses deux autres vitesses sont `approach_rate` et `BoronSettings::startup_wait_s`.
    pub heatup_rate: f64,
    /// Vitesses du profil Moyen.
    pub medium_speeds: StartupSpeeds,
    /// Vitesses du profil Rapide.
    pub fast_speeds: StartupSpeeds,
    /// Démarrage : PID de la vitesse de chauffe. Sa sortie est la chaleur demandée au cœur
    /// (CORE_FACTOR) par °C/s d'écart, que le modèle du cœur traduit en position des barres.
    pub heatup_power_gains: PidGains,
    /// Mise à l'arrêt : une fois les barres enfoncées, refroidir le cœur jusqu'à ce que le jeu le dise
    /// froid (pompes primaires, circulation du condenseur et contournement à fond). Décoché : le cœur
    /// refroidit de lui-même, prêt à repartir.
    pub cool_down: bool,
    /// Pendant une rampe (chauffe ou baisse), la consigne ne s'écarte jamais de plus de cet écart
    /// de la température réelle : si le cœur ne suit pas, la rampe l'attend (°C).
    pub ramp_lead: f64,
    /// Démarrage : les barres sortent vite jusqu'à cette marge avant la position d'allumage prévue
    /// par le modèle du cœur (% d'insertion), puis finement.
    pub approach_margin: f64,
    /// Démarrage : vitesse de la sortie rapide (%/s ; le jeu limite de toute façon la vitesse des barres).
    pub approach_fast_rate: f64,
    /// Démarrage, profil Lent : vitesse de l'approche fine, près de la position d'allumage prévue
    /// (%/s). Le pilote s'arrête dès que le jeu annonce de la chaleur (CORE_FACTOR).
    pub approach_rate: f64,
    /// Secours si le jeu ne donne pas CORE_FACTOR : retrait par paliers de ce pas (% d'extraction).
    pub approach_increment: f64,
    /// Secours si le jeu ne donne pas CORE_FACTOR : observation du cœur après chaque palier (s).
    pub approach_wait_s: f64,
    /// Démarrage : exiger au moins une pompe primaire en marche avant de sortir les barres.
    pub require_primary_pumps: bool,
    /// Démarrage : comme la procédure du jeu, exiger pour chaque circuit en service sa pompe
    /// secondaire en marche et son GV au niveau de démarrage (60 %), et la circulation du condenseur.
    pub require_steam_loops: bool,
    /// Ordre en attente (bouton de la carte du cœur), jamais enregistré.
    #[serde(skip)]
    pub request: CoreRequest,
    /// PID de la température : chaleur demandée au cœur (CORE_FACTOR) par °C d'écart. Le modèle du
    /// cœur la traduit en position des barres, ce qui tient compte tout seul du bore et du xénon.
    pub power_gains: PidGains,
    /// Hausse maximale de la chaleur demandée (CORE_FACTOR par s). Le jeu compte un « pic de
    /// puissance » (plus d'iode, donc plus de xénon) au-delà de +0,5 d'un cycle de ~0,8 s à l'autre
    /// (+0,2 en difficulté avancée) : à 0,25 par s, on reste à 0,2 par cycle (le pilote se
    /// limite de lui-même à 0,15 par s en difficulté avancée).
    pub power_ramp: f64,
    /// Zone morte des barres : nouvel ordre seulement si la position voulue a bougé de plus (%).
    pub rod_deadband: f64,
    /// En maintien : pas de correction tant que le cœur est à moins de cet écart de sa consigne
    /// (°C). Évite que les barres oscillent d'un cran à l'autre autour de la consigne.
    pub temp_deadband: f64,
    /// Attente minimale entre deux mouvements des barres (s), sauf pour freiner nettement : pas de
    /// « claquement » continu des barres.
    pub rod_min_interval_s: f64,
    /// Plancher du régulateur : cette marge au-delà de la position d'allumage du cœur (% d'insertion).
    /// Plus bas, les barres n'ont plus d'effet (le cœur est éteint) : inutile d'y aller.
    pub onset_margin: f64,
    /// Modèle du cœur : l'apprendre en regardant le jeu (sinon il garde ce qu'il sait déjà).
    pub learn_model: bool,
    /// « Oublier le modèle appris », numéroté (jamais enregistré).
    #[serde(skip)]
    pub model_reset_seq: u64,
    /// Écart maximal entre la position demandée et la position réelle des barres (%) :
    /// les barres sont lentes, on ne demande jamais beaucoup plus loin.
    pub max_lead: f64,
    /// Plancher absolu du régulateur (% d'extraction) : 1 % = 99 % d'insertion. Il reste au-dessus
    /// du seuil « barres enfoncées à fond » de la phase Arrêt : seul un ordre d'arrêt (ou la
    /// sécurité) enfonce tout. Le plancher en service est en général plus haut : la position
    /// d'allumage du cœur plus `onset_margin`.
    pub regulation_floor: f64,
    pub max_extraction: f64,
    /// Secours sans CORE_FACTOR : vitesse de sortie des barres entre deux paliers (%/s).
    pub withdraw_rate: f64,
    /// Alerte si l'écart dépasse cette valeur pendant 30 s (°C).
    pub drift_alert: f64,
    /// En puissance : chercher la chaleur la plus basse qui tient la température ([`super::lowest_heat`]).
    pub lowest_heat: bool,
}

impl Default for RodsSettings {
    fn default() -> Self {
        Self {
            target_temp: 350.0,
            eco_lowest_temp: 320.0,
            temp_ramp: 0.2,
            startup_profile: StartupProfile::Slow,
            heatup_rate: SLOW_SPEEDS.heatup_rate,
            medium_speeds: StartupProfile::Medium.speeds_from(SLOW_SPEEDS),
            fast_speeds: StartupProfile::Fast.speeds_from(SLOW_SPEEDS),
            heatup_power_gains: PidGains { kp: 0.2, ki: 0.06, kd: 0.0, d_filter_s: 4.0 },
            cool_down: true,
            ramp_lead: 10.0,
            approach_margin: 0.8,
            approach_fast_rate: 2.0,
            approach_rate: SLOW_SPEEDS.approach_rate,
            approach_increment: 1.0,
            approach_wait_s: 20.0,
            require_primary_pumps: true,
            require_steam_loops: true,
            request: CoreRequest::default(),
            power_gains: PidGains { kp: 0.3, ki: 0.008, kd: 0.0, d_filter_s: 4.0 },
            power_ramp: 0.25,
            rod_deadband: 0.1,
            temp_deadband: 0.3,
            rod_min_interval_s: 3.0,
            onset_margin: 1.0,
            learn_model: true,
            model_reset_seq: 0,
            max_lead: 1.0,
            regulation_floor: 1.0,
            max_extraction: 95.0,
            withdraw_rate: 0.5,
            drift_alert: 15.0,
            lowest_heat: true,
        }
    }
}

impl RodsSettings {
    /// Donne un ordre au cœur (bouton de sa carte). Le pilote l'applique une seule fois.
    pub fn order(&mut self, order: CoreOrder) {
        self.request = CoreRequest { seq: self.request.seq.wrapping_add(1), order: Some(order) };
    }

    /// Oublie le modèle du cœur appris (il repart des valeurs mesurées chez l'auteur le 2026-12-17).
    pub fn reset_model(&mut self) {
        self.model_reset_seq = self.model_reset_seq.wrapping_add(1);
    }
}

/// Bore (boucle lente). Positions des barres en % d'extraction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoronSettings {
    /// Le pilote choisit le niveau de bore qui fait tenir le cœur le plus longtemps ([`super::xenon`]), à
    /// l'arrêt comme en puissance : la dose et la plage ci-dessous ne servent alors pas. Sans effet en
    /// difficulté Avancée, où le bore n'agit pas sur le xénon.
    pub auto_level: bool,
    /// En dessous : barres trop enfoncées → injection de bore.
    pub too_inserted: f64,
    /// Au-dessus : barres trop sorties → dilution.
    pub too_withdrawn: f64,
    /// Plage idéale où l'on arrête les corrections.
    pub band_low: f64,
    pub band_high: f64,
    /// Débit d'injection pendant un à-coup (CHEM_BORON_DOSAGE_ORDERED_RATE, g/min).
    pub inject_rate: f64,
    /// Durée d'un à-coup d'injection (s).
    pub inject_pulse_s: f64,
    /// Vitesse du filtre pendant un à-coup de dilution (CHEM_BORON_FILTER_ORDERED_SPEED, %).
    pub dilute_speed: f64,
    pub dilute_pulse_s: f64,
    /// Attente entre deux à-coups, le temps que les barres compensent (s).
    pub wait_s: f64,
    /// Vitesse du filtre hors dilution (%).
    pub filter_idle: f64,
    /// Pas d'injection au-dessus de cette concentration (ppm).
    pub max_ppm: f64,
    /// Pas d'à-coup si la température du cœur varie plus vite (°C/s).
    pub max_temp_rate: f64,
    /// À l'arrêt : préborication (ou reborication après la puissance) jusqu'à `shutdown_ppm`.
    pub shutdown_boration: bool,
    /// Dose de bore visée à l'arrêt, avant le démarrage (ppm). L'auteur démarre vers 700 ppm.
    pub shutdown_ppm: f64,
    /// L'injection à l'arrêt reprend si la concentration passe sous (dose − cet écart), en ppm.
    pub shutdown_band: f64,
    /// Débit d'injection à l'arrêt (CHEM_BORON_DOSAGE_ORDERED_RATE) : injection continue, sans
    /// risque puisque les barres sont enfoncées à fond.
    pub shutdown_inject_rate: f64,
    /// Au démarrage : dilution par à-coups tant que les barres sont hautes et que le cœur ne chauffe pas.
    pub startup_dilution: bool,
    /// Durée d'un à-coup de dilution au démarrage (s).
    pub startup_pulse_s: f64,
    /// Attente après chaque à-coup de dilution au démarrage, le temps de voir si le cœur chauffe (s).
    pub startup_wait_s: f64,
    /// Jamais de dilution au démarrage sous cette concentration (ppm).
    pub startup_min_ppm: f64,
}

impl Default for BoronSettings {
    fn default() -> Self {
        Self {
            auto_level: true,
            too_inserted: 40.0,
            too_withdrawn: 80.0,
            band_low: 60.0,
            band_high: 70.0,
            inject_rate: 20.0,
            inject_pulse_s: 5.0,
            dilute_speed: 40.0,
            dilute_pulse_s: 10.0,
            wait_s: 90.0,
            filter_idle: 0.0,
            max_ppm: 3000.0,
            max_temp_rate: 0.5,
            shutdown_boration: true,
            shutdown_ppm: 700.0,
            shutdown_band: 10.0,
            shutdown_inject_rate: 40.0,
            startup_dilution: true,
            startup_pulse_s: 15.0,
            startup_wait_s: SLOW_SPEEDS.dilution_wait_s,
            startup_min_ppm: 0.0,
        }
    }
}

/// Détection de la phase de conduite (arrêt, démarrage, puissance, baisse), commune à tous les automatismes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PhaseSettings {
    /// « En puissance » : cœur au-dessus de (température visée − cette marge), en °C.
    pub power_margin: f64,
    /// Une fois en puissance, on n'en sort que 10 °C plus bas (évite les allers-retours), en °C.
    pub power_hysteresis: f64,
    /// Puissance « stable » après ce temps (s) : le bore ne corrige qu'à partir de là.
    pub stable_delay_s: f64,
    /// Le cœur « chauffe » au-delà de cette vitesse (°C/s).
    pub heating_rate: f64,
}

impl Default for PhaseSettings {
    fn default() -> Self {
        Self { power_margin: 20.0, power_hysteresis: 10.0, stable_delay_s: 60.0, heating_rate: 0.05 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrimarySettings {
    /// Vitesse voulue des pompes primaires (%) ; avec `auto`, celle en dehors de la production, si la tuyauterie passe
    /// son débit.
    pub speed: f64,
    /// En production, le pilote règle la vitesse sur la vapeur que prennent les turbines
    /// ([`super::pump_speed`]), sans descendre sous `lowest_speed` (%).
    pub auto: bool,
    /// (`min_speed` jusqu'à la 0.1.21 : ses 20 % laissaient trop de débit à une grosse pompe.)
    pub lowest_speed: f64,
    /// Vitesse de la rampe (%/s).
    pub ramp: f64,
}

impl Default for PrimarySettings {
    fn default() -> Self {
        Self { speed: 50.0, auto: true, lowest_speed: 10.0, ramp: 2.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PressurizerSettings {
    /// Pression de service si le jeu ne la donne pas (bar).
    pub default_operative: f64,
    /// Ouverture de l'aspersion au-dessus de « service + x » (bar), fermeture sous « service + y ».
    pub spray_open_above: f64,
    pub spray_close_below: f64,
    /// Ouverture de l'évent au-dessus de « service + x » (bar), fermeture sous « service + y ».
    pub vent_open_above: f64,
    pub vent_close_below: f64,
    /// Alerte si la pression descend sous « service − x » (bar).
    pub low_alert: f64,
    /// Alerte si la pression dépasse « service + x » (bar).
    pub high_alert: f64,
}

impl Default for PressurizerSettings {
    fn default() -> Self {
        Self {
            default_operative: 160.0,
            spray_open_above: 4.0,
            spray_close_below: 1.0,
            vent_open_above: 10.0,
            vent_close_below: 4.0,
            low_alert: 10.0,
            high_alert: 10.0,
        }
    }
}

/// Générateurs de vapeur (GV), conduits par phase comme dans un REP et dans l'ordre du jeu : niveau
/// visé selon la phase (bande normale du jeu : 60-70 %), régulation « à trois éléments » (niveau +
/// débit de vapeur + débit d'eau) quand la vapeur part aux turbines, sauvegardes aux limites basse et
/// haute, évents et purges. Seuls les circuits en service sont conduits.
///
/// Nouveaux noms (2026-12-17) : les anciens niveaux enregistrés (50 / 45 / 55 %, limites 30-70 %,
/// remplissage limité à 25 % à l'arrêt) ne sont plus lus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SteamGenSettings {
    /// Niveau d'eau visé en puissance (% de la capacité). Le jeu vise 65 % (bande 60-70 %).
    pub target_power: f64,
    /// Niveau visé au démarrage : un peu plus bas, pour laisser la place au gonflement de l'eau
    /// quand la vapeur commence à partir vers les turbines (%).
    pub target_startup: f64,
    /// Niveau visé en baisse de puissance et à la mise à l'arrêt : un peu plus haut, pour compenser le
    /// tassement de l'eau quand la vapeur se coupe et garder de quoi évacuer la chaleur résiduelle (%).
    pub target_lowering: f64,
    /// Niveau visé à l'arrêt (%) : le GV d'un circuit en service est rempli avant le démarrage.
    pub target_shutdown: f64,
    /// Niveau minimal d'un GV en service pour démarrer le réacteur (%) : 60 % dans la procédure du jeu.
    pub ready_level: f64,
    /// Capacité d'un GV, en secours : le pilote prend le volume max que donne VALVE_PANEL_JSON
    /// (60 000) dès qu'il l'a lu (voir `plant::VesselVolumes`).
    pub capacity: f64,
    /// PID du niveau (% de pompe par % de niveau). Avec l'anticipation, il ne fait que corriger.
    pub gains: PidGains,
    /// Anticipation sur le débit de vapeur (régulation à trois éléments, comme dans un vrai REP) :
    /// la pompe apporte d'emblée autant d'eau qu'il sort de vapeur, le PID corrige le niveau.
    pub feedforward: bool,
    /// Coefficient de l'anticipation (1 = autant d'eau que de vapeur).
    pub ff_gain: f64,
    /// L'anticipation entre en jeu progressivement : pleine quand la vapeur qui sort du GV atteint
    /// cette part de son débit nominal (%, 50 dans le jeu de base). En dessous (démarrage), le niveau
    /// seul commande, comme sur la vanne de petit débit d'un vrai REP. Compté en vapeur et plus en %
    /// de pompe (`ff_full_above`, qui n'est plus lu) : avec une pompe améliorée, il fallait bien plus de
    /// vapeur pour que l'anticipation serve.
    pub ff_full_above_steam_pct: f64,
    pub min_speed: f64,
    pub max_speed: f64,
    /// Remplissage à l'arrêt : vitesse maximale des pompes (%). Les sauvegardes passent outre.
    pub fill_max_speed: f64,
    /// En puissance, la pompe ne descend jamais sous cette vitesse tant que de la vapeur sort (%),
    /// sauf si le GV est trop plein.
    pub power_min_speed: f64,
    /// Vitesse maximale de variation des pompes (%/s).
    pub rate: f64,
    /// Limite basse (%) : alerte, et la pompe est poussée jusqu'à 100 % à 10 points en dessous. Le
    /// jeu signale un danger sous 55 %.
    pub low_limit: f64,
    /// Limite haute (%) : alerte, et la pompe est réduite jusqu'à l'arrêt à 10 points au-dessus. Le
    /// jeu signale un danger au-dessus de 75 %.
    pub high_limit: f64,
    /// Évents : fermés au démarrage et en production (la pression doit monter et la vapeur aller aux
    /// turbines), ouverts en surpression puis refermés. À l'arrêt, le pilote n'y touche pas.
    pub vent_control: bool,
    /// Ouverture de l'évent au-delà de cette pression (bar), fermeture en dessous de `vent_close_below`.
    pub vent_open_above: f64,
    pub vent_close_below: f64,
    /// Pression visée dans les GV (bar) : tenue par le cœur et les turbines, affichée pour repère.
    pub pressure_target: f64,
    /// Alertes de pression en puissance (bar).
    pub pressure_low_alert: f64,
    /// Pression haute : 80 bar, comme l'ouverture de l'évent. Le cadran du jeu est vert jusqu'à
    /// ≈ 72 bar et rouge à partir de 96, son alarme sonne à 100 et le GV s'abîme au-delà de 105 ;
    /// avec un cœur à 350 °C, il reste vers 72 bar sans danger. L'API ne donne aucune de ces limites.
    /// Nouveau nom (2026-12-29) : l'ancien seuil enregistré (`pressure_high_alert`, 70 bar) n'est plus lu.
    pub high_pressure_alert: f64,
    /// Purge (VALVULA_DRAIN_EVA0x) d'un GV trop plein : ouverte au-delà de `drain_above` (%),
    /// refermée sous `drain_below` (%).
    pub drain_enabled: bool,
    pub drain_above: f64,
    pub drain_below: f64,
    /// Ouvrir les vannes motorisées du circuit secondaire en service (VALVULA_SALIDA_CONDENSADOR_0x,
    /// VALVULA_ENTRADA_CONDENSADOR_0x) si elles sont fermées, comme le fait le jeu à l'étape P11.
    pub open_loop_valves: bool,
}

impl Default for SteamGenSettings {
    fn default() -> Self {
        Self {
            target_power: 65.0,
            target_startup: 62.0,
            target_lowering: 67.0,
            target_shutdown: 65.0,
            ready_level: 60.0,
            capacity: 60_000.0,
            gains: PidGains { kp: 4.0, ki: 0.05, kd: 0.0, d_filter_s: 5.0 },
            feedforward: true,
            ff_gain: 1.0,
            ff_full_above_steam_pct: 25.0,
            min_speed: 0.0,
            max_speed: 100.0,
            fill_max_speed: 60.0,
            power_min_speed: 5.0,
            rate: 5.0,
            low_limit: 55.0,
            high_limit: 75.0,
            vent_control: true,
            vent_open_above: 80.0,
            vent_close_below: 70.0,
            pressure_target: 60.0,
            pressure_low_alert: 50.0,
            high_pressure_alert: 80.0,
            drain_enabled: true,
            drain_above: 82.0,
            drain_below: 72.0,
            open_loop_valves: true,
        }
    }
}

/// Événement « Demande totale » du jeu (EventoDemandaTotal, code lu le 18/12/2026) : pendant 1 à 3 jours
/// de jeu, la ville prend tout ce que la centrale produit, chaque MW est payé, et l'excédent au-delà
/// de la puissance installée rapporte double par tranche de 10 % (×2 à 110 %, ×4 à 120 %… ×16). Le jeu
/// cesse alors de dériver le surplus vers les bancs de résistances. L'API ne dit pas si l'événement est
/// en cours : le pilote le **repère** à ce signe (voir [`super::turbine`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TotalDemandMode {
    /// Jamais : la production suit la demande.
    Off,
    /// La production suit la demande, et passe au maximum tant que le pilote voit l'événement en cours
    /// (surplus que le jeu n'envoie plus aux bancs de résistances).
    #[default]
    Auto,
    /// Production au maximum tout de suite, événement repéré ou non.
    Forced,
}

impl TotalDemandMode {
    pub const ALL: [TotalDemandMode; 3] = [TotalDemandMode::Off, TotalDemandMode::Auto, TotalDemandMode::Forced];

    pub fn label(self) -> Text {
        match self {
            TotalDemandMode::Off => text!("Non"),
            TotalDemandMode::Auto => text!("Auto"),
            TotalDemandMode::Forced => text!("Forcé"),
        }
    }
}

/// Turbines et production, conduites par phase comme dans une vraie centrale.
///
/// Les anciens réglages enregistrés (`gains`, `bypass_auto`, `min_opening`, `steam_pressure_low`) ne sont plus lus : le
/// PID de puissance travaille maintenant turbine par turbine et le contournement est piloté par défaut.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TurbineSettings {
    /// Suivre la demande du réseau (POWER_DEMAND_MW) ; sinon, viser `target_mw`.
    pub follow_demand: bool,
    pub target_mw: f64,
    /// Marge au-dessus de la demande (%) : le réseau accepte jusqu'à +10 %, et il faut au moins
    /// 90 % de la demande sur l'heure. La vanne d'admission n'allant qu'au % près (≈ 6 MW par cran),
    /// le pilote prend le cran le plus proche de demande + marge parmi ceux qui restent au-dessus de
    /// la demande (plus la consommation de la centrale) : à faible demande, la marge réelle est
    /// souvent plus grande, le surplus part aux bancs de résistances.
    pub demand_margin_pct: f64,
    /// Événement « Demande totale » : Non, Auto (production au maximum quand le pilote le repère) ou Forcé.
    pub total_demand: TotalDemandMode,
    /// Pendant l'événement, production visée au plus à ce pourcentage de la puissance installée
    /// (POWER_MAX_THEORETICAL_PLANT_OUTPUT_MW, la base des primes du jeu), et chaque alternateur au plus
    /// à ce pourcentage de couple, jamais moins de 100 % (au-delà de 100 % de couple, le jeu use
    /// l'alternateur plus vite, en proportion). Toujours sous la capacité des transformateurs, lue dans
    /// le jeu.
    pub total_demand_limit_pct: f64,
    /// Montée de la production pendant l'événement, en % de la puissance des alternateurs couplés par
    /// seconde (0,25 %/s = 1 MW/s pour un alternateur de 400 MW, 3 MW/s pour trois) ; la baisse à la fin
    /// de l'événement est plus rapide (le surplus repart alors aux bancs de résistances). Remplace
    /// `total_demand_rise_mw_s` (MW/s fixes), qui n'est plus lu.
    pub total_demand_rise_pct_s: f64,
    /// Turbines que le pilote conduit (une case par turbine) ; décochée, il la laisse au joueur.
    pub in_service: [bool; 3],
    /// Vitesse maximale de la consigne de production de chaque turbine couplée, en % de son
    /// alternateur par seconde (0,5 %/s = 2 MW/s pour un alternateur de 400 MW), en montée comme en
    /// baisse : la centrale suit la demande aussi vite quelle que soit sa taille. Remplace `ramp_mw_s`
    /// (MW/s pour toute la centrale), qui n'est plus lu.
    pub ramp_pct_s: f64,
    /// PID production d'une turbine (MW) → admission (MSCV, %).
    pub power_gains: PidGains,
    pub max_opening: f64,
    /// Vitesse maximale des vannes d'admission en charge (%/s).
    pub rate: f64,
    /// Charge minimale d'une turbine couplée (MW) : en dessous, l'alternateur tirerait sur le réseau.
    /// Garde-fou : le pilote garde de toute façon le couple plancher (4 %) de l'alternateur annoncé par
    /// le jeu ou mesuré (16 MW pour 400 MW, 22 MW pour 560 MW).
    pub min_load_mw: f64,
    /// Sous cette pression dans un GV (bar), on n'ouvre plus l'admission (il manque de vapeur), et
    /// une turbine en montée en vitesse est arrêtée.
    pub min_steam_pressure: f64,
    /// Alerte si l'écart dépasse ce pourcentage de la consigne pendant 60 s.
    pub drift_alert_pct: f64,
    /// Pression d'un GV (bar) à partir de laquelle on lance sa turbine (vapeur assez chaude et abondante).
    pub roll_pressure: f64,
    /// Vitesse de synchronisation (tr/min) : 3 060 dans le jeu.
    pub sync_rpm: f64,
    /// Accélération pendant la montée en vitesse (tr/min par seconde).
    pub roll_rate: f64,
    /// Admission maximale pendant la montée en vitesse (%).
    pub roll_max_opening: f64,
    /// Vitesse maximale des vannes d'admission pendant la montée en vitesse (%/s).
    pub roll_valve_rate: f64,
    /// Couple maximal pendant la montée en vitesse (%), jamais sous le plancher de 5 %. Dans le jeu, un
    /// alternateur découplé produit déjà 400 MW × couple × vitesse / 3 060, qui ne peuvent aller que
    /// dans les bancs de résistances : à 30-37 % de couple, la turbine 1 en a envoyé jusqu'à 100 MW
    /// (17/12, 23h53). Plus bas = moins de MW pendant la montée, mais montée plus lente (≈ 0,6 tr/min
    /// par seconde et par % de couple). L'autopilote du jeu monte entre 6 et 12 %. La capacité des
    /// bancs de résistances bride en plus (voir `resistor_share_pct`).
    pub roll_torque_max: f64,
    /// Part de la capacité des bancs de résistances (RES_ABSORPTION_CAPACITY_MW, %) que les
    /// alternateurs découplés peuvent y envoyer pendant la montée en vitesse : l'admission est bridée
    /// sur la puissance mesurée. 80 % comme l'autopilote du jeu ; au-delà de 100 %, le jeu use
    /// l'alternateur.
    pub resistor_share_pct: f64,
    /// PID vitesse (tr/min) → admission (%), turbine découplée. Réglé sur le jeu (17/12/2026) : une
    /// turbine y gagne ≈ 1 tr/min par seconde et par % d'admission, dix fois plus que dans l'ancien faux
    /// jeu. Les anciens gains (`speed_gains`, 0,4 et 0,004) faisaient osciller : ils sont ignorés.
    pub roll_gains: PidGains,
    /// Écart de vitesse (tr/min) dans lequel la turbine est prête à coupler.
    pub sync_band: f64,
    /// Contournement (bypass) vers le condenseur piloté : il tient la pression des GV sous
    /// `steam_pressure_max` (démarrage, baisse, perte de charge), seulement si le condenseur peut la recevoir.
    pub bypass_control: bool,
    pub steam_pressure_max: f64,
    pub bypass_gains: PidGains,
    /// Survitesse d'une turbine découplée (tr/min) : admission fermée d'un coup.
    pub overspeed_rpm: f64,
    /// Déclenchement des turbines (STEAM_TURBINE_TRIP) au-delà de `trip_rpm`, en dernier recours.
    pub trip_enabled: bool,
    pub trip_rpm: f64,
    /// Réarmement demandé après un déclenchement (numéroté, jamais enregistré).
    #[serde(skip)]
    pub rearm_seq: u64,
}

impl Default for TurbineSettings {
    fn default() -> Self {
        Self {
            follow_demand: true,
            target_mw: 300.0,
            demand_margin_pct: 2.0,
            total_demand: TotalDemandMode::Auto,
            total_demand_limit_pct: 100.0,
            total_demand_rise_pct_s: 0.25,
            in_service: [true; 3],
            ramp_pct_s: 0.5,
            power_gains: PidGains { kp: 0.1, ki: 0.03, kd: 0.0, d_filter_s: 5.0 },
            max_opening: 100.0,
            rate: 2.0,
            min_load_mw: 5.0,
            min_steam_pressure: 45.0,
            drift_alert_pct: 10.0,
            roll_pressure: 50.0,
            sync_rpm: 3060.0,
            roll_rate: 10.0,
            roll_max_opening: 20.0,
            roll_valve_rate: 1.0,
            roll_torque_max: 15.0,
            resistor_share_pct: 80.0,
            roll_gains: PidGains { kp: 0.1, ki: 0.002, kd: 0.0, d_filter_s: 5.0 },
            sync_band: 10.0,
            bypass_control: true,
            steam_pressure_max: 65.0,
            bypass_gains: PidGains { kp: 2.0, ki: 0.2, kd: 0.0, d_filter_s: 5.0 },
            overspeed_rpm: 3150.0,
            trip_enabled: true,
            trip_rpm: 3300.0,
            rearm_seq: 0,
        }
    }
}

impl TurbineSettings {
    /// Le joueur réarme les turbines après un déclenchement.
    pub fn rearm(&mut self) {
        self.rearm_seq = self.rearm_seq.wrapping_add(1);
    }
}

/// Condenseur, conduit dans l'ordre de la procédure de démarrage du jeu (voir [`super::condenser`]).
///
/// Nouveaux noms (2026-12-17) : les anciens réglages du vide (vide gardé à froid, seuils 97 / 99 %,
/// éjecteur de démarrage à 100 %, vidange de la rétention par la vanne de retour) ne sont plus lus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CondenserSettings {
    /// Température visée du condenseur (°C) : plus froid = meilleur vide, mais une eau trop froide
    /// retourne aux GV : la pompe de circulation ralentit quand le condenseur est froid.
    pub temp_target: f64,
    pub circ_gains: PidGains,
    /// Vitesse minimale de la pompe de circulation dès qu'un circuit est en service (%) : 33 % dans
    /// la procédure du jeu (étape P6). En production, vaut pour une pompe d'origine : une plus forte tourne moins
    /// vite, pour le même débit ([`super::circulation`]).
    pub circ_min_speed: f64,
    /// Vide établi (« vide opérationnel » du jeu) quand la pression du condenseur descend à cette
    /// valeur (bar) : pompe à vide en OPERATIONAL, condenseur prêt pour la vapeur. 0,1 bar dans le jeu.
    pub vacuum_ready_pressure: f64,
    /// Vide perdu au-dessus de cette pression (bar) : pompe à vide de nouveau en STARTUP.
    pub vacuum_lost_pressure: f64,
    /// Commande de la pompe à vide en booléen (`True` / `False`) au lieu du texte `START` / `STOP`.
    pub vacuum_pump_bool: bool,
    /// Pilotage des éjecteurs (vannes motrices SMSI, vapeur des GV, et OMSI, vapeur des turbines) :
    /// ils remplissent le réservoir de rétention dont la pompe à vide tire son eau.
    pub ejectors: bool,
    /// Pression minimale d'un GV en service pour alimenter l'éjecteur de démarrage (SMSI) (bar).
    pub smsi_steam_min: f64,
    /// Ouverture de la SMSI pendant le remplissage de la rétention, pompe à vide arrêtée (%) : 100 %
    /// dans le jeu (étape P12_C2).
    pub smsi_fill_opening: f64,
    /// Ouverture maximale de la SMSI pendant la régulation de la rétention (%) : 50 % dans le jeu.
    pub smsi_max: f64,
    /// Contournement des turbines ouvert au moins à cette valeur (%) pour une SMSI grande ouverte,
    /// au prorata de son ouverture. Dans le jeu, la SMSI prend sa vapeur sur la ligne du
    /// contournement : fermé, la vapeur des GV n'arrive pas à l'éjecteur et le vide ne se fait pas
    /// (partie du 17/12 à 22h44). Appliqué par les turbines en AUTO, même sans vide.
    pub smsi_bypass_opening: f64,
    /// OMSI (vapeur des turbines) : ouverture de base une fois le vide établi (30 % dans le jeu),
    /// minimale (15 %), et maximale tant que le vide n'est pas établi (60 %).
    pub omsi_base: f64,
    pub omsi_min: f64,
    pub omsi_max: f64,
    /// Capacité du réservoir de rétention, en secours (le jeu la donne : 2 000 dans VALVE_PANEL_JSON).
    pub retention_capacity: f64,
    /// Rétention nécessaire avant de démarrer la pompe à vide (%) : 45 % dans le jeu (étape P12_C2).
    pub retention_start: f64,
    /// Rétention visée pendant que la pompe à vide tourne (%) : 50 % dans le régulateur du jeu.
    pub retention_target: f64,
    /// Sous ce niveau de rétention, la pompe à vide est arrêtée (elle tournerait à sec) et
    /// redémarre quand la rétention est revenue à `retention_start` (%). Le jeu prévient sous 25 %.
    pub retention_stop: f64,
    /// PID niveau de la rétention → vapeur motrice des éjecteurs (% de vanne par % de niveau).
    pub retention_gains: PidGains,
    /// Appoint d'eau (pompe de transfert du condenseur FREIGHT_PUMP_CONDENSER) par seuils.
    pub makeup_enabled: bool,
    /// Capacité du condenseur, en secours (le jeu la donne : 360 000 dans VALVE_PANEL_JSON).
    pub capacity: f64,
    /// Appoint en marche sous ce niveau (%), arrêté au-dessus de `makeup_off_above`. Il démarre
    /// aussi plus tôt quand les GV vont encore puiser de l'eau (remplissage à l'arrêt à froid).
    pub makeup_on_below: f64,
    pub makeup_off_above: f64,
    /// Purge (vanne VALVULA_PURGA_C2_01) quand le niveau est trop haut.
    pub purge_enabled: bool,
    pub purge_open_above: f64,
    pub purge_close_below: f64,
    /// Plage normale du niveau (%) : alerte en dehors.
    pub level_low_alert: f64,
    pub level_high_alert: f64,
    /// Alerte si le vide passe sous cette valeur alors que les turbines produisent (%) ; les
    /// turbines se déchargent s'il y reste.
    pub vacuum_low_alert: f64,
}

impl Default for CondenserSettings {
    fn default() -> Self {
        Self {
            temp_target: 40.0,
            circ_gains: PidGains { kp: 4.0, ki: 0.1, kd: 0.0, d_filter_s: 5.0 },
            circ_min_speed: 33.0,
            vacuum_ready_pressure: 0.1,
            vacuum_lost_pressure: 0.2,
            vacuum_pump_bool: false,
            ejectors: true,
            smsi_steam_min: 5.0,
            smsi_fill_opening: 100.0,
            smsi_max: 50.0,
            smsi_bypass_opening: 25.0,
            omsi_base: 30.0,
            omsi_min: 15.0,
            omsi_max: 60.0,
            retention_capacity: 2000.0,
            retention_start: 45.0,
            retention_target: 50.0,
            retention_stop: 20.0,
            retention_gains: PidGains { kp: 2.0, ki: 0.002, kd: 0.0, d_filter_s: 5.0 },
            makeup_enabled: true,
            capacity: 360_000.0,
            makeup_on_below: 45.0,
            makeup_off_above: 60.0,
            purge_enabled: true,
            purge_open_above: 70.0,
            purge_close_below: 62.0,
            level_low_alert: 35.0,
            level_high_alert: 65.0,
            vacuum_low_alert: 90.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SafetySettings {
    /// Alarme (rouge) au-dessus de cette température du cœur (°C). Cadran du jeu : vert ~300-400 °C.
    /// Seuils voulus par l'auteur le 2026-12-17 : alarme 390 °C, SCRAM 420 °C. Nouveaux noms : les
    /// anciens seuils enregistrés (420 / 450 / 550 °C) ne sont plus lus.
    pub alarm_temp: f64,
    /// Action (insertion des barres par paliers, au-delà du plancher du régulateur) au-dessus de
    /// cette température (°C).
    pub action_temp: f64,
    /// SCRAM automatique (bouton CORE_SCRAM_BUTTON du jeu) à cette température (°C), si l'option est
    /// cochée et les sécurités en AUTO. Les trois seuils sont réglables en degrés dans l'interface.
    pub scram_temp: f64,
    /// Action si la température monte plus vite que cela (°C/s).
    pub temp_rate_act: f64,
    /// Palier d'insertion (% d'extraction retiré à chaque fois).
    pub insert_step: f64,
    /// Intervalle entre deux paliers (s).
    pub insert_interval_s: f64,
    /// Alerte si la pression du cœur dépasse cette valeur (bar) : rouge au-dessus de 256 sur le cadran.
    pub core_pressure_alert: f64,
    /// Vanne de décharge du pressuriseur : ouverture au-dessus de « service + x » (bar), fermeture sous « service + y ».
    pub relief_open_above: f64,
    pub relief_close_below: f64,
    /// Niveau GV sous lequel la pompe secondaire est forcée à 100 % (%).
    pub sg_low_level: f64,
    /// Insérer les barres par paliers dès que le jeu affiche une alarme de température.
    pub act_on_game_alarm: bool,
    /// SCRAM automatique en dernier recours (coché par défaut depuis le 2026-12-17).
    pub auto_scram: bool,
}

impl Default for SafetySettings {
    fn default() -> Self {
        Self {
            alarm_temp: 390.0,
            action_temp: 400.0,
            scram_temp: 420.0,
            temp_rate_act: 2.0,
            insert_step: 5.0,
            insert_interval_s: 10.0,
            core_pressure_alert: 250.0,
            relief_open_above: 20.0,
            relief_close_below: 8.0,
            sg_low_level: 20.0,
            act_on_game_alarm: true,
            auto_scram: true,
        }
    }
}

/// Comment le pilote tient compte des améliorations d'un groupe de composants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Adapt {
    /// Facteur mesuré en marche (ou tiré de la capacité annoncée par le jeu).
    #[default]
    Measured,
    /// Facteur imposé par le joueur.
    Manual,
    /// Améliorations ignorées : réglages d'origine.
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adaptation {
    pub mode: Adapt,
    /// Facteur à la main (2 = composant deux fois plus fort), utilisé en mode [`Adapt::Manual`].
    pub factor: f64,
}

impl Default for Adaptation {
    fn default() -> Self {
        Self { mode: Adapt::Measured, factor: 1.0 }
    }
}

/// Composants améliorés (voir `control/components.rs`) : le pilote mesure l'effet de chaque
/// actionneur et adapte ses réglages ; le joueur peut imposer un facteur ou ignorer les améliorations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComponentSettings {
    /// Pompes secondaires (GV) : PID du niveau divisé par le facteur.
    pub sg_pumps: Adaptation,
    /// Turbines : PID de puissance et de vitesse divisés par le facteur.
    pub turbines: Adaptation,
    /// Pompes primaires : facteur d'après la capacité annoncée par le jeu.
    pub primary_pumps: Adaptation,
    /// Pompes primaires améliorées : garder le débit d'origine (vitesse visée divisée par le facteur).
    /// Décoché par défaut : plus de débit primaire refroidit mieux le cœur, sans gêner la régulation.
    pub keep_primary_flow: bool,
    /// Pompe de dosage du bore : durée des injections divisée par le facteur.
    pub dosing: Adaptation,
    /// Filtration du bore : durée des dilutions divisée par le facteur.
    pub filter: Adaptation,
    /// Pompe de circulation du condenseur : facteur d'après la capacité annoncée par le jeu, pour sa vitesse et le PID
    /// de la température. (`condenser`, un nombre réglé à la main, jusqu'à la 0.1.22.)
    pub circulation: Adaptation,
    /// « Prendre l'état actuel comme référence », numéroté (jamais enregistré).
    #[serde(skip)]
    pub recalibrate_seq: u64,
}

impl Default for ComponentSettings {
    fn default() -> Self {
        Self {
            sg_pumps: Adaptation::default(),
            turbines: Adaptation::default(),
            primary_pumps: Adaptation::default(),
            keep_primary_flow: false,
            dosing: Adaptation::default(),
            filter: Adaptation::default(),
            circulation: Adaptation::default(),
            recalibrate_seq: 0,
        }
    }
}

impl ComponentSettings {
    /// L'état actuel des composants devient la référence (facteurs remis à ×1).
    pub fn recalibrate(&mut self) {
        self.recalibrate_seq = self.recalibrate_seq.wrapping_add(1);
    }
}

/// Poste électrique : bancs de résistances et transformateurs. Le jeu donne la capacité branchée des
/// bancs, ce qu'ils absorbent et l'état de chaque banc ; la capacité nominale des bancs et des
/// transformateurs est lue dans son inventaire ([`super::inventory`]). Les capacités réglées ici ne
/// servent qu'en secours, tant que le jeu ne les a pas données.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GridSettings {
    /// Capacité nominale d'un banc de résistances (MW) : classe A 90, B 120, C 250, +10 % par amélioration.
    pub bank_nominal_mw: f64,
    /// En AUTO : rebrancher un banc resté débranché alors que son interrupteur est sur marche.
    pub rearm: bool,
    /// Le banc doit rester débranché ce temps (s de jeu) avant un réarmement.
    pub rearm_after_s: f64,
    /// Réarmements essayés par banc avant de le signaler.
    pub rearm_attempts: u32,
    /// Alerte si les bancs absorbent plus que ce pourcentage de leur capacité branchée pendant 20 s.
    pub load_alert_pct: f64,
    /// Transformateurs installés, en secours (0 : ni estimation de leur charge, ni limite). D'origine, le
    /// transformateur du début d'une partie. Remplace `transformer_count` et `transformer_mw`, qui ne
    /// sont plus lus : leur valeur d'origine (3 × 350 MW) laissait surcharger une petite centrale.
    pub transformer_fallback_count: u32,
    /// Capacité d'un transformateur (MW), en secours : classe A 150, B 250, C 350, +10 % par amélioration.
    pub transformer_fallback_mw: f64,
    /// Alerte si la charge estimée des transformateurs dépasse ce pourcentage pendant 30 s (le jeu
    /// les abîme au-delà de 120 %).
    pub transformer_alert_pct: f64,
}

impl Default for GridSettings {
    fn default() -> Self {
        Self {
            bank_nominal_mw: 250.0,
            rearm: true,
            rearm_after_s: 10.0,
            rearm_attempts: 2,
            load_alert_pct: 90.0,
            transformer_fallback_count: 1,
            transformer_fallback_mw: 150.0,
            transformer_alert_pct: 100.0,
        }
    }
}

/// Journal complet (`data/journaux/journal_*.jsonl.gz`, voir `telemetry/journal.rs`) : toutes les
/// variables du jeu, l'état du pilote et ses commandes, pour analyser une partie après coup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JournalSettings {
    /// Enregistrer le journal complet.
    pub enabled: bool,
    /// Une ligne toutes les `interval_s` secondes de jeu (0 = à chaque lecture du jeu). Les
    /// commandes, changements de réglages, de phase, la pause et la liaison sont notés à part, à l'instant près.
    pub interval_s: f64,
    /// Pendant une alerte critique, une ligne à chaque lecture (pour voir un incident en détail).
    pub every_read_on_alert: bool,
    /// Taille maximale d'un fichier (Mo, compressé) : au-delà, le journal continue dans un nouveau fichier.
    pub max_file_mb: f64,
    /// Place maximale de tous les journaux complets (Mo) : au-delà, les plus anciens sont effacés.
    pub max_total_mb: f64,
}

impl Default for JournalSettings {
    fn default() -> Self {
        Self { enabled: true, interval_s: 0.5, every_read_on_alert: true, max_file_mb: 25.0, max_total_mb: 2000.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Jamais enregistré : tout repart en MANUEL au lancement.
    #[serde(skip)]
    pub modes: Modes,
    /// Langue de l'écran, l'anglais au premier lancement (les journaux restent en français).
    pub language: Lang,
    /// Profil de fonctionnement de la centrale en production.
    pub profile: OperatingProfile,
    pub commands: CommandSettings,
    pub phase: PhaseSettings,
    pub rods: RodsSettings,
    pub boron: BoronSettings,
    pub primary: PrimarySettings,
    pub pressurizer: PressurizerSettings,
    pub steam_gen: SteamGenSettings,
    pub turbine: TurbineSettings,
    pub condenser: CondenserSettings,
    pub grid: GridSettings,
    pub safety: SafetySettings,
    pub components: ComponentSettings,
    pub maintenance: MaintenanceSettings,
    pub journal: JournalSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            modes: Modes::default(),
            language: Lang::default(),
            profile: OperatingProfile::default(),
            commands: CommandSettings::default(),
            phase: PhaseSettings::default(),
            rods: RodsSettings::default(),
            boron: BoronSettings::default(),
            primary: PrimarySettings::default(),
            pressurizer: PressurizerSettings::default(),
            steam_gen: SteamGenSettings::default(),
            turbine: TurbineSettings::default(),
            condenser: CondenserSettings::default(),
            grid: GridSettings::default(),
            safety: SafetySettings::default(),
            components: ComponentSettings::default(),
            maintenance: MaintenanceSettings::default(),
            journal: JournalSettings::default(),
        }
    }
}

impl Settings {
    /// Met la centrale ou un circuit en maintenance, ses éléments en AUTO. Pour la centrale, le cœur
    /// s'arrête et refroidit d'abord.
    pub fn enter_maintenance(&mut self, target: MaintenanceTarget) {
        self.maintenance.enter(target);
        for &sub in target.elements() {
            self.modes.set(sub, Mode::Auto);
        }
        if target == MaintenanceTarget::Plant {
            self.rods.order(CoreOrder::Stop);
        }
    }

    /// Remet en service une centrale restée arrêtée après une maintenance que ce pilote n'a pas menée :
    /// au lancement tout est sur OFF, les éléments à relancer passent en AUTO.
    pub fn recover_from_maintenance(&mut self) {
        self.maintenance.leave();
        for sub in [Subsystem::Rods, Subsystem::Primary, Subsystem::SteamGen, Subsystem::Turbine, Subsystem::Condenser] {
            self.modes.set(sub, Mode::Auto);
        }
    }

    /// Ce que le profil de fonctionnement choisi demande à la centrale en production.
    pub fn plan(&self) -> OperatingPlan {
        self.plan_with(self.profile)
    }

    /// Ce que demande un profil de fonctionnement. Tout ce qui dépend du profil se décide ici.
    pub fn plan_with(&self, profile: OperatingProfile) -> OperatingPlan {
        let target = self.rods.target_temp;
        let (core_min, reserve_pct) = match profile {
            OperatingProfile::Eco => (self.rods.eco_lowest_temp.min(target), RESERVE_PCT),
            OperatingProfile::Normal => (target, RESERVE_PCT),
            OperatingProfile::Power => (target, POWER_RESERVE_PCT),
        };
        OperatingPlan { profile, core_min, core_max: target, reserve_pct, pumps_never_slower: profile == OperatingProfile::Power }
    }

    /// Réglages de démarrage selon le profil choisi sur la carte du cœur.
    pub fn startup(&self) -> StartupTuning {
        self.startup_with(self.rods.startup_profile)
    }

    /// Réglages de démarrage que donne un profil.
    pub fn startup_with(&self, profile: StartupProfile) -> StartupTuning {
        let r = &self.rods;
        let speeds = match profile {
            StartupProfile::Slow => self.slow_speeds(),
            StartupProfile::Medium => r.medium_speeds,
            StartupProfile::Fast => r.fast_speeds,
        };
        let limit = if profile == StartupProfile::Slow { f64::INFINITY } else { self.heatup_limit() };
        StartupTuning {
            profile,
            heatup_rate: speeds.heatup_rate.min(limit),
            approach_rate: speeds.approach_rate,
            approach_wait_s: r.approach_wait_s / profile.speed(),
            dilution_wait_s: speeds.dilution_wait_s,
        }
    }

    /// Vitesse de chauffe la plus haute des profils Moyen et Rapide (°C/s) : 40 % du seuil de l'insertion
    /// de sécurité (0,8 °C/s pour 2 °C/s), sans descendre sous celle du profil Lent.
    pub fn heatup_limit(&self) -> f64 {
        (HEATUP_SAFETY_SHARE * self.safety.temp_rate_act).max(self.rods.heatup_rate)
    }

    fn slow_speeds(&self) -> StartupSpeeds {
        StartupSpeeds {
            heatup_rate: self.rods.heatup_rate,
            approach_rate: self.rods.approach_rate,
            dilution_wait_s: self.boron.startup_wait_s,
        }
    }

    /// Remet de l'ordre dans des seuils incohérents (ex. plage idéale du bore hors des seuils d'action).
    pub fn sanitize(&mut self) {
        let b = &mut self.boron;
        b.band_low = b.band_low.max(b.too_inserted);
        b.band_high = b.band_high.max(b.band_low);
        b.too_withdrawn = b.too_withdrawn.max(b.band_high);
        b.shutdown_ppm = b.shutdown_ppm.clamp_safe(0.0, b.max_ppm.max(0.0));
        b.shutdown_band = b.shutdown_band.max(0.0);
        b.startup_min_ppm = b.startup_min_ppm.max(0.0);
        b.startup_pulse_s = b.startup_pulse_s.max(0.5);
        let ph = &mut self.phase;
        ph.power_margin = ph.power_margin.max(0.0);
        ph.power_hysteresis = ph.power_hysteresis.max(0.0);
        ph.stable_delay_s = ph.stable_delay_s.max(0.0);
        ph.heating_rate = ph.heating_rate.max(0.0);
        // Le jeu demande l'arrêt d'urgence sous 7,5 % (10 % en difficulté avancée).
        self.primary.lowest_speed = self.primary.lowest_speed.clamp(10.0, 100.0);
        let r = &mut self.rods;
        r.regulation_floor = r.regulation_floor.clamp(SHUTDOWN_EXTRACTION + 0.5, 50.0);
        r.max_extraction = r.max_extraction.max(r.regulation_floor);
        r.max_lead = r.max_lead.max(0.1);
        r.approach_margin = r.approach_margin.clamp(0.0, 20.0);
        r.approach_fast_rate = r.approach_fast_rate.max(0.05);
        r.approach_rate = r.approach_rate.clamp(0.005, 5.0);
        r.power_ramp = r.power_ramp.max(0.005);
        r.rod_deadband = r.rod_deadband.clamp(0.0, 5.0);
        r.temp_deadband = r.temp_deadband.clamp(0.0, 10.0);
        r.rod_min_interval_s = r.rod_min_interval_s.clamp(0.0, 120.0);
        r.onset_margin = r.onset_margin.clamp(0.1, 20.0);
        r.heatup_rate = r.heatup_rate.max(0.01);
        for speeds in [&mut r.medium_speeds, &mut r.fast_speeds] {
            speeds.heatup_rate = speeds.heatup_rate.max(0.01);
            speeds.approach_rate = speeds.approach_rate.clamp(0.005, 5.0);
            speeds.dilution_wait_s = speeds.dilution_wait_s.max(0.0);
        }
        r.ramp_lead = r.ramp_lead.max(1.0);
        r.eco_lowest_temp = r.eco_lowest_temp.clamp_safe(200.0, 700.0);
        r.approach_increment = r.approach_increment.clamp(0.2, 50.0);
        r.approach_wait_s = r.approach_wait_s.max(0.0);
        let pz = &mut self.pressurizer;
        pz.spray_close_below = pz.spray_close_below.min(pz.spray_open_above);
        pz.vent_close_below = pz.vent_close_below.min(pz.vent_open_above);
        let sg = &mut self.steam_gen;
        sg.max_speed = sg.max_speed.max(sg.min_speed);
        sg.fill_max_speed = sg.fill_max_speed.clamp_safe(sg.min_speed, sg.max_speed);
        sg.power_min_speed = sg.power_min_speed.clamp_safe(sg.min_speed, sg.max_speed);
        sg.high_limit = sg.high_limit.max(sg.low_limit + 1.0);
        sg.ff_gain = sg.ff_gain.max(0.0);
        sg.ff_full_above_steam_pct = sg.ff_full_above_steam_pct.clamp_safe(1.0, 100.0);
        sg.vent_close_below = sg.vent_close_below.min(sg.vent_open_above - 1.0);
        sg.high_pressure_alert = sg.high_pressure_alert.max(sg.pressure_low_alert);
        sg.drain_above = sg.drain_above.max(sg.high_limit);
        sg.drain_below = sg.drain_below.min(sg.drain_above - 1.0);
        let t = &mut self.turbine;
        t.max_opening = t.max_opening.clamp(1.0, 100.0);
        t.demand_margin_pct = t.demand_margin_pct.clamp(0.0, 10.0);
        // Au-delà de 150 %, la prime du jeu ne monte plus (×16 dès 140 %) et l'alternateur s'use 1,5 fois
        // plus vite.
        t.total_demand_limit_pct = t.total_demand_limit_pct.clamp_safe(10.0, 150.0);
        t.total_demand_rise_pct_s = t.total_demand_rise_pct_s.clamp_safe(0.01, 10.0);
        t.ramp_pct_s = t.ramp_pct_s.clamp_safe(0.01, 20.0);
        t.min_steam_pressure = t.min_steam_pressure.min(t.steam_pressure_max);
        t.roll_pressure = t.roll_pressure.max(t.min_steam_pressure);
        t.min_load_mw = t.min_load_mw.max(0.0);
        t.roll_rate = t.roll_rate.max(0.1);
        t.roll_max_opening = t.roll_max_opening.clamp_safe(1.0, t.max_opening);
        // Sous 5 % de couple, une turbine accélère à peine (le jeu la fait ralentir sous 2 %, le pilote
        // tient 4 % au moins).
        t.roll_torque_max = t.roll_torque_max.clamp_safe(5.0, 100.0);
        t.resistor_share_pct = t.resistor_share_pct.clamp_safe(10.0, 100.0);
        t.sync_rpm = t.sync_rpm.max(100.0);
        t.sync_band = t.sync_band.max(1.0);
        t.overspeed_rpm = t.overspeed_rpm.max(t.sync_rpm + t.sync_band);
        t.trip_rpm = t.trip_rpm.max(t.overspeed_rpm);
        let c = &mut self.condenser;
        c.vacuum_ready_pressure = c.vacuum_ready_pressure.max(0.0);
        c.vacuum_lost_pressure = c.vacuum_lost_pressure.max(c.vacuum_ready_pressure);
        c.makeup_off_above = c.makeup_off_above.max(c.makeup_on_below);
        c.purge_open_above = c.purge_open_above.max(c.makeup_off_above + 1.0);
        c.purge_close_below = c.purge_close_below.min(c.purge_open_above);
        c.level_high_alert = c.level_high_alert.max(c.level_low_alert);
        c.smsi_steam_min = c.smsi_steam_min.max(0.0);
        c.smsi_fill_opening = c.smsi_fill_opening.clamp(0.0, 100.0);
        c.smsi_max = c.smsi_max.clamp(0.0, 100.0);
        c.smsi_bypass_opening = c.smsi_bypass_opening.clamp(0.0, 100.0);
        c.omsi_max = c.omsi_max.clamp(0.0, 100.0);
        c.omsi_min = c.omsi_min.clamp_safe(0.0, c.omsi_max);
        c.omsi_base = c.omsi_base.clamp_safe(c.omsi_min, c.omsi_max);
        c.retention_capacity = c.retention_capacity.max(1.0);
        c.retention_target = c.retention_target.clamp(1.0, 99.0);
        c.retention_start = c.retention_start.clamp(1.0, 99.0);
        c.retention_stop = c.retention_stop.clamp_safe(0.0, c.retention_start - 1.0);
        let g = &mut self.grid;
        g.bank_nominal_mw = if g.bank_nominal_mw.is_finite() { g.bank_nominal_mw.clamp(1.0, 10_000.0) } else { 250.0 };
        g.rearm_after_s = if g.rearm_after_s.is_finite() { g.rearm_after_s.clamp(2.0, 600.0) } else { 10.0 };
        g.rearm_attempts = g.rearm_attempts.min(10);
        g.load_alert_pct = if g.load_alert_pct.is_finite() { g.load_alert_pct.clamp(10.0, 200.0) } else { 90.0 };
        g.transformer_fallback_count = g.transformer_fallback_count.min(3);
        g.transformer_fallback_mw =
            if g.transformer_fallback_mw.is_finite() { g.transformer_fallback_mw.clamp(1.0, 10_000.0) } else { 150.0 };
        g.transformer_alert_pct = if g.transformer_alert_pct.is_finite() { g.transformer_alert_pct.clamp(10.0, 200.0) } else { 100.0 };
        let k = &mut self.components;
        for a in [&mut k.sg_pumps, &mut k.turbines, &mut k.primary_pumps, &mut k.dosing, &mut k.filter, &mut k.circulation] {
            a.factor = clamp_factor(a.factor);
        }
        let j = &mut self.journal;
        j.interval_s = if j.interval_s.is_finite() { j.interval_s.clamp(0.0, 60.0) } else { 0.5 };
        j.max_file_mb = if j.max_file_mb.is_finite() { j.max_file_mb.clamp(1.0, 2000.0) } else { 25.0 };
        j.max_total_mb = if j.max_total_mb.is_finite() { j.max_total_mb.clamp_safe(j.max_file_mb, 100_000.0) } else { 2000.0 };
        let s = &mut self.safety;
        s.action_temp = s.action_temp.max(s.alarm_temp);
        s.scram_temp = s.scram_temp.max(s.action_temp);
        s.relief_close_below = s.relief_close_below.min(s.relief_open_above);
    }

    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(SETTINGS_FILE)
    }

    /// Charge les réglages enregistrés ; valeurs par défaut si le fichier n'existe pas ou est illisible.
    pub fn load(data_dir: &Path) -> (Self, Option<String>) {
        let path = Self::path(data_dir);
        match std::fs::read_to_string(&path) {
            Ok(text) => match Self::read(&text) {
                Ok(settings) => (settings, None),
                Err(e) => (Self::default(), Some(tr!("{} illisible ({e}) : réglages par défaut", path.display()))),
            },
            Err(_) => (Self::default(), None),
        }
    }

    /// Lit des réglages enregistrés. Avant que Moyen et Rapide aient leurs propres vitesses, elles se
    /// calculaient sur celles de Lent, que le joueur a pu changer : il garde les siennes. Le minimum du profil Éco
    /// était à 325 °C dans la 0.1.18 : un joueur qui en a choisi un autre le garde.
    fn read(text: &str) -> serde_json::Result<Self> {
        let saved: serde_json::Value = serde_json::from_str(text)?;
        let mut settings = Self::deserialize(&saved)?;
        let (slow, limit) = (settings.slow_speeds(), settings.heatup_limit());
        let speeds = |profile: StartupProfile| {
            let speeds = profile.speeds_from(slow);
            StartupSpeeds { heatup_rate: speeds.heatup_rate.min(limit), ..speeds }
        };
        if saved["rods"]["medium_speeds"].is_null() {
            settings.rods.medium_speeds = speeds(StartupProfile::Medium);
        }
        if saved["rods"]["fast_speeds"].is_null() {
            settings.rods.fast_speeds = speeds(StartupProfile::Fast);
        }
        if let Some(chosen) = saved["rods"]["eco_min_temp"].as_f64().filter(|temp| *temp != 325.0) {
            settings.rods.eco_lowest_temp = chosen;
        }
        Ok(settings)
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(Self::path(data_dir), text).map_err(|e| e.to_string())
    }
}

/// Facteur d'un composant ramené dans les bornes (un facteur illisible vaut 1).
fn clamp_factor(f: f64) -> f64 {
    if f.is_finite() { f.clamp(super::components::MIN_FACTOR, super::components::MAX_FACTOR) } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_modes_ne_sont_pas_enregistres() {
        let mut s = Settings::default();
        s.modes.set(Subsystem::Rods, Mode::Auto);
        s.modes.set(Subsystem::Boron, Mode::Trial);
        s.rods.target_temp = 300.0;
        s.rods.order(CoreOrder::Start);
        let text = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.rods.target_temp, 300.0);
        assert!(!back.modes.any_active());
        assert_eq!(back.rods.request, CoreRequest::default(), "un ordre au cœur n'est jamais enregistré");
    }

    #[test]
    fn une_demande_de_maintenance_n_est_pas_enregistree_mais_ses_options_oui() {
        let mut s = Settings::default();
        assert_eq!(s.maintenance, MaintenanceSettings::default());
        assert!(s.maintenance.empty_circuits, "circuits vidés par défaut");
        assert!(s.maintenance.empty_store && !s.maintenance.depressurize && !s.maintenance.drain && !s.maintenance.lift_fuel && !s.maintenance.lift_rods && !s.maintenance.half_pool, "aucune autre option par défaut");
        // Réglages enregistrés avant cette option : elle prend sa valeur par défaut.
        let old: Settings = serde_json::from_str(r#"{"maintenance":{"drain":true}}"#).unwrap();
        assert!(old.maintenance.empty_circuits && old.maintenance.drain);
        s.maintenance.drain = true;
        s.enter_maintenance(MaintenanceTarget::Plant);
        assert!(MaintenanceTarget::Plant.elements().iter().all(|&sub| s.modes.is_auto(sub)));
        let text = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert!(back.maintenance.drain);
        assert_eq!(back.maintenance.request, MaintenanceRequest::default(), "une maintenance n'est jamais relancée seule");
    }

    #[test]
    fn un_fichier_incomplet_garde_les_valeurs_par_defaut() {
        let back: Settings = serde_json::from_str(r#"{"rods":{"target_temp":305.0}}"#).unwrap();
        assert_eq!(back.rods.target_temp, 305.0);
        assert_eq!(back.boron.too_inserted, 40.0);
        assert_eq!(back.boron.shutdown_ppm, 700.0);
        assert_eq!(back.phase.power_margin, 20.0);
        assert!(back.commands.rods_100_is_inserted);
        assert_eq!(back.rods.heatup_rate, 0.25);
    }

    #[test]
    fn chaque_profil_de_demarrage_a_ses_vitesses() {
        let mut s = Settings::default();
        let slow = s.startup();
        assert_eq!(slow.profile, StartupProfile::Slow);
        assert_eq!((slow.heatup_rate, slow.approach_rate, slow.dilution_wait_s), (0.25, 0.05, 60.0));
        assert_eq!(slow.approach_wait_s, s.rods.approach_wait_s);
        let (medium, fast) = (s.startup_with(StartupProfile::Medium), s.startup_with(StartupProfile::Fast));
        assert_eq!((medium.heatup_rate, fast.heatup_rate), (0.5, 0.75));
        assert!(medium.approach_rate > slow.approach_rate && fast.approach_rate > medium.approach_rate);
        assert_eq!((medium.dilution_wait_s, fast.dilution_wait_s), (45.0, 30.0));
        // Même en rattrapant un retard (jusqu'à 2 fois la vitesse visée), loin de la sécurité.
        assert!(2.0 * fast.heatup_rate < s.safety.temp_rate_act);

        // Un profil modifié ne change pas les autres.
        s.rods.startup_profile = StartupProfile::Fast;
        s.rods.fast_speeds = StartupSpeeds { heatup_rate: 0.6, approach_rate: 0.2, dilution_wait_s: 20.0 };
        s.rods.heatup_rate = 0.1;
        let fast = s.startup();
        assert_eq!((fast.heatup_rate, fast.approach_rate, fast.dilution_wait_s), (0.6, 0.2, 20.0));
        assert_eq!(s.startup_with(StartupProfile::Medium), medium);
        let back = Settings::read(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s, "vitesses et profil enregistrés");

        // Trop près de l'insertion de sécurité (2 °C/s) : ramené à 40 % de son seuil.
        s.rods.fast_speeds.heatup_rate = 3.0;
        assert_eq!(s.startup().heatup_rate, 0.8);
    }

    #[test]
    fn les_anciens_reglages_gardent_les_vitesses_calculees_sur_lent() {
        let speeds = |text: &str| {
            let s = Settings::read(text).unwrap();
            StartupProfile::ALL.map(|profile| s.startup_with(profile)).map(|t| (t.heatup_rate, t.dilution_wait_s))
        };
        assert_eq!(speeds("{}"), [(0.25, 60.0), (0.5, 45.0), (0.75, 30.0)]);
        // Lent modifié par le joueur avant que chaque profil ait ses vitesses : Rapide était plafonné.
        let old = r#"{"rods":{"heatup_rate":0.3},"boron":{"startup_wait_s":80.0}}"#;
        assert_eq!(speeds(old), [(0.3, 80.0), (0.6, 60.0), (0.8, 40.0)]);
        // Une fois enregistrées, elles ne suivent plus Lent.
        let mut s = Settings::read(old).unwrap();
        s.rods.heatup_rate = 0.2;
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(speeds(&text), [(0.2, 80.0), (0.6, 60.0), (0.8, 40.0)]);
    }

    #[test]
    fn les_anciens_gains_des_barres_sont_ignores() {
        // Fichier de l'auteur avant le modèle du cœur : gains en % de barres, « sans bore », facteur
        // des barres à la main. Les régulateurs comptent maintenant en chaleur demandée (CORE_FACTOR).
        let mut back: Settings = serde_json::from_str(
            r#"{"rods":{"target_temp":345.0,"gains":{"kp":1.5,"ki":0.02,"kd":4.0,"d_filter_s":4.0},
                "gains_low_boron":{"kp":0.015,"ki":0.0002,"kd":0.04,"d_filter_s":4.0},"low_boron_ppm":50.0,
                "heatup_gains":{"kp":40.0,"ki":0.5,"kd":100.0,"d_filter_s":4.0},"insert_rate":2.0},
                "components":{"rods":1.3}}"#,
        )
        .unwrap();
        back.sanitize();
        let d = RodsSettings::default();
        assert_eq!(back.rods.target_temp, 345.0);
        assert_eq!(back.rods.power_gains, d.power_gains);
        assert_eq!(back.rods.heatup_power_gains, d.heatup_power_gains);
        assert!(back.rods.learn_model);
        assert!(d.power_ramp * 0.8 < 0.5, "hausse par cycle loin d'un pic de puissance");
    }

    #[test]
    fn les_reglages_des_composants_sont_enregistres_et_bornes() {
        let mut s = Settings::default();
        s.components.turbines = Adaptation { mode: Adapt::Manual, factor: 2.5 };
        s.components.dosing.mode = Adapt::Off;
        s.components.keep_primary_flow = true;
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.components.turbines, Adaptation { mode: Adapt::Manual, factor: 2.5 });
        assert_eq!(back.components.dosing.mode, Adapt::Off);
        assert!(back.components.keep_primary_flow);
        // Ancien fichier sans la section : tout est mesuré, rien n'est forcé.
        let old: Settings = serde_json::from_str(r#"{"rods":{"target_temp":305.0}}"#).unwrap();
        assert_eq!(old.components.sg_pumps, Adaptation::default());
        assert_eq!(old.components.sg_pumps.mode, Adapt::Measured);
        assert!(!old.components.keep_primary_flow);
        // Facteur du condenseur réglé à la main jusqu'à la 0.1.22 : la capacité lue dans le jeu le remplace.
        let old: Settings = serde_json::from_str(r#"{"components":{"condenser":1.5,"keep_primary_flow":true}}"#).unwrap();
        assert_eq!(old.components.circulation, Adaptation::default());
        assert!(old.components.keep_primary_flow, "les autres réglages sont gardés");
        // Valeurs absurdes ramenées dans les bornes.
        let mut bad = Settings::default();
        bad.components.filter.factor = 50.0;
        bad.components.circulation.factor = f64::NAN;
        bad.sanitize();
        assert_eq!(bad.components.filter.factor, 5.0);
        assert_eq!(bad.components.circulation.factor, 1.0);
    }

    #[test]
    fn les_anciens_seuils_du_condenseur_laissent_place_a_la_procedure() {
        // Fichier enregistré avant la conduite par phases du condenseur (valeurs de l'époque).
        let back: Settings = serde_json::from_str(
            r#"{"condenser":{"temp_target":42.0,"use_ejector":false,"makeup_start_below":40.0,"makeup_stop_above":50.0,
                "level_alert_low":30.0,"level_alert_high":75.0}}"#,
        )
        .unwrap();
        let c = &back.condenser;
        assert_eq!(c.temp_target, 42.0, "les réglages inchangés sont gardés");
        assert!(c.ejectors, "éjecteurs pilotés par défaut");
        assert_eq!((c.makeup_on_below, c.makeup_off_above), (45.0, 60.0));
        assert_eq!((c.level_low_alert, c.level_high_alert), (35.0, 65.0));
    }

    #[test]
    fn les_anciens_reglages_des_gv_et_du_vide_laissent_place_a_la_procedure_du_jeu() {
        // Fichier de l'auteur avant la conduite par circuit (2026-12-17) : niveaux 50 / 45 / 55 %,
        // remplissage limité à 25 %, vide gardé à froid, circulation minimale à 10 %.
        let mut back: Settings = serde_json::from_str(
            r#"{"steam_gen":{"level_target":50.0,"startup_level":45.0,"lowering_level":55.0,"shutdown_level":50.0,
                "low_alert":30.0,"high_alert":70.0,"shutdown_max_speed":25.0,"drain_open_above":75.0,"capacity":60000.0},
                "condenser":{"circ_min":10.0,"hold_vacuum_when_cold":true,"vacuum_startup_below":97.0,
                "vacuum_operational_above":99.0,"retention_drain":true,"temp_target":40.0}}"#,
        )
        .unwrap();
        back.sanitize();
        let g = &back.steam_gen;
        assert_eq!((g.target_shutdown, g.target_startup, g.target_power, g.target_lowering), (65.0, 62.0, 65.0, 67.0));
        assert_eq!((g.low_limit, g.high_limit), (55.0, 75.0));
        assert_eq!(g.ready_level, 60.0);
        assert!(g.fill_max_speed > 25.0);
        let c = &back.condenser;
        assert_eq!(c.circ_min_speed, 33.0, "33 % comme l'étape P6 du jeu");
        assert_eq!((c.retention_start, c.retention_target), (45.0, 50.0));
        assert_eq!(c.vacuum_ready_pressure, 0.1);
    }

    #[test]
    fn l_ancien_seuil_de_pression_haute_des_gv_laisse_place_a_80_bar() {
        // Fichier enregistré avant le 29/12/2026 : alerte dès 70 bar, encore dans le vert du cadran.
        let mut back: Settings = serde_json::from_str(
            r#"{"steam_gen":{"pressure_high_alert":70.0,"pressure_low_alert":48.0,"vent_open_above":82.0}}"#,
        )
        .unwrap();
        back.sanitize();
        let g = &back.steam_gen;
        assert_eq!(g.high_pressure_alert, 80.0);
        assert_eq!((g.pressure_low_alert, g.vent_open_above), (48.0, 82.0), "les réglages inchangés sont gardés");
        // Le nouveau réglage, lui, est bien enregistré.
        back.steam_gen.high_pressure_alert = 77.0;
        let again: Settings = serde_json::from_str(&serde_json::to_string(&back).unwrap()).unwrap();
        assert_eq!(again.steam_gen.high_pressure_alert, 77.0);
    }

    #[test]
    fn les_anciens_reglages_des_turbines_sont_ignores() {
        // Fichier enregistré avant la conduite par phases des turbines.
        let mut back: Settings = serde_json::from_str(
            r#"{"turbine":{"bypass_auto":false,"steam_pressure_low":55.0,"min_opening":5.0,
                "gains":{"kp":1.0,"ki":0.5,"kd":0.0,"d_filter_s":5.0},"target_mw":450.0}}"#,
        )
        .unwrap();
        back.sanitize();
        let t = &back.turbine;
        assert_eq!(t.target_mw, 450.0, "les réglages inchangés sont gardés");
        assert!(t.bypass_control, "contournement piloté par défaut");
        assert_eq!(t.min_steam_pressure, 45.0);
        assert_eq!(t.power_gains.kp, TurbineSettings::default().power_gains.kp);
    }

    #[test]
    fn l_ancien_reglage_de_prise_en_main_est_ignore() {
        // Fichier enregistré avant les procédures de démarrage : « engage_band » n'existe plus.
        let mut back: Settings =
            serde_json::from_str(r#"{"rods":{"engage_band":30.0,"min_extraction":5.0,"target_temp":350.0}}"#).unwrap();
        back.sanitize();
        assert_eq!(back.rods.target_temp, 350.0);
        assert!(back.rods.regulation_floor > SHUTDOWN_EXTRACTION, "le régulateur ne peut pas arrêter le réacteur seul");
    }

    #[test]
    fn les_anciens_seuils_du_coeur_laissent_place_aux_nouveaux() {
        // Fichier de l'auteur avant l'essai du 2026-12-17 : plancher à 94 % d'insertion, paliers de
        // 5 %, seuils 420 / 450 / 550 °C. Ils ne sont plus lus ; les réglages inchangés sont gardés.
        let mut back: Settings = serde_json::from_str(
            r#"{"rods":{"target_temp":345.0,"min_extraction":6.0,"approach_step":5.0},
                "safety":{"temp_warn":420.0,"temp_act":450.0,"temp_critical":550.0,"auto_scram":true,"insert_step":4.0}}"#,
        )
        .unwrap();
        back.sanitize();
        assert_eq!(back.rods.target_temp, 345.0);
        assert_eq!(back.rods.regulation_floor, 1.0, "99 % d'insertion");
        assert_eq!(back.rods.approach_increment, 1.0);
        let s = &back.safety;
        assert_eq!((s.alarm_temp, s.action_temp, s.scram_temp), (390.0, 400.0, 420.0));
        assert!(s.auto_scram);
        assert_eq!(s.insert_step, 4.0);
        assert!(Settings::default().safety.auto_scram, "SCRAM automatique coché par défaut");
    }

    #[test]
    fn profils_de_fonctionnement() {
        // Fichier d'avant les profils : Normal, la température ne change pas.
        let mut s: Settings = serde_json::from_str(r#"{"rods":{"target_temp":345.0},"primary":{"speed":45.0}}"#).unwrap();
        let plan = s.plan();
        assert_eq!((plan.profile, plan.core_min, plan.core_max), (OperatingProfile::Normal, 345.0, 345.0));
        assert!(!plan.adapts_core() && !plan.pumps_never_slower);
        let (eco, power) = (s.plan_with(OperatingProfile::Eco), s.plan_with(OperatingProfile::Power));
        assert_eq!((eco.core_min, eco.core_max), (320.0, 345.0));
        assert!(eco.adapts_core());
        // Puissance : pas plus chaud (le jeu demanderait un arrêt d'urgence), mais plus de réserve.
        assert_eq!((power.core_min, power.core_max), (345.0, 345.0));
        assert!(!power.adapts_core() && power.reserve_pct > eco.reserve_pct && power.pumps_never_slower);
        // Éco ne chauffe jamais plus que la température réglée.
        s.rods.target_temp = 290.0;
        let eco = s.plan_with(OperatingProfile::Eco);
        assert_eq!((eco.core_min, eco.core_max), (290.0, 290.0));
    }

    #[test]
    fn minimum_du_profil_eco_enregistre_par_la_0_1_18() {
        let lowest = |text: &str| Settings::read(text).unwrap().rods.eco_lowest_temp;
        assert_eq!(lowest(r#"{"rods":{"eco_min_temp":325.0}}"#), 320.0, "jamais changé : le nouveau minimum");
        assert_eq!(lowest(r#"{"rods":{"eco_min_temp":310.0}}"#), 310.0, "choisi par le joueur : gardé");
        // Choisi depuis : gardé, 325 °C compris.
        let mut s = Settings::default();
        s.rods.eco_lowest_temp = 325.0;
        assert_eq!(lowest(&serde_json::to_string(&s).unwrap()), 325.0);
    }
}
