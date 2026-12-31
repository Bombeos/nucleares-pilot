//! Vitesses utiles de la pompe de circulation du condenseur, selon sa capacité.
//!
//! Lu dans le code du jeu et dans les journaux de l'auteur (17 au 31/12/2026) :
//! - à fond, la pompe donne de 60 000 L/min (classe A) à 270 000 (classe C améliorée à fond), mais la tuyauterie n'en
//!   passe que 60 000 : ce plafond est atteint à 67 % par une classe B, à 23 % par la plus grosse. Au-delà, elle
//!   s'use et consomme davantage sans rien refroidir de plus ;
//! - la procédure de démarrage du jeu demande 33 %, quelle que soit la pompe. Ensuite, le jeu ne surveille que la
//!   température et la pression du condenseur ;
//! - 33 % d'une classe A suffisent largement : condenseur entre 17 et 24 °C jusqu'à 351 MW, pour 45 °C permis. En
//!   production, une pompe plus forte tourne donc moins vite, pour ce même débit ; la température reste réglée par le
//!   PID, qui accélère s'il le faut.
//!
//! Les améliorations du refroidissement et de la condensation ne changent rien ici : à ce débit, le condenseur est
//! toujours loin de leurs limites.

use super::plant::Plant;
use super::settings::CondenserSettings;

/// Débit à fond d'une pompe d'origine, classe A (L/min) : celle pour laquelle les réglages sont faits.
pub const ORIGINAL_LPM: f64 = 60_000.0;
/// En production, le pilote ne descend pas sous cette vitesse (%), même avec la plus grosse pompe.
const SLOWEST: f64 = 10.0;

/// Vitesses entre lesquelles le pilote choisit (%), entières comme les ordres du jeu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    pub min: f64,
    pub max: f64,
}

/// Vitesse à demander pour `lpm` L/min (%), à une pompe `factor` fois plus forte que celle d'origine
/// ([`super::Factors::circulation`]). Une pompe abîmée tourne moins vite qu'on ne le lui demande.
fn speed_for(p: &Plant, factor: f64, lpm: f64) -> f64 {
    // (Un calcul qui tombe juste ne doit pas passer à l'entier suivant pour un arrondi.)
    (100.0 * lpm / (factor * ORIGINAL_LPM * p.circulation_health()) - 1e-6).ceil().min(100.0)
}

/// Vitesse au-delà de laquelle le débit n'augmente plus (%).
pub fn useful_speed(p: &Plant, factor: f64) -> f64 {
    speed_for(p, factor, p.circulation_pipe())
}

/// `producing` : le cœur est en puissance et le vide fait. Avant, la procédure du jeu veut la vitesse réglée.
pub fn range(p: &Plant, s: &CondenserSettings, factor: f64, producing: bool) -> Range {
    let (set, useful) = (s.circ_min_speed, useful_speed(p, factor));
    if !producing {
        return Range { min: set, max: useful.max(set) };
    }
    Range { min: speed_for(p, factor, set / 100.0 * ORIGINAL_LPM).max(SLOWEST).min(set).min(useful), max: useful }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::plant::{Values, parse_valve_panel};
    use std::sync::Arc;

    fn speeds(factor: f64, producing: bool) -> (f64, f64) {
        let plant = Plant::from_values(&Values::default(), &Arc::default(), true);
        let Range { min, max } = range(&plant, &CondenserSettings::default(), factor, producing);
        (min, max)
    }

    #[test]
    fn meme_debit_quelle_que_soit_la_pompe() {
        // Classes A, B et C, d'origine puis améliorées à fond.
        let seen = [1.0, 1.5, 1.5, 2.25, 3.0, 4.5].map(|factor| speeds(factor, true));
        assert_eq!(seen, [(33.0, 100.0), (22.0, 67.0), (22.0, 67.0), (15.0, 45.0), (11.0, 34.0), (10.0, 23.0)]);
    }

    #[test]
    fn au_demarrage_la_vitesse_de_la_procedure() {
        assert_eq!(speeds(1.0, false), (33.0, 100.0));
        assert_eq!(speeds(2.25, false), (33.0, 45.0));
        // Au-delà de 23 %, la plus grosse pompe ne donne rien de plus, mais la procédure du jeu demande 33 %.
        assert_eq!(speeds(4.5, false), (33.0, 33.0));
        let plant = Plant::from_values(&Values::default(), &Arc::default(), true);
        assert_eq!(useful_speed(&plant, 4.5), 23.0, "pour refroidir le cœur");
    }

    #[test]
    fn tuyauterie_et_etat_de_la_pompe_lus_dans_le_jeu() {
        let body = r#"{"valves":{},"pumps":{"BC_0_CONDENSADOR_CIRCULACION":{"ID":"PumpRef_1","Flow":[33.0,90000.0]}},
            "pipes":{"FTR_CONDENSADOR_INTERCAMBIO":[0.0,60000.0],"FTR_CONDENSADOR_EXTRAE_01":[0.0,45000.0],
            "FTR_CARGA_01":[0.0,400.0]}}"#;
        let panel = parse_valve_panel(body).unwrap();
        let plant = Plant::from_values(&Values::default(), &Arc::new(panel), true);
        assert_eq!((plant.circulation_capacity(), plant.circulation_pipe()), (Some(90_000.0), 45_000.0));
        assert_eq!(range(&plant, &CondenserSettings::default(), 1.5, true), Range { min: 22.0, max: 50.0 });
        assert_eq!((plant.circulation_flow(20.0), plant.circulation_flow(80.0)), (Some(18_000.0), Some(45_000.0)));
    }
}
