//! Poste électrique : disjoncteurs des alternateurs, transformateurs et bancs de résistances.
//!
//! Ce que fait le jeu (lu dans son code : TransformacionInternaDeEnergia, Resistor, Transformador) :
//! - le courant des alternateurs couplés passe par les transformateurs vers le réseau. Ce qui dépasse
//!   le seuil de dérivation (RES_DIVERT_SURPLUS_FROM_MW : la demande du réseau en dérivation
//!   automatique) et tout le courant des alternateurs découplés partent dans les bancs de résistances
//!   branchés, répartis à parts égales ;
//! - un banc est branché si l'interrupteur principal ET son interrupteur sont sur marche, et qu'il
//!   n'est ni en construction, ni en maintenance, ni détruit (sauf levier de dérivation du banc, qui
//!   passe outre les interrupteurs). Son interrupteur ne le branche qu'au moment où on l'actionne,
//!   une fois le réseau interne actif : un banc construit ou réparé alors que son interrupteur était
//!   déjà sur marche reste débranché (situation 3 de RESISTOR_BANKS_JSON). Le couper puis le
//!   remettre le rebranche ;
//! - la capacité d'un banc vient de ses barres de résistance en place et pas grillées, plafonnée par
//!   sa classe (A 90, B 120, C 250 MW, +10 % par amélioration) ; le jeu donne la somme des bancs
//!   branchés (RES_ABSORPTION_CAPACITY_MW) et ce qu'ils absorbent (RES_EFFECTIVELY_DERIVED_ENERGY_MW) ;
//! - un banc chauffe avec sa charge, vers la moitié de sa température max à pleine capacité : un peu
//!   avant, il commence à s'user et grille ses barres une à une. Alarme « bancs surchauffés » au-delà de
//!   70 % de la température max, « bancs surchargés » après 30 s au-delà de la capacité ;
//! - chaque transformateur prend une part de la puissance proportionnelle à sa capacité (classe A 150,
//!   B 250, C 350 MW, +10 % par amélioration, réduite en proportion de son intégrité). Au-delà de 120 %
//!   (plus la protection achetée), il s'abîme et le jeu allume son alarme. L'inventaire donne leur
//!   capacité ([`super::inventory`]), le rapport d'entretien leur intégrité ; ni leur levier, ni la
//!   puissance qui les traverse ne sont dans l'API : leur charge est estimée ici.
//!
//! En AUTO, le pilote garde l'interrupteur principal et ceux des bancs sur marche, et réarme (coupe
//! puis remet) un banc resté débranché interrupteur sur marche. Les disjoncteurs des alternateurs et
//! les leviers des transformateurs ne se commandent pas par l'API : ils restent au joueur.

use crate::lang::{Joined, Text, text};
use super::inventory::names_transformer;
use super::plant::{BANKS, BankState, LOOPS};
use super::{Ctx, DriftWatch, Level, LoopState, Subsystem, SubsystemReport, show};

pub const MAIN_SWITCH: &str = "RESISTOR_BANKS_MAIN_SWITCH";

pub fn bank_switch(i: usize) -> String {
    format!("RESISTOR_BANK_0{}_SWITCH", i + 1)
}

/// Réarmement : attente max de la relecture « coupé » avant de remettre l'interrupteur (s de jeu).
const REARM_OFF_TIMEOUT_S: f64 = 15.0;
/// Réarmement : attente max de la relecture « en marche » avant d'abandonner cet essai (s de jeu).
const REARM_ON_TIMEOUT_S: f64 = 60.0;
/// Délai minimal entre deux réarmements d'un même banc (s de jeu).
const REARM_SPACING_S: f64 = 60.0;
/// Bancs chargés au-delà du seuil : alerte après ce délai (s de jeu).
const OVERLOAD_DELAY_S: f64 = 20.0;
/// Transformateurs chargés au-delà du seuil : alerte après ce délai (s de jeu).
const TRANSFORMER_DELAY_S: f64 = 30.0;
/// Le jeu abîme les transformateurs au-delà de ce pourcentage de leur capacité (sans protection achetée).
pub const TRANSFORMER_DAMAGE_PCT: f64 = 120.0;

/// Alarme du jeu « transformateurs surchargés » (AL056), dans une de ses langues : « SALLE DES
/// TRANSFORMATEURS - TRANSFOS SURCHARGÉS ». Les alarmes des bancs de résistances commencent par le même
/// nom de salle : seul le texte après le tiret compte.
pub fn is_transformer_overload_alarm(alarm: &str) -> bool {
    names_transformer(alarm.rsplit(" - ").next().unwrap_or(alarm))
}

/// Turbine qui tourne (tr/min) : son alternateur produit, même découplé.
const SPINNING_RPM: f64 = 100.0;
/// Après un réarmement, l'état d'un banc (RESISTOR_BANKS_JSON, relu à part du lot de variables)
/// n'est sûr qu'à partir du 2e tableau reçu : le 1er a pu être lu avant la remise de l'interrupteur.
const FRESH_READS_AFTER_REARM: u64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum RearmStep {
    #[default]
    Idle,
    /// Interrupteur coupé par le pilote, en attente de la relecture.
    Off { since: f64 },
    /// Interrupteur remis, en attente de la relecture.
    On { since: f64 },
}

#[derive(Debug, Clone, Default)]
struct Rearm {
    step: RearmStep,
    /// Banc débranché alors que son interrupteur (et le principal) sont sur marche.
    stuck: DriftWatch,
    attempts: u32,
    last: Option<f64>,
    /// Réarmement fini (interrupteur relu en marche) au tableau des vannes n° … : jusqu'à ce que
    /// l'état du banc soit relu, celui qu'on a date d'avant (« débranché ») et ne prouve rien.
    reread_from: Option<u64>,
}

impl Rearm {
    /// L'état du banc n'a pas encore été relu depuis la fin du réarmement.
    fn awaiting_reread(&self, reads: u64) -> bool {
        self.reread_from.is_some_and(|from| reads < from + FRESH_READS_AFTER_REARM)
    }
}

/// Chiffres du poste électrique, pour les jauges de la carte.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GridGauge {
    /// Puissance absorbée par les bancs en ce moment (MW).
    pub absorbed_mw: Option<f64>,
    /// Capacité des bancs branchés, annoncée par le jeu (MW).
    pub available_mw: Option<f64>,
    /// Capacité nominale des bancs construits (inventaire, sinon capacité d'un banc × nombre de bancs),
    /// `None` si aucun n'est lisible.
    pub nominal_mw: Option<f64>,
    pub banks_built: usize,
    pub banks_connected: usize,
    /// Puissance estimée vers le réseau, à travers les transformateurs (MW).
    pub to_grid_mw: Option<f64>,
    /// Capacité des transformateurs (MW), lue dans le jeu ou réglée en secours, `None` si rien ne la dit.
    pub transformer_capacity_mw: Option<f64>,
    /// Charge estimée des transformateurs (%).
    pub transformer_load_pct: Option<f64>,
}

#[derive(Debug, Default)]
pub struct GridLoop {
    rearm: [Rearm; BANKS],
    overload: DriftWatch,
    transformer: DriftWatch,
    gauge: GridGauge,
}

impl GridLoop {
    pub fn engage(&mut self) {
        self.rearm = Default::default();
    }

    /// Passage en MANUEL : un banc coupé pour un réarmement est remis en marche.
    pub fn disengage(&mut self, ctx: &mut Ctx) {
        for (i, rearm) in self.rearm.iter().enumerate() {
            if matches!(rearm.step, RearmStep::Off { .. } | RearmStep::On { .. }) {
                // Sans relecture : la commande « coupé » vient peut-être de partir, le jeu ne l'a pas encore relue.
                ctx.out.switch(Subsystem::Grid, &bank_switch(i), true, None, ctx.clock);
            }
        }
        self.rearm = Default::default();
    }

    /// Chiffres des jauges (dernier cycle).
    pub fn gauge(&self) -> GridGauge {
        self.gauge.clone()
    }

    /// `trial` : sous-système en ESSAI (les commandes sont notées, pas envoyées).
    /// `total_demand` : événement « Demande totale » du jeu repéré par les turbines (le jeu ne dérive
    /// plus le surplus vers les bancs).
    pub fn step(&mut self, ctx: &mut Ctx, active: bool, trial: bool, total_demand: bool) -> SubsystemReport {
        let settings = ctx.settings;
        let s = &settings.grid;
        let p = ctx.plant;
        let r = &p.resistors;
        let clock = ctx.clock;
        let banks: Option<[BankState; BANKS]> = p.valves.resistor_banks;
        let mut rep = SubsystemReport::new(Subsystem::Grid);

        // --- Alternateurs : production couplée (vers les transformateurs) et courant à vide.
        let mut coupled_mw = 0.0;
        let mut decoupled_mw = 0.0;
        let mut any_spinning = false;
        let mut breakers = Vec::new();
        for i in 0..LOOPS {
            let l = &p.loops[i];
            if !l.turbine_installed {
                continue;
            }
            let mw = l.generator_kw.map(|kw| kw / 1000.0).filter(|mw| mw.is_finite());
            any_spinning |= l.rpm.is_some_and(|rpm| rpm > SPINNING_RPM) || mw.is_some_and(|mw| mw > 0.5);
            let text = match l.breaker_open {
                Some(false) => {
                    coupled_mw += mw.unwrap_or(0.0).max(0.0);
                    text!("{} fermé ({}, {})", i + 1, show(mw, 1, "MW"), show(l.generator_hz, 1, "Hz"))
                }
                Some(true) => match mw {
                    Some(mw) if mw > 0.5 => {
                        decoupled_mw += mw;
                        text!("{} ouvert ({mw:.1} MW à vide, vers les bancs)", i + 1)
                    }
                    _ => text!("{} ouvert", i + 1),
                },
                None => text!("{} illisible", i + 1),
            };
            breakers.push(text);
        }

        // --- Bancs de résistances.
        // État des bancs pas encore relu depuis un réarmement : il date d'avant la remise de l'interrupteur.
        let reads = p.valves_reads;
        let mut rereading = [false; BANKS];
        for (i, rearm) in self.rearm.iter_mut().enumerate() {
            rereading[i] = rearm.awaiting_reread(reads);
            if !rereading[i] {
                rearm.reread_from = None;
            }
        }
        // Capacité (lot de variables) et nombre de bancs branchés (état relu à part) pas forcément
        // d'accord : réarmement qui vient de finir, ou interrupteur en cours de remise (le jeu a
        // peut-être déjà rebranché le banc).
        let any_rereading = banks.is_some()
            && self.rearm.iter().zip(rereading).any(|(rearm, rereading)| rereading || matches!(rearm.step, RearmStep::On { .. }));
        let built = banks.map_or(0, |b| b.iter().filter(|b| b.present()).count());
        let connected = banks.map_or(0, |b| b.iter().filter(|b| b.connected()).count());
        let available = p.resistor_capacity_mw.filter(|c| c.is_finite()).map(|c| c.max(0.0));
        let absorbed = r.absorbed_mw.filter(|a| a.is_finite()).map(|a| a.max(0.0));
        // Capacité d'un banc : mesurée dans le jeu (capacité ÷ bancs branchés, une fois stable : elle dit
        // la classe et les améliorations), sinon le réglage.
        let (bank_mw, bank_source) = match ctx.capacity.bank_mw {
            Some(mw) => (mw, text!("mesuré dans le jeu ({})", bank_class(mw))),
            None if connected > 0 => (s.bank_nominal_mw, text!("réglage, mesure dans un instant")),
            None => (s.bank_nominal_mw, text!("réglage, aucun banc branché pour le mesurer")),
        };
        // L'inventaire dit la capacité de chaque banc, même débranché ou de classe différente.
        let nominal = ctx.capacity.banks_nominal_mw.or((built > 0).then_some(built as f64 * bank_mw));
        rep.line(
            text!("Capacité max"),
            match nominal {
                Some(n) if ctx.capacity.banks_nominal_mw.is_some() => text!("{n:.0} MW (somme des {built} bancs posés, lue dans le jeu)"),
                Some(n) => text!("{n:.0} MW ({built} × {bank_mw:.0} MW, {bank_source})"),
                None if banks.is_some() => text!("— (aucun banc lisible : réseau interne à l'arrêt ?)"),
                None => text!("— (état des bancs pas encore lu)"),
            },
        );
        rep.line(
            text!("Capacité actuelle"),
            match (available, banks) {
                (Some(c), Some(_)) if any_rereading => text!("{c:.0} MW branchés (état des bancs en cours de relecture)"),
                (Some(c), Some(_)) => text!("{c:.0} MW branchés ({connected} sur {built})"),
                (Some(c), None) => text!("{c:.0} MW branchés"),
                (None, _) => text!("— (le jeu ne la donne pas)"),
            },
        );
        let load_pct = match (absorbed, available) {
            (Some(a), Some(c)) if c > 0.0 => Some(a / c * 100.0),
            _ => None,
        };
        rep.line(
            text!("Absorbé maintenant"),
            match (absorbed, load_pct) {
                (Some(a), Some(pct)) => text!("{a:.1} MW ({pct:.0} % de la capacité actuelle)"),
                (Some(a), None) => text!("{a:.1} MW"),
                (None, _) => Text::raw("—"),
            },
        );
        if let Some(from) = r.divert_from_mw.filter(|f| f.is_finite()) {
            if total_demand {
                rep.line(
                    text!("Dérivation"),
                    text!(
                        "Demande totale en cours : le jeu n'envoie plus aux bancs le surplus au-delà de {from:.0} MW, tout va au réseau (seul le courant des alternateurs découplés y va encore)"
                    ),
                );
            } else {
                rep.line(text!("Dérivation"), text!("le surplus au-delà de {from:.0} MW vers le réseau part dans les bancs"));
            }
        }
        rep.line(
            text!("Interrupteur principal"),
            match r.main_switch {
                Some(true) => text!("sur marche"),
                Some(false) => text!("COUPÉ : aucun banc ne peut absorber"),
                None => text!("illisible"),
            },
        );
        // Part de chaque banc branché, sauf pendant une relecture (le nombre de bancs branchés date d'avant).
        let per_bank_capacity = match available {
            Some(c) if connected > 0 && !any_rereading => Some(c / connected as f64),
            _ => None,
        };
        let per_bank_absorbed = match absorbed {
            Some(a) if connected > 0 && !any_rereading => Some(a / connected as f64),
            _ => None,
        };

        let main_on = r.main_switch == Some(true);
        let mut stuck_long = [false; BANKS];
        for i in 0..BANKS {
            let bank = banks.map(|b| b[i]);
            let switch = r.switches[i];
            let stuck = !rereading[i]
                && main_on
                && switch == Some(true)
                && bank.is_some_and(|b| b.situation == Some(BankState::DISCONNECTED));
            stuck_long[i] = self.rearm[i].stuck.check(stuck, clock, s.rearm_after_s);
            if bank.is_some_and(|b| b.connected()) {
                self.rearm[i].attempts = 0;
            }
            let switch_text = match switch {
                Some(true) => text!("interrupteur en marche"),
                Some(false) => text!("interrupteur coupé"),
                None => text!("interrupteur illisible"),
            };
            let mut text = match bank {
                Some(b) if rereading[i] => {
                    text!("réarmé, état relu dans un instant · {} · {switch_text}", show(b.temperature, 0, "°C"))
                }
                Some(b) if b.connected() => {
                    let share = match (per_bank_capacity, per_bank_absorbed) {
                        (Some(c), Some(a)) => text!(" ≈ {c:.0} MW, absorbe ≈ {a:.1} MW"),
                        (Some(c), None) => text!(" ≈ {c:.0} MW"),
                        _ => Text::default(),
                    };
                    text!("branché{share} · {} · {switch_text}", show(b.temperature, 0, "°C"))
                }
                Some(b) if b.present() => text!("débranché · {} · {switch_text}", show(b.temperature, 0, "°C")),
                Some(b) => text!("{} · {switch_text}", b.label()),
                None => switch_text.clone(),
            };
            match self.rearm[i].step {
                RearmStep::Off { .. } | RearmStep::On { .. } if trial => text.push(text!(" · réarmement en cours (ESSAI, rien n'est envoyé)")),
                RearmStep::Off { .. } | RearmStep::On { .. } => text.push(text!(" · réarmement en cours")),
                RearmStep::Idle if self.rearm[i].attempts > 0 && stuck && !trial => {
                    text.push(text!(" · réarmé {} fois sans effet", self.rearm[i].attempts));
                }
                RearmStep::Idle => {}
            }
            rep.line(text!("Banc {}", i + 1), text);
        }
        if !breakers.is_empty() {
            rep.line(text!("Disjoncteurs"), breakers.joined(" · "));
        }

        // --- Transformateurs (estimation) : la production couplée moins le surplus parti dans les bancs.
        let surplus_absorbed = absorbed.map_or(0.0, |a| (a - decoupled_mw).max(0.0));
        let to_grid = (!breakers.is_empty()).then(|| (coupled_mw - surplus_absorbed).max(0.0));
        let transformer_capacity = ctx.capacity.transformers_mw();
        let transformers = ctx.capacity.transformers.unwrap_or_default();
        let transformer_load = match (to_grid, transformer_capacity) {
            (Some(g), Some(c)) if c > 0.0 => Some(g / c * 100.0),
            _ => None,
        };
        rep.line(
            text!("Transformateurs"),
            match (to_grid, transformer_load) {
                (Some(g), Some(pct)) if transformers.from_game => text!(
                    "≈ {g:.0} MW vers le réseau, {pct:.0} % des {:.0} MW qu'ils peuvent porter (abîmés au-delà de \
                     {TRANSFORMER_DAMAGE_PCT:.0} %)",
                    transformers.capacity_mw
                ),
                (Some(g), Some(pct)) => text!(
                    "≈ {g:.0} MW vers le réseau, {pct:.0} % de {} × {:.0} MW (réglage de secours, le jeu ne les a pas encore \
                     donnés ; abîmés au-delà de {TRANSFORMER_DAMAGE_PCT:.0} %)",
                    s.transformer_fallback_count, s.transformer_fallback_mw
                ),
                (Some(g), None) => text!("≈ {g:.0} MW vers le réseau (aucun transformateur utilisable connu)"),
                _ => Text::raw("—"),
            },
        );
        for (i, unit) in transformers.units.iter().enumerate() {
            let Some(unit) = unit else { continue };
            let integrity = transformers.integrity[i].map_or(Text::default(), |pct| text!(" · intégrité {pct:.0} %"));
            let usable = if unit.usable { Text::default() } else { text!(" · hors service (détruit ou en maintenance), ne compte pas") };
            rep.line(text!("Transformateur {}", i + 1), text!("{:.0} MW, améliorations comprises (lu dans le jeu){integrity}{usable}", unit.mw));
        }
        self.gauge = GridGauge {
            absorbed_mw: absorbed,
            available_mw: available,
            nominal_mw: nominal,
            banks_built: built,
            banks_connected: connected,
            to_grid_mw: to_grid,
            transformer_capacity_mw: transformer_capacity,
            transformer_load_pct: transformer_load,
        };

        // --- Alertes (affichées même sur OFF).
        let over = load_pct.is_some_and(|pct| pct > s.load_alert_pct);
        if self.overload.check(over, clock, OVERLOAD_DELAY_S) {
            ctx.alert(
                Level::Warning,
                Subsystem::Grid,
                text!(
                    "Bancs de résistances chargés à {:.0} % de leur capacité ({:.0} MW sur {:.0}) : vers 90-100 % ils s'usent et \
                     grillent leurs barres. Moins de courant à vide (turbines découplées) ou plus de bancs branchés",
                    load_pct.unwrap_or(0.0),
                    absorbed.unwrap_or(0.0),
                    available.unwrap_or(0.0)
                ),
            );
        }
        // Rien sur les réglages de secours : une capacité supposée ne vaut pas une alerte.
        let overloaded = transformers.from_game && transformer_load.is_some_and(|pct| pct > s.transformer_alert_pct);
        if self.transformer.check(overloaded, clock, TRANSFORMER_DELAY_S) {
            ctx.alert(
                Level::Warning,
                Subsystem::Grid,
                text!(
                    "Transformateurs chargés à ≈ {:.0} % (≈ {:.0} MW pour {:.0} MW de capacité) : le jeu les abîme au-delà de {TRANSFORMER_DAMAGE_PCT:.0} %",
                    transformer_load.unwrap_or(0.0),
                    to_grid.unwrap_or(0.0),
                    transformer_capacity.unwrap_or(0.0)
                ),
            );
        }
        if r.main_switch == Some(false) && !active && any_spinning {
            ctx.alert(
                Level::Warning,
                Subsystem::Grid,
                text!("Interrupteur principal des bancs de résistances coupé : rien n'absorbe le surplus ni le courant des alternateurs \
                 découplés (il use les alternateurs)"),
            );
        }
        if connected > 0 && available == Some(0.0) && any_spinning {
            ctx.alert(
                Level::Warning,
                Subsystem::Grid,
                text!(
                    "Bancs de résistances branchés : {connected}, mais 0 MW de capacité : barres de résistance absentes ou grillées"
                ),
            );
        }
        for (i, bank) in banks.iter().flatten().enumerate() {
            if bank.situation == Some(BankState::DESTROYED) {
                ctx.alert(Level::Info, Subsystem::Grid, text!("Banc de résistances {} détruit : à reconstruire", i + 1));
            }
            if !stuck_long[i] {
                continue;
            }
            let rearm = &self.rearm[i];
            if !active || !s.rearm || trial {
                let hint = if trial && s.rearm {
                    text!("en ESSAI, le pilote note la coupure et la remise sans les envoyer")
                } else if !s.rearm {
                    text!("le réarmement automatique est désactivé dans les réglages")
                } else {
                    text!("ou passe le transformateur en AUTO")
                };
                ctx.alert(
                    Level::Info,
                    Subsystem::Grid,
                    text!(
                        "Banc de résistances {} débranché alors que son interrupteur est sur marche : coupe-le puis remets-le ({hint})",
                        i + 1
                    ),
                );
            } else if rearm.attempts >= s.rearm_attempts && rearm.step == RearmStep::Idle {
                ctx.alert(
                    Level::Warning,
                    Subsystem::Grid,
                    text!(
                        "Banc de résistances {} toujours débranché (réarmé {} fois sans effet) : vérifie dans le jeu ses barres de \
                         résistance, sa porte, une maintenance en cours ou le levier de dérivation du banc",
                        i + 1,
                        rearm.attempts
                    ),
                );
            }
        }

        if !active {
            self.rearm.iter_mut().for_each(|r| r.step = RearmStep::Idle);
            rep.state = LoopState::Manual;
            return rep;
        }
        if r.main_switch.is_none() && r.switches.iter().all(Option::is_none) {
            rep.state = LoopState::Waiting(text!("le jeu ne donne pas les interrupteurs des bancs de résistances"));
            return rep;
        }

        // --- AUTO : interrupteur principal, puis chaque banc.
        if let Some(main) = r.main_switch {
            ctx.out.switch(Subsystem::Grid, MAIN_SWITCH, true, Some(main), clock);
        }
        for i in 0..BANKS {
            let Some(switch) = r.switches[i] else { continue };
            let var = bank_switch(i);
            let bank = banks.map(|b| b[i]);
            let rearm = &mut self.rearm[i];
            match rearm.step {
                RearmStep::Off { since } => {
                    ctx.out.switch(Subsystem::Grid, &var, false, Some(switch), clock);
                    if !switch || clock - since > REARM_OFF_TIMEOUT_S {
                        rearm.step = RearmStep::On { since: clock };
                    }
                    continue;
                }
                RearmStep::On { since } => {
                    ctx.out.switch(Subsystem::Grid, &var, true, Some(switch), clock);
                    if switch || clock - since > REARM_ON_TIMEOUT_S {
                        rearm.step = RearmStep::Idle;
                        rearm.attempts += 1;
                        rearm.last = Some(clock);
                        rearm.stuck.reset();
                        // Le jeu rebranche le banc tout de suite, mais son état n'est relu qu'avec le
                        // tableau des vannes : pas de verdict « sans effet » avant.
                        rearm.reread_from = Some(reads);
                    }
                    continue;
                }
                RearmStep::Idle => {}
            }
            // Un banc détruit n'est pas touché (il faut le reconstruire).
            if bank.is_some_and(|b| b.situation == Some(BankState::DESTROYED)) {
                continue;
            }
            ctx.out.switch(Subsystem::Grid, &var, true, Some(switch), clock);
            if s.rearm
                && stuck_long[i]
                && rearm.attempts < s.rearm_attempts
                && rearm.last.is_none_or(|t| clock - t >= REARM_SPACING_S)
            {
                rearm.step = RearmStep::Off { since: clock };
                ctx.out.switch(Subsystem::Grid, &var, false, Some(switch), clock);
            }
        }
        rep.state = LoopState::Active;
        rep
    }
}

/// Classe probable d'un banc de résistances d'après sa capacité mesurée (A 90, B 120, C 250 MW, +10 % par
/// amélioration, 5 au plus) : A jusqu'à 135 MW, B jusqu'à 180, C au-delà. Entre 120 et 135, A amélioré ou B.
fn bank_class(mw: f64) -> Text {
    let guess = |base: f64, class: &str| {
        let steps = ((mw / base - 1.0) / 0.1).round();
        if steps <= 0.0 { text!("classe {class}") } else { text!("classe {class} améliorée ≈ {steps:.0} fois") }
    };
    if mw < 119.0 {
        guess(90.0, "A")
    } else if mw <= 136.0 {
        text!("classe A améliorée ou B")
    } else if mw <= 181.0 {
        guess(120.0, "B")
    } else {
        guess(250.0, "C")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Textes AL054 à AL056 du jeu (28/12/2026), précédés du nom de la salle.
    #[test]
    fn l_alarme_des_transformateurs_se_reconnait_dans_toutes_les_langues_du_jeu() {
        for alarm in [
            "变压器房 - 电力变压器过载",
            "TRANSFORMER ROOM - OVERLOADED POWER TRANSFORMERS",
            "SALA DE TRANSFORMADORES - TRANSFORMADORES DE POTENCIA SOBRECARGADOS",
            "SALLE DES TRANSFORMATEURS - TRANSFOS SURCHARGÉS",
            "TRANSFORMATORRAUM - Überlastete Leistungstransformatoren",
            "ТРАНСФОРМАТОРНАЯ - ПЕРЕГРУЗКА СИЛОВЫХ ТРАНСФОРМАТОРОВ",
            "ТРАНСФОРМАТОРНА - ПЕРЕВАНТАЖЕНІ СИЛОВІ ТРАНСФОРМАТОРИ",
        ] {
            assert!(is_transformer_overload_alarm(alarm), "{alarm}");
        }
        for alarm in [
            "变压器房 - 电阻器组过载",
            "TRANSFORMER ROOM - OVERLOADED RESISTOR BANK",
            "SALLE DES TRANSFORMATEURS - SURCHARGE DES RÉSISTANCES",
            "SALLE DES TRANSFORMATEURS - DÉCONNECTÉ DU RÉSEAU ÉLECTRIQUE",
            "TRANSFORMATORRAUM - ÜBERLADTE WIDERSTANDSBANKEN",
            "ТРАНСФОРМАТОРНАЯ - ПЕРЕГРУЗКА ГРУППЫ РЕЗИСТОРОВ",
            "CORE_TEMPERATURE_CRITICAL",
        ] {
            assert!(!is_transformer_overload_alarm(alarm), "{alarm}");
        }
    }
}
