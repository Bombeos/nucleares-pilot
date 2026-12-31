//! État des composants : ce que leur usure annonce, quand s'en occuper, et s'il faut pour cela arrêter la
//! centrale, un seul circuit, ou rien du tout.
//!
//! Les seuils sont ceux du jeu (code lu le 2026-12-29, en lecture seule). Il colore une usure en jaune à 50 %
//! et en rouge à 90 %, une intégrité en jaune sous 90 % et en rouge sous 50 %. Quelques composants n'attendent
//! pas aussi longtemps :
//!
//! | Composant | Ce que fait le jeu | À prévoir | Sans attendre |
//! |---|---|---|---|
//! | Pompes primaires et de circulation | au-dessus de 70 %, une panne tirée au sort peut les arrêter | 50 % | 70 % |
//! | Chauffage du pressuriseur | au-dessus de 70 %, perd 0,01 % d'intégrité par minute : détruit en 167 h | 50 % | 70 % |
//! | Pompe à vide | au-dessus de 50 %, perd 0,02 % d'intégrité par minute : détruite en 83 h | 30 % | 50 % |
//! | Éjecteurs | au-dessus de 50 %, perdent 0,1 % d'intégrité par minute : détruits en 17 h | 30 % | 50 % |
//! | Cœur (intégrité) | sous 98 % il perd sa chaleur, sous 95 % sa radioactivité sort | 98 % | 95 % |
//!
//! Les barres de contrôle ne se réparent pas, elles se changent. Une cellule neuve émet 100 particules, huit
//! barres neuves à fond en absorbent 104 : sous 96 % de leur état neuf, elles ne l'éteignent plus. L'API ne
//! donne pas cet état : il vient des sauvegardes du jeu ([`super::savegame`]). Elle donne le nombre de barres
//! posées : le pilote voit donc le joueur les changer, et oublie ce qu'il savait des anciennes.
//!
//! Rien ici ne commande quoi que ce soit : le pilote conseille, le joueur décide.

use std::collections::{BTreeMap, VecDeque};

use super::cells::{Curve, FULL_CELL, Layout};
use super::core_model::{CoreView, LIT};
use super::maintenance::{self as upkeep, Job};
use super::plant::{BANKS, FUEL_BAYS, LOOPS, Plant};
use super::savegame::{ROD_CYCLES, SaveNote, SavedRods, day_and_time};
use super::settings::{MaintenanceTarget, Subsystem};
use super::wear::{Part, SERVICEABLE_WEAR, Wear, WearReport};
use crate::lang::{Text, text};

/// Particules que huit barres neuves, à fond, absorbent.
const NEW_RODS: f64 = 104.0;
/// État des barres (%) sous lequel elles n'éteignent plus une cellule neuve.
const RODS_FRESH: f64 = 100.0 * FULL_CELL / NEW_RODS;
/// État des barres (%) sous lequel il faut penser à les changer : deux jours et demi de marche plus tôt.
const RODS_PLAN: f64 = 97.6;
/// Ce qu'une barre perd en un jour de marche (%) : un cycle par minute.
const RODS_LOSS_PER_DAY: f64 = 1440.0 * 100.0 / ROD_CYCLES;

/// Barres enfoncées à fond : pas plus sorties que cela (%).
const RODS_IN: f64 = 0.05;
/// Le cœur doit rester allumé ce temps (min de jeu, l'horloge du jeu les compte entières) barres à fond.
const LIT_MIN: f64 = 2.0;

/// Une sauvegarde plus vieille que cela (min de jeu) n'apprend plus rien ; le jeu en fait une par jour.
const SAVE_MAX_AGE_MIN: f64 = 3.0 * 1440.0;
/// L'horloge du jeu n'avance pas d'autant (min) entre deux lectures d'une même partie.
const CLOCK_JUMP_MIN: f64 = 30.0;
/// Autant de composants changent d'un coup : le jeu vient de refaire tout le rapport.
const FULL_ANALYSIS: usize = 3;
/// Un rapport de cet âge (min) est à refaire.
const OLD_REPORT_MIN: f64 = 1440.0;

/// La vitesse d'usure est mesurée sur les dernières analyses, écartées d'au moins tant (min), et sur au moins
/// tant d'usure (%) : le jeu arrondit celle de certains composants.
const PACE_POINTS: usize = 4;
const PACE_SPAN_MIN: f64 = 60.0;
const PACE_WORN: f64 = 1.0;
/// Au-delà (h de jeu), le temps restant n'apprend rien.
const FORECAST_MAX_H: f64 = 60.0 * 24.0;

/// Où en est un composant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grade {
    #[default]
    Unknown,
    Good,
    /// Le jeu accepte déjà l'entretien, rien ne presse.
    Serviceable,
    /// L'entretien est à prévoir.
    Plan,
    /// À faire sans attendre.
    Stop,
}

/// Ce qu'il faut arrêter pour l'entretien d'un composant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stoppage {
    Plant,
    Loop(usize),
    /// Lui seul.
    Nothing,
}

/// Partie du tableau où ranger un composant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Core,
    Loop(usize),
    Condenser,
    Boron,
    Power,
    Water,
}

impl Part {
    pub fn group(self) -> Group {
        match self {
            Part::Core | Part::Rods | Part::RodPump(_) | Part::Pressurizer | Part::Heaters => Group::Core,
            Part::PrimaryPump(i) | Part::SteamGen(i) | Part::SgPump(i) | Part::Turbine(i) | Part::Alternator(i) => Group::Loop(i),
            Part::Condenser | Part::CirculationPump | Part::VacuumPump | Part::Ejectors | Part::MakeupPump => Group::Condenser,
            Part::DosingPump | Part::FilterPump | Part::CleaningPump | Part::IonColumn => Group::Boron,
            Part::Bank(_) | Part::Transformer(_) | Part::Diesel(_) | Part::Cables => Group::Power,
            Part::FillPump(_) | Part::Tanks | Part::Valves => Group::Water,
        }
    }

    /// Élément de la centrale dont il fait partie.
    pub fn subsystem(self) -> Subsystem {
        match self {
            Part::Core | Part::Rods | Part::RodPump(_) => Subsystem::Rods,
            Part::Pressurizer | Part::Heaters => Subsystem::Pressurizer,
            Part::PrimaryPump(_) | Part::FillPump(_) | Part::Tanks | Part::Valves => Subsystem::Primary,
            Part::SteamGen(_) | Part::SgPump(_) => Subsystem::SteamGen,
            Part::Turbine(_) | Part::Alternator(_) => Subsystem::Turbine,
            Part::Condenser | Part::CirculationPump | Part::VacuumPump | Part::Ejectors | Part::MakeupPump => Subsystem::Condenser,
            Part::DosingPump | Part::FilterPump | Part::CleaningPump | Part::IonColumn => Subsystem::Boron,
            Part::Bank(_) | Part::Transformer(_) | Part::Diesel(_) | Part::Cables => Subsystem::Grid,
        }
    }

    /// Usure (%) à partir de laquelle prévoir l'entretien, puis le faire sans attendre.
    pub fn wear_limits(self) -> [f64; 2] {
        match self {
            Part::PrimaryPump(_) | Part::CirculationPump | Part::Heaters => [50.0, 70.0],
            Part::VacuumPump | Part::Ejectors => [30.0, 50.0],
            Part::IonColumn => [80.0, 95.0],
            Part::Rods => [100.0 - RODS_PLAN, 100.0 - RODS_FRESH],
            _ => [50.0, 90.0],
        }
    }

    /// Les mêmes pour l'intégrité (%), en dessous.
    pub fn integrity_limits(self) -> [f64; 2] {
        match self {
            Part::Core => [98.0, 95.0],
            _ => [90.0, 50.0],
        }
    }

    /// Ce que l'usure fait à ce composant.
    fn wear_risk(self) -> Text {
        match self {
            Part::PrimaryPump(_) | Part::CirculationPump => {
                text!("au-dessus de {limit:.0} % d'usure, une panne peut l'arrêter à tout moment", limit = 70.0)
            }
            Part::VacuumPump => losing(50.0, 83.0),
            Part::Ejectors => losing(50.0, 17.0),
            Part::Heaters => losing(70.0, 167.0),
            Part::Core => slowly(50.0),
            Part::Turbine(_) | Part::Alternator(_) | Part::RodPump(_) => slowly(100.0),
            Part::IonColumn => text!("une fois sa résine pleine, la filtration ne retire plus de bore"),
            _ => text!("au-dessus de {limit:.0} % d'usure, chaque incident l'abîme plus vite", limit = 50.0),
        }
    }

    /// Ce qu'une intégrité basse lui fait.
    fn damage(self) -> Option<Text> {
        Some(match self {
            Part::Core => text!("sous 95 % d'intégrité, le cœur laisse sortir sa radioactivité"),
            Part::Pressurizer | Part::SteamGen(_) | Part::Condenser | Part::Tanks => text!("sous 90 % d'intégrité, il fuit"),
            Part::Turbine(_) | Part::Alternator(_) => text!("intégrité basse : moins de puissance"),
            Part::PrimaryPump(_)
            | Part::SgPump(_)
            | Part::CirculationPump
            | Part::MakeupPump
            | Part::DosingPump
            | Part::FilterPump
            | Part::CleaningPump
            | Part::FillPump(_) => text!("intégrité basse : moins de débit"),
            Part::Bank(_) | Part::Transformer(_) => text!("à 0 % d'intégrité, il explose"),
            _ => return None,
        })
    }
}

/// Il s'abîme de lui-même : `hours`, temps de jeu pour perdre toute son intégrité.
fn losing(limit: f64, hours: f64) -> Text {
    text!("au-dessus de {limit:.0} % d'usure, il s'abîme en continu : détruit en ≈ {hours:.0} h de jeu")
}
fn slowly(limit: f64) -> Text {
    text!("au-dessus de {limit:.0} % d'usure, l'intégrité baisse peu à peu")
}

/// Un composant dans le tableau d'entretien.
#[derive(Debug, Clone, PartialEq)]
pub struct ServiceRow {
    pub part: Part,
    pub name: Text,
    /// Usure et intégrité ; `None` : le rapport du jeu n'en parle pas.
    pub wear: Option<Wear>,
    /// Usure lue dans une sauvegarde (barres de contrôle) : elle a un peu changé depuis.
    pub estimated: bool,
    pub wear_grade: Grade,
    pub integrity_grade: Grade,
    /// Ce qu'il faut faire, ou l'état du composant.
    pub advice: Text,
    /// Pourquoi, et combien de temps il reste.
    pub details: Vec<Text>,
    /// Ce que le jeu signale sur lui, dans sa langue.
    pub note: Option<String>,
    /// Il y a quelque chose à réparer, d'après le jeu.
    pub to_service: bool,
    /// Ce qui manque pour que le jeu accepte de le réparer ; `None` : il est prêt.
    pub missing: Option<Text>,
}

impl ServiceRow {
    pub fn grade(&self) -> Grade {
        self.wear_grade.max(self.integrity_grade)
    }

    /// L'alerte d'un composant à arrêter sans attendre.
    pub fn warning(&self) -> Text {
        let wear = self.wear.unwrap_or_default();
        let (wear, integrity) = (wear.wear.unwrap_or(0.0), wear.integrity.unwrap_or(100.0));
        if self.wear_grade >= self.integrity_grade {
            text!("{} : {wear:.0} % d'usure, {}", self.name, self.advice)
        } else {
            text!("{} : {integrity:.0} % d'intégrité, {}", self.name, self.advice)
        }
    }
}

/// Vitesse d'usure d'un composant, d'une analyse à l'autre : le temps qu'il reste dépend de l'usage qu'on en fait.
#[derive(Debug, Clone, Default)]
struct Pace {
    /// Dernière usure lue (%).
    last: Option<f64>,
    /// Horloge du jeu (min) et usure (%), à chaque analyse.
    points: VecDeque<(f64, f64)>,
}

impl Pace {
    /// `report_at` : date du rapport, si elle est connue.
    fn see(&mut self, now: f64, report_at: Option<f64>, wear: f64) {
        let last = self.last.replace(wear);
        if last.is_some_and(|last| wear < last - 0.005) {
            // Réparé.
            self.points.clear();
        }
        // Une usure qui change sous nos yeux vient d'être relevée.
        let Some(at) = (if last.is_some_and(|last| wear != last) { Some(now) } else { report_at }) else { return };
        if self.points.back().is_none_or(|(before, _)| at > *before) {
            self.points.push_back((at, wear));
            if self.points.len() > PACE_POINTS {
                self.points.pop_front();
            }
        }
    }

    /// Temps de jeu avant cette usure ; `None` tant que la vitesse n'est pas mesurée.
    fn until(&self, now: f64, limit: f64) -> Option<Text> {
        let (first, last) = (self.points.front()?, self.points.back()?);
        let (span, worn) = (last.0 - first.0, last.1 - first.1);
        if span < PACE_SPAN_MIN || worn < PACE_WORN {
            return None;
        }
        let hours = (limit - last.1) / worn * span / 60.0 - (now - last.0) / 60.0;
        let time = match hours {
            h if h > FORECAST_MAX_H => return None,
            h if h <= 0.0 => return Some(text!("{limit:.0} % sans doute dépassés depuis : demande une nouvelle analyse")),
            h if h < 1.0 => text!("moins d'une heure de jeu"),
            h if h < 48.0 => text!("≈ {h:.0} h de jeu"),
            h => text!("≈ {days:.0} jours de jeu", days = h / 24.0),
        };
        Some(text!("{time} avant {limit:.0} % d'usure"))
    }
}

/// Temps de jeu écoulé depuis (minutes).
fn ago(minutes: f64) -> Text {
    match minutes / 60.0 {
        h if h < 1.0 => text!("il y a moins d'une heure de jeu"),
        h if h < 48.0 => text!("il y a ≈ {h:.0} h de jeu"),
        h => text!("il y a ≈ {days:.0} jours de jeu", days = h / 24.0),
    }
}

/// Cette sauvegarde contient-elle le rapport que l'API donne ? Les pompes des circuits s'usent sans arrêt, et
/// leur usure au centième ne se retrouve pas ailleurs. `None` : rien pour en juger.
fn same_report(save: &SaveNote, report: &WearReport) -> Option<bool> {
    let saved = save.report.as_ref()?;
    let pumps = (0..LOOPS).flat_map(|i| [Part::PrimaryPump(i), Part::SgPump(i)]);
    let mut worn = pumps.filter_map(|pump| report.get(pump)?.wear).filter(|wear| *wear > 0.0).peekable();
    worn.peek()?;
    Some(worn.all(|wear| saved.wears.iter().any(|saved| (saved - wear).abs() < 0.0051)))
}

/// Ces barres, à fond, ne suffisent pas à éteindre ces cellules.
fn too_weak(state: f64, layout: Layout) -> bool {
    Curve { layout, rod_worth: NEW_RODS * state / 1e4, heat: 1.0 }.extraction_for(0.0, 1.0) < 0.0
}

/// Le cœur est allumé alors que chaque cellule a ses barres enfoncées à fond.
fn lit_with_rods_in(p: &Plant, core: &CoreView) -> bool {
    core.factor.is_some_and(|factor| factor > LIT)
        && p.rods_extraction.is_some_and(|x| x <= RODS_IN)
        && p.active_cells().all(|i| !p.cell_without_rods(i) && p.rod_banks[i].position.is_none_or(|x| x <= RODS_IN))
}

/// Suit l'usure de tous les composants.
///
/// Le rapport du jeu date de sa dernière analyse de maintenance, qui peut avoir un jour. Sa date vient de la
/// sauvegarde qui contient le même rapport, ou de l'horloge du jeu quand il change sous nos yeux.
#[derive(Debug, Default)]
pub struct ConditionTracker {
    /// Horloge du jeu à la dernière lecture (min).
    now: Option<f64>,
    /// Dernier rapport lu, et quand le jeu l'a fait.
    report: Option<WearReport>,
    report_at: Option<f64>,
    /// Dernière sauvegarde de cette partie.
    save: Option<SaveNote>,
    /// Barres posées dans le cœur, et la dernière fois (horloge du jeu) que le joueur en a sorti ou posé.
    rods: Option<f64>,
    rods_moved_at: Option<f64>,
    /// Le cœur est allumé barres à fond depuis (horloge du jeu).
    lit_since: Option<f64>,
    paces: BTreeMap<Part, Pace>,
}

impl ConditionTracker {
    fn follow(&mut self, now: f64, report: Option<&WearReport>, saves: &[SaveNote]) {
        // L'horloge a sauté : une autre partie est chargée.
        if self.now.is_some_and(|last| !(-1.0..=CLOCK_JUMP_MIN).contains(&(now - last))) {
            *self = Self::default();
        }
        self.now = Some(now);
        if let Some(report) = report
            && self.report.as_ref() != Some(report)
        {
            let old = self.report.replace(report.clone());
            // Un seul composant peut aussi être analysé à part : la date du rapport reste la même.
            if old.is_some_and(|old| report.changes(&old) >= FULL_ANALYSIS) {
                self.report_at = Some(now);
            }
        }
        let ours = |save: &&SaveNote| (now - SAVE_MAX_AGE_MIN..=now + 1.0).contains(&save.saved_at);
        let same = |save: &SaveNote| report.and_then(|report| same_report(save, report));
        if let Some(save) = saves.iter().filter(ours).filter(|save| same(save) != Some(false)).max_by_key(|save| save.modified) {
            if same(save) == Some(true) {
                self.report_at = save.report.as_ref().map(|report| report.at);
            }
            self.save = Some(save.clone());
        }
    }

    fn follow_rods(&mut self, now: f64, p: &Plant, core: &CoreView) {
        if let Some(installed) = p.rods_installed
            && self.rods.replace(installed).is_some_and(|before| before != installed)
        {
            self.rods_moved_at = Some(now);
        }
        self.lit_since = lit_with_rods_in(p, core).then(|| self.lit_since.unwrap_or(now));
    }

    /// Ce qui a été relevé à cette date vaut pour les barres qui sont dans le cœur.
    fn same_rods(&self, at: f64) -> bool {
        self.rods_moved_at.is_none_or(|moved| at >= moved)
    }

    /// Les barres du cœur dans la dernière sauvegarde, et son âge (min).
    fn saved_rods(&self) -> Option<(SavedRods, f64)> {
        let save = self.save.as_ref().filter(|save| self.same_rods(save.saved_at))?;
        Some((save.rods?, self.now? - save.saved_at))
    }

    /// Usure des barres, d'après la sauvegarde, et leur intégrité, d'après le plus récent de la sauvegarde et
    /// du rapport.
    fn rods_wear(&self, read: Option<Wear>) -> Option<Wear> {
        let saved = self.saved_rods();
        let read = read.and_then(|w| w.integrity).filter(|_| match self.report_at {
            Some(at) => self.same_rods(at) && saved.is_none_or(|(_, age)| self.now.is_some_and(|now| at > now - age)),
            None => self.rods_moved_at.is_none() && saved.is_none(),
        });
        let integrity = read.or(saved.map(|(rods, _)| rods.integrity));
        (integrity.is_some() || saved.is_some()).then(|| Wear { integrity, wear: saved.map(|(rods, _)| 100.0 - rods.state) })
    }

    /// De quand date l'usure affichée, et si elle est trop vieille pour s'y fier.
    pub fn reading(&self) -> Option<(Text, bool)> {
        let (now, report) = (self.now?, self.report.as_ref()?);
        if report.is_empty() {
            return Some((text!("Le jeu n'a pas encore de rapport de maintenance."), true));
        }
        Some(match self.report_at {
            Some(at) => {
                let (day, time) = day_and_time(at);
                let ago = ago(now - at);
                (text!("Usure relevée par l'analyse de maintenance du jour {day} à {time}, {ago}."), now - at >= OLD_REPORT_MIN)
            }
            None => (text!("Usure relevée par une analyse de maintenance faite avant l'ouverture du pilote."), false),
        })
    }

    /// Une lecture : le tableau des composants.
    pub fn rows(&mut self, p: &Plant, core: &CoreView, job: Option<&Job>) -> Vec<ServiceRow> {
        let report = p.valves.wear.as_ref();
        if let Some(now) = p.time_stamp {
            self.follow(now, report, &p.valves.saves);
            self.follow_rods(now, p, core);
        }
        catalogue(p, report)
            .into_iter()
            .filter_map(|(part, name, built, missing)| {
                let read = report.and_then(|r| r.get(part));
                let wear = read.filter(Wear::present);
                if let (Some(now), Some(wear)) = (p.time_stamp, wear.and_then(|w| w.wear)) {
                    self.paces.entry(part).or_default().see(now, self.report_at, wear);
                }
                let shown = wear.is_some() || built == Some(true) || part == Part::Valves && report.is_some_and(|r| r.bad_valves.is_some());
                shown.then(|| self.row(p, core, job, report, part, name, wear, missing))
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        p: &Plant,
        core: &CoreView,
        job: Option<&Job>,
        report: Option<&WearReport>,
        part: Part,
        name: Text,
        wear: Option<Wear>,
        missing: Option<Text>,
    ) -> ServiceRow {
        let note = report.and_then(|r| r.note_on(part)).map(str::to_string);
        let wear = if part == Part::Rods { self.rods_wear(wear) } else { wear };
        let mut row = ServiceRow {
            part,
            name,
            wear,
            estimated: false,
            wear_grade: Grade::Unknown,
            integrity_grade: Grade::Unknown,
            advice: Text::default(),
            details: Vec::new(),
            note,
            to_service: false,
            missing,
        };
        let integrity = wear.and_then(|w| w.integrity);
        let used = wear.and_then(|w| w.wear);
        if let Some(x) = integrity {
            let [plan, stop] = part.integrity_limits();
            row.integrity_grade = if x < stop { Grade::Stop } else if x < plan { Grade::Plan } else { Grade::Good };
            row.to_service = x < 100.0;
        }
        if part == Part::Rods {
            self.rods_row(&mut row, p, core);
            return row;
        }
        if part == Part::Valves {
            let bad = report.and_then(|r| r.bad_valves).unwrap_or(0);
            row.wear_grade = if bad > 0 { Grade::Plan } else { Grade::Good };
            row.to_service = bad > 0;
            row.advice = if bad > 0 {
                text!("{bad} bloquée(s) ou abîmée(s) : à réparer sur la tablette du jeu")
            } else {
                text!("aucune vanne bloquée ou abîmée")
            };
            return row;
        }
        if let Some(x) = used {
            let [plan, stop] = part.wear_limits();
            row.wear_grade = match x {
                x if x >= stop => Grade::Stop,
                x if x >= plan => Grade::Plan,
                x if x > SERVICEABLE_WEAR && part != Part::IonColumn => Grade::Serviceable,
                _ => Grade::Good,
            };
            row.to_service |= row.wear_grade >= Grade::Serviceable;
        }
        let grade = row.grade();
        if grade == Grade::Unknown {
            // Le filtre de la tablette ne laisse dans le rapport que ce qui se répare. Mais une partie que le
            // pilote n'a pas reconnue peut être celle de ce composant : il n'en sait alors rien.
            (row.wear_grade, row.advice) = match report {
                None => (Grade::Unknown, text!("usure pas encore lue")),
                Some(r) if r.is_empty() => (Grade::Unknown, text!("usure pas encore lue")),
                Some(r) if !r.unread.is_empty() && r.get(part).is_none() => {
                    (Grade::Unknown, text!("état inconnu : le pilote n'a pas reconnu tout le rapport du jeu"))
                }
                Some(r) if r.filtered => (Grade::Good, text!("rien à réparer")),
                Some(_) => (Grade::Unknown, text!("le rapport du jeu n'en parle pas")),
            };
            return row;
        }
        if integrity.is_some_and(|x| x < 1.0) {
            row.advice = text!("hors service : à réparer ou à remplacer");
            return row;
        }
        row.advice = advice(p, job, &row);
        if row.integrity_grade >= Grade::Plan || grade <= Grade::Serviceable && row.to_service && integrity.is_some_and(|x| x < 100.0) {
            row.details.extend(part.damage());
        }
        if row.wear_grade >= Grade::Plan {
            row.details.push(part.wear_risk());
        }
        // Le prochain seuil, s'il en reste un.
        if let (Some(now), Some(x), Some(pace)) = (p.time_stamp, used, self.paces.get(&part))
            && let Some(limit) = part.wear_limits().into_iter().find(|limit| x < *limit)
        {
            row.details.extend(pace.until(now, limit));
        }
        row
    }

    /// Les barres se changent, elles ne se réparent pas : ce qui compte est ce qu'elles éteignent encore.
    fn rods_row(&self, row: &mut ServiceRow, p: &Plant, core: &CoreView) {
        let saved = self.saved_rods();
        let state = saved.map(|(rods, _)| rods.state);
        row.estimated = state.is_some();
        let layout = core.curve.layout;
        let seen = self.lit_since.zip(self.now).is_some_and(|(since, now)| now - since >= LIT_MIN);
        let weak = seen
            || match state {
                // Sans cellule dans le cœur, elles n'ont rien à éteindre.
                _ if p.cells_known() && p.active_cells().next().is_none() => false,
                Some(state) => too_weak(state, layout),
                // Le modèle du cœur a pu les voir ne pas suffire, si ce sont encore les mêmes ; une cellule
                // sans barres n'est pas leur faute.
                None => self.rods_moved_at.is_none() && core.learned && core.onset < 0.0 && !layout.has_bare_cell(),
            };
        row.wear_grade = match state {
            _ if weak => Grade::Stop,
            Some(state) if state < RODS_PLAN => Grade::Plan,
            Some(_) => Grade::Good,
            None => Grade::Unknown,
        };
        // Leur intégrité seule ne dit pas si elles vont bien.
        if row.wear_grade == Grade::Unknown && row.integrity_grade == Grade::Good {
            row.integrity_grade = Grade::Unknown;
        }
        row.to_service |= row.wear_grade >= Grade::Plan;
        let ready = row.missing.is_none();
        row.advice = match row.grade() {
            Grade::Stop | Grade::Plan if ready => text!("c'est le moment : change-les"),
            Grade::Stop => text!("arrête toute la centrale sans attendre"),
            Grade::Plan => text!("change-les au prochain arrêt, avant de mettre une cellule neuve"),
            Grade::Unknown => text!("usure pas encore lue"),
            _ => text!("bon état"),
        };
        if weak {
            row.details.push(text!("à fond, elles n'éteignent plus le cœur : il faut du bore pour finir l'arrêt"));
        }
        let Some((SavedRods { state, .. }, age)) = saved else {
            row.details.push(text!("leur usure se lit dans les sauvegardes du jeu : enregistre ta partie"));
            return;
        };
        if !weak {
            // Chaque minute de marche leur coûte un cycle.
            let days = (state - RODS_FRESH) / RODS_LOSS_PER_DAY - age / 1440.0;
            row.details.push(match days {
                d if d <= 0.0 => text!("à fond, elles n'éteignent plus une cellule neuve"),
                d if d < 2.0 => text!("à fond, elles éteignent une cellule neuve pendant encore ≈ {h:.0} h de marche", h = (24.0 * d).max(1.0)),
                d => text!("à fond, elles éteignent une cellule neuve pendant encore ≈ {d:.0} jours de marche"),
            });
        }
        let ago = ago(age);
        row.details.push(text!("usure lue dans ta dernière sauvegarde, {ago}"));
    }
}

/// Ce qu'il faut arrêter pour l'entretien de ce composant.
fn stoppage(p: &Plant, part: Part) -> Stoppage {
    match part {
        Part::Core | Part::Rods | Part::Pressurizer | Part::Condenser | Part::CirculationPump | Part::Ejectors => Stoppage::Plant,
        Part::PrimaryPump(i) | Part::SteamGen(i) | Part::SgPump(i) | Part::Turbine(i) | Part::Alternator(i) => {
            let others = (0..LOOPS).any(|j| j != i && p.loops[j].installed);
            if others && upkeep::loop_refusal(p, i).is_none() { Stoppage::Loop(i) } else { Stoppage::Plant }
        }
        // Seul transformateur : sans lui, la production ne sort plus.
        Part::Transformer(i) => {
            let present = |j: usize| p.valves.wear.as_ref().and_then(|w| w.get(Part::Transformer(j))).is_some_and(|w| w.present());
            if (0..3).any(|j| j != i && present(j)) { Stoppage::Nothing } else { Stoppage::Plant }
        }
        _ => Stoppage::Nothing,
    }
}

/// Ce que le joueur a à faire, selon l'état du composant et ce qui tourne encore.
fn advice(p: &Plant, job: Option<&Job>, row: &ServiceRow) -> Text {
    let grade = row.grade();
    let ready = row.missing.is_none();
    if grade <= Grade::Good {
        return if row.to_service { text!("bon état, un peu abîmé") } else { text!("bon état") };
    }
    if grade == Grade::Serviceable {
        return text!("rien ne presse, le jeu accepte déjà l'entretien");
    }
    if ready {
        return text!("c'est le moment : lance l'entretien sur la tablette du jeu");
    }
    let what = stoppage(p, row.part);
    let covered = job.is_some_and(|job| match job.target {
        MaintenanceTarget::Plant => what != Stoppage::Nothing,
        MaintenanceTarget::Loop(i) => row.part.group() == Group::Loop(i),
    });
    if covered {
        return text!("l'arrêt est en cours : attends qu'il soit prêt pour l'entretien");
    }
    match (grade, what) {
        (Grade::Stop, Stoppage::Plant) => text!("arrête toute la centrale sans attendre"),
        (Grade::Stop, Stoppage::Loop(i)) => text!("mets le circuit {} en maintenance sans attendre", i + 1),
        (Grade::Stop, Stoppage::Nothing) => text!("fais l'entretien sans attendre, la centrale peut rester en marche"),
        (_, Stoppage::Plant) => text!("prévois un arrêt de toute la centrale"),
        (_, Stoppage::Loop(i)) => text!("prévois une maintenance du circuit {}", i + 1),
        (_, Stoppage::Nothing) => text!("prévois l'entretien, la centrale peut rester en marche"),
    }
}

/// Composant, son nom, s'il est construit (`None` : seul le rapport le dit), et ce qui manque pour que le jeu
/// accepte de le réparer.
type Entry = (Part, Text, Option<bool>, Option<Text>);

/// Tous les composants, dans l'ordre du tableau, et ce que le jeu exige pour réparer chacun.
fn catalogue(p: &Plant, report: Option<&WearReport>) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    let mut add = |part: Part, name: Text, built: Option<bool>, missing: Option<Text>| all.push((part, name, built, missing));
    let core = upkeep::core_missing(p);
    let running = |on: bool| on.then(|| text!("arrête-la"));
    let pump_on = |status: Option<i64>| status.is_some_and(super::plant::pump_running);

    add(Part::Core, text!("Cœur"), Some(true), core.clone());
    add(Part::Rods, text!("Barres de contrôle"), Some(true), core.clone());
    // Un moteur ne tourne que le temps d'un mouvement : le jeu le laisse réparer entre deux.
    for i in (0..FUEL_BAYS).filter(|&i| p.rod_banks[i].position.is_some()) {
        add(Part::RodPump(i), text!("Pompe hydraulique des barres {}", i + 1), None, None);
    }
    add(Part::Pressurizer, text!("Pressuriseur"), Some(true), core.clone());
    let heated = p.service.heaters_on == Some(true);
    add(Part::Heaters, text!("Chauffage du pressuriseur"), None, heated.then(|| text!("coupe-le sur place (chauffage et thermostat)")));
    for i in 0..LOOPS {
        let (l, n) = (&p.loops[i], i + 1);
        add(Part::PrimaryPump(i), text!("Pompe primaire {n}"), Some(p.primary[i].installed), running(!upkeep::primary_off(p, i)));
        let valves = match upkeep::sg_isolated(p, i) {
            Some(true) => None,
            Some(false) => Some(text!("ferme ses vannes d'eau et de sortie du cœur")),
            None => Some(text!("état de ses vannes illisible")),
        };
        add(Part::SteamGen(i), text!("GV {n}"), Some(l.installed), valves);
        add(Part::SgPump(i), text!("Pompe du GV {n}"), Some(l.installed), running(!upkeep::sg_pump_off(p, i)));
        // Le rapport donne une usure même à l'alternateur d'une turbine pas encore construite.
        if !l.turbine_installed && !report.and_then(|r| r.get(Part::Turbine(i))).is_some_and(|w| w.present()) {
            continue;
        }
        add(Part::Turbine(i), text!("Turbine {n}"), Some(l.turbine_installed), running(l.torque.is_some_and(|t| t > 0.0)));
        let spinning = l.rpm.filter(|r| *r > upkeep::ALTERNATOR_RPM);
        add(
            Part::Alternator(i),
            text!("Alternateur {n}"),
            Some(l.turbine_installed),
            spinning.map(|rpm| text!("tourne encore à {rpm:.0} tr/min, il faut {ALTERNATOR_RPM:.0} au plus", ALTERNATOR_RPM = upkeep::ALTERNATOR_RPM)),
        );
    }
    let c = &p.condenser;
    add(Part::Condenser, text!("Condenseur"), Some(true), core.clone());
    add(Part::CirculationPump, text!("Pompe de circulation"), Some(true), running(c.circ_active.or(c.circ_switch) == Some(true)));
    add(Part::VacuumPump, text!("Pompe à vide"), None, running(c.vacuum_pump_active == Some(true)));
    add(Part::Ejectors, text!("Éjecteurs"), None, core);
    add(Part::MakeupPump, text!("Pompe d'appoint"), None, running(c.makeup_active.or(c.makeup_switch) == Some(true)));
    add(Part::DosingPump, text!("Pompe d'injection de bore"), None, running(pump_on(p.dosing_pump_status)));
    add(Part::FilterPump, text!("Pompe de filtration du bore"), None, running(pump_on(p.filter_pump_status)));
    // Le pilote ne lit pas l'état des pompes qu'il ne conduit pas.
    let still = || Some(text!("elle doit être à l'arrêt"));
    add(Part::CleaningPump, text!("Pompe de nettoyage"), None, still());
    add(Part::IonColumn, text!("Colonne d'ions"), None, Some(text!("ferme ses vannes")));
    for i in 0..BANKS {
        let bank = p.valves.resistor_banks.map(|b| b[i]);
        let connected = bank.is_some_and(|b| b.connected());
        add(
            Part::Bank(i),
            text!("Banc de résistances {}", i + 1),
            Some(bank.is_some_and(|b| b.present())),
            connected.then(|| text!("débranche-le : danger de mort sous tension")),
        );
    }
    for i in 0..3 {
        add(Part::Transformer(i), text!("Transformateur {}", i + 1), None, Some(text!("débranche-le sur place avant")));
    }
    for (i, running) in p.service.diesels_running.iter().enumerate() {
        add(Part::Diesel(i), text!("Groupe diesel {}", i + 1), None, (*running == Some(true)).then(|| text!("arrête-le sur place")));
    }
    add(Part::Cables, text!("Câbles électriques"), None, None);
    let fills = [
        text!("Remplissage du circuit primaire"),
        text!("Remplissage de la piscine du cœur"),
        text!("Pompe du réservoir externe"),
        text!("Pompe du réservoir interne"),
        text!("Pompe des produits chimiques"),
    ];
    for (i, name) in fills.into_iter().enumerate() {
        add(Part::FillPump(i), name, None, still());
    }
    add(Part::Tanks, text!("Réservoirs"), None, None);
    add(Part::Valves, text!("Vannes"), None, None);
    all
}
