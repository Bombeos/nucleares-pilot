//! Mesures chiffrées de chaque élément, pour les jauges de l'écran (lecture seule : rien ici ne
//! commande la centrale). Les cartes gardent en plus leurs lignes de texte détaillées
//! ([`super::SubsystemReport`]).

use super::components::Factors;
use super::plant::{LOOPS, Plant};
use super::pump_speed;
use super::settings::Settings;

/// Un circuit secondaire : générateur de vapeur, turbine et alternateur.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LoopGauge {
    /// Pompe secondaire et GV présents.
    pub installed: bool,
    pub in_service: bool,
    /// Niveau d'eau du GV (% de sa capacité).
    pub sg_level: Option<f64>,
    pub sg_pressure: Option<f64>,
    /// Vitesse de la pompe secondaire (%).
    pub pump_speed: Option<f64>,
    pub turbine_installed: bool,
    pub coupled: bool,
    /// Puissance envoyée au réseau (MW), 0 si l'alternateur est découplé.
    pub grid_mw: Option<f64>,
    pub rpm: Option<f64>,
    /// Couple de la turbine (% de son maximum).
    pub torque: Option<f64>,
}

/// Une pompe primaire.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PumpGauge {
    pub installed: bool,
    pub running: bool,
    /// À 0 % demandé : allumée ou non, le jeu la dit arrêtée.
    pub parked: bool,
    pub speed: Option<f64>,
    /// Vitesse la plus basse que le pilote lui donne en production (%).
    pub slowest: f64,
    /// Celle sous laquelle il ne descend pas quand le profil garde la vitesse réglée par le joueur (%).
    pub usual: f64,
    /// Vitesse visée hors production (%).
    pub resting: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Gauges {
    pub loops: [LoopGauge; LOOPS],
    pub primary: [PumpGauge; LOOPS],
    pub condenser_temp: Option<f64>,
    /// Niveau d'eau du condenseur (%).
    pub condenser_level: Option<f64>,
    /// Vitesse de la pompe de circulation du condenseur (%).
    pub circulation: Option<f64>,
    /// Remplissage du réservoir de rétention (%).
    pub retention: Option<f64>,
    pub pressurizer_level: Option<f64>,
    /// Pression du cœur (bar).
    pub core_pressure: Option<f64>,
    /// Intégrité du cœur (%).
    pub core_integrity: Option<f64>,
    /// Puissance installée annoncée par le jeu (MW).
    pub max_output_mw: Option<f64>,
}

impl Gauges {
    pub fn read(plant: &Plant, settings: &Settings, factors: &Factors) -> Self {
        let c = &plant.condenser;
        let retention_capacity = plant.retention_capacity(settings.condenser.retention_capacity);
        Self {
            loops: std::array::from_fn(|i| {
                let l = &plant.loops[i];
                LoopGauge {
                    installed: l.installed,
                    in_service: l.in_service,
                    sg_level: plant.sg_level(i, settings.steam_gen.capacity),
                    sg_pressure: l.sg_pressure,
                    pump_speed: l.pump_speed,
                    turbine_installed: l.turbine_installed,
                    coupled: l.coupled,
                    grid_mw: l.generator_kw.map(|_| l.grid_kw() / 1000.0),
                    rpm: l.rpm,
                    torque: l.torque,
                }
            }),
            primary: std::array::from_fn(|i| {
                let p = &plant.primary[i];
                PumpGauge {
                    installed: p.installed,
                    running: p.running(),
                    parked: p.parked(),
                    speed: p.speed,
                    slowest: pump_speed::range(i, plant, &settings.primary).0,
                    usual: pump_speed::usual(i, plant, settings, factors),
                    resting: pump_speed::resting(i, plant, settings, factors),
                }
            }),
            condenser_temp: c.temperature,
            condenser_level: plant.condenser_level(settings.condenser.capacity),
            circulation: c.circ_speed,
            retention: c.retention_volume.filter(|_| retention_capacity > 0.0).map(|v| v / retention_capacity * 100.0),
            pressurizer_level: plant.pressurizer_level,
            core_pressure: plant.core_pressure,
            core_integrity: plant.core_integrity,
            max_output_mw: plant.max_output_mw,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::Sim;

    #[test]
    fn jauges_lues_dans_le_faux_jeu() {
        let sim = Sim::new();
        let settings = Settings::default();
        let plant = Plant::from_values(&sim.values(), &std::sync::Arc::new(sim.panel()), settings.commands.rods_100_is_inserted);
        let g = Gauges::read(&plant, &settings, &Factors::default());
        for l in &g.loops {
            assert!(l.installed && l.turbine_installed);
            assert!(l.sg_level.is_some_and(|v| (0.0..=100.0).contains(&v)), "{:?}", l.sg_level);
        }
        // La somme des alternateurs est la puissance affichée en haut de l'écran.
        let total: f64 = g.loops.iter().filter_map(|l| l.grid_mw).sum();
        assert!((total - plant.power_mw().unwrap_or(-1.0)).abs() < 1e-6);
        assert!(g.condenser_level.is_some() && g.retention.is_some_and(|r| (0.0..=100.0).contains(&r)));
        assert_eq!(Gauges::read(&Plant::default(), &settings, &Factors::default()).retention, None);
    }
}
