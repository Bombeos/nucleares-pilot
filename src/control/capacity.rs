//! Capacité de la centrale, déduite à chaque lecture de ce que le jeu remonte.
//!
//! Une partie commence avec un seul circuit, une turbine, de petites pompes et un banc de
//! résistances, pour une ville qui demande ≈ 20 MW ; elle finit avec trois circuits, des composants
//! améliorés et une demande de plusieurs centaines de MW. Les réglages du pilote qui parlent en MW
//! (vitesse de la rampe de charge, perte de charge, Demande totale…) sont donc rapportés à ce que la
//! centrale peut vraiment donner, lu dans le jeu, et pas à une centrale fixée d'avance :
//!
//! - **puissance installée** : POWER_MAX_THEORETICAL_PLANT_OUTPUT_MW, la somme des puissances max
//!   des alternateurs des turbines installées, améliorations comprises (code du jeu) ;
//!   POWER_MAX_THEORETICAL_FINAL_PLANT_OUTPUT_MW, affichée en plus, est celle de la centrale complète ;
//! - **alternateur de chaque turbine** : celui de l'inventaire ([`super::inventory`]), sinon la
//!   puissance installée partagée entre les turbines installées (STEAM_TURBINE_x_INSTALLED). La
//!   conduite des turbines affine avec ce qu'elle mesure (MW par % de couple, voir [`super::turbine`]) ;
//! - **transformateurs** : nombre et puissance de chacun dans l'inventaire, intégrité dans le rapport
//!   d'entretien. C'est une autre limite que celle des alternateurs : un alternateur de 400 MW couplé
//!   à un transformateur de 150 MW ne doit pas livrer plus de 150 MW au réseau ;
//! - **circuits** installés, en service (pompes allumées par le joueur…), turbines couplées ;
//! - **bancs de résistances** : capacité d'un banc mesurée (RES_ABSORPTION_CAPACITY_MW ÷ bancs
//!   branchés, une fois stable), qui dit sa classe (A 90, B 120, C 250 MW, +10 % par amélioration) ;
//! - les **pompes** (capacité annoncée par le jeu) et l'effet mesuré des autres actionneurs sont
//!   suivis par [`super::components`].
//!
//! Tant que le jeu ne donne rien (lecture incomplète), les valeurs d'un alternateur du jeu de base
//! ([`BASE_ALTERNATOR_MW`]) sont prises : le pilote se comporte alors comme avant.

use crate::lang::{Text, text};
use super::inventory::{Inventory, TRANSFORMERS, Unit};
use super::plant::{BANKS, LOOPS, Plant};
use super::settings::{GridSettings, Settings};
use super::show;
use super::wear::Part;

/// Puissance max d'un alternateur du jeu de base, sans amélioration (MW) : c'est pour elle que les
/// réglages en MW du pilote ont été faits.
pub const BASE_ALTERNATOR_MW: f64 = 400.0;
/// La capacité d'un banc n'est apprise qu'après ce temps (s de jeu) sans changement : juste après une
/// manœuvre, la capacité (lot de variables) et l'état des bancs (relu à part) ne sont pas d'accord.
const BANK_STABLE_S: f64 = 5.0;

/// Transformateurs de la centrale : ce qu'ils peuvent faire passer vers le réseau.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TransformerBank {
    /// Chaque emplacement : puissance nominale (améliorations comprises), et s'il peut servir. Vide si
    /// le jeu ne les donne pas : la capacité vient alors des réglages de secours.
    pub units: [Option<Unit>; TRANSFORMERS],
    /// Intégrité de chacun (%), quand le jeu la donne.
    pub integrity: [Option<f64>; TRANSFORMERS],
    /// Transformateurs qui peuvent servir.
    pub count: usize,
    /// Capacité totale (MW) : le jeu la réduit en proportion de l'intégrité.
    pub capacity_mw: f64,
    /// Lue dans le jeu (sinon : réglages de secours).
    pub from_game: bool,
}

impl TransformerBank {
    fn new(inventory: Option<&Inventory>, integrity: [Option<f64>; TRANSFORMERS], fallback: &GridSettings) -> Self {
        let units = inventory.map_or([None; TRANSFORMERS], |i| i.transformers);
        if units.iter().all(Option::is_none) {
            let count = fallback.transformer_fallback_count as usize;
            let capacity_mw = count as f64 * fallback.transformer_fallback_mw;
            return Self { units, integrity, count, capacity_mw, from_game: false };
        }
        let usable = |i: usize| units[i].filter(|unit| unit.usable);
        Self {
            units,
            integrity,
            count: (0..TRANSFORMERS).filter(|&i| usable(i).is_some()).count(),
            capacity_mw: (0..TRANSFORMERS)
                .filter_map(|i| Some(usable(i)?.mw * integrity[i].unwrap_or(100.0).clamp(0.0, 100.0) / 100.0))
                .sum(),
            from_game: true,
        }
    }
}

/// Ce que la centrale peut donner, à cette lecture.
#[derive(Debug, Clone, PartialEq)]
pub struct PlantCapacity {
    /// Puissance installée annoncée par le jeu (MW) : somme des alternateurs des turbines installées.
    pub installed_mw: Option<f64>,
    /// Puissance de la centrale complète annoncée par le jeu (MW).
    pub final_mw: Option<f64>,
    pub turbines_installed: usize,
    pub loops_installed: usize,
    pub loops_in_service: usize,
    /// Puissance nominale de l'alternateur de chaque circuit (MW), `None` sans turbine installée.
    pub alternator_mw: [Option<f64>; LOOPS],
    /// Turbines conduites par le pilote dans les circuits en service (« Turbines en service », sur sa page).
    pub turbine_in_service: [bool; LOOPS],
    pub coupled: [bool; LOOPS],
    /// Somme des alternateurs des circuits en service, et des alternateurs couplés (MW).
    pub in_service_mw: f64,
    pub coupled_mw: f64,
    /// Demande de la ville (MW).
    pub demand_mw: Option<f64>,
    pub banks_built: usize,
    pub banks_connected: usize,
    /// Capacité d'un banc de résistances (MW), mesurée : la plus grande vue, bancs stables.
    pub bank_mw: Option<f64>,
    /// Capacité nominale des bancs construits (MW), lue dans l'inventaire.
    pub banks_nominal_mw: Option<f64>,
    /// Capacité des bancs branchés annoncée par le jeu (MW).
    pub resistor_mw: Option<f64>,
    /// Transformateurs, `None` tant qu'aucune lecture n'a été faite.
    pub transformers: Option<TransformerBank>,
}

impl Default for PlantCapacity {
    fn default() -> Self {
        Self {
            installed_mw: None,
            final_mw: None,
            turbines_installed: 0,
            loops_installed: 0,
            loops_in_service: 0,
            alternator_mw: [None; LOOPS],
            turbine_in_service: [false; LOOPS],
            coupled: [false; LOOPS],
            in_service_mw: 0.0,
            coupled_mw: 0.0,
            demand_mw: None,
            banks_built: 0,
            banks_connected: 0,
            bank_mw: None,
            banks_nominal_mw: None,
            resistor_mw: None,
            transformers: None,
        }
    }
}

impl PlantCapacity {
    /// Alternateur typique de la centrale (MW) : la puissance installée par turbine installée, à
    /// défaut celui du jeu de base.
    pub fn typical_alternator_mw(&self) -> f64 {
        match self.installed_mw {
            Some(total) if self.turbines_installed > 0 && total.is_finite() && total > 0.0 => total / self.turbines_installed as f64,
            _ => BASE_ALTERNATOR_MW,
        }
    }

    /// Puissance nominale de l'alternateur du circuit `i` (MW).
    pub fn alternator(&self, i: usize) -> f64 {
        self.alternator_mw.get(i).copied().flatten().unwrap_or_else(|| self.typical_alternator_mw())
    }

    /// Rapport à un alternateur du jeu de base (1 = 400 MW) : les réglages en MW faits pour lui sont
    /// multipliés par ce rapport.
    pub fn scale(&self, i: usize) -> f64 {
        (self.alternator(i) / BASE_ALTERNATOR_MW).clamp(0.1, 10.0)
    }

    /// Rapport moyen à un alternateur du jeu de base, pour toute la centrale.
    pub fn typical_scale(&self) -> f64 {
        (self.typical_alternator_mw() / BASE_ALTERNATOR_MW).clamp(0.1, 10.0)
    }

    /// Puissance des alternateurs couplés (MW), ou d'un alternateur typique s'il n'y en a aucun : base
    /// des vitesses de charge de la centrale.
    pub fn coupled_or_typical_mw(&self) -> f64 {
        if self.coupled_mw > 0.0 { self.coupled_mw } else { self.typical_alternator_mw() }
    }

    /// Ce que les transformateurs peuvent faire passer vers le réseau (MW), `None` si rien ne le dit.
    pub fn transformers_mw(&self) -> Option<f64> {
        self.transformers.filter(|t| t.from_game || t.count > 0).map(|t| t.capacity_mw)
    }

    /// Ligne de résumé, pour la carte de la production.
    pub fn summary(&self) -> Text {
        let installed = match self.installed_mw {
            Some(mw) => text!("{mw:.0} MW installés"),
            None => text!("puissance installée inconnue"),
        };
        let complete = match (self.final_mw, self.installed_mw) {
            (Some(f), Some(i)) if f > i + 0.5 => text!(" (centrale complète : {f:.0} MW)"),
            _ => Text::default(),
        };
        let turbines = match self.turbines_installed {
            0 => text!("aucune turbine installée"),
            n => text!(
                "turbines installées : {n} (alternateur ≈ {:.0} MW)",
                self.typical_alternator_mw()
            ),
        };
        let transformers = match self.transformers {
            Some(t) if t.from_game => text!(" · transformateurs : {} ({:.0} MW vers le réseau)", t.count, t.capacity_mw),
            Some(t) if t.count > 0 => text!(" · transformateurs : {} ({:.0} MW, réglage de secours)", t.count, t.capacity_mw),
            _ => Text::default(),
        };
        let in_service = self.turbine_in_service.iter().filter(|x| **x).count();
        let coupled = self.coupled.iter().filter(|x| **x).count();
        let demand = match self.demand_mw {
            Some(d) if self.coupled_mw > 0.0 => {
                text!(" · demande {d:.0} MW = {:.0} % des alternateurs couplés", d / self.coupled_mw * 100.0)
            }
            Some(d) => text!(" · demande {d:.0} MW"),
            None => Text::default(),
        };
        text!(
            "{installed}{complete}, {turbines} · circuits en service {}/{} · turbines conduites {in_service}, couplées {coupled} ({}){transformers}{demand}",
            self.loops_in_service,
            self.loops_installed,
            show(Some(self.coupled_mw), 0, "MW"),
        )
    }
}

/// Suit la capacité de la centrale d'une lecture à l'autre (capacité d'un banc apprise).
#[derive(Debug, Default)]
pub struct CapacityTracker {
    capacity: PlantCapacity,
    /// Bancs branchés et capacité à la dernière lecture, et depuis quand ils n'ont pas changé.
    bank_probe: Option<(usize, f64, f64)>,
}

impl CapacityTracker {
    pub fn update(&mut self, p: &Plant, settings: &Settings, clock: f64) -> &PlantCapacity {
        let installed_mw = p.max_output_mw.filter(|m| m.is_finite() && *m > 0.0);
        let final_mw = p.final_output_mw.filter(|m| m.is_finite() && *m > 0.0);
        let turbines_installed = p.loops.iter().filter(|l| l.turbine_installed).count();
        let per_turbine = match installed_mw {
            Some(total) if turbines_installed > 0 => total / turbines_installed as f64,
            _ => BASE_ALTERNATOR_MW,
        };
        // L'inventaire dit la puissance de chaque alternateur ; gardée si le total est celui du jeu.
        let inventory = p.valves.inventory.as_ref();
        let sheets: [Option<f64>; LOOPS] = std::array::from_fn(|i| inventory?.alternators_mw[i].filter(|_| p.loops[i].turbine_installed));
        let sheets_agree = sheets.iter().flatten().count() == turbines_installed
            && installed_mw.is_some_and(|total| (sheets.iter().flatten().sum::<f64>() - total).abs() <= 0.01 * total);
        let alternator_mw: [Option<f64>; LOOPS] = std::array::from_fn(|i| {
            p.loops[i].turbine_installed.then_some(if sheets_agree { sheets[i].unwrap_or(per_turbine) } else { per_turbine })
        });
        let turbine_in_service: [bool; LOOPS] = std::array::from_fn(|i| {
            let l = &p.loops[i];
            l.turbine_installed && l.in_service && settings.turbine.in_service.get(i).copied().unwrap_or(true)
        });
        let coupled: [bool; LOOPS] = std::array::from_fn(|i| p.loops[i].turbine_installed && p.loops[i].coupled);
        let sum = |which: &[bool; LOOPS]| (0..LOOPS).filter(|&i| which[i]).map(|i| alternator_mw[i].unwrap_or(0.0)).sum::<f64>();

        // Bancs de résistances : capacité d'un banc, une fois capacité et bancs branchés stables.
        let banks = p.valves.resistor_banks;
        let banks_built = banks.map_or(0, |b| b.iter().filter(|b| b.present()).count());
        let banks_connected = banks.map_or(0, |b| b.iter().filter(|b| b.connected()).count());
        let resistor_mw = p.resistor_capacity_mw.filter(|c| c.is_finite()).map(|c| c.max(0.0));
        match resistor_mw {
            Some(cap) if banks.is_some() && banks_connected > 0 && cap > 0.5 => {
                let same = self
                    .bank_probe
                    .is_some_and(|(n, c, _)| n == banks_connected && (c - cap).abs() <= 0.01 * cap.max(1.0));
                if !same {
                    self.bank_probe = Some((banks_connected, cap, clock));
                } else if let Some((n, c, since)) = self.bank_probe
                    && clock - since >= BANK_STABLE_S
                {
                    let per_bank = c / n.min(BANKS).max(1) as f64;
                    self.capacity.bank_mw = Some(self.capacity.bank_mw.map_or(per_bank, |old| old.max(per_bank)));
                }
            }
            _ => self.bank_probe = None,
        }

        let bank_mw = self.capacity.bank_mw;
        let banks_nominal_mw = inventory
            .filter(|inventory| inventory.banks.iter().any(Option::is_some))
            .map(|inventory| inventory.banks.iter().flatten().filter(|bank| bank.usable).map(|bank| bank.mw).sum());
        let integrity = std::array::from_fn(|i| p.valves.wear.as_ref()?.get(Part::Transformer(i))?.integrity);
        let transformers = Some(TransformerBank::new(inventory, integrity, &settings.grid));
        self.capacity = PlantCapacity {
            installed_mw,
            final_mw,
            turbines_installed,
            loops_installed: p.loops.iter().filter(|l| l.installed).count(),
            loops_in_service: p.loops.iter().filter(|l| l.installed && l.in_service).count(),
            alternator_mw,
            turbine_in_service,
            coupled,
            in_service_mw: sum(&turbine_in_service),
            coupled_mw: sum(&coupled),
            demand_mw: p.awaited_mw().filter(|d| d.is_finite()),
            banks_built,
            banks_connected,
            bank_mw,
            banks_nominal_mw,
            resistor_mw,
            transformers,
        };
        &self.capacity
    }

    pub fn capacity(&self) -> &PlantCapacity {
        &self.capacity
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_alternateur_du_jeu_de_base_ne_change_rien() {
        let c = PlantCapacity::default();
        assert_eq!(c.typical_alternator_mw(), BASE_ALTERNATOR_MW);
        assert_eq!(c.scale(0), 1.0);
        let c = PlantCapacity {
            installed_mw: Some(1680.0),
            turbines_installed: 3,
            alternator_mw: [Some(560.0); LOOPS],
            ..Default::default()
        };
        assert!((c.scale(1) - 1.4).abs() < 1e-9);
        assert_eq!(c.coupled_or_typical_mw(), 560.0);
    }

    #[test]
    fn les_transformateurs_s_ajoutent_avec_leurs_ameliorations() {
        let unit = |mw: f64, usable: bool| Some(Unit { mw, usable });
        let fallback = GridSettings::default();
        // Classe A, classe C améliorée 2 fois mais abîmée, classe B en maintenance.
        let inventory = Inventory { transformers: [unit(150.0, true), unit(420.0, true), unit(250.0, false)], ..Default::default() };
        let bank = TransformerBank::new(Some(&inventory), [Some(100.0), Some(90.0), Some(100.0)], &fallback);
        assert!(bank.from_game && bank.count == 2, "{bank:?}");
        assert!((bank.capacity_mw - (150.0 + 0.9 * 420.0)).abs() < 1e-9, "{bank:?}");
        // Rien dans le jeu : réglages de secours, un transformateur de classe A (celui du début de partie).
        for inventory in [None, Some(&Inventory::default())] {
            let bank = TransformerBank::new(inventory, [None; TRANSFORMERS], &fallback);
            assert!(!bank.from_game && bank.count == 1 && bank.capacity_mw == 150.0, "{bank:?}");
        }
    }
}
