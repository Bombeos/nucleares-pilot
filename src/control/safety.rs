//! Sécurités anti-SCRAM, calculées avant les autres automatismes.
//!
//! - Alertes en permanence (même en MANUEL) : alarmes affichées par le jeu (ALARMS_ACTIVE), cœur
//!   trop chaud ou qui chauffe trop vite, vapeur dans le cœur, pression du cœur ou du pressuriseur
//!   trop haute, GV presque vide, barres abîmées, centrale sur ses secours (ni turbine, ni alimentation
//!   externe : les pompes ralentissent).
//! - Seuils du cœur (réglables en degrés, voulus par l'auteur le 2026-12-17) : alarme 390 °C,
//!   insertion de sécurité 400 °C, SCRAM automatique 420 °C.
//! - En AUTO, actions placées avant les seuils d'arrêt d'urgence du jeu :
//!   - insertion des barres par paliers, jusqu'à les enfoncer à fond s'il le faut (bride
//!     l'extraction maximale du régulateur des barres), aussi quand le jeu affiche une alarme de
//!     température du cœur (elle précède le SCRAM du jeu) ;
//!   - pompe secondaire forcée à 100 % si un GV se vide ;
//!   - vanne de décharge du pressuriseur ouverte en surpression, puis refermée ;
//!   - SCRAM automatique (option cochée par défaut) au seuil de SCRAM ou si le jeu annonce une
//!     fusion imminente. Sécurités sur OFF ou ESSAI : rien n'est envoyé, une alerte le rappelle.

use crate::lang::{Joined, Text, text};
use super::outbox::ValveAction;
use super::plant::LOOPS;
use super::{Ctx, DriftWatch, Level, LoopState, Subsystem, SubsystemReport, show};

pub const RELIEF_VALVE: &str = "Valvula_Pressurizer_Relief_Vent";
pub const SCRAM_BUTTON: &str = "CORE_SCRAM_BUTTON";

/// Centrale sans turbine ni alimentation externe depuis ce temps (s) : alerte. Le jeu passe par là un
/// court instant quand il change de source.
const BACKUP_S: f64 = 2.0;

/// Ce que les sécurités imposent aux autres automatismes pendant ce cycle.
#[derive(Debug, Clone, Default)]
pub struct Overrides {
    /// Extraction maximale imposée aux barres (%).
    pub rods_max_extraction: Option<f64>,
    /// Pompe secondaire forcée à 100 % (GV presque vide).
    pub sg_pump_full: [bool; LOOPS],
}

#[derive(Debug, Default)]
pub struct SafetyLoop {
    cap: Option<f64>,
    next_insert: f64,
    relief_open: bool,
    /// Le pilote a ouvert la vanne de décharge au moins une fois depuis le passage en AUTO.
    relief_touched: bool,
    scram_sent: bool,
    /// Ni turbine ni alimentation externe.
    backup: DriftWatch,
}

/// Noms du cœur et de son combustible dans les sept langues du jeu. Le jeu écrit une alarme sous la forme
/// « LIEU - PROBLÈME » : seul le lieu dit de quel équipement il s'agit. En français, celles des barres et des
/// pompes primaires disent aussi « CŒUR » après le tiret.
const CORE_PLACES: [&str; 13] = [
    "CŒUR", "CORE", "NÚCLEO", "KERN", "АКТИВН", "ЯДР", "堆芯", "COMBUSTIBLE", "FUEL", "BRENNSTOFF", "ТОПЛИВ", "ПАЛИВ", "燃料",
];
const TEMPERATURE_WORDS: [&str; 3] = ["TEMP", "ТЕМП", "温度"];
/// « Régulation de température coupée », en allemand et en russe : le combustible n'est pas trop chaud.
const REGULATION_WORDS: [&str; 2] = ["REGELUNG", "РЕГУЛИРОВАНИЕ"];

/// Le jeu signale-t-il un cœur (ou un combustible) trop chaud ? Les alarmes de température des autres
/// équipements ne comptent pas. Celle des barres non plus : dans le jeu, une barre chauffe d'autant plus
/// qu'elle est enfoncée.
pub fn is_core_temp_alarm(alarm: &str) -> bool {
    let alarm = alarm.to_uppercase();
    let (place, problem) = alarm.split_once(" - ").unwrap_or((&alarm, &alarm));
    let says = |text: &str, words: &[&str]| words.iter().any(|w| text.contains(w));
    says(place, &CORE_PLACES) && says(problem, &TEMPERATURE_WORDS) && !says(problem, &REGULATION_WORDS)
}

impl SafetyLoop {
    pub fn engage(&mut self) {
        *self = Self::default();
    }

    pub fn disengage(&mut self, ctx: &mut Ctx) {
        if self.relief_open {
            ctx.out.valve(Subsystem::Safety, RELIEF_VALVE, ValveAction::Close, ctx.plant.valves.get(RELIEF_VALVE), ctx.clock);
        }
        *self = Self::default();
    }

    pub fn step(&mut self, ctx: &mut Ctx, active: bool) -> (Overrides, SubsystemReport) {
        let p = ctx.plant;
        let settings = ctx.settings;
        let s = &settings.safety;
        let mut rep = SubsystemReport::new(Subsystem::Safety);
        let mut ov = Overrides::default();
        let temp_max = p.core_temp_max.filter(|m| *m > 0.0).unwrap_or(550.0);
        let rate = ctx.temp_rate.unwrap_or(0.0);
        let operative = p.pressurizer_operative.unwrap_or(ctx.settings.pressurizer.default_operative);
        let core_hot = p.core_temp.is_some_and(|t| t > 150.0);

        rep.line(
            text!("Température cœur"),
            text!(
                "{} (alarme {:.0}, insertion {:.0}, SCRAM {:.0}, max du jeu {:.0} °C)",
                show(p.core_temp, 1, "°C"),
                s.alarm_temp,
                s.action_temp,
                s.scram_temp,
                temp_max
            ),
        );
        rep.line(text!("Variation"), text!("{} (action au-delà de {:.1} °C/s)", show(ctx.temp_rate, 2, "°C/s"), s.temp_rate_act));

        // --- Alertes, toujours actives.
        for alarm in &p.game_alarms {
            ctx.alert(Level::Critical, Subsystem::Safety, text!("Alarme du jeu : {alarm}"));
        }
        let temp_alarm = p.game_alarms.iter().any(|a| is_core_temp_alarm(a));
        if let Some(status) = &p.rods_status {
            ctx.alert(Level::Warning, Subsystem::Safety, text!("Barres : {status}"));
        }
        if let Some(deformed) = &p.rods_deformed {
            ctx.alert(Level::Warning, Subsystem::Safety, text!("Barres déformées : {deformed}"));
        }
        if p.rods_slowed_hot {
            ctx.alert(Level::Warning, Subsystem::Safety, text!("Barres ralenties par la chaleur"));
        }
        if let Some(integrity) = p.core_integrity
            && integrity < 99.5
        {
            ctx.alert(Level::Warning, Subsystem::Safety, text!("Intégrité du cœur : {integrity:.1} %"));
        }
        if let Some(t) = p.core_temp {
            if t >= s.scram_temp {
                ctx.alert(Level::Critical, Subsystem::Safety, text!("Cœur à {t:.0} °C : seuil de SCRAM atteint ({:.0} °C)", s.scram_temp));
            } else if t >= s.action_temp {
                ctx.alert(
                    Level::Critical,
                    Subsystem::Safety,
                    text!("Cœur trop chaud : {t:.0} °C (insertion de sécurité dès {:.0} °C, SCRAM à {:.0} °C)", s.action_temp, s.scram_temp),
                );
            } else if t >= s.alarm_temp {
                ctx.alert(Level::Critical, Subsystem::Safety, text!("ALARME cœur chaud : {t:.0} °C (alarme à {:.0} °C)", s.alarm_temp));
            }
        }
        if rate >= s.temp_rate_act {
            ctx.alert(Level::Critical, Subsystem::Safety, text!("La température du cœur monte vite : +{rate:.1} °C/s"));
        }
        if p.core_imminent_fusion {
            ctx.alert(Level::Critical, Subsystem::Safety, text!("FUSION IMMINENTE signalée par le jeu"));
        }
        if p.core_high_steam {
            ctx.alert(Level::Critical, Subsystem::Safety, text!("Beaucoup de vapeur dans le cœur"));
        } else if p.core_steam {
            ctx.alert(Level::Warning, Subsystem::Safety, text!("Vapeur présente dans le cœur"));
        }
        if let (Some(cp), Some(cmax)) = (p.core_pressure, p.core_pressure_max)
            && cmax > 0.0
            && cp >= s.core_pressure_alert.min(0.95 * cmax)
        {
            ctx.alert(Level::Critical, Subsystem::Safety, text!("Pression du cœur à {cp:.0} bar (maximum {cmax:.0} bar)"));
        }
        let pz_dev = p.pressurizer_pressure.map(|pp| pp - operative);
        if let (Some(pp), Some(dev)) = (p.pressurizer_pressure, pz_dev)
            && dev >= s.relief_open_above
        {
            ctx.alert(Level::Critical, Subsystem::Safety, text!("Surpression du pressuriseur : {pp:.1} bar (service {operative:.0} bar)"));
        }
        let sg_capacity = ctx.settings.steam_gen.capacity;
        for i in 0..LOOPS {
            // Seuls les circuits en service comptent : le GV d'un circuit dont les pompes sont
            // arrêtées ne reçoit pas la chaleur du cœur.
            // Même chose tant que le mode maintenance n'a pas relancé la pompe primaire du circuit.
            let no_heat = p.loops[i].held && !p.primary[i].running();
            if !p.loops[i].installed || !p.loops[i].in_service || !core_hot || no_heat {
                continue;
            }
            if let Some(level) = p.sg_level(i, sg_capacity)
                && level < s.sg_low_level
            {
                let pump = if p.loops[i].pump_running() {
                    Text::default()
                } else {
                    text!(" et sa pompe secondaire est arrêtée ({})", p.loops[i].pump_off_reason())
                };
                ctx.alert(Level::Critical, Subsystem::Safety, text!("GV {} presque vide : {level:.0} %{pump}", i + 1));
                ov.sg_pump_full[i] = active;
            }
        }

        // Courant de la centrale : sans turbine ni alimentation externe, elle vit sur ses secours. Ils ne
        // suffisent pas aux pompes primaires (27/12 : 53 → 3 % en quelques secondes, cœur allumé).
        if self.backup.check(p.supply.on_backup() == Some(true), ctx.clock, BACKUP_S) {
            let source = match (p.supply.on_diesel(), p.supply.on_battery()) {
                (true, _) => text!("elle tourne sur les groupes électrogènes"),
                (false, true) => text!("elle tourne sur les batteries"),
                (false, false) => text!("elle n'a plus de courant"),
            };
            let level = if core_hot && !p.supply.on_diesel() { Level::Critical } else { Level::Warning };
            ctx.alert(
                level,
                Subsystem::Safety,
                text!(
                    "Ni turbine ni alimentation externe pour la centrale : {source}, les pompes ralentissent. Branche \
                     l'alimentation externe (panneau de l'alimentation interne)"
                ),
            );
        }

        let scram_needed = p.core_imminent_fusion || p.core_temp.is_some_and(|t| t >= s.scram_temp);
        if !active {
            if scram_needed {
                ctx.alert(
                    Level::Critical,
                    Subsystem::Safety,
                    text!("Seuil de SCRAM atteint mais « Sécurités » est sur OFF : le pilote n'appuie pas sur le SCRAM, fais-le toi-même"),
                );
            }
            rep.state = LoopState::Manual;
            rep.line(text!("Actions automatiques"), text!("aucune (OFF) : alertes seulement"));
            return (ov, rep);
        }

        // --- Insertion des barres par paliers.
        let alarm_trigger = s.act_on_game_alarm && temp_alarm;
        let trigger = p.core_temp.is_some_and(|t| t >= s.action_temp)
            || rate >= s.temp_rate_act
            || p.core_high_steam
            || p.core_imminent_fusion
            || alarm_trigger;
        if trigger {
            if let Some(ext) = p.rods_extraction
                && ctx.clock >= self.next_insert
            {
                let base = self.cap.map_or(ext, |c| c.min(ext));
                let cap = (base - s.insert_step).max(0.0);
                self.cap = Some(cap);
                self.next_insert = ctx.clock + s.insert_interval_s.max(1.0);
                ctx.alert(Level::Critical, Subsystem::Safety, text!("Sécurité : insertion des barres jusqu'à {cap:.0} % d'extraction"));
            }
        } else if p.core_temp.is_some_and(|t| t < s.action_temp - 5.0) && rate < s.temp_rate_act / 2.0 && !temp_alarm {
            self.cap = None;
        }
        ov.rods_max_extraction = self.cap;

        // --- Décharge du pressuriseur.
        if let Some(dev) = pz_dev {
            if dev >= s.relief_open_above {
                self.relief_open = true;
            } else if dev <= s.relief_close_below {
                self.relief_open = false;
            }
        }
        // Tant que le pilote ne l'a jamais ouverte, il ne touche pas à la vanne.
        self.relief_touched |= self.relief_open;
        if self.relief_touched {
            let state = p.valves.get(RELIEF_VALVE);
            let action = if self.relief_open { ValveAction::Open } else { ValveAction::close_then_release(state) };
            ctx.out.valve(Subsystem::Safety, RELIEF_VALVE, action, state, ctx.clock);
        }

        // --- SCRAM automatique (option, cochée par défaut). Envoyé une fois ; réarmé quand le cœur
        // est redescendu nettement sous le seuil (un SCRAM manqué serait renvoyé au passage suivant).
        if s.auto_scram && scram_needed && !self.scram_sent {
            ctx.out.press(Subsystem::Safety, SCRAM_BUTTON, ctx.clock);
            self.scram_sent = true;
        }
        if self.scram_sent {
            ctx.alert(Level::Critical, Subsystem::Safety, text!("SCRAM automatique envoyé par le pilote (seuil {:.0} °C)", s.scram_temp));
            if !p.core_imminent_fusion && p.core_temp.is_some_and(|t| t < s.alarm_temp - 10.0) {
                self.scram_sent = false;
            }
        } else if scram_needed && !s.auto_scram {
            ctx.alert(Level::Critical, Subsystem::Safety, text!("Seuil de SCRAM atteint, SCRAM automatique décoché : appuie sur le SCRAM toi-même"));
        }

        rep.state = LoopState::Active;
        rep.line(
            text!("Bridage des barres"),
            self.cap.map_or(text!("aucun"), |c| text!("extraction limitée à {c:.0} %")),
        );
        rep.line(text!("Vanne de décharge"), if self.relief_open { text!("ouverte par le pilote") } else { text!("fermée / laissée au jeu") });
        rep.line(
            text!("Alarmes du jeu"),
            if p.game_alarms.is_empty() {
                text!("aucune")
            } else if alarm_trigger {
                text!("{} (température : insertion des barres)", p.game_alarms.join(", "))
            } else {
                Text::raw(p.game_alarms.join(", "))
            },
        );
        let forced: Vec<Text> = (0..LOOPS).filter(|&i| ov.sg_pump_full[i]).map(|i| text!("GV {}", i + 1)).collect();
        rep.line(text!("Pompes GV forcées"), if forced.is_empty() { text!("aucune") } else { forced.joined(", ") });
        rep.line(
            text!("SCRAM automatique"),
            if s.auto_scram { text!("armé (à {:.0} °C ou fusion imminente)", s.scram_temp) } else { text!("désactivé") },
        );
        (ov, rep)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Alarmes de température de la V 2.2.26.230 du jeu (31/12/2026), dans ses sept langues : cœur
    /// (440, 522 et 550 °C) puis combustible (460 et 598 °C).
    #[test]
    fn les_alarmes_de_temperature_du_coeur_se_reconnaissent_dans_toutes_les_langues_du_jeu() {
        for alarm in [
            "CŒUR - CŒUR HAUTE TEMP",
            "CŒUR - CŒUR TEMP TRÈS HAUTE",
            "CŒUR - CŒUR TEMP CRITIQUE",
            "COMBUSTIBLE - CŒUR HAUTE TEMP",
            "COMBUSTIBLE - CŒUR TEMP CRITIQUE",
            "CORE - HIGH TEMP",
            "CORE - VERY HIGH TEMPERATURE",
            "CORE - CRITICAL TEMPERATURE",
            "FUEL - HIGH TEMP",
            "FUEL - CRITICAL TEMPERATURE",
            "NÚCLEO - ALTA TEMPERATURA",
            "NÚCLEO - MUY ALTA TEMPERATURA",
            "NÚCLEO - TEMPERATURA CRÍTICA",
            "COMBUSTIBLE - ALTA TEMPERATURA",
            "COMBUSTIBLE - TEMPERATURA CRÍTICA",
            "KERN - HOHE TEMP.",
            "KERN - SEHR HOHE TEMPERATUR",
            "KERN - KRITISCHE TEMPERATUR",
            "BRENNSTOFF - HOHE TEMP.",
            "BRENNSTOFF - KRITISCHE TEMPERATUR",
            "АКТИВНАЯ ЗОНА - ВЫСОКАЯ ТЕМП.",
            "АКТИВНАЯ ЗОНА - ОЧЕНЬ ВЫСОКАЯ ТЕМПЕРАТУРА",
            "АКТИВНАЯ ЗОНА - КРИТИЧЕСКАЯ ТЕМПЕРАТУРА",
            "ЯДЕРНОЕ ТОПЛИВО - ВЫСОКАЯ ТЕМП.",
            "ЯДЕРНОЕ ТОПЛИВО - КРИТИЧЕСКАЯ ТЕМПЕРАТУРА",
            "ЯДРО - ВИСОКА ТЕМП",
            "ЯДРО - ДУЖЕ ВИСОКА ТЕМПЕРАТУРА",
            "ЯДРО - КРИТИЧНА ТЕМПЕРАТУРА",
            "ПАЛИВО - ВИСОКА ТЕМП",
            "ПАЛИВО - КРИТИЧНА ТЕМПЕРАТУРА",
            "堆芯 - 温度高",
            "堆芯 - 温度过高",
            "堆芯 - 温度危急",
            "燃料 - 温度高",
            "燃料 - 温度危急",
        ] {
            assert!(is_core_temp_alarm(alarm), "{alarm}");
        }
    }

    #[test]
    fn les_alarmes_des_autres_equipements_ne_passent_pas_pour_le_coeur() {
        for alarm in [
            // Condenseur, dès 60 °C.
            "CONDENSEUR - CONDENSEUR HAUTE TEMP",
            "CONDENSER - HIGH TEMPERATURE CONDENSER",
            "CONDENSADOR - CONDENSADOR DE ALTA TEMPERATURA",
            "KONDENSATOR - KONDENSATOR HOHE TEMPERATUR",
            "КОНДЕНСАТОР - ВЫСОКАЯ ТЕМПЕРАТУРА В КОНДЕНСАТОРЕ",
            "КОНДЕНСАТОР - ВИСОКА ТЕМПЕРАТУРА КОНДЕНСАТОРА",
            "凝汽器 - 凝汽器温度高",
            // Générateurs de vapeur, dès 400 °C.
            "GÉNÉRATEUR DE VAPEUR - HAUTE TEMP GENVAP 1",
            "STEAM GENERATOR - HIGH TEMPERATURE",
            "GENERADOR DE VAPOR - ALTA TEMPERATURA",
            "DAMPFERZEUGER - HOHE TEMPERATUR",
            "ПАРОГЕНЕРАТОР - ВЫСОКАЯ ТЕМПЕРАТУРА",
            "ПАРОГЕНЕРАТОР - ВИСОКА ТЕМПЕРАТУРА",
            "蒸汽发生器 - 温度高",
            // Pressuriseur.
            "PRESSURISEUR - PRESSURISEUR HAUTE TEMP",
            "PRESSURIZER - PRESSURIZER HIGH TEMP",
            "PRESURIZADOR - PRESURIZADOR ALTA TEMPERATURA",
            "DRUCKHALTER - DRUCKHALTER HOHE TEMP.",
            "КОМПЕНСАТОР ДАВЛЕНИЯ - ВЫСОКАЯ ТЕМП. КОМПЕНСАТОРА ДАВЛЕНИЯ",
            "КОМПЕНСАТОР ТИСКУ - ВИСОКА ТЕМП КОМПЕНСАТОРА ТИСКУ",
            "稳压器 - 稳压器温度高",
            // Turbines.
            "GÉNÉRATEUR - HAUTE TEMP TURBINE<br>1",
            "GENERATOR - HOHE TEMPERATUR",
            "ГЕНЕРАТОР - ВЫСОКАЯ ТЕМПЕРАТУРА",
            "发电机 - 温度高",
            // Barres : les enfoncer les chauffe davantage.
            "BARRES DE CONTRÔLE - CŒUR TEMP TRÈS HAUTE",
            "BARRES DE CONTRÔLE - TEMP ÉLEVÉE MOUV BARRES RÉDUIT",
            "CONTROL RODS - REDUCED MOVEMENT DUE TO HIGH TEMP",
            "BARRAS DE CONTROL - MUY ALTA TEMPERATURA",
            "STEUERSTÄBE - SEHR HOHE TEMPERATUR",
            "РЕГУЛИРУЮЩИЕ СТЕРЖНИ - ОЧЕНЬ ВЫСОКАЯ ТЕМПЕРАТУРА",
            "КЕРУЮЧІ СТРИЖНІ - РУХ УПОВІЛЬНЕНО ЧЕРЕЗ ВИСОКУ ТЕМП",
            "控制棒 - 温度过高",
            // Pompes primaires.
            "LIQUIDE DE REFROIDISSEMENT - CŒUR TEMP CRITIQUE",
            "COOLANT - HIGH TEMP",
            "KÜHLMITTEL - KRITISCHE TEMPERATUR",
            // Cœur ou combustible, mais pas trop chauds.
            "BRENNSTOFF - TEMPERATURREGELUNG DEAKTIVIERT",
            "ЯДЕРНОЕ ТОПЛИВО - РЕГУЛИРОВАНИЕ ТЕМПЕРАТУРЫ ОТКЛЮЧЕНО",
            "CŒUR - CŒUR HAUTE PRESSION",
            "CŒUR - MARGE À LA SATURATION FAIBLE",
            "SUMINISTRO INTERNO - BAJO COMBUSTIBLE",
        ] {
            assert!(!is_core_temp_alarm(alarm), "{alarm}");
        }
    }
}
