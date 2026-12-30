//! Vitesse des pompes primaires choisie par le pilote ([`PrimarySettings::auto`]).
//!
//! Lu dans le code du jeu et dans les journaux de l'auteur (27 au 30/12/2026) :
//! - la vapeur d'un GV est proportionnelle au débit de sa pompe primaire et à l'écart entre le cœur et l'eau du
//!   GV : 1,05 pour 1 000 L/min et par °C, de 250 à 750 L/min ;
//! - la tuyauterie passe au plus [`PIPE_LPM`] L/min par circuit : une pompe de 1 500 L/min ne donne plus rien
//!   au-dessus de 67 % ;
//! - une pompe s'use en proportion de sa vitesse ;
//! - le jeu demande l'arrêt d'urgence, cœur allumé, si aucune pompe primaire n'atteint 7,5 % (10 % en difficulté
//!   avancée). Son autopilote suit lui aussi la puissance de chaque circuit, sans descendre sous 15 % (20 %).
//!
//! Pompe à 50 %, 1 500 L/min, cœur à 350 °C : le GV fait 49 de vapeur, son maximum, quand 140 MW en demandent 11 ;
//! le reste part au condenseur. Le pilote cherche donc, pour chaque circuit dont la turbine est en charge, la
//! vitesse la plus basse qui donne ce que prend la turbine et la réserve du profil ([`Need`]).
//!
//! Il ne court pas après la température du cœur ([`super::core_target`]) : celle-ci se choisit pour des pompes à
//! leur vitesse réglée ([`usual`]), pas à celle du moment ; la vitesse se règle ensuite pour le cœur tel qu'il est.
//!
//! Une hausse se fait en [`RAISE_AFTER_S`] s, une baisse attend [`LOWER_AFTER_S`] s de vapeur en trop puis va
//! lentement ([`LOWER_RATE`]) : le cœur garde sa température presque sans bouger les barres.

use super::core_target::{CoreTarget, Need, Situation, SteamLaw};
use super::plant::{LOOPS, Plant};
use super::settings::{PrimarySettings, Settings};
use super::{DriftWatch, Factors, PhaseInfo};
use crate::lang::{Text, text};
use crate::pid::SafeClamp;

/// Débit que la tuyauterie primaire laisse passer dans un circuit (L/min).
const PIPE_LPM: f64 = 1000.0;
/// Débit le plus bas vu en production dans les journaux de l'auteur, sans alarme (L/min) : une petite pompe ne
/// descend pas en dessous, mais jamais au-delà de 25 %, la vitesse « Lent » du jeu.
const SEEN_LPM: f64 = 250.0;
const SLOW_PCT: f64 = 25.0;
/// La vitesse va par pas de tant (%).
const STEP: f64 = 5.0;
/// Attente avant d'accélérer, puis avant de ralentir (s de jeu), et vitesse d'une baisse (%/s).
const RAISE_AFTER_S: f64 = 5.0;
const LOWER_AFTER_S: f64 = 300.0;
const LOWER_RATE: f64 = 0.1;
/// Une turbine qui n'est plus en charge rend la pompe à sa vitesse réglée après ce temps (s).
const RELEASE_AFTER_S: f64 = 30.0;
/// GV qui perd sa pression : la pompe accélère de [`SHORT_STEP`] % tous les [`SHORT_EVERY_S`] s.
const SHORT_BAR: f64 = 10.0;
const SHORT_STEP: f64 = 10.0;
const SHORT_EVERY_S: f64 = 20.0;
/// GV plus haut que la pression tenue par le contournement (bar) : il fait déjà plus de vapeur qu'il n'en sort.
const FULL_BAR: f64 = 2.0;
/// Pompe secondaire presque à fond (%) : plus de vapeur viderait le GV.
const FEED_LIMIT_PCT: f64 = 95.0;
/// Si c'est le pilote qui a accéléré, il revient de [`SHORT_STEP`] % après ce temps, et s'y tient [`CAP_S`] s.
const STARVED_S: f64 = 20.0;
const CAP_S: f64 = 1800.0;
/// Cœur plus chaud que prévu (°C) : pompes à leur vitesse réglée au moins, puis pas de baisse.
const CORE_HOT: f64 = 10.0;
const CORE_WARM: f64 = 2.0;

/// Vitesses choisies ; `None` : la vitesse réglée par le joueur.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PumpSpeeds {
    pub target: [Option<f64>; LOOPS],
    /// La pompe peut encore donner plus de vapeur à la turbine.
    pub can_rise: [bool; LOOPS],
    /// Le GV se vide : ralentir sans attendre.
    pub hurry: [bool; LOOPS],
    /// Pour la carte des pompes, circuit par circuit.
    pub note: [Option<Text>; LOOPS],
}

impl PumpSpeeds {
    /// Le pilote règle la vapeur par la vitesse d'au moins une pompe.
    pub fn adapting(&self) -> bool {
        self.target.iter().any(Option::is_some)
    }

    /// Rampe de la pompe `i` (%/s), `ramp` étant celle du joueur.
    pub fn ramp_rate(&self, i: usize, current: f64, ramp: f64) -> f64 {
        let lowering = self.target[i].is_some_and(|target| target < current);
        if lowering && !self.hurry[i] { ramp.min(LOWER_RATE) } else { ramp }
    }
}

#[derive(Debug, Default)]
struct Pump {
    speed: Option<f64>,
    raise: DriftWatch,
    lower: DriftWatch,
    release: DriftWatch,
    short_at: Option<f64>,
    starved: DriftWatch,
    /// Vitesse à ne pas dépasser, et jusqu'à quand : au-dessus, le GV se vidait.
    cap: Option<(f64, f64)>,
    /// Rendue à sa vitesse réglée, jusqu'à ce que sa turbine reprenne de la charge.
    released: bool,
}

#[derive(Debug, Default)]
pub struct PumpSpeedLoop {
    pumps: [Pump; LOOPS],
}

/// Vitesse au-delà de laquelle le débit n'augmente plus (%).
pub fn useful_speed(capacity: Option<f64>) -> f64 {
    capacity.filter(|c| *c > 0.0).map_or(100.0, |c| (100.0 * PIPE_LPM / c).ceil().min(100.0))
}

/// Vitesses entre lesquelles le pilote choisit (%).
pub fn range(s: &PrimarySettings, capacity: Option<f64>) -> (f64, f64) {
    let useful = useful_speed(capacity);
    let seen = capacity.filter(|c| *c > 0.0).map_or(SLOW_PCT, |c| (100.0 * SEEN_LPM / c).ceil().min(SLOW_PCT));
    (s.min_speed.max(seen).min(useful), useful)
}

/// Vitesse réglée par le joueur pour la pompe `i`, dans ces limites : celle pour laquelle se choisit la température
/// du cœur.
pub fn usual(i: usize, p: &Plant, settings: &Settings, factors: &Factors) -> f64 {
    let (min, max) = range(&settings.primary, p.primary[i].capacity);
    set_speed(i, settings, factors).clamp_safe(min, max)
}

/// Vitesse réglée par le joueur ; pompe améliorée : celle qui garde le débit d'origine, s'il l'a demandé.
pub fn set_speed(i: usize, settings: &Settings, factors: &Factors) -> f64 {
    let speed = settings.primary.speed;
    if settings.components.keep_primary_flow { (speed / factors.primary_pumps[i]).clamp(0.0, 100.0) } else { speed }
}

fn steady_note(speed: f64) -> Text {
    text!("{speed:.0} % : la vapeur de la turbine, et une réserve si la demande monte")
}

fn starved_note(speed: f64) -> Text {
    text!("{speed:.0} % gardés : la pompe du GV n'apporte pas assez d'eau pour plus de vapeur")
}

fn step_up(speed: f64) -> f64 {
    (speed / STEP).ceil() * STEP
}

/// L'eau n'arrive pas assez vite dans le GV pour qu'il fasse plus de vapeur.
fn starved(i: usize, p: &Plant, settings: &Settings) -> bool {
    let s = &settings.steam_gen;
    p.sg_level(i, s.capacity).is_some_and(|level| level < s.low_limit) || p.loops[i].pump_speed.is_some_and(|x| x >= FEED_LIMIT_PCT)
}

impl PumpSpeedLoop {
    /// `led` : les pompes suivent le pilote. `phase` et `core` : ceux de ce cycle.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        led: bool,
        p: &Plant,
        settings: &Settings,
        factors: &Factors,
        phase: &PhaseInfo,
        at: Situation,
        core: &CoreTarget,
        law: &SteamLaw,
        clock: f64,
    ) -> PumpSpeeds {
        let mut out = PumpSpeeds::default();
        for i in 0..LOOPS {
            let pump = &mut self.pumps[i];
            if !led || !settings.primary.auto || !p.primary[i].running() || p.loops[i].held {
                *pump = Pump::default();
                continue;
            }
            let loaded = at.loaded[i] && at.core_held;
            pump.released |= pump.release.check(!loaded, clock, RELEASE_AFTER_S);
            pump.released &= !loaded;
            if pump.released || pump.speed.is_none() && !loaded && !p.any_coupled() {
                *pump = Pump { released: true, ..Pump::default() };
                out.note[i] = Some(text!("attend que le cœur et la turbine soient en production"));
                continue;
            }
            // Pilote relancé, turbine couplée : la pompe part de sa vitesse du moment.
            let (min, max) = range(&settings.primary, p.primary[i].capacity);
            let usual = usual(i, p, settings, factors);
            let start = pump.speed.or(p.primary[i].ordered).unwrap_or(usual).clamp_safe(min, max);
            let (speed, note) =
                if loaded { pump.choose(i, p, settings, phase, at, core, law, start, usual, (min, max), clock) } else { (start, None) };
            pump.speed = Some(speed);
            out.target[i] = Some(speed);
            out.hurry[i] = pump.cap.is_some_and(|(cap, _)| speed >= cap);
            out.can_rise[i] = loaded && speed < max && !starved(i, p, settings);
            out.note[i] = note;
        }
        out
    }
}

impl Pump {
    fn wait(&mut self) {
        self.raise.reset();
        self.lower.reset();
    }

    #[allow(clippy::too_many_arguments)]
    fn choose(
        &mut self,
        i: usize,
        p: &Plant,
        settings: &Settings,
        phase: &PhaseInfo,
        at: Situation,
        core: &CoreTarget,
        law: &SteamLaw,
        speed: f64,
        usual: f64,
        (min, max): (f64, f64),
        clock: f64,
    ) -> (f64, Option<Text>) {
        let l = &p.loops[i];
        let plan = settings.plan();
        let over = p.core_temp.map_or(0.0, |t| t - core.now);
        // Jamais sous la vitesse réglée : profil Puissance, Demande totale, cœur trop chaud.
        let floor = if plan.pumps_never_slower || at.all_out || over > CORE_HOT { usual } else { min };
        if speed < floor {
            self.wait();
            return (floor, Some(text!("{floor:.0} % au moins, la vitesse réglée")));
        }

        let starved = starved(i, p, settings);
        if self.starved.check(starved && speed > usual, clock, STARVED_S) {
            self.wait();
            self.starved.reset();
            let speed = (speed - SHORT_STEP).max(usual);
            self.cap = Some((speed, clock + CAP_S));
            return (speed, Some(starved_note(speed)));
        }
        self.cap = self.cap.filter(|&(_, until)| clock < until);
        let max = self.cap.map_or(max, |(cap, _)| cap.min(max));

        let held_bar = settings.turbine.steam_pressure_max;
        let short = l.sg_pressure.is_some_and(|bar| bar < held_bar - SHORT_BAR);
        // Accélérer ne servirait à rien : la vapeur ne sort plus du GV, ou l'eau n'y arrive plus.
        let brimming = l.sg_pressure.is_some_and(|bar| bar > held_bar + FULL_BAR);
        if short && !starved {
            self.lower.reset();
            if speed < max && self.short_at.is_none_or(|t| clock - t >= SHORT_EVERY_S) {
                self.short_at = Some(clock);
                let speed = (speed + SHORT_STEP).min(max);
                return (speed, Some(text!("{speed:.0} % : la pression du GV baisse")));
            }
        }

        let Some(Need { full, least }) = law.speed_needed(i, p, settings, at, core) else {
            self.wait();
            return (speed, Some(text!("{speed:.0} % : mesure de la vapeur du GV en cours")));
        };
        let wanted = step_up(full).clamp_safe(floor, max);
        if self.raise.check(least > speed && wanted > speed && !brimming && !starved, clock, RAISE_AFTER_S) {
            self.wait();
            return (wanted, Some(steady_note(wanted)));
        }
        // Pendant le sommeil du joueur, le jeu va trop vite pour accompagner une baisse.
        let excess = wanted < speed && !short && !at.asleep && over < CORE_WARM && phase.stable;
        if self.lower.check(excess, clock, LOWER_AFTER_S) {
            self.wait();
            return (wanted, Some(steady_note(wanted)));
        }
        let why = if short && !starved {
            text!("{speed:.0} % : la pression du GV baisse")
        } else if (starved || self.cap.is_some() && speed >= max) && least > speed {
            starved_note(speed)
        } else if excess {
            let left = (LOWER_AFTER_S - self.lower.elapsed(clock)).max(0.0);
            text!("{speed:.0} %, puis {wanted:.0} % si la vapeur reste en trop encore {left:.0} s")
        } else if speed >= max && least > speed {
            text!("{speed:.0} %, le maximum utile : au-delà, le débit n'augmente plus")
        } else if speed <= min {
            text!("{speed:.0} %, le minimum : il y a assez de vapeur pour la turbine")
        } else if speed <= floor {
            text!("{floor:.0} % au moins, la vitesse réglée")
        } else {
            steady_note(speed)
        };
        (speed, Some(why))
    }
}
