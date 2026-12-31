//! Température du cœur visée en ce moment.
//!
//! C'est la température réglée par le joueur, sauf avec le profil Éco ([`OperatingProfile`]) : le pilote cherche
//! alors la température la plus basse qui fait assez de vapeur, entre `eco_lowest_temp` et la température réglée, qui
//! devient un maximum. Le cœur démarre à `eco_lowest_temp` et n'en monte que si les turbines en charge manquent de
//! vapeur : jusque-là, personne ne la prend. Monté d'abord à 350 °C, il a ouvert 9 fois l'évent des GV à 80 bar, puis
//! tenu à 320 °C les mêmes 158 MW, et jusqu'à 241 MW, à 65 bar (partie de l'auteur du 31/12/2026).
//!
//! [`OperatingProfile`]: super::settings::OperatingProfile
//!
//! Dans les journaux de l'auteur (17 au 27/12/2026, cœur de 180 à 350 °C), la vapeur d'un GV est
//! proportionnelle au débit de sa pompe primaire et à l'écart entre le cœur et l'eau du GV. Cette eau est à
//! la température d'ébullition de sa pression (281 °C à 65 bar). À 350 °C et 65 bar, pompe à 50 %, le GV
//! fait 37 de vapeur ; 30 MW en demandent 2,5 : le reste part au condenseur par le contournement, ouvert à
//! 70 %. Le pilote mesure donc sur chaque GV la vapeur faite par degré d'écart, et en tire la température
//! qui donne :
//! - ce que prend la turbine, rapporté à la production visée (la demande qui monte est vue tout de suite) ;
//! - une réserve (`reserve_pct` du profil) qui passe par le contournement : une hausse de la demande la prend
//!   sans attendre le cœur. Le condenseur qui peine n'en reçoit plus ;
//! - ce qu'il faut à la SMSI quand elle fait le vide.
//!
//! Moins chaud, le cœur perd moins de chaleur, donc il lui en faut moins : moins d'iode et de xénon. Mais
//! chaque changement fait bouger les barres, et l'auteur en veut peu : la température va par pas de
//! [`STEP`] °C, monte dès qu'il manque [`RESERVE_SLACK_PCT`] % de réserve, et ne redescend qu'après
//! [`LOWER_AFTER_S`] s de vapeur en trop.
//!
//! [`CoreTarget::now`] accompagne le cœur d'une température à l'autre. Les seuils qui comparent le cœur à sa
//! cible (phase de conduite, borication d'urgence, Demande totale) s'en servent : sinon, une cible qui
//! monte de 50 °C ferait croire que le cœur est retombé sous sa température de puissance, et le pilote
//! déchargerait les turbines (vu chez un joueur en 0.1.17 : 250 → 37 MW). Un pilote relancé pendant la montée
//! reprend la température où l'ancien en était.

use super::condenser::smsi_bypass_floor;
use super::plant::{LOOPS, Plant, SteamLoop};
use super::settings::{OperatingPlan, Settings};
use super::{DriftWatch, Phase, PhaseInfo};
use crate::lang::{Text, text};
use crate::pid::SafeClamp;

/// La température monte quand il manque tant de réserve (% d'ouverture du contournement).
const RESERVE_SLACK_PCT: f64 = 5.0;
/// La température va par pas de tant (°C).
const STEP: f64 = 5.0;
/// Attente avant de monter, puis avant de descendre (s de jeu).
const RAISE_AFTER_S: f64 = 5.0;
const LOWER_AFTER_S: f64 = 300.0;
/// Mesure de la vapeur par degré : écart minimal entre le cœur et l'eau du GV (°C), vitesse minimale de la
/// pompe primaire (L/min), durée du lissage et de mesure avant de s'en servir (s), variation maximale de la
/// température du cœur (°C/s) : quand elle change, la vapeur la suit avec retard.
const MIN_GAP: f64 = 4.0;
const MIN_FLOW: f64 = 50.0;
const MEASURE_S: f64 = 60.0;
const MEASURED_AFTER_S: f64 = 60.0;
const STEADY_RATE: f64 = 0.1;
/// Ouverture minimale (contournement + admission, %) pour savoir ce que débite 1 %.
const MIN_OPENING: f64 = 2.0;
/// Admission et contournement ensemble : au-delà, la sortie du GV n'augmente plus (%).
const FULL_OPENING: f64 = 100.0;
/// Production visée rapportée à la production du moment : bornes, le temps que la turbine suive.
const DEMAND_RATIO: (f64, f64) = (0.5, 3.0);
/// Pression d'un GV en charge (bar sous celle que tient le contournement) qui montre que la vapeur manque :
/// la température monte d'un pas tous les [`SHORT_EVERY_S`] s tant que cela dure.
const SHORT_BAR: f64 = 10.0;
const SHORT_EVERY_S: f64 = 60.0;
/// Aucune turbine en charge, et un GV qui n'a pas la pression pour lancer la sienne alors que le cœur est à
/// cela de sa cible (°C) : elle monte de même.
const ARRIVED: f64 = 2.0;
/// Condenseur trop chaud : tant de °C au-dessus de sa température visée.
const CONDENSER_HOT: f64 = 5.0;
/// [`CoreTarget::now`] reste à cela du cœur (°C) quand la cible monte, puis quand elle descend.
const LEAD_UP: f64 = 8.0;
const LEAD_DOWN: f64 = 3.0;

/// Température du cœur visée.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CoreTarget {
    /// Où va le cœur (°C).
    pub goal: f64,
    /// Où il doit en être (°C) : `goal`, sauf le temps d'y aller.
    pub now: f64,
    /// Le pilote choisit la température : le contournement ouvert est son affaire.
    pub adapting: bool,
    /// Pour la carte du cœur, si le profil adapte la température.
    pub note: Option<Text>,
}

/// Ce que le module lit ailleurs dans le pilote (pour les autres automatismes, état du cycle précédent).
#[derive(Debug, Clone, Copy, Default)]
pub struct Situation {
    /// Le pilote tient la température du cœur en production.
    pub core_held: bool,
    /// Turbines en charge conduites par le pilote, contournement compris.
    pub loaded: [bool; LOOPS],
    /// Production visée (MW).
    pub wanted_mw: Option<f64>,
    /// Demande totale en cours : tout ce que la centrale peut donner est pris.
    pub all_out: bool,
    /// Le joueur dort, ou vient de se réveiller.
    pub asleep: bool,
    /// Variation de la température du cœur (°C/s).
    pub temp_rate: Option<f64>,
    /// Vitesse des pompes primaires pour laquelle choisir la température (%), quand le pilote règle les deux
    /// ([`super::pump_speed`]) ; `None` : celle du moment.
    pub pump_speed: [Option<f64>; LOOPS],
}

#[derive(Debug, Default)]
struct SteamGen {
    /// Vapeur faite par °C d'écart entre le cœur et l'eau du GV, et par L/min dans le circuit primaire.
    per_degree: Option<f64>,
    measured_s: f64,
}

/// Vapeur demandée à un GV, traduite en température du cœur (°C) ou en vitesse de sa pompe primaire (%).
pub struct Need {
    /// Avec toute la réserve, puis avec le minimum sous lequel la température ou la vitesse monte.
    pub full: f64,
    pub least: f64,
}

/// Loi mesurée sur chaque GV : sa vapeur suit la vitesse de sa pompe primaire et l'écart entre le cœur et son eau.
#[derive(Debug, Default)]
pub struct SteamLaw {
    steam_gens: [SteamGen; LOOPS],
}

#[derive(Debug, Default)]
pub struct CoreTargetLoop {
    goal: Option<f64>,
    now: Option<f64>,
    /// [`CoreTarget::now`] du pilote dont celui-ci prend la suite.
    resumed: Option<f64>,
    law: SteamLaw,
    /// Dernière montée faite parce que la pression d'un GV baissait (horloge du pilote).
    short_at: Option<f64>,
    raise: DriftWatch,
    lower: DriftWatch,
    /// Cœur à sa température, et trop peu de pression pour lancer les turbines.
    weak: DriftWatch,
}

/// Température d'ébullition de l'eau d'un GV (°C) à cette pression (bar), à 1 ou 2 °C près dans les journaux.
fn boiling(bar: f64) -> f64 {
    99.0 * bar.max(1.0).powf(0.25)
}

fn steady_note(goal: f64) -> Text {
    text!("{goal:.0} °C : la vapeur des turbines, et une réserve si la demande monte")
}

/// Vitesse de la pompe primaire d'un circuit (%).
fn pump_speed(p: &Plant, i: usize) -> f64 {
    p.primary[i].speed.unwrap_or(100.0)
}

/// Température au pas juste au-dessus.
fn step_up(temp: f64) -> f64 {
    (temp / STEP).ceil() * STEP
}

impl SteamLaw {
    /// Vapeur faite par degré d'écart, sur un GV qui débite.
    fn measure(&mut self, i: usize, p: &Plant, steady: bool, dt: f64) {
        let (l, sg) = (&p.loops[i], &mut self.steam_gens[i]);
        if !p.primary[i].running() {
            *sg = SteamGen::default();
            return;
        }
        let (Some(temp), Some(bar), Some(steam)) = (p.core_temp, l.sg_pressure, l.sg_evaporated) else { return };
        let gap = temp - l.sg_temperature.unwrap_or_else(|| boiling(bar));
        let flow = p.primary_flow(i, pump_speed(p, i));
        if !steady || gap < MIN_GAP || flow < MIN_FLOW || steam <= 0.0 || dt <= 0.0 {
            return;
        }
        let seen = steam / gap / flow;
        let share = dt / (MEASURE_S.min(sg.measured_s) + dt);
        let per_degree = sg.per_degree.get_or_insert(seen);
        *per_degree += share * (seen - *per_degree);
        sg.measured_s += dt;
    }

    /// Vapeur par °C et par L/min, une fois mesurée.
    fn per_degree(&self, i: usize) -> Option<f64> {
        let sg = &self.steam_gens[i];
        sg.per_degree.filter(|k| *k > 0.0 && sg.measured_s >= MEASURED_AFTER_S)
    }

    /// Température du cœur qu'il faut pour la vapeur du circuit `i`, sa pompe primaire tournant à `speed` %.
    fn temp_needed(&self, i: usize, p: &Plant, settings: &Settings, at: Situation, speed: f64) -> Option<Need> {
        let per_degree = self.per_degree(i)? * p.primary_flow(i, speed).max(MIN_FLOW);
        let water = held_water(&p.loops[i], settings)?;
        Some(steam_needed(i, p, settings, at)?.map(|steam| water + steam / per_degree))
    }

    /// Vitesse de la pompe primaire du circuit `i` (%) qu'il faut pour sa vapeur, le cœur tel qu'il est ; s'il
    /// doit descendre, pour la température où il va. Au-delà de ce que passe la tuyauterie : elle ne suffirait pas.
    pub fn speed_needed(&self, i: usize, p: &Plant, settings: &Settings, at: Situation, core: &CoreTarget) -> Option<Need> {
        let gap = p.core_temp?.min(core.goal) - held_water(&p.loops[i], settings)?;
        let per_pct = self.per_degree(i)? * gap.max(MIN_GAP) * p.primary_capacity(i) * p.primary_health(i) / 100.0;
        Some(steam_needed(i, p, settings, at)?.map(|steam| steam / per_pct))
    }
}

impl Need {
    fn map(self, f: impl Fn(f64) -> f64) -> Self {
        Self { full: f(self.full), least: f(self.least) }
    }
}

/// Température de l'eau d'un GV (°C) à la pression que tient le contournement.
fn held_water(l: &SteamLoop, settings: &Settings) -> Option<f64> {
    let bar = l.sg_pressure?;
    Some(l.sg_temperature.unwrap_or_else(|| boiling(bar)) + boiling(settings.turbine.steam_pressure_max) - boiling(bar))
}

/// Vapeur que doit faire le GV du circuit `i` : celle de sa turbine pour la production visée, et la réserve.
fn steam_needed(i: usize, p: &Plant, settings: &Settings, at: Situation) -> Option<Need> {
    let l = &p.loops[i];
    let (valve, bypass) = (l.mscv_actual?.max(0.0), l.bypass_actual?.max(0.0));
    if valve + bypass < MIN_OPENING {
        return None;
    }
    let ratio = match (at.wanted_mw, p.power_mw()) {
        (Some(wanted), Some(power)) if power > 1.0 => (wanted / power).clamp_safe(DEMAND_RATIO.0, DEMAND_RATIO.1),
        _ => 1.0,
    };
    let per_pct = l.sg_outlet? / (valve + bypass);
    let smsi = smsi_bypass_floor(&p.condenser, &settings.condenser);
    let reserve = if condenser_tired(p, settings) { 0.0 } else { settings.plan().reserve_pct };
    Some(Need { full: reserve, least: (reserve - RESERVE_SLACK_PCT).max(0.0) }.map(|reserve| per_pct * (valve * ratio + smsi.max(reserve)).min(FULL_OPENING)))
}

fn losing_vacuum(p: &Plant, settings: &Settings) -> bool {
    let cs = &settings.condenser;
    p.condenser.pressure.is_some_and(|bar| bar > 0.5 * (cs.vacuum_ready_pressure + cs.vacuum_lost_pressure))
}

/// Le condenseur est trop chaud ou perd son vide : pas de vapeur en réserve pour lui.
fn condenser_tired(p: &Plant, settings: &Settings) -> bool {
    losing_vacuum(p, settings) || p.condenser.temperature.is_some_and(|t| t > settings.condenser.temp_target + CONDENSER_HOT)
}

impl CoreTargetLoop {
    /// Suite d'un autre pilote : `due` est la température que le cœur devait avoir ([`CoreTarget::now`]).
    pub fn resume(due: Option<f64>) -> Self {
        Self { resumed: due.filter(|t| t.is_finite()), ..Self::default() }
    }

    /// Loi de la vapeur mesurée sur chaque GV.
    pub fn law(&self) -> &SteamLaw {
        &self.law
    }

    /// `phase` : celle du cycle précédent.
    pub fn update(&mut self, p: &Plant, settings: &Settings, phase: &PhaseInfo, at: Situation, dt: f64, clock: f64) -> CoreTarget {
        let plan = settings.plan();
        let (min, max) = (plan.core_min, plan.core_max);
        let steady = at.temp_rate.is_some_and(|rate| rate.abs() < STEADY_RATE);
        for i in 0..LOOPS {
            self.law.measure(i, p, steady, dt);
        }
        // Premier cycle du pilote, turbine couplée : la phase n'est pas encore connue.
        let first = self.now.is_none() && p.any_coupled();
        // Cœur à l'arrêt, qui démarre, ou sans turbine couplée : rien ne prend encore la vapeur.
        let idle = matches!(phase.phase, Phase::Shutdown | Phase::Startup) || !p.any_coupled();
        let rest = if idle { min } else { max };
        let mut note = None;
        if plan.adapts_core() && (at.core_held || first) {
            // Un cœur déjà moins chaud, turbine couplée (pilote relancé, élément remis en AUTO), reste où il est.
            let start = p.core_temp.filter(|_| p.any_coupled()).map_or(min, |t| (t / STEP).round() * STEP);
            let goal = self.goal.unwrap_or(start).clamp_safe(min, max);
            let (goal, why) = self.choose(p, settings, &plan, phase, at, goal, clock);
            self.goal = Some(goal);
            note = Some(why);
        } else {
            self.goal = None;
            self.wait();
            if plan.adapts_core() {
                note = Some(if idle {
                    text!("{rest:.0} °C au démarrage, plus seulement si les turbines manquent de vapeur")
                } else {
                    text!("attend que le cœur soit en production")
                });
            }
        }
        let goal = self.goal.unwrap_or(rest);
        let now = self.follow(goal, p, settings, phase);
        if self.goal.is_some() && goal - now > 0.5 {
            note = Some(text!("monte à {goal:.0} °C : les turbines ont besoin de plus de vapeur"));
        } else if self.goal.is_some() && now - goal > 0.5 {
            note = Some(text!("baisse à {goal:.0} °C : les GV font plus de vapeur que les turbines n'en prennent"));
        }
        CoreTarget { goal, now, adapting: self.goal.is_some() && at.loaded.contains(&true), note }
    }

    fn wait(&mut self) {
        self.raise.reset();
        self.lower.reset();
        self.weak.reset();
        self.short_at = None;
    }

    fn follow(&mut self, goal: f64, p: &Plant, settings: &Settings, phase: &PhaseInfo) -> f64 {
        let now = match (self.now, p.core_temp) {
            (Some(now), Some(temp)) if phase.phase == Phase::Power => {
                if goal > now {
                    now.max(goal.min(temp + LEAD_UP))
                } else {
                    now.min(goal.max(temp - LEAD_DOWN))
                }
            }
            // Mesures perdues un moment : le cœur en est toujours au même point.
            (Some(now), temp) if temp.is_none() || phase.phase == Phase::Unknown => now,
            (Some(_), _) => goal,
            // Pas encore de mesure : rien à retenir.
            (None, None) => return goal,
            // Premier cycle du pilote : là où en était l'ancien ; sinon, turbine couplée et cœur assez chaud pour
            // la production, le cœur est en route vers sa cible.
            (None, Some(temp)) => match self.resumed.take() {
                Some(due) => due,
                None if p.any_coupled() => goal.min((temp + LEAD_UP).max(settings.rods.eco_lowest_temp)),
                None => goal,
            },
        };
        *self.now.insert(now)
    }

    #[allow(clippy::too_many_arguments)]
    fn choose(&mut self, p: &Plant, settings: &Settings, plan: &OperatingPlan, phase: &PhaseInfo, at: Situation, goal: f64, clock: f64) -> (f64, Text) {
        let (min, max) = (plan.core_min, plan.core_max);
        if at.all_out {
            self.wait();
            return (max, text!("{max:.0} °C, ta température, pendant la Demande totale"));
        }
        let loaded: Vec<usize> = (0..LOOPS).filter(|&i| at.loaded[i]).collect();
        // Le minimum choisi par le joueur ne donne pas toujours la pression qu'il faut pour lancer une turbine : sans
        // elle, rien ne serait jamais en charge, et la température ne monterait plus.
        let weak = loaded.is_empty()
            && !p.any_coupled()
            && p.core_temp.is_some_and(|t| t >= goal - ARRIVED)
            && p.loops.iter().any(|l| l.turbine_installed && l.in_service && l.sg_pressure.is_some_and(|bar| bar < settings.turbine.roll_pressure));
        if self.weak.check(weak && goal < max, clock, SHORT_EVERY_S) {
            self.wait();
            let goal = step_up(goal + 0.1).min(max);
            return (goal, text!("{goal:.0} °C : il faut plus de pression dans les GV pour lancer les turbines"));
        }
        if loaded.is_empty() || !phase.stable {
            self.raise.reset();
            self.lower.reset();
            self.short_at = None;
            return (goal, text!("{goal:.0} °C gardés, le temps qu'une turbine soit en charge et le cœur stable"));
        }
        let losing_vacuum = losing_vacuum(p, settings);
        let tired = condenser_tired(p, settings);

        // Pression qui tombe : le calcul s'est trompé, ou la demande a monté plus vite que le cœur.
        let low_bar = settings.turbine.steam_pressure_max - SHORT_BAR;
        let short = loaded.iter().any(|&i| p.loops[i].sg_pressure.is_some_and(|bar| bar < low_bar));
        if short {
            self.lower.reset();
            if losing_vacuum {
                return (goal, text!("{goal:.0} °C gardés : il faudrait plus de vapeur, mais le condenseur perd son vide"));
            }
            if self.short_at.is_none_or(|t| clock - t >= SHORT_EVERY_S) {
                self.short_at = Some(clock);
                let goal = step_up(goal + 0.1).min(max);
                return (goal, text!("{goal:.0} °C : la pression des GV baisse"));
            }
        }

        let mut need = Need { full: f64::MIN, least: f64::MIN };
        for &i in &loaded {
            // Le pilote choisit la vitesse demandée ; une pompe abîmée tourne moins vite.
            let speed = at.pump_speed[i].map_or_else(|| pump_speed(p, i), |ordered| ordered * p.primary_health(i));
            let Some(one) = self.law.temp_needed(i, p, settings, at, speed) else {
                return (goal, text!("{goal:.0} °C : mesure de la vapeur de chaque GV en cours"));
            };
            need = Need { full: need.full.max(one.full), least: need.least.max(one.least) };
        }
        let wanted = step_up(need.full).clamp_safe(min, max);
        if self.raise.check(need.least > goal && wanted > goal, clock, RAISE_AFTER_S) && !losing_vacuum {
            self.wait();
            return (wanted, steady_note(wanted));
        }
        // Pendant le sommeil du joueur, le jeu va trop vite pour accompagner une descente.
        let excess = wanted < goal && !short && !at.asleep;
        if self.lower.check(excess, clock, LOWER_AFTER_S) {
            self.wait();
            return (wanted, steady_note(wanted));
        }
        let why = if short {
            text!("{goal:.0} °C : la pression des GV baisse")
        } else if excess {
            let left = (LOWER_AFTER_S - self.lower.elapsed(clock)).max(0.0);
            text!("{goal:.0} °C, puis {wanted:.0} °C si la vapeur reste en trop encore {left:.0} s")
        } else if losing_vacuum && wanted > goal {
            text!("{goal:.0} °C gardés : il faudrait plus de vapeur, mais le condenseur perd son vide")
        } else if tired {
            text!("{goal:.0} °C : vapeur au plus juste, le condenseur est trop chaud")
        } else if goal >= max {
            text!("{goal:.0} °C, ta température : les turbines ont besoin de toute cette vapeur")
        } else if goal <= min {
            text!("{goal:.0} °C, le minimum : il y a assez de vapeur pour les turbines")
        } else {
            steady_note(goal)
        };
        (goal, why)
    }
}
