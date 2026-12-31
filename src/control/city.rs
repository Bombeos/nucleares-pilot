//! La ville attend-elle du courant ?
//!
//! POWER_DEMAND_MW garde la demande habituelle même quand la ville n'attend rien : démarrage pas encore demandé, arrêt
//! accordé, ou coupure de son réseau. Le panneau du jeu, lui, reste alors vide. RES_DIVERT_SURPLUS_FROM_MW fait la
//! différence : en dérivation automatique des bancs de résistances, il vaut la demande quand la ville attend du courant, et
//! 0 sinon (code du jeu, TransformacionInternaDeEnergia ; six changements vus à l'heure exacte dans les journaux du 28 au
//! 31/12/2026).
//!
//! En dérivation réglée à la main, il vaut une part de la production, donc 0 à l'arrêt : il ne dit plus rien de la ville, et
//! la demande reste montrée. Ce réglage se reconnaît à un seuil différent de la demande, et la sauvegarde le donne.

use super::DriftWatch;
use super::plant::Plant;
use super::savegame::{SaveLink, SaveNote};

/// Puissance (MW) sous laquelle le jeu annonce « rien ».
const NOTHING_MW: f64 = 0.05;
/// La ville n'attend plus rien : à confirmer pendant ce temps (s), le temps qu'une partie se charge.
const CONFIRM_S: f64 = 2.0;
/// Seuil différent de la demande depuis ce temps (s) : dérivation réglée à la main. Le jeu met à jour l'un un peu
/// après l'autre.
const MANUAL_S: f64 = 10.0;
/// Saut de l'horloge du jeu (min) après lequel sa sauvegarde est cherchée à nouveau.
const RELOAD_MIN: f64 = 10.0;

/// Le seuil de dérivation des bancs suit la demande de la ville.
pub fn follows_demand(from: f64, demand: f64) -> bool {
    (from - demand).abs() <= 0.5_f64.max(0.01 * demand.abs())
}

#[derive(Debug, Default)]
pub struct CityWatch {
    idle: bool,
    /// Une première lecture a eu lieu : la suivante doit durer pour la contredire.
    known: bool,
    /// Dérivation réglée à la main.
    manual: bool,
    zero: DriftWatch,
    apart: DriftWatch,
    link: SaveLink,
    stamp: Option<f64>,
}

impl CityWatch {
    /// Vrai si la ville n'attend pas de courant, à coup sûr.
    pub fn update(&mut self, p: &Plant, clock: f64) -> bool {
        self.follow_save(p.time_stamp, &p.valves.saves);
        let finite = |mw: Option<f64>| mw.filter(|mw| mw.is_finite());
        let (Some(demand), Some(from)) = (finite(p.demand_mw), finite(p.resistors.divert_from_mw)) else { return self.idle };
        if from.abs() < NOTHING_MW {
            self.apart.reset();
            if self.zero.check(true, clock, CONFIRM_S) || !self.known {
                self.idle = !self.manual && demand > NOTHING_MW;
            }
        } else {
            self.zero.reset();
            self.idle = false;
            let follows = follows_demand(from, demand);
            self.manual = !follows && (self.apart.check(true, clock, MANUAL_S) || self.manual);
            if follows {
                self.apart.reset();
            }
        }
        self.known = true;
        self.idle
    }

    fn follow_save(&mut self, stamp: Option<f64>, saves: &[SaveNote]) {
        let Some(now) = stamp.filter(|s| s.is_finite()) else { return };
        if self.stamp.is_none_or(|last| now < last || now - last > RELOAD_MIN) {
            self.link.restart(now);
        }
        self.stamp = Some(now);
        if let Some(save) = self.link.find(saves, now) {
            self.manual = save.manual_divert;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::plant::ValvePanel;
    use super::super::savegame::tests::{at, note};
    use super::*;

    fn plant(demand: f64, from: f64) -> Plant {
        let mut p = Plant { demand_mw: Some(demand), ..Plant::default() };
        p.resistors.divert_from_mw = Some(from);
        p
    }

    #[test]
    fn la_demande_ne_compte_que_si_la_ville_attend_du_courant() {
        // Partie du 31/12 : 354 MW annoncés cœur froid, et rien demandé à la ville.
        let mut city = CityWatch::default();
        let mut p = plant(354.2, 0.0);
        assert!(city.update(&p, 0.0), "dès la première lecture");
        p.city_idle = true;
        assert_eq!((p.demand_mw, p.awaited_mw()), (Some(354.2), Some(0.0)));
        // Jour 18, 6 h : la ville prend le courant à l'heure dite, cœur à 112 °C et rien de couplé.
        assert!(!city.update(&plant(64.2, 64.2), 1.0));
        // Jour 24, 10 h : elle ne le prend plus. Un zéro d'un instant (partie qui se charge) ne compte pas.
        assert!(!city.update(&plant(137.2, 0.0), 2.0));
        assert!(!city.update(&plant(137.2, 137.2), 3.0));
        assert!(!city.update(&plant(137.2, 0.0), 4.0));
        assert!(city.update(&plant(137.2, 0.0), 6.0));
        // Valeur illisible : rien de nouveau.
        assert!(city.update(&Plant { demand_mw: Some(137.2), ..Plant::default() }, 7.0));
        // Aucune demande dans le jeu : rien à cacher.
        assert!(!CityWatch::default().update(&plant(0.0, 0.0), 0.0));
        assert!(!CityWatch::default().update(&Plant::default(), 0.0));
    }

    #[test]
    fn derivation_reglee_a_la_main_la_demande_reste_montree() {
        // 60 % vers les bancs : le seuil vaut 40 % de la production, et 0 une fois la centrale arrêtée.
        let mut city = CityWatch::default();
        for t in 0..=10 {
            assert!(!city.update(&plant(100.0, 48.0), f64::from(t)));
        }
        for t in 11..60 {
            assert!(!city.update(&plant(100.0, 0.0), f64::from(t)), "le zéro ne dit rien de la ville");
        }
        // Retour en automatique, seuil et demande qui changent l'un après l'autre à l'heure pile.
        assert!(!city.update(&plant(100.0, 100.0), 60.0));
        assert!(!city.update(&plant(60.0, 100.0), 61.0));
        assert!(!city.update(&plant(60.0, 60.0), 62.0));
        assert!(!city.update(&plant(60.0, 0.0), 63.0));
        assert!(city.update(&plant(60.0, 0.0), 65.0));
    }

    #[test]
    fn la_sauvegarde_dit_si_la_derivation_est_reglee_a_la_main() {
        let mut p = plant(100.0, 0.0);
        p.time_stamp = Some(at(7, 20, 8));
        let loaded = SaveNote { manual_divert: true, ..note(at(7, 20, 6), 10, None) };
        let panel = |saves: Vec<SaveNote>| Arc::new(ValvePanel { saves: saves.into(), ..ValvePanel::default() });
        p.valves = panel(vec![loaded.clone()]);
        let mut city = CityWatch::default();
        assert!(!city.update(&p, 0.0));
        // Sauvegarde suivante du jeu : dérivation automatique.
        p.time_stamp = Some(at(7, 21, 0));
        p.valves = panel(vec![loaded, note(at(7, 21, 0), 5, None)]);
        assert!(city.update(&p, 3.0));
    }
}
