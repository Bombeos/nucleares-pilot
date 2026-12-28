//! Capacité nominale des équipements, lue dans l'inventaire du jeu (INVENTORY_HTML).
//!
//! L'inventaire donne la fiche de chaque équipement posé dans la centrale, améliorations comprises :
//! `TRANSFORMATEUR | 1/1 | Transformateur de classe Classe A | Emplacement : 1 | Puissance nominale : 150000 kW | …`
//! C'est le seul endroit de l'API qui dise la capacité des transformateurs. Les fiches sont dans la
//! langue du jeu (7 langues) : l'équipement se reconnaît au nom qui ouvre la ligne, et les nombres à
//! leur unité (kW, ou MW pour les alternateurs).
//!
//! Un équipement détruit ou en maintenance a un champ de plus à la fin de sa fiche : il ne compte pas.
//! La fiche ne dit pas si le levier d'un transformateur est baissé ni s'il est en construction.

use super::plant::{BANKS, LOOPS};

/// Emplacements de transformateur de la centrale.
pub const TRANSFORMERS: usize = 3;

/// Nom des transformateurs, dans les langues du jeu (en majuscules, début du mot).
const TRANSFORMER_NAMES: [&str; 3] = ["TRANSFO", "ТРАНСФОРМАТОР", "变压器"];
/// Nom des bancs de résistances.
const BANK_NAMES: [&str; 5] = ["RESIST", "RÉSIST", "WIDERSTAND", "РЕЗИСТОР", "电阻器"];

/// Le texte (dans une des langues du jeu) parle-t-il d'un transformateur ?
pub fn names_transformer(text: &str) -> bool {
    let text = text.to_uppercase();
    TRANSFORMER_NAMES.iter().any(|name| text.contains(name))
}

/// Un équipement posé : sa capacité nominale (MW), améliorations comprises, et s'il peut servir.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Unit {
    pub mw: f64,
    /// Ni détruit, ni en maintenance.
    pub usable: bool,
}

/// Ce que l'inventaire dit des équipements électriques, par emplacement.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inventory {
    pub transformers: [Option<Unit>; TRANSFORMERS],
    pub banks: [Option<Unit>; BANKS],
    /// Alternateur de chaque circuit (le jeu les annonce tous, même sans turbine posée).
    pub alternators_mw: [Option<f64>; LOOPS],
}

impl Inventory {
    /// `None` si aucun de ces équipements n'est reconnu : réponse d'une autre forme.
    pub fn parse(html: &str) -> Option<Self> {
        let mut out = Self::default();
        for line in html.split("<br>") {
            let line = strip_tags(line);
            let fields: Vec<&str> = line.split('|').map(str::trim).collect();
            let Some((name, sheet)) = fields.split_first() else { continue };
            // « 1/1 » : numéro de la fiche parmi celles du même équipement.
            let Some((_, sheet)) = sheet.split_first() else { continue };
            if let Some((at, kw)) = find_power(sheet, &["kW", "кВт"]) {
                // Après la puissance, l'entretien ; un champ de plus : détruit ou en maintenance.
                let unit = Unit { mw: kw / 1000.0, usable: sheet.len() <= at + 2 };
                let Some(slot) = sheet[..at].iter().rev().find_map(|field| last_integer(field)) else { continue };
                if names_transformer(name) {
                    put(&mut out.transformers, slot, unit);
                } else if BANK_NAMES.iter().any(|bank| name.to_uppercase().contains(bank)) {
                    put(&mut out.banks, slot, unit);
                }
            } else if let Some((at, mw)) = find_power(sheet, &["MW", "МВт"]) {
                // « GÉNÉRATEUR 3 [C] » : seule fiche en MW.
                if let Some(slot) = sheet[..at].iter().rev().find_map(|field| last_integer(field)) {
                    put(&mut out.alternators_mw, slot, mw);
                }
            }
        }
        (out != Self::default()).then_some(out)
    }
}

/// Range un équipement à son emplacement (numéroté à partir de 1).
fn put<T, const N: usize>(slots: &mut [Option<T>; N], slot: usize, value: T) {
    if let Some(place) = slot.checked_sub(1).and_then(|i| slots.get_mut(i)) {
        *place = Some(value);
    }
}

/// Premier champ qui finit par un nombre positif suivi d'une de ces unités : sa place, et le nombre.
fn find_power(fields: &[&str], units: &[&str]) -> Option<(usize, f64)> {
    fields.iter().enumerate().find_map(|(i, field)| {
        let number = units.iter().find_map(|unit| field.strip_suffix(unit))?.trim_end();
        let start = number.rfind(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).map_or(0, |at| {
            at + number[at..].chars().next().map_or(1, char::len_utf8)
        });
        let value: f64 = number[start..].replace(',', ".").parse().ok()?;
        (value.is_finite() && value > 0.0).then_some((i, value))
    })
}

/// Dernier nombre entier d'un champ : « Emplacement : 1 » → 1, « GÉNÉRATEUR 3 [C] » → 3.
fn last_integer(field: &str) -> Option<usize> {
    field.split(|c: char| !c.is_ascii_digit()).rfind(|digits| !digits.is_empty())?.parse().ok()
}

fn strip_tags(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut inside = false;
    for c in line.chars() {
        match c {
            '<' => inside = true,
            '>' if inside => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn unit(mw: f64) -> Option<Unit> {
        Some(Unit { mw, usable: true })
    }

    /// Réponse du jeu de l'auteur (28/12/2026) : un transformateur et un banc de classe A.
    #[test]
    fn l_inventaire_du_jeu_se_lit() {
        let html = "<p style=\"font-family:consolas\">BANC DE RÉSISTANCES | 1/1 | Classe: Classe A | Emplacement: 1 | Capacité: 90000 kW | Maintenance: <b>tous les 5 jours d'utilisation</b>.<br>\n\
            BARRE DE COMMANDE | quantity: 16<br>\n\
            GÉNÉRATEUR | 1/3 | GÉNÉRATEUR 1 [A] | Puissance nominale : 400 MW | Vitesse nominale : 3060 tr/min | Niveau de protection : 101%<br>\n\
            GÉNÉRATEUR | 3/3 | GÉNÉRATEUR 3 [C] | Puissance nominale : 440 MW | Vitesse nominale : 3060 tr/min | Niveau de protection : 101%<br>\n\
            GÉNÉRATEUR DE VAPEUR | 1/1 | Type : Classe A | CIRCUIT : L2C | Capacité : 60000 L | Pression max : 140 bar<br>\n\
            GROUPE ÉLECTROGÈNE DE SECOURS | 1/1 | Type : Classe A | ID : 1 | Puissance : 240 kW | Consommation : 1 L/min | Délai de démarrage : 8 min<br>\n\
            POMPE DE CIRCULATION | 1/3 | Type: POMPE DE CIRCULATION | Classe: Classe A | BOUCLE: C2 | Emplacement: CIRCUIT SECONDAIRE | Débit: 60 L/min (selon le circuit) | Consommation: 50 kW | Maintenance: <b>tous les 5 jours d'utilisation</b>.<br>\n\
            Résistance de remplacement | quantity: 6<br>\n\
            TRANSFORMATEUR | 1/1 | Transformateur de classe Classe A | Emplacement : 1 | Puissance nominale : 150000 kW | Maintenance : <b>tous les 5 jours d'utilisation</b>.<br></p>";
        let inventory = Inventory::parse(html).expect("inventaire lu");
        assert_eq!(inventory.transformers, [unit(150.0), None, None]);
        assert_eq!(inventory.banks, [unit(90.0), None, None, None]);
        assert_eq!(inventory.alternators_mw, [Some(400.0), None, Some(440.0)]);
    }

    /// Fiche du 2e transformateur (classe B, une amélioration) dans les 7 langues du jeu.
    #[test]
    fn un_transformateur_se_reconnait_dans_toutes_les_langues_du_jeu() {
        for line in [
            "电力变压器 | 1/1 | B级 类变压器，位于插槽 2 | 额定容量：275000 kW | 维护：每使用<b>5天</b>。",
            "Transformer | 1/1 | Class Class B Transformer in Slot: 2 | Rated Capacity: 275000 kW | Maintenance: <b>every 5 days</b> of use.",
            "Transformador | 1/1 | Transformador clase Clase B | Ubicación: 2 | Potencia nominal: 275000 kW | Mantenimiento: <b>cada 5 días</b> de uso.",
            "TRANSFORMATEUR | 1/1 | Transformateur de classe Classe B | Emplacement : 2 | Puissance nominale : 275000 kW | Maintenance : <b>tous les 5 jours d'utilisation</b>.",
            "LEISTUNGSTRANSFORMATOR | 1/1 | Transformator der Klasse Klasse B | Einbauort: 2 | Nennleistung: 275000 kW | Wartung: <b>alle 5 Betriebstage</b>.",
            "СИЛОВОЙ ТРАНСФОРМАТОР | 1/1 | Класс: Класс B | Слот: 2 | Мощность: 275000 кВт | Техобслуживание: <b>каждые 5 дн.</b> использования.",
            "СИЛОВИЙ ТРАНСФОРМАТОР | 1/1 | Клас: Клас B | Слот: 2 | Потужність: 275000 кВт | Обслуговування: <b>кожні 5 днів</b> використання.",
        ] {
            let inventory = Inventory::parse(line).unwrap_or_else(|| panic!("pas lu : {line}"));
            assert_eq!(inventory.transformers, [None, unit(275.0), None], "{line}");
            assert_eq!(inventory.banks, [None; BANKS], "{line}");
        }
    }

    #[test]
    fn un_transformateur_detruit_ou_en_maintenance_ne_compte_pas() {
        let line = "Transformer | 1/1 | Class Class A Transformer in Slot: 1 | Rated Capacity: 150000 kW | \
                    Maintenance: <b>every 5 days</b> of use. | <b>Status: Destroyed</b>";
        let unit = Inventory::parse(line).unwrap().transformers[0].expect("fiche lue");
        assert!(!unit.usable && unit.mw == 150.0, "{unit:?}");
    }

    #[test]
    fn une_reponse_d_une_autre_forme_n_est_pas_lue() {
        for text in ["", "NOT FOUND", "TRANSFORMATEUR", "TRANSFORMATEUR | 1/1 | kW", "TRANSFORMATEUR | 1/1 | Emplacement : 9 | 150000 kW"] {
            assert_eq!(Inventory::parse(text), None, "{text}");
        }
    }

    #[test]
    fn l_inventaire_du_faux_jeu_se_lit() {
        let sim = crate::sim::Sim::new();
        let inventory = Inventory::parse(&sim.inventory()).expect("inventaire lu");
        assert_eq!(inventory.transformers, [unit(350.0); TRANSFORMERS]);
        assert!(inventory.banks.iter().all(Option::is_some));
        assert!(inventory.alternators_mw.iter().all(Option::is_some));
    }
}
