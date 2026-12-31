//! Condenseur : conduite dans l'ordre de la procédure de démarrage du jeu (code du jeu lu en
//! lecture seule le 2026-12-17 : liste de démarrage et régulateurs automatiques du jeu).
//!
//! 1. **Eau** : le niveau est tenu par l'appoint (pompe de transfert FREIGHT_PUMP_CONDENSER, en
//!    marche / arrêt seulement, d'où des seuils). Les GV des circuits en service puisent leur eau
//!    dans le condenseur : vides, ils se remplissent ; l'appoint compte alors l'eau qu'il leur manque
//!    encore et repart plus tôt. Purge (VALVULA_PURGA_C2_01) si le niveau est trop haut.
//!    Quand le joueur dort, le jeu va trop vite pour arrêter l'appoint à temps : coupé, il verse encore la moitié du
//!    condenseur (parties du 29 et du 30/12). Il est donc coupé dès le début du sommeil, ne démarre qu'un moment après
//!    le réveil, et la purge évacue alors ce qu'il a versé en trop.
//! 2. **Circulation** (étape P6 du jeu) : la pompe de circulation (eau de refroidissement) est mise
//!    en marche dès qu'un circuit est en service, à 33 % au moins ; au-dessus, sa vitesse suit un PID
//!    sur la température (effet inverse). En production, une pompe plus forte tourne moins vite, pour le même
//!    débit, et jamais au-delà de ce que passe sa tuyauterie ([`super::circulation`]).
//! 3. **Vide**, comme le jeu. La pompe à vide tire son eau du réservoir de rétention (2 000 L) et ne
//!    fait le vide qu'en le vidant ; seuls les éjecteurs le remplissent, avec de la vapeur. Donc :
//!    - tant qu'il n'y a pas de vapeur, la pompe à vide reste **arrêtée** (sinon elle vide la
//!      rétention pour rien : alarme « rétention basse » du jeu sous 25 %) ;
//!    - dès que le GV d'un circuit en service a de la vapeur, la SMSI (vanne motrice de démarrage,
//!      vapeur des GV) s'ouvre à 100 % et remplit la rétention jusqu'à 45 % (étape P12_C2) ;
//!    - la SMSI prend sa vapeur **sur la ligne du contournement** des turbines (code du jeu :
//!      `Tubo.Propulsar`, dérivation SMSI ; l'autopilote du jeu tient les GV à 35-40 bar avec le
//!      contournement pendant ce remplissage, admission fermée). Contournement fermé, la vapeur
//!      motrice reste à 0 et le vide ne se fait jamais, même GV à 80 bar (partie du 17/12 à 22h44 :
//!      les turbines en AUTO gardaient le contournement fermé en attendant le vide). Les turbines en
//!      AUTO ouvrent donc le contournement pour la SMSI ([`smsi_bypass_floor`]), même sans vide ;
//!    - la pompe à vide démarre alors en STARTUP jusqu'à 0,1 bar (P12_C2B), puis passe en
//!      OPERATIONAL avec l'OMSI (vapeur des turbines) à 30 % (P12_C5) ;
//!    - ensuite la rétention est tenue à 50 % par la vapeur motrice, comme le régulateur du jeu :
//!      SMSI jusqu'à 50 %, OMSI de 15 à 30 % (60 % tant que le vide n'est pas fait). Quand les
//!      turbines tournent, l'OMSI passe en premier et la SMSI se referme (transfert du vide) ;
//!    - la vanne de retour (rétention → condenseur) reste fermée : le jeu signale une alarme si elle
//!      est ouverte pendant que la pompe tourne ;
//!    - si la rétention tombe sous 20 % (plus de vapeur), la pompe à vide est arrêtée (elle
//!      tournerait à sec) et repart quand la rétention est revenue à 45 %.
//!
//! « Prêt pour la vapeur » = pompe de circulation en marche et vide établi (pression ≤ 0,1 bar, le
//! « vide opérationnel » du jeu). Le pilote ne touche ni aux turbines ni au contournement : il prévient
//! si de la vapeur arrive sans vide. Les vannes manuelles du train de vide (aspiration du condenseur,
//! aspiration de la pompe, casse-vide) sont vérifiées, jamais manœuvrées.
//!
//! Centrale froide sans circuit en service : le pilote ne touche à rien (le joueur prépare la
//! centrale) ; il referme seulement ce qu'il a lui-même ouvert.

use crate::lang::{Joined, Text, text};
use super::circulation::{self, Range};
use super::outbox::ValveAction;
use super::phase::{Phase, PhaseInfo};
use super::plant::{CondenserState, Plant};
use super::secondary::phase_level;
use super::settings::{CondenserSettings, Settings};
use super::{Ctx, DriftWatch, Level, LoopState, Subsystem, SubsystemReport, show};
use crate::pid::{Pid, PidGains, PidSnapshot, SafeClamp, ramp};

pub const CIRC_SPEED: &str = "CONDENSER_CIRCULATION_PUMP_ORDERED_SPEED";
pub const CIRC_SWITCH: &str = "CONDENSER_CIRCULATION_PUMP_SWITCH";
pub const VACUUM_PUMP: &str = "CONDENSER_VACUUM_PUMP_START_STOP";
pub const VACUUM_MODE: &str = "CONDENSER_VACUUM_PUMP_MODE";
pub const MAKEUP_SWITCH: &str = "FREIGHT_PUMP_CONDENSER_SWITCH";
pub const PURGE_VALVE: &str = "VALVULA_PURGA_C2_01";
/// SMSI, vanne motrice de démarrage : vapeur des GV vers l'éjecteur (0-100 %).
pub const EJECTOR_STARTUP: &str = "STEAM_EJECTOR_STARTUP_MOTIVE_VALVE";
/// OMSI, vanne motrice de fonctionnement : vapeur des turbines vers l'éjecteur (0-100 %).
pub const EJECTOR_OPERATIONAL: &str = "STEAM_EJECTOR_OPERATIONAL_MOTIVE_VALVE";
/// Vanne de retour : rétention vers le condenseur (0-100 %). Fermée dès que la pompe à vide tourne.
pub const RETURN_VALVE: &str = "STEAM_EJECTOR_CONDENSER_RETURN_VALVE";

/// Vannes manuelles du train de vide, dans VALVE_PANEL_JSON (secteur CONDENSEUR).
pub const SUCTION_VALVE: &str = "VALVULA_VACIO_CONDENSADOR";
pub const PUMP_SUCTION_VALVE: &str = "VALVULA_ENTRADA_BOMBA_VACIO";
pub const VACUUM_BREAKER: &str = "VALVULA_CON_VACIO_RELIEF";
/// Vannes des éjecteurs et de retour telles que le tableau des vannes les montre (ce sont les vannes
/// que commandent STEAM_EJECTOR_*).
pub const EJECTOR_STARTUP_INLET: &str = "VALVULA_ENTRADA_EJECTOR_EVA";
pub const EJECTOR_OPERATIONAL_INLET: &str = "VALVULA_ENTRADA_EJECTOR_TUR";
pub const RETURN_INLET: &str = "VALVULA_RETORNO_CONDENSADOR";

/// Vitesse de la rampe de consigne de température (°C/s).
const TEMP_RAMP: f64 = 0.5;
/// Au-dessus de cette température, le cœur peut encore faire de la vapeur : arrêt « à chaud » (°C).
const HOT_CORE_C: f64 = 100.0;
/// Pression d'un GV au-dessus de laquelle il contient de la vapeur (bar).
const STEAM_PRESENT_BAR: f64 = 2.0;
/// Rétention presque pleine (%) : alerte (les éjecteurs ne peuvent plus y refouler leur vapeur).
const RETENTION_FULL: f64 = 95.0;
/// Le jeu signale « rétention basse » quand la pompe à vide tourne sous ce niveau (%).
const GAME_RETENTION_LOW: f64 = 25.0;
/// Pendant le remplissage des GV, l'appoint repart dès que le niveau perd ces points sous son arrêt.
const REFILL_MARGIN: f64 = 5.0;
/// Ouverture (%) à partir de laquelle on vérifie que la vanne d'entrée d'un éjecteur suit.
const INLET_CHECK_OPENING: f64 = 10.0;
/// Tolérance sur la pression du vide établi (le jeu renvoie 0,1 bar pile, en flottant).
const PRESSURE_TOLERANCE: f64 = 1e-3;
/// SMSI ouverte depuis ce temps (s) sans vapeur motrice (STEAM_EJECTOR_MOTIVE à 0) : alerte. Le jeu
/// met la valeur à jour à chaque minute de jeu ; elle arrive ≈ 10 s après l'ouverture de la SMSI.
const NO_MOTIVE_S: f64 = 60.0;
/// La SMSI et l'OMSI ne prennent que des % entiers. Quand l'équilibre de la rétention tombe entre
/// deux crans (journal du 18/12 : OMSI ≈ 15,6 %), l'arrondi seul faisait battre la vanne entre 15 et
/// 16 % à chaque lecture (460 ordres en 6 minutes). Le cran tenu ne change que si la demande s'en
/// écarte d'un demi-cran plus cette marge (soit 0,8 %).
const STEP_HYSTERESIS: f64 = 0.3;
/// Temps minimal (s de jeu) entre deux changements d'un seul cran. Un écart d'un cran et demi ou plus
/// (vide perdu, remplissage, rétention qui s'effondre) passe tout de suite.
const STEP_MIN_DWELL_S: f64 = 5.0;

/// Cran (% entier) tenu par une vanne motrice : il ne suit pas les petits écarts de la demande autour
/// d'un arrondi (hystérésis de [`STEP_HYSTERESIS`], [`STEP_MIN_DWELL_S`] entre deux crans voisins).
#[derive(Debug, Default, Clone, Copy)]
struct StepHold {
    held: Option<i64>,
    /// Heure (horloge du pilote) du dernier changement de cran.
    since: f64,
}

impl StepHold {
    /// Cran à commander pour la demande `wanted` (%).
    fn apply(&mut self, wanted: f64, clock: f64) -> i64 {
        let target = wanted.round() as i64;
        let next = match self.held {
            None => target,
            Some(held) => {
                let gap = (wanted - held as f64).abs();
                let waited = clock - self.since;
                let dwell_over = !(0.0..STEP_MIN_DWELL_S).contains(&waited);
                if gap >= 1.5 || (gap >= 0.5 + STEP_HYSTERESIS && dwell_over) { target } else { held }
            }
        };
        if self.held != Some(next) {
            self.held = Some(next);
            self.since = clock;
        }
        next
    }
}

/// Ouverture minimale du contournement (%) pour alimenter la SMSI, appliquée par les turbines.
///
/// Dans le jeu, la SMSI prend sa vapeur sur la ligne du contournement : sans vapeur qui y passe,
/// rien n'arrive à l'éjecteur. Le contournement est donc ouvert au prorata de la SMSI commandée
/// (`smsi_bypass_opening` pour une SMSI grande ouverte), dès que la SMSI est ouverte et que la
/// circulation du condenseur tourne, vide établi ou non.
pub fn smsi_bypass_floor(c: &CondenserState, s: &CondenserSettings) -> f64 {
    let smsi = c.ejector_startup_ordered.unwrap_or(0.0).clamp(0.0, 100.0);
    let circ_running = c.circ_active.or(c.circ_switch) != Some(false);
    if smsi < 1.0 || !circ_running { 0.0 } else { s.smsi_bypass_opening * smsi / 100.0 }
}

/// Ce que le condenseur voit du côté de la vapeur.
#[derive(Debug, Clone, Copy, Default)]
struct SteamSide {
    /// Pression du GV en service le plus chargé (bar) : c'est la vapeur de la SMSI.
    sg_pressure: Option<f64>,
    /// Une turbine tourne : sa vapeur peut alimenter l'éjecteur de fonctionnement (OMSI).
    turbines: bool,
    /// De la vapeur peut partir vers le condenseur (turbine, ou GV sous pression avec l'admission
    /// ou le contournement ouvert).
    admission: bool,
    /// De la vapeur va à une turbine (qui tourne, ou admission ouverte sur un GV sous pression) : elle
    /// tournerait contre la contre-pression d'un condenseur sans vide.
    to_turbine: bool,
    /// Ouverture du contournement la plus grande des circuits en service (%).
    bypass: Option<f64>,
    /// Centrale chaude : de la vapeur peut se former (arrêt à chaud, chaleur résiduelle).
    hot: bool,
}

fn steam_side(p: &Plant) -> SteamSide {
    let mut side = SteamSide::default();
    let any_in_service = p.loops.iter().any(|l| l.in_service);
    for l in &p.loops {
        if let Some(pressure) = l.sg_pressure
            && (l.in_service || !any_in_service)
        {
            side.sg_pressure = Some(side.sg_pressure.map_or(pressure, |m| m.max(pressure)));
        }
        let turning = l.rpm.is_some_and(|r| r > 100.0) || l.generator_kw.is_some_and(|kw| kw > 1000.0);
        let pressurized = l.sg_pressure.is_some_and(|pr| pr > STEAM_PRESENT_BAR);
        let admitted = l.mscv_actual.is_some_and(|o| o > 1.0);
        let open = admitted || l.bypass_actual.is_some_and(|o| o > 1.0);
        side.turbines |= turning;
        side.admission |= turning || (pressurized && open);
        side.to_turbine |= turning || (pressurized && admitted);
        side.hot |= pressurized;
        if (l.in_service || !any_in_service)
            && let Some(b) = l.bypass_actual
        {
            side.bypass = Some(side.bypass.map_or(b, |m: f64| m.max(b)));
        }
    }
    side.hot |= p.core_temp.is_some_and(|t| t > HOT_CORE_C);
    side
}

/// Eau qu'il manque encore aux GV des circuits en service pour atteindre leur niveau visé dans cette
/// phase, en points de niveau du condenseur (c'est là qu'ils vont la prendre).
pub fn sg_need_pts(p: &Plant, settings: &Settings, phase: Phase) -> f64 {
    let sg = &settings.steam_gen;
    let target_pct = phase_level(sg, phase) / 100.0;
    let need: f64 = p
        .loops
        .iter()
        .enumerate()
        .filter(|(_, l)| l.installed && l.in_service)
        .filter_map(|(i, l)| Some((target_pct * p.sg_capacity(i, sg.capacity) - l.sg_liquid?).max(0.0)))
        .sum();
    let condenser = p.condenser_capacity(settings.condenser.capacity);
    if condenser > 0.0 { need / condenser * 100.0 } else { 0.0 }
}

/// Décision de l'appoint : marche sous le seuil bas, arrêt au-dessus du seuil haut ; entre les deux,
/// il garde son état, sauf si les GV vont encore puiser de quoi faire passer le niveau sous le
/// seuil bas : il repart alors dès que le niveau a perdu quelques points.
pub fn makeup_decision(s: &CondenserSettings, level: f64, need_pts: f64, previous: bool) -> bool {
    if level > s.makeup_off_above {
        false
    } else if level < s.makeup_on_below || (level - need_pts < s.makeup_on_below && level < s.makeup_off_above - REFILL_MARGIN) {
        true
    } else {
        previous
    }
}

/// Vide établi (« vide opérationnel » du jeu : pression ≤ 0,1 bar), avec hystérésis jusqu'à la
/// pression de vide perdu. Sans pression lisible, le vide en % (90 % ≈ 0,1 bar). Partagé avec les
/// turbines, qui attendent ce vide pour admettre la vapeur.
pub fn vacuum_established(c: &CondenserState, s: &CondenserSettings, was: Option<bool>) -> Option<bool> {
    if let Some(p) = c.pressure {
        Some(if p <= s.vacuum_ready_pressure + PRESSURE_TOLERANCE {
            true
        } else if p > s.vacuum_lost_pressure {
            false
        } else {
            was.unwrap_or(false)
        })
    } else if let Some(v) = c.vacuum {
        let ready = (1.0 - s.vacuum_ready_pressure) * 100.0;
        let lost = (1.0 - s.vacuum_lost_pressure) * 100.0;
        Some(if v >= ready {
            true
        } else if v < lost {
            false
        } else {
            was.unwrap_or(false)
        })
    } else {
        was
    }
}

/// La vanne du tableau est-elle fermée ?
fn valve_closed(p: &Plant, name: &str) -> Option<bool> {
    p.valves.get(name).map(|v| v.closed == Some(true) || v.position <= 0.5)
}

/// Où en est la mise sous vide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VacuumStage {
    /// Rien à faire (centrale froide, aucun circuit en service) : laissé au joueur.
    Idle,
    /// Pompe à vide arrêtée : pas encore de vapeur pour remplir la rétention.
    WaitSteam,
    /// Pompe à vide arrêtée, SMSI ouverte : la rétention se remplit jusqu'au seuil de démarrage.
    Filling,
    /// Pompe à vide en STARTUP : le vide se fait.
    Pulling,
    /// Vide établi : pompe en OPERATIONAL, rétention tenue par la vapeur motrice.
    Holding,
}

#[derive(Debug)]
pub struct CondenserLoop {
    circ: Pid,
    circ_ready: bool,
    sp_eff: Option<f64>,
    /// PID niveau de la rétention → vapeur motrice (SMSI, et OMSI quand les turbines tournent).
    retention: Pid,
    retention_ready: bool,
    /// Répartition de la vapeur motrice en cours : `true` = les turbines tournent (OMSI d'abord).
    split_turbines: bool,
    /// Crans tenus de la SMSI et de l'OMSI (pas de battement entre deux % entiers).
    smsi_step: StepHold,
    omsi_step: StepHold,
    /// Vide établi (hystérésis sur la pression), suivi même sur OFF pour l'affichage.
    vacuum_ok: Option<bool>,
    /// Pompe de circulation en marche et vide établi (calculé même sur OFF, pour l'affichage).
    ready: Option<bool>,
    /// Pompe à vide voulue (hystérésis sur la rétention : démarrage à 45 %, arrêt sous 20 %).
    pump_wanted: Option<bool>,
    stage: VacuumStage,
    makeup_on: Option<bool>,
    purge_open: bool,
    /// Le pilote a ouvert la purge au moins une fois depuis le passage en AUTO.
    purge_touched: bool,
    /// L'appoint tournait quand le joueur s'est endormi : le trop-plein part dès le seuil d'alerte.
    overfilled: bool,
    /// Le pilote a ouvert la SMSI ou l'OMSI (à refermer en quittant AUTO, pour la SMSI).
    smsi_touched: bool,
    /// Dernière phase connue : une phase illisible garde la précédente.
    last_phase: Phase,
    vacuum_low: DriftWatch,
    level_bad: DriftWatch,
    steam_no_vacuum: DriftWatch,
    makeup_stuck: DriftWatch,
    lineup_bad: DriftWatch,
    retention_low: DriftWatch,
    fill_long: DriftWatch,
    /// SMSI ouverte sans vapeur motrice (contournement fermé ?).
    no_motive: DriftWatch,
    inlet_closed: [DriftWatch; 3],
}

impl Default for CondenserLoop {
    fn default() -> Self {
        Self {
            circ: Pid::new(PidGains::default(), 0.0, 100.0),
            circ_ready: false,
            sp_eff: None,
            retention: Pid::new(PidGains::default(), 0.0, 100.0),
            retention_ready: false,
            split_turbines: false,
            smsi_step: StepHold::default(),
            omsi_step: StepHold::default(),
            vacuum_ok: None,
            ready: None,
            pump_wanted: None,
            stage: VacuumStage::Idle,
            makeup_on: None,
            purge_open: false,
            purge_touched: false,
            overfilled: false,
            smsi_touched: false,
            last_phase: Phase::Unknown,
            vacuum_low: DriftWatch::default(),
            level_bad: DriftWatch::default(),
            steam_no_vacuum: DriftWatch::default(),
            makeup_stuck: DriftWatch::default(),
            lineup_bad: DriftWatch::default(),
            retention_low: DriftWatch::default(),
            fill_long: DriftWatch::default(),
            no_motive: DriftWatch::default(),
            inlet_closed: Default::default(),
        }
    }
}

impl CondenserLoop {
    /// PID du condenseur, pour le journal. Circulation : consigne et mesure de signe inversé
    /// (plus de circulation fait baisser la température). Rétention : niveau (%) → vapeur motrice.
    pub fn pids(&self, out: &mut Vec<(String, PidSnapshot)>) {
        out.push(("condenseur.circulation".into(), self.circ.snapshot()));
        out.push(("condenseur.retention".into(), self.retention.snapshot()));
    }

    /// Prise en main (ESSAI ou AUTO) : tout repart des valeurs actuelles du jeu.
    pub fn engage(&mut self, plant: &Plant) {
        let phase = self.last_phase;
        // Purge ouverte avant une coupure de la liaison : c'est au pilote de la refermer.
        let (purge_open, purge_touched) = (self.purge_open, self.purge_touched);
        *self = Self { last_phase: phase, purge_open, purge_touched, ..Self::default() };
        self.makeup_on = plant.condenser.makeup_switch;
    }

    /// Passage sur OFF : on referme ce que le pilote a ouvert et qui ne doit pas rester ouvert sans
    /// surveillance (purge, SMSI qui prend la vapeur des GV). L'OMSI et la pompe à vide restent
    /// telles quelles : elles tiennent le vide en production.
    pub fn disengage(&mut self, ctx: &mut Ctx) {
        if self.purge_open {
            ctx.out.valve(Subsystem::Condenser, PURGE_VALVE, ValveAction::Close, ctx.plant.valves.get(PURGE_VALVE), ctx.clock);
        }
        if self.smsi_touched {
            ctx.out.integer(Subsystem::Condenser, EJECTOR_STARTUP, 0, ctx.clock);
        }
        let phase = self.last_phase;
        *self = Self::default();
        self.last_phase = phase;
    }

    /// Le condenseur peut-il recevoir la vapeur ? (pompe de circulation en marche, vide établi)
    pub fn ready(&self) -> Option<bool> {
        self.ready
    }

    /// Étape de la mise sous vide (affichage, tests).
    pub fn stage(&self) -> VacuumStage {
        self.stage
    }

    pub fn step(&mut self, ctx: &mut Ctx, active: bool, phase: &PhaseInfo) -> SubsystemReport {
        let settings = ctx.settings;
        let s = &settings.condenser;
        let p = ctx.plant;
        let c = &p.condenser;
        if phase.phase != Phase::Unknown {
            self.last_phase = phase.phase;
        }
        let ph = self.last_phase;
        let steam = steam_side(p);
        let level = p.condenser_level(s.capacity);
        let need_pts = sg_need_pts(p, settings, ph);
        let retention = c.retention_volume.map(|v| v / p.retention_capacity(s.retention_capacity).max(1.0) * 100.0);
        let circ_running = c.circ_active.or(c.circ_switch);
        let loops_in_service = p.loops.iter().any(|l| l.in_service);

        // Le condenseur est-il en service ? Dès qu'un circuit est en service, ou qu'il peut y avoir
        // de la vapeur. Sinon (centrale froide, aucune pompe allumée), il est laissé au joueur.
        let cold_idle = matches!(ph, Phase::Shutdown | Phase::Unknown) && !steam.hot && !steam.admission;
        let in_service = loops_in_service || !cold_idle;

        // Vide établi (hystérésis), suivi même sur OFF pour l'affichage.
        self.vacuum_ok = vacuum_established(c, s, self.vacuum_ok);
        let vacuum_ok = self.vacuum_ok.unwrap_or(false);
        self.ready = self.vacuum_ok.map(|ok| ok && circ_running != Some(false));

        // Vapeur motrice disponible : SMSI (GV en service sous pression), OMSI (turbines qui tournent).
        let smsi_steam = steam.sg_pressure.is_some_and(|pr| pr >= s.smsi_steam_min);
        let feed_ok = smsi_steam || steam.turbines;

        let on_off = |b: Option<bool>| match b {
            Some(true) => text!("en marche"),
            Some(false) => text!("arrêtée"),
            None => Text::raw("—"),
        };
        let mut rep = SubsystemReport::new(Subsystem::Condenser);
        let program = match ph {
            _ if !in_service => text!("Centrale froide, aucun circuit en service : condenseur laissé au joueur"),
            Phase::Shutdown if ctx.cooling => {
                text!("Refroidissement du cœur : circulation à fond, vide tenu tant que les GV donnent de la vapeur")
            }
            Phase::Shutdown | Phase::Unknown if steam.admission || steam.hot => {
                text!("Arrêt à chaud : vide tenu, la chaleur résiduelle part en vapeur au condenseur")
            }
            Phase::Shutdown | Phase::Unknown => {
                text!("Arrêt, circuit(s) {} en service : circulation en marche, vide fait dès qu'il y aura de la vapeur", p.loops_in_service_text())
            }
            // La phase est celle du cœur : le vide peut ne pas être fait (encore, ou plus).
            Phase::Startup if vacuum_ok => {
                text!("{} : vide établi, tenu avec la vapeur des GV (SMSI) en attendant les turbines", ph.label())
            }
            Phase::Startup => text!(
                "{} : vide à faire avec la vapeur des GV (SMSI, prise sur le contournement), comme la procédure du jeu",
                ph.label()
            ),
            Phase::Power if vacuum_ok => {
                text!("{} : vide tenu, rétention tenue par la vapeur des turbines (OMSI), sinon des GV (SMSI)", ph.label())
            }
            Phase::Power => text!(
                "{} (cœur à sa température), mais vide PAS ENCORE FAIT : les turbines l'attendent ; vapeur des GV (SMSI, \
                 prise sur le contournement) pour le faire",
                ph.label()
            ),
            Phase::Lowering => text!("{} : vide tenu tant que la vapeur arrive", ph.label()),
        };
        rep.line(text!("Phase"), program);
        let readiness = match (self.ready, c.pressure) {
            (Some(true), _) => text!("prêt (circulation en marche, vide établi ≤ {:.2} bar)", s.vacuum_ready_pressure),
            (Some(false), _) if circ_running == Some(false) => text!("pas prêt : pompe de circulation arrêtée"),
            (Some(false), Some(pr)) => text!("pas prêt : {pr:.3} bar (vide établi à {:.2} bar)", s.vacuum_ready_pressure),
            _ => Text::raw("—"),
        };
        rep.line(text!("Pour la vapeur"), readiness);
        rep.line(text!("Vide"), text!("{} (pression {})", show(c.vacuum, 2, "%"), show(c.pressure, 3, "bar")));
        rep.line(text!("Température"), text!("{} (cible {:.0} °C)", show(c.temperature, 1, "°C"), s.temp_target));
        let flow = c.circ_speed.and_then(|speed| p.circulation_flow(speed)).map_or(Text::default(), |lpm| text!(" · {lpm:.0} L/min"));
        rep.line(
            text!("Pompe de circulation"),
            text!("{} (ordre {}, {}){flow}", show(c.circ_speed, 0, "%"), show(c.circ_ordered, 0, "%"), on_off(circ_running)),
        );
        rep.line(
            text!("Pompe à vide"),
            text!("{} (mode {})", on_off(c.vacuum_pump_active), c.vacuum_pump_mode.as_deref().unwrap_or("—")),
        );
        if c.ejector_startup_ordered.is_some() || c.ejector_operational_ordered.is_some() {
            let motive = c.ejector_motive.map_or(Text::default(), |m| text!(" · vapeur motrice {m:.1}"));
            rep.line(
                text!("Éjecteurs"),
                text!(
                    "SMSI (vapeur des GV) {} · OMSI (vapeur des turbines) {}{motive}",
                    show(c.ejector_startup_ordered, 0, "%"),
                    show(c.ejector_operational_ordered, 0, "%")
                ),
            );
        }
        if let Some(r) = retention {
            rep.line(
                text!("Rétention"),
                text!("{r:.0} % ({}) · vanne de retour {}", show(c.retention_volume, 0, "L"), show(c.return_ordered, 0, "%")),
            );
        }
        let gv_need = if need_pts >= 0.5 { text!(" · les GV vont encore prendre {need_pts:.0} points") } else { Text::default() };
        rep.line(text!("Niveau d'eau"), text!("{} · appoint {}{gv_need}", show(level, 1, "%"), on_off(c.makeup_switch)));

        // --- Alertes, toujours actives.
        if c.circ_overload {
            ctx.alert(Level::Warning, Subsystem::Condenser, text!("Pompe de circulation du condenseur : surcharge"));
        }
        let producing = p.power_mw().is_some_and(|mw| mw > 10.0);
        if let Some(vac) = c.vacuum
            && self.vacuum_low.check(producing && vac < s.vacuum_low_alert, ctx.clock, 10.0)
        {
            ctx.alert(Level::Warning, Subsystem::Condenser, text!("Vide du condenseur faible : {vac:.1} %"));
        }
        let no_vacuum = self.vacuum_ok == Some(false) || circ_running == Some(false);
        // Vapeur des GV au contournement pendant que la SMSI fait le vide : c'est la procédure du jeu
        // (la SMSI prend sa vapeur sur cette ligne), pas une anomalie. Vers une turbine, si.
        let smsi_open = c.ejector_startup_ordered.is_some_and(|o| o >= 1.0);
        // Refroidissement du cœur, contournement à fond : la vapeur se condense aussi sans vide, sur l'eau
        // de circulation (fin du refroidissement : plus assez de pression pour les éjecteurs).
        let expected = (smsi_open || ctx.cooling) && circ_running != Some(false);
        let steam_without_vacuum = steam.to_turbine || (steam.admission && !expected);
        if self.steam_no_vacuum.check(steam_without_vacuum && no_vacuum, ctx.clock, 10.0) {
            ctx.alert(
                Level::Warning,
                Subsystem::Condenser,
                text!(
                    "De la vapeur part au condenseur alors qu'il n'est pas prêt ({}, circulation {}) : la turbine \
                     tourne contre la contre-pression, fais d'abord le vide",
                    show(c.pressure, 2, "bar"),
                    on_off(circ_running)
                ),
            );
        }
        if !active && ph == Phase::Startup && self.ready == Some(false) && !steam.admission {
            ctx.alert(
                Level::Info,
                Subsystem::Condenser,
                text!("Démarrage : le condenseur n'est pas encore prêt pour la vapeur. Mets-le en AUTO, ou suis la procédure du \
                 jeu : circulation à 33 %, SMSI à 100 % jusqu'à 45 % de rétention, puis pompe à vide en STARTUP"),
            );
        }
        // Vidé pour la maintenance, ou en train de se remplir : la page Maintenance suit son niveau.
        if let Some(l) = level
            && self.level_bad.check((l < s.level_low_alert || l > s.level_high_alert) && phase.upkeep.is_none(), ctx.clock, 10.0)
        {
            ctx.alert(
                Level::Warning,
                Subsystem::Condenser,
                text!("Niveau d'eau du condenseur à {l:.0} % (normal {:.0}-{:.0} %)", s.level_low_alert, s.level_high_alert),
            );
        }
        if self.makeup_stuck.check(c.makeup_switch == Some(true) && c.makeup_active == Some(false), ctx.clock, 30.0) {
            ctx.alert(
                Level::Warning,
                Subsystem::Condenser,
                text!("Pompe d'appoint du condenseur en marche mais elle ne tourne pas (réservoir d'eau vide ? courant ?)"),
            );
        }
        if let Some(r) = retention {
            if r >= RETENTION_FULL {
                ctx.alert(
                    Level::Info,
                    Subsystem::Condenser,
                    text!("Réservoir de rétention plein à {r:.0} % : les éjecteurs n'y refoulent plus, il se vide par la pompe à vide"),
                );
            }
            let pump_on = c.vacuum_pump_active == Some(true);
            if self.retention_low.check(pump_on && r < GAME_RETENTION_LOW && !(active && in_service), ctx.clock, 10.0) {
                ctx.alert(
                    Level::Warning,
                    Subsystem::Condenser,
                    text!(
                        "Rétention à {r:.0} % avec la pompe à vide en marche : elle se vide sans vapeur pour la remplir. \
                         Arrête la pompe à vide, ouvre la SMSI quand les GV ont de la vapeur, et relance-la à 45 %"
                    ),
                );
            }
        }
        // Vannes manuelles du train de vide, quand le vide est utile.
        if in_service {
            let mut lineup = Vec::new();
            if valve_closed(p, SUCTION_VALVE) == Some(true) {
                lineup.push(text!("aspiration du condenseur ({SUCTION_VALVE}) fermée"));
            }
            if valve_closed(p, PUMP_SUCTION_VALVE) == Some(true) {
                lineup.push(text!("aspiration de la pompe à vide ({PUMP_SUCTION_VALVE}) fermée"));
            }
            if valve_closed(p, VACUUM_BREAKER) == Some(false) || c.relief_opening.is_some_and(|o| o > 1.0) {
                lineup.push(text!("casse-vide ({VACUUM_BREAKER}) ouvert"));
            }
            if self.lineup_bad.check(!lineup.is_empty(), ctx.clock, 5.0) {
                ctx.alert(
                    Level::Warning,
                    Subsystem::Condenser,
                    text!("Le vide ne peut pas se faire : {}. À régler à la main, salle du condenseur", lineup.joined(", ")),
                );
            }
        } else {
            self.lineup_bad.reset();
        }

        if !active {
            rep.state = LoopState::Manual;
            return rep;
        }
        let mut waiting = Vec::new();

        // --- 1. Circulation (P6) : en marche dès que le condenseur est en service, 33 % au moins (moins pour une
        // pompe plus forte, en production), vitesse par PID à effet inverse sur la température.
        if in_service {
            ctx.out.switch(Subsystem::Condenser, CIRC_SWITCH, true, c.circ_switch, ctx.clock);
            let producing = vacuum_ok && matches!(ph, Phase::Power | Phase::Lowering);
            let Range { min, max } = circulation::range(p, s, ctx.factors.circulation, producing);
            // Pompe plus forte : PID adouci d'autant.
            self.circ.configure(s.circ_gains.compensated(ctx.factors.circulation), min, max, Some(5.0), Some(5.0));
            match (c.temperature, c.circ_ordered) {
                // Cœur à refroidir : à fond. Le PID reprendra de là, au réglage de température habituel.
                (temp, _) if ctx.cooling => {
                    let useful = circulation::useful_speed(p, ctx.factors.circulation);
                    self.circ.reset(useful);
                    self.sp_eff = temp;
                    self.circ_ready = temp.is_some();
                    ctx.out.number(Subsystem::Condenser, CIRC_SPEED, useful, 0.5, ctx.clock);
                    let why = if useful < 100.0 { text!(" (au-delà, la tuyauterie ne passe pas plus)") } else { Text::default() };
                    rep.line(text!("Ordre circulation"), text!("en marche, {useful:.0} % pour refroidir le cœur{why}"));
                }
                (Some(temp), Some(ordered)) => {
                    if !self.circ_ready {
                        self.circ.reset(ordered.clamp_safe(min, max));
                        self.sp_eff = Some(temp);
                        self.circ_ready = true;
                    }
                    let sp = ramp(self.sp_eff.unwrap_or(temp), s.temp_target, TEMP_RAMP, ctx.dt);
                    self.sp_eff = Some(sp);
                    let out = self.circ.update(-sp, -temp, ctx.dt);
                    ctx.out.number(Subsystem::Condenser, CIRC_SPEED, out, 0.5, ctx.clock);
                    rep.line(
                        text!("Ordre circulation"),
                        text!("en marche, {out:.0} % (de {min:.0} à {max:.0} %, consigne effective {sp:.1} °C)"),
                    );
                }
                _ => waiting.push(text!("température du condenseur illisible")),
            }
        } else {
            self.circ_ready = false;
            rep.line(text!("Ordre circulation"), text!("laissée au joueur (aucun circuit en service)"));
        }

        // --- 2. Pompe à vide, dans l'ordre du jeu : rien sans vapeur ; la SMSI remplit d'abord la
        // rétention à 45 %, puis la pompe démarre en STARTUP, et passe en OPERATIONAL à 0,1 bar.
        let circ_ok = circ_running != Some(false);
        let pump_on = c.vacuum_pump_active.unwrap_or(false);
        let previous = self.pump_wanted.unwrap_or(pump_on);
        let pump_wanted = if !in_service {
            previous && pump_on
        } else {
            match retention {
                Some(r) if previous => circ_ok && feed_ok && r > s.retention_stop,
                Some(r) => circ_ok && feed_ok && r >= s.retention_start,
                // Rétention illisible : on ne peut que suivre la vapeur.
                None => circ_ok && feed_ok,
            }
        };
        self.pump_wanted = Some(pump_wanted);
        let stage = if !in_service {
            VacuumStage::Idle
        } else if pump_wanted {
            if vacuum_ok { VacuumStage::Holding } else { VacuumStage::Pulling }
        } else if smsi_steam && s.ejectors {
            VacuumStage::Filling
        } else {
            VacuumStage::WaitSteam
        };
        self.stage = stage;
        // La vapeur arrive-t-elle à l'éjecteur ? SMSI ouverte depuis un moment, vapeur motrice nulle.
        let smsi_opened = c.ejector_startup_ordered.is_some_and(|o| o >= s.smsi_fill_opening.min(50.0));
        let no_motive = stage == VacuumStage::Filling && smsi_opened && c.ejector_motive.is_some_and(|m| m <= 0.0);
        let motive_long = self.no_motive.check(no_motive, ctx.clock, NO_MOTIVE_S);
        let motive_missing = no_motive && self.no_motive.elapsed(ctx.clock) >= NO_MOTIVE_S / 2.0;
        if in_service {
            if s.vacuum_pump_bool {
                ctx.out.switch(Subsystem::Condenser, VACUUM_PUMP, pump_wanted, c.vacuum_pump_active, ctx.clock);
            } else {
                let satisfied = c.vacuum_pump_active.map(|a| a == pump_wanted);
                ctx.out.state(Subsystem::Condenser, VACUUM_PUMP, if pump_wanted { "START" } else { "STOP" }, satisfied, ctx.clock);
            }
            if pump_wanted {
                let wanted = if vacuum_ok { "OPERATIONAL" } else { "STARTUP" };
                let satisfied = c.vacuum_pump_mode.as_deref().map(|m| is_startup(m) == !vacuum_ok);
                ctx.out.state(Subsystem::Condenser, VACUUM_MODE, wanted, satisfied, ctx.clock);
            }
        }
        let retention_text = |r: Option<f64>| r.map_or(text!("rétention illisible"), |r| text!("rétention {r:.0} %"));
        let pump_text = match stage {
            VacuumStage::Idle => text!("laissée au joueur (aucun circuit en service)"),
            VacuumStage::WaitSteam if !circ_ok => text!("arrêtée : attend la pompe de circulation (l'eau de refroidissement d'abord)"),
            VacuumStage::WaitSteam if !s.ejectors && !feed_ok => {
                text!("arrêtée : pas de vapeur pour la rétention (éjecteurs laissés au joueur)")
            }
            VacuumStage::WaitSteam => text!(
                "arrêtée : attend la vapeur des GV (≥ {:.0} bar) pour remplir la rétention ({}), sinon elle la viderait pour rien",
                s.smsi_steam_min,
                retention_text(retention)
            ),
            VacuumStage::Filling if motive_missing => text!(
                "arrêtée : la SMSI est ouverte mais aucune vapeur n'arrive à l'éjecteur (vapeur motrice {}). Elle la prend sur \
                 le contournement, ouvert à {} : il en faut au moins {:.0} % ({}, démarrage à {:.0} %)",
                show(c.ejector_motive, 0, ""),
                show(steam.bypass, 0, "%"),
                s.smsi_bypass_opening,
                retention_text(retention),
                s.retention_start
            ),
            VacuumStage::Filling => text!(
                "arrêtée pendant le remplissage de la rétention par la SMSI ({}, démarrage à {:.0} %)",
                retention_text(retention),
                s.retention_start
            ),
            VacuumStage::Pulling => text!(
                "en marche, STARTUP : vide à faire jusqu'à {:.2} bar ({})",
                s.vacuum_ready_pressure,
                show(c.pressure, 3, "bar")
            ),
            VacuumStage::Holding => text!("en marche, OPERATIONAL : vide établi ({})", show(c.pressure, 3, "bar")),
        };
        rep.line(text!("Ordre pompe à vide"), pump_text);
        if motive_long {
            ctx.alert(
                Level::Warning,
                Subsystem::Condenser,
                text!(
                    "SMSI ouverte mais aucune vapeur motrice : la SMSI prend sa vapeur sur la ligne du contournement, ouvert à {}. \
                     Mets les turbines en AUTO (elles l'ouvrent pour la SMSI) ou ouvre le contournement à {:.0} % au moins, sinon \
                     le vide ne se fera pas",
                    show(steam.bypass, 0, "%"),
                    s.smsi_bypass_opening
                ),
            );
        }
        if let Some(r) = retention {
            if self.fill_long.check(stage == VacuumStage::Filling && !motive_missing, ctx.clock, 900.0) {
                ctx.alert(
                    Level::Warning,
                    Subsystem::Condenser,
                    text!(
                        "La rétention ne se remplit pas ({r:.0} %, SMSI ouverte) : vérifie la vanne {EJECTOR_STARTUP_INLET} et la pression des GV"
                    ),
                );
            }
        } else {
            self.fill_long.reset();
        }

        // --- 3. Vapeur motrice des éjecteurs : remplit la rétention (SMSI à 100 %), puis la tient à
        // 50 % (SMSI jusqu'à 50 %, OMSI de 15 à 30 % ; 60 % tant que le vide n'est pas fait).
        if s.ejectors && in_service {
            let (smsi, omsi, text) = self.motive_steam(ctx, stage, retention, smsi_steam, steam.turbines, vacuum_ok);
            self.smsi_touched |= smsi > 0.0;
            ctx.out.integer(Subsystem::Condenser, EJECTOR_STARTUP, smsi.round() as i64, ctx.clock);
            ctx.out.integer(Subsystem::Condenser, EJECTOR_OPERATIONAL, omsi.round() as i64, ctx.clock);
            rep.line(text!("Ordre éjecteurs"), text);
        } else if s.ejectors {
            // Hors service : on referme seulement la SMSI ouverte par le pilote.
            if self.smsi_touched {
                ctx.out.integer(Subsystem::Condenser, EJECTOR_STARTUP, 0, ctx.clock);
                self.smsi_touched = false;
            }
            self.retention_ready = false;
        } else {
            if self.smsi_touched {
                ctx.out.integer(Subsystem::Condenser, EJECTOR_STARTUP, 0, ctx.clock);
                self.smsi_touched = false;
            }
            self.retention_ready = false;
            rep.line(text!("Ordre éjecteurs"), text!("laissés au joueur (option décochée)"));
        }
        // Vanne de retour : toujours fermée en service (alarme du jeu si elle est ouverte pendant que
        // la pompe à vide tourne, et elle couperait l'aspiration).
        if in_service {
            ctx.out.integer(Subsystem::Condenser, RETURN_VALVE, 0, ctx.clock);
        }
        // La vanne du tableau suit-elle la vanne motrice commandée ?
        let inlets = [
            (c.ejector_startup_ordered, EJECTOR_STARTUP_INLET, text!("la SMSI")),
            (c.ejector_operational_ordered, EJECTOR_OPERATIONAL_INLET, text!("l'OMSI")),
            (c.return_ordered, RETURN_INLET, text!("la vanne de retour de la rétention")),
        ];
        for ((ordered, valve, what), watch) in inlets.into_iter().zip(self.inlet_closed.iter_mut()) {
            let stuck = ordered.is_some_and(|o| o >= INLET_CHECK_OPENING) && valve_closed(p, valve) == Some(true);
            if watch.check(stuck, ctx.clock, 30.0) {
                ctx.alert(
                    Level::Info,
                    Subsystem::Condenser,
                    text!("{valve} reste fermée alors que {what} est commandée : si rien ne passe, ouvre-la à la main"),
                );
            }
        }

        // --- 4. Appoint d'eau par seuils, en comptant l'eau que les GV vont encore prendre.
        if s.makeup_enabled {
            if let Some(level) = level {
                let previous = self.makeup_on.or(c.makeup_switch).unwrap_or(false);
                let want = makeup_decision(s, level, need_pts, previous);
                self.makeup_on = Some(want);
                let runs = want && !ctx.asleep;
                ctx.out.switch(Subsystem::Condenser, MAKEUP_SWITCH, runs, c.makeup_switch, ctx.clock);
                let early = if want && !runs {
                    text!(" · en pause pendant ton sommeil et juste après")
                } else if want && level >= s.makeup_on_below {
                    text!(" · en avance, pour les GV qui se remplissent")
                } else {
                    Text::default()
                };
                rep.line(
                    text!("Ordre appoint"),
                    text!(
                        "{} (marche sous {:.0} %, arrêt au-dessus de {:.0} %){early}",
                        if runs { text!("marche") } else { text!("arrêt") },
                        s.makeup_on_below,
                        s.makeup_off_above
                    ),
                );
            } else {
                waiting.push(text!("niveau du condenseur illisible"));
            }
        }

        // --- Purge quand le niveau est trop haut.
        if s.purge_enabled
            && let Some(level) = level
        {
            self.overfilled |= ctx.asleep && c.makeup_switch == Some(true);
            let open_above = if self.overfilled { s.purge_open_above.min(s.level_high_alert) } else { s.purge_open_above };
            if level > open_above {
                self.purge_open = true;
            } else if level < s.purge_close_below {
                self.purge_open = false;
            }
            self.overfilled &= ctx.asleep || self.purge_open;
            let state = p.valves.get(PURGE_VALVE);
            let action = if self.purge_open { ValveAction::Open } else { ValveAction::close_then_release(state) };
            // Tant que le pilote ne l'a jamais ouverte, on ne touche pas à la vanne.
            self.purge_touched |= self.purge_open;
            if self.purge_touched {
                ctx.out.valve(Subsystem::Condenser, PURGE_VALVE, action, state, ctx.clock);
            }
            rep.line(
                text!("Purge"),
                text!(
                    "{} (ouvre au-dessus de {:.0} %, referme sous {:.0} %)",
                    if self.purge_open { text!("ouverte par le pilote") } else { text!("fermée") },
                    s.purge_open_above,
                    s.purge_close_below
                ),
            );
        }

        rep.state = if waiting.is_empty() { LoopState::Active } else { LoopState::Waiting(waiting.joined(", ")) };
        rep
    }

    /// Ouvertures de la SMSI et de l'OMSI (% entiers), et leur explication.
    ///
    /// Pendant que la pompe à vide tourne, un PID tient la rétention à sa consigne. Sa sortie est la
    /// vapeur motrice demandée : sans turbine, c'est la SMSI (l'OMSI reste à sa base, comme à
    /// l'étape P12_C5 du jeu) ; turbines en marche, l'OMSI d'abord (de 15 à 30 %), puis la SMSI.
    /// Chaque vanne garde son cran tant que la demande ne s'en écarte pas franchement ([`StepHold`]).
    fn motive_steam(
        &mut self,
        ctx: &Ctx,
        stage: VacuumStage,
        retention: Option<f64>,
        smsi_steam: bool,
        turbines: bool,
        vacuum_ok: bool,
    ) -> (f64, f64, Text) {
        let s = &ctx.settings.condenser;
        let c = &ctx.plant.condenser;
        let smsi_now = c.ejector_startup_ordered.unwrap_or(0.0);
        let omsi_now = c.ejector_operational_ordered.unwrap_or(0.0);
        let omsi_span = (s.omsi_base - s.omsi_min).max(0.0);
        // Explication `None` : rétention régulée, écrite plus bas avec les crans tenus.
        let (smsi, omsi, text) = match (stage, retention) {
            (VacuumStage::Idle | VacuumStage::WaitSteam, _) => {
                self.retention_ready = false;
                (0.0, if turbines { s.omsi_base } else { 0.0 }, Some(text!("SMSI fermée (pas encore de vapeur dans les GV)")))
            }
            (VacuumStage::Filling, _) => {
                self.retention_ready = false;
                (
                    s.smsi_fill_opening,
                    if turbines { s.omsi_base } else { 0.0 },
                    Some(text!(
                        "SMSI {:.0} % : la vapeur des GV remplit la rétention jusqu'à {:.0} % avant la pompe à vide",
                        s.smsi_fill_opening, s.retention_start
                    )),
                )
            }
            (VacuumStage::Pulling | VacuumStage::Holding, None) => {
                // Sans niveau lisible : SMSI à mi-course, OMSI à sa base.
                self.retention_ready = false;
                (
                    if smsi_steam { s.smsi_max } else { 0.0 },
                    s.omsi_base,
                    Some(text!("rétention illisible : SMSI et OMSI à leur base")),
                )
            }
            (VacuumStage::Pulling | VacuumStage::Holding, Some(r)) => {
                // Répartition : OMSI d'abord quand les turbines tournent.
                let max_out = if turbines { omsi_span + s.smsi_max } else { s.smsi_max };
                self.retention.configure(s.retention_gains, 0.0, max_out.max(1.0), Some(10.0), Some(10.0));
                if !self.retention_ready || turbines != self.split_turbines {
                    // Reprise depuis les ouvertures du moment (bornées à la régulation), intégrale à
                    // zéro : elle ne porte ensuite que le petit débit qui équilibre la pompe à vide.
                    let smsi = smsi_now.min(s.smsi_max);
                    let start = if turbines { (omsi_now - s.omsi_min).clamp_safe(0.0, omsi_span) + smsi } else { smsi };
                    self.retention.restart(0.0, start);
                    self.retention_ready = true;
                    self.split_turbines = turbines;
                }
                let demand = self.retention.update(s.retention_target, r, ctx.dt);
                let (mut smsi, mut omsi) = if turbines {
                    (demand - omsi_span, s.omsi_min + demand.min(omsi_span))
                } else {
                    (demand, s.omsi_base)
                };
                if !vacuum_ok {
                    // Vide pas encore fait (ou perdu) : l'OMSI aide, comme dans le jeu.
                    omsi = s.omsi_max;
                }
                if !smsi_steam {
                    smsi = 0.0;
                }
                (smsi.clamp_safe(0.0, s.smsi_max), omsi.clamp(0.0, 100.0), None)
            }
        };
        let smsi = self.smsi_step.apply(smsi, ctx.clock) as f64;
        let omsi = self.omsi_step.apply(omsi, ctx.clock) as f64;
        let text = text.unwrap_or_else(|| {
            let source = if turbines { text!("OMSI d'abord (vapeur des turbines), puis SMSI") } else { text!("SMSI (vapeur des GV)") };
            text!("SMSI {smsi:.0} % · OMSI {omsi:.0} % : rétention tenue à {:.0} % par la {source}", s.retention_target)
        });
        (smsi, omsi, text)
    }
}

/// Le mode relu est-il STARTUP ? (le jeu renvoie « STARTUP » ou « OPERACIONAL »).
fn is_startup(mode: &str) -> bool {
    mode.trim().to_ascii_uppercase().starts_with("START")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_appoint_compte_l_eau_que_les_gv_vont_prendre() {
        let s = CondenserSettings::default(); // marche sous 45 %, arrêt au-dessus de 60 %
        // Rien à prévoir : seuils simples, avec hystérésis.
        assert!(makeup_decision(&s, 44.0, 0.0, false));
        assert!(!makeup_decision(&s, 50.0, 0.0, false));
        assert!(makeup_decision(&s, 50.0, 0.0, true));
        assert!(!makeup_decision(&s, 61.0, 0.0, true));
        // GV vides à l'arrêt à froid : 25 points vont partir. À 62 %, rien (trop haut) ; dès que le
        // niveau perd 5 points sous l'arrêt, l'appoint repart sans attendre 45 %.
        assert!(!makeup_decision(&s, 62.0, 25.0, false));
        assert!(!makeup_decision(&s, 56.0, 25.0, false));
        assert!(makeup_decision(&s, 54.0, 25.0, false));
        // Assez d'eau pour les GV : on revient aux seuils simples.
        assert!(!makeup_decision(&s, 54.0, 5.0, false));
    }

    #[test]
    fn un_cran_tenu_ne_bat_pas_sur_l_arrondi() {
        let mut h = StepHold::default();
        assert_eq!(h.apply(15.4, 0.0), 15);
        // Demande qui hésite autour de 15,5 % (journal du 18/12) : le cran ne bouge pas.
        for i in 0..100 {
            let wanted = if i % 2 == 0 { 15.49 } else { 15.51 };
            assert_eq!(h.apply(wanted, 0.25 * i as f64), 15);
        }
        // Écart franc (0,8 % au moins) : un cran de plus.
        assert_eq!(h.apply(15.85, 30.0), 16);
        // Retour d'un cran : pas avant le délai entre crans, ni dans la marge.
        assert_eq!(h.apply(15.1, 32.0), 16, "trop tôt après le changement");
        assert_eq!(h.apply(15.3, 40.0), 16, "dans la marge");
        assert_eq!(h.apply(15.1, 40.0), 15);
        // Grand écart (vide perdu : OMSI à 60 %, puis retour à 30 %) : tout de suite.
        assert_eq!(h.apply(60.0, 40.5), 60);
        assert_eq!(h.apply(30.0, 41.0), 30);
        // Demande illisible : le cran reste.
        assert_eq!(h.apply(f64::NAN, 42.0), 30);
        // Horloge qui repart en arrière : le délai ne bloque pas.
        assert_eq!(h.apply(31.0, 10.0), 31);
    }

    #[test]
    fn les_eaux_des_gv_se_comptent_en_points_du_condenseur() {
        let settings = Settings::default(); // GV de 60 000, visés à 65 % à l'arrêt ; condenseur de 360 000
        let mut p = Plant::default();
        for l in &mut p.loops {
            l.installed = true;
            l.in_service = true;
            l.sg_liquid = Some(0.0);
        }
        let need = sg_need_pts(&p, &settings, Phase::Shutdown);
        assert!((need - 32.5).abs() < 1e-9, "3 × 39 000 sur 360 000 = 32,5 points, trouvé {need}");
        p.loops[2].installed = false;
        assert!((sg_need_pts(&p, &settings, Phase::Shutdown) - 65.0 / 3.0).abs() < 1e-9);
        // Un circuit installé mais pas en service ne compte pas : le pilote ne remplit pas son GV.
        p.loops[1].in_service = false;
        assert!((sg_need_pts(&p, &settings, Phase::Shutdown) - 65.0 / 6.0).abs() < 1e-9);
    }
}
