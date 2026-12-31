//! Phase de conduite de la centrale, déduite des mesures comme le ferait un opérateur de REP.
//!
//! - **Arrêt** : barres enfoncées à fond (après un arrêt normal ou un SCRAM).
//! - **Démarrage** : barres en cours de retrait, cœur pas encore à sa température de
//!   fonctionnement (approche de la criticité, puis montée en température).
//! - **Puissance** : cœur à sa température de fonctionnement ; « stable » après un délai.
//! - **Baisse** : on vient de la puissance et le cœur est retombé bien sous la température qu'il devait avoir
//!   (mise à l'arrêt, ou forte baisse de charge). Une cible que le joueur monte n'en est pas une : voir
//!   [`super::core_target::CoreTarget::now`].
//!
//! La phase est calculée à chaque lecture, même quand tout est sur OFF : elle est affichée en haut
//! du tableau de bord et sert aux automatismes qui suivent une procédure par phases (le bore pour
//! l'instant). Positions des barres en % d'extraction (0 = enfoncées à fond).
//!
//! Pendant la maintenance de toute la centrale, elle reste à l'arrêt quoi que disent les barres ([`Upkeep`]) : le joueur
//! les sort pour les changer, combustible hors du cœur, et ce n'est pas un démarrage (partie du 31/12/2026).

use crate::lang::{Text, text};
use super::plant::Plant;
use super::settings::Settings;
use super::{DriftWatch, show};

/// Extraction (%) sous laquelle les barres sont considérées enfoncées à fond (insertion ≥ 99,5 %).
/// Avant : 5 %. Dans le jeu (2026-12-17), avec 700 ppm de bore, le cœur diverge dès 90 %
/// d'insertion : toute la régulation se joue dans les derniers %, il faut pouvoir y aller.
pub const SHUTDOWN_EXTRACTION: f64 = 0.5;

/// Plus petite vitesse (°C/s) qui ne s'affiche pas « 0.00 ».
const RATE_SHOWN: f64 = 0.005;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    /// Mesures illisibles.
    #[default]
    Unknown,
    Shutdown,
    Startup,
    Power,
    Lowering,
}

impl Phase {
    pub fn label(self) -> Text {
        match self {
            Phase::Unknown => text!("Inconnue"),
            Phase::Shutdown => text!("Arrêt"),
            Phase::Startup => text!("Démarrage"),
            Phase::Power => text!("Puissance"),
            Phase::Lowering => text!("Baisse / mise à l'arrêt"),
        }
    }
}

/// Maintenance de toute la centrale, cœur éteint : ce qu'elle affiche à la place de la phase mesurée.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Upkeep {
    /// Remise en service commencée.
    pub restoring: bool,
    pub detail: Text,
    /// `detail` est un geste attendu du joueur.
    pub asks: bool,
}

/// Ce que les automatismes et l'affichage savent de la phase en cours.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PhaseInfo {
    pub phase: Phase,
    /// Phase précédente (pour distinguer une préborication d'une reborication, par exemple).
    pub previous: Phase,
    /// En puissance depuis au moins le délai réglé.
    pub stable: bool,
    /// Le cœur chauffe plus vite que le seuil « chauffe » réglé.
    pub heating: bool,
    /// Temps passé dans la phase (s de jeu).
    pub elapsed_s: f64,
    /// Précision affichée sous le nom de la phase.
    pub detail: Text,
    /// Centrale en maintenance : arrêts, cuves vides et barres sorties sont voulus.
    pub upkeep: Option<Upkeep>,
}

#[derive(Debug, Default)]
pub struct PhaseTracker {
    phase: Phase,
    previous: Phase,
    entered: f64,
    stable: DriftWatch,
}

impl PhaseTracker {
    /// Suite d'un pilote qui était en puissance (ou en baisse) : barres qui rentrent, c'est une baisse.
    pub fn from_power() -> Self {
        Self { phase: Phase::Power, ..Self::default() }
    }

    /// `target` : température que le cœur doit avoir en ce moment ([`super::core_target`]).
    pub fn update(
        &mut self,
        plant: &Plant,
        settings: &Settings,
        target: f64,
        clock: f64,
        temp_rate: Option<f64>,
        upkeep: Option<Upkeep>,
    ) -> PhaseInfo {
        let ps = &settings.phase;
        let threshold = target - ps.power_margin;
        // Le jeu remet le cœur à la température de l'air en le réparant : ce saut n'est pas une chauffe.
        let heating = upkeep.is_none() && temp_rate.is_some_and(|r| r > ps.heating_rate);

        let next = match (plant.core_temp, plant.rods_extraction) {
            _ if upkeep.is_some() => Phase::Shutdown,
            (Some(temp), Some(ext)) => {
                let hot = if self.phase == Phase::Power { temp >= threshold - ps.power_hysteresis } else { temp >= threshold };
                if ext <= SHUTDOWN_EXTRACTION {
                    Phase::Shutdown
                } else if hot {
                    Phase::Power
                } else if matches!(self.phase, Phase::Power | Phase::Lowering) && ext < settings.boron.too_withdrawn {
                    // On vient de la puissance et les barres ne sont pas hautes : c'est une baisse, pas un démarrage.
                    Phase::Lowering
                } else {
                    Phase::Startup
                }
            }
            _ => Phase::Unknown,
        };
        if next != self.phase {
            self.previous = self.phase;
            self.phase = next;
            self.entered = clock;
            self.stable.reset();
        }
        let stable = self.stable.check(self.phase == Phase::Power, clock, ps.stable_delay_s);
        let elapsed = clock - self.entered;
        let rate = temp_rate.map_or(Text::default(), |r| text!(" ({r:+.2} °C/s)"));
        let detail = match self.phase {
            _ if upkeep.is_some() => upkeep.as_ref().map(|u| u.detail.clone()).unwrap_or_default(),
            Phase::Unknown => text!("température du cœur ou position des barres illisible"),
            Phase::Shutdown => text!("barres enfoncées à fond, cœur à {}", show(plant.core_temp, 0, "°C")),
            Phase::Startup if heating => text!("montée en température{rate}, puissance à {threshold:.0} °C"),
            Phase::Startup if plant.rods_extraction.is_some_and(|e| e > settings.boron.too_withdrawn) => {
                text!("barres hautes, le cœur ne chauffe pas encore{rate}")
            }
            Phase::Startup => text!("retrait des barres, cœur à {}{rate}", show(plant.core_temp, 0, "°C")),
            Phase::Power if stable => text!("stable"),
            Phase::Power => text!("stabilisation ({elapsed:.0} s sur {:.0} s)", ps.stable_delay_s),
            // Une baisse peut finir par une remontée : le texte suit la mesure.
            Phase::Lowering => match temp_rate {
                Some(r) if r >= RATE_SHOWN => text!("le cœur se réchauffe{rate}, puissance à {threshold:.0} °C"),
                Some(r) if r <= -RATE_SHOWN => text!("le cœur refroidit{rate}"),
                _ => text!("cœur à {}, puissance à {threshold:.0} °C", show(plant.core_temp, 0, "°C")),
            },
        };
        PhaseInfo { phase: self.phase, previous: self.previous, stable, heating, elapsed_s: elapsed, detail, upkeep }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plant(temp: f64, extraction: f64) -> Plant {
        Plant { core_temp: Some(temp), rods_extraction: Some(extraction), ..Plant::default() }
    }

    #[test]
    fn suit_les_phases_d_un_cycle_complet() {
        let settings = Settings::default(); // cœur visé 350 °C : puissance à partir de 330 °C
        let mut t = PhaseTracker::default();
        let at = |t: &mut PhaseTracker, clock: f64, temp: f64, ext: f64, rate: f64| {
            t.update(&plant(temp, ext), &settings, 350.0, clock, Some(rate), None)
        };
        assert_eq!(at(&mut t, 0.0, 20.0, 0.0, 0.0).phase, Phase::Shutdown);
        let info = at(&mut t, 1.0, 20.0, 90.0, 0.0);
        assert_eq!(info.phase, Phase::Startup);
        assert_eq!(info.previous, Phase::Shutdown);
        assert!(!info.heating);
        assert!(at(&mut t, 2.0, 150.0, 90.0, 0.3).heating);
        let info = at(&mut t, 3.0, 335.0, 70.0, 0.1);
        assert_eq!(info.phase, Phase::Power);
        assert!(!info.stable);
        assert!(at(&mut t, 70.0, 349.0, 65.0, 0.0).stable);
        // Petite baisse : on reste en puissance (hystérésis de 10 °C).
        assert_eq!(at(&mut t, 71.0, 325.0, 60.0, -0.2).phase, Phase::Power);
        // Le cœur refroidit, barres qui rentrent : baisse, pas démarrage.
        assert_eq!(at(&mut t, 72.0, 300.0, 40.0, -0.5).phase, Phase::Lowering);
        let info = at(&mut t, 80.0, 250.0, 0.0, -1.0);
        assert_eq!(info.phase, Phase::Shutdown);
        assert_eq!(info.previous, Phase::Lowering);
        // Mesure illisible.
        let info = t.update(&Plant::default(), &settings, 350.0, 81.0, None, None);
        assert_eq!(info.phase, Phase::Unknown);
    }

    #[test]
    fn barres_hautes_et_coeur_qui_refroidit_c_est_un_redemarrage() {
        // Xénon : à la puissance, les barres sortent à fond et le cœur refroidit quand même.
        let settings = Settings::default();
        let mut t = PhaseTracker::default();
        t.update(&plant(350.0, 70.0), &settings, 350.0, 0.0, Some(0.0), None);
        assert_eq!(t.update(&plant(300.0, 95.0), &settings, 350.0, 10.0, Some(-0.2), None).phase, Phase::Startup);
    }

    #[test]
    fn des_barres_sorties_pendant_la_maintenance_ne_sont_pas_un_demarrage() {
        // Partie du 31/12/2026 : barres neuves en haut, et le saut de 0 à 15 °C du cœur réparé pris pour une chauffe.
        let settings = Settings::default();
        let mut t = PhaseTracker::default();
        let upkeep = Upkeep { detail: text!("centrale en maintenance"), ..Upkeep::default() };
        let info = t.update(&plant(15.0, 100.0), &settings, 350.0, 0.0, Some(0.46), Some(upkeep.clone()));
        assert_eq!((info.phase, info.heating, info.detail.french()), (Phase::Shutdown, false, "centrale en maintenance"));
        assert_eq!(info.upkeep, Some(upkeep));
        // La maintenance finie, les mesures font de nouveau foi.
        let info = t.update(&plant(15.0, 100.0), &settings, 350.0, 1.0, Some(0.46), None);
        assert_eq!((info.phase, info.previous, info.upkeep), (Phase::Startup, Phase::Shutdown, None));
    }

    #[test]
    fn pendant_une_baisse_le_texte_suit_la_mesure() {
        let settings = Settings::default();
        let mut t = PhaseTracker::from_power();
        let mut at = |clock: f64, rate: Option<f64>| {
            let info = t.update(&plant(300.0, 40.0), &settings, 350.0, clock, rate, None);
            assert_eq!(info.phase, Phase::Lowering);
            info.detail.french().to_string()
        };
        assert_eq!(at(0.0, Some(-0.5)), "le cœur refroidit (-0.50 °C/s)");
        assert_eq!(at(1.0, Some(0.31)), "le cœur se réchauffe (+0.31 °C/s), puissance à 330 °C");
        assert_eq!(at(2.0, Some(0.001)), "cœur à 300 °C, puissance à 330 °C");
        assert_eq!(at(3.0, None), "cœur à 300 °C, puissance à 330 °C");
    }
}
