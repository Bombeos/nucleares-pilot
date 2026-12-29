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
//! Le jeu refuse la réparation d'un composant qui n'est pas dans l'état voulu et la fait échouer si cet
//! état change en route : ce que le pilote a arrêté est donc tenu arrêté. Un élément remis sur OFF n'est
//! plus commandé, son étape est laissée au joueur. Les réparations elles-mêmes se commandent dans le
//! jeu, tout comme le chauffage du pressuriseur, les transformateurs et les disjoncteurs.

use serde::{Deserialize, Serialize};

use super::outbox::ValveAction;
use super::plant::{BANKS, FUEL_BAYS, LOOP_STEAM_BAR, LOOPS, Plant};
use super::settings::{MaintenanceTarget, Mode, Settings, Subsystem};
use super::wear::{Wear, WearReport};
use super::{CoreProgram, Ctx, DriftWatch, Level, condenser, grid, primary, reactor, secondary, turbine};
use crate::lang::{Joined, Text, text};
use crate::pid::ramp;

/// Température du cœur sous laquelle le jeu accepte les réparations en difficulté avancée
/// (GAME_DIFFICULTY à 2 ou plus) ; sinon, celle du cœur froid.
const COLD_CORE_ADVANCED: f64 = 130.0;
/// Barres enfoncées à fond, à la précision de la mesure (% d'extraction).
const RODS_IN: f64 = 1.0;
/// Une vanne réglable ou une consigne sous cette ouverture est fermée (%).
const SHUT: f64 = 1.0;
/// Une pompe sous cette vitesse est arrêtée (%).
const PUMP_STILL: f64 = 0.1;
/// Vitesse maximale (tr/min) d'un alternateur que le jeu laisse réparer.
const ALTERNATOR_RPM: f64 = 10.0;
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
/// Un GV sous ce niveau est vide (%).
const SG_EMPTY: f64 = 1.0;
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
const CORE_MODE: &str = "CORE_OPERATION_MODE";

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
    /// GV déjà vidés : leur purge est refermée, elle ne rouvre pas.
    pub drained: Vec<usize>,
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
}

impl Job {
    fn new(target: MaintenanceTarget, stage: Stage) -> Self {
        Self { target, stage, changes: Changes::default(), isolated: false }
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
}

/// Un composant dans le tableau d'entretien.
#[derive(Debug, Clone, PartialEq)]
pub struct ServiceRow {
    pub name: Text,
    pub wear: Option<Wear>,
    /// Ce qui manque pour que le jeu accepte de le réparer ; `None` : il est prêt.
    pub missing: Option<Text>,
}

#[derive(Debug, Clone, Default)]
pub struct MaintenanceReport {
    pub job: Option<Job>,
    pub steps: Vec<Step>,
    /// Toutes les étapes sont faites : le joueur peut réparer.
    pub ready: bool,
    pub rows: Vec<ServiceRow>,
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

/// Barres au fond, combustible éteint et refroidi.
fn core_ready(p: &Plant) -> bool {
    p.rods_extraction.is_some_and(|x| x <= RODS_IN)
        && p.service.core_lit != Some(true)
        && p.core_temp.is_some_and(|t| t <= cold_limit(p))
}

fn valve_shut(p: &Plant, name: &str) -> Option<bool> {
    p.valves.get(name).map(|v| v.closed == Some(true) || v.position <= 0.5)
}
fn valve_open(p: &Plant, name: &str) -> Option<bool> {
    p.valves.get(name).map(|v| v.opened == Some(true) || v.position >= 99.5)
}
fn shut(opening: Option<f64>) -> bool {
    opening.is_none_or(|x| x <= SHUT)
}

/// Le jeu ne laisse réparer une pompe qu'à vitesse nulle. À 0 % demandé, il l'annonce arrêtée.
fn stopped(running: bool, speed: Option<f64>) -> bool {
    !running && speed.is_none_or(|x| x <= PUMP_STILL) || speed.is_some_and(|x| x <= PUMP_STILL)
}
fn primary_off(p: &Plant, i: usize) -> bool {
    stopped(p.primary[i].running(), p.primary[i].speed)
}
fn sg_pump_off(p: &Plant, i: usize) -> bool {
    stopped(p.loops[i].pump_running(), p.loops[i].pump_speed)
}

/// Circuits couplés au réseau autres que `i`.
fn others_coupled(p: &Plant, i: usize) -> bool {
    (0..LOOPS).any(|j| j != i && p.loops[j].turbine_installed && p.loops[j].coupled)
}

/// Ce qui empêche de retirer le circuit `i` ; `None` : possible.
fn loop_refusal(p: &Plant, i: usize) -> Option<Text> {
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

fn sg_isolated(p: &Plant, i: usize) -> Option<bool> {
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
        self.steps.push(Step { label, subsystem: sub, state });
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
    stuck: [DriftWatch; LOOPS],
    /// Vannes de dépressurisation ouvertes.
    venting: bool,
    /// Horloge du jeu (min) à la dernière production.
    last_energy: Option<f64>,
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
            && self.job.as_ref().is_some_and(|j| j.target == MaintenanceTarget::Plant && j.stage != Stage::Stopping)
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

    /// Avant les automatismes : demande du joueur, puis circuits retirés de leur conduite.
    pub fn prepare(&mut self, plant: &mut Plant, settings: &Settings, clock: f64) {
        let request = settings.maintenance.request;
        if self.last_request.replace(request.seq).is_some_and(|seq| seq != request.seq) {
            self.handle(request.target, plant, clock);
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
                    job.changes.primary_pumps.push(i);
                }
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
        if self.notice.as_ref().is_some_and(|(_, until)| ctx.clock > *until) {
            self.notice = None;
        }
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
        let ready = self.job.as_ref().is_some_and(|j| j.stage == Stage::Securing) && steps.iter().all(|s| s.state == StepState::Done);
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
        self.report = MaintenanceReport {
            steps,
            ready,
            rows: service_rows(p),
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
        self.drive_pump(ctx, i, ctx.settings.primary.speed, rate);
        let dead = !pump.running() && self.pump_sp[i].is_some_and(|sp| sp >= PUMP_ORDER_MIN);
        if self.stuck[i].check(dead, ctx.clock, PUMP_START_S) {
            return StepState::Player(text!("mets l'interrupteur de la pompe primaire {} sur marche", i + 1));
        }
        StepState::Doing(text!("pompe {} à {:.0} %", i + 1, self.pump_sp[i].unwrap_or(0.0)))
    }

    fn pump_restarted(&self, ctx: &Ctx, i: usize) -> bool {
        let pump = &ctx.plant.primary[i];
        !pump.installed || pump.running() && pump.ordered.is_some_and(|x| x >= ctx.settings.primary.speed - 1.0)
    }

    fn secure_plant(&mut self, run: &mut Run, job: &mut Job, program: Option<CoreProgram>) -> bool {
        let p = run.ctx.plant;
        let s = run.ctx.settings;
        let options = &s.maintenance;
        let installed: Vec<usize> = (0..LOOPS).filter(|&i| p.loops[i].installed).collect();
        let limit = cold_limit(p);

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
        if p.rods_extraction.is_some_and(|x| x > RODS_IN) || p.service.core_lit == Some(true) {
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
        if options.depressurize {
            self.depressurize(run, job);
        }
        if options.drain {
            drain(run, job, &installed);
        }
        if options.lift_fuel {
            let lowered: Vec<usize> = (0..FUEL_BAYS).filter(|&i| p.service.bays[i].lowered()).collect();
            run.step(text!("Combustible remonté"), Subsystem::Rods, lowered.is_empty(), |ctx| {
                for &i in &lowered {
                    note(&mut job.changes.fuel_bays, i);
                    let clock = ctx.clock;
                    ctx.out.state(Subsystem::Rods, &bay_var(i), "UNLOAD", Some(false), clock);
                }
                StepState::Doing(text!("{} emplacement(s) à remonter", lowered.len()))
            });
        }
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
        self.reopen_valves(run, job);
        run.step(text!("Cœur en mode NOMINAL"), Subsystem::Rods, p.service.mode_shutdown != Some(true), |ctx| {
            let clock = ctx.clock;
            ctx.out.state(Subsystem::Rods, CORE_MODE, "NOMINAL", Some(false), clock);
            in_progress()
        });
        // Un emplacement vidé ou rempli par le joueur entre-temps n'est plus l'affaire du pilote.
        job.changes.fuel_bays.retain(|&i| p.service.bays[i].raised());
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
        if !bays.is_empty() {
            run.step(text!("Combustible redescendu"), Subsystem::Rods, false, |ctx| {
                for &i in &bays {
                    if ctx.plant.service.bays[i].hatch_open != Some(true) && !bare.contains(&i) {
                        let clock = ctx.clock;
                        ctx.out.state(Subsystem::Rods, &bay_var(i), "LOAD", Some(false), clock);
                    }
                }
                if !bare.is_empty() {
                    StepState::Player(text!(
                        "installe les barres de contrôle avant que le combustible redescende : emplacement {}",
                        super::cells::numbers(bare.iter().copied())
                    ))
                } else if hatches.is_empty() {
                    in_progress()
                } else {
                    StepState::Player(text!("referme la trappe du combustible : emplacement {}", hatches.joined(", ")))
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
        !run.blocked
    }

    /// Referme ce que le pilote a ouvert et rouvre ce qu'il a fermé.
    fn reopen_valves(&mut self, run: &mut Run, job: &mut Job) {
        let p = run.ctx.plant;
        self.venting = false;
        job.changes.opened_valves.retain(|name| p.valves.get(name).is_some_and(|v| !ValveAction::Close.satisfied_by(v)));
        job.changes.closed_valves.retain(|name| valve_open(p, name) == Some(false));
        let (opened, closed) = (job.changes.opened_valves.clone(), job.changes.closed_valves.clone());
        let owner = |name: &str| {
            if [primary::SPRAY_VALVE, primary::VENT_VALVE].contains(&name) { Subsystem::Pressurizer } else { Subsystem::SteamGen }
        };
        run.step(text!("Vannes remises comme avant"), Subsystem::SteamGen, opened.is_empty() && closed.is_empty(), |ctx| {
            for name in &opened {
                valve(ctx, owner(name), name, ValveAction::Close);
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
        run.step(text!("Pompes des GV relancées"), Subsystem::SteamGen, pumps.is_empty(), |ctx| {
            let clock = ctx.clock;
            let mut dead = Vec::new();
            for &i in &pumps {
                ctx.out.number(Subsystem::SteamGen, &secondary::sg_pump_var(i), SG_PUMP_RESTART, 0.5, clock);
                if self.stuck[i].check(true, clock, PUMP_START_S) {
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
            self.stuck = Default::default();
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
        if run.ctx.settings.maintenance.drain {
            drain(run, job, &[i]);
        }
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

/// Vide les GV par leurs purges, puis les referme.
fn drain(run: &mut Run, job: &mut Job, loops: &[usize]) {
    let p = run.ctx.plant;
    let capacity = run.ctx.settings.steam_gen.capacity;
    for &i in loops {
        if p.sg_level(i, capacity).is_some_and(|x| x <= SG_EMPTY) {
            note(&mut job.changes.drained, i);
        }
    }
    let changes = &mut job.changes;
    let closed = |i: usize| {
        let name = secondary::drain_valve(i);
        !changes.opened_valves.contains(&name) || valve_shut(p, &name) != Some(false)
    };
    let done = loops.iter().all(|&i| changes.drained.contains(&i) && closed(i));
    let lowest = loops.iter().filter_map(|&i| p.sg_level(i, capacity)).fold(0.0, f64::max);
    run.step(text!("GV vidés"), Subsystem::SteamGen, done, |ctx| {
        for &i in loops {
            let name = secondary::drain_valve(i);
            if !changes.drained.contains(&i) {
                note(&mut changes.opened_valves, name.clone());
                valve(ctx, Subsystem::SteamGen, &name, ValveAction::Open);
            } else if changes.opened_valves.contains(&name) {
                release(ctx, Subsystem::SteamGen, &name);
            }
        }
        StepState::Doing(text!("niveau {}", super::show(Some(lowest), 0, "%")))
    });
}

/// Ce que le jeu exige pour réparer chaque composant, et ce qui manque encore.
fn service_rows(p: &Plant) -> Vec<ServiceRow> {
    let wear = p.valves.wear.as_ref();
    let mut rows = Vec::new();
    let mut row = |name: Text, built: Option<bool>, read: fn(&WearReport, usize) -> Wear, i: usize, missing: Option<Text>| {
        let wear = wear.map(|w| read(w, i)).filter(Wear::present);
        if wear.is_some() || built == Some(true) {
            rows.push(ServiceRow { name, wear, missing });
        }
    };
    let limit = cold_limit(p);
    let core = if p.service.core_lit == Some(true) || p.rods_extraction.is_some_and(|x| x > RODS_IN) {
        Some(text!("mets le cœur à l'arrêt"))
    } else if let Some(temp) = p.core_temp.filter(|t| *t > limit) {
        Some(text!("cœur à {temp:.0} °C, il faut {limit:.0} °C au plus"))
    } else if p.service.mode_shutdown == Some(false) {
        Some(text!("mets le cœur en mode SHUTDOWN"))
    } else {
        None
    };
    let running = |on: bool| on.then(|| text!("arrête-la"));
    let pump_on = |status: Option<i64>| status.is_some_and(super::plant::pump_running);

    row(text!("Cœur"), Some(true), |w, _| w.core, 0, core.clone());
    row(text!("Barres de contrôle"), Some(true), |w, _| w.rods, 0, core.clone());
    row(text!("Pressuriseur"), Some(true), |w, _| w.pressurizer, 0, core.clone());
    row(
        text!("Chauffage du pressuriseur"),
        None,
        |w, _| w.heaters,
        0,
        (p.service.heaters_on == Some(true)).then(|| text!("coupe-le sur place (chauffage et thermostat)")),
    );
    row(text!("Pompe d'injection de bore"), None, |w, _| w.dosing_pump, 0, running(pump_on(p.dosing_pump_status)));
    row(text!("Pompe de filtration du bore"), None, |w, _| w.filter_pump, 0, running(pump_on(p.filter_pump_status)));
    for i in 0..LOOPS {
        let (l, n) = (&p.loops[i], i + 1);
        row(text!("Pompe primaire {n}"), Some(p.primary[i].installed), |w, i| w.primary_pumps[i], i, running(!primary_off(p, i)));
        let valves = match sg_isolated(p, i) {
            Some(true) => None,
            Some(false) => Some(text!("ferme ses vannes d'eau et de sortie du cœur")),
            None => Some(text!("état de ses vannes illisible")),
        };
        row(text!("GV {n}"), Some(l.installed), |w, i| w.steam_gens[i], i, valves);
        row(text!("Pompe du GV {n}"), Some(l.installed), |w, i| w.secondary_pumps[i], i, running(!sg_pump_off(p, i)));
        // Le rapport donne une usure même à l'alternateur d'une turbine pas encore construite.
        if !l.turbine_installed && !wear.is_some_and(|w| w.turbines[i].present()) {
            continue;
        }
        row(text!("Turbine {n}"), Some(l.turbine_installed), |w, i| w.turbines[i], i, running(l.torque.is_some_and(|t| t > 0.0)));
        let spinning = l.rpm.filter(|r| *r > ALTERNATOR_RPM);
        row(
            text!("Alternateur {n}"),
            Some(l.turbine_installed),
            |w, i| w.alternators[i],
            i,
            spinning.map(|rpm| text!("tourne encore à {rpm:.0} tr/min, il faut {ALTERNATOR_RPM:.0} au plus")),
        );
    }
    let c = &p.condenser;
    row(text!("Condenseur"), Some(true), |w, _| w.condenser, 0, core.clone());
    row(text!("Pompe de circulation"), Some(true), |w, _| w.circulation_pump, 0, running(c.circ_active.or(c.circ_switch) == Some(true)));
    row(text!("Pompe à vide"), None, |w, _| w.vacuum_pump, 0, running(c.vacuum_pump_active == Some(true)));
    row(text!("Éjecteurs"), None, |w, _| w.ejector, 0, core);
    row(text!("Pompe d'appoint"), None, |w, _| w.makeup_pump, 0, running(c.makeup_active.or(c.makeup_switch) == Some(true)));
    for i in 0..BANKS {
        let bank = p.valves.resistor_banks.map(|b| b[i]);
        let connected = bank.is_some_and(|b| b.connected());
        row(
            text!("Banc de résistances {}", i + 1),
            Some(bank.is_some_and(|b| b.present())),
            |w, i| w.banks[i],
            i,
            connected.then(|| text!("débranche-le : danger de mort sous tension")),
        );
    }
    for (i, running) in p.service.diesels_running.iter().enumerate() {
        let on = *running == Some(true);
        row(text!("Groupe diesel {}", i + 1), None, |w, i| w.diesels[i], i, on.then(|| text!("arrête-le sur place")));
    }
    for i in 0..3 {
        row(text!("Transformateur {}", i + 1), None, |w, i| w.transformers[i], i, Some(text!("débranche-le sur place avant")));
    }
    rows
}
