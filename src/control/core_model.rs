//! Modèle du cœur appris en marche : où il s'allume, et combien il chauffe par % de barres.
//!
//! Dans le jeu (code lu le 2026-12-17, en lecture seule), CORE_FACTOR, la chaleur produite à chaque
//! cycle de fission (~0,8 s de jeu), ne dépend que de la position des barres et de la chimie, sans
//! aucune inertie :
//!
//! ```text
//! CORE_FACTOR = pente × chimie × (extraction − extraction d'allumage), nul en dessous
//! chimie      = (1 − bore / 3500) × (1 − poids_xénon × xénon % / 100) × (1 − poids_iode × iode % / 100)
//! ```
//!
//! Les barres absorbent un nombre fixe de particules par cycle : la position où le cœur s'allume ne
//! dépend pas du bore (96,5 % d'insertion chez l'auteur), le bore, le xénon et l'iode ne changent que
//! la pente (0,73 de CORE_FACTOR par % à 705 ppm, 0,91 sans bore). Poids du xénon et de l'iode :
//! 1,25 et 0,5 en difficulté Normale ou plus facile, 1,6 et 0 en Avancée (GAME_DIFFICULTY ≥ 2).
//!
//! Le pilote apprend les deux nombres en regardant le jeu, même quand le cœur est sur OFF : chaque
//! fois que les barres restent immobiles quelques secondes, le point (position, CORE_FACTOR) affine
//! le modèle. Un point proche de l'allumage règle la position d'allumage ; deux points écartés, ou un
//! point loin de l'allumage, règlent la pente. Le modèle est gardé dans `data/modele_coeur.json`
//! d'un lancement à l'autre, avec l'historique des derniers allumages : l'usure des barres et du
//! combustible déplace lentement la position d'allumage, le modèle la suit.
//!
//! Le régulateur des barres ([`super::reactor`]) raisonne en chaleur demandée (CORE_FACTOR) et le
//! modèle la traduit en position : le même réglage marche avec ou sans bore, avec ou sans xénon.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::lang::tr;
use super::phase::SHUTDOWN_EXTRACTION;
use super::plant::Plant;
use super::settings::Settings;

/// Fichier du modèle, dans le dossier `data/`.
pub const MODEL_FILE: &str = "modele_coeur.json";
/// Valeurs de départ, mesurées dans la partie de l'auteur le 2026-12-17 (705 ppm, cœur froid) :
/// allumage à 96,46 % d'insertion, 0,73 de CORE_FACTOR par % à 705 ppm (0,914 sans bore).
pub const DEFAULT_ONSET_EXTRACTION: f64 = 3.54;
pub const DEFAULT_SLOPE_UNIT: f64 = 0.914;
/// Bore qui absorberait tout (_BORO_ABSORCION_POR_UNIDAD du jeu), ppm.
pub const BORON_WORTH_PPM: f64 = 3500.0;
/// CORE_FACTOR au-delà duquel le cœur est « allumé » (réactif, lueur bleue sur la caméra).
pub const LIT: f64 = 0.02;
/// Barres immobiles depuis ce temps : CORE_FACTOR correspond à leur position (2 cycles et la lecture).
const STILL_S: f64 = 2.5;
/// Un point immobile est pris en compte au plus une fois par cet intervalle (s de jeu).
const SAMPLE_EVERY_S: f64 = 4.0;
/// Un point à moins de cette distance de l'allumage (% d'extraction) règle la position d'allumage :
/// une erreur sur la pente n'y pèse presque pas.
const NEAR: f64 = 1.0;
/// Un point à plus de cette distance de l'allumage règle la pente à lui seul : une erreur sur la
/// position d'allumage n'y pèse presque pas. Entre les deux, seules les paires de points comptent.
const FAR: f64 = 4.0;
/// Deux points écartés d'au moins cette distance (%) règlent la pente.
const PAIR_MIN: f64 = 0.4;
/// Âge maximal du point précédent pour régler la pente avec une paire (s de jeu).
const PAIR_MAX_AGE_S: f64 = 900.0;
/// Bornes de vraisemblance du modèle.
const ONSET_RANGE: (f64, f64) = (0.5, 30.0);
const SLOPE_RANGE: (f64, f64) = (0.1, 5.0);
/// Un cœur éteint plus loin que l'allumage prévu ne le corrige que de cette distance au plus (%) :
/// au-delà c'est une anomalie (combustible retiré…), pas une mesure.
const OFF_CORRECTION_MAX: f64 = 3.0;
/// Allumages gardés dans l'historique.
const MAX_STARTS: usize = 20;
/// Le cœur doit être resté éteint ce temps pour qu'un allumage compte comme un démarrage (s).
const OFF_BEFORE_START_S: f64 = 30.0;

/// Chimie du cœur, d'après les mesures du jeu.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Chemistry {
    pub ppm: f64,
    /// Xénon et iode, en % (CORE_XENON_CUMULATIVE, CORE_IODINE_CUMULATIVE).
    pub xenon: f64,
    pub iodine: f64,
    /// Difficulté avancée (GAME_DIFFICULTY ≥ 2).
    pub advanced: bool,
}

impl Chemistry {
    pub fn of(plant: &Plant) -> Self {
        Self {
            ppm: plant.boron_ppm.unwrap_or(0.0).max(0.0),
            xenon: plant.xenon.unwrap_or(0.0).max(0.0),
            iodine: plant.iodine.unwrap_or(0.0).max(0.0),
            advanced: plant.difficulty.is_some_and(|d| d >= 2.0),
        }
    }

    /// Part des particules laissée par le bore, le xénon et l'iode (1 = rien n'absorbe).
    pub fn factor(&self) -> f64 {
        let (xenon_weight, iodine_weight) = if self.advanced { (1.6, 0.0) } else { (1.25, 0.5) };
        (1.0 - self.ppm / BORON_WORTH_PPM).clamp(0.0, 1.0)
            * (1.0 - xenon_weight * self.xenon / 100.0).clamp(0.0, 1.0)
            * (1.0 - iodine_weight * self.iodine / 100.0).clamp(0.0, 1.0)
    }

    /// Bore qui donnerait le facteur `chem` avec le xénon et l'iode actuels (ppm, ≥ 0).
    pub fn ppm_for(&self, chem: f64) -> f64 {
        let others = Self { ppm: 0.0, ..*self }.factor().max(1e-6);
        (BORON_WORTH_PPM * (1.0 - chem / others)).max(0.0)
    }
}

/// Un allumage du cœur vu par le pilote.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StartRecord {
    /// Date et heure locales.
    pub date: String,
    /// Bore (ppm), xénon et iode (%) au moment de l'allumage.
    pub ppm: f64,
    pub xenon: f64,
    pub iodine: f64,
    /// Extraction (%) où le cœur s'est allumé (100 − insertion affichée par le jeu).
    pub onset_extraction: f64,
    /// CORE_FACTOR par % de barres à cette chimie : la sensibilité des barres ce jour-là.
    pub slope: f64,
}

/// Ce que le pilote sait du cœur, enregistré dans `data/modele_coeur.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoreModel {
    /// Extraction (%) où le cœur s'allume : 3,54 % = 96,46 % d'insertion.
    pub onset_extraction: f64,
    /// CORE_FACTOR par % d'extraction au-delà de l'allumage, sans bore, xénon ni iode.
    pub slope_unit: f64,
    /// Mesures prises en compte pour l'allumage et pour la pente (0 = valeurs de départ).
    pub onset_samples: u32,
    pub slope_samples: u32,
    /// Derniers allumages du cœur (le plus récent à la fin).
    pub starts: Vec<StartRecord>,
}

impl Default for CoreModel {
    fn default() -> Self {
        Self {
            onset_extraction: DEFAULT_ONSET_EXTRACTION,
            slope_unit: DEFAULT_SLOPE_UNIT,
            onset_samples: 0,
            slope_samples: 0,
            starts: Vec::new(),
        }
    }
}

impl CoreModel {
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(MODEL_FILE)
    }

    /// Charge le modèle enregistré ; valeurs de départ si le fichier n'existe pas ou est illisible.
    pub fn load(data_dir: &Path) -> (Self, Option<String>) {
        let path = Self::path(data_dir);
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<CoreModel>(&text) {
                Ok(mut model) => {
                    model.sanitize();
                    (model, None)
                }
                Err(e) => (Self::default(), Some(tr!("{} illisible ({e}) : modèle du cœur à réapprendre", path.display()))),
            },
            Err(_) => (Self::default(), None),
        }
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(Self::path(data_dir), text).map_err(|e| e.to_string())
    }

    fn sanitize(&mut self) {
        if !self.onset_extraction.is_finite() {
            self.onset_extraction = DEFAULT_ONSET_EXTRACTION;
        }
        if !self.slope_unit.is_finite() {
            self.slope_unit = DEFAULT_SLOPE_UNIT;
        }
        self.onset_extraction = self.onset_extraction.clamp(ONSET_RANGE.0, ONSET_RANGE.1);
        self.slope_unit = self.slope_unit.clamp(SLOPE_RANGE.0, SLOPE_RANGE.1);
        let excess = self.starts.len().saturating_sub(MAX_STARTS);
        self.starts.drain(..excess);
    }
}

/// Le modèle, à la chimie du moment : ce dont le régulateur des barres a besoin à chaque cycle.
#[derive(Debug, Clone, PartialEq)]
pub struct CoreView {
    /// Extraction (%) où le cœur s'allume.
    pub onset: f64,
    /// CORE_FACTOR par % d'extraction, à la chimie actuelle.
    pub slope: f64,
    /// Facteur de chimie actuel (1 = ni bore, ni xénon, ni iode).
    pub chem: f64,
    pub chemistry: Chemistry,
    /// Au moins un allumage mesuré (sinon : valeurs de départ).
    pub learned: bool,
    /// CORE_FACTOR lu dans le jeu (`None` si le jeu ne le donne pas).
    pub factor: Option<f64>,
    /// Dernier allumage noté.
    pub last_start: Option<StartRecord>,
    /// Pente sans chimie (pour l'affichage).
    pub slope_unit: f64,
}

impl Default for CoreView {
    fn default() -> Self {
        let model = CoreModel::default();
        Self {
            onset: model.onset_extraction,
            slope: model.slope_unit,
            chem: 1.0,
            chemistry: Chemistry::default(),
            learned: false,
            factor: None,
            last_start: None,
            slope_unit: model.slope_unit,
        }
    }
}

impl CoreView {
    /// CORE_FACTOR attendu à cette extraction, signé : négatif sous la position d'allumage (le cœur
    /// est alors éteint ; la valeur dit de combien il faudrait ressortir les barres).
    pub fn signed_factor_at(&self, extraction: f64) -> f64 {
        self.slope * (extraction - self.onset)
    }

    /// Extraction qui donne `factor` (sous la position d'allumage si `factor` est négatif).
    pub fn extraction_for(&self, factor: f64) -> f64 {
        self.onset + factor / self.slope.max(1e-3)
    }

    /// Le cœur est allumé (CORE_FACTOR lu au-dessus du seuil).
    pub fn lit(&self) -> Option<bool> {
        self.factor.map(|f| f > LIT)
    }
}

/// Apprend le modèle à chaque lecture.
#[derive(Debug, Default)]
pub struct CoreTracker {
    model: CoreModel,
    reset_seq: u64,
    last_ext: Option<f64>,
    /// Barres immobiles depuis (s de jeu).
    still_for: f64,
    /// Dernier point pris en compte (horloge).
    last_sample: Option<f64>,
    /// Dernier point allumé immobile : extraction, CORE_FACTOR ÷ chimie, horloge.
    last_lit: Option<(f64, f64, f64)>,
    /// Le cœur est éteint depuis (horloge), et un allumage attend d'être noté.
    off_since: Option<f64>,
    pending_start: bool,
    was_lit: bool,
    dirty: bool,
    urgent: bool,
    file_message: Option<String>,
    view: CoreView,
}

impl CoreTracker {
    pub fn with_model(model: CoreModel) -> Self {
        let mut tracker = Self { model, ..Self::default() };
        tracker.view = tracker.view_for(Chemistry::default(), None);
        tracker
    }

    pub fn model(&self) -> &CoreModel {
        &self.model
    }

    pub fn view(&self) -> &CoreView {
        &self.view
    }

    pub fn file_message(&self) -> Option<&str> {
        self.file_message.as_deref()
    }

    pub fn set_file_message(&mut self, message: Option<String>) {
        self.file_message = message;
    }

    /// Modèle à enregistrer : tout de suite après un allumage ou un oubli, sinon seulement quand
    /// `periodic_due` (l'appelant espace les écritures).
    pub fn to_save(&mut self, periodic_due: bool) -> Option<CoreModel> {
        if self.urgent || (self.dirty && periodic_due) {
            self.urgent = false;
            self.dirty = false;
            Some(self.model.clone())
        } else {
            None
        }
    }

    fn view_for(&self, chemistry: Chemistry, factor: Option<f64>) -> CoreView {
        let chem = chemistry.factor();
        CoreView {
            onset: self.model.onset_extraction,
            slope: (self.model.slope_unit * chem).max(1e-3),
            chem,
            chemistry,
            learned: self.model.onset_samples > 0,
            factor,
            last_start: self.model.starts.last().cloned(),
            slope_unit: self.model.slope_unit,
        }
    }

    /// Une lecture. `dt` en s de jeu (nul en pause : rien n'est appris).
    pub fn update(&mut self, plant: &Plant, settings: &Settings, dt: f64, clock: f64) -> &CoreView {
        let r = &settings.rods;
        if r.model_reset_seq != self.reset_seq {
            self.reset_seq = r.model_reset_seq;
            self.model = CoreModel::default();
            self.last_lit = None;
            self.urgent = true;
        }
        let chemistry = Chemistry::of(plant);
        if r.learn_model && dt > 0.0 {
            self.learn(plant, chemistry, dt, clock);
        }
        self.view = self.view_for(chemistry, plant.core_factor);
        &self.view
    }

    fn learn(&mut self, plant: &Plant, chemistry: Chemistry, dt: f64, clock: f64) {
        let (Some(ext), Some(cf)) = (plant.rods_extraction, plant.core_factor) else {
            self.last_ext = None;
            return;
        };
        if self.last_ext.is_some_and(|last| (ext - last).abs() < 0.02) {
            self.still_for += dt;
        } else {
            self.still_for = 0.0;
        }
        self.last_ext = Some(ext);
        let chem = chemistry.factor();
        let lit = cf > LIT;

        // Allumages : le cœur était éteint depuis un moment et s'allume.
        if lit && !self.was_lit && self.off_since.is_some_and(|since| clock - since >= OFF_BEFORE_START_S) {
            self.pending_start = true;
        }
        if lit {
            self.off_since = None;
        } else if self.off_since.is_none() {
            self.off_since = Some(clock);
        }
        if lit && !self.was_lit && chem > 0.05 {
            // Premier cycle allumé : les barres passent la position d'allumage. Si elles bougent
            // lentement (approche fine), le point est déjà bon ; on corrige tout de suite la
            // position d'allumage pour que le régulateur parte du bon endroit.
            let m = &mut self.model;
            let guess = ext - cf / chem / m.slope_unit;
            if (guess - m.onset_extraction).abs() <= OFF_CORRECTION_MAX && ext - guess <= NEAR {
                m.onset_extraction = guess.clamp(ONSET_RANGE.0, ONSET_RANGE.1);
                self.dirty = true;
            }
        }
        self.was_lit = lit;

        let due = self.last_sample.is_none_or(|t| clock - t >= SAMPLE_EVERY_S);
        if self.still_for < STILL_S || !due || chem <= 0.05 {
            return;
        }
        self.last_sample = Some(clock);
        let m = &mut self.model;
        if lit {
            let y = cf / chem;
            let dist = y / m.slope_unit;
            if dist <= NEAR {
                // Près de l'allumage : la pente compte peu, le point donne la position d'allumage.
                let alpha = if m.onset_samples == 0 { 1.0 } else { 0.5 };
                let onset = ext - dist;
                m.onset_extraction = (m.onset_extraction + alpha * (onset - m.onset_extraction)).clamp(ONSET_RANGE.0, ONSET_RANGE.1);
                m.onset_samples = m.onset_samples.saturating_add(1);
            } else if dist >= FAR {
                // Loin de l'allumage : le point donne la pente.
                let slope = y / (ext - m.onset_extraction);
                if slope.is_finite() && (SLOPE_RANGE.0..=SLOPE_RANGE.1).contains(&slope) {
                    let alpha = if m.slope_samples == 0 { 0.5 } else { 0.2 };
                    m.slope_unit += alpha * (slope - m.slope_unit);
                    m.slope_samples = m.slope_samples.saturating_add(1);
                }
            }
            if let Some((e0, y0, t0)) = self.last_lit
                && (ext - e0).abs() >= PAIR_MIN
                && clock - t0 <= PAIR_MAX_AGE_S
            {
                // Deux points écartés : la pente, quelle que soit la position d'allumage.
                let slope = (y - y0) / (ext - e0);
                if slope.is_finite() && (SLOPE_RANGE.0..=SLOPE_RANGE.1).contains(&slope) {
                    let alpha = if m.slope_samples == 0 { 0.5 } else { 0.3 };
                    m.slope_unit += alpha * (slope - m.slope_unit);
                    m.slope_samples = m.slope_samples.saturating_add(1);
                }
            }
            self.last_lit = Some((ext, y, clock));
            self.dirty = true;
            if self.pending_start {
                self.pending_start = false;
                let record = StartRecord {
                    date: crate::telemetry::journal::local_now().display(),
                    ppm: chemistry.ppm,
                    xenon: chemistry.xenon,
                    iodine: chemistry.iodine,
                    onset_extraction: m.onset_extraction,
                    slope: m.slope_unit * chem,
                };
                m.starts.push(record);
                let excess = m.starts.len().saturating_sub(MAX_STARTS);
                m.starts.drain(..excess);
                self.urgent = true;
            }
        } else if ext > SHUTDOWN_EXTRACTION + 0.5 && ext > m.onset_extraction && ext <= m.onset_extraction + OFF_CORRECTION_MAX {
            // Cœur éteint plus loin que l'allumage prévu : l'allumage est au moins ici.
            m.onset_extraction = (ext + 0.02).clamp(ONSET_RANGE.0, ONSET_RANGE.1);
            self.dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plant(ext: f64, cf: f64, ppm: f64) -> Plant {
        Plant {
            rods_extraction: Some(ext),
            rods_game: Some(100.0 - ext),
            core_factor: Some(cf),
            boron_ppm: Some(ppm),
            xenon: Some(0.0),
            iodine: Some(0.0),
            difficulty: Some(1.0),
            ..Plant::default()
        }
    }

    /// CORE_FACTOR du « vrai » cœur de l'essai : allumage 4,0 % d'extraction, pente 0,8.
    fn truth(ext: f64, ppm: f64) -> f64 {
        0.8 * (1.0 - ppm / BORON_WORTH_PPM) * (ext - 4.0).max(0.0)
    }

    fn hold(tracker: &mut CoreTracker, settings: &Settings, clock: &mut f64, ext: f64, ppm: f64, seconds: f64) {
        let mut t = 0.0;
        while t < seconds {
            tracker.update(&plant(ext, truth(ext, ppm), ppm), settings, 0.25, *clock);
            *clock += 0.25;
            t += 0.25;
        }
    }

    #[test]
    fn la_chimie_suit_le_code_du_jeu() {
        let normal = Chemistry { ppm: 700.0, xenon: 10.0, iodine: 20.0, advanced: false };
        assert!((normal.factor() - 0.8 * 0.875 * 0.9).abs() < 1e-9);
        let advanced = Chemistry { advanced: true, ..normal };
        assert!((advanced.factor() - 0.8 * 0.84).abs() < 1e-9);
        assert!((normal.ppm_for(normal.factor()) - 700.0).abs() < 1e-6);
    }

    #[test]
    fn le_modele_apprend_l_allumage_puis_la_pente() {
        let settings = Settings::default();
        let mut tracker = CoreTracker::default();
        let mut clock = 0.0;
        // Cœur éteint à 3 % : rien à corriger (l'allumage prévu est à 3,54 %).
        hold(&mut tracker, &settings, &mut clock, 3.0, 700.0, 40.0);
        assert_eq!(tracker.model().onset_samples, 0);
        // Cœur toujours éteint à 3,8 % : l'allumage est au moins là.
        hold(&mut tracker, &settings, &mut clock, 3.8, 700.0, 10.0);
        assert!(tracker.model().onset_extraction >= 3.8);
        // Allumé à 4,2 % : l'allumage est trouvé à 4,0 % près.
        hold(&mut tracker, &settings, &mut clock, 4.2, 700.0, 10.0);
        let m = tracker.model().clone();
        assert!((m.onset_extraction - 4.0).abs() < 0.05, "allumage {:.3}", m.onset_extraction);
        assert_eq!(m.starts.len(), 1, "un démarrage noté");
        assert!(tracker.to_save(false).is_some(), "enregistré tout de suite après un allumage");
        // Deux points écartés : la pente (0,8 sans bore).
        hold(&mut tracker, &settings, &mut clock, 5.2, 700.0, 10.0);
        hold(&mut tracker, &settings, &mut clock, 6.5, 700.0, 30.0);
        hold(&mut tracker, &settings, &mut clock, 30.0, 700.0, 60.0);
        let m = tracker.model();
        assert!((m.slope_unit - 0.8).abs() < 0.03, "pente {:.3}", m.slope_unit);
        assert!((m.onset_extraction - 4.0).abs() < 0.05);
        // La vue tient compte du bore : 0,8 × (1 − 700/3500) = 0,64 par %.
        let view = tracker.view();
        assert!((view.slope - 0.64).abs() < 0.03);
        assert!((view.extraction_for(0.64) - 5.0).abs() < 0.06);
    }

    #[test]
    fn un_coeur_sans_combustible_ne_fausse_pas_le_modele() {
        let settings = Settings::default();
        let mut tracker = CoreTracker::default();
        let mut clock = 0.0;
        let mut t = 0.0;
        while t < 30.0 {
            tracker.update(&plant(50.0, 0.0, 0.0), &settings, 0.25, clock);
            clock += 0.25;
            t += 0.25;
        }
        assert_eq!(tracker.model().onset_extraction, DEFAULT_ONSET_EXTRACTION);
    }

    #[test]
    fn oublier_le_modele() {
        let mut settings = Settings::default();
        let mut tracker = CoreTracker::default();
        let mut clock = 0.0;
        hold(&mut tracker, &settings, &mut clock, 4.2, 0.0, 10.0);
        assert!(tracker.model().onset_samples > 0);
        settings.rods.reset_model();
        tracker.update(&plant(4.2, truth(4.2, 0.0), 0.0), &settings, 0.0, clock);
        assert_eq!(*tracker.model(), CoreModel::default());
    }

    #[test]
    fn le_modele_se_relit() {
        let dir = std::env::temp_dir().join(format!("modele_coeur_test_{}", std::process::id()));
        let model = CoreModel {
            onset_extraction: 4.2,
            slope_unit: 0.7,
            onset_samples: 3,
            slope_samples: 2,
            starts: vec![StartRecord { ppm: 700.0, onset_extraction: 4.2, slope: 0.56, ..StartRecord::default() }],
        };
        model.save(&dir).unwrap();
        let (back, message) = CoreModel::load(&dir);
        assert_eq!(back, model);
        assert!(message.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
