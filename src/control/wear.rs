//! Usure et intégrité des composants, lues dans le rapport d'entretien du jeu (MAINTENANCE_REPORT_HTML).
//!
//! Le rapport est un texte mis en page, dans la langue du jeu : rien ne s'y repère par son nom. Ses
//! grandes parties (titre en jaune) sont toujours les mêmes et dans le même ordre, et chaque ligne donne
//! l'intégrité puis l'usure en %. Un composant absent est noté « ---% ».

use super::plant::{BANKS, LOOPS};

/// Titre d'une partie du rapport.
const SECTION: &str = "<b><span style=\"color: yellow;\">";
/// Parties du rapport : s'il y en a plus ou moins, le jeu a changé et rien n'est lu.
const SECTIONS: usize = 24;
/// Usure (%) à partir de laquelle le jeu propose l'entretien d'un composant.
pub const SERVICEABLE_WEAR: f64 = 10.0;

/// Intégrité et usure d'un composant (%) ; `None` : le rapport ne les donne pas.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Wear {
    pub integrity: Option<f64>,
    pub wear: Option<f64>,
}

impl Wear {
    /// Le composant existe dans la centrale.
    pub fn present(&self) -> bool {
        self.integrity.is_some()
    }

    fn read(row: Option<&Vec<Option<f64>>>) -> Self {
        let at = |i: usize| row.and_then(|r| r.get(i)).copied().flatten();
        Self { integrity: at(0), wear: at(1) }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WearReport {
    pub core: Wear,
    pub rods: Wear,
    pub primary_pumps: [Wear; LOOPS],
    pub secondary_pumps: [Wear; LOOPS],
    pub circulation_pump: Wear,
    pub makeup_pump: Wear,
    pub pressurizer: Wear,
    pub steam_gens: [Wear; LOOPS],
    pub condenser: Wear,
    pub turbines: [Wear; LOOPS],
    pub alternators: [Wear; LOOPS],
    pub diesels: [Wear; 2],
    pub heaters: Wear,
    pub transformers: [Wear; 3],
    pub filter_pump: Wear,
    pub dosing_pump: Wear,
    pub banks: [Wear; BANKS],
    pub ejector: Wear,
    pub vacuum_pump: Wear,
}

impl WearReport {
    pub fn parse(html: &str) -> Option<Self> {
        let sections: Vec<Vec<Vec<Option<f64>>>> = html.split(SECTION).skip(1).map(rows).collect();
        if sections.len() != SECTIONS {
            return None;
        }
        let row = |section: usize, i: usize| Wear::read(sections[section].get(i));
        // Le cœur a une ligne par mesure : l'intégrité, puis l'usure.
        let single = |i: usize| sections[0].get(i).and_then(|r| r.first()).copied().flatten();
        Some(Self {
            core: Wear { integrity: single(0), wear: single(1) },
            rods: row(1, 0),
            primary_pumps: std::array::from_fn(|i| row(3, i)),
            secondary_pumps: std::array::from_fn(|i| row(3, LOOPS + i)),
            circulation_pump: row(3, 2 * LOOPS),
            makeup_pump: row(4, 1),
            pressurizer: row(5, 0),
            steam_gens: std::array::from_fn(|i| row(6, i)),
            condenser: row(7, 0),
            turbines: std::array::from_fn(|i| row(8, i)),
            alternators: std::array::from_fn(|i| row(9, i)),
            diesels: std::array::from_fn(|i| row(10, i)),
            heaters: row(12, 0),
            transformers: std::array::from_fn(|i| row(13, i)),
            filter_pump: row(14, 0),
            dosing_pump: row(20, 0),
            banks: std::array::from_fn(|i| row(21, i)),
            ejector: row(22, 0),
            vacuum_pump: row(23, 0),
        })
    }
}

/// Les pourcentages de chaque ligne d'une partie ; une ligne sans pourcentage est sautée.
fn rows(section: &str) -> Vec<Vec<Option<f64>>> {
    section.split("<br>").map(percents).filter(|row| !row.is_empty()).collect()
}

/// « Usure : 25,98% » → 25,98 ; « ---% » → `None`.
fn percents(line: &str) -> Vec<Option<f64>> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find('%') {
        let before = rest[..at].trim_end();
        let start = before.rfind(|c: char| !(c.is_ascii_digit() || c == ',' || c == '.')).map_or(0, |i| {
            i + before[i..].chars().next().map_or(1, char::len_utf8)
        });
        out.push(before[start..].replace(',', ".").parse::<f64>().ok().filter(|x| x.is_finite()));
        rest = &rest[at + 1..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_pourcentages_d_une_ligne() {
        assert_eq!(percents("Boucle 3 : Intégrité : 100% | Usure : 25,98%    | "), [Some(100.0), Some(25.98)]);
        assert_eq!(percents("Unité 1 : intégrité : 100 %"), [Some(100.0)]);
        assert_eq!(percents("Boucle 1: Intégrité: ---%  | Usure: ---%"), [None, None]);
        assert_eq!(percents("Usure : 021%"), [Some(21.0)]);
        assert!(percents("Événements : Surcharge").is_empty());
    }

    #[test]
    fn le_rapport_du_faux_jeu_se_lit() {
        let sim = crate::sim::Sim::new();
        let report = WearReport::parse(&sim.maintenance_report()).expect("rapport lu");
        assert_eq!(report.core, Wear { integrity: Some(100.0), wear: Some(sim.wear[0]) });
        assert!(report.turbines.iter().chain(&report.steam_gens).all(Wear::present));
        assert_eq!(report.vacuum_pump.wear, Some(sim.wear[2]));
        assert!(!report.diesels[1].present());
    }

    /// Une partie de plus ou de moins : le jeu a changé, mieux vaut ne rien lire que se tromper de composant.
    #[test]
    fn un_rapport_d_une_autre_forme_n_est_pas_lu() {
        let html = crate::sim::Sim::new().maintenance_report();
        assert_eq!(WearReport::parse(html.split_once("</b>").unwrap().1), None);
        assert_eq!(WearReport::parse(""), None);
    }
}
