//! Automatismes de la centrale, un module par sous-système, chacun avec son interrupteur AUTO / MANUEL.
//!
//! - [`phase`]     : phase de conduite (arrêt, démarrage, puissance, baisse), déduite des mesures ;
//! - [`safety`]    : sécurités anti-SCRAM (calculées en premier, elles peuvent brider les autres) ;
//! - [`reactor`]   : cœur (barres : démarrage, puissance, mise à l'arrêt sur ordre du joueur) et bore (boucle lente) ;
//! - [`primary`]   : pompes primaires et pressuriseur ;
//! - [`secondary`] : générateurs de vapeur (par phase) ;
//! - [`turbine`]   : turbines par phase (montée en vitesse, synchro, suivi de la demande, baisse), contournement ;
//! - [`condenser`] : condenseur par phase (appoint, circulation, mise sous vide, éjecteurs, rétention) ;
//! - [`grid`]      : poste électrique (disjoncteurs, transformateurs, bancs de résistances) ;
//! - [`capacity`]  : capacité de la centrale lue dans le jeu (puissance installée, alternateurs, circuits, bancs) ;
//! - [`components`] : composants améliorés (effet mesuré de chaque actionneur, réglages adaptés) ;
//! - [`cells`]     : cellules de combustible et leurs bancs de barres (ce que chacune apporte, ceux qui suivent) ;
//! - [`core_model`] : modèle du cœur appris (position d'allumage des barres, effet du bore et du xénon) ;
//! - [`gauges`]    : mesures chiffrées de chaque élément pour les jauges de l'écran ;
//! - [`xenon`]     : prévision du xénon (jusqu'où il monte, si les barres suffiront ou s'il faudra filtrer) ;
//! - [`maintenance`] : mode maintenance (centrale entière ou un circuit, prêts à être réparés dans le jeu) ;
//! - [`inventory`] : puissance des transformateurs, bancs et alternateurs, lue dans l'inventaire du jeu ;
//! - [`savegame`] : événement « Demande totale », lu dans la sauvegarde de la partie en cours ;
//! - [`wear`]      : usure des composants, lue dans le rapport d'entretien du jeu ;
//! - [`condition`] : ce que cette usure annonce, quand s'en occuper et ce qu'il faut arrêter pour cela ;
//! - [`handover`]  : passage de relais au pilote relancé par une mise à jour (modes, ordre au cœur en cours).
//!
//! [`Pilot::step`] est appelé à chaque lecture du jeu, dans le thread de télémétrie (jamais dans
//! l'interface) : il construit la vue de la centrale, fait tourner chaque automatisme et renvoie
//! les commandes à envoyer. En MANUEL, un sous-système n'envoie rien (sauf si une sécurité en AUTO
//! doit le forcer) : le jeu garde les dernières consignes et le joueur reprend la main. En ESSAI,
//! il calcule comme en AUTO mais ses commandes sont seulement notées dans le journal.

pub mod capacity;
pub mod cells;
pub mod circulation;
pub mod city;
pub mod components;
pub mod condenser;
pub mod condition;
pub mod core_model;
pub mod core_target;
pub mod gauges;
pub mod grid;
pub mod handover;
pub mod inventory;
pub mod lowest_heat;
pub mod savegame;
pub mod maintenance;
pub mod outbox;
pub mod phase;
pub mod plant;
pub mod primary;
pub mod pump_speed;
pub mod quench;
pub mod reactor;
pub mod safety;
pub mod secondary;
pub mod settings;
pub mod turbine;
pub mod wear;
pub mod xenon;

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

pub use capacity::PlantCapacity;
pub use cells::CellGauge;
pub use components::{ComponentBook, ComponentRow, ComponentsReport, Factors};
pub use core_model::{CoreModel, CoreView};
pub use core_target::CoreTarget;
pub use gauges::{Gauges, LoopGauge, PumpGauge};
pub use grid::GridGauge;
pub use handover::Handover;
pub use maintenance::{MaintenanceReport, Stage, StepState};
pub use outbox::{Command, CommandValue, Outbox, ValveAction};
pub use phase::{Phase, PhaseInfo, Upkeep};
pub use plant::{Plant, ValvePanel, Values};
pub use quench::{Care, StillLit};
pub use pump_speed::PumpSpeeds;
pub use reactor::CoreProgram;
pub use settings::{CoreOrder, MaintenanceTarget, Mode, Modes, SUBSYSTEMS, Settings, Subsystem};
pub use turbine::{TotalDemandCheck, TotalDemandGauge, TurbineStep};

use crate::lang::{Text, text};
use crate::pid::PidSnapshot;

/// Écart maximal entre deux lectures avant de considérer qu'il y a eu une coupure (s).
const MAX_GAP_S: f64 = 5.0;
/// Durée pendant laquelle les valeurs doivent rester figées pour conclure que le jeu est en pause (s).
const FROZEN_AFTER_S: f64 = 2.0;
/// Vitesse du jeu (GAME_SIM_SPEED) à partir de laquelle le joueur dort : le jeu annonce ×20, et ses cuves se remplissent
/// cent fois plus vite encore.
const SLEEP_SPEED: f64 = 10.0;
/// Un sommeil court passe entre deux lectures : l'heure du jeu a alors sauté d'au moins ces minutes, et de plus d'une par
/// seconde de jeu (éveillé, une minute en dure six à huit).
const SLEEP_LEAP_MIN: f64 = 3.0;
/// Le joueur dort souvent plusieurs fois de suite, à quelques secondes d'intervalle : après son réveil, on attend ce
/// temps (s de jeu) avant de lancer ce qui ne s'arrêterait pas à temps.
const SLEEP_REST_S: f64 = 30.0;
/// Nombre d'entrées gardées dans le journal des commandes.
const JOURNAL_LEN: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Info,
    Warning,
    Critical,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub level: Level,
    pub subsystem: Subsystem,
    pub message: Text,
}

/// État d'un automatisme, affiché sur sa carte.
#[derive(Debug, Clone, PartialEq)]
pub enum LoopState {
    /// MANUEL : le pilote n'envoie rien.
    Manual,
    /// AUTO et en régulation.
    Active,
    /// AUTO, mais en attente (mesure absente, condition non remplie…).
    Waiting(Text),
    /// Une sécurité impose ses ordres.
    Forced(Text),
    /// AUTO, suspendu par le mode maintenance.
    Held(Text),
}

#[derive(Debug, Clone)]
pub struct SubsystemReport {
    pub subsystem: Subsystem,
    pub state: LoopState,
    /// Lignes « libellé : valeur » affichées sur la carte.
    pub lines: Vec<(Text, Text)>,
}

impl SubsystemReport {
    pub fn new(subsystem: Subsystem) -> Self {
        Self { subsystem, state: LoopState::Manual, lines: Vec::new() }
    }
    pub fn line(&mut self, label: impl Into<Text>, value: impl Into<Text>) {
        self.lines.push((label.into(), value.into()));
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Envoyée, le jeu a répondu HTTP 200.
    Sent,
    /// Mode essai : calculée mais pas envoyée.
    DryRun,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct JournalEntry {
    pub at: Instant,
    pub subsystem: Subsystem,
    pub variable: String,
    pub value: String,
    pub outcome: Outcome,
}

/// Valeurs clés affichées en haut du tableau de bord.
#[derive(Debug, Clone, Default)]
pub struct KeyValues {
    pub power_mw: Option<f64>,
    pub demand_mw: Option<f64>,
    /// La ville n'attend pas de courant en ce moment ([`city`]).
    pub city_idle: bool,
    /// Événement « Demande totale » en cours, et le maximum visé.
    pub total_demand: Option<TotalDemandGauge>,
    /// Événement peut-être déjà en cours, pas encore vérifié (démarrage du pilote, partie rechargée).
    pub total_demand_check: Option<TotalDemandCheck>,
    pub core_temp: Option<f64>,
    /// Température visée : celle du joueur, ou celle que le pilote a choisie ([`core_target`]).
    pub core_temp_target: f64,
    /// Température que le cœur doit avoir en ce moment, en allant vers la précédente.
    pub core_temp_due: f64,
    /// Vitesses des pompes primaires choisies par le pilote (%), circuit par circuit.
    pub pump_speeds: [Option<f64>; plant::LOOPS],
    pub pressurizer_pressure: Option<f64>,
    pub pressurizer_operative: Option<f64>,
    pub boron_ppm: Option<f64>,
    pub vacuum: Option<f64>,
    /// Condenseur prêt à recevoir la vapeur (circulation en marche, vide établi).
    pub condenser_ready: Option<bool>,
    pub rods_extraction: Option<f64>,
    pub rods_game: Option<f64>,
    /// Les 9 emplacements de combustible du cœur.
    pub cells: [CellGauge; plant::FUEL_BAYS],
    pub xenon: Option<f64>,
    /// Où va le xénon, à la chaleur et au bore du moment (%).
    pub xenon_forecast: Option<f64>,
    /// Le pilote choisit le niveau de bore ([`xenon::Forecast::boron`]) : pas de plage idéale des barres.
    pub boron_chosen: bool,
    pub temp_rate: Option<f64>,
    /// Secondes (à vitesse ×1) pour une minute de jeu, mesurées sur TIME_STAMP.
    pub secs_per_game_minute: Option<f64>,
    /// Vitesse du jeu (GAME_SIM_SPEED) : 1, 2, 3… ; 0 en pause.
    pub sim_speed: Option<f64>,
    /// Alarmes affichées par le jeu.
    pub game_alarms: Vec<String>,
    /// Phase de conduite déduite des mesures.
    pub phase: PhaseInfo,
    /// Programme du cœur (arrêt, démarrage et production, mise à l'arrêt) ; `None` si le cœur est sur OFF.
    pub core_program: Option<CoreProgram>,
    /// Mise à l'arrêt : barres encore dehors, en attente du découplage des turbines par le joueur.
    pub core_waits_for_breaker: bool,
    /// Mise à l'arrêt : turbines déchargées dont le joueur doit ouvrir le disjoncteur.
    pub breakers_to_open: [bool; plant::LOOPS],
    /// Le cœur est froid et le restera (voir [`reactor::RodsLoop::core_cold`]).
    pub core_cold: Option<bool>,
    /// Température sous laquelle il est froid (°C) : le but du refroidissement.
    pub core_cold_temp: f64,
    /// Cœur encore allumé barres enfoncées à fond.
    pub still_lit: Option<StillLit>,
    /// Turbines déclenchées (survitesse), en attente du réarmement par le joueur.
    pub turbine_tripped: bool,
    /// Poste électrique : bancs de résistances (max, branché, absorbé) et transformateurs.
    pub grid: GridGauge,
    /// Circuits, pompes et condenseur, pour les jauges de l'écran.
    pub gauges: Gauges,
}

impl KeyValues {
    /// Centrale à l'arrêt, ou en train de s'arrêter : le pilote ne suit plus la demande de la ville.
    pub fn stopping(&self) -> bool {
        match self.core_program {
            Some(CoreProgram::Run) => false,
            Some(CoreProgram::Stop | CoreProgram::Cooldown | CoreProgram::Shutdown) => true,
            None => self.phase.phase == Phase::Shutdown,
        }
    }

    /// Demande de la ville à montrer au joueur : 0 quand elle n'attend rien, comme sur le panneau du jeu ;
    /// `None` pendant un arrêt, quand elle attend encore du courant que le pilote ne donne plus.
    pub fn shown_demand(&self) -> Option<f64> {
        if self.city_idle { Some(0.0) } else { self.demand_mw.filter(|_| !self.stopping()) }
    }

    /// Le pilote tient le cœur à sa température visée ; faux dès que les barres s'enfoncent.
    pub fn holds_temp(&self) -> bool {
        !self.stopping() || self.core_waits_for_breaker
    }
}

#[derive(Debug, Clone, Default)]
pub struct PilotReport {
    pub subsystems: Vec<SubsystemReport>,
    pub alerts: Vec<Alert>,
    /// Commandes récentes, la plus récente d'abord.
    pub journal: Vec<JournalEntry>,
    pub game_paused: bool,
    pub link_ok: bool,
    pub key: KeyValues,
    pub commands_sent: u64,
    /// Composants améliorés : mesures et facteurs en service.
    pub components: ComponentsReport,
    pub maintenance: MaintenanceReport,
}

/// Contexte passé à chaque automatisme pendant un cycle.
pub struct Ctx<'a> {
    pub plant: &'a Plant,
    pub settings: &'a Settings,
    /// Pas de temps du jeu (s), nul si le jeu est en pause.
    pub dt: f64,
    /// Horloge du pilote en secondes de jeu.
    pub clock: f64,
    /// Vitesse de variation de la température du cœur (°C/s), filtrée.
    pub temp_rate: Option<f64>,
    /// Composants améliorés : facteur de chaque actionneur (1 = comme à la référence).
    pub factors: Factors,
    /// Modèle du cœur appris, à la chimie du moment.
    pub core: &'a CoreView,
    /// Température du cœur visée ([`core_target`]).
    pub core_target: &'a CoreTarget,
    /// Vitesses des pompes primaires choisies par le pilote ([`pump_speed`]).
    pub pump_speeds: &'a PumpSpeeds,
    /// Capacité de la centrale lue dans le jeu (alternateurs, circuits, bancs) : base des réglages en MW.
    pub capacity: &'a PlantCapacity,
    /// Cœur à refroidir au plus vite après un arrêt ([`reactor::RodsLoop::cooling`]) : pompes,
    /// circulation du condenseur et contournement à fond.
    pub cooling: bool,
    /// Le joueur dort dans le jeu, ou vient de se réveiller ([`SleepWatch`]).
    pub asleep: bool,
    /// Dose de bore à préparer à l'arrêt (ppm) : celle du réglage, ou celle que le pilote a choisie.
    pub boron_dose: f64,
    /// Bore à atteindre pour finir un arrêt que les barres ne finissent pas (ppm, voir [`quench`]).
    pub quench: Option<f64>,
    pub out: &'a mut Outbox,
    pub alerts: &'a mut Vec<Alert>,
}

impl Ctx<'_> {
    pub fn alert(&mut self, level: Level, subsystem: Subsystem, message: impl Into<Text>) {
        self.alerts.push(Alert { level, subsystem, message: message.into() });
    }

    /// Le pilote règle lui-même la vapeur : par la température du cœur, ou par la vitesse des pompes primaires.
    pub fn adapts_steam(&self) -> bool {
        self.core_target.adapting || self.pump_speeds.adapting()
    }
}

/// Détecte un écart qui dure.
#[derive(Debug, Default, Clone)]
pub struct DriftWatch {
    since: Option<f64>,
}

impl DriftWatch {
    /// Vrai si `deviated` est vrai depuis au moins `delay` secondes de jeu.
    pub fn check(&mut self, deviated: bool, clock: f64, delay: f64) -> bool {
        if deviated {
            let since = *self.since.get_or_insert(clock);
            clock - since >= delay
        } else {
            self.since = None;
            false
        }
    }
    pub fn reset(&mut self) {
        self.since = None;
    }
    /// Depuis combien de temps la condition dure (0 si elle ne dure pas).
    pub fn elapsed(&self, clock: f64) -> f64 {
        self.since.map_or(0.0, |since| clock - since)
    }
}

/// Repère le sommeil du joueur : le jeu fait alors passer des heures en une ou deux secondes, trop vite pour arrêter une
/// pompe à temps. Rien ne l'annonce dans l'API.
#[derive(Debug, Default)]
struct SleepWatch {
    /// Heure du jeu (min) à la lecture précédente.
    stamp: Option<f64>,
    /// Dernière fois que le joueur dormait (horloge du pilote).
    last: Option<f64>,
}

impl SleepWatch {
    /// Vrai pendant le sommeil et juste après ([`SLEEP_REST_S`]). `elapsed` : temps de jeu depuis la lecture précédente (s).
    fn update(&mut self, plant: &Plant, elapsed: f64, clock: f64) -> bool {
        let leap = self.stamp.zip(plant.time_stamp).map_or(0.0, |(before, now)| now - before);
        self.stamp = plant.time_stamp.or(self.stamp);
        let missed = leap >= SLEEP_LEAP_MIN && leap > elapsed;
        if missed || plant.sim_speed.is_some_and(|speed| speed >= SLEEP_SPEED) {
            self.last = Some(clock);
        }
        self.last.is_some_and(|at| clock - at < SLEEP_REST_S)
    }
}

/// Dérivée filtrée d'une mesure.
#[derive(Debug, Default)]
struct RateEstimator {
    last: Option<f64>,
    rate: f64,
}

impl RateEstimator {
    const TAU_S: f64 = 5.0;

    fn update(&mut self, value: Option<f64>, dt: f64) -> Option<f64> {
        let value = value?;
        if dt > 0.0 {
            if let Some(last) = self.last {
                let raw = (value - last) / dt;
                self.rate += dt / (Self::TAU_S + dt) * (raw - self.rate);
            }
            self.last = Some(value);
        } else if self.last.is_none() {
            self.last = Some(value);
        }
        self.last.map(|_| self.rate)
    }

    fn reset(&mut self) {
        self.last = None;
        self.rate = 0.0;
    }
}

/// Mesure le rythme du temps de jeu : secondes (à vitesse ×1) par minute de jeu (TIME_STAMP).
#[derive(Debug, Default)]
struct GameClock {
    last: Option<(f64, f64)>,
    secs_per_minute: Option<f64>,
    /// Le premier changement de minute observé ne donne pas une minute entière.
    primed: bool,
}

impl GameClock {
    fn update(&mut self, stamp: Option<f64>, clock: f64) -> Option<f64> {
        let Some(stamp) = stamp else { return self.secs_per_minute };
        match self.last {
            Some((last_stamp, last_clock)) if stamp > last_stamp => {
                let minutes = stamp - last_stamp;
                let measured = (clock - last_clock) / minutes;
                // Seuls les pas d'une à quelques minutes sont fiables (sinon : saut, chargement…).
                if self.primed && minutes <= 5.0 && measured > 0.0 {
                    self.secs_per_minute = Some(match self.secs_per_minute {
                        Some(old) => old + 0.3 * (measured - old),
                        None => measured,
                    });
                }
                self.primed = true;
                self.last = Some((stamp, clock));
            }
            Some((last_stamp, _)) if stamp < last_stamp => {
                self.last = Some((stamp, clock));
                self.primed = false;
            }
            None => self.last = Some((stamp, clock)),
            _ => {}
        }
        self.secs_per_minute
    }
}

/// Repère un jeu en pause : des mesures qui bougent toujours en marche restent figées.
#[derive(Debug, Default)]
struct PauseDetector {
    last: Option<Vec<u64>>,
    frozen_for: f64,
}

impl PauseDetector {
    const WATCHED: [&'static str; 6] = [
        "CORE_TEMP",
        "COOLANT_CORE_VESSEL_TEMPERATURE",
        "CONDENSER_TEMPERATURE",
        "CONDENSER_VOLUME",
        "PRESSURIZER_PRESSURE",
        "PRESSURIZER_TEMPERATURE",
    ];

    fn update(&mut self, values: &Values, dt_wall: f64) -> bool {
        let fingerprint: Vec<u64> = Self::WATCHED
            .iter()
            .filter_map(|name| plant::num(values, name))
            .map(f64::to_bits)
            .collect();
        if fingerprint.is_empty() {
            self.frozen_for = 0.0;
            return false;
        }
        if self.last.as_ref() == Some(&fingerprint) {
            self.frozen_for += dt_wall;
        } else {
            self.frozen_for = 0.0;
        }
        self.last = Some(fingerprint);
        self.frozen_for >= FROZEN_AFTER_S
    }
}

pub struct Pilot {
    clock: f64,
    /// Mode appliqué à chaque sous-système lors du dernier cycle.
    engaged: [Mode; SUBSYSTEMS],
    outbox: Outbox,
    valves: Arc<ValvePanel>,
    /// Tableaux des vannes reçus (voir [`Plant::valves_reads`]).
    valves_reads: u64,
    temp_rate: RateEstimator,
    /// Vitesse du jeu lue au cycle précédent.
    last_speed: Option<f64>,
    pause: PauseDetector,
    sleep: SleepWatch,
    game_clock: GameClock,
    loops: plant::LoopTracker,
    city: city::CityWatch,
    rod_banks: cells::BankTracker,
    phase: phase::PhaseTracker,
    safety: safety::SafetyLoop,
    rods: reactor::RodsLoop,
    boron: reactor::BoronLoop,
    primary: primary::PrimaryLoop,
    pressurizer: primary::PressurizerLoop,
    steam_gen: secondary::SteamGenLoop,
    turbine: turbine::TurbineLoop,
    condenser: condenser::CondenserLoop,
    grid: grid::GridLoop,
    components: components::ComponentTracker,
    core: core_model::CoreTracker,
    core_target: core_target::CoreTargetLoop,
    pump_speed: pump_speed::PumpSpeedLoop,
    xenon: xenon::XenonForecaster,
    capacity: capacity::CapacityTracker,
    maintenance: maintenance::Maintenance,
    journal: VecDeque<JournalEntry>,
    last_plant: Option<Plant>,
    last_subsystems: Vec<SubsystemReport>,
    last_alerts: Vec<Alert>,
    last_key: KeyValues,
    game_paused: bool,
    link_ok: bool,
    commands_sent: u64,
}

impl Default for Pilot {
    fn default() -> Self {
        Self::new()
    }
}

impl Pilot {
    pub fn new() -> Self {
        Self {
            clock: 0.0,
            engaged: [Mode::Manual; SUBSYSTEMS],
            outbox: Outbox::default(),
            valves: Arc::default(),
            valves_reads: 0,
            temp_rate: RateEstimator::default(),
            last_speed: None,
            pause: PauseDetector::default(),
            sleep: SleepWatch::default(),
            game_clock: GameClock::default(),
            loops: plant::LoopTracker::default(),
            city: city::CityWatch::default(),
            rod_banks: cells::BankTracker::default(),
            phase: phase::PhaseTracker::default(),
            safety: safety::SafetyLoop::default(),
            rods: reactor::RodsLoop::default(),
            boron: reactor::BoronLoop::default(),
            primary: primary::PrimaryLoop::default(),
            pressurizer: primary::PressurizerLoop::default(),
            steam_gen: secondary::SteamGenLoop::default(),
            turbine: turbine::TurbineLoop::default(),
            condenser: condenser::CondenserLoop::default(),
            grid: grid::GridLoop::default(),
            components: components::ComponentTracker::default(),
            core: core_model::CoreTracker::default(),
            core_target: core_target::CoreTargetLoop::default(),
            pump_speed: pump_speed::PumpSpeedLoop::default(),
            xenon: xenon::XenonForecaster::default(),
            capacity: capacity::CapacityTracker::default(),
            maintenance: maintenance::Maintenance::default(),
            journal: VecDeque::new(),
            last_plant: None,
            last_subsystems: Vec::new(),
            last_alerts: Vec::new(),
            last_key: KeyValues::default(),
            game_paused: false,
            link_ok: false,
            commands_sent: 0,
        }
    }

    /// Pilote qui reprend les mesures des composants enregistrées (`data/composants.json`).
    pub fn with_components(book: ComponentBook, file_message: Option<String>) -> Self {
        let mut pilot = Self::new();
        pilot.components = components::ComponentTracker::with_book(book);
        pilot.components.set_file_message(file_message);
        pilot
    }

    /// Reprend le modèle du cœur enregistré (`data/modele_coeur.json`).
    pub fn with_core_model(mut self, model: CoreModel, file_message: Option<String>) -> Self {
        self.core = core_model::CoreTracker::with_model(model);
        self.core.set_file_message(file_message);
        self
    }

    /// Prend la suite d'un autre pilote (mise à jour). Les modes et l'ordre au cœur arrivent par les
    /// réglages (voir [`Handover::apply`]).
    pub fn with_handover(mut self, handover: &Handover) -> Self {
        if handover.from_power {
            self.phase = phase::PhaseTracker::from_power();
        }
        self.core_target = core_target::CoreTargetLoop::resume(handover.core_due);
        self.with_maintenance(handover.maintenance_job())
    }

    /// Reprend une maintenance en cours.
    pub fn with_maintenance(mut self, job: Option<maintenance::Job>) -> Self {
        self.maintenance = maintenance::Maintenance::resume(job);
        self
    }

    pub fn maintenance_job(&self) -> Option<&maintenance::Job> {
        self.maintenance.job()
    }

    /// Modèle du cœur à enregistrer (voir [`core_model::CoreTracker::to_save`]).
    pub fn core_model_to_save(&mut self, periodic_due: bool) -> Option<CoreModel> {
        self.core.to_save(periodic_due)
    }

    /// Ce que le pilote sait du cœur.
    pub fn core_model(&self) -> &CoreModel {
        self.core.model()
    }

    /// Où va le xénon, et si les barres suffiront (voir [`xenon`]).
    pub fn xenon_forecast(&self) -> &xenon::Forecast {
        self.xenon.forecast()
    }

    /// Résultat de la dernière écriture de `data/modele_coeur.json` (`None` : tout va bien).
    pub fn core_model_file_message(&mut self, message: Option<String>) {
        self.core.set_file_message(message);
    }

    /// Mesures des composants à enregistrer (voir [`components::ComponentTracker::to_save`]).
    pub fn components_to_save(&mut self, periodic_due: bool) -> Option<ComponentBook> {
        self.components.to_save(periodic_due)
    }

    /// Facteurs des composants en service (1 = comme à la référence).
    pub fn component_factors(&self) -> Factors {
        self.components.factors()
    }

    /// Ce que le pilote a appris des composants.
    pub fn components_book(&self) -> &ComponentBook {
        self.components.book()
    }

    /// Résultat de la dernière écriture de `data/composants.json` (`None` : tout va bien).
    pub fn components_file_message(&mut self, message: Option<String>) {
        self.components.set_file_message(message);
    }

    /// Dernier état des vannes lu dans VALVE_PANEL_JSON.
    pub fn set_valves(&mut self, valves: ValvePanel) {
        self.valves = Arc::new(valves);
        self.valves_reads += 1;
    }

    pub fn is_engaged(&self, s: Subsystem) -> bool {
        self.engaged[s.index()] != Mode::Manual
    }

    /// Mode voulu par le joueur, sauf si la maintenance suspend cet élément.
    fn wanted_mode(&self, sub: Subsystem, settings: &Settings) -> Mode {
        if self.maintenance.holds(sub) { Mode::Manual } else { settings.modes.get(sub) }
    }

    /// Un cycle de régulation. `dt_wall` : temps réel écoulé depuis la lecture précédente (s).
    ///
    /// Tous les automatismes comptent en temps de jeu : `dt` = temps réel × vitesse du jeu
    /// (GAME_SIM_SPEED), si bien qu'à ×3 une rampe, une intégrale ou une attente de 60 s durent
    /// 60 s de jeu, comme à ×1. En pause, `dt` est nul : tout est gelé.
    pub fn step(&mut self, values: &Values, settings: &Settings, dt_wall: f64) -> Vec<Command> {
        self.link_ok = true;
        let mut plant = Plant::from_values(values, &self.valves, settings.commands.rods_100_is_inserted);
        plant.valves_reads = self.valves_reads;
        // Pause : le jeu l'annonce (GAME_SIM_SPEED = 0) ; à défaut, des valeurs figées depuis 2 s.
        let frozen = self.pause.update(values, dt_wall);
        self.game_paused = plant.sim_speed == Some(0.0) || frozen;

        let gap = dt_wall > MAX_GAP_S;
        if gap {
            // Longue coupure : chaque automatisme repart sans à-coup des valeurs actuelles.
            self.engaged = [Mode::Manual; SUBSYSTEMS];
            self.temp_rate.reset();
        }
        // Si la vitesse a changé entre deux lectures, on prend la moyenne des deux.
        let speed_now = plant.sim_speed.unwrap_or(1.0);
        let speed_before = self.last_speed.unwrap_or(speed_now);
        self.last_speed = Some(speed_now);
        let elapsed = dt_wall.max(0.0) * 0.5 * (speed_before + speed_now);
        let dt = if self.game_paused || gap { 0.0 } else { elapsed };
        self.clock += dt;
        let asleep = self.sleep.update(&plant, elapsed, self.clock);
        // Circuits en service (pompes allumées par le joueur, turbine, GV sous pression).
        self.loops.update(&mut plant, self.clock);
        // Bancs de barres qui suivent les ordres, et position de ceux que le pilote conduit.
        self.rod_banks.update(&mut plant, self.clock);
        // Un circuit en maintenance n'est plus conduit par les automatismes.
        self.maintenance.prepare(&mut plant, settings, self.clock);
        plant.city_idle = self.city.update(&plant, self.clock);
        let plant = plant;
        // Capacité de la centrale (puissance installée, alternateurs, circuits, bancs) : les réglages en
        // MW des automatismes y sont rapportés.
        let capacity = self.capacity.update(&plant, settings, self.clock).clone();
        let temp_rate = self.temp_rate.update(plant.core_temp, dt);
        let secs_per_game_minute = self.game_clock.update(plant.time_stamp, self.clock);
        // Température visée : celle du joueur, ou celle qu'il faut pour la vapeur du moment.
        let pumps_mode = self.wanted_mode(Subsystem::Primary, settings);
        let pumps_led = settings.primary.auto && pumps_mode == Mode::Auto;
        let past = self.components.factors();
        let turbines_led = self.is_engaged(Subsystem::Turbine) && settings.turbine.bypass_control;
        let situation = core_target::Situation {
            core_held: self.is_engaged(Subsystem::Rods) && self.rods.holds_production(),
            loaded: std::array::from_fn(|i| turbines_led && self.turbine.unit_step(i) == TurbineStep::Loaded),
            wanted_mw: self.turbine.wanted_mw(),
            all_out: self.turbine.total_demand_setpoint().is_some(),
            asleep,
            temp_rate,
            pump_speed: std::array::from_fn(|i| pumps_led.then(|| pump_speed::usual(i, &plant, settings, &past))),
        };
        let core_target = self.core_target.update(&plant, settings, &self.last_key.phase, situation, dt, self.clock);
        let upkeep = self.maintenance.upkeep(&plant);
        let phase = self.phase.update(&plant, settings, core_target.now, self.clock, temp_rate, upkeep);

        let mut alerts = Vec::new();
        // Composants améliorés : mesures et facteurs, avant les automatismes qui s'en servent.
        let factors = self.components.update(&plant, settings, dt, self.clock, &mut alerts);
        // Vitesse des pompes primaires, une fois connue la température du cœur.
        let law = self.core_target.law();
        let pump_speeds =
            self.pump_speed.update(pumps_mode != Mode::Manual, &plant, settings, &factors, &phase, situation, &core_target, law, self.clock);
        // Modèle du cœur : appris à chaque lecture, même cœur sur OFF.
        let core = self.core.update(&plant, settings, dt, self.clock).clone();
        if let Some(message) = self.core.file_message() {
            alerts.push(Alert { level: Level::Warning, subsystem: Subsystem::Rods, message: Text::raw(message) });
        }
        // Prévision du xénon : refaite même bore sur OFF, elle informe sans rien commander.
        let forecast = self.xenon.update(&plant, &core, settings, &phase, dt, self.clock, secs_per_game_minute).clone();

        let boron_dose = reactor::shutdown_dose(settings, &forecast);

        // Changements de mode. En quittant AUTO, on arrête pour de vrai ce qui ne doit pas continuer
        // seul (injection de bore, vannes ouvertes). En entrant en ESSAI ou en AUTO, l'automatisme
        // repart des valeurs actuelles du jeu (sans à-coup, même après un essai).
        // Centrale en maintenance : les automatismes sont suspendus de la même façon.
        for sub in Subsystem::ALL {
            let want = self.wanted_mode(sub, settings);
            let was = self.engaged[sub.index()];
            if want != was {
                self.outbox.forget(sub);
                if was == Mode::Auto {
                    let mut ctx = Ctx {
                        plant: &plant,
                        settings,
                        dt,
                        clock: self.clock,
                        temp_rate,
                        factors,
                        core: &core,
                        core_target: &core_target,
                        pump_speeds: &pump_speeds,
                        capacity: &capacity,
                        cooling: false,
                        asleep,
                        boron_dose,
                        quench: None,
                        out: &mut self.outbox,
                        alerts: &mut alerts,
                    };
                    disengage(sub, &mut self.safety, &mut self.boron, &mut self.pressurizer, &mut self.steam_gen, &mut self.condenser, &mut self.grid, &mut ctx);
                }
                if want != Mode::Manual {
                    self.engage(sub, &plant, settings);
                }
                self.engaged[sub.index()] = want;
            }
        }
        // Les commandes de sortie d'AUTO partent toujours.
        let mut commands = self.outbox.take();

        let modes = self.engaged;
        let held: [bool; SUBSYSTEMS] = Subsystem::ALL.map(|sub| self.maintenance.holds(sub));
        let e: [bool; SUBSYSTEMS] = modes.map(|m| m != Mode::Manual);
        let mut ctx =
            Ctx {
                plant: &plant,
                settings,
                dt,
                clock: self.clock,
                temp_rate,
                factors,
                core: &core,
                core_target: &core_target,
                pump_speeds: &pump_speeds,
                capacity: &capacity,
                cooling: false,
                asleep,
                boron_dose,
                quench: None,
                out: &mut self.outbox,
                alerts: &mut alerts,
            };
        let (overrides, safety_report) = self.safety.step(&mut ctx, e[Subsystem::Safety.index()]);
        // Une sécurité en ESSAI ne bride pas pour de vrai un automatisme en AUTO.
        let overrides_for = |sub: Subsystem| {
            if modes[Subsystem::Safety.index()] == Mode::Trial && modes[sub.index()] == Mode::Auto {
                safety::Overrides::default()
            } else {
                overrides.clone()
            }
        };
        self.rods.cold_needed = self.maintenance.needs_cold_core();
        let rods_report = self.rods.step(&mut ctx, e[Subsystem::Rods.index()], &phase, &overrides_for(Subsystem::Rods));
        ctx.cooling = e[Subsystem::Rods.index()] && self.rods.cooling();
        ctx.quench = self.rods.quench_dose(settings, &plant);
        let core_stable = temp_rate.is_some_and(|r| r.abs() <= settings.boron.max_temp_rate) && !self.rods.is_waiting();
        let boron_report =
            self.boron.step(&mut ctx, e[Subsystem::Boron.index()], &phase, core_stable, &overrides_for(Subsystem::Boron), &forecast);
        let primary_report = self.primary.step(&mut ctx, e[Subsystem::Primary.index()]);
        let pressurizer_report = self.pressurizer.step(&mut ctx, e[Subsystem::Pressurizer.index()]);
        let steam_gen_report =
            self.steam_gen.step(&mut ctx, e[Subsystem::SteamGen.index()], &phase, &overrides_for(Subsystem::SteamGen));
        let core_program = if e[Subsystem::Rods.index()] { self.rods.program() } else { None };
        let turbine_report = self.turbine.step(&mut ctx, e[Subsystem::Turbine.index()], &phase, core_program);
        let condenser_report = self.condenser.step(&mut ctx, e[Subsystem::Condenser.index()], &phase);
        let grid_report = self.grid.step(
            &mut ctx,
            e[Subsystem::Grid.index()],
            modes[Subsystem::Grid.index()] == Mode::Trial,
            self.turbine.total_demand_seen(),
        );
        self.maintenance.step(&mut ctx, core_program);
        // Mode sous lequel partent les commandes : celui du joueur pour un automatisme suspendu.
        let modes: [Mode; SUBSYSTEMS] = std::array::from_fn(|i| if held[i] { settings.modes.0[i] } else { modes[i] });

        for (sub, key) in self.outbox.take_ineffective() {
            if modes[sub.index()] == Mode::Trial {
                continue; // En ESSAI, rien n'est envoyé : normal que rien ne change.
            }
            alerts.push(Alert {
                level: Level::Warning,
                subsystem: sub,
                message: text!("Commande « {key} » sans effet après {} essais : vérifie dans le jeu", outbox::MAX_ATTEMPTS),
            });
        }
        if self.game_paused && settings.modes.any_active() {
            let message = if plant.sim_speed == Some(0.0) {
                text!("Jeu en pause : régulation gelée jusqu'à la reprise")
            } else {
                text!("Valeurs figées depuis 2 s (jeu en pause ?) : régulation suspendue")
            };
            alerts.push(Alert { level: Level::Info, subsystem: Subsystem::Safety, message: message.into() });
        }

        self.last_subsystems = vec![
            safety_report,
            rods_report,
            boron_report,
            primary_report,
            pressurizer_report,
            steam_gen_report,
            turbine_report,
            condenser_report,
            grid_report,
        ];
        for rep in &mut self.last_subsystems {
            if held[rep.subsystem.index()] && settings.modes.get(rep.subsystem) != Mode::Manual {
                rep.state = LoopState::Held(self.maintenance.held_reason());
            }
        }
        alerts.sort_by(|a, b| b.level.cmp(&a.level));
        alerts.dedup();
        self.last_alerts = alerts;
        self.last_key = KeyValues {
            power_mw: plant.power_mw(),
            demand_mw: plant.demand_mw,
            city_idle: plant.city_idle,
            total_demand: self.turbine.total_demand_gauge(),
            total_demand_check: self.turbine.total_demand_check(),
            core_temp: plant.core_temp,
            core_temp_target: core_target.goal,
            core_temp_due: core_target.now,
            pump_speeds: pump_speeds.target,
            pressurizer_pressure: plant.pressurizer_pressure,
            pressurizer_operative: plant.pressurizer_operative,
            boron_ppm: plant.boron_ppm,
            vacuum: plant.condenser.vacuum,
            condenser_ready: self.condenser.ready(),
            rods_extraction: plant.rods_extraction,
            rods_game: plant.rods_game,
            cells: plant.cell_gauges(),
            xenon: plant.xenon,
            xenon_forecast: self.xenon.forecast().outlook.map(|o| o.level()),
            boron_chosen: self.xenon.forecast().boron.is_some(),
            temp_rate,
            secs_per_game_minute,
            sim_speed: plant.sim_speed,
            game_alarms: plant.game_alarms.clone(),
            phase,
            core_program,
            core_waits_for_breaker: core_program == Some(CoreProgram::Stop) && self.rods.waits_for_breaker(),
            breakers_to_open: self.turbine.breakers_to_open(),
            core_cold: self.rods.core_cold(&plant),
            still_lit: self.rods.still_lit(),
            core_cold_temp: plant.cold_temp(),
            turbine_tripped: e[Subsystem::Turbine.index()] && self.turbine.tripped(),
            grid: self.grid.gauge(),
            gauges: Gauges::read(&plant, settings, &factors),
        };
        self.last_plant = Some(plant);
        for mut command in self.outbox.take() {
            command.trial = modes[command.subsystem.index()] == Mode::Trial;
            // Une commande d'essai ne remplace jamais une vraie commande de sortie d'AUTO.
            if !command.trial {
                commands.retain(|c| c.key != command.key);
            }
            commands.push(command);
        }
        commands
    }

    /// Note le résultat d'une commande dans le journal.
    pub fn record(&mut self, command: &Command, value_text: String, outcome: Outcome) {
        match &outcome {
            Outcome::Failed(_) => self.outbox.forget_key(&command.key),
            Outcome::Sent => self.commands_sent += 1,
            Outcome::DryRun => {}
        }
        self.journal.push_front(JournalEntry {
            at: Instant::now(),
            subsystem: command.subsystem,
            variable: command.variable.clone(),
            value: value_text,
            outcome,
        });
        self.journal.truncate(JOURNAL_LEN);
    }

    /// La lecture du jeu a échoué : plus aucune commande ; au retour, chaque automatisme repart
    /// sans à-coup des valeurs du moment.
    pub fn link_lost(&mut self, settings: &Settings) {
        self.link_ok = false;
        self.engaged = [Mode::Manual; SUBSYSTEMS];
        self.outbox.forget_all();
        self.temp_rate.reset();
        self.last_alerts.retain(|a| a.subsystem != Subsystem::Safety || a.level != Level::Critical);
        if settings.modes.any_auto() {
            self.last_alerts.insert(
                0,
                Alert {
                    level: Level::Critical,
                    subsystem: Subsystem::Safety,
                    message: text!("Liaison avec le jeu perdue : aucune commande envoyée, le jeu garde les dernières consignes"),
                },
            );
        }
    }

    /// Fermeture du pilote : comme un passage de tout en MANUEL (arrêt des injections de bore,
    /// fermeture des vannes ouvertes par le pilote). Rien pour les sous-systèmes en ESSAI.
    pub fn shutdown(&mut self, settings: &Settings) -> Vec<Command> {
        let Some(plant) = self.last_plant.take() else { return Vec::new() };
        let mut alerts = Vec::new();
        let core = self.core.view().clone();
        let capacity = self.capacity.capacity().clone();
        let core_target = CoreTarget { goal: settings.rods.target_temp, now: settings.rods.target_temp, ..CoreTarget::default() };
        let pump_speeds = PumpSpeeds::default();
        for sub in Subsystem::ALL {
            if self.engaged[sub.index()] == Mode::Auto {
                self.outbox.forget(sub);
                let mut ctx = Ctx {
                    plant: &plant,
                    settings,
                    dt: 0.0,
                    clock: self.clock,
                    temp_rate: None,
                    factors: self.components.factors(),
                    core: &core,
                    core_target: &core_target,
                    pump_speeds: &pump_speeds,
                    capacity: &capacity,
                    cooling: false,
                    asleep: false,
                    boron_dose: settings.boron.shutdown_ppm,
                    quench: None,
                    out: &mut self.outbox,
                    alerts: &mut alerts,
                };
                disengage(sub, &mut self.safety, &mut self.boron, &mut self.pressurizer, &mut self.steam_gen, &mut self.condenser, &mut self.grid, &mut ctx);
            }
            self.engaged[sub.index()] = Mode::Manual;
        }
        let mut ctx = Ctx {
            plant: &plant,
            settings,
            dt: 0.0,
            clock: self.clock,
            temp_rate: None,
            factors: self.components.factors(),
            core: &core,
            core_target: &core_target,
            pump_speeds: &pump_speeds,
            capacity: &capacity,
            cooling: false,
            asleep: false,
            boron_dose: settings.boron.shutdown_ppm,
            quench: None,
            out: &mut self.outbox,
            alerts: &mut alerts,
        };
        self.maintenance.stop_pumps(&mut ctx);
        self.outbox.take()
    }

    /// Étape de la procédure d'une turbine (affichage, tests).
    pub fn turbine_step(&self, i: usize) -> TurbineStep {
        self.turbine.unit_step(i)
    }

    /// Événement « Demande totale » du jeu repéré en cours, et consigne de la centrale pendant celui-ci.
    pub fn total_demand(&self) -> (bool, Option<f64>) {
        (self.turbine.total_demand_seen(), self.turbine.total_demand_setpoint())
    }

    /// Capacité de la centrale lue dans le jeu à la dernière lecture.
    pub fn capacity(&self) -> &PlantCapacity {
        self.capacity.capacity()
    }

    /// Horloge du pilote, en secondes de jeu (gelée pendant la pause).
    pub fn clock(&self) -> f64 {
        self.clock
    }

    /// Dernier tableau des vannes reçu (le même `Arc` tant qu'il n'a pas été relu).
    pub fn valves(&self) -> Arc<ValvePanel> {
        Arc::clone(&self.valves)
    }

    /// Mode appliqué à chaque sous-système lors du dernier cycle.
    pub fn engaged_modes(&self) -> Modes {
        Modes(self.engaged)
    }

    /// État des PID des automatismes en service (ESSAI ou AUTO), pour le journal complet.
    pub fn pid_snapshots(&self) -> Vec<(String, PidSnapshot)> {
        let mut out = Vec::new();
        if self.is_engaged(Subsystem::Rods) {
            self.rods.pids(&mut out);
        }
        if self.is_engaged(Subsystem::SteamGen) {
            self.steam_gen.pids(&mut out);
        }
        if self.is_engaged(Subsystem::Turbine) {
            self.turbine.pids(&mut out);
        }
        if self.is_engaged(Subsystem::Condenser) {
            self.condenser.pids(&mut out);
        }
        out
    }

    pub fn report(&self) -> PilotReport {
        PilotReport {
            subsystems: self.last_subsystems.clone(),
            alerts: self.last_alerts.clone(),
            journal: self.journal.iter().take(120).cloned().collect(),
            game_paused: self.game_paused,
            link_ok: self.link_ok,
            key: self.last_key.clone(),
            commands_sent: self.commands_sent,
            components: self.components.report(),
            maintenance: self.maintenance.report().clone(),
        }
    }

    fn engage(&mut self, sub: Subsystem, plant: &Plant, settings: &Settings) {
        match sub {
            Subsystem::Safety => self.safety.engage(),
            Subsystem::Rods => self.rods.engage(plant),
            Subsystem::Boron => self.boron.engage(),
            Subsystem::Primary => self.primary.engage(plant),
            Subsystem::Pressurizer => self.pressurizer.engage(),
            Subsystem::SteamGen => self.steam_gen.engage(plant, settings),
            Subsystem::Turbine => self.turbine.engage(plant, settings),
            Subsystem::Condenser => self.condenser.engage(plant),
            Subsystem::Grid => self.grid.engage(),
        }
    }

}

/// Passage en MANUEL : arrête ce qui ne doit pas continuer sans surveillance (injection de bore,
/// vannes et évents ouverts par le pilote, banc de résistances coupé pour un réarmement). Les autres
/// automatismes laissent simplement leurs dernières consignes au jeu.
#[allow(clippy::too_many_arguments)]
fn disengage(
    sub: Subsystem,
    safety: &mut safety::SafetyLoop,
    boron: &mut reactor::BoronLoop,
    pressurizer: &mut primary::PressurizerLoop,
    steam_gen: &mut secondary::SteamGenLoop,
    condenser: &mut condenser::CondenserLoop,
    grid: &mut grid::GridLoop,
    ctx: &mut Ctx,
) {
    match sub {
        Subsystem::Safety => safety.disengage(ctx),
        Subsystem::Boron => boron.disengage(ctx),
        Subsystem::Pressurizer => pressurizer.disengage(ctx),
        Subsystem::SteamGen => steam_gen.disengage(ctx),
        Subsystem::Condenser => condenser.disengage(ctx),
        Subsystem::Grid => grid.disengage(ctx),
        Subsystem::Rods | Subsystem::Primary | Subsystem::Turbine => {}
    }
}

/// Vitesse d'une turbine, en tours par minute.
pub fn show_rpm(value: Option<f64>) -> Text {
    value.map_or(Text::raw("—"), |rpm| text!("{rpm:.0} tr/min"))
}

/// Affiche une valeur optionnelle avec `decimals` décimales et une unité.
pub fn show(value: Option<f64>, decimals: usize, unit: &str) -> Text {
    match value {
        Some(v) if unit.is_empty() => Text::raw(format!("{v:.decimals$}")),
        // L'espace avant « % » dépend de la langue.
        Some(v) if unit == "%" => {
            let number = format!("{v:.decimals$}");
            text!("{number} %")
        }
        Some(v) => Text::raw(format!("{v:.decimals$} {unit}")),
        None => Text::raw("—"),
    }
}
