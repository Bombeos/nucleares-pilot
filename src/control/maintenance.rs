//! Mode maintenance : met la centrale entière, ou un seul circuit, dans l'état que le jeu exige pour
//! réparer ou remplacer un composant, l'y tient, puis remet en service ce qu'il a arrêté.
//!
//! - **Toute la centrale** : le cœur est mis à l'arrêt et refroidi par son propre programme ; ensuite
//!   seulement, les automatismes sont suspendus et tout est arrêté dans l'ordre de la procédure du jeu,
//!   les pompes primaires en dernier.
//! - **Un seul circuit** : sa turbine se décharge pendant que les autres prennent le relais, le joueur
//!   ouvre son disjoncteur, puis sa pompe primaire ralentit doucement et son GV est isolé. Refusé si
//!   aucune autre turbine n'est couplée : la dernière donne le courant de la centrale.
//!
//! Une fois tout arrêté, le pilote vide aussi les circuits par leurs évents et leurs vidanges (réglage
//! `empty_circuits`) : turbines, GV, condenseur, et cœur quand son combustible ne chauffe plus. Chaque vanne se
//! referme dès que ce qu'elle vide est lu à 0. Rien de tout cela n'est exigé pour réparer : la centrale est
//! prête avant que l'eau soit partie.
//!
//! Au retour, il remet l'eau avant de relancer les pompes : la réserve du cœur (CST) depuis le réservoir
//! extérieur, le cœur depuis cette réserve, et en même temps le condenseur par son appoint. Il rend alors la
//! main aux automatismes, qui remplissent les GV et remettent le bore, et finit de remplir la réserve.
//! Pendant ce temps, il remplit aussi la piscine du cœur depuis sa propre réserve : elle a été vidée pour ouvrir les
//! trappes du combustible, par le joueur ou par le pilote (réglage `half_pool`, pour changer une cellule).
//!
//! Une fois les pompes primaires relancées, il ramène la cuve du cœur entre 2300 et 2350 sur le cadran du jeu
//! ([`Maintenance::level_core`]) : en la réparant, le jeu la remplit à 2428, et le circuit vidé lui reprend de l'eau.
//!
//! Dans le jeu, une cellule descendue réagit dès que ses barres sont sorties, même en mode SHUTDOWN et pompes
//! arrêtées. Les barres ne remontent donc pour être changées (réglage `lift_rods`) qu'une fois toutes les cellules
//! hors du cœur, et au retour aucune ne redescend avant que toutes les barres soient lues enfoncées. Une fois en
//! haut, le pilote ne leur envoie plus rien : leur moteur en marche s'abîme si la grue y travaille.
//!
//! Chaque pompe ne démarre qu'une fois assez d'eau dans la cuve où elle puise ([`can_draw`]) : la pompe de
//! charge vide le CST quatre fois plus vite qu'il ne se remplit, et lancée trop tôt elle s'arrêtait et
//! repartait sans cesse. À sec, ou vers une cuve pleine, le jeu use la pompe. L'appoint du condenseur et la
//! pompe externe puisent dans une réserve sans fin, que le jeu ne montre pas.
//!
//! Le jeu refuse la réparation d'un composant qui n'est pas dans l'état voulu et la fait échouer si cet
//! état change en route : ce que le pilote a arrêté est donc tenu arrêté. Un élément remis sur OFF n'est
//! plus commandé, son étape est laissée au joueur. Les réparations elles-mêmes se commandent dans le
//! jeu, tout comme le chauffage du pressuriseur, les transformateurs et les disjoncteurs.

use serde::{Deserialize, Serialize};

use super::condition::{ConditionTracker, Grade, ServiceRow};
use super::outbox::{RETRY_S, ValveAction};
use super::phase::Upkeep;
use super::plant::{BANKS, FUEL_BAYS, FuelBay, LOOP_STEAM_BAR, LOOPS, POOL_CAPACITY, PUMP_MIN_ORDER, Plant, PoolPump};
use super::settings::{MaintenanceTarget, Mode, Settings, Subsystem};
use super::{CoreProgram, Ctx, DriftWatch, Level, SLEEP_SPEED, condenser, grid, primary, pump_speed, reactor, secondary, turbine};
use crate::lang::{Joined, Text, text};
use crate::pid::ramp;

/// Température du cœur sous laquelle le jeu accepte les réparations en difficulté avancée
/// (GAME_DIFFICULTY à 2 ou plus) ; sinon, celle du cœur froid.
const COLD_CORE_ADVANCED: f64 = 130.0;
/// Barres enfoncées à fond, à la précision de la mesure (% d'extraction), et sorties à fond : sans la grue, le jeu
/// refuse d'enlever une barre qui n'est pas tout en haut.
const RODS_IN: f64 = 1.0;
const RODS_OUT: f64 = 99.9;
/// Une cellule en route entre le cœur et le haut est lue « vide » pendant environ 3 s : le cœur n'est sans combustible
/// qu'au bout de ce temps (s de jeu).
const BAY_TRAVEL_S: f64 = 15.0;
/// Barres qui n'avancent pas de ce pas (%) en ce temps (s de jeu) : leur banc n'est pas activé, ou leur moteur ne
/// marche pas. Dans le jeu, elles vont d'un bout à l'autre en 2 min.
const RODS_STEP: f64 = 0.5;
const RODS_STUCK_S: f64 = 20.0;
/// Après la pose ou le retrait d'une barre (s de jeu), le pilote laisse la grue s'écarter avant de lancer un moteur.
const RODS_PLACED_S: f64 = 20.0;
/// Une vanne réglable ou une consigne sous cette ouverture est fermée (%).
const SHUT: f64 = 1.0;
/// Une pompe sous cette vitesse est arrêtée (%).
const PUMP_STILL: f64 = 0.1;
/// Vitesse maximale (tr/min) d'un alternateur que le jeu laisse réparer.
pub(super) const ALTERNATOR_RPM: f64 = 10.0;
/// Rampe de la pompe primaire d'un circuit retiré ou remis en service, les autres en marche (%/s) :
/// lente, pour que le cœur suive.
const LOOP_PUMP_RAMP: f64 = 0.5;
/// Vitesse donnée à la pompe d'un GV pour la relancer (%) : sa régulation prend ensuite la suite.
const SG_PUMP_RESTART: f64 = 10.0;
/// Ouverture du contournement pour vider la vapeur d'un GV isolé vers le condenseur (%).
const BLEED_OPENING: f64 = 20.0;
/// Pression du circuit primaire visée par l'option « faire tomber la pression » (bar), et celle à
/// partir de laquelle les vannes rouvrent.
const LOW_PRESSURE: f64 = 5.0;
const LOW_PRESSURE_BACK: f64 = 10.0;
/// Un circuit est vide sous ce volume (L), une turbine sous cette vitesse (tr/min) et cette pression (bar) : le
/// jeu descend à 0, et à 1 bar (l'air) dans une turbine.
const EMPTY_L: f64 = 50.0;
const EMPTY_RPM: f64 = 0.5;
const EMPTY_BAR: f64 = 1.1;
/// Eau du cœur (L) : trop basse pour relancer les pompes, et volume remis au retour, qui laisse de la place à
/// l'acide borique.
const CORE_WATER_LOW: f64 = 100_000.0;
const CORE_WATER_NORMAL: f64 = 110_350.0;
/// Ce volume sur le cadran « Cuve du cœur » du jeu, gradué jusqu'à 2 500 : 25 × COOLANT_CORE_PRIMARY_LOOP_LEVEL.
const CORE_GAUGE_NORMAL: f64 = 2300.0;
/// Coupée, la pompe du cœur verse encore : 6 fois 400 L en vitesse ×1, 3 à 4 fois en ×4 (journaux du 30/12/2026).
/// Elle verse d'un coup, environ une fois par seconde de jeu.
const CORE_RUN_ON: f64 = 2_400.0;
const CORE_RUN_ON_FAST: f64 = 1_500.0;
const FAST_SPEED: f64 = 4.0;
const CORE_FILL_STEP: f64 = 400.0;
/// Niveau voulu à la remise en service, sur ce cadran : 2 300 à 2 350.
const CORE_GAUGE_HIGH: f64 = 2350.0;
/// Litres pour une unité du cadran.
const CORE_GAUGE_L: f64 = CORE_WATER_NORMAL / CORE_GAUGE_NORMAL;
/// Au-dessus de ce volume (L), le pilote en vide un peu dans le CST, jusqu'au milieu. Il referme la vanne d'avance : elle
/// met 6 s (réelles) à se fermer et laisse passer 100 L/s de jeu, soit 300 L par vitesse (journal du 31/12/2026).
const CORE_WATER_HIGH: f64 = CORE_GAUGE_HIGH * CORE_GAUGE_L;
const CORE_DRAIN_RUN_ON: f64 = 300.0;
/// Le niveau est stable quand il n'a pas bougé de ce volume (L) en ce temps (s de jeu) : les pompes primaires remplissent
/// leur circuit, et la pompe du cœur verse encore une fois coupée.
const CORE_LEVEL_STEP: f64 = 100.0;
const CORE_LEVEL_S: f64 = 10.0;
/// Volume (L) au-delà duquel le CST déborde : le jeu n'y laisse alors plus couler l'eau du cœur.
const STORE_MAX: f64 = 150_000.0;
/// Ce qui reste dans une cuve quand une pompe de charge cesse d'y puiser (L).
const SOURCE_EMPTY: f64 = 500.0;
/// Ce qui doit rester dans la réserve du circuit primaire (L) une fois le cœur rempli, sinon le pilote la
/// remplit, et son volume normal (elle déborde à 150 000 L).
const STORE_LOW: f64 = 100_000.0;
const STORE_NORMAL: f64 = 148_000.0;
/// Pleine, elle ne se remplit de nouveau qu'une fois descendue de ce volume (L).
const STORE_SLACK: f64 = 10_000.0;
/// Avance que le réservoir extérieur (L) doit avoir pour que le CST y puise pendant que sa propre pompe le
/// remplit, au même débit.
const RESERVOIR_LOW: f64 = 20_000.0;
/// Une réserve qui ne monte pas de ce volume (L) en ce temps (s de jeu, vannes comprises) est rendue au joueur ;
/// une pompe de charge allumée qui ne tourne pas, aussi.
const STORE_STEP: f64 = 50.0;
const FILL_STUCK_S: f64 = 120.0;
/// La piscine est pleine quand sa pompe tourne et que sa réserve n'a pas bougé de ce volume (L) en ce temps (s de
/// jeu), une minute de l'horloge du jeu passée : dans le jeu elle baisse de 400 L par seconde. La pompe ne s'use à
/// sec qu'à la troisième minute, dix secondes chacune.
const POOL_STEP: f64 = 1.0;
const POOL_FULL_S: f64 = 8.0;
/// Réserve de la piscine (L) sous laquelle sa pompe ne démarre pas.
const POOL_STORE_LOW: f64 = 10_000.0;
/// Pompe de la piscine demandée qui ne tourne toujours pas après ce délai (s de jeu) : quelque chose l'en empêche.
const POOL_START_S: f64 = 60.0;
/// Après le réveil du joueur, l'heure du jeu avance encore très vite un instant (s de jeu) : la pompe attend.
const POOL_AWAKE_S: f64 = 5.0;
/// Le jeu n'ouvre une trappe du combustible que piscine à « environ 50 % » (son protocole) : au-dessus, le pilote la
/// vide, et s'arrête un peu plus bas. Son niveau est lu avec quelques secondes de retard.
const POOL_HALF: f64 = 50.0;
const POOL_HALF_STOP: f64 = 45.0;
/// Condenseur sous ce niveau (%) : il est rempli avant de relancer les pompes des GV, qui y prennent leur eau.
const CONDENSER_LOW: f64 = 20.0;
/// Durée (min de jeu) pendant laquelle le combustible chauffe encore une fois éteint, en difficulté normale
/// et avancée. Sans eau autour de lui, rien ne le refroidirait.
const AFTERHEAT_MIN: f64 = 30.0;
const AFTERHEAT_ADVANCED_MIN: f64 = 120.0;
/// Une pompe à qui on demande au moins cette vitesse (%) et qui ne tourne pas après ce délai (s de jeu)
/// a son interrupteur sur arrêt : le pilote ne peut pas l'allumer.
const PUMP_ORDER_MIN: f64 = 5.0;
const PUMP_START_S: f64 = 20.0;
/// Réchauffage du cœur au-dessus de la limite (°C) à partir duquel le pilote prévient.
const REHEAT_MARGIN: f64 = 5.0;
/// Durée d'affichage d'un refus (s de jeu).
const NOTICE_S: f64 = 60.0;
/// Le jeu retire une licence après 12 h (de jeu) sans fournir d'énergie : le pilote prévient avant.
const IDLE_ALERT_MIN: f64 = 9.0 * 60.0;

/// Vanne d'eau d'un GV (retour du condenseur) et vanne qui l'alimente en eau chaude du cœur : le jeu
/// exige les deux fermées pour réparer le GV.
pub fn feed_valve(i: usize) -> String {
    format!("VALVULA_ENTRE_BC_Y_EVA_0{}", i + 1)
}
pub fn core_outlet_valve(i: usize) -> String {
    format!("VALVULA_SALIDA_NUCLEO_0{}", i + 1)
}
fn bay_var(i: usize) -> String {
    format!("CORE_BAY_{}_FUEL_LOADING", i + 1)
}
/// Commande du seul banc `i` : les autres, où la grue travaille peut-être, ne reçoivent rien.
fn rods_var(p: &Plant, i: usize) -> String {
    if p.rod_banks[i].known { format!("ROD_BANK_POS_{i}_ORDERED") } else { reactor::RODS_VAR.to_string() }
}
const CORE_MODE: &str = "CORE_OPERATION_MODE";
/// Pompe de charge du circuit primaire, malgré son nom : elle remplit la cuve du cœur depuis le CST.
const CORE_FILL: &str = "FREIGHT_PUMP_FEEDWATER_SWITCH";
pub const CORE_VENT: &str = "Valvula_Core_Vent";
/// « RCV Valve » du tableau : vide la cuve du cœur dans le CST, tant qu'il y a de la place.
pub const CORE_DRAIN: &str = "Valvula_Descargar_REF";
/// Vidange du CST : fait de la place pour l'eau du cœur.
pub const STORE_DRAIN: &str = "Valvula_Purgar_Coolant";
/// Remplissage du CST : pompe de charge interne et vanne (M03 du jeu, salle de traitement chimique), depuis le
/// réservoir extérieur que remplit la pompe externe.
const STORE_PUMP: &str = "FREIGHT_PUMP_INTERNAL_SWITCH";
const RESERVOIR_PUMP: &str = "FREIGHT_PUMP_EXTERNAL_SWITCH";
pub const STORE_FEED: &str = "Valve_Q_TANQUE_AGUA_MAIN";
/// Vannes M01 et M02 du même tableau, vers les autres cuves (chimie et piscine) : le jeu demande de les fermer
/// pour remplir le CST, qui n'aurait sinon que le reste de l'eau.
pub const STORE_BRANCHES: [&str; 2] = ["Valve_Q_TANQUE_AGUA", "Valve_Q_TANQUE_AGUA_CORE_EXTERNO"];
const POOL_PUMP: &str = "CORE_POOL_PUMP";
pub fn turbine_vent(i: usize) -> String {
    format!("VALVULA_VENT_TURBINA_0{}", i + 1)
}
/// Élément qui commande chaque évent ou vidange que la maintenance ouvre.
fn vent_owner(name: &str) -> Subsystem {
    if [primary::SPRAY_VALVE, primary::VENT_VALVE].contains(&name) {
        Subsystem::Pressurizer
    } else if [CORE_VENT, CORE_DRAIN, STORE_DRAIN].contains(&name) {
        Subsystem::Primary
    } else if name == condenser::PURGE_VALVE {
        Subsystem::Condenser
    } else if (0..LOOPS).any(|i| name == turbine_vent(i)) {
        Subsystem::Turbine
    } else {
        Subsystem::SteamGen
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    /// Le cœur s'arrête et refroidit, ou la turbine du circuit se décharge.
    Stopping,
    /// Arrêt des équipements dans l'ordre, puis maintien.
    Securing,
    /// Remise en service de ce que le pilote a arrêté.
    Restoring,
}

/// Ce que le pilote a changé et devra remettre comme avant.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Changes {
    pub closed_valves: Vec<String>,
    pub opened_valves: Vec<String>,
    pub primary_pumps: Vec<usize>,
    pub sg_pumps: Vec<usize>,
    pub banks: Vec<usize>,
    pub fuel_bays: Vec<usize>,
    /// Barres remontées à fond pour être changées : elles sont au joueur jusqu'à la remise en service.
    pub rods_lifted: bool,
    /// Évents et vidanges dont le circuit a été vidé : refermés, ils ne rouvrent pas.
    pub emptied: Vec<String>,
    /// Remplissage du cœur ou du condenseur commencé par le pilote : il doit arrêter la pompe.
    pub filling_core: bool,
    pub filling_condenser: bool,
    /// Vidange du cœur ouverte par le pilote pour redescendre à son niveau normal, et celle du CST s'il était plein.
    pub draining_core: bool,
    pub draining_store: bool,
    /// Purge du condenseur ouverte par le pilote pour évacuer un trop-plein : il doit la refermer.
    pub draining_condenser: bool,
    /// Remplissage du CST en cours, vanne qu'il a ouverte et pompe externe qu'il a lancée pour cela.
    pub filling_store: bool,
    pub store_feed: bool,
    pub reservoir_pump: bool,
    /// Vannes vers les autres cuves, fermées le temps de remplir le CST.
    pub store_branches: Vec<String>,
    /// Pompe de la piscine lancée par le pilote, et piscine remplie (ou laissée au joueur).
    pub filling_pool: bool,
    pub pool_done: bool,
    /// Pompe de la piscine lancée par le pilote pour la vider à moitié. Si le jeu ne donne pas son niveau : volume (L)
    /// de sa réserve au début, et vidange finie.
    pub draining_pool: bool,
    pub pool_from: Option<f64>,
    pub pool_low: bool,
}

fn note<T: PartialEq>(list: &mut Vec<T>, item: T) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// Maintenance en cours : transmise au pilote relancé par une mise à jour (voir [`super::handover`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub target: MaintenanceTarget,
    pub stage: Stage,
    #[serde(default)]
    pub changes: Changes,
    /// Circuit coupé du cœur : les automatismes ne le conduisent plus.
    #[serde(default)]
    pub isolated: bool,
    /// Remise en service de la centrale : les automatismes ont repris la main, le cœur peut démarrer. Il ne
    /// reste que des remplissages à finir.
    #[serde(default)]
    pub released: bool,
}

impl Job {
    fn new(target: MaintenanceTarget, stage: Stage) -> Self {
        Self { target, stage, changes: Changes::default(), isolated: false, released: false }
    }

    /// La centrale entière est à l'arrêt pour elle, ou va l'être.
    pub fn stops_plant(&self) -> bool {
        self.target == MaintenanceTarget::Plant && !self.released
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum StepState {
    Done,
    Doing(Text),
    /// Geste du joueur attendu.
    Player(Text),
    Waiting,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub label: Text,
    pub subsystem: Subsystem,
    pub state: StepState,
    /// Se fait à côté : les étapes suivantes et les réparations ne l'attendent pas.
    pub aside: bool,
}

#[derive(Debug, Clone, Default)]
pub struct MaintenanceReport {
    pub job: Option<Job>,
    pub steps: Vec<Step>,
    /// Tout ce que le jeu exige est fait : le joueur peut réparer.
    pub ready: bool,
    /// Le joueur veut changer les barres, et elles ne sont pas encore en haut : la grue abîmerait leur moteur.
    pub rods_awaited: bool,
    /// État de chaque composant (voir [`super::condition`]).
    pub rows: Vec<ServiceRow>,
    /// Le rapport du jeu ne montre que ce qui se répare : filtre « seulement les dangers » de la tablette.
    pub filtered: bool,
    /// Titres du rapport du jeu que le pilote ne connaît pas ([`super::wear::WearReport::unread`]).
    pub unread: Vec<String>,
    /// De quand date l'usure, et si elle est trop vieille pour s'y fier.
    pub reading: Option<(Text, bool)>,
    /// Pourquoi la dernière demande est refusée.
    pub notice: Option<Text>,
    /// Ce qui empêche de mettre chaque circuit en maintenance ; `None` : possible.
    pub loops: [Option<Text>; LOOPS],
    /// Aucune maintenance en cours, mais la centrale est restée comme après l'une d'elles.
    pub leftover: bool,
    /// Temps de jeu (min) depuis la dernière production vue par le pilote.
    pub idle_minutes: Option<f64>,
}

/// Limite de température du cœur pour les réparations (°C).
pub fn cold_limit(p: &Plant) -> f64 {
    let limit = p.cold_temp();
    if p.difficulty.is_some_and(|d| d >= 2.0) { limit.max(COLD_CORE_ADVANCED) } else { limit }
}

/// Extraction (%) des barres de l'emplacement `i` ; `None` : il n'en a pas, ou elle n'est pas lue.
fn rods_at(p: &Plant, i: usize) -> Option<f64> {
    if p.rod_banks[i].known { p.rod_banks[i].position } else { p.rods_extraction }
}

/// Bancs dont les barres ne sont pas à fond : sorties (`out`) ou enfoncées.
fn rods_late(p: &Plant, out: bool) -> Vec<usize> {
    let late = |x: f64| if out { x < RODS_OUT } else { x > RODS_IN };
    (0..FUEL_BAYS).filter(|&i| rods_at(p, i).is_some_and(late)).collect()
}

/// Une cellule est dans le cœur à l'emplacement `i`, ou le jeu ne le dit pas.
fn cell_inside(p: &Plant, i: usize) -> bool {
    p.service.bays[i].state.is_none() || p.service.bays[i].lowered() || p.cell_active(i)
}

/// Aucune cellule dans le cœur : la position des barres n'y change plus rien.
fn no_fuel(p: &Plant) -> bool {
    !(0..FUEL_BAYS).any(|i| cell_inside(p, i))
}

/// Barres sorties alors qu'il reste du combustible à tenir.
fn rods_loose(p: &Plant) -> bool {
    p.rods_extraction.is_some_and(|x| x > RODS_IN) && !no_fuel(p)
}

/// Barres au fond ou cœur vide, combustible éteint et refroidi.
fn core_ready(p: &Plant) -> bool {
    p.rods_extraction.is_some()
        && !rods_loose(p)
        && p.service.core_lit != Some(true)
        && p.core_temp.is_some_and(|t| t <= cold_limit(p))
}

/// Ce qui manque pour que le jeu accepte de réparer ce qui demande un cœur à l'arrêt.
pub(super) fn core_missing(p: &Plant) -> Option<Text> {
    let limit = cold_limit(p);
    if p.service.core_lit == Some(true) || rods_loose(p) {
        Some(text!("mets le cœur à l'arrêt"))
    } else if let Some(temp) = p.core_temp.filter(|t| *t > limit) {
        Some(text!("cœur à {temp:.0} °C, il faut {limit:.0} °C au plus"))
    } else if p.service.mode_shutdown == Some(false) {
        Some(text!("mets le cœur en mode SHUTDOWN"))
    } else {
        None
    }
}

fn valve_shut(p: &Plant, name: &str) -> Option<bool> {
    p.valves.get(name).map(|v| v.closed == Some(true) || v.position <= 0.5)
}
fn valve_open(p: &Plant, name: &str) -> Option<bool> {
    p.valves.get(name).map(|v| v.opened == Some(true) || v.position >= 99.5)
}
/// Fermée, ou en train de se fermer.
fn closing(p: &Plant, name: &str) -> bool {
    p.valves.get(name).is_none_or(|v| ValveAction::Close.satisfied_by(v))
}
fn shut(opening: Option<f64>) -> bool {
    opening.is_none_or(|x| x <= SHUT)
}

/// Le jeu ne laisse réparer une pompe qu'à vitesse nulle. À 0 % demandé, il l'annonce arrêtée.
fn stopped(running: bool, speed: Option<f64>) -> bool {
    !running && speed.is_none_or(|x| x <= PUMP_STILL) || speed.is_some_and(|x| x <= PUMP_STILL)
}
pub(super) fn primary_off(p: &Plant, i: usize) -> bool {
    stopped(p.primary[i].running(), p.primary[i].speed)
}
pub(super) fn sg_pump_off(p: &Plant, i: usize) -> bool {
    stopped(p.loops[i].pump_running(), p.loops[i].pump_speed)
}

/// Circuits couplés au réseau autres que `i`.
fn others_coupled(p: &Plant, i: usize) -> bool {
    (0..LOOPS).any(|j| j != i && p.loops[j].turbine_installed && p.loops[j].coupled)
}

/// Ce qui empêche de retirer le circuit `i` ; `None` : possible.
pub(super) fn loop_refusal(p: &Plant, i: usize) -> Option<Text> {
    let l = &p.loops[i];
    if !l.installed {
        return Some(text!("ce circuit n'est pas construit"));
    }
    if l.coupled && !others_coupled(p, i) {
        return Some(text!("aucune autre turbine n'est couplée au réseau pour prendre le relais"));
    }
    let core_live = p.core_temp.is_some_and(|t| t > cold_limit(p)) || p.service.core_lit == Some(true);
    if core_live && !(0..LOOPS).any(|j| j != i && p.loops[j].installed && !primary_off(p, j)) {
        return Some(text!("aucun autre circuit n'est en marche pour refroidir le cœur"));
    }
    None
}

/// La centrale est restée comme après une maintenance (pilote fermé entre-temps).
fn left_over(p: &Plant) -> bool {
    p.service.mode_shutdown == Some(true) && (0..LOOPS).any(|i| p.loops[i].installed && sg_isolated(p, i) == Some(true))
}

pub(super) fn sg_isolated(p: &Plant, i: usize) -> Option<bool> {
    Some(valve_shut(p, &feed_valve(i))? && valve_shut(p, &core_outlet_valve(i))?)
}

/// Étapes d'un cycle : chacune attend que la précédente soit faite, et l'élément qu'elle commande doit
/// être confié au pilote.
struct Run<'a, 'b> {
    ctx: &'a mut Ctx<'b>,
    steps: Vec<Step>,
    /// Une étape n'est pas finie : les suivantes attendent.
    blocked: bool,
    /// Remise en service : une étape dont l'élément est sur OFF est sautée, pour ne pas retenir le joueur.
    skip_off: bool,
}

impl Run<'_, '_> {
    fn step(&mut self, label: Text, sub: Subsystem, done: bool, act: impl FnOnce(&mut Ctx) -> StepState) {
        let state = if done {
            StepState::Done
        } else if self.blocked {
            StepState::Waiting
        } else if self.ctx.settings.modes.get(sub) == Mode::Manual {
            self.blocked = !self.skip_off;
            StepState::Player(text!("cet élément est sur OFF : fais-le toi-même, ou remets-le sur AUTO"))
        } else {
            self.blocked = true;
            act(self.ctx)
        };
        self.steps.push(Step { label, subsystem: sub, state, aside: false });
    }

    /// Étape que les suivantes n'attendent pas.
    fn aside(&mut self, label: Text, sub: Subsystem, done: bool, act: impl FnOnce(&mut Ctx) -> StepState) {
        let blocked = self.blocked;
        self.step(label, sub, done, act);
        self.blocked = blocked;
        if let Some(step) = self.steps.last_mut() {
            step.aside = true;
        }
    }
}

/// Met une consigne à 0 et l'y tient, sans la renvoyer à chaque lecture.
fn zero(ctx: &mut Ctx, sub: Subsystem, var: &str, done: bool) {
    let clock = ctx.clock;
    ctx.out.state(sub, var, "0", Some(done), clock);
}

fn valve(ctx: &mut Ctx, sub: Subsystem, name: &str, action: ValveAction) {
    let clock = ctx.clock;
    ctx.out.valve(sub, name, action, ctx.plant.valves.get(name), clock);
}

/// Referme une vanne ouverte par le pilote, puis la rend au jeu.
fn release(ctx: &mut Ctx, sub: Subsystem, name: &str) {
    valve(ctx, sub, name, ValveAction::close_then_release(ctx.plant.valves.get(name)));
}

fn in_progress() -> StepState {
    StepState::Doing(text!("en cours"))
}

#[derive(Debug, Default)]
pub struct Maintenance {
    /// Dernière demande traitée ; `None` au lancement : une demande plus ancienne n'est jamais rejouée.
    last_request: Option<u64>,
    job: Option<Job>,
    notice: Option<(Text, f64)>,
    /// Consigne en rampe de chaque pompe primaire conduite d'ici.
    pump_sp: [Option<f64>; LOOPS],
    waker: primary::Waker,
    /// Pompes primaires, puis pompes des GV, qui ne partent pas malgré l'ordre.
    stuck: [DriftWatch; LOOPS],
    sg_stuck: [DriftWatch; LOOPS],
    /// Vannes de dépressurisation ouvertes.
    venting: bool,
    /// Chaque emplacement de combustible tel qu'il est lu, depuis quand aucun n'a changé, et ceux dont la cellule vient
    /// de quitter le cœur.
    bays: [FuelBay; FUEL_BAYS],
    bays_still: DriftWatch,
    rising: [bool; FUEL_BAYS],
    /// Barres envoyées d'ici à fond : ce qui leur reste à parcourir (%) la dernière fois qu'elles ont avancé, depuis
    /// quand elles n'avancent plus, et depuis quand elles ont un ordre.
    rods_left: Option<f64>,
    rods_still: DriftWatch,
    rods_retry: DriftWatch,
    /// Nombre de barres dans le cœur, et depuis quand il n'a pas changé.
    rods_count: Option<f64>,
    rods_placed: DriftWatch,
    /// Horloge du jeu (min) la dernière fois que le cœur a été vu allumé ; au lancement, l'heure du lancement.
    last_lit: Option<f64>,
    /// Dernier volume (L) qui a bougé pendant le remplissage du CST (le sien, ou celui du réservoir extérieur s'il
    /// faut d'abord l'attendre : `false`), depuis quand il ne bouge plus, et s'il est rendu au joueur pour cela.
    store_mark: Option<(bool, f64)>,
    store_watch: DriftWatch,
    store_stuck: bool,
    /// Pompes de charge du cœur et du condenseur allumées, mais qui ne tournent pas.
    fill_dead: [DriftWatch; 2],
    /// Dernier volume du cœur (L) qui a bougé, et depuis quand il ne bouge plus ; volume au début d'un appoint.
    core_mark: Option<f64>,
    core_still: DriftWatch,
    core_from: Option<f64>,
    /// Niveau du cœur vu stable et bon ; sa vidange ouverte ne le fait pas descendre ; tableau des vannes reçu quand le
    /// pilote l'a refermée.
    core_checked: bool,
    core_stuck: DriftWatch,
    core_closing: Option<u64>,
    /// Réserve de la piscine (L) au début du remplissage ; la dernière fois qu'elle a bougé, avec l'horloge du jeu
    /// (min) ; depuis quand elle ne bouge plus, et depuis quand sa pompe demandée ne tourne pas.
    pool_start: Option<f64>,
    pool_mark: Option<(f64, Option<f64>)>,
    pool_still: DriftWatch,
    pool_dead: DriftWatch,
    /// Dernière fois que le joueur dormait.
    pool_slept: Option<f64>,
    /// Horloge du jeu (min) à la dernière production.
    last_energy: Option<f64>,
    conditions: ConditionTracker,
    report: MaintenanceReport,
}

impl Maintenance {
    /// Reprend une maintenance en cours (mise à jour du pilote, reprise après une erreur).
    pub fn resume(job: Option<Job>) -> Self {
        Self { job, ..Self::default() }
    }

    pub fn job(&self) -> Option<&Job> {
        self.job.as_ref()
    }

    pub fn report(&self) -> &MaintenanceReport {
        &self.report
    }

    /// Automatisme suspendu : la centrale entière est à l'arrêt, c'est ce module qui la conduit.
    pub fn holds(&self, sub: Subsystem) -> bool {
        MaintenanceTarget::Plant.elements().contains(&sub)
            && self.job.as_ref().is_some_and(|j| j.stops_plant() && j.stage != Stage::Stopping)
    }

    /// Ce que la phase affiche pendant que la centrale entière est tenue à l'arrêt. `None` si le cœur s'allume quand même :
    /// la phase mesurée doit alors se voir.
    pub fn upkeep(&self, plant: &Plant) -> Option<Upkeep> {
        if !self.holds(Subsystem::Rods) || plant.service.core_lit == Some(true) {
            return None;
        }
        let r = &self.report;
        let restoring = self.job.as_ref().is_some_and(|j| j.stage == Stage::Restoring);
        let gesture = r.steps.iter().find_map(|step| if let StepState::Player(gesture) = &step.state { Some(gesture.clone()) } else { None });
        let asks = gesture.is_some();
        let detail = match gesture {
            Some(gesture) => text!("à toi : {}", gesture),
            None if restoring => text!("les équipements repartent dans l'ordre"),
            None if r.ready && r.rods_awaited => text!("attends que les barres soient en haut avant de les changer"),
            None if r.ready => text!("prêt, tu peux réparer et remplacer"),
            None => text!("les équipements s'arrêtent dans l'ordre"),
        };
        Some(Upkeep { restoring, detail, asks })
    }

    /// La maintenance de toute la centrale attend un cœur froid.
    pub fn needs_cold_core(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.target == MaintenanceTarget::Plant && j.stage == Stage::Stopping)
    }

    /// Affichage d'un automatisme suspendu.
    pub fn held_reason(&self) -> Text {
        match self.job.as_ref().map(|j| j.stage) {
            Some(Stage::Restoring) => text!("remise en service après la maintenance"),
            _ => text!("centrale en maintenance"),
        }
    }

    /// Fermeture du pilote : les pompes qu'il a lancées pour un remplissage ne tournent pas sans lui.
    pub fn stop_pumps(&self, ctx: &mut Ctx) {
        let Some(changes) = self.job.as_ref().map(|j| &j.changes) else { return };
        let service = &ctx.plant.service;
        let pumps = [
            (changes.filling_core, Subsystem::Primary, CORE_FILL, service.core_fill_switch),
            (changes.filling_condenser, Subsystem::Condenser, condenser::MAKEUP_SWITCH, ctx.plant.condenser.makeup_switch),
            (changes.filling_store, Subsystem::Primary, STORE_PUMP, service.store_pump_switch),
            (changes.reservoir_pump, Subsystem::Primary, RESERVOIR_PUMP, service.reservoir_pump_switch),
        ];
        for (mine, sub, pump, on) in pumps {
            // Même vue arrêtée : l'ordre de marche vient peut-être de partir.
            if mine && on.is_some() && ctx.settings.modes.get(sub) == Mode::Auto {
                let clock = ctx.clock;
                ctx.out.forget_key(pump);
                ctx.out.switch(sub, pump, false, Some(true), clock);
            }
        }
        if changes.draining_condenser && ctx.settings.modes.get(Subsystem::Condenser) == Mode::Auto {
            valve(ctx, Subsystem::Condenser, condenser::PURGE_VALVE, ValveAction::Close);
        }
        if ctx.settings.modes.get(Subsystem::Primary) == Mode::Auto {
            for (mine, name) in [(changes.draining_core, CORE_DRAIN), (changes.draining_store, STORE_DRAIN)] {
                if mine {
                    shut_now(ctx, name);
                }
            }
        }
        if (changes.filling_pool || changes.draining_pool) && ctx.settings.modes.get(Subsystem::Primary) == Mode::Auto {
            ctx.out.forget_key(POOL_PUMP);
            stop_pool(ctx, false);
        }
    }

    /// Avant les automatismes : demande du joueur, puis circuits retirés de leur conduite.
    pub fn prepare(&mut self, plant: &mut Plant, settings: &Settings, clock: f64) {
        let request = settings.maintenance.request;
        if self.last_request.replace(request.seq).is_some_and(|seq| seq != request.seq) {
            self.handle(request.target, plant, clock);
        }
        // Toute la centrale à l'arrêt : aucun circuit en service, donc rien à redire sur leurs pompes et leur eau.
        if self.upkeep(plant).is_some() {
            for l in &mut plant.loops {
                l.in_service = false;
                l.service_reason = None;
            }
        }
        let Some(Job { target: MaintenanceTarget::Loop(i), stage, isolated, .. }) = self.job else { return };
        let relay = others_coupled(plant, i);
        let l = &mut plant.loops[i];
        // Sans autre turbine couplée, celle-ci garde sa charge : elle seule donne le courant.
        l.retiring = stage == Stage::Securing || stage == Stage::Stopping && (relay || !l.coupled);
        l.held = stage != Stage::Stopping;
        if isolated {
            l.in_service = false;
            l.service_reason = None;
        }
    }

    fn handle(&mut self, target: Option<MaintenanceTarget>, plant: &Plant, clock: f64) {
        self.notice = None;
        match (target, self.job.as_mut()) {
            (None, Some(job)) if job.stage == Stage::Stopping => self.job = None,
            (None, Some(job)) => {
                job.stage = Stage::Restoring;
                job.isolated = false;
                self.pump_sp = [None; LOOPS];
            }
            (None, None) if left_over(plant) => {
                let mut job = Job::new(MaintenanceTarget::Plant, Stage::Restoring);
                for i in (0..LOOPS).filter(|&i| plant.loops[i].installed) {
                    for name in [feed_valve(i), core_outlet_valve(i)] {
                        if valve_shut(plant, &name) == Some(true) {
                            job.changes.closed_valves.push(name);
                        }
                    }
                    let vents = [turbine_vent(i), secondary::drain_valve(i)];
                    job.changes.opened_valves.extend(vents.into_iter().filter(|name| !closing(plant, name)));
                    job.changes.primary_pumps.push(i);
                }
                let vents = [condenser::PURGE_VALVE, CORE_VENT, CORE_DRAIN, STORE_DRAIN];
                job.changes.opened_valves.extend(vents.into_iter().filter(|name| !closing(plant, name)).map(String::from));
                self.job = Some(job);
            }
            (None, None) => {}
            (Some(target), Some(job)) if job.target != target => {
                self.notice = Some((text!("une maintenance est déjà en cours : remets d'abord en service"), clock + NOTICE_S));
            }
            // Annule une remise en service : ce qui a été relancé est arrêté de nouveau.
            (Some(_), Some(job)) => {
                if job.stage == Stage::Restoring {
                    job.stage = Stage::Stopping;
                    job.released = false;
                }
            }
            (Some(target), None) => {
                let refusal = match target {
                    MaintenanceTarget::Loop(i) if i < LOOPS => loop_refusal(plant, i),
                    MaintenanceTarget::Loop(_) => return,
                    MaintenanceTarget::Plant => None,
                };
                match refusal {
                    Some(why) => self.notice = Some((why, clock + NOTICE_S)),
                    None => self.job = Some(Job::new(target, Stage::Stopping)),
                }
            }
        }
    }

    /// Après les automatismes : commandes de la maintenance et ce qu'elle montre au joueur.
    pub fn step(&mut self, ctx: &mut Ctx, program: Option<CoreProgram>) {
        let p = ctx.plant;
        if p.loops.iter().any(|l| l.coupled) || self.last_energy.is_none() || self.last_energy > p.time_stamp {
            self.last_energy = p.time_stamp;
        }
        if p.service.core_lit == Some(true) || self.last_lit.is_none() || self.last_lit > p.time_stamp {
            self.last_lit = p.time_stamp;
        }
        if self.notice.as_ref().is_some_and(|(_, until)| ctx.clock > *until) {
            self.notice = None;
        }
        if self.rods_count != p.rods_installed {
            self.rods_count = p.rods_installed;
            self.rods_placed.reset();
        }
        self.rods_placed.check(true, ctx.clock, RODS_PLACED_S);
        let before = std::mem::replace(&mut self.bays, p.service.bays);
        for (i, (old, new)) in before.iter().zip(&p.service.bays).enumerate().filter(|(_, (old, new))| old.state != new.state) {
            self.rising[i] = old.lowered() && new.empty();
            self.bays_still.reset();
        }
        self.bays_still.check(true, ctx.clock, BAY_TRAVEL_S);
        let mut steps = Vec::new();
        if let Some(mut job) = self.job.take() {
            let mut run = Run { ctx, steps: Vec::new(), blocked: false, skip_off: job.stage == Stage::Restoring };
            let finished = match (job.target, job.stage) {
                (MaintenanceTarget::Plant, Stage::Restoring) => self.restore_plant(&mut run, &mut job),
                (MaintenanceTarget::Loop(i), Stage::Restoring) => self.restore_loop(&mut run, &mut job, i),
                (MaintenanceTarget::Plant, _) => self.secure_plant(&mut run, &mut job, program),
                (MaintenanceTarget::Loop(i), _) => self.secure_loop(&mut run, &mut job, i),
            };
            steps = run.steps;
            self.job = (!finished).then_some(job);
        }
        for step in &steps {
            if let StepState::Player(gesture) = &step.state {
                ctx.alert(Level::Warning, step.subsystem, text!("Maintenance, à toi : {} ({})", gesture, step.label));
            }
        }
        let ready = self.job.as_ref().is_some_and(|j| j.stage == Stage::Securing)
            && steps.iter().all(|s| s.aside || s.state == StepState::Done);
        let rods_awaited = ctx.settings.maintenance.lift_rods
            && self.job.as_ref().is_some_and(|j| j.stops_plant() && j.stage == Stage::Securing && !j.changes.rods_lifted);
        let idle_minutes = self.last_energy.zip(p.time_stamp).map(|(last, now)| now - last);
        if self.job.as_ref().is_some_and(|j| j.target == MaintenanceTarget::Plant)
            && p.difficulty.is_none_or(|d| d >= 1.0)
            && let Some(idle) = idle_minutes.filter(|m| *m >= IDLE_ALERT_MIN)
        {
            ctx.alert(
                Level::Warning,
                Subsystem::Grid,
                text!(
                    "Aucune énergie fournie depuis {:.0} h de jeu : au bout de 12 h, le jeu retire une licence. Demande un « arrêt \
                     de maintenance » au centre de communications",
                    (idle / 60.0).floor()
                ),
            );
        }
        let job = self.job.as_ref().filter(|j| !j.released);
        let rows = self.conditions.rows(p, ctx.core, job);
        // Conseil au joueur : le pilote n'arrête rien de lui-même pour une usure.
        // Pendant une maintenance, ce qui est prêt à être réparé n'a plus besoin d'alerte.
        for row in rows.iter().filter(|row| row.grade() == Grade::Stop && (row.missing.is_some() || job.is_none())) {
            ctx.alert(Level::Warning, row.part.subsystem(), row.warning());
        }
        self.report = MaintenanceReport {
            steps,
            ready,
            rods_awaited,
            rows,
            filtered: p.valves.wear.as_ref().is_some_and(|w| w.filtered),
            unread: p.valves.wear.as_ref().map(|w| w.unread.clone()).unwrap_or_default(),
            reading: self.conditions.reading(),
            notice: self.notice.as_ref().map(|(why, _)| why.clone()),
            loops: std::array::from_fn(|i| loop_refusal(p, i)),
            leftover: self.job.is_none() && left_over(p),
            idle_minutes,
            job: self.job.clone(),
        };
    }

    /// Ordre en rampe à une pompe primaire. Vrai quand elle est arrivée.
    fn drive_pump(&mut self, ctx: &mut Ctx, i: usize, target: f64, rate: f64) {
        let current = self.pump_sp[i].or(ctx.plant.primary[i].ordered).unwrap_or(target);
        let next = ramp(current, target, rate, ctx.dt);
        self.pump_sp[i] = Some(next);
        let clock = ctx.clock;
        ctx.out.number(Subsystem::Primary, &primary::pump_var(i), next, 0.5, clock);
    }

    /// Relance d'une pompe primaire : étape à afficher.
    fn restart_pump(&mut self, ctx: &mut Ctx, i: usize, rate: f64) -> StepState {
        let pump = &ctx.plant.primary[i];
        // Remplacée pendant la rampe, elle est revenue à 0 % : la rampe reprend du début.
        if self.waker.wakes(ctx, i) {
            self.pump_sp[i] = Some(PUMP_MIN_ORDER);
        }
        self.drive_pump(ctx, i, pump_speed::resting(i, ctx.plant, ctx.settings, &ctx.factors), rate);
        let dead = !pump.running() && self.pump_sp[i].is_some_and(|sp| sp >= PUMP_ORDER_MIN);
        if self.stuck[i].check(dead, ctx.clock, PUMP_START_S) {
            return StepState::Player(text!("mets l'interrupteur de la pompe primaire {} sur marche", i + 1));
        }
        StepState::Doing(text!("pompe {} à {:.0} %", i + 1, self.pump_sp[i].unwrap_or(0.0)))
    }

    /// Envoie à fond, vers le haut (`out`) ou dans le cœur, les bancs qui n'y sont pas encore : étape à afficher.
    fn move_rods(&mut self, ctx: &mut Ctx, out: bool, late: &[usize]) -> StepState {
        let p = ctx.plant;
        let clock = ctx.clock;
        let scale = ctx.settings.commands.rods_100_is_inserted;
        let target = if out { 100.0 } else { 0.0 };
        let gap = |i: usize| rods_at(p, i).map_or(0.0, |x| (target - x).abs());
        let furthest = late.iter().copied().map(gap).fold(0.0, f64::max);
        let position = reactor::pos_text((target - furthest).abs(), scale);
        if self.rods_placed.elapsed(clock) < RODS_PLACED_S {
            self.rods_left = None;
            return StepState::Doing(position);
        }
        let left = late.iter().copied().map(gap).sum::<f64>();
        if self.rods_left.is_none_or(|mark| (mark - left).abs() >= RODS_STEP) {
            self.rods_left = Some(left);
            self.rods_still.reset();
        }
        let stuck = self.rods_still.check(true, clock, RODS_STUCK_S);
        // Le jeu ignore l'ordre donné à un banc que le joueur n'a pas activé : il est redonné jusqu'à ce qu'il soit pris.
        let again = self.rods_retry.check(true, clock, RETRY_S);
        if again {
            self.rods_retry.reset();
        }
        for &i in late {
            let taken = p.rod_banks[i].ordered.is_some_and(|x| (x - target).abs() < RODS_STEP);
            let var = rods_var(p, i);
            if again && !taken {
                ctx.out.forget_key(&var);
            }
            ctx.out.number(Subsystem::Rods, &var, Plant::extraction_to_game(target, scale), 0.1, clock);
        }
        if stuck {
            return StepState::Player(text!(
                "les barres ne bougent plus (emplacement {}) : active leur banc sur le panneau des barres, ou vérifie leur pompe \
                 hydraulique et son courant",
                super::cells::numbers(late.iter().copied())
            ));
        }
        StepState::Doing(position)
    }

    /// Un emplacement lu vide l'est vraiment : sa cellule n'est pas en route.
    fn bays_settled(&self, clock: f64) -> bool {
        self.bays_still.elapsed(clock) >= BAY_TRAVEL_S
    }

    /// Barres remontées à fond pour que le joueur les change, une seule fois : ensuite, il en fait ce qu'il veut.
    fn lift_rods(&mut self, run: &mut Run, changes: &mut Changes) {
        let p = run.ctx.plant;
        let late = rods_late(p, true);
        let unfueled = no_fuel(p) && p.service.core_lit != Some(true) && self.bays_settled(run.ctx.clock);
        changes.rods_lifted |= unfueled && late.is_empty();
        run.aside(text!("Barres de contrôle remontées à fond"), Subsystem::Rods, changes.rods_lifted, |ctx| {
            if unfueled {
                self.move_rods(ctx, true, &late)
            } else {
                StepState::Doing(text!("attend que tout le combustible soit hors du cœur"))
            }
        });
    }

    fn pump_restarted(&self, ctx: &Ctx, i: usize) -> bool {
        let pump = &ctx.plant.primary[i];
        let wanted = pump_speed::resting(i, ctx.plant, ctx.settings, &ctx.factors);
        !pump.installed || pump.running() && pump.ordered.is_some_and(|x| x >= wanted - 1.0)
    }

    fn secure_plant(&mut self, run: &mut Run, job: &mut Job, program: Option<CoreProgram>) -> bool {
        let p = run.ctx.plant;
        let s = run.ctx.settings;
        let options = &s.maintenance;
        let installed: Vec<usize> = (0..LOOPS).filter(|&i| p.loops[i].installed).collect();
        let limit = cold_limit(p);

        // Remise en service annulée : la piscine sera remplie à la prochaine.
        if job.changes.filling_pool && s.modes.get(Subsystem::Primary) != Mode::Manual {
            job.changes.filling_pool = !stop_pool(run.ctx, pool_off(p));
        }
        job.changes.pool_done = false;
        self.pool_start = None;
        // De même pour la purge du condenseur : elle se referme, sauf s'il va être vidé.
        if options.empty_circuits && std::mem::take(&mut job.changes.draining_condenser) {
            note(&mut job.changes.opened_valves, condenser::PURGE_VALVE.to_string());
        }
        drain_condenser(run, &mut job.changes, Drain::Stop);
        // Et pour le niveau du cœur que la remise en service était en train de régler.
        if options.empty_circuits {
            let valves = [(&mut job.changes.draining_core, CORE_DRAIN), (&mut job.changes.draining_store, STORE_DRAIN)];
            let open: Vec<&str> = valves.into_iter().filter_map(|(mine, name)| std::mem::take(mine).then_some(name)).collect();
            open.into_iter().for_each(|name| note(&mut job.changes.opened_valves, name.to_string()));
        } else if s.modes.get(Subsystem::Primary) != Mode::Manual {
            self.stop_core_drain(run.ctx, &mut job.changes);
        }
        if s.modes.get(Subsystem::Primary) == Mode::Manual {
            leave_core(run.ctx, &mut job.changes);
        } else {
            stop_core_fill(run.ctx, &mut job.changes);
        }

        // 1. L'arrêt et le refroidissement sont le travail du programme du cœur.
        let coupled: Vec<Text> = (0..LOOPS).filter(|&i| p.loops[i].coupled).map(|i| Text::raw((i + 1).to_string())).collect();
        let cold = core_ready(p) && !matches!(program, Some(CoreProgram::Stop | CoreProgram::Cooldown));
        let secured = job.stage == Stage::Securing;
        run.step(text!("Cœur arrêté et froid"), Subsystem::Rods, cold || secured, |ctx| {
            let temp = super::show(ctx.plant.core_temp, 0, "°C");
            if program == Some(CoreProgram::Run) {
                return StepState::Player(text!("le cœur est relancé : appuie sur « Mettre à l'arrêt », ou annule la maintenance"));
            }
            // Barres usées : le bore tient le cœur froid sans l'éteindre, et le jeu refuse alors les réparations.
            if program == Some(CoreProgram::Shutdown) && ctx.plant.service.core_lit == Some(true) && ctx.plant.core_temp.is_some_and(|t| t <= limit) {
                return StepState::Player(text!(
                    "le cœur est froid mais encore un peu allumé, et le jeu refuse alors les réparations : mets-le en mode SHUTDOWN et \
                     remonte sa cellule"
                ));
            }
            if program == Some(CoreProgram::Shutdown) {
                return StepState::Player(text!("appuie sur « Refroidir le cœur » : il est à {temp}, il faut {limit:.0} °C au plus"));
            }
            StepState::Doing(text!("cœur à {temp}, il faut {limit:.0} °C au plus"))
        });
        run.step(text!("Turbines découplées du réseau"), Subsystem::Turbine, coupled.is_empty(), |_| {
            StepState::Player(text!("ouvre le disjoncteur : turbine {}", coupled.joined(", ")))
        });
        if job.stage == Stage::Stopping {
            if run.blocked {
                return false;
            }
            job.stage = Stage::Securing;
        }
        if rods_loose(p) || p.service.core_lit == Some(true) {
            // Les pompes sont arrêtées : ces barres rentrent sans attendre le joueur.
            let loose: Vec<usize> = rods_late(p, false).into_iter().filter(|&i| cell_inside(p, i)).collect();
            if !loose.is_empty() && s.modes.get(Subsystem::Rods) != Mode::Manual {
                self.move_rods(run.ctx, false, &loose);
            }
            run.ctx.alert(
                Level::Critical,
                Subsystem::Rods,
                text!("Barres sorties ou cœur allumé pendant la maintenance : les pompes sont arrêtées, enfonce toutes les barres"),
            );
        } else if let Some(temp) = p.core_temp.filter(|t| *t > limit + REHEAT_MARGIN) {
            run.ctx.alert(
                Level::Warning,
                Subsystem::Rods,
                text!(
                    "Le cœur se réchauffe pendant la maintenance ({temp:.0} °C, il faut {limit:.0} °C au plus pour réparer) : remets en \
                     service pour le refroidir"
                ),
            );
        }

        // 2. Le reste, dans l'ordre de la procédure du jeu.
        run.step(text!("Cœur en mode SHUTDOWN"), Subsystem::Rods, p.service.mode_shutdown != Some(false), |ctx| {
            let clock = ctx.clock;
            ctx.out.state(Subsystem::Rods, CORE_MODE, "SHUTDOWN", Some(false), clock);
            in_progress()
        });
        let c = &p.condenser;
        let ejectors = [
            (condenser::EJECTOR_OPERATIONAL, shut(c.ejector_operational_ordered)),
            (condenser::EJECTOR_STARTUP, shut(c.ejector_startup_ordered)),
            (condenser::RETURN_VALVE, shut(c.return_ordered)),
        ];
        let vacuum_off = c.vacuum_pump_active != Some(true);
        let makeup_off = c.makeup_switch != Some(true);
        run.step(
            text!("Vide et appoint du condenseur arrêtés"),
            Subsystem::Condenser,
            ejectors.iter().all(|(_, off)| *off) && vacuum_off && makeup_off,
            |ctx| {
                for (var, off) in ejectors {
                    zero(ctx, Subsystem::Condenser, var, off);
                }
                let clock = ctx.clock;
                ctx.out.state(Subsystem::Condenser, condenser::VACUUM_PUMP, "STOP", Some(vacuum_off), clock);
                ctx.out.switch(Subsystem::Condenser, condenser::MAKEUP_SWITCH, false, Some(makeup_off).map(|off| !off), clock);
                in_progress()
            },
        );
        let boron = [(reactor::DOSAGE_VAR, shut(p.boron_dosage_ordered)), (reactor::FILTER_VAR, shut(p.boron_filter_ordered))];
        run.step(text!("Injection et filtration du bore arrêtées"), Subsystem::Boron, boron.iter().all(|(_, off)| *off), |ctx| {
            for (var, off) in boron {
                zero(ctx, Subsystem::Boron, var, off);
            }
            in_progress()
        });
        let steam: Vec<(String, bool)> = (0..LOOPS)
            .filter(|&i| p.loops[i].turbine_installed)
            .flat_map(|i| [(turbine::mscv_var(i), shut(p.loops[i].mscv_actual)), (turbine::bypass_var(i), shut(p.loops[i].bypass_actual))])
            .collect();
        run.step(text!("Admission et contournement des turbines fermés"), Subsystem::Turbine, steam.iter().all(|(_, off)| *off), |ctx| {
            for (var, off) in &steam {
                zero(ctx, Subsystem::Turbine, var, *off);
            }
            in_progress()
        });
        for &i in &installed {
            if !sg_pump_off(p, i) {
                note(&mut job.changes.sg_pumps, i);
            }
        }
        run.step(text!("Pompes des GV arrêtées"), Subsystem::SteamGen, installed.iter().all(|&i| sg_pump_off(p, i)), |ctx| {
            for &i in &installed {
                zero(ctx, Subsystem::SteamGen, &secondary::sg_pump_var(i), sg_pump_off(p, i));
            }
            in_progress()
        });
        let circulation_off = c.circ_active.or(c.circ_switch) != Some(true);
        run.step(text!("Circulation du condenseur arrêtée"), Subsystem::Condenser, circulation_off, |ctx| {
            let clock = ctx.clock;
            zero(ctx, Subsystem::Condenser, condenser::CIRC_SPEED, false);
            ctx.out.switch(Subsystem::Condenser, condenser::CIRC_SWITCH, false, ctx.plant.condenser.circ_switch, clock);
            in_progress()
        });
        let running: Vec<usize> = (0..LOOPS).filter(|&i| p.primary[i].installed && !primary_off(p, i)).collect();
        run.step(text!("Pompes primaires arrêtées"), Subsystem::Primary, running.is_empty(), |ctx| {
            for &i in &running {
                note(&mut job.changes.primary_pumps, i);
                zero(ctx, Subsystem::Primary, &primary::pump_var(i), false);
            }
            in_progress()
        });
        self.close_valves(run, job, &installed);
        let connected: Vec<usize> =
            p.valves.resistor_banks.map_or(Vec::new(), |banks| (0..BANKS).filter(|&i| banks[i].connected()).collect());
        run.step(text!("Bancs de résistances débranchés"), Subsystem::Grid, connected.is_empty(), |ctx| {
            for &i in &connected {
                note(&mut job.changes.banks, i);
                let clock = ctx.clock;
                ctx.out.switch(Subsystem::Grid, &grid::bank_switch(i), false, Some(true), clock);
            }
            in_progress()
        });

        // 3. Options du joueur, que le jeu n'exige pas.
        if options.half_pool {
            self.halve_pool(run, &mut job.changes);
        } else {
            stop_draining(run.ctx, &mut job.changes);
            (job.changes.pool_from, job.changes.pool_low) = (None, false);
        }
        if options.depressurize {
            self.depressurize(run, job);
        }
        if options.lift_fuel || options.lift_rods {
            let lowered: Vec<usize> = (0..FUEL_BAYS).filter(|&i| p.service.bays[i].lowered()).collect();
            let settled = self.bays_settled(run.ctx.clock);
            let rising = self.rising.iter().filter(|&&rising| rising && !settled).count();
            run.step(text!("Combustible remonté"), Subsystem::Rods, lowered.is_empty() && rising == 0, |ctx| {
                for &i in &lowered {
                    note(&mut job.changes.fuel_bays, i);
                    let clock = ctx.clock;
                    ctx.out.state(Subsystem::Rods, &bay_var(i), "UNLOAD", Some(false), clock);
                }
                StepState::Doing(text!("{} emplacement(s) à remonter", lowered.len() + rising))
            });
        }
        if options.lift_rods {
            self.lift_rods(run, &mut job.changes);
        } else {
            job.changes.rods_lifted = false;
        }
        let mut circuits = Vec::new();
        if options.empty_circuits {
            circuits.push(turbine_steam(p, text!("Vapeur des turbines évacuée"), &installed));
        }
        if options.empty_circuits || options.drain {
            circuits.push(sg_water(p, s, &installed));
        }
        if options.empty_circuits {
            circuits.push(Circuit {
                label: text!("Condenseur vidé"),
                sub: Subsystem::Condenser,
                outlets: vec![water_outlet(condenser::PURGE_VALVE, c.volume)],
                wait: None,
                left: text!("reste {}", super::show(c.volume, 0, "L")),
            });
            circuits.push(self.core_water(run, &mut job.changes, options.empty_store));
        }
        empty(run, job, circuits);
        Self::wait_alternators(run, &installed);
        false
    }

    /// Un alternateur lancé met plusieurs minutes de jeu à s'arrêter : rien à faire qu'attendre.
    fn wait_alternators(run: &mut Run, loops: &[usize]) {
        let p = run.ctx.plant;
        let fastest = loops.iter().filter(|&&i| p.loops[i].turbine_installed).filter_map(|&i| p.loops[i].rpm).fold(0.0, f64::max);
        run.step(text!("Turbines immobiles"), Subsystem::Turbine, fastest <= ALTERNATOR_RPM, |_| {
            StepState::Doing(text!("{fastest:.0} tr/min, il faut {ALTERNATOR_RPM:.0} au plus"))
        });
    }

    /// Fait tomber la pression du circuit primaire, puis referme : elle remonte peu, cœur froid et
    /// chauffage coupé.
    fn depressurize(&mut self, run: &mut Run, job: &mut Job) {
        let p = run.ctx.plant;
        let pressure = p.pressurizer_pressure;
        self.venting = pressure.is_some_and(|x| x > if self.venting { LOW_PRESSURE } else { LOW_PRESSURE_BACK });
        let valves = [primary::SPRAY_VALVE, primary::VENT_VALVE];
        let closed = valves.iter().all(|v| !job.changes.opened_valves.iter().any(|o| o == v) || valve_shut(p, v) != Some(false));
        let venting = self.venting;
        run.step(text!("Pression du circuit primaire tombée"), Subsystem::Pressurizer, !venting && closed, |ctx| {
            let heated = ctx.plant.service.heaters_on == Some(true);
            for name in valves {
                if venting && !heated {
                    note(&mut job.changes.opened_valves, name.to_string());
                    valve(ctx, Subsystem::Pressurizer, name, ValveAction::Open);
                } else if job.changes.opened_valves.iter().any(|v| v == name) {
                    release(ctx, Subsystem::Pressurizer, name);
                }
            }
            if heated {
                return StepState::Player(text!("coupe le chauffage et le thermostat du pressuriseur"));
            }
            StepState::Doing(text!("{} au pressuriseur", super::show(pressure, 1, "bar")))
        });
    }

    /// Minutes de jeu avant que le combustible ne chauffe plus du tout. Remonté, il ne craint rien.
    fn afterheat_left(&self, p: &Plant) -> Option<f64> {
        if !p.service.bays.iter().any(|bay| bay.lowered()) {
            return None;
        }
        let lasts = if p.difficulty.is_some_and(|d| d < 2.0) { AFTERHEAT_MIN } else { AFTERHEAT_ADVANCED_MIN };
        let since = p.time_stamp? - self.last_lit?;
        Some(lasts - since).filter(|left| *left > 0.0)
    }

    /// Eau du cœur : elle passe par sa réserve (CST), normalement pleine, dont la vidange fait la place. Celle-ci
    /// se referme dès que le cœur est vide, pour garder de quoi le remplir ; `empty_store` : la réserve aussi.
    fn core_water(&self, run: &mut Run, changes: &mut Changes, empty_store: bool) -> Circuit {
        let p = run.ctx.plant;
        let (water, store) = (p.service.core_water, p.service.primary_store);
        // Le remplissage d'une remise en service annulée s'arrête d'abord.
        if !run.blocked && run.ctx.settings.modes.get(Subsystem::Primary) != Mode::Manual {
            if p.service.core_fill_switch == Some(true) {
                let clock = run.ctx.clock;
                run.ctx.out.switch(Subsystem::Primary, CORE_FILL, false, Some(true), clock);
            }
            if stop_store(run.ctx, changes) {
                changes.filling_store = false;
            }
        }
        let core_empty = water.is_some_and(|l| l <= EMPTY_L);
        let draining = valve_open(p, CORE_DRAIN) == Some(true);
        let mut outlets = vec![water_outlet(CORE_VENT, water), water_outlet(CORE_DRAIN, water)];
        // Sans mesure de l'eau, ou tant que celle du cœur n'arrive pas, la réserve se viderait pour rien.
        if core_empty || draining && water.is_some() {
            outlets.push(water_outlet(STORE_DRAIN, if core_empty && empty_store { store } else { water }));
        }
        let wait = self.afterheat_left(p).filter(|_| !draining && !core_empty).map(|minutes| {
            text!("le combustible dégage encore un peu de chaleur : le cœur garde son eau encore {:.0} min de jeu", minutes.ceil())
        });
        let left = if core_empty { store } else { water };
        let label = if empty_store { text!("Cœur et sa réserve d'eau (CST) vidés") } else { text!("Cœur vidé") };
        Circuit { label, sub: Subsystem::Primary, outlets, wait, left: text!("reste {}", super::show(left, 0, "L")) }
    }

    fn close_valves(&mut self, run: &mut Run, job: &mut Job, loops: &[usize]) {
        let p = run.ctx.plant;
        let open: Vec<String> = loops
            .iter()
            .flat_map(|&i| [core_outlet_valve(i), feed_valve(i)])
            .filter(|name| valve_shut(p, name) == Some(false))
            .collect();
        run.step(text!("Vannes des GV fermées"), Subsystem::SteamGen, open.is_empty(), |ctx| {
            for name in &open {
                note(&mut job.changes.closed_valves, name.clone());
                valve(ctx, Subsystem::SteamGen, name, ValveAction::Close);
            }
            in_progress()
        });
    }

    fn restore_plant(&mut self, run: &mut Run, job: &mut Job) -> bool {
        let p = run.ctx.plant;
        if job.released {
            return self.finish_restart(run, job);
        }
        // Les barres d'abord, qui que ce soit qui les ait sorties : elles mettent 2 min à rentrer, pendant que l'eau revient.
        job.changes.rods_lifted = false;
        let late = rods_late(p, false);
        let placed = (0..FUEL_BAYS).any(|i| rods_at(p, i).is_some());
        let rods_in = placed && late.is_empty();
        if placed || p.rods_extraction.is_some() {
            run.aside(text!("Barres de contrôle enfoncées à fond"), Subsystem::Rods, rods_in, |ctx| {
                if placed { self.move_rods(ctx, false, &late) } else { StepState::Player(text!("installe les barres de contrôle")) }
            });
        }
        self.reopen_valves(run, job);
        drain_condenser(run, &mut job.changes, if run.blocked { Drain::Finish } else { Drain::Start });
        self.refill_store(run, job);
        self.refill_pool(run, &mut job.changes, true);
        let service = &p.service;
        let c = &p.condenser;
        let clock = run.ctx.clock;
        let dead = |on: Option<bool>, runs: Option<bool>| on == Some(true) && runs == Some(false);
        let core_dead = self.fill_dead[0].check(dead(service.core_fill_switch, service.core_fill_active), clock, FILL_STUCK_S);
        let condenser_dead = self.fill_dead[1].check(dead(c.makeup_switch, c.makeup_active), clock, FILL_STUCK_S);
        let core_pumping = service.core_fill_switch == Some(true);
        let missing = service.core_water.map_or(0.0, |l| (CORE_WATER_NORMAL - l).max(0.0));
        let (store, needed) = (service.primary_store.unwrap_or(0.0), missing + SOURCE_EMPTY);
        let short = !can_draw(service.primary_store, missing, core_pumping);
        let supplied = job.changes.filling_store && !self.store_stuck && closing(p, STORE_DRAIN);
        let asleep = p.sim_speed.is_some_and(|speed| speed >= SLEEP_SPEED);
        let core = Tank {
            label: text!("Eau du cœur remise ({CORE_GAUGE_NORMAL:.0} sur le cadran du jeu)"),
            sub: Subsystem::Primary,
            pump: CORE_FILL,
            pumping: core_pumping,
            dead: core_dead,
            volume: service.core_water,
            low: CORE_WATER_LOW,
            target: CORE_WATER_NORMAL,
            stop_at: core_stop(p.sim_speed, core_pumping),
            obstacle: if ![CORE_VENT, CORE_DRAIN].iter().all(|name| closing(p, name)) {
                Some(text!("referme l'évent et la vidange du cœur (RCV) : son eau repartirait"))
            } else if short && !supplied {
                Some(text!("remplis le réservoir de stockage du circuit primaire (CST) : {store:.0} L, il en faut {needed:.0}"))
            } else {
                None
            },
            waiting: if short {
                Some(text!("attend que le CST ait de quoi le remplir d'une traite : {store:.0} L, il en faut {needed:.0}"))
            } else {
                asleep.then(|| text!("attend que tu te réveilles : pendant ton sommeil, sa pompe le remplirait trop avant de s'arrêter"))
            },
        };
        let percent = p.condenser_capacity(run.ctx.settings.condenser.capacity) / 100.0;
        // Tant que le cœur se remplit, il prend de l'avance : les GV y puiseront ensuite plus vite que son appoint.
        let levels = &run.ctx.settings.condenser;
        let level = if job.changes.filling_core { levels.makeup_off_above.max(levels.makeup_on_below) } else { levels.makeup_on_below };
        let condenser = Tank {
            label: text!("Eau du condenseur remise"),
            sub: Subsystem::Condenser,
            pump: condenser::MAKEUP_SWITCH,
            pumping: c.makeup_switch == Some(true),
            dead: condenser_dead,
            volume: c.volume,
            low: CONDENSER_LOW * percent,
            target: level.max(CONDENSER_LOW) * percent,
            stop_at: level.max(CONDENSER_LOW) * percent,
            obstacle: (!closing(p, condenser::PURGE_VALVE)).then(|| text!("referme la vidange du condenseur : son eau repartirait")),
            waiting: run
                .ctx
                .asleep
                .then(|| text!("en pause pendant ton sommeil et juste après : sa pompe le remplirait trop avant de s'arrêter")),
        };
        // En même temps : leurs pompes ne puisent pas dans la même cuve. Les étapes suivantes attendent les deux.
        let blocked = run.blocked;
        refill(run, &mut job.changes.filling_core, core);
        let core_waits = std::mem::replace(&mut run.blocked, blocked);
        refill(run, &mut job.changes.filling_condenser, condenser);
        run.blocked |= core_waits;
        run.step(text!("Cœur en mode NOMINAL"), Subsystem::Rods, p.service.mode_shutdown != Some(true), |ctx| {
            let clock = ctx.clock;
            ctx.out.state(Subsystem::Rods, CORE_MODE, "NOMINAL", Some(false), clock);
            in_progress()
        });
        // Un emplacement vidé ou rempli par le joueur entre-temps n'est plus l'affaire du pilote.
        let settled = self.bays_settled(clock);
        job.changes.fuel_bays.retain(|&i| p.service.bays[i].raised() || p.service.bays[i].empty() && !settled);
        let hatches: Vec<Text> = job
            .changes
            .fuel_bays
            .iter()
            .filter(|&&i| p.service.bays[i].hatch_open == Some(true))
            .map(|i| Text::raw((i + 1).to_string()))
            .collect();
        let bays = job.changes.fuel_bays.clone();
        // Sans ses barres, une cellule redescendue chaufferait à fond : elle reste en haut.
        let bare: Vec<usize> = bays.iter().copied().filter(|&i| p.rod_banks[i].missing()).collect();
        // Rien ne descend tant que toutes les barres présentes, et celles de cette cellule, ne sont pas lues à fond.
        let held = |i: usize| late.is_empty() && rods_at(p, i).is_some_and(|x| x <= RODS_IN);
        // Circuit primaire sur OFF : c'est le joueur qui remet l'eau, et rien ne redescend dans un cœur vide.
        let dry = p.service.core_water.is_some_and(|l| l < CORE_WATER_LOW);
        if !bays.is_empty() {
            run.step(text!("Combustible redescendu"), Subsystem::Rods, false, |ctx| {
                if dry {
                    return StepState::Player(text!("remets d'abord l'eau du cœur"));
                }
                for &i in &bays {
                    let bay = &ctx.plant.service.bays[i];
                    if bay.raised() && bay.hatch_open != Some(true) && held(i) {
                        let clock = ctx.clock;
                        ctx.out.state(Subsystem::Rods, &bay_var(i), "LOAD", Some(false), clock);
                    }
                }
                if !bare.is_empty() {
                    StepState::Player(text!(
                        "installe les barres de contrôle avant que le combustible redescende : emplacement {}",
                        super::cells::numbers(bare.iter().copied())
                    ))
                } else if !hatches.is_empty() {
                    StepState::Player(text!("referme la trappe du combustible : emplacement {}", hatches.joined(", ")))
                } else if !bays.iter().all(|&i| held(i)) {
                    StepState::Doing(text!("attend que les barres soient enfoncées à fond"))
                } else {
                    in_progress()
                }
            });
        }
        let banks = p.valves.resistor_banks;
        job.changes.banks.retain(|&i| banks.is_some_and(|b| b[i].present() && !b[i].connected()));
        let banks = job.changes.banks.clone();
        run.step(text!("Bancs de résistances rebranchés"), Subsystem::Grid, banks.is_empty(), |ctx| {
            for &i in &banks {
                let clock = ctx.clock;
                ctx.out.switch(Subsystem::Grid, &grid::bank_switch(i), true, Some(false), clock);
            }
            in_progress()
        });
        self.restart_sg_pumps(run, job);
        job.changes.primary_pumps.retain(|&i| !self.pump_restarted(run.ctx, i));
        let pumps = job.changes.primary_pumps.clone();
        run.step(text!("Pompes primaires relancées"), Subsystem::Primary, pumps.is_empty(), |ctx| {
            let rate = ctx.settings.primary.ramp;
            let states: Vec<StepState> = pumps.iter().map(|&i| self.restart_pump(ctx, i, rate)).collect();
            states.iter().find(|s| matches!(s, StepState::Player(_))).or(states.last()).cloned().unwrap_or(StepState::Done)
        });
        // Les pompes tournent : les automatismes reprennent la main, il reste les remplissages. Mais pas avec des barres
        // sorties : celui du cœur y verrait un démarrage en cours, et le continuerait sans que le joueur l'ait demandé.
        let rods_kept = p.rods_extraction.is_some() && !rods_in && run.ctx.settings.modes.get(Subsystem::Rods) != Mode::Manual;
        job.released = !run.blocked && !rods_kept;
        false
    }

    /// Dernière partie de la remise en service, automatismes en marche : le CST finit de se remplir, les GV et le
    /// bore reviennent par leurs propres automatismes. Vrai quand tout est prêt.
    fn finish_restart(&mut self, run: &mut Run, job: &mut Job) -> bool {
        let p = run.ctx.plant;
        let s = run.ctx.settings;
        drain_condenser(run, &mut job.changes, Drain::Finish);
        // Le joueur a déjà lancé le démarrage : il suit le bore et les GV sur leurs pages.
        let idle = p.rods_extraction.is_none_or(|x| x <= RODS_IN) && p.service.core_lit != Some(true);
        let level_over = self.level_core(run, &mut job.changes, idle);
        self.refill_store(run, job);
        let pool_over = self.refill_pool(run, &mut job.changes, idle);
        let auto = |sub: Subsystem| s.modes.get(sub) == Mode::Auto;
        if idle && auto(Subsystem::SteamGen) {
            let lowest = (0..LOOPS).filter(|&i| p.loops[i].installed).filter_map(|i| p.sg_level(i, s.steam_gen.capacity)).reduce(f64::min);
            let full = lowest.is_none_or(|x| x >= s.steam_gen.low_limit);
            run.aside(text!("GV remplis"), Subsystem::SteamGen, full, |_| {
                StepState::Doing(text!("niveau {}, il faut {:.0} %", super::show(lowest, 0, "%"), s.steam_gen.low_limit))
            });
        }
        if let Some(ppm) = p.boron_ppm.filter(|_| idle && auto(Subsystem::Boron) && s.boron.shutdown_boration) {
            let dose = run.ctx.boron_dose;
            run.aside(text!("Bore remis dans l'eau du cœur"), Subsystem::Boron, ppm >= dose - s.boron.shutdown_band, |_| {
                if p.dosing_pump_dry {
                    return StepState::Player(text!("fais livrer de l'acide borique : son réservoir est vide"));
                }
                StepState::Doing(text!("{ppm:.0} ppm, il en faut {dose:.0}"))
            });
        }
        let done = !job.changes.filling_store && run.steps.iter().all(|step| step.state == StepState::Done);
        (done || !idle && self.store_stuck) && level_over && pool_over && !job.changes.draining_condenser
    }

    /// Ramène la cuve du cœur entre 2300 et 2350 sur le cadran du jeu, une fois les pompes primaires relancées et son niveau
    /// stable. Trop pleine, il n'y a plus de place pour l'acide borique : sa vidange (RCV) en renvoie dans le CST, même si
    /// le joueur a déjà lancé le démarrage. Trop basse, sa pompe en rajoute, mais seulement cœur à l'arrêt (`idle`) : cette
    /// eau n'a pas de bore. Elle en verse au moins 3 200 L : le surplus repart par la vidange. Vrai quand il n'y a plus rien à y faire.
    fn level_core(&mut self, run: &mut Run, changes: &mut Changes, idle: bool) -> bool {
        let p = run.ctx.plant;
        let service = &p.service;
        let clock = run.ctx.clock;
        let Some(water) = service.core_water else { return true };
        if run.ctx.settings.modes.get(Subsystem::Primary) == Mode::Manual {
            leave_core(run.ctx, changes);
            return true;
        }
        let moved = self.core_mark.is_none_or(|mark| (water - mark).abs() >= CORE_LEVEL_STEP);
        if moved {
            self.core_mark = Some(water);
        }
        let still = self.core_still.check(!moved, clock, CORE_LEVEL_S);
        let asleep = run.ctx.asleep;
        let ready = still && !asleep && !changes.filling_core && !changes.draining_core;
        let pumping = service.core_fill_switch == Some(true);
        let store = service.primary_store;
        // La plus petite dose que la pompe peut verser, si c'est plus que ce qui manque.
        let missing = (CORE_WATER_NORMAL - water).max(CORE_RUN_ON + 2.0 * CORE_FILL_STEP);
        let short = water < CORE_WATER_NORMAL;
        let supplied = can_draw(store, missing, pumping);

        if ready && short && idle && supplied && closing(p, CORE_DRAIN) && closing(p, CORE_VENT) {
            changes.filling_core = true;
            self.core_from = Some(water);
        }
        if changes.filling_core {
            let from = *self.core_from.get_or_insert(water);
            // Presque pleine, une première dose suffit : la pompe en verse encore plusieurs une fois coupée.
            let enough = water >= core_stop(p.sim_speed, true) && water - from >= CORE_FILL_STEP / 2.0;
            if enough || asleep || !idle || !supplied {
                stop_core_fill(run.ctx, changes);
                self.core_mark = None;
            } else {
                run.ctx.out.switch(Subsystem::Primary, CORE_FILL, true, Some(pumping), clock);
            }
        }

        let drained = core_drain_stop(p.sim_speed);
        // CST plein : l'eau du cœur n'y coule que si sa propre vidange lui fait de la place. Pas pendant qu'il se remplit.
        let full = store.is_some_and(|l| l + water - drained > STORE_MAX);
        let outlets = valve_shut(p, CORE_DRAIN).is_some() && (!full || valve_shut(p, STORE_DRAIN).is_some());
        // Cœur déjà chaud : ce n'est plus le moment.
        let high = water > CORE_WATER_HIGH && outlets && core_cool(p);
        if ready && high && !(full && changes.filling_store) {
            (changes.draining_core, changes.draining_store) = (true, full);
            self.core_mark = None;
        }
        let stuck = self.core_stuck.check(changes.draining_core && !moved, clock, FILL_STUCK_S);
        if changes.draining_core || changes.draining_store {
            if water <= drained || asleep || self.core_closing.is_some() {
                self.stop_core_drain(run.ctx, changes);
                self.core_mark = None;
            } else {
                valve(run.ctx, Subsystem::Primary, CORE_DRAIN, ValveAction::Open);
                if changes.draining_store {
                    valve(run.ctx, Subsystem::Primary, STORE_DRAIN, ValveAction::Open);
                }
            }
        }

        let acting = changes.filling_core || changes.draining_core || changes.draining_store;
        self.core_checked = !acting && !high && !short && (still || self.core_checked);
        let over = self.core_checked || !idle && !acting && !high;
        let dead = self.fill_dead[0].check(pumping && service.core_fill_active == Some(false), clock, FILL_STUCK_S);
        let gauge = water / CORE_GAUGE_L;
        let (store, needed) = (store.unwrap_or(0.0), missing + SOURCE_EMPTY);
        let label = text!("Cuve du cœur entre {CORE_GAUGE_NORMAL:.0} et {CORE_GAUGE_HIGH:.0} sur le cadran du jeu");
        run.aside(label, Subsystem::Primary, over, |_| {
            if asleep {
                StepState::Doing(text!("attend que tu te réveilles : pendant ton sommeil, le niveau changerait trop vite pour s'arrêter à temps"))
            } else if dead {
                StepState::Player(text!(
                    "sa pompe est allumée mais ne tourne pas : vérifie qu'elle a du courant et qu'elle n'est ni en travaux ni en panne"
                ))
            } else if stuck {
                StepState::Player(text!("le niveau ne descend pas : vérifie la vanne « RCV Valve » et la place dans le CST"))
            } else if changes.draining_core {
                StepState::Doing(text!("{gauge:.0} sur le cadran, le trop-plein part dans le CST"))
            } else if short && !supplied && !changes.filling_core {
                StepState::Doing(text!("attend que le CST ait de quoi le remplir d'une traite : {store:.0} L, il en faut {needed:.0}"))
            } else {
                StepState::Doing(text!("{gauge:.0} sur le cadran"))
            }
        });
        over
    }

    /// Referme ce que le pilote a ouvert pour redescendre le niveau du cœur, puis le rend au jeu.
    fn stop_core_drain(&mut self, ctx: &mut Ctx, changes: &mut Changes) {
        let reads = ctx.plant.valves_reads;
        let sent = *self.core_closing.get_or_insert(reads);
        for (mine, name) in [(&mut changes.draining_core, CORE_DRAIN), (&mut changes.draining_store, STORE_DRAIN)] {
            if !*mine {
                continue;
            }
            // Le premier tableau reçu ensuite date peut-être d'avant l'ordre.
            if reads < sent + 2 {
                shut_now(ctx, name);
            } else {
                release(ctx, Subsystem::Primary, name);
                *mine = valve_shut(ctx.plant, name) == Some(false);
            }
        }
        if !changes.draining_core && !changes.draining_store {
            self.core_closing = None;
        }
    }

    /// Remplit la piscine du cœur depuis sa réserve, pendant que le reste avance. Tant que cette réserve baisse, la
    /// piscine monte ; quand elle ne bouge plus, la piscine est pleine. `insist` : le cœur n'a pas redémarré, ce qui
    /// empêche le remplissage est demandé au joueur. Vrai quand il n'y a plus rien à y faire.
    fn refill_pool(&mut self, run: &mut Run, changes: &mut Changes, insist: bool) -> bool {
        let p = run.ctx.plant;
        let (Some(store), Some(pump)) = (p.service.pool_store, p.service.pool_pump) else { return true };
        let clock = run.ctx.clock;
        (changes.pool_from, changes.pool_low) = (None, false);
        if run.ctx.settings.modes.get(Subsystem::Primary) == Mode::Manual {
            stop_draining(run.ctx, changes);
            // Rendue au joueur en plein remplissage : la pompe lancée par le pilote ne tourne pas sans lui.
            if std::mem::take(&mut changes.filling_pool) {
                stop_pool(run.ctx, pool_off(p));
            }
            return true;
        }
        let asked = matches!(pump, PoolPump::Filling { .. });
        let running = pump == PoolPump::Filling { running: true };
        changes.pool_done |= self.pool_over(p, store, running, clock) && store > SOURCE_EMPTY;
        let stuck = self.pool_dead.check(asked && !running, clock, POOL_START_S);
        let asleep = self.pool_asleep(p, clock);

        let open = super::cells::numbers((0..FUEL_BAYS).filter(|&i| p.service.bays[i].hatch_open == Some(true)));
        let hatches = hatch_open(p);
        let gesture = if hatches {
            Some(text!("referme la trappe du combustible : emplacement {}", open))
        } else if !can_draw(Some(store), POOL_STORE_LOW, asked) {
            Some(text!("la réserve de la piscine est presque vide ({store:.0} L) : remplis-la depuis la salle de traitement chimique"))
        } else if stuck {
            Some(pool_pump_blocked())
        } else {
            None
        };
        changes.pool_done |= gesture.is_some() && !insist;
        // Laissée en marche, une pompe bloquée part d'elle-même une fois tout refermé.
        let wanted = !changes.pool_done && !asleep && (gesture.is_none() || stuck && !hatches);
        if wanted {
            // En pleine vidange, la pompe repart dans l'autre sens.
            (changes.filling_pool, changes.draining_pool) = (true, false);
        } else if pool_off(p) {
            changes.filling_pool = false;
        }
        let poured = (*self.pool_start.get_or_insert(store) - store).max(0.0);
        // Rien d'autre ne lui prend son eau : elle n'attend pas les étapes précédentes.
        let blocked = std::mem::replace(&mut run.blocked, false);
        let over = |changes: &Changes| changes.pool_done && !changes.filling_pool && !changes.draining_pool;
        run.aside(text!("Piscine du cœur remplie"), Subsystem::Primary, over(changes), |ctx| {
            if wanted {
                ctx.out.state(Subsystem::Primary, POOL_PUMP, "LOAD", Some(asked), clock);
            } else if changes.draining_pool {
                stop_draining(ctx, changes);
            } else {
                stop_pool(ctx, pool_off(p));
            }
            match gesture {
                Some(gesture) if !changes.pool_done => StepState::Player(gesture),
                _ if asleep => {
                    StepState::Doing(text!("attend que tu te réveilles : pendant ton sommeil, sa pompe tournerait à vide une fois la piscine pleine"))
                }
                _ => StepState::Doing(text!("{poured:.0} L versés depuis sa réserve")),
            }
        });
        run.blocked = blocked;
        over(changes)
    }

    /// La pompe de la piscine tourne, mais la réserve ne bouge plus : la piscine est pleine, ou vide.
    fn pool_over(&mut self, p: &Plant, store: f64, running: bool, clock: f64) -> bool {
        let moved = self.pool_mark.is_none_or(|(mark, _)| (store - mark).abs() >= POOL_STEP);
        if moved || !running {
            self.pool_mark = Some((store, p.time_stamp));
        }
        let minute_over = self.pool_mark.and_then(|(_, at)| at).zip(p.time_stamp).is_none_or(|(at, now)| now > at);
        self.pool_still.check(running && !moved, clock, POOL_FULL_S) && minute_over
    }

    /// Le sommeil fait passer des heures en un instant : la piscine serait pleine ou vide, et sa pompe usée à sec, avant
    /// que le pilote ait pu la couper.
    fn pool_asleep(&mut self, p: &Plant, clock: f64) -> bool {
        if p.sim_speed.is_some_and(|speed| speed >= SLEEP_SPEED) {
            self.pool_slept = Some(clock);
        }
        self.pool_slept.is_some_and(|at| clock - at < POOL_AWAKE_S)
    }

    /// Vide la piscine du cœur à moitié dans sa réserve, à la demande du joueur : le jeu n'ouvre pas les trappes du
    /// combustible sinon. Remontée entre-temps (le jeu la remplit en réparant le cœur), elle est vidée de nouveau.
    fn halve_pool(&mut self, run: &mut Run, changes: &mut Changes) {
        let p = run.ctx.plant;
        let (Some(store), Some(pump)) = (p.service.pool_store, p.service.pool_pump) else { return };
        let clock = run.ctx.clock;
        if run.ctx.settings.modes.get(Subsystem::Primary) == Mode::Manual {
            stop_draining(run.ctx, changes);
        }
        let asked = matches!(pump, PoolPump::Emptying { .. });
        let running = pump == PoolPump::Emptying { running: true };
        let level = p.pool_level();
        let taken = store - *changes.pool_from.get_or_insert(store);
        // Sa réserve ne monte plus : elle est vide. Sans son niveau, elle est supposée pleine au départ.
        let halved = level.is_none() && taken >= (100.0 - POOL_HALF_STOP) / 100.0 * POOL_CAPACITY;
        changes.pool_low |= self.pool_over(p, store, running, clock) || halved;
        let limit = if changes.draining_pool { POOL_HALF_STOP } else { POOL_HALF };
        // Trappe ouverte : le niveau convenait, et la pompe ne tourne plus.
        let low = hatch_open(p) || level.map_or(changes.pool_low, |x| x <= limit);
        // Le joueur la remplit : il sait ce qu'il fait.
        let filled = matches!(pump, PoolPump::Filling { .. }) && !changes.filling_pool;
        let stuck = self.pool_dead.check(asked && !running, clock, POOL_START_S);
        let asleep = self.pool_asleep(p, clock);
        // Rien d'autre ne lui prend son eau, et sa trappe est longue à attendre : elle se vide pendant que le reste s'arrête.
        let blocked = std::mem::replace(&mut run.blocked, false);
        run.aside(text!("Piscine du cœur à moitié vide"), Subsystem::Primary, low && !changes.draining_pool, |ctx| {
            if low || asleep || filled {
                stop_draining(ctx, changes);
            } else {
                changes.draining_pool = true;
                ctx.out.state(Subsystem::Primary, POOL_PUMP, "REMOVE", Some(asked), clock);
            }
            if stuck && !low {
                StepState::Player(pool_pump_blocked())
            } else if asleep {
                StepState::Doing(text!("attend que tu te réveilles : pendant ton sommeil, sa pompe la viderait d'un coup et tournerait à vide"))
            } else if let Some(level) = level {
                StepState::Doing(text!("niveau {}, il faut {:.0} % au plus", super::show(Some(level), 0, "%"), POOL_HALF))
            } else {
                StepState::Doing(text!("{:.0} L rendus à sa réserve", taken.max(0.0)))
            }
        });
        run.blocked = blocked;
    }

    /// Remplit la réserve d'eau du cœur (CST) depuis le réservoir extérieur, pendant que le reste avance. Si elle
    /// ne monte pas, le pilote arrête la pompe et passe la main au joueur.
    fn refill_store(&mut self, run: &mut Run, job: &mut Job) {
        let p = run.ctx.plant;
        let service = &p.service;
        let changes = &mut job.changes;
        let clock = run.ctx.clock;
        let (Some(store), Some(pumping)) = (service.primary_store, service.store_pump_switch) else { return };
        if run.ctx.settings.modes.get(Subsystem::Primary) == Mode::Manual {
            // Rendue au joueur en plein remplissage : ce que le pilote a lancé s'arrête, une seule fois.
            stop_store(run.ctx, changes);
            changes.filling_store = false;
            return;
        }
        // Ce que le cœur va encore y prendre.
        let owed = service.core_water.map_or(0.0, |l| (CORE_WATER_NORMAL - l).max(0.0));
        if store - owed < STORE_LOW && !changes.filling_store {
            changes.filling_store = true;
            self.store_mark = None;
            self.store_stuck = false;
        }
        if !changes.filling_store {
            return;
        }
        let missing = (STORE_NORMAL - store + owed).max(0.0);
        let reservoir = service.reservoir.unwrap_or(0.0);
        let ahead = missing.min(RESERVOIR_LOW);
        let supplied = can_draw(service.reservoir, ahead, pumping);
        let full = store >= STORE_NORMAL;
        // Ce qui doit monter : le CST, ou d'abord le réservoir extérieur.
        let level = if supplied { store } else { reservoir };
        let mark = self.store_mark.filter(|(own, _)| *own == supplied).map(|(_, mark)| mark);
        let moved = mark.is_none_or(|mark| (level - mark).abs() >= STORE_STEP);
        if moved {
            self.store_stuck &= mark.is_none_or(|mark| level < mark);
            self.store_mark = Some((supplied, level));
        }
        let topped = store >= STORE_NORMAL - STORE_SLACK;
        let complete = owed < CORE_WATER_NORMAL - CORE_WATER_LOW && (full || topped && !pumping);
        // Plein avant que le cœur y ait pris son eau : la pompe s'arrête, puis reprend quand il est redescendu.
        let wanted = !complete && if pumping { !full } else { !topped };
        let trying = wanted && !run.blocked && service.core_fill_switch != Some(true) && closing(p, STORE_DRAIN);
        if self.store_watch.check(trying && !moved, clock, FILL_STUCK_S) && !self.store_stuck {
            self.store_stuck = true;
            stop_store_pumps(run.ctx, changes);
        }
        if complete && stop_store(run.ctx, changes) {
            changes.filling_store = false;
        }
        let stuck = self.store_stuck && !full;
        run.aside(text!("Réserve d'eau du cœur (CST) remplie"), Subsystem::Primary, !changes.filling_store, |ctx| {
            if !closing(p, STORE_DRAIN) {
                stop_store(ctx, changes);
                return StepState::Player(text!("referme la vidange du CST : son eau repartirait"));
            }
            if stuck && !supplied {
                // À sec, la pompe interne s'userait. L'autre, une fois rallumée, sera arrêtée par le pilote.
                ctx.out.switch(Subsystem::Primary, STORE_PUMP, false, Some(pumping), clock);
                changes.reservoir_pump |= service.reservoir_pump_switch == Some(true);
                return StepState::Player(text!("le réservoir extérieur est vide et ne se remplit pas : vérifie sa pompe de charge externe, puis rallume-la"));
            }
            if stuck {
                return StepState::Player(text!(
                    "elle ne se remplit pas : vérifie en salle de traitement chimique que les vannes M01 et M02 sont fermées et M03 \
                     ouverte, puis rallume la pompe de charge interne"
                ));
            }
            if wanted {
                let ready = open_store_path(ctx, changes);
                // Réservoir extérieur trop bas pour tout donner : sa pompe le remplit en même temps.
                let margin = if changes.reservoir_pump { RESERVOIR_LOW } else { 0.0 };
                if service.reservoir.is_some_and(|l| l < missing + margin) {
                    if changes.reservoir_pump || service.reservoir_pump_switch == Some(false) {
                        changes.reservoir_pump = true;
                        ctx.out.switch(Subsystem::Primary, RESERVOIR_PUMP, true, service.reservoir_pump_switch, clock);
                    }
                } else {
                    stop_reservoir_pump(ctx, changes);
                }
                if ready || pumping {
                    ctx.out.switch(Subsystem::Primary, STORE_PUMP, supplied, Some(pumping), clock);
                }
                if !supplied {
                    let needed = ahead + SOURCE_EMPTY;
                    return StepState::Doing(text!("attend l'eau du réservoir extérieur : {reservoir:.0} L, il en faut {needed:.0}"));
                }
            } else if !complete {
                stop_store_pumps(ctx, changes);
            }
            StepState::Doing(text!("{:.0} L, il en faut {:.0}", store, STORE_NORMAL))
        });
    }

    /// Referme ce que le pilote a ouvert et rouvre ce qu'il a fermé.
    fn reopen_valves(&mut self, run: &mut Run, job: &mut Job) {
        let p = run.ctx.plant;
        self.venting = false;
        job.changes.emptied.clear();
        job.changes.opened_valves.retain(|name| p.valves.get(name).is_some_and(|v| !ValveAction::Close.satisfied_by(v)));
        job.changes.closed_valves.retain(|name| valve_open(p, name) == Some(false));
        let (opened, closed) = (job.changes.opened_valves.clone(), job.changes.closed_valves.clone());
        // Évents et vidanges des turbines, du condenseur et du cœur : une étape par élément, qui peut être sur OFF.
        for sub in [Subsystem::Turbine, Subsystem::Condenser, Subsystem::Primary] {
            let mine: Vec<&String> = opened.iter().filter(|name| vent_owner(name) == sub).collect();
            if !mine.is_empty() {
                run.step(text!("Évents et vidanges refermés ({})", sub.short()), sub, false, |ctx| {
                    for name in &mine {
                        valve(ctx, sub, name, ValveAction::Close);
                    }
                    in_progress()
                });
            }
        }
        let opened: Vec<&String> =
            opened.iter().filter(|name| matches!(vent_owner(name), Subsystem::SteamGen | Subsystem::Pressurizer)).collect();
        run.step(text!("Vannes remises comme avant"), Subsystem::SteamGen, opened.is_empty() && closed.is_empty(), |ctx| {
            for name in &opened {
                valve(ctx, vent_owner(name), name, ValveAction::Close);
            }
            for name in &closed {
                valve(ctx, Subsystem::SteamGen, name, ValveAction::Open);
            }
            in_progress()
        });
    }

    fn restart_sg_pumps(&mut self, run: &mut Run, job: &mut Job) {
        let p = run.ctx.plant;
        job.changes.sg_pumps.retain(|&i| p.loops[i].installed && !p.loops[i].pump_running());
        let pumps = job.changes.sg_pumps.clone();
        // Elles puisent dans le condenseur, et les automatismes les relancent ensuite pour remplir les GV : son
        // élément sur OFF, c'est au joueur d'y remettre l'eau d'abord.
        let capacity = p.condenser_capacity(run.ctx.settings.condenser.capacity);
        let dry = p.condenser.volume.is_some_and(|l| l < CONDENSER_LOW / 100.0 * capacity);
        run.step(text!("Pompes des GV relancées"), Subsystem::SteamGen, pumps.is_empty() && !dry, |ctx| {
            if dry {
                return StepState::Player(text!("remets d'abord l'eau du condenseur : ces pompes tourneraient à sec"));
            }
            let clock = ctx.clock;
            let mut dead = Vec::new();
            for &i in &pumps {
                ctx.out.number(Subsystem::SteamGen, &secondary::sg_pump_var(i), SG_PUMP_RESTART, 0.5, clock);
                if self.sg_stuck[i].check(true, clock, PUMP_START_S) {
                    // Remplacée entre-temps, elle est revenue à 0 % : l'ordre est redonné.
                    if p.loops[i].pump_parked() {
                        ctx.out.forget_key(&secondary::sg_pump_var(i));
                    }
                    dead.push(Text::raw((i + 1).to_string()));
                }
            }
            if dead.is_empty() {
                in_progress()
            } else {
                StepState::Player(text!("mets l'interrupteur de la pompe du GV sur marche : circuit {}", dead.joined(", ")))
            }
        });
        if pumps.is_empty() {
            self.sg_stuck = Default::default();
        }
    }

    fn secure_loop(&mut self, run: &mut Run, job: &mut Job, i: usize) -> bool {
        let p = run.ctx.plant;
        let l = &p.loops[i];
        let n = i + 1;
        let unit_driven = run.ctx.settings.turbine.in_service.get(i).copied().unwrap_or(true);
        let light_mw = run.ctx.settings.turbine.min_load_mw + turbine::UNLOADED_MARGIN;

        // 1. La turbine se décharge, les autres prennent le relais ; le joueur ouvre le disjoncteur.
        run.step(text!("Turbine {n} découplée du réseau"), Subsystem::Turbine, !l.coupled, |_| {
            let mw = l.generator_kw.map_or(0.0, |kw| kw / 1000.0);
            if !l.retiring {
                StepState::Doing(text!("en pause : aucune autre turbine n'est couplée pour prendre le relais"))
            } else if !unit_driven || mw <= light_mw || l.torque.is_some_and(|t| t <= turbine::UNLOADED_TORQUE) {
                StepState::Player(text!("ouvre le disjoncteur de la turbine {n}, déchargée ({mw:.0} MW)"))
            } else {
                StepState::Doing(text!("elle se décharge ({mw:.0} MW)"))
            }
        });
        if job.stage == Stage::Stopping {
            if run.blocked {
                return false;
            }
            job.stage = Stage::Securing;
        }
        run.step(text!("Admission de la turbine fermée"), Subsystem::Turbine, shut(l.mscv_actual), |ctx| {
            // Tant que le circuit est en service, c'est l'automatisme des turbines qui la ferme.
            if !l.in_service || !unit_driven {
                zero(ctx, Subsystem::Turbine, &turbine::mscv_var(i), false);
            }
            in_progress()
        });

        // 2. Plus d'eau chaude du cœur. Le circuit reste conduit jusque-là : le GV garde son niveau et sa
        // pression.
        let still = primary_off(p, i);
        run.step(text!("Pompe primaire {n} arrêtée"), Subsystem::Primary, still, |ctx| {
            note(&mut job.changes.primary_pumps, i);
            self.drive_pump(ctx, i, 0.0, LOOP_PUMP_RAMP);
            StepState::Doing(text!("pompe {n} à {:.0} %", self.pump_sp[i].unwrap_or(0.0)))
        });
        if still {
            self.pump_sp[i] = None;
            // Relancée par erreur pendant la maintenance, la pompe est arrêtée de nouveau.
            run.ctx.out.forget_key(&primary::pump_var(i));
        }
        if !run.blocked {
            job.isolated = true;
        }
        if !sg_pump_off(p, i) {
            note(&mut job.changes.sg_pumps, i);
        }
        run.step(text!("Pompe du GV {n} arrêtée"), Subsystem::SteamGen, sg_pump_off(p, i), |ctx| {
            if !l.in_service {
                zero(ctx, Subsystem::SteamGen, &secondary::sg_pump_var(i), false);
            }
            in_progress()
        });
        self.close_valves(run, job, &[i]);
        let steam = l.sg_pressure.is_some_and(|x| x > LOOP_STEAM_BAR);
        run.step(text!("Vapeur du GV {n} évacuée"), Subsystem::Turbine, !steam && shut(l.bypass_actual), |ctx| {
            let c = &ctx.plant.condenser;
            let clock = ctx.clock;
            if !l.turbine_installed {
                return StepState::Player(text!("ouvre l'évent du GV {n}"));
            }
            if !steam {
                zero(ctx, Subsystem::Turbine, &turbine::bypass_var(i), false);
            } else if c.circ_active.or(c.circ_switch) == Some(true) {
                ctx.out.number(Subsystem::Turbine, &turbine::bypass_var(i), BLEED_OPENING, 0.5, clock);
            } else {
                zero(ctx, Subsystem::Turbine, &turbine::bypass_var(i), shut(l.bypass_actual));
                return StepState::Doing(text!("en attente de la circulation du condenseur"));
            }
            StepState::Doing(text!("{} dans le GV", super::show(l.sg_pressure, 1, "bar")))
        });
        let options = &run.ctx.settings.maintenance;
        let mut circuits = Vec::new();
        if options.empty_circuits {
            circuits.push(turbine_steam(p, text!("Vapeur de la turbine {n} évacuée"), &[i]));
        }
        if options.empty_circuits || options.drain {
            circuits.push(sg_water(p, run.ctx.settings, &[i]));
        }
        empty(run, job, circuits);
        Self::wait_alternators(run, &[i]);
        false
    }

    fn restore_loop(&mut self, run: &mut Run, job: &mut Job, i: usize) -> bool {
        let p = run.ctx.plant;
        let n = i + 1;
        self.reopen_valves(run, job);
        self.restart_sg_pumps(run, job);
        // Un GV sans eau ne prend pas la chaleur du cœur : il se remplit avant le retour de la pompe primaire.
        let sg = &run.ctx.settings.steam_gen;
        let level = p.sg_level(i, sg.capacity);
        let refill = !job.changes.primary_pumps.is_empty() && primary_off(p, i);
        run.step(text!("GV {n} rempli"), Subsystem::SteamGen, !refill || level.is_none_or(|x| x >= sg.low_limit), |_| {
            StepState::Doing(text!("niveau {}, il faut {:.0} %", super::show(level, 0, "%"), sg.low_limit))
        });
        job.changes.primary_pumps.retain(|&i| !self.pump_restarted(run.ctx, i));
        run.step(text!("Pompe primaire {n} relancée"), Subsystem::Primary, job.changes.primary_pumps.is_empty(), |ctx| {
            self.restart_pump(ctx, i, LOOP_PUMP_RAMP)
        });
        !run.blocked
    }
}

/// Un évent ou une vidange, et si la valeur que le jeu donne de ce qu'il vide est à 0 (`None` : illisible).
struct Outlet {
    valve: String,
    empty: Option<bool>,
}

fn water_outlet(valve: &str, volume: Option<f64>) -> Outlet {
    Outlet { valve: valve.to_string(), empty: volume.map(|l| l <= EMPTY_L) }
}

/// Ce que le pilote vide : chaque vanne se referme dès que sa valeur est à 0.
struct Circuit {
    label: Text,
    sub: Subsystem,
    outlets: Vec<Outlet>,
    /// Pourquoi il ne se vide pas encore.
    wait: Option<Text>,
    /// Ce qui reste, à afficher.
    left: Text,
}

fn turbine_steam(p: &Plant, label: Text, loops: &[usize]) -> Circuit {
    let turbines: Vec<usize> = loops.iter().copied().filter(|&i| p.loops[i].turbine_installed).collect();
    let fastest = turbines.iter().filter_map(|&i| p.loops[i].rpm).fold(0.0, f64::max);
    let bar = turbines.iter().filter_map(|&i| p.loops[i].turbine_pressure).reduce(f64::max);
    let outlets = turbines
        .iter()
        .map(|&i| {
            let steam = p.loops[i].turbine_pressure.is_some_and(|x| x > EMPTY_BAR);
            Outlet { valve: turbine_vent(i), empty: p.loops[i].rpm.map(|x| x <= EMPTY_RPM && !steam) }
        })
        .collect();
    let left = text!("{fastest:.0} tr/min, {} de vapeur", super::show(bar, 1, "bar"));
    Circuit { label, sub: Subsystem::Turbine, outlets, wait: None, left }
}

fn sg_water(p: &Plant, settings: &Settings, loops: &[usize]) -> Circuit {
    let highest = loops.iter().filter_map(|&i| p.sg_level(i, settings.steam_gen.capacity)).fold(0.0, f64::max);
    let outlets = loops.iter().map(|&i| water_outlet(&secondary::drain_valve(i), p.loops[i].sg_liquid)).collect();
    let left = text!("niveau {}", super::show(Some(highest), 0, "%"));
    Circuit { label: text!("GV vidés"), sub: Subsystem::SteamGen, outlets, wait: None, left }
}

/// Une pompe de charge ne démarre qu'une fois `need` litres dans la cuve où elle puise, de quoi finir sans
/// s'arrêter. Lancée, elle tourne tant qu'il y reste de l'eau.
fn can_draw(source: Option<f64>, need: f64, pumping: bool) -> bool {
    source.is_none_or(|l| l > SOURCE_EMPTY + if pumping { 0.0 } else { need })
}

/// Volume (L) où couper la pompe du cœur pour qu'il finisse à [`CORE_WATER_NORMAL`] ou une dose au-dessus.
fn core_stop(speed: Option<f64>, pumping: bool) -> f64 {
    // Déjà coupée, elle verse peut-être encore : la plus grande avance, pour ne pas la rallumer.
    let fast = if pumping { (speed.unwrap_or(1.0) - 1.0) / (FAST_SPEED - 1.0) } else { 0.0 };
    let run_on = CORE_RUN_ON + (CORE_RUN_ON_FAST - CORE_RUN_ON) * fast.clamp(0.0, 1.0);
    CORE_WATER_NORMAL - run_on + CORE_FILL_STEP / 2.0
}

/// Volume (L) où refermer la vidange du cœur pour qu'il finisse au milieu des niveaux voulus.
fn core_drain_stop(speed: Option<f64>) -> f64 {
    let run_on = CORE_DRAIN_RUN_ON * speed.unwrap_or(1.0).clamp(1.0, FAST_SPEED);
    (f64::midpoint(CORE_WATER_NORMAL, CORE_WATER_HIGH) + run_on).min(CORE_WATER_HIGH)
}

/// Arrête l'appoint du cœur commencé par le pilote.
fn stop_core_fill(ctx: &mut Ctx, changes: &mut Changes) {
    if changes.filling_core {
        let (clock, on) = (ctx.clock, ctx.plant.service.core_fill_switch);
        ctx.out.switch(Subsystem::Primary, CORE_FILL, false, on, clock);
        changes.filling_core = on == Some(true);
    }
}

/// Referme une vanne sans se fier au tableau des vannes, relu toutes les 5 s : elle vient peut-être de s'ouvrir.
fn shut_now(ctx: &mut Ctx, name: &str) {
    let clock = ctx.clock;
    ctx.out.valve(Subsystem::Primary, name, ValveAction::Close, None, clock);
}

/// Cœur assez froid pour que le pilote touche à son niveau.
fn core_cool(p: &Plant) -> bool {
    p.core_temp.is_none_or(|t| t <= COLD_CORE_ADVANCED)
}

/// Circuit primaire rendu au joueur : la pompe et les vannes que le pilote y a lancées ne restent pas sans lui.
fn leave_core(ctx: &mut Ctx, changes: &mut Changes) {
    if std::mem::take(&mut changes.filling_core) {
        let clock = ctx.clock;
        ctx.out.switch(Subsystem::Primary, CORE_FILL, false, Some(true), clock);
    }
    for (mine, name) in [(&mut changes.draining_core, CORE_DRAIN), (&mut changes.draining_store, STORE_DRAIN)] {
        if std::mem::take(mine) {
            shut_now(ctx, name);
        }
    }
}

/// La pompe de la piscine ne la remplit pas : arrêtée, ou en train de la vider pour le joueur.
fn pool_off(p: &Plant) -> bool {
    !matches!(p.service.pool_pump, Some(PoolPump::Filling { .. }))
}

/// Arrête la pompe de la piscine. Vrai une fois fait.
fn stop_pool(ctx: &mut Ctx, off: bool) -> bool {
    let clock = ctx.clock;
    ctx.out.state(Subsystem::Primary, POOL_PUMP, "OFF", Some(off), clock);
    off
}

/// Arrête la vidange de la piscine si le pilote l'a lancée.
fn stop_draining(ctx: &mut Ctx, changes: &mut Changes) {
    if changes.draining_pool {
        let emptying = matches!(ctx.plant.service.pool_pump, Some(PoolPump::Emptying { .. }));
        changes.draining_pool = !stop_pool(ctx, !emptying);
    }
}

/// Le jeu arrête la pompe de la piscine dès qu'une trappe ou une porte est ouverte ; il ne donne que les trappes.
fn hatch_open(p: &Plant) -> bool {
    p.service.bays.iter().any(|bay| bay.hatch_open == Some(true))
}

fn pool_pump_blocked() -> Text {
    text!(
        "sa pompe est allumée mais ne tourne pas : ferme toutes les trappes et les portes de la piscine, puis vérifie que la \
         pompe a du courant et qu'elle n'est ni en travaux ni en panne"
    )
}

/// Mène l'eau de la pompe interne au CST, et à lui seul. Vrai une fois les vannes en place.
fn open_store_path(ctx: &mut Ctx, changes: &mut Changes) -> bool {
    let p = ctx.plant;
    let mut ready = true;
    for name in STORE_BRANCHES {
        if valve_shut(p, name) == Some(false) {
            note(&mut changes.store_branches, name.to_string());
            valve(ctx, Subsystem::Primary, name, ValveAction::Close);
            ready = false;
        }
    }
    if valve_open(p, STORE_FEED) == Some(false) {
        changes.store_feed = true;
        valve(ctx, Subsystem::Primary, STORE_FEED, ValveAction::Open);
        ready = false;
    }
    ready
}

/// Arrête la pompe externe si le pilote l'a lancée. Vrai une fois fait.
fn stop_reservoir_pump(ctx: &mut Ctx, changes: &mut Changes) -> bool {
    let on = ctx.plant.service.reservoir_pump_switch;
    if changes.reservoir_pump && on == Some(true) {
        let clock = ctx.clock;
        ctx.out.switch(Subsystem::Primary, RESERVOIR_PUMP, false, on, clock);
        return false;
    }
    changes.reservoir_pump = false;
    true
}

/// Arrête les pompes qui remplissent le CST. Vrai une fois fait.
fn stop_store_pumps(ctx: &mut Ctx, changes: &mut Changes) -> bool {
    let on = ctx.plant.service.store_pump_switch;
    if on == Some(true) {
        let clock = ctx.clock;
        ctx.out.switch(Subsystem::Primary, STORE_PUMP, false, on, clock);
    }
    stop_reservoir_pump(ctx, changes) && on != Some(true)
}

/// Arrête le remplissage du CST : ses pompes, et les vannes que le pilote a changées. Vrai une fois fait.
fn stop_store(ctx: &mut Ctx, changes: &mut Changes) -> bool {
    if !changes.filling_store {
        return true;
    }
    let mut stopped = stop_store_pumps(ctx, changes);
    if changes.store_feed {
        release(ctx, Subsystem::Primary, STORE_FEED);
        if valve_shut(ctx.plant, STORE_FEED) == Some(true) {
            changes.store_feed = false;
        } else {
            stopped = false;
        }
    }
    let p = ctx.plant;
    changes.store_branches.retain(|name| p.valves.get(name).is_some_and(|v| !ValveAction::Open.satisfied_by(v)));
    for name in &changes.store_branches {
        valve(ctx, Subsystem::Primary, name, ValveAction::Open);
        stopped = false;
    }
    stopped
}

/// Vide des circuits, tous en même temps : ouvre leurs vannes, puis referme chacune une fois sa valeur à 0 et
/// la rend au jeu. Une vanne dont la valeur ne se lit pas reste ouverte jusqu'à la remise en service.
fn empty(run: &mut Run, job: &mut Job, circuits: Vec<Circuit>) {
    let p = run.ctx.plant;
    for circuit in circuits {
        let sub = circuit.sub;
        let driven = !run.blocked && run.ctx.settings.modes.get(sub) != Mode::Manual;
        let changes = &mut job.changes;
        let outlets: Vec<&Outlet> = circuit.outlets.iter().filter(|o| p.valves.get(&o.valve).is_some()).collect();
        let vacant = |o: &Outlet| o.empty == Some(true);
        for o in &outlets {
            if driven && vacant(o) && valve_shut(p, &o.valve) == Some(true) && !changes.emptied.contains(&o.valve) {
                if changes.opened_valves.contains(&o.valve) {
                    valve(run.ctx, sub, &o.valve, ValveAction::Off);
                }
                changes.emptied.push(o.valve.clone());
            }
        }
        let settled = |o: &Outlet| match o.empty {
            Some(_) => vacant(o) && valve_shut(p, &o.valve) == Some(true),
            None => valve_open(p, &o.valve) == Some(true),
        };
        let done = outlets.iter().all(|o| changes.emptied.contains(&o.valve) || settled(o));
        run.aside(circuit.label, sub, done, |ctx| {
            if let Some(why) = circuit.wait {
                return StepState::Doing(why);
            }
            for o in outlets.iter().filter(|o| !changes.emptied.contains(&o.valve)) {
                if vacant(o) {
                    valve(ctx, sub, &o.valve, ValveAction::Close);
                } else if valve_open(p, &o.valve) == Some(false) {
                    note(&mut changes.opened_valves, o.valve.clone());
                    valve(ctx, sub, &o.valve, ValveAction::Open);
                }
            }
            StepState::Doing(circuit.left)
        });
    }
}

/// Ce que [`drain_condenser`] peut faire.
#[derive(Clone, Copy, PartialEq)]
enum Drain {
    /// Ouvrir la purge si le condenseur est trop plein.
    Start,
    /// Seulement finir : les automatismes ont repris la main, ou une vanne reste à remettre en place.
    Finish,
    /// Refermer la purge tout de suite.
    Stop,
}

/// Évacue par sa purge le trop-plein du condenseur, pendant que le reste avance. Quand le joueur s'endort pendant qu'elle
/// tourne, la pompe d'appoint verse encore la moitié du condenseur après sa coupure, et l'automatisme qui le purge
/// d'habitude est suspendu jusqu'au retour des pompes.
fn drain_condenser(run: &mut Run, changes: &mut Changes, drain: Drain) {
    let p = run.ctx.plant;
    let s = &run.ctx.settings.condenser;
    if run.ctx.settings.modes.get(Subsystem::Condenser) == Mode::Manual {
        // Rendue au joueur : elle ne reste pas ouverte sans le pilote.
        if std::mem::take(&mut changes.draining_condenser) {
            valve(run.ctx, Subsystem::Condenser, condenser::PURGE_VALVE, ValveAction::Close);
        }
        return;
    }
    let level = p.condenser_level(s.capacity);
    let limit = s.purge_close_below;
    let high = level.is_some_and(|x| x > s.level_high_alert.max(limit)) && valve_shut(p, condenser::PURGE_VALVE).is_some();
    changes.draining_condenser |= drain == Drain::Start && s.purge_enabled && high;
    if !changes.draining_condenser {
        return;
    }
    if drain != Drain::Stop && level.is_some_and(|x| x >= limit) {
        valve(run.ctx, Subsystem::Condenser, condenser::PURGE_VALVE, ValveAction::Open);
    } else {
        release(run.ctx, Subsystem::Condenser, condenser::PURGE_VALVE);
        changes.draining_condenser = valve_shut(p, condenser::PURGE_VALVE) == Some(false);
    }
    let state = if changes.draining_condenser {
        StepState::Doing(text!("niveau {}, il faut {:.0} % au plus", super::show(level, 0, "%"), limit))
    } else {
        StepState::Done
    };
    run.steps.push(Step { label: text!("Trop-plein du condenseur évacué"), subsystem: Subsystem::Condenser, state, aside: true });
}

/// Cuve à remplir avant de relancer les pompes qui y prennent leur eau.
struct Tank {
    label: Text,
    sub: Subsystem,
    pump: &'static str,
    pumping: bool,
    /// Sa pompe est allumée, mais ne tourne pas.
    dead: bool,
    volume: Option<f64>,
    /// Sous ce volume, le pilote la remplit, jusqu'à `target` (L).
    low: f64,
    target: f64,
    /// Volume (L) où couper la pompe, avant `target` si elle verse encore une fois coupée.
    stop_at: f64,
    /// Ce qui empêche de la remplir, à faire par le joueur.
    obstacle: Option<Text>,
    /// Pas encore assez d'eau à y mettre, mais elle arrive.
    waiting: Option<Text>,
}

/// Remplit une cuve vidée pendant la maintenance, puis arrête sa pompe. `filling` : commencé par le pilote.
fn refill(run: &mut Run, filling: &mut bool, tank: Tank) {
    let Some(volume) = tank.volume else { return };
    let clock = run.ctx.clock;
    if run.ctx.settings.modes.get(tank.sub) == Mode::Manual {
        // Rendue au joueur en plein remplissage : la pompe lancée par le pilote ne tourne pas sans lui.
        if std::mem::take(filling) && tank.pumping {
            run.ctx.out.switch(tank.sub, tank.pump, false, Some(true), clock);
        }
    } else if volume < tank.low {
        *filling = true;
    }
    let full = volume >= tank.stop_at;
    if full && !tank.pumping {
        *filling = false;
    }
    if !*filling && volume >= tank.low {
        return;
    }
    run.step(tank.label, tank.sub, false, |ctx| {
        ctx.out.switch(tank.sub, tank.pump, !full && tank.waiting.is_none() && tank.obstacle.is_none(), Some(tank.pumping), clock);
        match (tank.obstacle, tank.waiting) {
            (Some(gesture), _) if !full => StepState::Player(gesture),
            (_, Some(why)) if !full => StepState::Doing(why),
            _ if tank.dead => StepState::Player(text!(
                "sa pompe est allumée mais ne tourne pas : vérifie qu'elle a du courant et qu'elle n'est ni en travaux ni en panne"
            )),
            _ => StepState::Doing(text!("{:.0} L, il en faut {:.0}", volume, tank.target)),
        }
    });
}
