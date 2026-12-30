//! Passage de relais entre deux exemplaires du pilote : à une mise à jour, le nouveau programme reprend
//! les modes de l'ancien au lieu de repartir avec tout sur OFF.
//!
//! Rien n'est écrit sur le disque : le relais passe par la ligne de commande du programme relancé
//! (voir `update/relaunch.rs`). Un lancement normal repart donc toujours avec tout sur OFF.
//!
//! Chaque automatisme repart sans à-coup des valeurs du jeu, comme après une coupure de la liaison.
//! Cinq choses ne se voient pas dans ces valeurs et sont transmises :
//! - une mise à l'arrêt ou un refroidissement du cœur en cours (sinon le pilote remonterait en
//!   puissance, ou laisserait le cœur chaud) ;
//! - un démarrage ordonné alors que les barres sont encore enfoncées (sinon il serait oublié) ;
//! - le fait de venir de la puissance (sinon une baisse passerait pour un démarrage, et le bore diluerait) ;
//! - la température que le cœur devait avoir, s'il était en route vers une nouvelle cible (sinon le nouveau pilote le
//!   croirait retombé sous sa température de puissance, et déchargerait les turbines) ;
//! - une maintenance en cours, avec ce que le pilote devra remettre comme avant.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::lang::tr;
use super::maintenance::Job;
use super::{CoreOrder, CoreProgram, Mode, Modes, Phase, PilotReport, Settings, Subsystem};
use crate::telemetry::journal::{code, mode_name};

/// Ordre au cœur à reprendre, dans le relais.
const CORE_START: &str = "demarrage";
const CORE_STOP: &str = "arret";
/// Barres déjà en train de s'enfoncer : le nouveau pilote ne les ressort pas pour attendre un découplage.
const CORE_INSERT: &str = "insertion";

/// Des textes plutôt que les types du code : l'ancien et le nouveau programme n'ont pas la même
/// version, ce que le nouveau ne connaît pas est ignoré (l'élément reste sur OFF).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Handover {
    /// Éléments en AUTO ou en ESSAI : « barres » → « AUTO ».
    pub modes: BTreeMap<String, String>,
    pub core: Option<String>,
    pub from_power: bool,
    /// Température que le cœur devait avoir (°C, voir [`super::CoreTarget::now`]) ; absente du relais d'une version plus ancienne.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub core_due: Option<f64>,
    /// Maintenance en cours (voir [`super::maintenance::Job`]), ignorée si le nouveau programme ne la lit pas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maintenance: Option<serde_json::Value>,
    /// Ce qui n'est pas repris, à dire au joueur.
    pub notes: Vec<String>,
}

impl Handover {
    /// État à transmettre. `paused` : lectures suspendues par le joueur, le pilote ne conduit rien.
    pub fn capture(modes: Modes, report: Option<&PilotReport>, paused: bool) -> Self {
        let job = report.and_then(|r| r.maintenance.job.as_ref());
        let mut handover = Self { maintenance: job.and_then(|job| serde_json::to_value(job).ok()), ..Self::default() };
        if paused {
            if modes.any_active() {
                handover.notes.push(tr!("le pilote était en pause : tout est resté sur OFF").into());
            }
            return handover;
        }
        let key = report.map(|r| &r.key);
        for sub in Subsystem::ALL {
            let mode = modes.get(sub);
            if mode == Mode::Manual {
                continue;
            }
            // Une turbine déclenchée attend le réarmement du joueur : le nouveau pilote ne le saurait
            // pas et la relancerait.
            if sub == Subsystem::Turbine && key.is_some_and(|k| k.turbine_tripped) {
                handover.notes.push(tr!("turbines laissées sur OFF : une turbine est déclenchée, à toi de la réarmer").into());
                continue;
            }
            handover.modes.insert(code(sub).into(), mode_name(mode).into());
        }
        if let Some(key) = key {
            handover.from_power = matches!(key.phase.phase, Phase::Power | Phase::Lowering);
            handover.core_due = handover.from_power.then_some(key.core_temp_due);
            if modes.is_active(Subsystem::Rods) {
                handover.core = match key.core_program {
                    Some(CoreProgram::Stop) if key.core_waits_for_breaker => Some(CORE_STOP.into()),
                    Some(CoreProgram::Stop) => Some(CORE_INSERT.into()),
                    // Cœur arrêté et encore chaud : le même ordre reprend le refroidissement.
                    Some(CoreProgram::Cooldown) => Some(CORE_STOP.into()),
                    // Seulement barres enfoncées : au-delà, le pilote voit le démarrage lui-même, et un
                    // SCRAM pendant le relais ne doit pas être suivi d'un redémarrage.
                    Some(CoreProgram::Run) if key.phase.phase == Phase::Shutdown => Some(CORE_START.into()),
                    _ => None,
                };
            }
        }
        handover
    }

    pub fn maintenance_job(&self) -> Option<Job> {
        serde_json::from_value(self.maintenance.clone()?).ok()
    }

    /// Remet les modes et l'ordre au cœur dans les réglages du nouveau pilote.
    pub fn apply(&self, settings: &mut Settings) {
        for sub in Subsystem::ALL {
            let mode = [Mode::Trial, Mode::Auto]
                .into_iter()
                .find(|m| self.modes.get(code(sub)).is_some_and(|name| name == mode_name(*m)));
            settings.modes.set(sub, mode.unwrap_or_default());
        }
        match self.core.as_deref() {
            Some(CORE_START) => settings.rods.order(CoreOrder::Start),
            Some(CORE_STOP) => settings.rods.order(CoreOrder::Stop),
            Some(CORE_INSERT) => settings.rods.order(CoreOrder::Insert),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_auto() -> Settings {
        let mut settings = Settings::default();
        for sub in Subsystem::ALL {
            settings.modes.set(sub, Mode::Auto);
        }
        settings
    }

    fn report(program: CoreProgram, phase: Phase) -> PilotReport {
        let mut report = PilotReport::default();
        report.key.core_program = Some(program);
        report.key.phase.phase = phase;
        report
    }

    /// Un SCRAM pendant le relais n'est pas suivi d'un redémarrage : seul un démarrage ordonné barres
    /// encore enfoncées est repris.
    #[test]
    fn ordre_de_demarrage_repris_seulement_barres_enfoncees() {
        let modes = all_auto().modes;
        let core = |program, phase| Handover::capture(modes, Some(&report(program, phase)), false).core;
        assert_eq!(core(CoreProgram::Run, Phase::Power), None);
        assert_eq!(core(CoreProgram::Run, Phase::Startup), None);
        assert_eq!(core(CoreProgram::Run, Phase::Shutdown).as_deref(), Some(CORE_START));
        assert_eq!(core(CoreProgram::Shutdown, Phase::Shutdown), None);
    }

    #[test]
    fn turbine_declenchee_et_pause_ne_sont_pas_reprises() {
        let modes = all_auto().modes;
        let mut tripped = report(CoreProgram::Run, Phase::Power);
        tripped.key.turbine_tripped = true;
        let mut settings = Settings::default();
        let handover = Handover::capture(modes, Some(&tripped), false);
        handover.apply(&mut settings);
        assert_eq!(settings.modes.get(Subsystem::Turbine), Mode::Manual);
        assert_eq!(settings.modes.get(Subsystem::Rods), Mode::Auto);
        assert_eq!(handover.notes.len(), 1);

        let handover = Handover::capture(modes, Some(&tripped), true);
        assert!(handover.modes.is_empty() && handover.notes.len() == 1);
    }

    #[test]
    fn ce_que_le_nouveau_pilote_ne_connait_pas_reste_sur_off() {
        let handover: Handover =
            serde_json::from_str(r#"{"modes":{"barres":"AUTO","gv":"TURBO","grue":"AUTO"},"core":"danser","demain":1}"#).unwrap();
        let mut settings = Settings::default();
        handover.apply(&mut settings);
        assert_eq!(settings.modes.get(Subsystem::Rods), Mode::Auto);
        assert_eq!(settings.modes.get(Subsystem::SteamGen), Mode::Manual);
        assert_eq!(settings.rods.request.order, None);
    }
}
