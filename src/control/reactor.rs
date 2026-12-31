//! Réacteur et chimie du bore, en cascade.
//!
//! - Cœur ([`RodsLoop`]) : conduit les barres (RODS_ALL_POS_ORDERED) selon les procédures d'un REP
//!   adaptées au jeu. Le joueur garde les décisions : le pilote ne démarre et n'arrête le réacteur
//!   que sur son ordre (boutons de la carte du cœur), et ne redémarre jamais seul après un SCRAM.
//!
//!   Dans le jeu, le cœur n'a pas d'inertie neutronique : la chaleur produite (CORE_FACTOR) suit la
//!   position des barres d'un cycle de fission à l'autre (~0,8 s). Elle est nulle tant que les barres
//!   sont enfoncées au-delà de la position d'allumage (~96,5 % d'insertion chez l'auteur, quel que soit
//!   le bore), puis monte en ligne droite : 0,73 par % à 705 ppm. Le pilote apprend ces deux nombres
//!   ([`super::core_model`]) et raisonne en chaleur demandée : ses régulateurs disent combien de
//!   CORE_FACTOR il faut, le modèle dit où mettre les barres. Le même réglage marche donc avec ou sans
//!   bore, avec ou sans xénon, et le régulateur ne descend jamais dans la zone où les barres n'ont plus
//!   d'effet (c'est ce qui faisait le yo-yo du 2026-12-17 : barres de 95 à 97 %, cœur allumé un cycle,
//!   éteint le suivant).
//!   - **Arrêt** : le pilote ne touche pas aux barres et attend l'ordre « Démarrer ».
//!   - **Démarrage** : vérifications (une pompe primaire en marche, dose de bore prête si le bore est
//!     en AUTO), puis approche de la criticité : sortie rapide jusqu'un peu avant la position
//!     d'allumage prévue, puis approche fine (0,05 %/s) jusqu'à ce que le jeu annonce de la chaleur.
//!     Sans CORE_FACTOR, paliers et observation comme avant. Ensuite, montée en température : les
//!     barres tiennent une vitesse de chauffe, la consigne monte en rampe. Le profil de démarrage
//!     choisi sur la carte règle ces vitesses (chauffe à 0,25 °C/s en Lent, 0,5 en Moyen, 0,75 en
//!     Rapide), sans toucher à la limite anti-pic de puissance.
//!   - **Puissance** : PID sur la température du cœur. Comme les turbines prennent la vapeur demandée
//!     par le réseau, tenir la température revient à suivre la demande. Dès que la température est
//!     tenue, la chaleur est ramenée au plus juste ([`super::lowest_heat`]) : moins d'iode et de xénon.
//!   - **Mise à l'arrêt** : comme l'arrêt automatique du jeu (CAutocontrolApagado, lu le 27/12/2026).
//!     1. Les barres tiennent la température pendant que les turbines descendent à leur charge
//!        minimale et que le joueur les découple (le disjoncteur est en lecture seule dans l'API). Il
//!        peut passer cette attente ([`CoreOrder::Insert`]).
//!     2. Toutes les barres sont enfoncées d'un coup. Le pilote baissait avant la température en
//!        rampe, cœur allumé : 280 s de fission en plus pour rien (journal du 27/12). Refroidir vite
//!        n'abîme rien dans le jeu, et la chaleur résiduelle est faible devant celle que le cœur a
//!        gardée (≈ 9 °C sur 300 en difficulté normale).
//!     3. **Refroidissement** ([`CoreProgram::Cooldown`]), si l'option est cochée : pompes primaires,
//!        circulation du condenseur et contournement à fond ([`RodsLoop::cooling`], suivi par ces
//!        automatismes) jusqu'à ce que le jeu dise le cœur froid (CORE_TEMP_RESIDUAL, 55 °C). Le
//!        réacteur repasse alors en « Arrêt ». Après un SCRAM, le même ordre d'arrêt lance le
//!        refroidissement seul ; le pilote ne le fait jamais de lui-même (un cœur chaud redémarre plus
//!        vite), et [`CoreOrder::KeepHot`] l'arrête en route. Des barres usées peuvent laisser le cœur
//!        allumé même enfoncées à fond : le bore finit alors l'arrêt ([`super::quench`]).
//!
//!   Contre le « claquement » des barres : la chaleur demandée monte d'au plus 0,1 par s (le jeu
//!   compte un pic de puissance, qui fait produire plus d'iode puis de xénon, au-delà de +0,5 d'un
//!   cycle à l'autre), un nouvel ordre ne part que si la position voulue a bougé de plus de 0,1 %
//!   (0,2 % pour changer de sens), et pas plus d'une fois toutes les 3 s, sauf pour enfoncer franchement.
//! - Boucle lente ([`BoronLoop`]) : le bore suit la phase de conduite ([`super::phase`]), comme
//!   dans un REP. À l'arrêt, préborication jusqu'à la dose du démarrage. Au démarrage, dilution par
//!   à-coups tant que les barres sont hautes et que le cœur ne chauffe pas. En puissance stable, le bore
//!   va par petites doses au niveau qui fait tenir le cœur le plus longtemps ([`super::xenon`]).
//!   Réglage décoché, ou difficulté Avancée : dose fixe à l'arrêt (700 ppm par défaut), puis à-coups
//!   d'injection si les barres sont trop enfoncées (< 40 % d'extraction), de dilution si elles sont trop
//!   sorties (> 80 %), jusqu'au retour dans la plage idéale (60-70 % d'extraction, soit 30-40 %
//!   d'insertion) : c'est ce qui compense le xénon au fil des heures.
//!   Chaque à-coup est suivi d'une attente, pour laisser les barres compenser sans déstabiliser le
//!   cœur. En baisse de puissance, rien ; une fois les barres enfoncées à fond, reborication.
//!   **Borication d'urgence**, quelle que soit la phase (sauf à l'arrêt) : injection continue si le
//!   cœur dépasse le seuil d'alarme, ou si les barres sont au plancher du régulateur et que le cœur
//!   chauffe encore (trop chaud ou trop vite) ; c'est ce qui manquait lors de l'emballement du
//!   2026-12-17, où le bore attendait que la température se stabilise.
//!
//! Toutes les positions sont exprimées en % d'extraction (0 = barres enfoncées à fond). Dans le
//! jeu, 100 % = barres enfoncées : 40 % d'extraction = 60 % d'insertion affichée par le jeu.

use std::collections::VecDeque;

use crate::lang::{Joined, Text, text};
use super::cells;
use super::circulation;
use super::core_model::{Chemistry, CoreView, READING_LAG_S};
use super::lowest_heat::{self, LowestHeat};
use super::phase::{Phase, PhaseInfo, SHUTDOWN_EXTRACTION};
use super::plant::{FUEL_BAYS, PUMP_MIN_ORDER, Plant, pump_off_short, pump_running};
use super::quench::{Quench, StillLit};
use super::safety::Overrides;
use super::settings::{CoreOrder, CoreRequest, RodsSettings, Settings};
use super::xenon::Forecast;
use super::{Ctx, DriftWatch, Level, LoopState, Subsystem, SubsystemReport, show};
use crate::pid::{Pid, PidGains, PidSnapshot, SafeClamp, ramp};

pub const RODS_VAR: &str = "RODS_ALL_POS_ORDERED";
pub const DOSAGE_VAR: &str = "CHEM_BORON_DOSAGE_ORDERED_RATE";
pub const FILTER_VAR: &str = "CHEM_BORON_FILTER_ORDERED_SPEED";

/// Durée d'affichage d'un événement du cœur (arrêt imprévu, fin de mise à l'arrêt…), en s de jeu.
const NOTE_S: f64 = 120.0;
/// Montée en température : un retard du cœur sur la rampe est rattrapé en environ ce temps (s).
const CATCH_UP_S: f64 = 60.0;
/// Fin de la montée en température : le maintien prend le relais à moins de cet écart de la cible (°C).
const HEATUP_DONE: f64 = 1.0;
/// Les barres d'une cellule doivent rester à l'écart des autres ce temps (s de jeu) avant d'être signalées
/// (un ordre met une lecture à arriver).
const APART_S: f64 = 8.0;
/// Écart de position (%) au-delà duquel les barres d'une cellule sont dites plus sorties que les autres.
const APART: f64 = 1.0;
/// Barres au plancher du régulateur : le cœur est « hors de portée des barres » s'il dépasse sa
/// cible de plus de cet écart (°C), ou s'il chauffe plus vite que la limite de chauffe.
const FLOOR_HOT_MARGIN: f64 = 5.0;
/// Maintien à faible puissance : chaleur gardée au minimum (CORE_FACTOR) tant que le cœur ne dépasse
/// pas sa consigne de plus de [`HOLD_LIT_MARGIN`] °C. Sans cela, quand il ne faut presque pas de
/// chaleur (cœur chaud, turbines arrêtées), les barres oscilleraient autour de la position
/// d'allumage : cœur allumé, éteint, rallumé toutes les 30 s. (Marge sous [`FLOOR_HOT_MARGIN`] :
/// le cœur est éteint avant que les barres au plancher ne déclenchent la borication d'urgence.)
const MIN_LIT: f64 = 0.03;
const HOLD_LIT_MARGIN: f64 = 4.0;
/// Approche fine : au-delà de la position d'allumage prévue plus cette marge (%), le modèle se
/// trompait ; l'approche continue 5 fois plus vite (le jeu annonce la chaleur sans retard).
const FINE_WINDOW: f64 = 1.0;
/// Marge minimale sous la position d'allumage pour le plancher du régulateur (%), quand elle est
/// resserrée parce que le cœur a plusieurs cellules : la position d'allumage n'est pas connue plus finement.
const MIN_ONSET_MARGIN: f64 = 0.4;

/// Vitesse de chauffe au-delà de laquelle le cœur « chauffe trop vite » (°C/s), pour une vitesse
/// de chauffe visée `heatup_rate`.
fn fast_heating_for(heatup_rate: f64) -> f64 {
    (2.0 * heatup_rate).max(heatup_rate + 0.2)
}

/// Seuil « chauffe trop vite » hors démarrage (barres au plancher) : celui du profil Lent, quel
/// que soit le profil de démarrage choisi.
fn fast_heating(settings: &Settings) -> f64 {
    fast_heating_for(settings.rods.heatup_rate)
}

/// Plancher du régulateur (% d'extraction) : la position d'allumage du cœur, plus la marge
/// `onset_margin` d'insertion ; jamais sous le plancher absolu `regulation_floor`. Plus bas, les
/// barres n'ont plus d'effet : le cœur est éteint.
pub fn regulation_floor(settings: &Settings, core: &CoreView) -> f64 {
    let r = &settings.rods;
    let absolute = r.regulation_floor.max(SHUTDOWN_EXTRACTION + 0.5);
    // Plusieurs cellules : la même chaleur tient dans moins de % de barres.
    let margin = (r.onset_margin / core.onset_steepness()).max(MIN_ONSET_MARGIN.min(r.onset_margin));
    (core.onset - margin).max(absolute).min(r.max_extraction.max(absolute))
}

/// Barres au plancher du régulateur (ou plus bas), sans être enfoncées à fond, et cœur allumé qui
/// chauffe encore : les barres ne peuvent plus rien, il faut du bore (puis la sécurité).
/// (`due` : température que le cœur doit avoir en ce moment.)
pub fn rods_out_of_reach(settings: &Settings, plant: &Plant, due: f64, temp_rate: Option<f64>, core: &CoreView) -> bool {
    let (Some(temp), Some(ext)) = (plant.core_temp, plant.rods_extraction) else { return false };
    if core.lit() == Some(false) {
        // Cœur éteint : il ne produit plus de chaleur, il va refroidir de lui-même.
        return false;
    }
    let at_floor = ext > SHUTDOWN_EXTRACTION && ext <= regulation_floor(settings, core) + 0.5 / core.onset_steepness();
    at_floor && (temp > due + FLOOR_HOT_MARGIN || temp_rate.is_some_and(|rate| rate > fast_heating(settings)))
}

/// Programme du cœur : ce que le joueur a demandé, ou l'état trouvé quand le pilote a pris la main.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreProgram {
    /// Réacteur à l'arrêt : le pilote attend l'ordre de démarrage.
    Shutdown,
    /// Démarrage, puis production.
    Run,
    /// Mise à l'arrêt en cours : découplage des turbines, puis insertion des barres.
    Stop,
    /// Barres enfoncées, refroidissement du cœur en cours.
    Cooldown,
}

impl CoreProgram {
    pub fn label(self) -> Text {
        match self {
            CoreProgram::Shutdown => text!("Arrêt"),
            CoreProgram::Run => text!("Démarrage et production"),
            CoreProgram::Stop => text!("Mise à l'arrêt"),
            CoreProgram::Cooldown => text!("Refroidissement"),
        }
    }
}

/// Étape de la procédure en cours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// À l'arrêt, rien à faire.
    Idle,
    /// Démarrage demandé, conditions pas encore réunies.
    Checks,
    /// Approche de la criticité : sortie rapide, puis fine.
    Approach,
    /// Montée en température, consigne en rampe à la vitesse de chauffe.
    HeatUp,
    /// Maintien de la température visée.
    Regulate,
    /// Mise à l'arrêt : température tenue, le temps que les turbines soient découplées.
    Unload,
    /// Mise à l'arrêt : insertion de toutes les barres.
    FinalInsertion,
    /// Barres enfoncées : pompes, condenseur et contournement à fond jusqu'au cœur froid.
    Cooling,
    /// La même chose, quand les barres ne suffisent pas à éteindre le cœur : le bore s'en charge.
    Quenching,
}

impl Step {
    fn label(self) -> Text {
        match self {
            Step::Idle => text!("à l'arrêt, en attente de ton ordre"),
            Step::Checks => text!("vérifications avant de sortir les barres"),
            Step::Approach => text!("approche de la criticité"),
            Step::HeatUp => text!("montée en température"),
            Step::Regulate => text!("maintien de la température (la puissance suit les turbines)"),
            Step::Unload => text!("température tenue, en attente du découplage des turbines"),
            Step::FinalInsertion => text!("insertion de toutes les barres"),
            Step::Cooling => text!("barres enfoncées, pompes et condenseur à fond"),
            Step::Quenching => text!("cœur encore allumé barres à fond, il faut du bore pour finir l'arrêt"),
        }
    }

    /// Étapes où le PID tient la température du cœur.
    fn uses_pid(self) -> bool {
        matches!(self, Step::HeatUp | Step::Regulate | Step::Unload)
    }
}

/// Étape de départ d'un démarrage, selon l'état de la centrale.
fn run_step(phase: &PhaseInfo) -> Step {
    match phase.phase {
        Phase::Shutdown | Phase::Unknown => Step::Checks,
        // On vient de la puissance : le cœur est proche de la criticité, le PID le ramène à la cible.
        Phase::Power | Phase::Lowering => Step::Regulate,
        _ if phase.heating => Step::HeatUp,
        Phase::Startup => Step::Approach,
    }
}

/// Approche de la criticité : où on en est.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Sortie rapide jusqu'un peu avant la position d'allumage prévue par le modèle.
    Fast,
    /// Approche fine, en surveillant CORE_FACTOR.
    Fine,
    /// Secours, quand le jeu ne donne pas CORE_FACTOR : paliers suivis d'une observation.
    Steps,
}

#[derive(Debug, Clone, Copy)]
struct Approach {
    stage: Stage,
    /// Fin de la sortie rapide (% d'extraction).
    fast_target: f64,
    /// Position demandée en ce moment (montée douce).
    cmd: f64,
    /// Secours : palier visé, fin de l'observation qui le suit (horloge du pilote), numéro.
    target: f64,
    settle_until: Option<f64>,
    count: u32,
}

#[derive(Debug)]
pub struct RodsLoop {
    /// PID dont la sortie est la chaleur demandée au cœur (CORE_FACTOR).
    pid: Pid,
    /// Programme en cours ; `None` tant que le pilote n'a pas pris la main.
    program: Option<CoreProgram>,
    step: Step,
    sp_eff: Option<f64>,
    approach: Option<Approach>,
    /// Position voulue par le régulateur, avant le filtre anti-claquement (% d'extraction).
    want: Option<f64>,
    /// Dernière position demandée au jeu (% d'extraction).
    last_cmd: Option<f64>,
    /// Dernier mouvement demandé : heure (horloge du pilote) et sens (+1 sortie, −1 insertion).
    moved_at: Option<f64>,
    moved_dir: f64,
    /// Cellules et bancs vus au cycle précédent ([`CoreView::layout_seq`]), et réglage en cours après un
    /// changement : les barres rejoignent d'un trait la position qui garde la même chaleur.
    layout_seen: Option<u64>,
    realign: bool,
    /// Maintien : le cœur est gardé allumé (chaleur au moins [`MIN_LIT`]) ; levé si le cœur dépasse
    /// sa consigne de [`HOLD_LIT_MARGIN`], réarmé quand le régulateur redemande de la chaleur.
    hold_lit: bool,
    /// Maintien : la chaleur la plus basse qui tient la température.
    lowest: LowestHeat,
    /// Maintien : température des dernières lectures (heure, °C), et barres arrivées où le dernier ordre
    /// les envoie.
    temps: VecDeque<(f64, f64)>,
    arrived: DriftWatch,
    /// Pour l'ordre de ce cycle, si la température est tenue : l'effet du précédent est visible.
    calm: Option<bool>,
    /// Numéro du dernier ordre du joueur déjà traité.
    last_request: u64,
    /// Phase vue au cycle précédent (pour repérer un arrêt imprévu).
    last_phase: Phase,
    drift: DriftWatch,
    fast_heat: DriftWatch,
    /// Bancs de barres qui ne suivent pas les autres.
    apart: [DriftWatch; FUEL_BAYS],
    /// Mise à l'arrêt : température tenue en attendant le découplage des turbines (°C).
    hold_temp: f64,
    /// Température du cœur au début du refroidissement (°C), pour l'avancement affiché.
    cool_from: f64,
    /// Refroidir une fois les barres enfoncées (lu dans les réglages à chaque cycle).
    cool_down: bool,
    /// La maintenance de la centrale attend un cœur froid : il est refroidi même si le réglage ne le veut pas.
    pub cold_needed: bool,
    /// Cœur resté allumé barres enfoncées à fond.
    quench: Quench,
    /// Événement à signaler : niveau, message, heure de fin (horloge du pilote).
    note: Option<(Level, Text, f64)>,
}

impl Default for RodsLoop {
    fn default() -> Self {
        Self {
            pid: Pid::new(PidGains::default(), 0.0, 1.0),
            program: None,
            step: Step::Idle,
            sp_eff: None,
            approach: None,
            want: None,
            last_cmd: None,
            moved_at: None,
            moved_dir: 0.0,
            layout_seen: None,
            realign: false,
            hold_lit: true,
            lowest: LowestHeat::default(),
            temps: VecDeque::new(),
            arrived: DriftWatch::default(),
            calm: None,
            last_request: 0,
            last_phase: Phase::Unknown,
            drift: DriftWatch::default(),
            fast_heat: DriftWatch::default(),
            apart: Default::default(),
            hold_temp: 0.0,
            cool_from: 0.0,
            cool_down: false,
            cold_needed: false,
            quench: Quench::default(),
            note: None,
        }
    }
}

impl RodsLoop {
    /// Vrai tant que les barres, confiées au pilote, ne régulent pas le cœur (arrêt, vérifications,
    /// approche de la criticité, insertion finale) : le bore attend alors avant de corriger leur
    /// position. Faux sur OFF : le joueur conduit les barres lui-même.
    pub fn is_waiting(&self) -> bool {
        self.program.is_some() && !self.step.uses_pid()
    }

    /// Production : le pilote tient la température du cœur.
    pub fn holds_production(&self) -> bool {
        self.program == Some(CoreProgram::Run) && self.step == Step::Regulate
    }

    /// Programme en cours (`None` tant que le pilote n'a pas pris la main).
    pub fn program(&self) -> Option<CoreProgram> {
        self.program
    }

    /// Le cœur est à refroidir au plus vite : insertion finale des barres (si le refroidissement doit
    /// suivre), puis refroidissement. Les pompes primaires, la circulation du condenseur, le
    /// contournement et l'eau des GV se mettent alors à fond.
    pub fn cooling(&self) -> bool {
        match self.step {
            Step::Cooling | Step::Quenching => true,
            Step::FinalInsertion => self.cool_down,
            _ => false,
        }
    }

    /// Le cœur est froid et le restera : le jeu le dit froid, et il n'est pas allumé au point de se
    /// réchauffer (sauf si le pilote s'en occupe déjà). `None` si rien n'est lisible.
    pub fn core_cold(&self, plant: &Plant) -> Option<bool> {
        plant.core_cold().map(|cold| cold && (!self.quench.heats_for_sure() || self.quench.led()))
    }

    /// Cœur encore allumé barres enfoncées à fond.
    pub fn still_lit(&self) -> Option<StillLit> {
        self.quench.state()
    }

    /// Bore à atteindre pour finir l'arrêt (ppm), s'il en faut plus que la dose.
    pub fn quench_dose(&self, settings: &Settings, plant: &Plant) -> Option<f64> {
        self.quench.dose(settings, plant.boron_ppm)
    }

    /// Mise à l'arrêt en attente du découplage des turbines par le joueur.
    pub fn waits_for_breaker(&self) -> bool {
        self.step == Step::Unload
    }

    /// PID des barres, pour le journal : sa sortie est la chaleur demandée au cœur (CORE_FACTOR) ;
    /// il tient la vitesse de chauffe (°C/s) pendant la montée en température, la température ensuite.
    pub fn pids(&self, out: &mut Vec<(String, PidSnapshot)>) {
        out.push(("barres".into(), self.pid.snapshot()));
    }

    /// Prise en main (ESSAI ou AUTO) : le programme sera choisi d'après l'état de la centrale. Un
    /// ordre donné avant la prise en main n'est jamais rejoué.
    pub fn engage(&mut self, _plant: &Plant) {
        *self = Self { last_request: self.last_request, ..Self::default() };
    }

    /// Ordre du joueur pas encore traité.
    fn take_order(&mut self, request: CoreRequest) -> Option<CoreOrder> {
        if request.seq == self.last_request {
            return None;
        }
        self.last_request = request.seq;
        request.order
    }

    fn notify(&mut self, level: Level, message: impl Into<Text>, clock: f64) {
        self.note = Some((level, message.into(), clock + NOTE_S));
    }

    /// Change d'étape. En entrant dans une étape à PID, le régulateur repart sans à-coup de la
    /// position actuelle (dernier ordre de l'approche, sinon position réelle), avec une consigne
    /// égale à la température du moment.
    fn goto(&mut self, step: Step, temp: f64, ext: f64) {
        if step.uses_pid() && !self.step.uses_pid() {
            let start = if self.step == Step::Approach { self.last_cmd.unwrap_or(ext) } else { ext };
            self.want = Some(start);
            self.pid = Pid::new(PidGains::default(), 0.0, 1.0);
            self.sp_eff = Some(temp);
            self.drift.reset();
        }
        if step == Step::Approach {
            self.approach = None;
        }
        if !step.uses_pid() && step != Step::Approach {
            self.last_cmd = None;
            self.want = None;
        }
        if step == Step::Cooling {
            self.cool_from = temp;
        }
        self.step = step;
        self.fast_heat.reset();
    }

    pub fn step(&mut self, ctx: &mut Ctx, active: bool, phase: &PhaseInfo, ov: &Overrides) -> SubsystemReport {
        let settings = ctx.settings;
        let s = &settings.rods;
        let p = ctx.plant;
        let target = ctx.core_target.goal;
        let inserted_100 = settings.commands.rods_100_is_inserted;
        let clock = ctx.clock;
        // Un ordre donné pendant que le cœur est sur OFF est oublié, jamais rejoué plus tard.
        let order = self.take_order(s.request);
        let prev_phase = std::mem::replace(&mut self.last_phase, phase.phase);
        let mut rep = SubsystemReport::new(Subsystem::Rods);
        self.quench.measure(ctx, phase);

        if !active {
            self.program = None;
            rep.line(text!("Température cœur"), text!("{} (cible {:.0} °C)", show(p.core_temp, 1, "°C"), target));
            rep.line(text!("Barres"), rods_text(p, inserted_100));
            self.check_cells(ctx, &mut rep);
            self.quench.conclude(ctx, None);
            model_lines(ctx, &mut rep);
            self.apply_safety_only(ctx, ov, &mut rep, LoopState::Manual);
            return rep;
        }
        let (Some(temp), Some(ext)) = (p.core_temp, p.rods_extraction) else {
            rep.line(text!("Température cœur"), text!("{} (cible {:.0} °C)", show(p.core_temp, 1, "°C"), target));
            rep.line(text!("Barres"), rods_text(p, inserted_100));
            rep.state = LoopState::Waiting(text!("température du cœur ou position des barres illisible"));
            return rep;
        };

        // 1. En prenant la main, le pilote garde l'état trouvé : il ne démarre ni n'arrête rien seul.
        let mut program = match self.program {
            Some(program) => program,
            None => {
                let program = if phase.phase == Phase::Shutdown { CoreProgram::Shutdown } else { CoreProgram::Run };
                self.step = Step::Idle;
                let step = if program == CoreProgram::Run { run_step(phase) } else { Step::Idle };
                self.goto(step, temp, ext);
                program
            }
        };

        // 2. Ordres du joueur.
        self.cool_down = s.cool_down || self.cold_needed;
        // Froid, mais encore assez allumé pour se réchauffer : l'arrêt n'est pas fini.
        let cold = p.core_cold().map(|cold| cold && !self.quench.heats());
        match (order, program) {
            (Some(CoreOrder::Start), CoreProgram::Shutdown | CoreProgram::Stop | CoreProgram::Cooldown) => {
                program = CoreProgram::Run;
                let step = match self.step {
                    // Mise à l'arrêt annulée avant l'insertion : le PID garde la main.
                    Step::Unload => Step::Regulate,
                    _ => run_step(phase),
                };
                self.goto(step, temp, ext);
            }
            (Some(CoreOrder::Stop), CoreProgram::Run) if phase.phase != Phase::Shutdown => {
                program = CoreProgram::Stop;
                let step = if self.step.uses_pid() && p.any_coupled() { Step::Unload } else { Step::FinalInsertion };
                if step == Step::Unload {
                    // Température tenue où elle est, même en pleine montée (dont le PID est un autre).
                    self.hold_temp = temp.min(ctx.core_target.now);
                    if self.step == Step::HeatUp {
                        self.pid = Pid::new(PidGains::default(), 0.0, 1.0);
                        self.sp_eff = Some(temp);
                    }
                }
                self.goto(step, temp, ext);
            }
            (Some(CoreOrder::Insert), CoreProgram::Run | CoreProgram::Stop) if phase.phase != Phase::Shutdown => {
                program = CoreProgram::Stop;
                self.goto(Step::FinalInsertion, temp, ext);
            }
            // Barres déjà enfoncées (démarrage pas encore commencé, SCRAM, arrêt sans
            // refroidissement) : il ne reste qu'à refroidir, si le cœur est encore chaud.
            (Some(CoreOrder::Stop | CoreOrder::Insert), CoreProgram::Run | CoreProgram::Shutdown) => {
                let asked = order == Some(CoreOrder::Stop) && program == CoreProgram::Shutdown;
                let cool = cold == Some(false) && (asked || self.cool_down);
                program = if cool { CoreProgram::Cooldown } else { CoreProgram::Shutdown };
                self.goto(if cool { Step::Cooling } else { Step::Idle }, temp, ext);
            }
            (Some(CoreOrder::KeepHot), CoreProgram::Cooldown) => {
                self.quench.release();
                program = CoreProgram::Shutdown;
                self.goto(Step::Idle, temp, ext);
            }
            _ => {}
        }

        // 3. Ce que la centrale impose.
        if phase.phase == Phase::Shutdown {
            match program {
                CoreProgram::Run if !matches!(prev_phase, Phase::Shutdown | Phase::Unknown) => {
                    program = CoreProgram::Shutdown;
                    self.goto(Step::Idle, temp, ext);
                    self.notify(
                        Level::Warning,
                        text!("Réacteur arrêté sans ordre du pilote (SCRAM, sécurité ou barres enfoncées à la main) : il ne \
                         redémarre pas seul. Appuie sur « Démarrer le réacteur » quand tout est prêt."),
                        clock,
                    );
                }
                CoreProgram::Stop if self.cool_down && cold == Some(false) => {
                    program = CoreProgram::Cooldown;
                    self.goto(Step::Cooling, temp, ext);
                }
                CoreProgram::Stop => {
                    program = CoreProgram::Shutdown;
                    self.goto(Step::Idle, temp, ext);
                    self.notify(Level::Info, text!("Mise à l'arrêt terminée : toutes les barres sont enfoncées"), clock);
                }
                CoreProgram::Cooldown if cold == Some(true) => {
                    program = CoreProgram::Shutdown;
                    self.goto(Step::Idle, temp, ext);
                    let done = if self.quench.state().is_some() {
                        text!("Arrêt à froid terminé : cœur à {temp:.0} °C, encore un peu allumé et tenu froid par le bore. Garde une \
                         pompe primaire en marche tant que la cellule n'est pas remontée")
                    } else {
                        text!("Arrêt à froid terminé : cœur à {temp:.0} °C, barres enfoncées. Pompes et condenseur reviennent à \
                         leur vitesse normale ; tu peux maintenant les éteindre dans le jeu, comme le chauffage du pressuriseur")
                    };
                    self.notify(Level::Info, done, clock);
                }
                _ => {}
            }
        } else if matches!(program, CoreProgram::Shutdown | CoreProgram::Cooldown) {
            // Le joueur a sorti les barres lui-même : c'est un démarrage, le pilote prend la suite.
            program = CoreProgram::Run;
            self.goto(run_step(phase), temp, ext);
            self.notify(Level::Info, text!("Barres sorties à la main : le pilote prend la suite du démarrage"), clock);
        }
        self.program = Some(program);

        // 4. Avancement de la procédure.
        if self.step == Step::Checks && self.blockers(ctx, ov, true).is_empty() {
            self.goto(Step::Approach, temp, ext);
        }
        if self.step == Step::Approach && (phase.heating || ctx.core.lit() == Some(true)) {
            // Le cœur s'allume (le jeu annonce de la chaleur) ou chauffe : fin de l'approche, la
            // montée en température prend le relais depuis la position atteinte.
            self.goto(Step::HeatUp, temp, ext);
        }
        // Turbines découplées, ou sécurité qui enfonce déjà les barres : plus rien à attendre.
        if self.step == Step::Unload && (!p.any_coupled() || ov.rods_max_extraction.is_some()) {
            self.goto(Step::FinalInsertion, temp, ext);
        }
        if matches!(self.step, Step::Cooling | Step::Quenching) {
            self.step = if self.quench.heats_for_sure() { Step::Quenching } else { Step::Cooling };
        }

        rep.line(text!("Programme"), text!("{} : {}", program.label(), self.step.label()));
        if matches!(self.step, Step::Idle | Step::Checks | Step::Approach | Step::HeatUp) {
            let t = settings.startup();
            rep.line(
                text!("Profil de démarrage"),
                text!("{} : chauffe à {:.2} °C/s, approche fine à {:.2} %/s", t.profile.label(), t.heatup_rate, t.approach_rate),
            );
        }
        let rate = show(ctx.temp_rate, 2, "°C/s");
        let heat = if matches!(self.step, Step::Idle | Step::FinalInsertion | Step::Cooling | Step::Quenching) {
            text!("{temp:.1} °C ({rate})")
        } else {
            text!("{temp:.1} °C (cible {:.0} °C, {})", target, rate)
        };
        rep.line(text!("Température cœur"), heat);
        if let Some(note) = &ctx.core_target.note {
            rep.line(text!("Température adaptée"), note.clone());
        }
        rep.line(text!("Barres"), rods_text(p, inserted_100));

        match self.step {
            Step::Idle => {
                let reason = text!("réacteur à l'arrêt : appuie sur « Démarrer le réacteur » (ou sors toi-même les barres, \
                              le pilote prendra la suite)");
                if let Some(ready) = p.core_ready_for_start {
                    rep.line(text!("Prêt au démarrage (jeu)"), if ready { text!("oui") } else { text!("non") });
                }
                self.apply_safety_only(ctx, ov, &mut rep, LoopState::Waiting(reason.into()));
            }
            Step::Checks => {
                let blockers = self.blockers(ctx, ov, true);
                rep.line(text!("Avant de sortir les barres"), blockers.joined(" ; "));
                if let Some(ready) = p.core_ready_for_start {
                    rep.line(text!("Prêt au démarrage (jeu)"), if ready { text!("oui") } else { text!("non") });
                }
                self.apply_safety_only(ctx, ov, &mut rep, LoopState::Waiting(blockers.joined(" ; ")));
            }
            Step::Approach => self.approach(ctx, ext, ov, &mut rep),
            Step::HeatUp | Step::Regulate | Step::Unload => {
                self.regulate(ctx, phase, temp, ext, ov, &mut rep);
                if self.step == Step::Unload {
                    before_insertion(ctx, &mut rep);
                }
            }
            Step::FinalInsertion => {
                let game = Plant::extraction_to_game(0.0, inserted_100);
                ctx.out.number(Subsystem::Rods, RODS_VAR, game, 0.1, clock);
                self.last_cmd = Some(0.0);
                rep.line(text!("Ordre envoyé"), text!("{} (toutes les barres)", pos_text(0.0, inserted_100)));
                rep.state = LoopState::Active;
            }
            Step::Cooling | Step::Quenching => {
                self.cooling_lines(ctx, temp, &mut rep);
                self.apply_safety_only(ctx, ov, &mut rep, LoopState::Active);
            }
        }
        self.check_cells(ctx, &mut rep);
        self.quench.conclude(ctx, self.program);
        if let Some(lit) = self.quench.state() {
            rep.line(
                text!("Cœur encore allumé"),
                text!("chaleur {}, il en faut {} au plus pour qu'il reste froid", short3(lit.factor), short3(lit.goal)),
            );
        }
        model_lines(ctx, &mut rep);

        if let Some((level, message, until)) = self.note.clone() {
            if clock <= until {
                ctx.alert(level, Subsystem::Rods, message.clone());
                rep.line(text!("Dernier événement"), message);
            } else {
                self.note = None;
            }
        }
        rep
    }

    /// Cellules du cœur : leur état sur la carte, et ce qui ne va pas. Signalé même sur OFF : une cellule
    /// sans barres, ou dont les barres ne suivent pas, chauffe sans que le pilote y puisse rien.
    fn check_cells(&mut self, ctx: &mut Ctx, rep: &mut SubsystemReport) {
        let p = ctx.plant;
        let inserted_100 = ctx.settings.commands.rods_100_is_inserted;
        if p.cells_known() {
            let cells: Vec<usize> = p.active_cells().collect();
            let fuel: Vec<String> = cells.iter().filter_map(|&i| p.service.bays[i].fuel).map(|f| format!("{f:.0} %")).collect();
            rep.line(
                text!("Cellules de combustible"),
                if cells.is_empty() {
                    text!("aucune dans le cœur")
                } else {
                    text!("{} sur {FUEL_BAYS} (n° {}), il leur reste {}", cells.len(), cells::numbers(cells.iter().copied()), fuel.join(", "))
                },
            );
        }
        let ext = p.rods_extraction.unwrap_or(0.0);
        for i in 0..FUEL_BAYS {
            let n = i + 1;
            let bank = &p.rod_banks[i];
            if p.cell_without_rods(i) {
                ctx.alert(
                    Level::Critical,
                    Subsystem::Rods,
                    text!(
                        "Cellule {n} dans le cœur sans barres de contrôle : elle chauffe à fond, même après un SCRAM, et seul le bore la \
                         freine. Installe ses barres"
                    ),
                );
            } else if bank.missing() && p.service.bays[i].raised() {
                ctx.alert(
                    Level::Warning,
                    Subsystem::Rods,
                    text!("Cellule {n} sans barres de contrôle : installe-les avant de la descendre dans le cœur"),
                );
            }
            let apart = p.cell_active(i) && bank.position.is_some() && !bank.follows;
            if !self.apart[i].check(apart, ctx.clock, APART_S) {
                continue;
            }
            let Some(position) = bank.position else { continue };
            let (theirs, others) = (pos_text(position, inserted_100), pos_text(ext, inserted_100));
            if position > ext + APART {
                ctx.alert(
                    Level::Critical,
                    Subsystem::Rods,
                    text!(
                        "Barres de la cellule {n} plus sorties que les autres ({theirs}, les autres à {others}) et elles ne suivent \
                         pas : active leur banc sur le panneau des barres (l'API du jeu ne le permet pas au pilote), ou change ces \
                         barres si elles sont bloquées"
                    ),
                );
            } else {
                ctx.alert(
                    Level::Warning,
                    Subsystem::Rods,
                    text!(
                        "Les barres de la cellule {n} ne suivent pas ({theirs}, les autres à {others}) : active leur banc sur le \
                         panneau des barres (l'API du jeu ne le permet pas au pilote), ou change ces barres si elles sont bloquées"
                    ),
                );
            }
        }
        // Barres enfoncées dans un emplacement vide : elles absorbent la chaleur des cellules.
        let spare: Vec<usize> = (0..FUEL_BAYS)
            .filter(|&i| !p.cell_active(i) && p.rod_banks[i].position.is_some_and(|x| x < 100.0 - APART))
            .collect();
        if p.active_cells().next().is_some() && !spare.is_empty() {
            rep.line(
                text!("Barres sans cellule"),
                text!("n° {} : enfoncées, elles absorbent la chaleur des autres cellules (le pilote en tient compte)", cells::numbers(spare)),
            );
        }
    }

    /// Refroidissement : où il en est, et ce que le joueur doit faire lui-même.
    fn cooling_lines(&self, ctx: &mut Ctx, temp: f64, rep: &mut SubsystemReport) {
        let p = ctx.plant;
        let goal = p.cold_temp();
        // Le cœur perd sa chaleur d'autant moins vite qu'il est froid : pas de durée annoncée.
        let done = (100.0 * (self.cool_from - temp) / (self.cool_from - goal).max(1.0)).clamp(0.0, 100.0);
        if temp > goal {
            rep.line(text!("Refroidissement"), text!("{temp:.0} °C → {goal:.0} °C ({done:.0} %), {}", show(ctx.temp_rate, 2, "°C/s")));
        }
        // Les éléments laissés sur OFF ne suivent pas : le joueur les règle lui-même.
        let circulation = circulation::useful_speed(p, ctx.factors.circulation);
        let by_hand: Vec<Text> = [
            (Subsystem::Primary, text!("pompes primaires à 100 %")),
            (Subsystem::SteamGen, text!("eau des GV")),
            (Subsystem::Turbine, text!("contournement à 100 %")),
            (Subsystem::Condenser, text!("circulation du condenseur à {circulation:.0} %")),
        ]
        .into_iter()
        .filter(|(sub, _)| !ctx.settings.modes.is_active(*sub))
        .map(|(_, what)| what)
        .collect();
        if !by_hand.is_empty() {
            let todo = by_hand.joined(", ");
            rep.line(text!("À toi"), text!("{todo} (sur OFF : le pilote n'y touche pas)"));
            ctx.alert(
                Level::Info,
                Subsystem::Rods,
                text!("Refroidissement du cœur : à toi de régler {todo} (sur OFF), ou passe-les en AUTO"),
            );
        }
    }

    /// Ce qui empêche de sortir les barres pour démarrer. `before_start` : vérifications faites
    /// avant le premier retrait (dose de bore).
    fn blockers(&self, ctx: &Ctx, ov: &Overrides, before_start: bool) -> Vec<Text> {
        let settings = ctx.settings;
        let p = ctx.plant;
        let mut out = Vec::new();
        if ov.rods_max_extraction.is_some() {
            out.push(text!("sécurité active (cœur trop chaud ou qui chauffe trop vite)"));
        }
        // Une cellule que les barres ne tiennent pas : le cœur partirait sans que rien ne l'arrête.
        if p.cells_known() && p.active_cells().next().is_none() {
            out.push(text!("aucune cellule de combustible dans le cœur : descends-en une d'abord"));
        }
        let ext = p.rods_extraction.unwrap_or(0.0);
        for i in 0..FUEL_BAYS {
            let n = i + 1;
            if p.cell_without_rods(i) {
                out.push(text!("cellule {n} sans barres de contrôle : installe-les d'abord"));
            } else if p.cell_active(i) && !p.rod_banks[i].follows && p.rod_banks[i].position.is_some_and(|x| x > ext + APART) {
                out.push(text!("barres de la cellule {n} pas enfoncées : active leur banc sur le panneau des barres"));
            }
        }
        if settings.rods.require_primary_pumps {
            let installed: Vec<_> = p.primary.iter().filter(|pump| pump.installed).collect();
            // Allumée à 0 % ne refroidit rien : la vitesse, quand elle est lue, fait foi.
            let running = installed.iter().any(|pump| pump.speed.map_or(pump.status.is_some_and(pump_running), |v| v > 1.0));
            if !installed.is_empty() && !running {
                out.push(text!("aucune pompe primaire en marche : démarre-les d'abord (le cœur doit être refroidi avant de diverger)"));
            }
        }
        // Procédure du jeu : GV des circuits en service remplis (60 %) par leur pompe secondaire, et
        // eau de refroidissement du condenseur, avant de rendre le cœur critique.
        if before_start && settings.rods.require_steam_loops {
            let sg = &settings.steam_gen;
            for (i, l) in p.loops.iter().enumerate() {
                if !l.installed || !l.in_service {
                    continue;
                }
                let n = i + 1;
                // Une pompe à 0 % (GV plein) n'est pas en panne : elle repart dès qu'on lui redonne
                // de la vitesse.
                let parked = l.pump_parked();
                if !l.pump_running() && l.pump_status.is_some() && !parked {
                    out.push(text!(
                        "pompe secondaire {n} arrêtée ({}) : allume-la, le GV {n} doit être rempli",
                        l.pump_off_short()
                    ));
                } else if let Some(level) = p.sg_level(i, sg.capacity)
                    && level < sg.ready_level
                {
                    let how = if parked { text!("pompe secondaire à 0 %") } else { text!("il se remplit") };
                    out.push(text!("GV {n} à {level:.0} %, il en faut {:.0} % ({how})", sg.ready_level));
                }
            }
            let c = &p.condenser;
            if p.loops.iter().any(|l| l.in_service) && c.circ_active.or(c.circ_switch) == Some(false) {
                out.push(text!("pompe de circulation du condenseur arrêtée (eau de refroidissement d'abord)"));
            }
        }
        let b = &settings.boron;
        if before_start && settings.modes.is_auto(Subsystem::Boron) && b.shutdown_boration {
            let target = ctx.boron_dose;
            match p.boron_ppm {
                Some(ppm) if ppm >= target - b.shutdown_band.max(1.0) && p.boron_dosage_ordered.is_none_or(|d| d <= 0.0) => {}
                Some(ppm) => out.push(text!("dose de bore en préparation ({ppm:.0} → {target:.0} ppm)")),
                None => out.push(text!("concentration de bore illisible")),
            }
        }
        out
    }

    /// Approche de la criticité : sortie rapide jusqu'un peu avant la position d'allumage prévue par
    /// le modèle du cœur, puis approche fine jusqu'à ce que le jeu annonce de la chaleur
    /// (CORE_FACTOR). Sans CORE_FACTOR : paliers suivis d'une observation, jusqu'à ce que le cœur chauffe.
    fn approach(&mut self, ctx: &mut Ctx, ext: f64, ov: &Overrides, rep: &mut SubsystemReport) {
        let settings = ctx.settings;
        let s = &settings.rods;
        let p = ctx.plant;
        let core = ctx.core;
        let inserted_100 = settings.commands.rods_100_is_inserted;
        let clock = ctx.clock;
        let dt = ctx.dt;
        let top = s.max_extraction.min(ov.rods_max_extraction.unwrap_or(100.0)).max(0.0);
        let blockers = self.blockers(ctx, ov, false);
        let tuning = settings.startup();
        let has_factor = core.factor.is_some();
        // Modèle pas encore vérifié sur ce cœur : marge doublée.
        let margin = if core.learned { s.approach_margin } else { 2.0 * s.approach_margin };
        // Plusieurs cellules : une même vitesse des barres chauffe plusieurs fois plus. L'approche reste
        // sous le seuil de pic de puissance du jeu.
        let max_up = max_withdrawal(ctx);
        let fastest = max_up / FISSION_CYCLE_S;
        let fine_rate = tuning.approach_rate.min(fastest);
        let late_rate = (5.0 * tuning.approach_rate).min(fastest);
        let mut a = self.approach.unwrap_or_else(|| {
            let fast_target = (core.onset - margin).min(top).max(ext);
            Approach { stage: Stage::Fast, fast_target, cmd: ext, target: fast_target, settle_until: None, count: 0 }
        });
        if blockers.is_empty() {
            match a.stage {
                Stage::Fast => {
                    a.cmd = (a.cmd + s.approach_fast_rate * dt).min(a.fast_target);
                    if ext >= a.fast_target - 0.05 {
                        a.cmd = a.fast_target;
                        if has_factor {
                            a.stage = Stage::Fine;
                        } else {
                            // Secours : on observe d'abord le cœur à la fin de la sortie rapide.
                            a.stage = Stage::Steps;
                            a.target = a.fast_target;
                            a.settle_until = Some(clock + tuning.approach_wait_s);
                        }
                    }
                }
                Stage::Fine if !has_factor => {
                    a.stage = Stage::Steps;
                    a.target = a.cmd;
                    a.settle_until = Some(clock + tuning.approach_wait_s);
                }
                Stage::Fine => {
                    // Lentement près de l'allumage prévu ; au-delà, le modèle se trompait : plus vite.
                    let rate = if a.cmd < core.onset + FINE_WINDOW { fine_rate } else { late_rate };
                    a.cmd = (a.cmd + rate * dt).min(top).min(ext + s.max_lead);
                }
                Stage::Steps => {
                    // Palier atteint à cette tolérance près (petite devant le palier).
                    let reached = (0.25 * s.approach_increment).min(0.5);
                    match a.settle_until {
                        None => {
                            // Montée douce, jamais plus de `max_lead` devant la position réelle.
                            a.cmd = (a.cmd + s.withdraw_rate * dt).min(a.target).min(ext + s.max_lead);
                            if ext >= a.target - reached {
                                a.settle_until = Some(clock + tuning.approach_wait_s);
                            }
                        }
                        Some(until) if clock >= until && a.target < top - 0.01 => {
                            a.target = (a.target + s.approach_increment).min(top);
                            a.settle_until = None;
                            a.count += 1;
                        }
                        Some(_) => {}
                    }
                }
            }
        }
        a.cmd = a.cmd.min(top);
        self.approach = Some(a);
        let cmd = match a.stage {
            // La sortie rapide part d'un trait, le reste passe par le filtre anti-claquement.
            Stage::Fast => {
                self.last_cmd = Some(a.cmd);
                a.cmd
            }
            _ => self.rod_order(a.cmd, s, s.rod_deadband.min(max_up), clock, max_up, core.steepness()),
        };
        let game = Plant::extraction_to_game(cmd, inserted_100);
        ctx.out.number(Subsystem::Rods, RODS_VAR, game, rod_step(core), clock);

        let at_top = a.cmd >= top - 0.01
            && match a.stage {
                Stage::Steps => a.settle_until.is_some_and(|until| clock >= until),
                _ => ext >= top - 0.1,
            };
        let progress = match a.stage {
            Stage::Fast => text!(
                "sortie rapide jusqu'à {} (allumage prévu à {}, marge {:.1} %)",
                pos_text(a.fast_target, inserted_100),
                pos_text(core.onset, inserted_100),
                margin
            ),
            Stage::Fine if a.cmd >= core.onset + FINE_WINDOW => text!(
                "le cœur ne s'est pas allumé à la position prévue ({}) : approche plus rapide ({:.2} %/s), le modèle se corrige",
                pos_text(core.onset, inserted_100),
                late_rate
            ),
            Stage::Fine => text!(
                "approche fine à {:.2} %/s jusqu'à ce que le jeu annonce de la chaleur (allumage prévu à {})",
                fine_rate,
                pos_text(core.onset, inserted_100)
            ),
            Stage::Steps => match a.settle_until {
                None => text!("sans CORE_FACTOR : palier n° {} vers {}", a.count, pos_text(a.target, inserted_100)),
                Some(until) if clock < until => {
                    text!("sans CORE_FACTOR : palier n° {} atteint, on observe le cœur encore {:.0} s", a.count, until - clock)
                }
                Some(_) => text!("barres au maximum permis ({}), le cœur ne chauffe pas encore", pos_text(top, inserted_100)),
            },
        };
        rep.line(text!("Approche"), progress);
        rep.line(text!("Ordre envoyé"), pos_text(cmd, inserted_100));
        rep.line(
            text!("Fin de l'approche"),
            if has_factor {
                text!("dès que le jeu annonce de la chaleur (CORE_FACTOR > 0) : la montée en température prend le relais")
            } else {
                text!("quand le cœur chauffe de plus de {:.2} °C/s : la montée en température prend le relais", settings.phase.heating_rate)
            },
        );
        if at_top {
            if settings.modes.is_auto(Subsystem::Boron) {
                rep.line(text!("Bore"), text!("le bore dilue peu à peu pour atteindre la criticité (voir sa carte)"));
            } else {
                ctx.alert(
                    Level::Info,
                    Subsystem::Rods,
                    text!("Barres sorties au maximum et cœur qui ne chauffe pas : il faut diluer le bore (ou passer le bore en AUTO)"),
                );
            }
        }
        if p.criticality.is_some() && !has_factor {
            rep.line(text!("Criticité (jeu)"), show(p.criticality, 2, ""));
        }
        rep.state = if blockers.is_empty() { LoopState::Active } else { LoopState::Waiting(blockers.joined(" ; ")) };
        if let Some(cap) = ov.rods_max_extraction {
            rep.state = LoopState::Forced(text!("sécurité : extraction limitée à {cap:.0} %"));
        }
    }

    /// Ordre des barres, filtré contre le « claquement » : il ne change que si la position voulue
    /// s'écarte de l'ordre en cours de plus de `rod_deadband` (le double pour changer de sens), et
    /// pas plus d'une fois toutes les `rod_min_interval_s`, sauf pour enfoncer franchement.
    ///
    /// Une sortie est de plus plafonnée à `max_up` (%) par mouvement : pas de pic de puissance.
    /// `steepness` : sensibilité des barres, en nombre de fois celle d'un cœur à une cellule.
    ///
    /// Température tenue (`calm`) : les barres attendent d'avoir vu l'effet de l'ordre précédent, et rien ne
    /// presse assez pour passer outre.
    fn rod_order(&mut self, want: f64, s: &RodsSettings, deadband: f64, clock: f64, max_up: f64, steepness: f64) -> f64 {
        let calm = self.calm.take();
        let Some(last) = self.last_cmd else {
            self.last_cmd = Some(want);
            self.moved_at = Some(clock);
            return want;
        };
        let delta = want - last;
        let reverse = self.moved_dir * delta < 0.0;
        // (Pas de pénalité en montée en température : la chaleur demandée y varie lentement, et il
        // faut pouvoir la réduire à temps en arrivant à la cible.)
        // (Ni pour ressortir quand la température tenue commence à céder.)
        let free = self.step == Step::HeatUp || (calm.is_some() && delta > 0.0);
        let band = if reverse && !free { REVERSE_BAND * deadband } else { deadband };
        if delta.abs() < band.max(1e-6) || calm == Some(false) {
            return last;
        }
        let firm_insertion = delta <= -(5.0 * deadband).max(0.5 / steepness);
        // (Marge d'un millième de seconde : à ×3, l'horloge cumule des pas de 3 × 0,05 s qui ne
        // tombent pas pile sur ceux de ×1 ; les mêmes décisions doivent tomber au même cycle.)
        let max_up = max_up.max(deadband);
        // Sortie qui se poursuit au-delà du plafond par mouvement : rampe, pas claquement.
        let ramping = !reverse && delta > max_up;
        let interval = if ramping { s.rod_min_interval_s.min(RAMP_INTERVAL_S) } else { s.rod_min_interval_s };
        if !firm_insertion && self.moved_at.is_some_and(|t| clock - t < interval - 1e-3) {
            return last;
        }
        let want = want.min(last + max_up);
        self.moved_at = Some(clock);
        self.moved_dir = delta.signum();
        self.last_cmd = Some(want);
        want
    }

    /// Température confirmée : une lecture tombe parfois au milieu du calcul du jeu, 0,3 °C trop haut. Une
    /// hausse compte dès qu'elle dure [`CONFIRM_S`], ou tout de suite si elle est franche ; une baisse, toujours.
    fn confirmed_temp(&mut self, temp: f64, clock: f64) -> f64 {
        self.temps.push_back((clock, temp));
        // (La plus récente des lectures assez vieilles reste : il y en a toujours une d'avant.)
        while self.temps.get(1).is_some_and(|(at, _)| clock - at >= CONFIRM_S) {
            self.temps.pop_front();
        }
        let low = self.temps.iter().map(|(_, t)| *t).fold(temp, f64::min);
        if temp - low > CONFIRM_MAX { temp } else { low }
    }

    /// Les barres sont où le dernier ordre les envoie, depuis assez longtemps pour que la chaleur lue soit
    /// celle de cette position. Des barres qui n'arrivent pas (banc bloqué) ne retiennent pas la conduite.
    fn rods_settled(&mut self, ext: f64, speed: f64, clock: f64) -> bool {
        let there = self.last_cmd.is_none_or(|cmd| (cmd - ext).abs() <= ARRIVED);
        let lag = READING_LAG_S * speed.max(1.0);
        let arrived = self.arrived.check(there, clock, FISSION_CYCLE_S);
        let since = self.moved_at.map_or(f64::INFINITY, |t| clock - t);
        since >= ORDER_SEEN_S.max(lag) && (arrived || since >= STUCK_LAGS * ORDER_SEEN_S.max(lag))
    }

    /// Température tenue par le PID ; la consigne suit une rampe (chauffe, baisse ou changement de
    /// cible) qui attend le cœur s'il ne suit pas. La sortie du PID est la chaleur demandée au cœur
    /// (CORE_FACTOR), que le modèle traduit en position des barres.
    fn regulate(&mut self, ctx: &mut Ctx, phase: &PhaseInfo, temp: f64, ext: f64, ov: &Overrides, rep: &mut SubsystemReport) {
        let settings = ctx.settings;
        let s = &settings.rods;
        let p = ctx.plant;
        let core = ctx.core;
        let inserted_100 = settings.commands.rods_100_is_inserted;
        let clock = ctx.clock;
        let raw = temp;
        let temp = if self.step == Step::Regulate { self.confirmed_temp(temp, clock) } else { temp };
        let settled = self.rods_settled(ext, p.sim_speed.unwrap_or(1.0), clock);
        let heatup_rate = settings.startup().heatup_rate;
        let aim = ctx.core_target.goal;
        let (target, rate_up, rate_down) = match self.step {
            Step::HeatUp => (aim, heatup_rate, s.temp_ramp),
            Step::Unload => (self.hold_temp, s.temp_ramp, s.temp_ramp),
            _ => (aim, s.temp_ramp, s.temp_ramp),
        };
        let prev = self.sp_eff.unwrap_or(temp);
        let rate = if target >= prev { rate_up } else { rate_down };
        let free = ramp(prev, target, rate, ctx.dt);
        // La rampe attend le cœur : jamais plus de `ramp_lead` devant lui dans le sens du mouvement.
        let sp = if target > prev {
            free.min(temp + s.ramp_lead)
        } else if target < prev {
            free.max(temp - s.ramp_lead)
        } else {
            free
        };
        let waits = (sp - free).abs() > 1e-6;
        self.sp_eff = Some(sp);

        let heating = self.step == Step::HeatUp;
        let gains = if heating { s.heatup_power_gains } else { s.power_gains };
        // Plancher : juste au-delà de la position d'allumage (plus bas, les barres n'ont plus
        // d'effet). Bornes de la chaleur demandée : celles des positions, traduites par le modèle.
        let floor = regulation_floor(settings, core);
        let max = s.max_extraction.max(floor);
        let (mut cf_min, cf_max) = (core.signed_factor_at(floor), core.signed_factor_at(max));
        if matches!(self.step, Step::Regulate | Step::Unload) {
            // Faible puissance : le cœur reste allumé, au minimum, tant qu'il n'est pas trop chaud.
            if temp > sp + HOLD_LIT_MARGIN {
                self.hold_lit = false;
            } else if !self.hold_lit && self.pid.output().is_some_and(|o| o > MIN_LIT) {
                self.hold_lit = true;
            }
            if self.hold_lit && core.factor.is_some() {
                cf_min = MIN_LIT.min(cf_max);
            }
        }
        // La hausse de la chaleur demandée est limitée (pas de pic de puissance) ; la baisse, non.
        let ramp_cap = PEAK_SAFE_FRACTION * peak_threshold(p) / FISSION_CYCLE_S;
        self.pid.configure(gains, cf_min, cf_max, Some(s.power_ramp.min(ramp_cap)), None);
        // Cellule ajoutée ou retirée, banc de barres qui rejoint les autres : à la même position, le cœur
        // ne donne plus la même chaleur. Si elle va monter, les barres s'enfoncent tout de suite jusqu'à
        // la position qui garde celle du moment (une cellule ajoutée ne chauffe qu'au bout d'une minute de
        // jeu). Si elle baisse, le régulateur la rattrape à son rythme.
        if self.layout_seen.replace(core.layout_seq).is_some_and(|seen| seen != core.layout_seq)
            && let (Some(want), Some(out)) = (self.want, self.pid.output())
        {
            let kept = core.extraction_for(out).clamp_safe(floor, max);
            if kept < want {
                self.want = Some(kept);
                self.realign = true;
                self.notify(
                    Level::Info,
                    text!(
                        "Les cellules du cœur ou leurs barres ont changé : barres enfoncées jusqu'à {} pour garder la même chaleur. La \
                         température peut baisser un moment",
                        pos_text(kept, inserted_100)
                    ),
                    clock,
                );
            }
        }
        // Le modèle a pu changer (apprentissage, bore, xénon) : le PID repart de la position voulue
        // jusqu'ici, traduite avec le modèle du moment. Les barres ne bougent pas pour autant.
        let start = self.want.unwrap_or(ext);
        let equivalent = core.signed_factor_at(start).clamp_safe(cf_min, cf_max);
        match self.pid.output() {
            None => self.pid.reset(equivalent),
            Some(out) if (out - equivalent).abs() > 1e-9 => self.pid.track(equivalent),
            Some(_) => {}
        }
        let what = if heating { text!("vitesse de chauffe") } else { text!("température") };
        rep.line(
            text!("Gains"),
            text!(
                "{what} : kp {} ki {} kd {} (chaleur demandée, CORE_FACTOR ; {} par % de barres)",
                short(gains.kp),
                short(gains.ki),
                short(gains.kd),
                short(core.slope)
            ),
        );
        // La température tient sur toute une plage de chaleur : la plus basse fait le moins de xénon.
        let frugal = match core.factor {
            Some(factor) if self.step == Step::Regulate && !self.realign && (sp - aim).abs() < 0.05 && lowest_heat_helps(ctx) => {
                let reading = lowest_heat::Reading {
                    temp,
                    raw,
                    setpoint: sp,
                    above: s.temp_deadband,
                    factor,
                    asked: equivalent,
                    extraction: ext,
                    settled,
                    ppm: core.chemistry.ppm,
                };
                self.lowest.step(reading, |x| core.signed_factor_at(x), ctx.dt, clock)
            }
            _ => {
                self.lowest.pause();
                None
            }
        };
        let demand = if let Some(lowest) = frugal {
            let lowest = lowest.clamp_safe(cf_min, cf_max);
            // Le PID repartira de là, sans à-coup, si la température sort de sa plage.
            self.pid.reset(lowest);
            lowest
        } else if heating {
            // Montée en température : comme un opérateur, on tient la vitesse de chauffe (donc la
            // puissance) plutôt que la température, qui ne réagit qu'en retard à basse puissance.
            let rate = ctx.temp_rate.unwrap_or(0.0);
            let wanted = (heatup_rate + (sp - temp) / CATCH_UP_S)
                .min((aim - temp) / LANDING_S)
                .clamp_safe(-heatup_rate, 2.0 * heatup_rate);
            rep.line(text!("Vitesse de chauffe"), text!("{rate:+.2} °C/s (visée {wanted:+.2} °C/s)"));
            self.pid.update(wanted, rate, ctx.dt)
        } else {
            // Zone morte : l'écart compte à partir de `temp_deadband` (sans saut à la frontière).
            let e = sp - temp;
            let e = e.signum() * (e.abs() - s.temp_deadband).max(0.0);
            self.pid.update(temp + e, temp, ctx.dt)
        };
        // Barres en route après un changement de cellules : la chaleur du moment n'est pas encore celle
        // qui est demandée, le régulateur attend qu'elles arrivent pour la juger.
        let demand = if self.realign {
            self.pid.track(equivalent);
            equivalent
        } else {
            demand
        };
        rep.state = LoopState::Active;
        let mut want = core.extraction_for(demand).clamp_safe(floor, max);
        // Jamais plus de `max_lead` d'écart avec la position réelle.
        self.realign &= want < ext - s.max_lead;
        // Température ramenée à la consigne : un grand mouvement (sans pic de puissance) au lieu de plusieurs.
        let max_up = max_withdrawal(ctx);
        let lifting = self.lowest.lifting();
        let max_lead = if lifting { s.max_lead.max(max_up) } else { s.max_lead };
        let lowest = if self.realign || self.lowest.lowering() { want } else { ext - max_lead };
        let led = want.clamp_safe(lowest, ext + max_lead);
        if (led - want).abs() > 1e-9 {
            want = led;
            self.pid.track(core.signed_factor_at(want));
        }
        if let Some(cap) = ov.rods_max_extraction
            && want > cap
        {
            want = cap;
            self.pid.track(core.signed_factor_at(cap));
            rep.state = LoopState::Forced(text!("sécurité : extraction limitée à {cap:.0} %"));
        }
        self.want = Some(want);
        // Zone morte des barres, resserrée à faible puissance : 0,1 % de barres y pèse autant que
        // toute la chaleur demandée (0,07 de CORE_FACTOR à 700 ppm pour 0,05 tenus à chaud).
        // Resserrée aussi avec plusieurs cellules : un mouvement ne doit pas faire un pic de puissance.
        let mut deadband = (REL_DEADBAND * demand.max(MIN_LIT) / core.slope.max(0.05)).min(s.rod_deadband).min(max_up);
        // Température tenue : peu de mouvements francs plutôt que beaucoup de petits (chacun s'entend dans
        // le jeu), et jamais avant d'avoir vu l'effet du précédent.
        let held = self.step == Step::Regulate
            && !self.realign
            && !lifting
            && demand >= HELD_MIN
            && (sp - target).abs() < 0.05
            && (temp - sp).abs() <= HELD_BAND;
        if held {
            deadband = deadband.max(HELD_STEP / core.slope.max(0.05)).min(max_up);
        }
        rep.line(text!("Écarts tolérés"), text!("{deadband:.2} % de barres, {:.1} °C de température", s.temp_deadband));
        self.calm = held.then_some(settled);
        let mut out = self.rod_order(want, s, deadband, clock, max_up, core.steepness());
        if let Some(cap) = ov.rods_max_extraction
            && out > cap
        {
            out = cap;
            self.last_cmd = Some(cap);
        }
        let game = Plant::extraction_to_game(out, inserted_100);
        ctx.out.number(Subsystem::Rods, RODS_VAR, game, rod_step(core), clock);

        let course = if (sp - target).abs() < 0.05 {
            text!("{sp:.1} °C")
        } else if waits {
            text!("{sp:.1} °C → {target:.0} °C (la rampe attend le cœur)")
        } else {
            text!("{sp:.1} °C → {target:.0} °C à {rate:.2} °C/s")
        };
        rep.line(text!("Consigne effective"), course);
        rep.line(
            text!("Chaleur demandée"),
            text!("{} (le jeu donne {})", short3(demand.max(0.0)), show(core.factor, 3, "")),
        );
        if frugal.is_some() {
            rep.line(
                text!("Chaleur au plus juste"),
                match self.lowest.edge() {
                    _ if lifting => text!("la température est trop basse : remontée à la consigne, puis retour au plus juste"),
                    _ if self.lowest.seeking() => text!("baisse doucement, tant que la température tient : moins de chaleur, moins de xénon"),
                    Some(edge) => text!("la température tient à partir de {} : moins de chaleur, moins de xénon", short3(edge)),
                    None => text!("cherchée dès que le bore ne bouge plus"),
                },
            );
        }
        rep.line(
            text!("Ordre envoyé"),
            if inserted_100 {
                text!("insertion {game:.2} % (voulue {:.2} %)", 100.0 - want)
            } else {
                text!("{out:.2} % de sortie (voulue {want:.2} %)")
            },
        );

        if self.drift.check((temp - sp).abs() > s.drift_alert, clock, 30.0) {
            ctx.alert(Level::Warning, Subsystem::Rods, text!("Cœur loin de sa consigne : {temp:.0} °C pour {sp:.0} °C"));
        }
        if want <= floor + 0.5 && rods_out_of_reach(settings, p, ctx.core_target.now, ctx.temp_rate, core) {
            let what = if settings.modes.is_auto(Subsystem::Boron) {
                text!("borication d'urgence en cours (voir la carte du bore)")
            } else {
                text!("passe le bore en AUTO ou injecte du bore à la main")
            };
            ctx.alert(
                Level::Critical,
                Subsystem::Rods,
                text!(
                    "Barres au plancher ({}) et le cœur chauffe encore ({temp:.0} °C, {}) : {what} ; sécurité à {:.0} °C, SCRAM à {:.0} °C",
                    pos_text(floor, inserted_100),
                    show(ctx.temp_rate, 2, "°C/s"),
                    settings.safety.action_temp,
                    settings.safety.scram_temp
                ),
            );
        }
        if self.step != Step::Unload && want >= max - 0.5 && temp < sp - 2.0 {
            ctx.alert(
                Level::Info,
                Subsystem::Rods,
                text!("Barres sorties au maximum : il faut diluer le bore (ou attendre la baisse du xénon)"),
            );
        }
        if self.step == Step::HeatUp {
            let limit = fast_heating_for(heatup_rate);
            let rate = ctx.temp_rate.unwrap_or(0.0);
            if self.fast_heat.check(rate > limit, clock, 20.0) {
                ctx.alert(
                    Level::Warning,
                    Subsystem::Rods,
                    text!("Le cœur chauffe plus vite que prévu : {rate:+.2} °C/s pour {heatup_rate:.2} °C/s visés"),
                );
            }
            // Le maintien de la température prend le relais, sans à-coup : à la cible, ou dès la
            // phase « puissance » (cible − 20 °C), où les turbines peuvent prendre la vapeur et
            // demander d'un coup bien plus de chaleur que la montée.
            if ((sp - aim).abs() < 0.05 && temp >= aim - HEATUP_DONE) || phase.phase == Phase::Power {
                self.step = Step::Regulate;
                self.pid = Pid::new(PidGains::default(), 0.0, 1.0);
                self.drift.reset();
            }
        }
    }

    /// Sur OFF ou à l'arrêt, seule la sécurité peut encore commander les barres.
    fn apply_safety_only(&mut self, ctx: &mut Ctx, ov: &Overrides, rep: &mut SubsystemReport, otherwise: LoopState) {
        rep.state = otherwise;
        if let (Some(cap), Some(ext)) = (ov.rods_max_extraction, ctx.plant.rods_extraction) {
            if ext > cap + 0.5 {
                let game = Plant::extraction_to_game(cap, ctx.settings.commands.rods_100_is_inserted);
                ctx.out.number(Subsystem::Safety, RODS_VAR, game, 0.1, ctx.clock);
            }
            rep.state = LoopState::Forced(text!("sécurité : extraction limitée à {cap:.0} %"));
        }
    }
}

/// Chercher la chaleur la plus basse sert : le jeu stabilise la température (difficulté Normale ou plus
/// facile) et compte le xénon.
fn lowest_heat_helps(ctx: &Ctx) -> bool {
    ctx.settings.rods.lowest_heat && !ctx.core.chemistry.advanced && ctx.plant.iodine_generation.is_some()
}

/// Dose de bore à préparer à l'arrêt (ppm).
pub fn shutdown_dose(settings: &Settings, forecast: &Forecast) -> f64 {
    let b = &settings.boron;
    forecast.boron.and_then(|b| b.dose).unwrap_or(b.shutdown_ppm).min(b.max_ppm)
}

/// Mise à l'arrêt, avant d'enfoncer les barres : ce que seul le joueur peut faire. Les pompes gardent
/// leur courant tant qu'une turbine tourne ; ensuite, il leur faut l'alimentation extérieure.
fn before_insertion(ctx: &mut Ctx, rep: &mut SubsystemReport) {
    let p = ctx.plant;
    let coupled: Vec<Text> = (0..p.loops.len())
        .filter(|&i| p.loops[i].turbine_installed && p.loops[i].coupled)
        .map(|i| Text::raw((i + 1).to_string()))
        .collect();
    let mut todo = vec![text!("demande l'arrêt de maintenance à la ville sur ta tablette (sinon une longue coupure peut coûter une licence)")];
    if !p.supply.on_external() {
        todo.push(text!(
            "vérifie que l'alimentation externe est branchée (panneau de l'alimentation interne) : sans turbine, les pompes en vivent"
        ));
    }
    todo.push(text!("ouvre le disjoncteur dès que la turbine est déchargée ({})", coupled.joined(", ")));
    let todo = todo.joined(" ; ");
    rep.line(text!("À toi"), todo.clone());
    ctx.alert(Level::Info, Subsystem::Rods, text!("Mise à l'arrêt : {todo}"));
}

/// Lignes du modèle du cœur sur la carte des barres : position d'allumage, sensibilité des barres
/// au bore du moment, et ce qu'il faudrait pour la puissance actuelle.
fn model_lines(ctx: &Ctx, rep: &mut SubsystemReport) {
    let core = ctx.core;
    let settings = ctx.settings;
    let inserted_100 = settings.commands.rods_100_is_inserted;
    let origin = if core.learned { text!("appris") } else { text!("valeur de départ, pas encore vérifiée sur ce cœur") };
    rep.line(text!("Le cœur s'allume à"), text!("{} ({origin})", pos_text(core.onset, inserted_100)));
    let c = &core.chemistry;
    rep.line(
        text!("Sensibilité des barres"),
        text!(
            "{} de CORE_FACTOR par % ({:.0} ppm de bore, xénon {:.2} %, iode {:.2} % : {:.0} % de l'effet sans chimie)",
            short3(core.slope),
            c.ppm,
            c.xenon,
            c.iodine,
            100.0 * core.chem
        ),
    );
    if let Some(start) = &core.last_start {
        rep.line(
            text!("Dernier allumage"),
            text!("{} à {} avec {:.0} ppm de bore", start.date, pos_text(start.onset_extraction, inserted_100), start.ppm),
        );
    }
    if !settings.rods.learn_model {
        rep.line(text!("Apprentissage du modèle"), text!("arrêté (réglages avancés du cœur)"));
    }
}

/// Position des barres comme le jeu l'affiche (insertion), avec la sortie entre parenthèses.
fn rods_text(p: &Plant, inserted_100: bool) -> Text {
    if inserted_100 {
        text!("insertion {} (sorties à {})", show(p.rods_game, 1, "%"), show(p.rods_extraction, 1, "%"))
    } else {
        text!("{} de sortie", show(p.rods_extraction, 1, "%"))
    }
}

/// Une position (en % d'extraction) dans le sens d'affichage du jeu.
pub(super) fn pos_text(extraction: f64, inserted_100: bool) -> Text {
    if inserted_100 { text!("insertion {:.1} %", 100.0 - extraction) } else { text!("sortie {extraction:.1} %") }
}

/// Valeur avec 3 chiffres significatifs.
fn short3(x: f64) -> String {
    let text = super::components::significant(x, 3);
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_string() } else { text }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Ajouter du bore (injection).
    Add,
    /// Retirer du bore (dilution par le filtre).
    Dilute,
}

/// Variation relative du xénon par minute (horloge du pilote) sous laquelle il est stable. Dans le
/// jeu, le xénon comble environ 0,8 % de l'écart à son équilibre par minute (journaux de l'auteur des
/// 18 et 22/12/2026) : à 0,05 % par minute, il en est à 6 % près. L'ancien seuil (0,5 %) affichait
/// « stable » à 30 % de xénon, alors qu'il montait encore vers 50 à 55 %.
const XENON_STEADY: f64 = 0.0005;

/// Tendance du xénon, mesurée par pas d'une minute (horloge du pilote).
#[derive(Debug, Default)]
struct XenonTrend {
    reference: Option<(f64, f64)>,
    /// Variation relative par minute lors de la dernière mesure.
    per_minute: Option<f64>,
}

impl XenonTrend {
    /// `chosen` : le pilote choisit le niveau de bore, sans suivre les barres.
    fn update(&mut self, xenon: Option<f64>, clock: f64, chosen: bool) -> Text {
        if let Some(x) = xenon {
            match self.reference {
                Some((t0, x0)) if clock - t0 >= 60.0 => {
                    self.per_minute = Some((x - x0) / x0.abs().max(1e-6) * 60.0 / (clock - t0));
                    self.reference = Some((clock, x));
                }
                None => self.reference = Some((clock, x)),
                _ => {}
            }
        }
        match self.per_minute {
            Some(r) if chosen && r > XENON_STEADY => text!("en hausse : les barres sortent peu à peu pour compenser"),
            Some(r) if chosen && r < -XENON_STEADY => text!("en baisse : les barres rentrent peu à peu"),
            Some(r) if r > XENON_STEADY => text!("en hausse : les barres vont sortir, pas d'injection, le bore dilue au besoin"),
            Some(r) if r < -XENON_STEADY => text!("en baisse : les barres vont rentrer, le bore injecte au besoin"),
            Some(_) => text!("stable"),
            None => text!("tendance en cours de mesure"),
        }
    }

    /// Raison de ne pas injecter tant que le xénon monte, ou `None`. Le xénon fait sortir les barres
    /// tout seul : du bore ajouté en plus serait à retirer ensuite. Sans xénon lu, rien n'est retenu.
    fn injection_hold(&self, xenon: Option<f64>) -> Option<Text> {
        let x = xenon?;
        match self.per_minute {
            Some(r) if r > XENON_STEADY => Some(text!(
                "le xénon monte encore ({x:.1} %) : il fait sortir les barres tout seul, le bore attend qu'il se stabilise"
            )),
            Some(_) => None,
            None => Some(text!("tendance du xénon en cours de mesure (1 min)")),
        }
    }
}

/// Ce que la phase demande au bore pendant un cycle.
struct Plan {
    dosage: f64,
    filter: f64,
    action: Text,
    waiting: Option<Text>,
}

impl Plan {
    fn idle(filter_idle: f64, action: impl Into<Text>, waiting: Option<Text>) -> Self {
        Self { dosage: 0.0, filter: filter_idle, action: action.into(), waiting }
    }
}

/// Bore, conduit par phases comme dans un REP :
/// - **arrêt** : préborication (reborication après la puissance) jusqu'à la dose réglable, en
///   injection continue puisque les barres sont enfoncées à fond ; jamais de dilution ;
/// - **démarrage** : dilution par à-coups tant que les barres sont hautes et que le cœur ne chauffe
///   pas (approche de la criticité) ; dès que le cœur chauffe, on laisse les barres mener ;
/// - **puissance stable** : barres gardées dans la plage idéale (30-40 % d'insertion par défaut) par
///   petites injections ou dilutions, ce qui compense le xénon au fil des heures ; pas d'injection à
///   faible puissance ni tant que le xénon monte (il fait déjà sortir les barres) ;
/// - **baisse** : rien, la reborication attend que les barres soient enfoncées à fond.
#[derive(Debug, Default)]
pub struct BoronLoop {
    /// Phase vue au cycle précédent : les corrections repartent de zéro quand elle change.
    phase: Phase,
    /// En puissance : correction en cours (hystérésis entre seuils d'action et plage idéale).
    latch: Option<Need>,
    /// À l'arrêt : injection jusqu'à la dose en cours.
    dosing_to_target: bool,
    /// À-coup en cours.
    pulse: Option<Pulse>,
    next_allowed: f64,
    pulses: u32,
    latched_since: Option<f64>,
    /// Correction voulue, à-coup en cours ou à venir.
    wanted: Option<Need>,
    /// Pompe du filtre au bore, puis pompe de dosage (injection), commandées mais qui ne démarrent pas.
    filter_start: PumpStart,
    dosing_start: PumpStart,
    xenon: XenonTrend,
    /// Borication d'urgence en cours (cœur trop chaud, ou barres au plancher et cœur qui chauffe).
    emergency: bool,
}

/// Injection ou dilution de courte durée. Elle se décompte une fois la pompe en marche.
#[derive(Debug, Clone, Copy)]
struct Pulse {
    need: Need,
    /// Durée avec la pompe en marche (s de jeu).
    duration: f64,
    /// Heure de fin (horloge du pilote), repoussée tant que la pompe démarre.
    until: f64,
    /// La pompe n'a pas encore démarré.
    starting: bool,
}

/// Une pompe de bore ne démarre pas si elle reste arrêtée après tout ce temps d'ordre de marche. Le jeu ne
/// distribue le courant que toutes les 2 s réelles environ, à toute vitesse (son code) : elle démarre 0,1 à
/// 2,3 s après l'ordre (journaux de l'auteur des 28 et 29/12), et une coupure passagère de la salle chimie
/// dure jusqu'à 4 s. Il faut donc aussi un minimum en temps réel : à ×4, 6 s de jeu ne durent que 1,5 s.
const PUMP_START_S: f64 = 6.0;
const PUMP_START_REAL_S: f64 = 5.0;

/// Surveille qu'une pompe commandée démarre. L'attente repart de zéro à chaque ordre : le 29/12 à ×4, des
/// à-coups de 1,2 s réelle finissaient avant que la pompe ait du courant, et leur somme passait pour une panne.
#[derive(Debug, Default)]
struct PumpStart {
    /// Durée de l'ordre en cours sans la voir tourner (s de jeu) : depuis que le pilote le donne, et depuis
    /// que le jeu l'a reçu.
    asked: f64,
    waited: f64,
    /// Elle ne démarre pas : gardé jusqu'à ce qu'elle tourne.
    failed: bool,
}

impl PumpStart {
    /// `order` : ordre du pilote, `game` : ordre relu dans le jeu, `least` : le plus petit qui fait tourner
    /// la pompe. Renvoie vrai si elle peut encore démarrer.
    fn update(&mut self, order: f64, game: Option<f64>, least: f64, status: Option<i64>, ctx: &Ctx) -> bool {
        let Some(status) = status else { return false };
        if pump_running(status) {
            *self = Self::default();
            return false;
        }
        if order < least {
            (self.asked, self.waited) = (0.0, 0.0);
            return false;
        }
        let limit = PUMP_START_S.max(PUMP_START_REAL_S * ctx.plant.sim_speed.unwrap_or(1.0));
        self.asked += ctx.dt;
        if game.is_none_or(|game| game >= least) {
            self.waited += ctx.dt;
            self.failed |= self.waited >= limit;
        }
        self.asked < limit
    }
}

/// Pompe du filtre au bore et vannes d'entrée et de sortie de la colonne à ions dans VALVE_PANEL_JSON.
const FILTER_PUMP_ID: &str = "BOMBA_Q2_FILTRADO";
/// Pompe de dosage (injection de bore) dans le même tableau.
const DOSING_PUMP_ID: &str = "BOMBA_Q1_DOSIFICADORA";
const COLUMN_INLET: &str = "Core_Valve_01";
const COLUMN_OUTLET: &str = "Core_Valve_02";

/// Une vanne manuelle de la colonne à ions est fermée. La pompe du filtre tourne quand même (code du jeu),
/// mais ne retire rien.
fn column_closed(plant: &Plant) -> bool {
    [COLUMN_INLET, COLUMN_OUTLET].into_iter().any(|name| plant.valves.get(name).is_some_and(|v| v.closed.unwrap_or(v.position <= 0.5)))
}

/// Pourquoi la pompe du filtre ne démarre pas. Son statut ne dépend pas des vannes (code du jeu) : elle
/// reste arrêtée si son interrupteur est coupé, et l'API ne règle que sa vitesse.
fn filter_pump_off(plant: &Plant) -> Text {
    match plant.valves.pumps.get(FILTER_PUMP_ID) {
        Some(p) if !p.built() || p.flooded == Some(true) || p.maintenance == Some(true) => {
            text!("La filtration ne démarre pas : la pompe du filtre au bore est {}", pump_off_short(Some(p), None))
        }
        _ => text!(
            "La filtration ne démarre pas : allume l'interrupteur de la pompe du filtre au bore, en salle de contrôle ou en salle chimie (le pilote ne règle que sa vitesse)"
        ),
    }
}

/// Pourquoi la pompe de dosage ne démarre pas. Elle n'a pas d'interrupteur, l'ordre d'injection la met en
/// marche : sans travaux ni panne, il ne lui manque que le courant (code du jeu). Ni les vannes ni le
/// réservoir ne l'arrêtent, elle tournerait à sec.
fn dosing_pump_off(plant: &Plant) -> Text {
    match plant.valves.pumps.get(DOSING_PUMP_ID) {
        Some(p) if !p.built() || p.flooded == Some(true) || p.maintenance == Some(true) => {
            text!("L'injection de bore ne démarre pas : la pompe de dosage est {}", pump_off_short(Some(p), None))
        }
        _ => text!("L'injection de bore ne démarre pas : la pompe de dosage n'a pas de courant. Vérifie l'alimentation électrique de la salle chimie"),
    }
}

impl BoronLoop {
    pub fn engage(&mut self) {
        self.restart();
    }

    /// Repart de zéro, sauf la tendance du xénon : elle se mesure aussi sur OFF.
    fn restart(&mut self) {
        *self = Self { xenon: std::mem::take(&mut self.xenon), ..Self::default() };
    }

    /// Passage en MANUEL : on ne laisse jamais une injection ou une dilution en cours.
    pub fn disengage(&mut self, ctx: &mut Ctx) {
        if self.pulse.is_some() || self.dosing_to_target || self.emergency || self.filter_start.failed {
            ctx.out.number(Subsystem::Boron, DOSAGE_VAR, 0.0, 0.01, ctx.clock);
            ctx.out.number(Subsystem::Boron, FILTER_VAR, ctx.settings.boron.filter_idle, 0.01, ctx.clock);
        }
        self.restart();
    }

    pub fn step(
        &mut self,
        ctx: &mut Ctx,
        active: bool,
        phase: &PhaseInfo,
        core_stable: bool,
        ov: &Overrides,
        forecast: &Forecast,
    ) -> SubsystemReport {
        let settings = ctx.settings;
        let s = &settings.boron;
        let p = ctx.plant;
        let mut rep = SubsystemReport::new(Subsystem::Boron);
        rep.line(text!("Phase"), text!("{} : {}", phase.phase.label(), phase.detail));
        rep.line(
            text!("Concentration"),
            if s.shutdown_boration {
                text!("{} (dose à l'arrêt : {:.0} ppm)", show(p.boron_ppm, 0, "ppm"), ctx.boron_dose)
            } else {
                show(p.boron_ppm, 0, "ppm")
            },
        );
        rep.line(text!("Barres"), rods_text(p, settings.commands.rods_100_is_inserted));
        if forecast.boron.is_none() {
            rep.line(text!("Plage en puissance"), band_text(settings));
        }
        rep.line(text!("Xénon"), text!("{} ({})", show(p.xenon, 3, ""), self.xenon.update(p.xenon, ctx.clock, forecast.boron.is_some())));
        for (label, value) in &forecast.lines {
            rep.line(label.clone(), value.clone());
        }
        if let Some((level, message)) = forecast.alert(p.boron_ppm, active, settings) {
            ctx.alert(level, Subsystem::Boron, message);
        }
        if p.criticality.is_some() || p.core_factor.is_some() {
            rep.line(text!("Criticité (jeu)"), text!("{} · facteur cœur {}", show(p.criticality, 2, ""), show(p.core_factor, 3, "")));
        }
        if forecast.boron.is_none()
            && matches!(phase.phase, Phase::Power | Phase::Startup)
            && let Some(ext) = p.rods_extraction
        {
            // Coordination avec les barres : le bore qu'il faudrait pour les ramener au milieu de la plage.
            let center = (s.band_low + s.band_high) / 2.0;
            if let Some(target) = boron_for_extraction(ctx.core, ext, center) {
                let pos = pos_words(center, settings.commands.rods_100_is_inserted);
                rep.line(text!("Bore pour le milieu de la plage"), text!("≈ {target:.0} ppm pour des barres à {pos} (modèle du cœur, xénon actuel)"));
            }
        }
        if p.dosing_pump_dry {
            ctx.alert(Level::Warning, Subsystem::Boron, text!("Pompe d'injection de bore à sec : réservoir d'acide borique vide ?"));
        }
        if !active {
            rep.state = LoopState::Manual;
            return rep;
        }
        if phase.phase != self.phase {
            // Nouvelle phase : on repart de zéro (une injection d'arrêt ne continue pas au démarrage…).
            self.phase = phase.phase;
            self.latch = None;
            self.dosing_to_target = false;
            self.pulse = None;
            self.pulses = 0;
            self.filter_start = PumpStart::default();
            self.dosing_start = PumpStart::default();
        }

        self.wanted = None;
        let mut plan = if let Some(plan) = self.emergency(ctx, phase) {
            plan
        } else {
            match phase.phase {
            Phase::Unknown => {
                Plan::idle(s.filter_idle, text!("aucune"), Some(text!("position des barres ou température du cœur illisible")))
            }
            Phase::Shutdown => self.shutdown(ctx, phase),
            Phase::Startup => self.startup(ctx, phase, ov),
            Phase::Power => self.at_power(ctx, phase, core_stable, ov, forecast),
            Phase::Lowering => {
                self.advance_pulse(ctx.clock, None, None, 0.0, s.wait_s);
                Plan::idle(
                    s.filter_idle,
                    text!("aucune"),
                    Some(text!("baisse de puissance : pas de bore, la reborication se fera une fois les barres enfoncées à fond")),
                )
            }
            }
        };

        // Pompe du filtre qui ne démarre pas : à 0 % le jeu ne montre pas son interrupteur. Un ordre à 1 %
        // la montre en marche dès que le joueur l'allume, et le pilote revient alors à son réglage.
        if self.filter_start.failed && plan.dosage <= 0.0 && matches!(phase.phase, Phase::Startup | Phase::Power) {
            plan.filter = plan.filter.max(PUMP_MIN_ORDER);
        }

        ctx.out.number(Subsystem::Boron, DOSAGE_VAR, plan.dosage, 0.01, ctx.clock);
        ctx.out.number(Subsystem::Boron, FILTER_VAR, plan.filter, 0.01, ctx.clock);
        rep.line(text!("Action"), plan.action);
        rep.line(text!("Ordres"), text!("injection {:.0} g/min, filtre {:.0} %", plan.dosage, plan.filter));
        rep.line(text!("Pompe de dosage"), pump_text(p.dosing_pump_status));
        rep.line(text!("Pompe de filtration"), pump_text(p.filter_pump_status));
        let f = ctx.factors;
        if f.dosing != 1.0 || f.filter != 1.0 {
            rep.line(
                text!("Composants"),
                text!(
                    "dosage ×{:.2}, filtration ×{:.2} : à-coups de {:.1} s (injection) et {:.1} s (dilution)",
                    f.dosing,
                    f.filter,
                    (s.inject_pulse_s / f.dosing).max(0.5),
                    (s.dilute_pulse_s / f.filter).max(0.5)
                ),
            );
        }

        let filter_starting = self.filter_start.update(plan.filter, p.boron_filter_ordered, PUMP_MIN_ORDER, p.filter_pump_status, ctx);
        let dosing_starting = self.dosing_start.update(plan.dosage, p.boron_dosage_ordered, 0.01, p.dosing_pump_status, ctx);
        if let Some(pulse) = &mut self.pulse {
            pulse.starting = match pulse.need {
                Need::Add => dosing_starting,
                Need::Dilute => filter_starting,
            };
            if pulse.starting {
                pulse.until = ctx.clock + pulse.duration;
            }
        }
        let wants_dilution = self.wanted == Some(Need::Dilute);
        if self.filter_start.failed {
            // Rien à filtrer pour l'instant : simple rappel.
            let level = if wants_dilution { Level::Warning } else { Level::Info };
            ctx.alert(level, Subsystem::Boron, filter_pump_off(p));
        }
        if wants_dilution && column_closed(p) {
            ctx.alert(
                Level::Warning,
                Subsystem::Boron,
                text!("La filtration n'agit pas : une vanne de la colonne à ions est fermée. Ouvre à la main celles d'entrée et de sortie (salle chimie)"),
            );
        }
        if self.dosing_start.failed && (plan.dosage > 0.0 || self.wanted == Some(Need::Add)) {
            ctx.alert(Level::Warning, Subsystem::Boron, dosing_pump_off(p));
        }

        rep.state = match plan.waiting {
            Some(reason) => LoopState::Waiting(reason),
            None => LoopState::Active,
        };
        if self.latch.is_some() {
            let since = *self.latched_since.get_or_insert(ctx.clock);
            if ctx.clock - since > 1800.0 {
                ctx.alert(Level::Info, Subsystem::Boron, text!("Correction du bore en cours depuis plus de 30 min"));
            }
        } else {
            self.latched_since = None;
        }
        rep
    }

    /// Fait avancer les à-coups. `want` : correction voulue maintenant ; `blocked` : raison d'attendre
    /// avant d'en commencer un nouveau. Renvoie la correction en cours et la raison d'attente éventuelle.
    fn advance_pulse(
        &mut self,
        clock: f64,
        want: Option<Need>,
        blocked: Option<Text>,
        duration: f64,
        wait: f64,
    ) -> (Option<Need>, Option<Text>) {
        self.wanted = want;
        if let Some(pulse) = self.pulse
            && ((clock >= pulse.until && !pulse.starting) || want != Some(pulse.need))
        {
            self.pulse = None;
            self.next_allowed = clock + wait;
        }
        let mut waiting = None;
        if self.pulse.is_none()
            && let Some(need) = want
        {
            if clock < self.next_allowed {
                waiting = Some(text!("prochain à-coup dans {:.0} s", self.next_allowed - clock));
            } else if let Some(reason) = blocked {
                waiting = Some(reason);
            } else {
                let duration = duration.max(0.5);
                self.pulse = Some(Pulse { need, duration, until: clock + duration, starting: false });
                self.pulses += 1;
            }
        }
        (self.pulse.map(|pulse| pulse.need), waiting)
    }

    fn pulse_left(&self, clock: f64) -> f64 {
        self.pulse.map_or(0.0, |pulse| (pulse.until - clock).max(0.0))
    }

    /// Borication d'urgence : injection continue, sans attendre que le cœur se stabilise, si le cœur
    /// dépasse le seuil d'alarme (sans déjà refroidir), ou si les barres sont au plancher du
    /// régulateur et que le cœur chauffe encore. Elle dure tant que l'une des deux conditions tient.
    /// Rien à l'arrêt (barres enfoncées à fond : c'est la préborication qui agit).
    fn emergency(&mut self, ctx: &mut Ctx, phase: &PhaseInfo) -> Option<Plan> {
        let settings = ctx.settings;
        let s = &settings.boron;
        let p = ctx.plant;
        let was = self.emergency;
        let rate = ctx.temp_rate.unwrap_or(0.0);
        let overheat = p.core_temp.is_some_and(|t| t >= settings.safety.alarm_temp);
        let out_of_reach = rods_out_of_reach(settings, p, ctx.core_target.now, ctx.temp_rate, ctx.core);
        if matches!(phase.phase, Phase::Shutdown | Phase::Unknown) {
            self.emergency = false;
        } else if (overheat && rate > -0.05) || out_of_reach {
            self.emergency = true;
        } else if !overheat && !out_of_reach {
            self.emergency = false;
        }
        if was && !self.emergency {
            // Fin de l'urgence : pas de correction tout de suite (surtout pas de dilution).
            self.latch = None;
            self.pulse = None;
            self.next_allowed = ctx.clock + s.wait_s;
        }
        if !self.emergency {
            return None;
        }
        self.latch = None;
        self.pulse = None;
        self.dosing_to_target = false;
        let temp = show(p.core_temp, 0, "°C");
        let why = if overheat {
            text!("cœur à {temp} (alarme à {:.0} °C)", settings.safety.alarm_temp)
        } else {
            text!("barres au plancher et cœur qui chauffe encore ({temp}, {})", show(ctx.temp_rate, 2, "°C/s"))
        };
        let ppm = p.boron_ppm.unwrap_or(0.0);
        if ppm >= s.max_ppm {
            ctx.alert(Level::Critical, Subsystem::Boron, text!("Borication d'urgence impossible : bore au maximum réglé ({:.0} ppm)", s.max_ppm));
            return Some(Plan::idle(s.filter_idle, text!("borication d'urgence bloquée : {why}"), Some(text!("bore au maximum réglé"))));
        }
        let dosage = s.shutdown_inject_rate.max(s.inject_rate);
        ctx.alert(Level::Warning, Subsystem::Boron, text!("Borication d'urgence : {why}"));
        Some(Plan { dosage, filter: s.filter_idle, action: text!("BORICATION D'URGENCE ({dosage:.0} g/min) : {why}"), waiting: None })
    }

    /// Arrêt : préborication (ou reborication) jusqu'à la dose, jamais de dilution.
    fn shutdown(&mut self, ctx: &mut Ctx, phase: &PhaseInfo) -> Plan {
        let s = &ctx.settings.boron;
        self.advance_pulse(ctx.clock, None, None, 0.0, 0.0);
        let word = if matches!(phase.previous, Phase::Power | Phase::Lowering) { text!("reborication") } else { text!("préborication") };
        if !s.shutdown_boration {
            return Plan::idle(s.filter_idle, text!("aucune"), Some(text!("dose à l'arrêt désactivée : le bore attend le démarrage")));
        }
        let Some(ppm) = ctx.plant.boron_ppm else {
            return Plan::idle(s.filter_idle, text!("aucune"), Some(text!("concentration de bore illisible")));
        };
        // Barres à fond et cœur encore allumé : plus de bore que la dose, jusqu'à ce qu'il reste froid.
        if let Some(goal) = ctx.quench {
            self.dosing_to_target = true;
            return Plan {
                dosage: s.shutdown_inject_rate,
                filter: s.filter_idle,
                action: text!("cœur encore allumé barres à fond : {ppm:.0} → {goal:.0} ppm pour finir l'arrêt"),
                waiting: None,
            };
        }
        let target = ctx.boron_dose;
        if ppm < target - s.shutdown_band {
            self.dosing_to_target = true;
        }
        if ppm >= target {
            self.dosing_to_target = false;
        }
        if self.dosing_to_target {
            return Plan {
                dosage: s.shutdown_inject_rate,
                filter: s.filter_idle,
                action: text!("{word} : {ppm:.0} → {target:.0} ppm (injection continue, barres enfoncées à fond)"),
                waiting: None,
            };
        }
        let action = if ppm > target + 50.0 {
            text!("dose atteinte : {ppm:.0} ppm pour {target:.0} visés, l'excédent sera dilué ensuite s'il gêne")
        } else {
            text!("dose atteinte : {ppm:.0} ppm pour {target:.0} visés")
        };
        Plan::idle(s.filter_idle, action, Some(text!("dose prête ({ppm:.0} ppm), le bore attend le démarrage")))
    }

    /// Démarrage : dilution par à-coups tant que les barres sont hautes et que le cœur ne chauffe pas.
    fn startup(&mut self, ctx: &mut Ctx, phase: &PhaseInfo, ov: &Overrides) -> Plan {
        let settings = ctx.settings;
        let s = &settings.boron;
        let p = ctx.plant;
        let ext = p.rods_extraction.unwrap_or(0.0);
        let rods_high = ext > s.too_withdrawn;
        let floor = s.startup_min_ppm.max(0.5);
        let has_boron = p.boron_ppm.is_some_and(|c| c > floor);
        let want = (s.startup_dilution && rods_high && !phase.heating && has_boron).then_some(Need::Dilute);
        let blocked = if ov.rods_max_extraction.is_some() {
            Some(text!("sécurité active : pas de dilution"))
        } else if ctx.temp_rate.is_none() {
            Some(text!("vitesse de chauffe du cœur pas encore mesurée"))
        } else {
            None
        };
        // Filtration améliorée : à-coups raccourcis d'autant (même quantité de bore retirée).
        let duration = s.startup_pulse_s / ctx.factors.filter;
        let wait_s = settings.startup().dilution_wait_s;
        let (active, waiting) = self.advance_pulse(ctx.clock, want, blocked, duration, wait_s);
        if let Some(Need::Dilute) = active {
            return Plan {
                dosage: 0.0,
                filter: s.dilute_speed,
                action: text!(
                    "dilution vers la criticité (à-coup n° {}, encore {:.0} s, puis {:.0} s pour voir si le cœur chauffe)",
                    self.pulses,
                    self.pulse_left(ctx.clock),
                    wait_s
                ),
                waiting: None,
            };
        }
        let rods_limit = if settings.commands.rods_100_is_inserted {
            text!("insertion sous {:.0} %", 100.0 - s.too_withdrawn)
        } else {
            text!("sortie au-delà de {:.0} %", s.too_withdrawn)
        };
        let (action, reason) = if !s.startup_dilution {
            (text!("aucune"), text!("dilution au démarrage désactivée"))
        } else if phase.heating {
            (text!("aucune : le cœur chauffe, les barres mènent la montée"), text!("le cœur chauffe, pas besoin de diluer"))
        } else if !rods_high {
            (
                text!("aucune : sors d'abord les barres ({rods_limit}) ; si le cœur ne chauffe toujours pas, le pilote diluera"),
                text!("barres pas encore assez sorties pour diluer"),
            )
        } else if !has_boron {
            ctx.alert(
                Level::Warning,
                Subsystem::Boron,
                text!("Barres hautes et cœur qui ne chauffe pas, mais plus de bore à retirer (xénon ?) : attends ou vérifie le cœur"),
            );
            (text!("aucune : plus de bore à retirer"), text!("plus de bore à retirer"))
        } else {
            (text!("dilution par à-coups vers la criticité"), text!("entre deux à-coups de dilution"))
        };
        Plan::idle(s.filter_idle, action, Some(waiting.unwrap_or(reason)))
    }

    /// Puissance, une fois le réacteur stable : bore amené au niveau qui fait tenir le cœur le plus
    /// longtemps, ou barres gardées dans la plage idéale (compense le xénon).
    fn at_power(&mut self, ctx: &mut Ctx, phase: &PhaseInfo, core_stable: bool, ov: &Overrides, forecast: &Forecast) -> Plan {
        let settings = ctx.settings;
        let s = &settings.boron;
        let p = ctx.plant;
        if !phase.stable {
            self.latch = None;
            self.advance_pulse(ctx.clock, None, None, 0.0, s.wait_s);
            return Plan::idle(
                s.filter_idle,
                text!("aucune"),
                Some(text!(
                    "en puissance depuis {:.0} s, le bore attend {:.0} s de stabilité",
                    phase.elapsed_s, settings.phase.stable_delay_s
                )),
            );
        }
        if let Some(boron) = forecast.boron {
            return self.toward_goal(ctx, boron.goal, core_stable, ov);
        }
        let ext = p.rods_extraction.unwrap_or(50.0);
        // Hystérésis : on démarre hors des seuils, on s'arrête dans la plage idéale.
        if ext < s.too_inserted {
            self.latch = Some(Need::Add);
        } else if ext > s.too_withdrawn {
            self.latch = Some(Need::Dilute);
        }
        match self.latch {
            Some(Need::Add) if ext >= s.band_low => self.latch = None,
            Some(Need::Dilute) if ext <= s.band_high => self.latch = None,
            _ => {}
        }
        // Faible puissance : les barres restent près de la position d'allumage quel que soit le bore
        // (dans le jeu, l'allumage n'en dépend pas, le bore ne change que la chaleur par %). Le pilote
        // n'injecte que si le bore peut ramener les barres dans la plage sous le maximum réglé ;
        // sinon il monterait jusqu'au maximum pour ne les déplacer que de quelques %.
        // Xénon en hausse : il fait sortir les barres tout seul, le pilote n'ajoute pas de bore qu'il
        // faudrait ensuite retirer. La borication d'urgence et la dilution ne sont pas concernées.
        if self.latch == Some(Need::Add) {
            let hold = low_power_hold(ctx.core, ext, settings)
                .map(|reason| (text!("aucune : faible puissance"), reason))
                .or_else(|| self.xenon.injection_hold(p.xenon).map(|reason| (text!("aucune : le xénon s'en charge"), reason)));
            if let Some((action, reason)) = hold {
                self.latch = None;
                self.advance_pulse(ctx.clock, None, None, 0.0, s.wait_s);
                return Plan::idle(s.filter_idle, action, Some(reason));
            }
        }
        let ppm = p.boron_ppm.unwrap_or(0.0);
        let blocked = match self.latch {
            // Une injection fait baisser la réactivité : elle n'attend pas que le cœur se stabilise
            // (dans le jeu, le 2026-12-17, le bore a attendu pendant que le cœur s'emballait), sauf
            // s'il refroidit déjà vite. Une dilution, elle, attend toujours.
            Some(Need::Dilute) if !core_stable => Some(text!("attend que la température du cœur se stabilise")),
            Some(Need::Add) if ctx.temp_rate.is_some_and(|r| r < -s.max_temp_rate) => {
                Some(text!("le cœur refroidit déjà vite : l'injection attend"))
            }
            Some(Need::Add) if ppm >= s.max_ppm => {
                ctx.alert(Level::Warning, Subsystem::Boron, text!("Barres trop enfoncées mais bore au maximum réglé"));
                Some(text!("concentration maximale atteinte ({:.0} ppm)", s.max_ppm))
            }
            Some(Need::Dilute) if ov.rods_max_extraction.is_some() => Some(text!("sécurité active : pas de dilution")),
            Some(Need::Dilute) if p.boron_ppm.is_some_and(|c| c <= 0.5) => {
                ctx.alert(
                    Level::Warning,
                    Subsystem::Boron,
                    text!("Barres trop sorties mais plus de bore à retirer (xénon ?) : baisse la température visée du cœur, ou prévois un arrêt"),
                );
                Some(text!("plus de bore à retirer"))
            }
            _ => None,
        };
        // Dosage ou filtration améliorés : à-coups raccourcis d'autant (même quantité de bore) ; plus
        // longs quand les barres sont loin de la plage (le bore agit peu par ppm, voir PULSE_SCALE_EXT).
        let center = (s.band_low + s.band_high) / 2.0;
        let scale = ((ext - center).abs() / PULSE_SCALE_EXT).clamp(1.0, MAX_PULSE_SCALE);
        let duration = scale
            * if self.latch == Some(Need::Add) { s.inject_pulse_s / ctx.factors.dosing } else { s.dilute_pulse_s / ctx.factors.filter };
        let (active, waiting) = self.advance_pulse(ctx.clock, self.latch, blocked, duration, s.wait_s);
        let (dosage, filter) = match active {
            Some(Need::Add) => (s.inject_rate, s.filter_idle),
            Some(Need::Dilute) => (0.0, s.dilute_speed),
            None => (0.0, s.filter_idle),
        };
        let left = self.pulse_left(ctx.clock);
        let action = match (active, self.latch) {
            (Some(Need::Add), _) => text!("injection de bore (à-coup n° {}, encore {left:.0} s)", self.pulses),
            (Some(Need::Dilute), _) => text!("dilution (à-coup n° {}, encore {left:.0} s)", self.pulses),
            (None, Some(Need::Add)) => text!("barres trop enfoncées : injections en cours"),
            (None, Some(Need::Dilute)) => text!("barres trop sorties : dilutions en cours"),
            (None, None) => text!("aucune : barres dans la plage idéale"),
        };
        Plan { dosage, filter, action, waiting }
    }

    /// Puissance, niveau de bore choisi par le pilote : petites doses suivies d'une attente, le temps que
    /// les barres compensent. Les barres vont où il faut, sans plage idéale.
    fn toward_goal(&mut self, ctx: &mut Ctx, goal: Option<f64>, core_stable: bool, ov: &Overrides) -> Plan {
        let s = &ctx.settings.boron;
        let p = ctx.plant;
        let ppm = p.boron_ppm.unwrap_or(0.0);
        let goal = goal.map(|goal| goal.min(s.max_ppm));
        self.latch = goal.filter(|_| p.boron_ppm.is_some()).map(|goal| if goal > ppm { Need::Add } else { Need::Dilute });
        let cold = p.core_temp.is_some_and(|t| t < ctx.core_target.now - DOSE_MAX_COLD);
        let blocked = match self.latch {
            _ if ov.rods_max_extraction.is_some() => Some(text!("sécurité active : le bore attend")),
            _ if !core_stable => Some(text!("attend que la température du cœur se stabilise")),
            Some(Need::Add) if cold => Some(text!("attend que le cœur revienne près de sa température")),
            _ => None,
        };
        // Le jeu verse une dose par minute de jeu, d'un coup : un à-coup en donne une ou deux, quelle que
        // soit la distance. Une filtration est continue : plus longue quand le but est loin.
        let duration = match self.latch {
            Some(Need::Dilute) => {
                let far = goal.map_or(0.0, |goal| (ppm - goal) / DILUTE_SCALE_PPM);
                s.dilute_pulse_s / ctx.factors.filter * far.clamp(1.0, MAX_PULSE_SCALE)
            }
            _ => s.inject_pulse_s / ctx.factors.dosing,
        };
        let (active, waiting) = self.advance_pulse(ctx.clock, self.latch, blocked, duration, s.wait_s);
        let (dosage, filter) = match active {
            Some(Need::Add) => (s.inject_rate, s.filter_idle),
            Some(Need::Dilute) => (0.0, s.dilute_speed),
            None => (0.0, s.filter_idle),
        };
        let left = self.pulse_left(ctx.clock);
        let action = match (goal, active) {
            (Some(goal), Some(Need::Add)) => {
                text!("bore {ppm:.0} → {goal:.0} ppm : injection (à-coup n° {}, encore {left:.0} s)", self.pulses)
            }
            (Some(goal), Some(Need::Dilute)) => {
                text!("bore {ppm:.0} → {goal:.0} ppm : dilution (à-coup n° {}, encore {left:.0} s)", self.pulses)
            }
            (Some(goal), None) => text!("bore {ppm:.0} → {goal:.0} ppm, par petites doses : le cœur tiendra plus longtemps"),
            (None, _) => text!("aucune : le niveau de bore convient"),
        };
        Plan { dosage, filter, action, waiting }
    }
}

/// En puissance, un à-coup de bore dure sa durée réglée pour [`PULSE_SCALE_EXT`] % d'écart entre les
/// barres et le milieu de la plage idéale, et jusqu'à [`MAX_PULSE_SCALE`] fois plus au-delà. Dans le
/// jeu, le bore agit sur toute la chaleur du cœur (1 − ppm/3500) : ramener des barres de 35 à 65 %
/// d'extraction demande de diviser par deux (3500 − ppm), soit des centaines de ppm ; des à-coups
/// fixes de quelques secondes y mettraient des heures.
const PULSE_SCALE_EXT: f64 = 5.0;
/// Niveau de bore choisi par le pilote : un à-coup de dilution s'allonge au-delà de cet écart (ppm), et
/// une dose attend si le cœur est plus froid que sa consigne de plus que cela (°C).
const DILUTE_SCALE_PPM: f64 = 100.0;
const DOSE_MAX_COLD: f64 = 3.0;
/// En puissance, pas d'injection tant que les barres sont à moins de cet écart (% d'extraction) de
/// la position d'allumage : faible puissance, le bore ne les ferait pas sortir.
const LOW_POWER_EXT: f64 = 2.0;

/// Faible puissance pour le bore : la raison de ne pas injecter, ou `None` si le bore peut ramener
/// les barres dans la plage.
///
/// Le critère se déduit de ce que le jeu remonte, pas d'un seuil en MW ou en position fixe : le bore
/// qu'il faudrait pour ramener les barres au bord de la plage idéale (modèle du cœur appris en marche,
/// sans xénon ni iode) dépasse le maximum réglé. Ce bore ne dépend que de la chaleur que la centrale
/// demande au cœur, quels que soient ses turbines, ses composants améliorés, le bore déjà injecté ou le
/// xénon : le critère ne bascule pas à mesure qu'ils montent. Le 2026-12-22, il comptait encore le xénon
/// et l'iode du moment : à 20 MW constants, leur hausse a fait descendre ce bore de 3 181 à 2 999 ppm,
/// la retenue a lâché et le pilote a injecté 370 ppm. Le 2026-12-18, dans une partie à une seule
/// turbine (réseau 20 MW, barres à 91 % d'insertion, 5 % au-dessus de l'allumage), il fallait
/// ≈ 3 260 ppm pour 40 % d'insertion : l'ancien critère (barres à moins de 2 % de l'allumage) ne se
/// déclenchait pas et le bore montait pour rien.
fn low_power_hold(core: &CoreView, ext: f64, settings: &Settings) -> Option<Text> {
    core.factor?;
    let s = &settings.boron;
    let inserted_100 = settings.commands.rods_100_is_inserted;
    if ext < core.onset + LOW_POWER_EXT {
        return Some(text!(
            "faible puissance : barres près de la position d'allumage ({}), le bore n'y changerait rien",
            pos_words(core.onset, inserted_100)
        ));
    }
    let clean = Chemistry { xenon: 0.0, iodine: 0.0, ..core.chemistry };
    let need = boron_needed(core, ext, s.band_low, clean)?;
    (need > s.max_ppm).then(|| {
        text!(
            "faible puissance : sans xénon, il faudrait ≈ {need:.0} ppm pour ramener les barres à {}, plus que le maximum \
             réglé ({:.0} ppm) ; le bore attend que la demande monte",
            pos_words(s.band_low, inserted_100),
            s.max_ppm
        )
    })
}

/// Une position (en % d'extraction) en mots, dans le sens d'affichage du jeu : « 40 % d'insertion ».
pub(super) fn pos_words(extraction: f64, inserted_100: bool) -> Text {
    if inserted_100 { text!("{:.0} % d'insertion", 100.0 - extraction) } else { text!("{extraction:.0} % de sortie") }
}
/// Part du seuil de pic de puissance du jeu permise en un mouvement des barres.
const PEAK_SAFE_FRACTION: f64 = 0.6;
/// Durée d'un cycle de fission du jeu (s de jeu), sur lequel il compte les pics de puissance.
const FISSION_CYCLE_S: f64 = 0.8;
/// Sortie continue (ordre plafonné par mouvement) : un mouvement par seconde au plus, au lieu de
/// l'attente anti-claquement, pour suivre une prise de charge des turbines.
const RAMP_INTERVAL_S: f64 = 1.0;
/// Fin de la montée en température : la vitesse visée baisse en approchant la cible, pour y
/// arriver en douceur (cette constante de temps, s) plutôt que de la dépasser.
const LANDING_S: f64 = 40.0;
/// Changer de sens demande un écart de cette fois la zone morte des barres.
const REVERSE_BAND: f64 = 2.0;
/// À faible puissance, la zone morte des barres ne dépasse pas cette part de la chaleur demandée.
const REL_DEADBAND: f64 = 0.3;
/// La température est « tenue » à moins de cet écart de sa consigne (°C) ; les barres suivent alors la
/// chaleur demandée à cela près (CORE_FACTOR) : le jeu garde la température immobile sur ≈ 0,4.
/// Pas à très faible puissance (moins de [`HELD_MIN`]) : quelques centièmes y sont toute la chaleur.
const HELD_BAND: f64 = 1.5;
const HELD_MIN: f64 = 0.5;
const HELD_STEP: f64 = 0.03;
/// Température tenue : temps laissé à un ordre pour se voir dans la chaleur et la position lues (s de jeu ;
/// plus long quand le jeu va plus vite que ×4), et nombre de fois ce temps au-delà duquel des barres qui
/// n'arrivent pas (à [`ARRIVED`] % près) ne sont plus attendues.
const ORDER_SEEN_S: f64 = 6.0;
const STUCK_LAGS: f64 = 4.0;
const ARRIVED: f64 = 0.05;
/// Une hausse de température compte si elle dure ce temps (s de jeu), ou si elle dépasse cela (°C).
const CONFIRM_S: f64 = 1.5;
const CONFIRM_MAX: f64 = 1.0;
const MAX_PULSE_SCALE: f64 = 6.0;

/// Bore qui mettrait les barres à `target` % d'extraction à chaleur égale, d'après le modèle du cœur
/// (xénon et iode actuels) : la chaleur est proportionnelle à (1 − ppm/3500) × (extraction − allumage).
pub fn boron_for_extraction(core: &CoreView, extraction: f64, target: f64) -> Option<f64> {
    boron_needed(core, extraction, target, core.chemistry)
}

/// Le même calcul, avec le xénon et l'iode de `chemistry` au lieu de ceux du moment.
fn boron_needed(core: &CoreView, extraction: f64, target: f64, chemistry: Chemistry) -> Option<f64> {
    if core.lit() != Some(true) || extraction < core.onset + 2.0 || target <= core.onset + 1.0 {
        return None;
    }
    let chem = core.curve.chemistry_for(core.signed_factor_at(extraction), target)?;
    Some(chemistry.ppm_for(chem))
}

/// Hausse de CORE_FACTOR d'un cycle de fission à l'autre que le jeu compte comme pic de puissance
/// (plus d'iode pendant 5 min, donc plus de xénon) : 0,5 en difficulté Normale, 0,2 au-delà.
pub fn peak_threshold(plant: &Plant) -> f64 {
    if plant.difficulty.is_some_and(|d| d < 2.0) { 0.5 } else { 0.2 }
}

/// Sortie maximale des barres en un mouvement (% d'extraction) : de quoi rester à
/// [`PEAK_SAFE_FRACTION`] du seuil de pic de puissance, avec la sensibilité actuelle des barres.
fn max_withdrawal(ctx: &Ctx) -> f64 {
    PEAK_SAFE_FRACTION * peak_threshold(ctx.plant) / ctx.core.slope.max(0.05)
}

/// Plus petit pas envoyé aux barres (%) : le centième dans un cœur à une cellule, plus fin quand un
/// centième y change plusieurs fois plus la chaleur (le jeu place les barres où on lui dit, sans arrondi).
fn rod_step(core: &CoreView) -> f64 {
    (0.01 / core.steepness()).max(0.001)
}

/// Seuils du bore en puissance, dans le sens d'affichage du jeu.
fn band_text(settings: &Settings) -> Text {
    let s = &settings.boron;
    if settings.commands.rods_100_is_inserted {
        text!(
            "idéale {:.0}-{:.0} % d'insertion ; bore au-delà de {:.0} %, dilution sous {:.0} %",
            100.0 - s.band_high,
            100.0 - s.band_low,
            100.0 - s.too_inserted,
            100.0 - s.too_withdrawn
        )
    } else {
        text!(
            "idéale {:.0}-{:.0} % de sortie ; bore sous {:.0} %, dilution au-delà de {:.0} %",
            s.band_low, s.band_high, s.too_inserted, s.too_withdrawn
        )
    }
}

/// Gain affiché avec 4 chiffres significatifs, sans zéros inutiles (1.5, 0.0002, 0.3333).
fn short(x: f64) -> String {
    let text = super::components::significant(x, 4);
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_string() } else { text }
}

fn pump_text(status: Option<i64>) -> Text {
    match status {
        Some(st) if pump_running(st) => text!("en marche"),
        Some(5) => text!("sans courant"),
        Some(_) => text!("arrêtée"),
        None => Text::raw("—"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le cœur de la partie de l'auteur, d'après la carte du bore et du cœur le 2026-12-18.
    fn core(ppm: f64, xenon: f64, iodine: f64, ext: f64, onset: f64) -> CoreView {
        let chemistry = Chemistry { ppm, xenon, iodine, advanced: false };
        CoreView::single(onset, 0.97, chemistry, Some(0.97 * chemistry.factor() * (ext - onset)))
    }

    #[test]
    fn faible_puissance_deduite_du_coeur_et_non_d_un_seuil_fixe() {
        let settings = Settings::default();
        // Une turbine, réseau 20 MW : barres à 91 % d'insertion, allumage à 96,3 %, 983 ppm.
        let partie = core(983.0, 1.674, 14.58, 9.0, 3.7);
        let reason = low_power_hold(&partie, 9.0, &settings).expect("faible puissance");
        assert!(reason.contains("maximum réglé"), "{reason}");
        let need = boron_for_extraction(&partie, 9.0, settings.boron.band_low).unwrap();
        assert!((3200.0..3350.0).contains(&need), "{need:.0} ppm");
        // Le même cœur, avec un maximum réglé plus haut que le bore nécessaire : le bore peut agir.
        let mut high_max = settings.clone();
        high_max.boron.max_ppm = 3400.0;
        assert_eq!(low_power_hold(&partie, 9.0, &high_max), None);
        // Plus de chaleur demandée (barres à 70 % d'insertion) : la plage est atteignable.
        let power = core(983.0, 1.674, 14.58, 30.0, 3.7);
        assert_eq!(low_power_hold(&power, 30.0, &settings), None);
        // Barres presque à l'allumage : faible puissance, même sans modèle de bore utilisable.
        let idle = core(983.0, 0.0, 0.0, 4.5, 3.7);
        assert!(low_power_hold(&idle, 4.5, &settings).is_some_and(|r| r.contains("allumage")));
        // Sans CORE_FACTOR lu, rien n'est décidé ici.
        let unknown = CoreView { factor: None, ..partie };
        assert_eq!(low_power_hold(&unknown, 9.0, &settings), None);
    }

    #[test]
    fn faible_puissance_ne_depend_pas_du_xenon() {
        let settings = Settings::default();
        // Journal du 2026-12-22, même chaleur demandée (CORE_FACTOR 3,7) : au lancement, puis au
        // moment où l'ancien critère a lâché, puis après 370 ppm injectés.
        let states = [
            (2074.4, 10.17, 36.27, 16.35),
            (2074.4, 26.86, 55.95, 23.59),
            (2446.7, 30.97, 58.48, 32.67),
        ];
        for (ppm, xenon, iodine, ext) in states {
            let view = core(ppm, xenon, iodine, ext, 3.75);
            assert!((view.factor.unwrap() - 3.7).abs() < 0.2, "CORE_FACTOR {:?}", view.factor);
            let reason = low_power_hold(&view, ext, &settings).expect("faible puissance");
            assert!(reason.contains("≈ 32"), "{reason}");
        }
        // Avec le xénon du moment, ce bore passe sous le maximum : c'est ce qui faisait injecter.
        let view = core(2074.4, 26.86, 55.95, 23.59, 3.75);
        assert!(boron_for_extraction(&view, 23.59, settings.boron.band_low).unwrap() < settings.boron.max_ppm);
    }

    #[test]
    fn le_xenon_en_hausse_retient_l_injection() {
        let mut trend = XenonTrend::default();
        assert_eq!(trend.injection_hold(None), None, "sans xénon lu, rien n'est retenu");
        trend.update(Some(30.344), 0.0, false);
        assert!(trend.injection_hold(Some(30.344)).unwrap().contains("en cours de mesure"));
        // Journal du 2026-12-22 : +0,15 % de xénon par minute à 30 %, affiché « stable » jusque-là.
        assert!(trend.update(Some(30.49), 60.0, false).contains("en hausse"));
        assert!(trend.injection_hold(Some(30.49)).unwrap().contains("monte encore"));
        // À l'équilibre, ou en baisse, le bore peut de nouveau agir.
        assert_eq!(trend.update(Some(30.495), 120.0, false), "stable");
        assert_eq!(trend.injection_hold(Some(30.495)), None);
        assert!(trend.update(Some(30.2), 180.0, false).contains("en baisse"));
        assert_eq!(trend.injection_hold(Some(30.2)), None);
    }
}
