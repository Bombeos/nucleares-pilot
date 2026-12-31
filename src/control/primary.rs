//! Circuit primaire : pompes primaires et pressuriseur.
//!
//! - Pompes : amenées à la vitesse voulue en rampe douce (COOLANT_CORE_CIRCULATION_PUMP_x_ORDERED_SPEED).
//!   Pompe améliorée (capacité annoncée plus grande) : au choix du joueur, vitesse visée divisée par
//!   le facteur pour garder le débit d'origine (voir [`super::components`]).
//!   Vitesse automatique ([`super::pump_speed`]) : la vitesse visée est celle que choisit le pilote ; hors
//!   production, la vitesse réglée, sans dépasser celle qui donne tout le débit que passe la tuyauterie.
//!   Cœur à refroidir après un arrêt ([`super::reactor::RodsLoop::cooling`]) : le plus grand débit.
//!   Pompe à 0 % : le jeu la dit arrêtée, même allumée (partie du 31/12/2026, pompes neuves). Le pilote lui
//!   demande 1 % ([`Waker`]) : elle part si son interrupteur est sur marche, sinon c'est au joueur de l'allumer.
//! - Pressuriseur : le chauffage n'est pas commandable (le jeu le gère). Le pilote ne peut donc
//!   que faire baisser la pression : aspersion (spray) puis évent quand elle dépasse la pression de
//!   service, avec hystérésis ; ensuite les vannes sont rendues au jeu (VALVE_OFF).

use crate::lang::{Joined, Text, text};
use super::maintenance::sg_isolated;
use super::outbox::{RETRY_S, ValveAction};
use super::plant::{LOOPS, PUMP_MIN_ORDER, Plant};
use super::{Ctx, Level, LoopState, Subsystem, SubsystemReport, pump_speed, show};
use crate::pid::ramp;

pub const SPRAY_VALVE: &str = "Valvula_Pressurizer_Spray";
pub const VENT_VALVE: &str = "Valvula_Pressurizer_Vent";

pub fn pump_var(i: usize) -> String {
    format!("COOLANT_CORE_CIRCULATION_PUMP_{i}_ORDERED_SPEED")
}

/// Le jeu ne distribue le courant que toutes les 2 s réelles environ : une pompe allumée part dans ce délai (s
/// réelles) après l'ordre, 2 s le 31/12/2026.
const WAKE_REAL_S: f64 = 5.0;

/// Réveil des pompes primaires trouvées à 0 % : neuves, remplacées, ou mises à 0 à la main.
#[derive(Debug, Default)]
pub struct Waker {
    /// Dernier ordre donné à une pompe qui ne tourne pas encore (s de jeu).
    asked: [Option<f64>; LOOPS],
}

impl Waker {
    /// Vrai quand il faut demander [`PUMP_MIN_ORDER`] à la pompe : l'ordre du pilote n'est plus celui du jeu, il est oublié.
    pub fn wakes(&mut self, ctx: &mut Ctx, i: usize) -> bool {
        let pump = &ctx.plant.primary[i];
        if pump.running() || !pump.installed {
            self.asked[i] = None;
        }
        let due = pump.parked() && self.asked[i].is_none_or(|at| ctx.clock - at >= RETRY_S);
        if due {
            self.asked[i] = Some(ctx.clock);
            ctx.out.forget_key(&pump_var(i));
        }
        due
    }

    /// La pompe vient de recevoir l'ordre et peut encore partir.
    fn waits(&self, ctx: &Ctx, i: usize) -> bool {
        let delay = WAKE_REAL_S * ctx.plant.sim_speed.unwrap_or(1.0).max(1.0);
        self.asked[i].is_some_and(|at| ctx.clock - at < delay)
    }
}

/// Eau du cœur (L) sous laquelle le pilote ne relance pas une pompe à 0 % : sa cuve a été vidée pour des travaux. En
/// marche, elle en garde deux fois plus (98 500 L le 31/12/2026, deux pompes à 50 %).
const WAKE_CORE_WATER: f64 = 50_000.0;

/// Une pompe à 0 % peut repartir : son circuit est complet, ouvert, et il y a de l'eau à faire tourner.
fn may_wake(p: &Plant, i: usize) -> bool {
    let l = &p.loops[i];
    l.installed && !l.held && sg_isolated(p, i) != Some(true) && p.service.core_water.is_none_or(|water| water >= WAKE_CORE_WATER)
}

#[derive(Debug, Default)]
pub struct PrimaryLoop {
    sp_eff: [Option<f64>; LOOPS],
    waker: Waker,
}

impl PrimaryLoop {
    pub fn engage(&mut self, plant: &Plant) {
        self.sp_eff = std::array::from_fn(|i| plant.primary[i].ordered);
        self.waker = Waker::default();
    }

    pub fn step(&mut self, ctx: &mut Ctx, active: bool) -> SubsystemReport {
        let settings = ctx.settings;
        let s = &settings.primary;
        let p = ctx.plant;
        let mut rep = SubsystemReport::new(Subsystem::Primary);
        let installed: Vec<usize> = (0..LOOPS).filter(|&i| p.primary[i].installed).collect();
        // Pompes commandées : celles qui tournent, et celles des circuits en service (leur vitesse est
        // prête quand le joueur les allume). L'API ne peut pas allumer une pompe primaire.
        // Celle d'un circuit en maintenance est conduite par le mode maintenance ; rendue, elle repart de
        // sa vitesse du moment.
        let managed: Vec<usize> =
            installed.iter().copied().filter(|&i| !p.loops[i].held && (p.primary[i].running() || p.loops[i].in_service)).collect();
        for i in (0..LOOPS).filter(|&i| p.loops[i].held) {
            self.sp_eff[i] = None;
        }
        for &i in installed.iter().filter(|&&i| active && may_wake(p, i)) {
            if self.waker.wakes(ctx, i) {
                self.sp_eff[i] = Some(PUMP_MIN_ORDER);
                ctx.out.number(Subsystem::Primary, &pump_var(i), PUMP_MIN_ORDER, 0.5, ctx.clock);
            }
        }
        let waking: Vec<usize> = installed.iter().copied().filter(|&i| active && self.waker.waits(ctx, i)).collect();
        for &i in &installed {
            let pump = &p.primary[i];
            let state = if pump.running() {
                Text::default()
            } else if p.loops[i].held {
                text!(" · arrêtée (circuit en maintenance)")
            } else if waking.contains(&i) {
                text!(" · le pilote la relance")
            } else if pump.parked() {
                text!(" · à 0 % : le jeu la dit arrêtée, même allumée")
            } else if p.loops[i].in_service {
                text!(" · ARRÊTÉE : {}", pump.off_reason())
            } else {
                text!(" · arrêtée (circuit pas en service)")
            };
            rep.line(
                text!("Pompe primaire {}", i + 1),
                if let Some(speed) = pump.speed.filter(|_| pump.running() && pump.capacity.is_some()) {
                    text!("{} (ordre {}) · {:.0} L/min{state}", show(pump.speed, 0, "%"), show(pump.ordered, 0, "%"), p.primary_flow(i, speed))
                } else {
                    text!("{} (ordre {}){state}", show(pump.speed, 0, "%"), show(pump.ordered, 0, "%"))
                },
            );
            if pump.dry {
                ctx.alert(Level::Critical, Subsystem::Primary, text!("Pompe primaire {} : tourne à sec", i + 1));
            }
            if pump.overload {
                ctx.alert(Level::Warning, Subsystem::Primary, text!("Pompe primaire {} : surcharge", i + 1));
            }
        }
        if !active {
            rep.state = LoopState::Manual;
            return rep;
        }
        if installed.is_empty() {
            rep.state = LoopState::Waiting(text!("aucune pompe primaire installée ou lisible"));
            return rep;
        }
        if managed.is_empty() && !waking.is_empty() {
            let list: Vec<Text> = waking.iter().map(|i| Text::raw((i + 1).to_string())).collect();
            rep.state = LoopState::Waiting(text!("le pilote relance les pompes trouvées à 0 % : {}", list.joined(", ")));
            return rep;
        }
        if managed.is_empty() {
            rep.state = LoopState::Waiting(
                text!("aucune pompe primaire allumée : allume celle du circuit à démarrer (le pilote ne peut pas l'allumer)"),
            );
            return rep;
        }
        let mut adapted = Vec::new();
        for &i in &managed {
            let factor = ctx.factors.primary_pumps[i];
            let set = pump_speed::set_speed(i, settings, &ctx.factors);
            let chosen = ctx.pump_speeds.target[i].filter(|_| !ctx.cooling);
            let target =
                if ctx.cooling { pump_speed::fastest(i, p, settings) } else { chosen.unwrap_or_else(|| pump_speed::resting(i, p, settings, &ctx.factors)) };
            if !ctx.cooling && (set - s.speed).abs() > 0.05 {
                adapted.push(text!("pompe {} à {target:.0} % (×{factor:.2})", i + 1, target = set));
            }
            let current = self.sp_eff[i].or(p.primary[i].ordered).unwrap_or(target);
            let rate = if chosen.is_some() { ctx.pump_speeds.ramp_rate(i, current, s.ramp) } else { s.ramp };
            let next = ramp(current, target, rate, ctx.dt);
            self.sp_eff[i] = Some(next);
            ctx.out.number(Subsystem::Primary, &pump_var(i), next, 0.5, ctx.clock);
        }
        for &i in managed.iter().filter(|_| !ctx.cooling) {
            if let Some(note) = &ctx.pump_speeds.note[i] {
                rep.line(text!("Vitesse automatique, pompe {}", i + 1), note.clone());
            }
        }
        rep.line(
            if ctx.pump_speeds.adapting() && !ctx.cooling { text!("Vitesse réglée") } else { text!("Consigne") },
            if ctx.cooling {
                let most = |speed: fn(usize, &Ctx) -> f64| managed.iter().map(|&i| speed(i, ctx)).fold(0.0, f64::max);
                text!(
                    "{:.0} % pour refroidir le cœur (rampe {:.1} %/s), puis {:.0} %",
                    most(|i, ctx| pump_speed::fastest(i, ctx.plant, ctx.settings)),
                    s.ramp,
                    most(|i, ctx| pump_speed::resting(i, ctx.plant, ctx.settings, &ctx.factors))
                )
            } else {
                text!("{:.0} % (rampe {:.1} %/s)", s.speed, s.ramp)
            },
        );
        if !adapted.is_empty() {
            rep.line(text!("Pompes améliorées"), text!("débit d'origine gardé : {}", adapted.joined(", ")));
        }
        rep.state = LoopState::Active;
        rep
    }
}

#[derive(Debug, Default)]
pub struct PressurizerLoop {
    spray: bool,
    vent: bool,
    /// Vannes que le pilote a ouvertes au moins une fois depuis le passage en AUTO.
    spray_touched: bool,
    vent_touched: bool,
}

impl PressurizerLoop {
    pub fn engage(&mut self) {
        *self = Self::default();
    }

    /// Passage en MANUEL : on referme les vannes que le pilote a ouvertes.
    pub fn disengage(&mut self, ctx: &mut Ctx) {
        for (open, valve) in [(self.spray, SPRAY_VALVE), (self.vent, VENT_VALVE)] {
            if open {
                ctx.out.valve(Subsystem::Pressurizer, valve, ValveAction::Close, ctx.plant.valves.get(valve), ctx.clock);
            }
        }
        *self = Self::default();
    }

    pub fn step(&mut self, ctx: &mut Ctx, active: bool) -> SubsystemReport {
        let settings = ctx.settings;
        let s = &settings.pressurizer;
        let p = ctx.plant;
        let operative = p.pressurizer_operative.unwrap_or(s.default_operative);
        let dev = p.pressurizer_pressure.map(|pp| pp - operative);
        let mut rep = SubsystemReport::new(Subsystem::Pressurizer);
        rep.line(
            text!("Pression"),
            text!(
                "{} (service {operative:.0} bar, écart {})",
                show(p.pressurizer_pressure, 1, "bar"),
                dev.map_or(Text::raw("—"), |d| text!("{d:+.1} bar"))
            ),
        );
        rep.line(text!("Niveau"), show(p.pressurizer_level, 1, "%"));
        for (label, valve) in [(text!("Aspersion (spray)"), SPRAY_VALVE), (text!("Évent"), VENT_VALVE)] {
            let state = p.valves.get(valve).map_or(text!("état inconnu"), |v| text!("{:.0} % ({})", v.position, v.actuator));
            rep.line(label, state);
        }
        if let Some(d) = dev
            && d < -s.low_alert
            && p.core_temp.is_some_and(|t| t > 150.0)
        {
            ctx.alert(
                Level::Warning,
                Subsystem::Pressurizer,
                text!("Pression du pressuriseur basse ({d:+.0} bar) : le chauffage est géré par le jeu"),
            );
        }
        if let Some(d) = dev
            && d > s.high_alert
            && d < settings.safety.relief_open_above
        {
            ctx.alert(Level::Warning, Subsystem::Pressurizer, text!("Pression du pressuriseur haute ({d:+.0} bar)"));
        }
        if !active {
            rep.state = LoopState::Manual;
            return rep;
        }
        let Some(dev) = dev else {
            rep.state = LoopState::Waiting(text!("pression du pressuriseur illisible"));
            return rep;
        };
        if dev >= s.spray_open_above {
            self.spray = true;
        } else if dev <= s.spray_close_below {
            self.spray = false;
        }
        if dev >= s.vent_open_above {
            self.vent = true;
        } else if dev <= s.vent_close_below {
            self.vent = false;
        }
        self.spray_touched |= self.spray;
        self.vent_touched |= self.vent;
        // Une vanne que le pilote n'a jamais ouverte n'est pas touchée ; sinon il la referme ensuite.
        for (open, touched, valve) in [(self.spray, self.spray_touched, SPRAY_VALVE), (self.vent, self.vent_touched, VENT_VALVE)] {
            if touched {
                let state = p.valves.get(valve);
                let action = if open { ValveAction::Open } else { ValveAction::close_then_release(state) };
                ctx.out.valve(Subsystem::Pressurizer, valve, action, state, ctx.clock);
            }
        }
        let describe = |open: bool| if open { text!("ouverte par le pilote") } else { text!("fermée") };
        rep.line(
            text!("Pilote"),
            text!(
                "aspersion {} (ouvre à +{:.0} bar), évent {} (ouvre à +{:.0} bar)",
                describe(self.spray),
                s.spray_open_above,
                describe(self.vent),
                s.vent_open_above
            ),
        );
        rep.state = LoopState::Active;
        rep
    }
}
