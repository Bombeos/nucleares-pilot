//! Cellules de combustible du cœur et leurs barres.
//!
//! Le cœur a 9 emplacements (CORE_BAY_1 à 9). Chacun peut recevoir une cellule de combustible et son
//! propre banc de 8 barres (ROD_BANK_POS_0 à 8 : le banc 0 est celui de la cellule 1). Dans le jeu
//! (code lu le 2026-12-28, en lecture seule), à chaque cycle de fission :
//!
//! ```text
//! une cellule descendue émet   100 particules × combustible restant
//! son banc en absorbe          a × insertion (a ≈ 1,037 par %, un peu moins quand les barres s'usent)
//! CORE_FACTOR = h × (chimie × somme de ce qui passe − ce que les barres pouvaient encore absorber / 0,971)
//! ```
//!
//! Le dernier terme : les barres qui n'ont pas servi pour leur cellule absorbent encore la chaleur des
//! autres, y compris un banc installé dans un emplacement vide. Il s'ensuit que :
//!
//! - avec N cellules pareilles, le cœur s'allume à la même position, mais chaque % de barres change la
//!   chaleur N fois plus ;
//! - une cellule usée s'allume barres plus sorties ;
//! - une cellule descendue dans un emplacement sans barres chauffe à fond, sans que rien ne la freine
//!   sauf le bore (et ce que les autres barres ont de reste) : même un SCRAM ne l'arrête pas.
//!
//! [`Curve`] est cette loi ; [`super::core_model`] en apprend les deux nombres, `a` et `h`.
//!
//! RODS_ALL_POS_ORDERED ne bouge que les bancs activés par le joueur sur le panneau des barres, et l'API
//! ne dit pas lesquels le sont. [`BankTracker`] le déduit : un banc dont la position demandée
//! (ROD_BANK_POS_x_ORDERED) ne change pas quand celle des autres change ne suit pas.

use super::plant::{FUEL_BAYS, Plant};
use super::phase::SHUTDOWN_EXTRACTION;

/// Particules qu'une cellule pleine émet par cycle de fission.
pub const FULL_CELL: f64 = 100.0;
/// Part des particules que le modérateur laisse passer avant le second passage dans les barres.
const MODERATION: f64 = 0.971;
/// Deux positions demandées à moins de cet écart (%) viennent du même ordre.
const SAME_ORDER: f64 = 0.15;
/// Un banc à moins de cet écart (%) de la position des autres les a rejoints.
const JOINED: f64 = 1.0;
/// Un banc à plus de [`JOINED`] % de sa position demandée, et immobile depuis ce temps (s de jeu), est
/// bloqué (barres déformées, moteur sans courant…).
const STUCK_S: f64 = 10.0;

/// Le banc de barres d'une cellule.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RodBank {
    /// Le jeu donne la position de ce banc (vide s'il n'a pas de barres). Faux avec une version du jeu
    /// qui ne l'a pas : rien n'en est alors déduit.
    pub known: bool,
    /// Positions actuelle et demandée, en % d'extraction ; `None` sans barres.
    pub position: Option<f64>,
    pub ordered: Option<f64>,
    /// Il suit les ordres donnés à toutes les barres (voir [`BankTracker`]).
    pub follows: bool,
}

impl RodBank {
    /// Le jeu dit qu'il n'y a pas de barres dans cet emplacement.
    pub fn missing(&self) -> bool {
        self.known && self.position.is_none()
    }
}

/// Une cellule, pour l'écran.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CellGauge {
    /// Il y a du combustible dans cet emplacement, descendu ou non.
    pub loaded: bool,
    /// Elle est dans le cœur et réagit avec les autres.
    pub active: bool,
    /// Remontée hors du cœur.
    pub raised: bool,
    /// Combustible restant (%) et température (°C), connus seulement en service.
    pub fuel: Option<f64>,
    pub temperature: Option<f64>,
    pub bank: RodBank,
}

impl Plant {
    /// La cellule `i` (0 à 8) est dans le cœur : le jeu ne donne son combustible que dans ce cas.
    pub fn cell_active(&self, i: usize) -> bool {
        self.service.bays[i].fuel.is_some_and(|f| f > 0.0)
    }

    /// Le jeu donne le combustible de chaque cellule.
    pub fn cells_known(&self) -> bool {
        self.service.bays.iter().any(|b| b.fuel.is_some())
    }

    /// Cellules dans le cœur (0 à 8).
    pub fn active_cells(&self) -> impl Iterator<Item = usize> + '_ {
        (0..FUEL_BAYS).filter(|&i| self.cell_active(i))
    }

    /// Une cellule descendue ou en service dans l'emplacement `i`, alors que le jeu n'y voit pas de barres.
    pub fn cell_without_rods(&self, i: usize) -> bool {
        self.rod_banks[i].missing() && (self.service.bays[i].lowered() || self.cell_active(i))
    }

    pub fn cell_gauges(&self) -> [CellGauge; FUEL_BAYS] {
        std::array::from_fn(|i| {
            let bay = &self.service.bays[i];
            let active = self.cell_active(i);
            CellGauge {
                loaded: active || bay.lowered() || bay.raised(),
                active,
                raised: bay.raised(),
                fuel: bay.fuel.filter(|_| active),
                temperature: bay.temperature.filter(|_| active),
                bank: self.rod_banks[i],
            }
        })
    }
}

/// Numéros affichés par le jeu (1 à 9) : « 2 », « 2, 4 ».
pub fn numbers(cells: impl IntoIterator<Item = usize>) -> String {
    cells.into_iter().map(|i| (i + 1).to_string()).collect::<Vec<_>>().join(", ")
}

/// Ce que les barres d'un emplacement deviennent quand le pilote déplace les barres.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Rods {
    None,
    /// Elles vont où le pilote les envoie.
    Follow,
    /// Elles restent à cette insertion (%).
    Fixed(f64),
}

/// Les cellules et les barres présentes : ce dont dépend la chaleur du cœur, hors chimie.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// Particules émises par la cellule de chaque emplacement (0 : pas de cellule), et ses barres.
    bays: [(f64, Rods); FUEL_BAYS],
}

impl Layout {
    /// Une seule cellule pleine et ses barres : ce que le pilote suppose si le jeu ne dit rien.
    pub fn single() -> Self {
        let mut bays = [(0.0, Rods::None); FUEL_BAYS];
        bays[0] = (FULL_CELL, Rods::Follow);
        Self { bays }
    }

    /// Les cellules lues dans le jeu ; `None` s'il n'y en a aucune que les barres conduisent (cœur vide,
    /// ou version du jeu qui ne les donne pas).
    pub fn of(plant: &Plant) -> Option<Self> {
        let bays: [(f64, Rods); FUEL_BAYS] = std::array::from_fn(|i| {
            let fuel = plant.service.bays[i].fuel.unwrap_or(0.0).clamp(0.0, 100.0) / 100.0 * FULL_CELL;
            let bank = &plant.rod_banks[i];
            let rods = match bank.position {
                Some(_) if bank.follows => Rods::Follow,
                Some(position) => Rods::Fixed(100.0 - position),
                None if bank.known || fuel <= 0.0 => Rods::None,
                None => Rods::Follow,
            };
            (fuel, rods)
        });
        bays.iter().any(|&(fuel, rods)| fuel > 0.0 && rods == Rods::Follow).then_some(Self { bays })
    }

    /// Nombre de cellules dans le cœur.
    pub fn cells(&self) -> usize {
        self.bays.iter().filter(|(fuel, _)| *fuel > 0.0).count()
    }

    /// Une cellule sans barres.
    pub fn has_bare_cell(&self) -> bool {
        self.bays.iter().any(|&(fuel, rods)| fuel > 0.0 && rods == Rods::None)
    }

    /// Particules émises en moyenne par cellule.
    pub fn mean_fuel(&self) -> f64 {
        self.bays.iter().map(|(fuel, _)| fuel).sum::<f64>() / self.cells().max(1) as f64
    }

    /// Les mêmes cellules quand elles auront brûlé `percent` % de combustible de plus.
    pub fn burnt(mut self, percent: f64) -> Self {
        for (fuel, _) in self.bays.iter_mut().filter(|(fuel, _)| *fuel > 0.0) {
            *fuel = (*fuel - percent / 100.0 * FULL_CELL).max(0.0);
        }
        self
    }

    /// Mêmes cellules et mêmes barres conduites, au combustible brûlé et aux positions près.
    pub fn same_kind(&self, other: &Self) -> bool {
        self.bays.iter().zip(&other.bays).all(|(a, b)| (a.0 > 0.0) == (b.0 > 0.0) && std::mem::discriminant(&a.1) == std::mem::discriminant(&b.1))
    }
}

/// CORE_FACTOR selon la position des barres, pour les cellules présentes : une suite de segments de
/// droite, un de plus à chaque cellule qui s'allume.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    pub layout: Layout,
    /// Particules absorbées par un banc, par % d'insertion (`a`).
    pub rod_worth: f64,
    /// CORE_FACTOR par particule qui reste (`h`).
    pub heat: f64,
}

impl Curve {
    /// À cette extraction : particules qui passent, particules que les barres pouvaient encore absorber,
    /// et leurs variations par % d'extraction en plus.
    fn balance(&self, extraction: f64) -> [f64; 4] {
        let a = self.rod_worth;
        let (mut through, mut spare, mut d_through, mut d_spare) = (0.0, 0.0, 0.0, 0.0);
        for &(fuel, rods) in &self.layout.bays {
            let (left, per_pct) = match rods {
                Rods::None => (fuel, 0.0),
                Rods::Follow => (fuel - a * (100.0 - extraction), a),
                Rods::Fixed(insertion) => (fuel - a * insertion, 0.0),
            };
            if left >= -1e-9 {
                through += left.max(0.0);
                d_through += per_pct;
            } else {
                spare -= left;
                d_spare -= per_pct;
            }
        }
        [through, spare / MODERATION, d_through, d_spare / MODERATION]
    }

    /// La même loi quand les cellules auront brûlé `percent` % de combustible de plus.
    pub fn burnt(self, percent: f64) -> Self {
        Self { layout: self.layout.burnt(percent), ..self }
    }

    /// CORE_FACTOR à cette extraction et à cette chimie ; négatif quand les barres absorbent tout.
    pub fn factor(&self, extraction: f64, chem: f64) -> f64 {
        let [through, spare, ..] = self.balance(extraction);
        self.heat * (chem * through - spare)
    }

    /// CORE_FACTOR gagné par % d'extraction, à partir de cette position.
    pub fn slope(&self, extraction: f64, chem: f64) -> f64 {
        let [_, _, d_through, d_spare] = self.balance(extraction);
        self.heat * (chem * d_through - d_spare)
    }

    /// Extraction où CORE_FACTOR vaut `factor`. Hors de 0-100 %, prolongée en ligne droite : une
    /// position d'allumage négative veut dire que les barres ne suffisent pas à éteindre le cœur.
    pub fn extraction_for(&self, factor: f64, chem: f64) -> f64 {
        let mut turns = [100.0; FUEL_BAYS + 1];
        for (turn, &(fuel, rods)) in turns.iter_mut().zip(&self.layout.bays) {
            if rods == Rods::Follow && fuel > 0.0 {
                *turn = (100.0 - fuel / self.rod_worth).clamp(0.0, 100.0);
            }
        }
        turns.sort_by(f64::total_cmp);
        let (mut x, mut y) = (0.0, self.factor(0.0, chem));
        if factor <= y {
            return x - (y - factor) / self.slope(0.0, chem).max(1e-9);
        }
        for turn in turns {
            let next = self.factor(turn, chem);
            if factor <= next && next > y {
                return x + (factor - y) / (next - y) * (turn - x);
            }
            (x, y) = (turn, next);
        }
        100.0 + (factor - y) / self.slope(100.0, chem).max(1e-9)
    }

    /// Chimie (1 = rien n'absorbe) qui donnerait `factor` à cette extraction.
    pub fn chemistry_for(&self, factor: f64, extraction: f64) -> Option<f64> {
        let [through, spare, ..] = self.balance(extraction);
        (through > 1e-6).then(|| (factor / self.heat + spare) / through)
    }

    /// Le `a` qui donnerait `factor` à cette extraction ; `None` s'il sort des bornes données.
    pub fn rod_worth_for(&self, factor: f64, extraction: f64, chem: f64, range: (f64, f64)) -> Option<f64> {
        let at = |rod_worth: f64| Self { rod_worth, ..*self }.factor(extraction, chem) - factor;
        let (mut low, mut high) = range;
        // Plus les barres absorbent, moins il reste de chaleur.
        if at(low) < 0.0 || at(high) > 0.0 {
            return None;
        }
        for _ in 0..50 {
            let middle = (low + high) / 2.0;
            if at(middle) > 0.0 { low = middle } else { high = middle }
        }
        Some((low + high) / 2.0)
    }
}

/// Ce qu'on retient d'un banc d'une lecture à l'autre.
#[derive(Debug, Clone, Copy, Default)]
struct BankMemory {
    position: Option<f64>,
    ordered: Option<f64>,
    /// Dernier ordre reçu, et dernier mouvement vu (horloge du pilote).
    ordered_at: Option<f64>,
    moved_at: f64,
    /// Il est avec ceux que le pilote conduit : sa position compte pour celle des barres.
    joined: bool,
}

/// Trouve les bancs qui suivent les ordres, et la position des barres que le pilote conduit.
///
/// RODS_POS_ACTUAL est la moyenne de toutes les barres du cœur. Avec un banc neuf, encore sorti à fond,
/// à côté d'un cœur en marche, elle ne dit plus où sont les barres qui tiennent la puissance : le pilote
/// les sortirait en croyant les enfoncer. Il se règle donc sur les bancs qui suivent ses ordres et qui
/// ont rejoint les autres.
#[derive(Debug, Default)]
pub struct BankTracker {
    banks: [BankMemory; FUEL_BAYS],
}

impl BankTracker {
    pub fn update(&mut self, plant: &mut Plant, clock: f64) {
        for (memory, bank) in self.banks.iter_mut().zip(&plant.rod_banks) {
            let Some(position) = bank.position else {
                *memory = BankMemory::default();
                continue;
            };
            let moved = memory.position.is_none_or(|last| (position - last).abs() > 0.02);
            if moved {
                memory.position = Some(position);
                memory.moved_at = clock;
            }
            // Des barres qui viennent d'être posées n'ont pas reçu d'ordre.
            if let (Some(before), Some(now)) = (memory.ordered, bank.ordered)
                && (now - before).abs() > 0.005
            {
                memory.ordered_at = Some(clock);
            }
            memory.ordered = bank.ordered;
        }
        let with_rods: Vec<usize> = (0..FUEL_BAYS).filter(|&i| plant.rod_banks[i].position.is_some()).collect();
        if with_rods.len() < 2 {
            for &i in &with_rods {
                plant.rod_banks[i].follows = true;
                self.banks[i].joined = true;
            }
            return;
        }
        let position = |i: usize| plant.rod_banks[i].position.unwrap_or(0.0);
        let stuck = |i: usize| {
            plant.rod_banks[i].ordered.is_some_and(|o| (o - position(i)).abs() > JOINED) && clock - self.banks[i].moved_at > STUCK_S
        };
        // Le dernier ordre donné aux bancs conduits fait foi. Au lancement : le banc le plus enfoncé des
        // cellules en service, sans compter ceux qui sont au fond.
        let leader = with_rods
            .iter()
            .copied()
            .filter(|&i| self.banks[i].joined && !stuck(i))
            .max_by(|&a, &b| {
                let at = |i: usize| self.banks[i].ordered_at.unwrap_or(f64::NEG_INFINITY);
                at(a).total_cmp(&at(b)).then(position(b).total_cmp(&position(a)))
            })
            .or_else(|| {
                with_rods.iter().copied().filter(|&i| !stuck(i)).min_by_key(|&i| {
                    let out = position(i) > SHUTDOWN_EXTRACTION;
                    (!plant.cell_active(i), !out, (position(i) * 100.0) as i64)
                })
            })
            .unwrap_or(with_rods[0]);
        let order = plant.rod_banks[leader].ordered;
        let follows: Vec<usize> = with_rods
            .iter()
            .copied()
            .filter(|&i| {
                let same = order.zip(plant.rod_banks[i].ordered).is_none_or(|(a, b)| (a - b).abs() <= SAME_ORDER);
                i == leader || (same && !stuck(i))
            })
            .collect();
        let group: Vec<f64> = follows.iter().filter(|&&i| i == leader || self.banks[i].joined).map(|&i| position(i)).collect();
        let reference = group.iter().sum::<f64>() / group.len() as f64;
        for &i in &with_rods {
            let near = (position(i) - reference).abs() <= JOINED;
            let memory = &mut self.banks[i];
            memory.joined = follows.contains(&i) && (memory.joined || near || i == leader);
        }
        for i in follows {
            plant.rod_banks[i].follows = true;
        }
        plant.rods_extraction = Some(reference);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `fuel` : combustible des cellules (0 : emplacement vide), toutes avec des barres conduites.
    fn curve(fuel: &[f64]) -> Curve {
        let mut layout = Layout { bays: [(0.0, Rods::None); FUEL_BAYS] };
        for (bay, &fuel) in layout.bays.iter_mut().zip(fuel) {
            *bay = (fuel, Rods::Follow);
        }
        Curve { layout, rod_worth: 1.0367, heat: 0.8817 }
    }

    #[test]
    fn une_cellule_comme_mesure_dans_le_jeu() {
        // Cellule neuve : allumage à 96,46 % d'insertion, 0,914 de CORE_FACTOR par % sans bore.
        let one = curve(&[100.0]);
        assert!((one.extraction_for(0.0, 1.0) - 3.54).abs() < 0.01);
        assert!((one.slope(10.0, 1.0) - 0.914).abs() < 1e-3);
        assert!((one.factor(13.54, 0.8) - 0.8 * 9.14).abs() < 1e-2);
        // Le bore ne déplace pas l'allumage.
        assert!((one.extraction_for(0.0, 0.5) - 3.54).abs() < 0.01);
    }

    #[test]
    fn neuf_cellules_chauffent_neuf_fois_plus_par_pourcent() {
        let (one, nine) = (curve(&[100.0]), curve(&[100.0; 9]));
        assert!((nine.extraction_for(0.0, 0.8) - one.extraction_for(0.0, 0.8)).abs() < 1e-9, "même allumage");
        assert!((nine.slope(10.0, 0.8) / one.slope(10.0, 0.8) - 9.0).abs() < 1e-9);
        assert!((nine.factor(10.0, 0.8) / one.factor(10.0, 0.8) - 9.0).abs() < 1e-9);
    }

    #[test]
    fn cellules_inegalement_usees() {
        let mixed = curve(&[95.0, 80.0]);
        // La plus neuve voudrait s'allumer à 91,6 % d'insertion, mais les barres de l'autre absorbent
        // d'abord sa chaleur : le cœur s'allume un peu plus tard.
        let onset = mixed.extraction_for(0.0, 0.8);
        assert!(onset > 100.0 - 95.0 / 1.0367 + 1.0 && onset < 100.0 - 80.0 / 1.0367, "{onset:.2}");
        // Et la position retrouve la chaleur, sur chaque segment.
        for ext in [onset + 0.5, 20.0, 24.0, 40.0, 90.0] {
            let factor = mixed.factor(ext, 0.8);
            assert!((mixed.extraction_for(factor, 0.8) - ext).abs() < 1e-6, "{ext}");
        }
        assert!((mixed.slope(50.0, 0.8) - 2.0 * 0.8 * 0.914).abs() < 1e-2);
    }

    #[test]
    fn cellule_sans_barres() {
        let mut bare = curve(&[95.0, 95.0]);
        bare.layout.bays[1].1 = Rods::None;
        // Barres de l'autre cellule enfoncées à fond, le cœur chauffe encore : aucune position ne l'éteint.
        assert!(bare.factor(0.0, 0.8) > 55.0);
        assert!(bare.extraction_for(0.0, 0.8) < 0.0);
    }

    #[test]
    fn banc_enfonce_sans_cellule() {
        let mut spare = curve(&[95.0, 0.0]);
        let alone = curve(&[95.0]);
        assert!(spare.factor(20.0, 0.8) < alone.factor(20.0, 0.8), "il absorbe la chaleur de l'autre cellule");
        spare.layout.bays[1].1 = Rods::Fixed(0.0);
        assert_eq!(spare.factor(20.0, 0.8), alone.factor(20.0, 0.8), "sorti à fond, il ne compte plus");
    }

    /// Deux bancs : positions et ordres en % d'extraction.
    fn plant(banks: &[(f64, f64)]) -> Plant {
        let mut plant = Plant::default();
        for (i, &(position, ordered)) in banks.iter().enumerate() {
            plant.rod_banks[i] = RodBank { known: true, position: Some(position), ordered: Some(ordered), follows: false };
            plant.service.bays[i].fuel = Some(90.0);
        }
        plant.rods_extraction = Some(banks.iter().map(|b| b.0).sum::<f64>() / banks.len() as f64);
        plant
    }

    #[test]
    fn un_banc_neuf_ne_fausse_pas_la_position_des_barres() {
        let mut tracker = BankTracker::default();
        let mut p = plant(&[(25.0, 25.0)]);
        tracker.update(&mut p, 0.0);
        assert_eq!(p.rods_extraction, Some(25.0));
        // Barres posées dans l'emplacement 2, sorties à fond : la moyenne du jeu passe à 62,5 %.
        let mut p = plant(&[(25.0, 25.0), (100.0, 100.0)]);
        tracker.update(&mut p, 1.0);
        assert_eq!(p.rods_extraction, Some(25.0));
        assert!(p.rod_banks[0].follows && !p.rod_banks[1].follows);
        // Le joueur l'enfonce seul, à la main : ce n'est toujours pas lui que le pilote conduit.
        let mut p = plant(&[(25.0, 25.0), (90.0, 30.0)]);
        tracker.update(&mut p, 2.0);
        assert_eq!(p.rods_extraction, Some(25.0));
        // Banc activé : il reçoit le même ordre que l'autre, et compte une fois arrivé.
        let mut p = plant(&[(25.0, 24.8), (70.0, 24.8)]);
        tracker.update(&mut p, 3.0);
        assert!(p.rod_banks[1].follows);
        assert_eq!(p.rods_extraction, Some(25.0));
        let mut p = plant(&[(24.8, 24.8), (25.2, 24.8)]);
        tracker.update(&mut p, 4.0);
        let mut p = plant(&[(24.8, 24.8), (25.2, 24.8)]);
        tracker.update(&mut p, 5.0);
        assert_eq!(p.rods_extraction, Some(25.0));
    }

    #[test]
    fn banc_inactif_ou_bloque() {
        let mut tracker = BankTracker::default();
        let mut p = plant(&[(0.0, 0.0), (0.0, 0.0), (0.0, 0.0)]);
        tracker.update(&mut p, 0.0);
        assert!(p.rod_banks[..3].iter().all(|b| b.follows));
        // Le pilote sort toutes les barres : le banc 2, inactif, n'a pas reçu l'ordre.
        let mut p = plant(&[(1.0, 3.0), (0.0, 0.0), (1.0, 3.0)]);
        tracker.update(&mut p, 1.0);
        assert_eq!(p.rod_banks.map(|b| b.follows)[..3], [true, false, true]);
        assert_eq!(p.rods_extraction, Some(1.0));
        // Le banc 3 a reçu l'ordre mais ne bouge plus.
        for t in 2..20 {
            let mut p = plant(&[(3.0, 3.0), (0.0, 0.0), (1.0, 3.0)]);
            tracker.update(&mut p, f64::from(t));
            let blocked = t > 11;
            assert_eq!(p.rod_banks[2].follows, !blocked, "à {t} s");
            assert_eq!(p.rods_extraction, Some(if blocked { 3.0 } else { 2.0 }));
        }
    }
}
