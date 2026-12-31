//! Composants améliorés : le pilote mesure en marche ce que donne vraiment chaque actionneur, et
//! adapte ses réglages pour se comporter pareil avec un composant d'origine ou amélioré à fond.
//!
//! Dans le jeu, améliorer un composant change son effet : une pompe améliorée donne plus de débit à
//! la même vitesse, une turbine plus efficace plus de MW pour la même admission… Les réglages du
//! pilote (gains des PID, durée des à-coups de bore) ont été faits pour un certain effet : s'il
//! double, la régulation réagit deux fois trop fort et se met à osciller (sur le faux jeu, des
//! turbines deux fois plus efficaces font battre les vannes d'admission en permanence).
//!
//! Le pilote compare l'effet mesuré à un effet de **référence**, celui avec lequel les réglages ont
//! été faits : la première mesure sûre, enregistrée dans `data/composants.json` (bouton « Prendre
//! l'état actuel comme référence » pour la refaire). Il en tire un **facteur** : 2 = composant deux
//! fois plus fort. Les gains des PID concernés sont divisés par ce facteur, les à-coups de bore
//! raccourcis d'autant. Facteur borné entre ×0,2 et ×5.
//!
//! | Composant | Ce que le pilote mesure | Ce qu'il adapte |
//! |---|---|---|
//! | Pompe secondaire (GV) | eau entrée par % de vitesse (STEAM_GEN_x_INLET ÷ vitesse), capacité annoncée par le jeu | PID du niveau (l'anticipation utilise directement le débit mesuré) |
//! | Turbine | MW produits par % d'admission et par bar de vapeur, une fois couplée | PID de puissance et de vitesse |
//! | Pompe primaire | capacité annoncée par le jeu | sa vitesse automatique ([`super::pump_speed`]) ; au choix, garder le débit d'origine |
//! | Dosage du bore | ppm gagnés par g/min injecté et par seconde, sur chaque injection | durée des à-coups d'injection |
//! | Filtration du bore | part du bore retirée par % de filtre et par seconde, sur chaque dilution | durée des à-coups de dilution |
//! | Circulation du condenseur | capacité annoncée par le jeu, comparée à une pompe d'origine | sa vitesse ([`super::circulation`]) et le PID de la température |
//! | Barres | pas de mesure fiable | rien : le modèle du cœur apprend leur effet |
//!
//! Pour les pompes, le jeu annonce leur capacité (COOLANT_SEC_CIRCULATION_PUMP_x_CAPACITY,
//! COOLANT_CORE_CIRCULATION_PUMP_x_CAPACITY, VALVE_PANEL_JSON pour celle du condenseur) : quand elle change, le pilote adapte tout de suite,
//! sans attendre la mesure, puis l'affine. Pour chaque groupe, le joueur peut aussi imposer un
//! facteur à la main, ou ignorer les améliorations ([`super::settings::ComponentSettings`]).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::lang::{Joined, Text, text, tr};
use super::circulation;
use super::plant::{LOOPS, PUMP_MIN_ORDER, Plant, pump_running};
use super::settings::{Adapt, Adaptation, Settings};
use super::{Alert, Level, Subsystem};

/// Fichier des mesures des composants, dans le dossier de données.
pub const COMPONENTS_FILE: &str = "composants.json";
/// Facteur borné : un composant n'est jamais compté plus de 5 fois plus fort (ou faible).
pub const MIN_FACTOR: f64 = 0.2;
pub const MAX_FACTOR: f64 = 5.0;
/// Moyenne glissante des mesures, sur ce temps de mesure (s de jeu).
const LEARN_TAU_S: f64 = 30.0;
/// Une mesure devient la référence (s'il n'y en a pas) après ce temps de mesure (s de jeu).
const CONFIDENT_S: f64 = 60.0;
/// Écart relatif à partir duquel une capacité annoncée par le jeu a changé.
const CAPACITY_CHANGE: f64 = 0.01;
/// Une pompe secondaire est mesurée au-dessus de cette vitesse (%).
const SG_MIN_SPEED: f64 = 10.0;
/// Une turbine est mesurée couplée, au-dessus de cette admission (%), de cette production (MW) et de
/// cette pression de vapeur (bar).
const TURBINE_MIN_OPENING: f64 = 5.0;
const TURBINE_MIN_MW: f64 = 10.0;
const TURBINE_MIN_BAR: f64 = 5.0;
/// Bore : la mesure d'une injection ou d'une dilution se poursuit ce temps après son arrêt (le bore
/// met un moment à se mélanger), et une action continue est découpée en fenêtres de cette durée (s).
const BORON_SETTLE_S: f64 = 10.0;
const BORON_WINDOW_S: f64 = 60.0;
/// Commande d'injection (g/min) ou de filtre (%) comptée comme « en marche » au-delà de ce seuil.
const BORON_ON: f64 = 0.5;
/// Poids minimal d'une mesure du bore (s) : un à-coup de 3 s compte comme 10 s de mesure, sinon il
/// faudrait des dizaines d'à-coups pour voir une pompe améliorée.
const BORON_MIN_WEIGHT_S: f64 = 10.0;
/// Bore minimal pour mesurer la filtration (ppm).
const FILTER_MIN_PPM: f64 = 5.0;
/// Un facteur qui bouge de plus de 15 % depuis la dernière annonce est signalé au joueur.
const NOTIFY_CHANGE: f64 = 0.15;
/// Durée d'affichage d'une annonce (s de jeu).
const NOTE_S: f64 = 120.0;

/// Ce que le pilote sait d'un composant.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Learned {
    /// Effet de référence (celui avec lequel les réglages ont été faits), en unités du jeu.
    pub reference: Option<f64>,
    /// Dernier effet mesuré (moyenne glissante).
    pub measured: Option<f64>,
    /// Capacité annoncée par le jeu quand la référence a été prise, et dernière capacité lue.
    pub capacity_ref: Option<f64>,
    pub capacity: Option<f64>,
    /// Temps de mesure depuis le lancement (s de jeu), non enregistré.
    #[serde(skip)]
    pub measured_s: f64,
}

impl Learned {
    /// Composant amélioré d'après la capacité annoncée par le jeu (1 = comme à la référence).
    fn capacity_ratio(&self) -> Option<f64> {
        match (self.capacity, self.capacity_ref) {
            (Some(c), Some(r)) if c > 0.0 && r > 0.0 => Some(c / r),
            _ => None,
        }
    }

    /// Facteur : effet mesuré ÷ référence ; à défaut, capacité ÷ capacité de référence.
    pub fn factor(&self) -> Option<f64> {
        let ratio = match (self.measured, self.reference) {
            (Some(m), Some(r)) if m > 0.0 && r > 0.0 => Some(m / r),
            _ => self.capacity_ratio(),
        };
        ratio.filter(|f| f.is_finite()).map(|f| f.clamp(MIN_FACTOR, MAX_FACTOR))
    }

    /// Ajoute une mesure, pesée par sa durée `weight_s`. Renvoie vrai si la référence vient d'être prise.
    fn learn(&mut self, sample: f64, weight_s: f64) -> bool {
        if !(sample.is_finite() && sample > 0.0 && weight_s > 0.0) {
            return false;
        }
        self.measured = Some(match self.measured {
            Some(m) => m + weight_s / (LEARN_TAU_S + weight_s) * (sample - m),
            None => sample,
        });
        self.measured_s += weight_s;
        if self.reference.is_none() && self.measured_s >= CONFIDENT_S {
            // Mesure prise avec un composant déjà amélioré depuis la référence de capacité : on
            // remonte à ce que donnerait le composant de référence.
            let ratio = self.capacity_ratio().unwrap_or(1.0);
            self.reference = self.measured.map(|m| m / ratio);
            if self.capacity_ref.is_none() {
                self.capacity_ref = self.capacity;
            }
            return true;
        }
        false
    }

    /// Capacité lue dans le jeu. Renvoie `(ancienne, nouvelle)` si elle a changé : la mesure est
    /// alors corrigée d'autant tout de suite, avant d'être affinée.
    fn capacity_seen(&mut self, capacity: Option<f64>) -> Option<(f64, f64)> {
        let new = capacity.filter(|c| c.is_finite() && *c > 0.0)?;
        if self.capacity_ref.is_none() {
            self.capacity_ref = Some(new);
        }
        let old = self.capacity.replace(new);
        match old {
            Some(old) if old > 0.0 && ((new - old) / old).abs() > CAPACITY_CHANGE => {
                if let Some(m) = self.measured.as_mut() {
                    *m *= new / old;
                }
                Some((old, new))
            }
            _ => None,
        }
    }

    /// L'état actuel devient la référence.
    fn recalibrate(&mut self) {
        self.reference = self.measured;
        self.capacity_ref = self.capacity;
    }
}

/// Ce que le pilote a appris des composants, enregistré dans `data/composants.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComponentBook {
    /// Pompes secondaires (alimentation des GV) : eau entrée (STEAM_GEN_x_INLET) par % de vitesse.
    pub sg_pumps: [Learned; LOOPS],
    /// Turbines : MW par % d'admission et par bar de vapeur dans le GV.
    pub turbines: [Learned; LOOPS],
    /// Pompes primaires : capacité seulement.
    pub primary_pumps: [Learned; LOOPS],
    /// Pompe de dosage du bore : ppm gagnés par (g/min × s).
    pub dosing: Learned,
    /// Filtration du bore : part du bore retirée par (% × s).
    pub filter: Learned,
    /// Pompe de circulation du condenseur : capacité seulement, comparée à celle d'une pompe d'origine.
    pub circulation: Learned,
}

impl ComponentBook {
    pub fn path(data_dir: &Path) -> std::path::PathBuf {
        data_dir.join(COMPONENTS_FILE)
    }

    /// Charge les mesures enregistrées ; rien de connu si le fichier n'existe pas ou est illisible.
    pub fn load(data_dir: &Path) -> (Self, Option<String>) {
        let path = Self::path(data_dir);
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<ComponentBook>(&text) {
                Ok(book) => (book, None),
                Err(e) => (Self::default(), Some(tr!("{} illisible ({e}) : composants à remesurer", path.display()))),
            },
            Err(_) => (Self::default(), None),
        }
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(Self::path(data_dir), text).map_err(|e| e.to_string())
    }
}

/// Facteurs en service pendant un cycle (1 = composant comme à la référence).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Factors {
    pub sg_pumps: [f64; LOOPS],
    /// Eau apportée par % de vitesse de chaque pompe secondaire (pour l'anticipation des GV).
    pub sg_flow_per_pct: [Option<f64>; LOOPS],
    pub turbines: [f64; LOOPS],
    pub primary_pumps: [f64; LOOPS],
    pub dosing: f64,
    pub filter: f64,
    /// Pompe de circulation du condenseur (1 = pompe d'origine, [`circulation::ORIGINAL_LPM`]).
    pub circulation: f64,
}

impl Default for Factors {
    fn default() -> Self {
        Self {
            sg_pumps: [1.0; LOOPS],
            sg_flow_per_pct: [None; LOOPS],
            turbines: [1.0; LOOPS],
            primary_pumps: [1.0; LOOPS],
            dosing: 1.0,
            filter: 1.0,
            circulation: 1.0,
        }
    }
}

/// Facteur retenu selon le réglage du joueur : mesuré, à la main, ou ignoré.
fn resolve(a: &Adaptation, learned: Option<f64>) -> f64 {
    match a.mode {
        Adapt::Measured => learned.unwrap_or(1.0),
        Adapt::Manual => a.factor.clamp(MIN_FACTOR, MAX_FACTOR),
        Adapt::Off => 1.0,
    }
}

/// Mesure du bore sur une injection ou une dilution : de son début jusqu'à un peu après sa fin.
#[derive(Debug, Default, Clone)]
struct BoronWindow {
    start_ppm: f64,
    /// Action cumulée : ∫ débit dt (injection) ou ∫ filtre × ppm dt (dilution).
    dose: f64,
    on_s: f64,
    settle_s: f64,
}

impl BoronWindow {
    /// Fait avancer la fenêtre. `on` : l'action (débit ou filtre × ppm) lue dans le jeu si elle est
    /// en cours ; elle a agi depuis la lecture précédente, dont le bore était `before`.
    /// Renvoie `(variation de ppm, action cumulée, durée)` quand la fenêtre se ferme.
    fn step(window: &mut Option<Self>, on: Option<f64>, before: f64, ppm: f64, dt: f64) -> Option<(f64, f64, f64)> {
        match on {
            Some(action) => {
                // La fenêtre part du bore lu juste avant : la lecture qui montre l'action montre
                // déjà son premier effet.
                let w = window.get_or_insert_with(|| BoronWindow { start_ppm: before, ..Default::default() });
                if w.settle_s > 0.0 {
                    // Reprise avant la fin de l'attente : la même fenêtre continue.
                    w.settle_s = 0.0;
                }
                w.dose += action * dt;
                w.on_s += dt;
                if w.on_s >= BORON_WINDOW_S {
                    let done = (ppm - w.start_ppm, w.dose, w.on_s);
                    *window = Some(BoronWindow { start_ppm: ppm, ..Default::default() });
                    return Some(done);
                }
                None
            }
            None => {
                let w = window.as_mut()?;
                w.settle_s += dt;
                if w.settle_s >= BORON_SETTLE_S {
                    let done = (ppm - w.start_ppm, w.dose, w.on_s);
                    *window = None;
                    return Some(done);
                }
                None
            }
        }
    }
}

/// Une ligne de la carte « Composants améliorés ».
#[derive(Debug, Clone, PartialEq)]
pub struct ComponentRow {
    pub name: Text,
    /// Mesure et référence, en clair.
    pub detail: Text,
    /// Facteur en service.
    pub factor: f64,
    /// D'où vient le facteur : « mesuré », « capacité du jeu », « à la main », « ignoré », « pas encore mesuré ».
    pub source: Text,
    /// Ce que le pilote adapte avec ce facteur.
    pub adapts: Text,
}

#[derive(Debug, Clone, Default)]
pub struct ComponentsReport {
    pub rows: Vec<ComponentRow>,
    /// Problème de lecture ou d'écriture de `composants.json`.
    pub file_message: Option<String>,
}

/// Mesure les composants à chaque cycle et calcule les facteurs.
#[derive(Debug, Default)]
pub struct ComponentTracker {
    book: ComponentBook,
    dosing_window: Option<BoronWindow>,
    filter_window: Option<BoronWindow>,
    /// Bore de la lecture précédente (début d'une fenêtre de mesure).
    last_ppm: Option<f64>,
    recalibrate_seq: u64,
    /// Changement à enregistrer bientôt (mesure), et tout de suite (référence, capacité).
    dirty: bool,
    urgent: bool,
    /// Dernier facteur annoncé au joueur, par composant mesuré (pour ne signaler que les vrais changements).
    announced: Vec<(Text, f64)>,
    notes: Vec<(Alert, f64)>,
    last_factors: Factors,
    report: ComponentsReport,
}

impl ComponentTracker {
    pub fn with_book(book: ComponentBook) -> Self {
        Self { book, ..Self::default() }
    }

    pub fn book(&self) -> &ComponentBook {
        &self.book
    }

    pub fn factors(&self) -> Factors {
        self.last_factors
    }

    pub fn report(&self) -> ComponentsReport {
        self.report.clone()
    }

    pub fn set_file_message(&mut self, message: Option<String>) {
        self.report.file_message = message;
    }

    /// Mesures à enregistrer : tout de suite après un changement de référence ou de capacité,
    /// sinon seulement quand `periodic_due` (l'appelant espace les écritures).
    pub fn to_save(&mut self, periodic_due: bool) -> Option<ComponentBook> {
        if self.urgent || (self.dirty && periodic_due) {
            self.urgent = false;
            self.dirty = false;
            Some(self.book.clone())
        } else {
            None
        }
    }

    /// Un cycle : mesures, capacités, facteurs. `dt` en s de jeu (nul en pause).
    pub fn update(&mut self, plant: &Plant, settings: &Settings, dt: f64, clock: f64, alerts: &mut Vec<Alert>) -> Factors {
        let cs = &settings.components;
        if cs.recalibrate_seq != self.recalibrate_seq {
            self.recalibrate_seq = cs.recalibrate_seq;
            let book = &mut self.book;
            for l in book.sg_pumps.iter_mut().chain(book.turbines.iter_mut()).chain(book.primary_pumps.iter_mut()) {
                l.recalibrate();
            }
            book.dosing.recalibrate();
            book.filter.recalibrate();
            self.announced.clear();
            self.urgent = true;
            self.note(clock, Subsystem::Safety, text!("Composants : l'état actuel devient la référence (facteurs remis à ×1)"));
        }

        // --- Pompes secondaires : capacité annoncée, et eau entrée par % de vitesse.
        for i in 0..LOOPS {
            let l = &plant.loops[i];
            if !l.installed {
                continue;
            }
            let learned = &mut self.book.sg_pumps[i];
            if let Some((old, new)) = learned.capacity_seen(l.pump_capacity) {
                self.urgent = true;
                self.note(
                    clock,
                    Subsystem::SteamGen,
                    text!("Pompe secondaire {} : capacité {old:.0} → {new:.0} (amélioration ?) : le pilote adapte le PID du niveau", i + 1),
                );
            }
            let learned = &mut self.book.sg_pumps[i];
            if let (Some(speed), Some(inlet)) = (l.pump_speed, l.sg_inlet)
                && speed >= SG_MIN_SPEED
                && inlet > 0.0
                && dt > 0.0
            {
                self.urgent |= learned.learn(inlet / speed, dt);
                self.dirty = true;
            }
        }

        // --- Turbines : MW par % d'admission et par bar, une fois couplées.
        for i in 0..LOOPS {
            let l = &plant.loops[i];
            if !l.turbine_installed {
                continue;
            }
            let mw = l.generator_kw.map_or(0.0, |kw| kw / 1000.0);
            if let (Some(opening), Some(bar)) = (l.mscv_actual, l.sg_pressure)
                && l.coupled
                && opening >= TURBINE_MIN_OPENING
                && mw >= TURBINE_MIN_MW
                && bar >= TURBINE_MIN_BAR
                && dt > 0.0
            {
                self.urgent |= self.book.turbines[i].learn(mw / (opening * bar), dt);
                self.dirty = true;
            }
        }

        // --- Pompes primaires : capacité annoncée seulement.
        for i in 0..LOOPS {
            if !plant.primary[i].installed {
                continue;
            }
            if let Some((old, new)) = self.book.primary_pumps[i].capacity_seen(plant.primary[i].capacity) {
                self.urgent = true;
                let what = if cs.keep_primary_flow {
                    text!("le pilote garde le débit d'origine")
                } else if settings.primary.auto {
                    text!("le pilote en tient compte pour la vitesse de la pompe")
                } else {
                    text!("plus de débit à vitesse égale (rien à compenser)")
                };
                self.note(clock, Subsystem::Primary, text!("Pompe primaire {} : capacité {old:.0} → {new:.0} (amélioration ?) : {what}", i + 1));
            }
        }

        // --- Circulation du condenseur : capacité annoncée seulement. Sa référence est connue, elle ne dépend pas de la
        // première pompe vue.
        self.book.circulation.capacity_ref = Some(circulation::ORIGINAL_LPM);
        if let Some((old, new)) = self.book.circulation.capacity_seen(plant.circulation_capacity()) {
            self.urgent = true;
            let what = if cs.circulation.mode == Adapt::Measured {
                text!("le pilote en tient compte pour la vitesse de la pompe")
            } else {
                text!("le pilote garde ton réglage (carte « Composants améliorés »)")
            };
            self.note(
                clock,
                Subsystem::Condenser,
                text!("Pompe de circulation du condenseur : capacité {old:.0} → {new:.0} L/min : {what}"),
            );
        }

        // --- Bore : effet d'une injection (filtre arrêté) ou d'une dilution (injection arrêtée).
        let before = std::mem::replace(&mut self.last_ppm, plant.boron_ppm);
        if let Some(ppm) = plant.boron_ppm
            && dt > 0.0
        {
            let before = before.unwrap_or(ppm);
            let dosage = plant.boron_dosage_ordered.unwrap_or(0.0);
            let filter_cmd = plant.boron_filter_ordered.unwrap_or(0.0);
            let filter_runs = plant.filter_pump_status.is_none_or(pump_running);
            // Le temps que la pompe démarre, rien n'est injecté : il ne compte pas dans la mesure.
            let dosing_runs = plant.dosing_pump_status.is_none_or(pump_running);
            let dosing = (dosage > BORON_ON && dosing_runs).then_some(dosage);
            // À 1 %, le pilote cherche seulement si la pompe du filtre est allumée : rien à mesurer.
            let filtering = (filter_cmd > PUMP_MIN_ORDER && filter_runs).then_some(filter_cmd);
            // Injection : mesurée seulement sans filtration en même temps (sinon l'effet est mêlé).
            if filtering.is_some() {
                self.dosing_window = None;
            } else if let Some((delta, dose, on_s)) = BoronWindow::step(&mut self.dosing_window, dosing, before, ppm, dt)
                && delta > 0.0
                && dose > 0.0
            {
                self.urgent |= self.book.dosing.learn(delta / dose, on_s.max(BORON_MIN_WEIGHT_S));
                self.dirty = true;
            }
            if dosing.is_some() || ppm < FILTER_MIN_PPM {
                self.filter_window = None;
            } else if let Some((delta, dose, on_s)) =
                BoronWindow::step(&mut self.filter_window, filtering.map(|f| f * ppm), before, ppm, dt)
                && delta < 0.0
                && dose > 0.0
            {
                self.urgent |= self.book.filter.learn(-delta / dose, on_s.max(BORON_MIN_WEIGHT_S));
                self.dirty = true;
            }
        }

        // --- Facteurs en service.
        let b = &self.book;
        let f = Factors {
            sg_pumps: std::array::from_fn(|i| resolve(&cs.sg_pumps, b.sg_pumps[i].factor())),
            sg_flow_per_pct: std::array::from_fn(|i| b.sg_pumps[i].measured),
            turbines: std::array::from_fn(|i| resolve(&cs.turbines, b.turbines[i].factor())),
            primary_pumps: std::array::from_fn(|i| resolve(&cs.primary_pumps, b.primary_pumps[i].factor())),
            dosing: resolve(&cs.dosing, b.dosing.factor()),
            filter: resolve(&cs.filter, b.filter.factor()),
            circulation: resolve(&cs.circulation, b.circulation.factor()),
        };

        // --- Annonces : un facteur mesuré qui s'écarte nettement de ce qui a été annoncé.
        let mut changes = Vec::new();
        for i in 0..LOOPS {
            if plant.loops[i].installed && cs.sg_pumps.mode == Adapt::Measured {
                changes.push((text!("Pompe secondaire {}", i + 1), f.sg_pumps[i], Subsystem::SteamGen, text!("PID du niveau")));
            }
            if plant.loops[i].turbine_installed && cs.turbines.mode == Adapt::Measured {
                changes.push((text!("Turbine {}", i + 1), f.turbines[i], Subsystem::Turbine, text!("PID de puissance et de vitesse")));
            }
        }
        if cs.dosing.mode == Adapt::Measured {
            changes.push((text!("Pompe de dosage du bore"), f.dosing, Subsystem::Boron, text!("durée des injections")));
        }
        if cs.filter.mode == Adapt::Measured {
            changes.push((text!("Filtration du bore"), f.filter, Subsystem::Boron, text!("durée des dilutions")));
        }
        for (name, factor, sub, what) in changes {
            let last = self.announced.iter().find(|(n, _)| *n == name).map_or(1.0, |(_, f)| *f);
            if (factor / last - 1.0).abs() > NOTIFY_CHANGE {
                self.announced.retain(|(n, _)| *n != name);
                self.announced.push((name.clone(), factor));
                self.note(clock, sub, text!("{name} : effet mesuré ×{factor:.2} par rapport à la référence : {what} adapté"));
            }
        }

        // Annonces encore affichées.
        self.notes.retain(|(_, until)| clock <= *until);
        for (alert, _) in &self.notes {
            alerts.push(alert.clone());
        }

        self.report.rows = self.rows(plant, settings, &f);
        self.last_factors = f;
        f
    }

    /// Annonce affichée parmi les alertes (niveau info) pendant [`NOTE_S`], dès ce cycle.
    fn note(&mut self, clock: f64, subsystem: Subsystem, message: Text) {
        let alert = Alert { level: Level::Info, subsystem, message };
        self.notes.retain(|(a, _)| a.message != alert.message);
        self.notes.push((alert, clock + NOTE_S));
    }

    fn rows(&self, plant: &Plant, settings: &Settings, f: &Factors) -> Vec<ComponentRow> {
        let cs = &settings.components;
        let b = &self.book;
        let source = |a: &Adaptation, l: &Learned| -> Text {
            match a.mode {
                Adapt::Manual => text!("à la main"),
                Adapt::Off => text!("ignoré (réglages d'origine)"),
                Adapt::Measured => match (l.measured.zip(l.reference), l.capacity_ratio()) {
                    (Some(_), _) => text!("mesuré"),
                    (None, Some(_)) => text!("capacité annoncée par le jeu"),
                    (None, None) if l.measured.is_some() => text!("mesure en cours"),
                    _ => text!("pas encore mesuré"),
                },
            }
        };
        let num = |x: Option<f64>, digits: usize| x.map_or(Text::raw("—"), |v| Text::raw(significant(v, digits)));
        let capacity = |l: &Learned| match (l.capacity, l.capacity_ref) {
            (Some(c), Some(r)) => text!("capacité {c:.0} (réf. {r:.0})"),
            (Some(c), None) => text!("capacité {c:.0}"),
            _ => Text::default(),
        };
        let join = |parts: Vec<Text>| parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().joined(" · ");
        let mut rows = Vec::new();
        for i in 0..LOOPS {
            if !plant.loops[i].installed {
                continue;
            }
            let l = &b.sg_pumps[i];
            rows.push(ComponentRow {
                name: text!("Pompe secondaire {} (GV)", i + 1),
                detail: join(vec![
                    capacity(l),
                    text!("eau par % de vitesse {} (réf. {})", num(l.measured, 3), num(l.reference, 3)),
                ]),
                factor: f.sg_pumps[i],
                source: source(&cs.sg_pumps, l),
                adapts: text!("PID du niveau du GV"),
            });
        }
        for i in 0..LOOPS {
            if !plant.loops[i].turbine_installed {
                continue;
            }
            let l = &b.turbines[i];
            rows.push(ComponentRow {
                name: text!("Turbine {}", i + 1),
                detail: text!("MW par % d'admission et par bar {} (réf. {})", num(l.measured, 3), num(l.reference, 3)),
                factor: f.turbines[i],
                source: source(&cs.turbines, l),
                adapts: text!("PID de puissance et de vitesse"),
            });
        }
        for i in 0..LOOPS {
            if !plant.primary[i].installed {
                continue;
            }
            let l = &b.primary_pumps[i];
            rows.push(ComponentRow {
                name: text!("Pompe primaire {}", i + 1),
                detail: capacity(l),
                factor: f.primary_pumps[i],
                source: source(&cs.primary_pumps, l),
                adapts: if cs.keep_primary_flow {
                    text!("vitesse visée (débit d'origine gardé)")
                } else if settings.primary.auto {
                    text!("vitesse de la pompe, selon son débit")
                } else {
                    text!("rien (plus de débit ne gêne pas la régulation)")
                },
            });
        }
        rows.push(ComponentRow {
            name: text!("Dosage du bore"),
            detail: text!("ppm par g/min et par s {} (réf. {})", num(b.dosing.measured, 3), num(b.dosing.reference, 3)),
            factor: f.dosing,
            source: source(&cs.dosing, &b.dosing),
            adapts: text!("durée des à-coups d'injection"),
        });
        rows.push(ComponentRow {
            name: text!("Filtration du bore"),
            detail: text!("bore retiré par % et par s {} (réf. {})", num(b.filter.measured, 3), num(b.filter.reference, 3)),
            factor: f.filter,
            source: source(&cs.filter, &b.filter),
            adapts: text!("durée des à-coups de dilution"),
        });
        rows.push(ComponentRow {
            name: text!("Circulation du condenseur"),
            detail: capacity(&b.circulation),
            factor: f.circulation,
            source: source(&cs.circulation, &b.circulation),
            adapts: text!("vitesse de la pompe et PID de la température du condenseur"),
        });
        rows.push(ComponentRow {
            name: text!("Barres de contrôle"),
            detail: text!("effet appris en marche par le modèle du cœur (position d'allumage, sensibilité au bore) : rien à régler"),
            factor: 1.0,
            source: text!("modèle du cœur"),
            adapts: text!("chaleur demandée traduite en position des barres"),
        });
        rows
    }
}

/// Nombre avec `digits` chiffres significatifs (les mesures sont en unités du jeu, de tailles variées).
pub fn significant(v: f64, digits: usize) -> String {
    if v == 0.0 || !v.is_finite() {
        return v.to_string();
    }
    let magnitude = v.abs().log10().floor() as i32;
    let decimals = (digits as i32 - 1 - magnitude).max(0) as usize;
    format!("{v:.decimals$}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_premiere_mesure_sure_devient_la_reference() {
        let mut l = Learned::default();
        for _ in 0..50 {
            assert!(!l.learn(9.0, 1.0));
        }
        assert_eq!(l.reference, None, "pas de référence avant {CONFIDENT_S} s de mesure");
        assert_eq!(l.factor(), None);
        let mut taken = false;
        for _ in 0..10 {
            taken |= l.learn(9.0, 1.0);
        }
        assert!(taken);
        assert_eq!(l.reference, Some(9.0));
        assert_eq!(l.factor(), Some(1.0));
        // Composant deux fois plus fort : le facteur rejoint 2 en quelques constantes de temps.
        for _ in 0..200 {
            l.learn(18.0, 1.0);
        }
        assert!((l.factor().unwrap() - 2.0).abs() < 0.01, "{:?}", l.factor());
    }

    #[test]
    fn une_capacite_qui_change_adapte_tout_de_suite() {
        let mut l = Learned::default();
        assert_eq!(l.capacity_seen(Some(90.0)), None);
        for _ in 0..70 {
            l.learn(9.0, 1.0);
        }
        assert_eq!(l.factor(), Some(1.0));
        assert_eq!(l.capacity_seen(Some(90.0)), None);
        assert_eq!(l.capacity_seen(Some(135.0)), Some((90.0, 135.0)));
        assert!((l.factor().unwrap() - 1.5).abs() < 1e-9, "sans attendre la mesure : {:?}", l.factor());
    }

    #[test]
    fn sans_mesure_la_capacite_donne_le_facteur_et_la_reference_en_tient_compte() {
        let mut l = Learned::default();
        l.capacity_seen(Some(90.0));
        l.capacity_seen(Some(180.0));
        assert_eq!(l.factor(), Some(2.0), "capacité doublée");
        // La première mesure arrive avec la pompe déjà améliorée : la référence est ramenée à la
        // pompe d'origine, le facteur reste 2.
        for _ in 0..70 {
            l.learn(18.0, 1.0);
        }
        assert_eq!(l.reference, Some(9.0));
        assert_eq!(l.factor(), Some(2.0));
    }

    #[test]
    fn le_facteur_est_borne() {
        let l = Learned { reference: Some(1.0), measured: Some(100.0), ..Default::default() };
        assert_eq!(l.factor(), Some(MAX_FACTOR));
        let l = Learned { reference: Some(1.0), measured: Some(0.001), ..Default::default() };
        assert_eq!(l.factor(), Some(MIN_FACTOR));
    }

    #[test]
    fn reglage_du_joueur_mesure_main_ou_ignore() {
        let measured = Some(2.0);
        assert_eq!(resolve(&Adaptation { mode: Adapt::Measured, factor: 3.0 }, measured), 2.0);
        assert_eq!(resolve(&Adaptation { mode: Adapt::Measured, factor: 3.0 }, None), 1.0);
        assert_eq!(resolve(&Adaptation { mode: Adapt::Manual, factor: 3.0 }, measured), 3.0);
        assert_eq!(resolve(&Adaptation { mode: Adapt::Manual, factor: 50.0 }, measured), MAX_FACTOR);
        assert_eq!(resolve(&Adaptation { mode: Adapt::Off, factor: 3.0 }, measured), 1.0);
    }

    #[test]
    fn fenetre_du_bore_sur_un_a_coup() {
        let mut w = None;
        // À-coup de 5 s à 20 g/min, +4 ppm, puis 10 s d'attente.
        let mut ppm = 500.0;
        let mut out = None;
        for step in 0..40 {
            // Comme dans le jeu : la lecture qui montre l'injection montre déjà le bore monté.
            let before = ppm;
            let on = (step < 10).then_some(20.0);
            if on.is_some() {
                ppm += 0.4;
            }
            if let Some(done) = BoronWindow::step(&mut w, on, before, ppm, 0.5) {
                out = Some(done);
                break;
            }
        }
        let (delta, dose, on_s) = out.expect("fenêtre fermée après l'attente");
        assert!((delta - 4.0).abs() < 1e-9);
        assert!((dose - 100.0).abs() < 1e-9, "20 g/min × 5 s");
        assert!((on_s - 5.0).abs() < 1e-9);
    }

    #[test]
    fn le_fichier_garde_les_mesures() {
        let dir = std::env::temp_dir().join(format!("nucleares_composants_{}", std::process::id()));
        let mut book = ComponentBook::default();
        book.sg_pumps[1] = Learned { reference: Some(9.0), measured: Some(13.5), capacity_ref: Some(90.0), capacity: Some(135.0), measured_s: 99.0 };
        book.save(&dir).unwrap();
        let (back, warning) = ComponentBook::load(&dir);
        assert_eq!(warning, None);
        assert_eq!(back.sg_pumps[1].factor(), Some(1.5));
        assert_eq!(back.sg_pumps[1].measured_s, 0.0, "le temps de mesure n'est pas enregistré");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(significant(0.079_512, 3), "0.0795");
        assert_eq!(significant(9.0, 3), "9.00");
        assert_eq!(significant(1234.4, 3), "1234");
    }
}
