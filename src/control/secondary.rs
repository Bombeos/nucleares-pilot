//! Circuit secondaire : générateurs de vapeur (GV).
//!
//! - [`SteamGenLoop`] : conduite des GV des **circuits en service** seulement (pompe primaire ou
//!   secondaire allumée par le joueur, turbine qui tourne, GV sous pression ; voir
//!   [`super::plant::Plant::loop_activity`]). Une partie commence avec un seul circuit : les autres
//!   sont affichés, jamais commandés.
//!   - **Niveau visé selon la phase**, dans la bande normale du jeu (60-70 %, le jeu vise 65 %) : à
//!     l'arrêt 65 % (le GV est rempli avant le démarrage du réacteur, il faut au moins 60 %), au
//!     démarrage 62 % (place pour le gonflement de l'eau quand la vapeur part vers les turbines), en
//!     puissance 65 %, en baisse 67 % (l'eau se tasse quand la vapeur se coupe).
//!   - **Pompe secondaire** : c'est l'alimentation en eau du GV (elle puise dans le condenseur).
//!     L'API règle sa vitesse mais ne peut pas l'allumer : si elle ne démarre pas quand le pilote
//!     lui demande de la vitesse, il prévient (interrupteur, courant, construction…) et le démarrage
//!     du réacteur attend. GV plein, le pilote la met à 0 % : le jeu l'affiche alors arrêtée (et
//!     « sans courant » dans son tableau), mais elle repart d'elle-même dès qu'il lui redonne au moins
//!     1 % ; le PID continue donc de tourner et la fait repartir en douceur quand le niveau baisse.
//!   - **Régulation à trois éléments** : la pompe apporte d'emblée autant d'eau qu'il sort de
//!     vapeur (STEAM_GEN_x_OUTLET), un PID corrige le niveau. Le débit apporté par % de pompe est
//!     appris en marche (STEAM_GEN_x_INLET ÷ vitesse, dans [`super::components`]) : une pompe
//!     améliorée est prise en compte, et le PID est adouci d'autant. Avec peu de vapeur (démarrage),
//!     le niveau seul commande, comme sur la vanne de petit débit d'un vrai REP.
//!   - **Sauvegardes** : sous la limite basse (55 %, danger du jeu), la pompe est poussée jusqu'à
//!     100 % (à 45 %) quand la centrale est chaude ; au-dessus de la limite haute (75 %), elle est
//!     réduite jusqu'à l'arrêt (à 85 %) ; purge du GV au-delà de 82 %. En puissance, sinon, la pompe
//!     ne s'arrête jamais tant que de la vapeur sort.
//!   - **Évents** (STEAM_GEN_x_VENT_SWITCH) : fermés au démarrage et en production (la pression doit
//!     monter et la vapeur aller aux turbines), ouverts en surpression puis refermés ; à l'arrêt, le
//!     pilote n'y touche pas, sauf pour refermer ce qu'il a ouvert.
//!   - **Vannes du circuit** (VALVULA_SALIDA/ENTRADA_CONDENSADOR_0x, motorisées) : ouvertes si elles
//!     sont fermées, comme le fait le jeu à l'étape P11 de sa procédure.
//!   - Le pilote ne touche jamais à FREIGHT_PUMP_FEEDWATER : malgré son nom, c'est la pompe de charge
//!     du circuit **primaire**.
//!
//! Le jeu affiche « faible volume GV n » pour **tout** GV installé sous 750 L dès que le cœur a
//! atteint la masse critique, même celui d'un circuit pas en service : pour la faire disparaître, il
//! faut y mettre de l'eau (allumer sa pompe secondaire un moment : le pilote le remplit alors).
//!
//! Les turbines, le contournement et la production sont dans [`super::turbine`].

use crate::lang::{Joined, Text, text};
use super::outbox::ValveAction;
use super::phase::{Phase, PhaseInfo};
use super::plant::{LOOPS, PUMP_MIN_ORDER};
use super::safety::Overrides;
use super::settings::SteamGenSettings;
use super::{Ctx, DriftWatch, Level, LoopState, Subsystem, SubsystemReport, show};
use crate::pid::{Pid, PidGains, PidSnapshot, SafeClamp, ramp};

/// Vitesse de la rampe de consigne de niveau, quand la phase change ou à la prise en main (%/s).
const LEVEL_RAMP: f64 = 0.2;
/// Écart de niveau (points) sur lequel une sauvegarde passe de rien à tout.
const LIMIT_SPAN: f64 = 10.0;
/// Le jeu affiche « faible volume GV » sous ce volume d'eau (L), cœur critique.
pub const GAME_SG_LOW_VOLUME: f64 = 750.0;
/// Une vanne du circuit est considérée ouverte au-delà de cette ouverture (%), comme dans le jeu.
const LOOP_VALVE_OPEN: f64 = 95.0;
/// Une pompe à qui le jeu lit au moins 1 % demandé et qui ne tourne toujours pas après ce temps
/// (s de jeu) est vraiment arrêtée (interrupteur, courant…) : dans le jeu, elle repart aussitôt.
const START_GRACE_S: f64 = 3.0;

pub fn sg_pump_var(i: usize) -> String {
    format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_ORDERED_SPEED")
}
fn vent_var(i: usize) -> String {
    format!("STEAM_GEN_{i}_VENT_SWITCH")
}
/// Vanne de purge d'un GV dans VALVE_PANEL_JSON (numérotée 01 à 03).
pub fn drain_valve(i: usize) -> String {
    format!("VALVULA_DRAIN_EVA0{}", i + 1)
}
/// Vannes motorisées du circuit secondaire (sortie et retour du condenseur), ouvertes par le jeu à
/// l'étape P11 de sa procédure.
pub fn loop_valves(i: usize) -> [String; 2] {
    [format!("VALVULA_SALIDA_CONDENSADOR_0{}", i + 1), format!("VALVULA_ENTRADA_CONDENSADOR_0{}", i + 1)]
}

/// Niveau d'eau visé dans les GV selon la phase de conduite (%).
pub fn phase_level(s: &SteamGenSettings, phase: Phase) -> f64 {
    match phase {
        Phase::Shutdown => s.target_shutdown,
        Phase::Startup => s.target_startup,
        Phase::Power | Phase::Unknown => s.target_power,
        Phase::Lowering => s.target_lowering,
    }
}

/// Débit de vapeur nominal d'un GV dans le jeu de base (STEAM_GEN_x_OUTLET plafonne vers 50 ; 60 avec
/// les améliorations des GV).
pub const SG_DESIGN_STEAM: f64 = 50.0;

/// Part de l'anticipation (0 à 1) : elle entre en jeu progressivement avec le débit de vapeur `steam`,
/// pleine au-delà de `full_above_pct` % du débit nominal d'un GV, quelle que soit la pompe.
fn ff_weight(steam: f64, full_above_pct: f64) -> f64 {
    (steam / (full_above_pct.max(1.0) / 100.0 * SG_DESIGN_STEAM)).clamp(0.0, 1.0)
}

#[derive(Debug)]
pub struct SteamGenLoop {
    /// PID du niveau, un par GV : sa sortie s'ajoute à l'anticipation sur la vapeur.
    pids: [Pid; LOOPS],
    sp_eff: [Option<f64>; LOOPS],
    ready: [bool; LOOPS],
    /// Dernière vitesse demandée (pour limiter la variation).
    last_out: [Option<f64>; LOOPS],
    drift: [DriftWatch; LOOPS],
    /// Dernière phase connue : une phase illisible garde la consigne précédente.
    last_phase: Phase,
    /// Évent ouvert par le pilote (surpression), et évent à refermer par le pilote.
    relief: [bool; LOOPS],
    relief_touched: [bool; LOOPS],
    /// Purge ouverte par le pilote (GV trop plein).
    drain: [bool; LOOPS],
    drain_touched: [bool; LOOPS],
    /// Temps (s de jeu) depuis lequel la pompe a au moins 1 % demandé sans tourner.
    no_start_s: [f64; LOOPS],
    /// Pompe qui ne démarre pas quand on lui demande de la vitesse : seul le joueur peut la remettre
    /// en marche. Effacé dès qu'elle tourne.
    stuck_off: [bool; LOOPS],
}

impl Default for SteamGenLoop {
    fn default() -> Self {
        Self {
            pids: std::array::from_fn(|_| Pid::new(PidGains::default(), -100.0, 100.0)),
            sp_eff: [None; LOOPS],
            ready: [false; LOOPS],
            last_out: [None; LOOPS],
            drift: Default::default(),
            last_phase: Phase::Unknown,
            relief: [false; LOOPS],
            relief_touched: [false; LOOPS],
            drain: [false; LOOPS],
            drain_touched: [false; LOOPS],
            no_start_s: [0.0; LOOPS],
            stuck_off: [false; LOOPS],
        }
    }
}

impl SteamGenLoop {
    /// Prise en main (ESSAI ou AUTO) : tout repart des valeurs actuelles du jeu. (Le débit appris des
    /// pompes, propriété de la centrale, est gardé par [`super::components`].)
    /// PID du niveau de chaque GV, pour le journal (sortie = correction ajoutée à l'anticipation).
    pub fn pids(&self, out: &mut Vec<(String, PidSnapshot)>) {
        for (i, pid) in self.pids.iter().enumerate() {
            out.push((format!("gv{}.niveau", i + 1), pid.snapshot()));
        }
    }

    pub fn engage(&mut self, _plant: &super::Plant, _settings: &super::Settings) {
        let phase = self.last_phase;
        *self = Self::default();
        self.last_phase = phase;
    }

    /// Passage en OFF : on referme les évents et les purges que le pilote a ouverts.
    pub fn disengage(&mut self, ctx: &mut Ctx) {
        for i in 0..LOOPS {
            if self.relief[i] {
                ctx.out.switch(Subsystem::SteamGen, &vent_var(i), false, ctx.plant.loops[i].vent_open, ctx.clock);
            }
            if self.drain[i] {
                let valve = drain_valve(i);
                ctx.out.valve(Subsystem::SteamGen, &valve, ValveAction::Close, ctx.plant.valves.get(&valve), ctx.clock);
            }
        }
        *self = Self::default();
    }

    pub fn step(&mut self, ctx: &mut Ctx, active: bool, phase: &PhaseInfo, ov: &Overrides) -> SubsystemReport {
        let settings = ctx.settings;
        let s = &settings.steam_gen;
        let p = ctx.plant;
        let core_hot = p.core_temp.is_some_and(|t| t > 150.0);
        // Le cœur peut chauffer : réacteur en démarrage, en puissance, ou déjà chaud.
        let core_live = core_hot || matches!(phase.phase, Phase::Startup | Phase::Power | Phase::Lowering) || phase.heating;
        if phase.phase != Phase::Unknown {
            self.last_phase = phase.phase;
        }
        let ph = self.last_phase;
        let target = phase_level(s, ph);
        let mut rep = SubsystemReport::new(Subsystem::SteamGen);
        let mut lines = Vec::new();
        let mut forced = Vec::new();
        let mut waiting = Vec::new();
        let mut guards = Vec::new();
        let mut idle = Vec::new();
        let mut pumps_off = Vec::new();
        let mut any = false;
        let mut max_weight: f64 = 0.0;

        for i in 0..LOOPS {
            let l = &p.loops[i];
            if !l.installed {
                continue;
            }
            let n = i + 1;
            let level = p.sg_level(i, s.capacity);

            // --- Circuit pas en service : affiché, jamais commandé.
            if !l.in_service {
                idle.push(n);
                lines.push((
                    text!("GV {n}"),
                    text!(
                        "circuit pas en service (pompes primaire et secondaire {n} arrêtées) · niveau {}",
                        show(level, 1, "%")
                    ),
                ));
                if core_live
                    && !l.held && l.sg_liquid.is_some_and(|v| v < GAME_SG_LOW_VOLUME) {
                    ctx.alert(
                        Level::Info,
                        Subsystem::SteamGen,
                        text!(
                            "GV {n} vide (circuit pas en service) : le jeu affiche « faible volume » pour lui. Sans danger ; pour \
                             l'effacer, allume sa pompe secondaire {n} un moment, le pilote le remplira"
                        ),
                    );
                }
                self.ready[i] = false;
                continue;
            }
            any = true;
            // La boucle produit vraiment (au moins 1 MW).
            let producing = l.generator_kw.is_some_and(|kw| kw > 1000.0);
            let hot = core_hot || producing;
            let pump_on = l.pump_running();
            // À 0 % demandé, le jeu affiche la pompe arrêtée, même interrupteur sur marche : elle
            // repart d'elle-même dès qu'on lui redonne de la vitesse. Elle n'est vraiment arrêtée
            // (interrupteur, courant, panne) que si elle ne démarre pas quand on lui en demande.
            let parked = !pump_on && l.pump_parked();
            if pump_on || !active {
                self.no_start_s[i] = 0.0;
                self.stuck_off[i] = false;
            } else if parked {
                self.no_start_s[i] = 0.0;
            } else {
                self.no_start_s[i] += ctx.dt;
                if self.no_start_s[i] >= START_GRACE_S || l.pump_status != Some(0) {
                    self.stuck_off[i] = true;
                }
            }
            // Pompe que le pilote conduit : elle tourne, ou elle est à 0 % et repartira à sa demande.
            let usable = pump_on || (active && !self.stuck_off[i]);

            // Vitesse de pompe qui apporterait autant d'eau qu'il sort de vapeur (débit par % de
            // pompe appris en marche par le suivi des composants : suit les améliorations).
            let ideal = match (l.sg_outlet, ctx.factors.sg_flow_per_pct[i]) {
                (Some(steam), Some(k)) if k > 0.0 => Some((steam.max(0.0) / k).min(100.0)),
                _ => None,
            };
            let ff = match ideal {
                Some(x) if s.feedforward && usable => {
                    let w = ff_weight(l.sg_outlet.unwrap_or(0.0).max(0.0), s.ff_full_above_steam_pct);
                    max_weight = max_weight.max(w);
                    x * w * s.ff_gain
                }
                _ => 0.0,
            };

            // --- Alertes, toujours actives.
            if !pump_on && l.pump_status.is_some() {
                let short = level.is_none_or(|lv| lv < s.ready_level);
                let lvl = if core_live && short { Level::Critical } else { Level::Warning };
                let missing =
                    if short { text!(" ({} pour {:.0} % avant de démarrer)", show(level, 0, "%"), s.ready_level) } else { Text::default() };
                if (active && self.stuck_off[i]) || (!active && !parked) {
                    pumps_off.push(n);
                    ctx.alert(
                        lvl,
                        Subsystem::SteamGen,
                        text!(
                            "Circuit {n} en service ({}) mais pompe secondaire {n} arrêtée : {}. Sans elle, le GV {n} ne \
                             reçoit pas d'eau{missing}",
                            l.service_reason.clone().unwrap_or(Text::raw("?")),
                            l.pump_off_reason(),
                        ),
                    );
                } else if !active && short {
                    // En MANUEL, une pompe mise à 0 % par le joueur alors que le GV manque d'eau.
                    ctx.alert(
                        lvl,
                        Subsystem::SteamGen,
                        text!(
                            "Pompe secondaire {n} à 0 % : le GV {n} ne reçoit pas d'eau{missing}. Donne-lui de la vitesse, \
                             ou passe les GV en AUTO"
                        ),
                    );
                }
            }
            if l.pump_dry {
                ctx.alert(
                    Level::Critical,
                    Subsystem::SteamGen,
                    text!("Pompe secondaire {n} : tourne à sec (condenseur vide ?)"),
                );
            }
            if l.pump_overload {
                ctx.alert(Level::Warning, Subsystem::SteamGen, text!("Pompe secondaire {n} : surcharge"));
            }
            if let Some(level) = level {
                if hot && level < s.low_limit {
                    ctx.alert(Level::Warning, Subsystem::SteamGen, text!("GV {n} : niveau bas ({level:.0} %, limite {:.0} %)", s.low_limit));
                } else if level > s.high_limit {
                    ctx.alert(Level::Warning, Subsystem::SteamGen, text!("GV {n} : niveau haut ({level:.0} %, limite {:.0} %)", s.high_limit));
                }
                if ph == Phase::Startup && !hot && level < s.ready_level && pump_on {
                    ctx.alert(
                        Level::Warning,
                        Subsystem::SteamGen,
                        text!("GV {n} encore bas au démarrage ({level:.0} %) : il devrait être à {:.0} % avant que le cœur chauffe", s.ready_level),
                    );
                }
            }
            if ph == Phase::Power
                && let Some(pressure) = l.sg_pressure
            {
                if pressure < s.pressure_low_alert {
                    ctx.alert(
                        Level::Warning,
                        Subsystem::SteamGen,
                        text!("GV {n} : pression basse ({pressure:.0} bar) : il manque de vapeur pour les turbines"),
                    );
                } else if pressure > s.pressure_high_alert {
                    ctx.alert(Level::Warning, Subsystem::SteamGen, text!("GV {n} : pression haute ({pressure:.0} bar)"));
                }
            }
            if l.vent_open == Some(true) && matches!(ph, Phase::Startup | Phase::Power) && !(active && s.vent_control) {
                ctx.alert(
                    Level::Info,
                    Subsystem::SteamGen,
                    text!("GV {n} : évent ouvert, la vapeur part à l'air libre (la pression monte mal et l'eau se perd)"),
                );
            }
            // Vannes du circuit secondaire (sortie et retour du condenseur).
            let closed_valves: Vec<String> = loop_valves(i)
                .into_iter()
                .filter(|v| p.valves.get(v).is_some_and(|st| st.position < LOOP_VALVE_OPEN))
                .collect();
            if !closed_valves.is_empty() && !(active && s.open_loop_valves) {
                ctx.alert(
                    Level::Warning,
                    Subsystem::SteamGen,
                    text!("Circuit {n} : {} pas ouverte(s) : l'eau ne passe pas du condenseur au GV", closed_valves.join(", ")),
                );
            }

            let vent = match l.vent_open {
                Some(true) => text!("évent ouvert"),
                Some(false) => text!("évent fermé"),
                None => text!("évent ?"),
            };
            let flows = match (l.sg_outlet, l.sg_inlet) {
                (None, None) => Text::default(),
                (steam, water) => text!(" · vapeur {} / eau {}", show(steam, 0, ""), show(water, 0, "")),
            };
            let pump_state = if pump_on {
                Text::default()
            } else if parked {
                text!(" (à 0 %, le jeu l'affiche arrêtée)")
            } else {
                text!(" (pompe arrêtée : {})", l.pump_off_short())
            };

            if !active {
                if ov.sg_pump_full[i] {
                    ctx.out.number(Subsystem::Safety, &sg_pump_var(i), 100.0, 0.5, ctx.clock);
                    forced.push(i);
                }
                lines.push((
                    text!("GV {n}"),
                    text!(
                        "niveau {} (visé {target:.0} %) · pompe {}{pump_state}{flows} · {} · {vent}",
                        show(level, 1, "%"),
                        show(l.pump_speed, 0, "%"),
                        show(l.sg_pressure, 1, "bar")
                    ),
                ));
                continue;
            }

            // --- Vannes du circuit : ouvertes si besoin (motorisées, comme le fait le jeu).
            if s.open_loop_valves {
                for valve in &closed_valves {
                    ctx.out.valve(Subsystem::SteamGen, valve, ValveAction::Open, p.valves.get(valve), ctx.clock);
                }
                if !closed_valves.is_empty() {
                    guards.push(text!("circuit {n} : ouverture de {}", closed_valves.join(", ")));
                }
            }

            // --- Évents : fermés au démarrage et en production, ouverts en surpression.
            if s.vent_control {
                if let Some(pressure) = l.sg_pressure {
                    if pressure >= s.vent_open_above {
                        self.relief[i] = true;
                    } else if pressure <= s.vent_close_below {
                        self.relief[i] = false;
                    }
                }
            } else {
                self.relief[i] = false;
            }
            if self.relief[i] {
                self.relief_touched[i] = true;
            } else if self.relief_touched[i] && l.vent_open == Some(false) {
                self.relief_touched[i] = false; // refermé : le joueur reprend la main à l'arrêt
            }
            let wanted_vent = if self.relief[i] {
                Some(true)
            } else if s.vent_control && matches!(ph, Phase::Startup | Phase::Power | Phase::Lowering) {
                Some(false)
            } else if self.relief_touched[i] {
                Some(false)
            } else {
                None
            };
            if let Some(open) = wanted_vent {
                ctx.out.switch(Subsystem::SteamGen, &vent_var(i), open, l.vent_open, ctx.clock);
            }
            if self.relief[i] {
                guards.push(text!("GV {n} : évent ouvert (pression ≥ {:.0} bar)", s.vent_open_above));
                ctx.alert(
                    Level::Warning,
                    Subsystem::SteamGen,
                    text!("GV {n} : surpression ({}), évent ouvert par le pilote", show(l.sg_pressure, 0, "bar")),
                );
            }

            // --- Purge d'un GV trop plein.
            if s.drain_enabled
                && let Some(level) = level
            {
                if level >= s.drain_above {
                    self.drain[i] = true;
                } else if level <= s.drain_below {
                    self.drain[i] = false;
                }
            } else if !s.drain_enabled {
                self.drain[i] = false;
            }
            self.drain_touched[i] |= self.drain[i];
            if self.drain_touched[i] {
                let valve = drain_valve(i);
                let state = p.valves.get(&valve);
                let action = if self.drain[i] { ValveAction::Open } else { ValveAction::close_then_release(state) };
                ctx.out.valve(Subsystem::SteamGen, &valve, action, state, ctx.clock);
            }
            if self.drain[i] {
                guards.push(text!("GV {n} : purge ouverte (niveau ≥ {:.0} %)", s.drain_above));
            }

            // --- Pompe secondaire : anticipation sur la vapeur + PID sur le niveau.
            let (Some(level), Some(ordered)) = (level, l.pump_ordered) else {
                waiting.push(text!("GV {n} illisible"));
                lines.push((text!("GV {n}"), text!("niveau {} · pompe {}", show(level, 1, "%"), show(l.pump_ordered, 0, "%"))));
                continue;
            };
            // Bornes selon la phase : remplissage limité à l'arrêt ; en puissance, la pompe ne s'arrête
            // jamais tant que de la vapeur sort (sauf GV trop plein, ci-dessous).
            let lo = if ph == Phase::Power {
                s.power_min_speed.min(ideal.unwrap_or(s.power_min_speed)).max(s.min_speed)
            } else {
                s.min_speed
            };
            // (Refroidissement du cœur : le contournement à fond emporte beaucoup d'eau, il faut la rendre.)
            let hi = if ph == Phase::Shutdown && !producing && !ctx.cooling { s.fill_max_speed } else { s.max_speed };

            if !usable {
                // Pompe qui ne démarre pas (le joueur doit l'allumer) : au moins 1 % demandé, pour
                // qu'elle tourne dès qu'il l'allume (à 0 %, le jeu la laisse arrêtée). Le PID repart de
                // là quand elle tourne et monte la vitesse selon le besoin : une pompe qui démarrait
                // d'un coup à 60 ou 100 % faisait dépasser le niveau (61 → 73 % dans la partie de
                // l'auteur du 17/12).
                self.ready[i] = false;
                let out = if ov.sg_pump_full[i] {
                    forced.push(i);
                    100.0
                } else {
                    lo.max(PUMP_MIN_ORDER)
                };
                self.last_out[i] = Some(out);
                ctx.out.number(Subsystem::SteamGen, &sg_pump_var(i), out, 0.5, ctx.clock);
                waiting.push(text!("pompe secondaire {n} à allumer"));
                lines.push((
                    text!("GV {n}"),
                    text!(
                        "niveau {level:.1} % → {target:.0} % · pompe ARRÊTÉE ({}), vitesse préparée {out:.0} %{flows} · {} · {vent}",
                        l.pump_off_short(),
                        show(l.sg_pressure, 1, "bar")
                    ),
                ));
                continue;
            }

            let pid = &mut self.pids[i];
            // Pompe améliorée (plus d'eau par % de vitesse) : PID adouci d'autant.
            pid.configure(s.gains.compensated(ctx.factors.sg_pumps[i]), -100.0, 100.0, None, None);
            if !self.ready[i] {
                pid.reset(ordered - ff);
                self.sp_eff[i] = Some(level);
                self.last_out[i] = Some(ordered);
                self.ready[i] = true;
            }
            let sp = ramp(self.sp_eff[i].unwrap_or(level), target, LEVEL_RAMP, ctx.dt);
            self.sp_eff[i] = Some(sp);
            let trim = pid.update(sp, level, ctx.dt);
            let mut out = (ff + trim).clamp_safe(lo, hi.max(lo));

            // Sauvegardes aux limites (la limite basse seulement quand la centrale est chaude).
            if hot && level < s.low_limit {
                let ratio = ((s.low_limit - level) / LIMIT_SPAN).clamp(0.0, 1.0);
                out += (s.max_speed - out).max(0.0) * ratio;
                guards.push(text!("GV {n} sous {:.0} % : pompe poussée", s.low_limit));
            } else if level > s.high_limit {
                // Comme le niveau très haut d'un vrai REP : l'alimentation est réduite jusqu'à l'arrêt.
                let ratio = ((level - s.high_limit) / LIMIT_SPAN).clamp(0.0, 1.0);
                out = (out * (1.0 - ratio)).max(s.min_speed).min(out);
                guards.push(text!("GV {n} au-dessus de {:.0} % : pompe réduite", s.high_limit));
            }
            // Variation limitée.
            if let Some(prev) = self.last_out[i]
                && s.rate > 0.0
            {
                let step = s.rate * ctx.dt;
                out = out.clamp_safe(prev - step, prev + step);
            }
            if ov.sg_pump_full[i] {
                out = 100.0;
                forced.push(i);
            }
            // Le PID reprend de la vitesse réellement demandée (anti-emballement, sans à-coup).
            pid.track(out - ff);
            self.last_out[i] = Some(out);
            // Pas minimal des commandes : plus fin pour une pompe améliorée (0,5 % d'une pompe trois fois
            // plus forte, c'est 1,5 % du débit d'origine : le niveau battrait autour de sa consigne).
            let min_step = 0.5 / ctx.factors.sg_pumps[i].max(1.0);
            ctx.out.number(Subsystem::SteamGen, &sg_pump_var(i), out, min_step, ctx.clock);
            if self.drift[i].check((level - sp).abs() > 15.0, ctx.clock, 60.0) {
                ctx.alert(Level::Warning, Subsystem::SteamGen, text!("GV {n} loin de sa consigne : {level:.0} % pour {sp:.0} %"));
            }
            let anticipation = if ff > 0.05 { text!(" (anticipation {ff:.0} %)") } else { Text::default() };
            let pump_text = if pump_on {
                text!("pompe {out:.0} %{anticipation}")
            } else if out < PUMP_MIN_ORDER {
                // Mise à 0 % par le pilote : le jeu l'affiche arrêtée, ce n'est pas une panne.
                text!("pompe à 0 % : arrêtée par le pilote, niveau atteint (elle repart d'elle-même quand le niveau baisse)")
            } else {
                text!("pompe {out:.0} % demandée : elle redémarre{anticipation}")
            };
            lines.push((
                text!("GV {n}"),
                text!("niveau {level:.1} % → {sp:.0} % · {pump_text}{flows} · {} · {vent}", show(l.sg_pressure, 1, "bar")),
            ));
        }

        let regime = if !s.feedforward {
            text!("niveau seul (anticipation coupée)")
        } else if max_weight >= 0.999 {
            text!("trois éléments : vapeur, eau et niveau")
        } else if max_weight > 0.0 {
            text!("passage progressif aux trois éléments")
        } else {
            text!("niveau seul (peu de vapeur)")
        };
        rep.line(text!("Circuits en service"), p.loops_in_service_text());
        rep.line(
            text!("Phase"),
            text!("{} : niveau visé {target:.0} % (limites {:.0}-{:.0} %), {regime}", ph.label(), s.low_limit, s.high_limit),
        );
        for (label, value) in lines {
            rep.line(label, value);
        }
        rep.line(
            text!("Pression"),
            text!(
                "visée vers {:.0} bar (tenue par le cœur et les turbines) · {}",
                s.pressure_target,
                if s.vent_control {
                    text!("évents fermés en marche, ouverts au-delà de {:.0} bar", s.vent_open_above)
                } else {
                    text!("évents laissés au joueur")
                }
            ),
        );
        if !guards.is_empty() {
            rep.line(text!("Sauvegardes"), guards.joined(" ; "));
        }
        let idle_text = if idle.is_empty() {
            Text::default()
        } else {
            let list: Vec<Text> = idle.iter().map(|n| Text::raw(n.to_string())).collect();
            text!(" (circuit {} pas en service)", list.joined(", "))
        };
        rep.state = if !forced.is_empty() {
            let list: Vec<Text> = forced.iter().map(|i| text!("GV {}", i + 1)).collect();
            LoopState::Forced(text!("sécurité : pompe à 100 % ({})", list.joined(", ")))
        } else if !active {
            LoopState::Manual
        } else if !any {
            LoopState::Waiting(if idle.is_empty() {
                text!("aucun GV installé ou lisible")
            } else {
                text!("aucun circuit en service : allume la pompe primaire (et la pompe secondaire) du circuit à démarrer")
            })
        } else if !waiting.is_empty() {
            LoopState::Waiting(text!("{}{idle_text}", waiting.joined(", ")))
        } else {
            LoopState::Active
        };
        let _ = pumps_off;
        rep
    }
}
