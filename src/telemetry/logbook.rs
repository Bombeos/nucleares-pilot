//! Journaux du pilote en tableur, dans `data/journaux/`, pour comprendre après coup ce qui s'est
//! passé (le journal de la fenêtre est perdu à la fermeture du pilote) :
//! - `coeur.csv` : une ligne par seconde (temps réel) : heure du jeu, phase, programme du cœur,
//!   température et vitesse de chauffe, consigne, barres (position et ordre), bore, sécurité,
//!   alertes ;
//! - `commandes.csv` : chaque commande calculée, envoyée, refusée ou seulement notée (ESSAI).
//!
//! À chaque lancement, les journaux précédents sont gardés sous `coeur-1.csv`, `coeur-2.csv`… (les
//! 5 derniers lancements). Séparateur « ; » et virgule décimale : les fichiers s'ouvrent tels quels
//! dans un tableur en français.
//!
//! Les lignes sont préparées ici, dans le thread de télémétrie, puis écrites sur le disque par le
//! thread du journal (voir [`super::journal`]) : un disque lent ou un antivirus ne retarde jamais la
//! lecture du jeu. Le journal complet (toutes les variables) est écrit par ce même thread.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::journal::JournalSender;
use crate::control::plant::{num, string};
use crate::control::{Command, Level, Mode, Outcome, PilotReport, Settings, Subsystem, Values};

/// Dossier des journaux, dans le dossier des données.
pub const LOG_DIR: &str = "journaux";
/// Nombre de lancements précédents gardés.
const KEEP: usize = 5;
/// Intervalle entre deux lignes du journal du cœur (temps réel).
const TRACE_EVERY: Duration = Duration::from_secs(1);

const TRACE_HEADER: &str = "secondes;jour du jeu;heure du jeu;vitesse du jeu;phase;cœur (programme);cœur °C;°C/s;consigne;\
barres insertion %;barres ordre;bore ppm;bore;sécurité;modes cœur/bore/sécurité;alertes";
const COMMANDS_HEADER: &str = "secondes;jour du jeu;heure du jeu;élément;variable;valeur;résultat";

/// Fichier tableur visé par une ligne.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CsvKind {
    /// `coeur.csv`
    Trace,
    /// `commandes.csv`
    Commands,
}

/// Les deux fichiers tableur, ouverts par le thread du journal.
pub struct CsvFiles {
    trace: Option<BufWriter<File>>,
    commands: Option<BufWriter<File>>,
}

impl CsvFiles {
    /// Ouvre de nouveaux fichiers dans `dir`, en gardant les précédents. En cas d'erreur (dossier en
    /// lecture seule…), le pilote tourne quand même, sans ces fichiers.
    pub fn open(dir: &Path) -> Self {
        let ready = fs::create_dir_all(dir).is_ok();
        let open = |name: &str, header: &str| -> Option<BufWriter<File>> {
            if !ready {
                return None;
            }
            rotate(dir, name);
            let mut file = BufWriter::new(File::create(dir.join(format!("{name}.csv"))).ok()?);
            // Marque d'ordre des octets : le tableur reconnaît l'UTF-8 (accents, °C).
            write!(file, "\u{feff}{header}\r\n").ok()?;
            file.flush().ok()?;
            Some(file)
        };
        Self { trace: open("coeur", TRACE_HEADER), commands: open("commandes", COMMANDS_HEADER) }
    }

    /// Fichiers fermés (aucune écriture).
    pub fn none() -> Self {
        Self { trace: None, commands: None }
    }

    /// Écrit une ligne et la vide tout de suite : rien n'est perdu si le pilote est fermé brutalement.
    pub fn write(&mut self, kind: CsvKind, line: &str) {
        let file = match kind {
            CsvKind::Trace => &mut self.trace,
            CsvKind::Commands => &mut self.commands,
        };
        let Some(f) = file else { return };
        if write!(f, "{line}\r\n").and_then(|_| f.flush()).is_err() {
            *file = None;
        }
    }
}

pub struct Logbook {
    sink: JournalSender,
    started: Instant,
    last_trace: Option<Instant>,
    /// Heure du jeu à la dernière lecture : (jour, heure, vitesse).
    game_time: (String, String, String),
    link_lost: bool,
}

impl Logbook {
    /// Lignes envoyées au thread du journal par `sink`.
    pub fn new(sink: JournalSender) -> Self {
        Self { sink, started: Instant::now(), last_trace: None, game_time: Default::default(), link_lost: false }
    }

    /// Journaux désactivés (essais).
    pub fn disabled() -> Self {
        Self::new(JournalSender::disabled())
    }

    fn secs(&self) -> String {
        decimal(self.started.elapsed().as_secs_f64(), 1)
    }

    /// Nouvelle lecture du jeu : retient l'heure du jeu pour les lignes qui suivent.
    pub fn observe(&mut self, values: &Values) {
        self.link_lost = false;
        let day = num(values, "TIME_DAY").map_or(String::new(), |d| format!("{d:.0}"));
        let time = string(values, "TIME").unwrap_or_default().to_string();
        let speed = num(values, "GAME_SIM_SPEED").map_or(String::new(), |s| decimal(s, 1));
        self.game_time = (day, time, speed);
    }

    /// Une ligne du journal du cœur, au plus une par seconde.
    pub fn trace(&mut self, report: &PilotReport, settings: &Settings) {
        if self.last_trace.is_some_and(|t| t.elapsed() < TRACE_EVERY) {
            return;
        }
        self.last_trace = Some(Instant::now());
        let line = |sub: Subsystem, label: &str| -> String {
            report
                .subsystems
                .iter()
                .find(|r| r.subsystem == sub)
                .and_then(|r| r.lines.iter().find(|(l, _)| *l == *label))
                .map_or(String::new(), |(_, v)| v.french().to_string())
        };
        let k = &report.key;
        let mode = |sub: Subsystem| match settings.modes.get(sub) {
            Mode::Manual => "OFF",
            Mode::Trial => "ESSAI",
            Mode::Auto => "AUTO",
        };
        let alerts: Vec<&str> =
            report.alerts.iter().filter(|a| a.level != Level::Info).map(|a| a.message.french()).collect();
        let (day, time, speed) = &self.game_time;
        let fields = [
            self.secs(),
            day.clone(),
            time.clone(),
            speed.clone(),
            format!("{}{}", k.phase.phase.label().french(), if k.phase.stable { " (stable)" } else { "" }),
            line(Subsystem::Rods, "Programme"),
            k.core_temp.map_or(String::new(), |t| decimal(t, 2)),
            k.temp_rate.map_or(String::new(), |r| decimal(r, 3)),
            line(Subsystem::Rods, "Consigne effective"),
            k.rods_game.map_or(String::new(), |r| decimal(r, 2)),
            line(Subsystem::Rods, "Ordre envoyé"),
            k.boron_ppm.map_or(String::new(), |b| decimal(b, 1)),
            line(Subsystem::Boron, "Action"),
            line(Subsystem::Safety, "Bridage des barres"),
            format!("{}/{}/{}", mode(Subsystem::Rods), mode(Subsystem::Boron), mode(Subsystem::Safety)),
            alerts.join(" | "),
        ];
        self.sink.csv(CsvKind::Trace, row(&fields));
    }

    /// Une commande du pilote et ce qu'elle est devenue.
    pub fn command(&mut self, command: &Command, value: &str, outcome: &Outcome) {
        let result = match outcome {
            Outcome::Sent => "envoyée".to_string(),
            Outcome::DryRun => "ESSAI (non envoyée)".to_string(),
            Outcome::Failed(error) => format!("REFUSÉE : {error}"),
        };
        let (day, time, _) = &self.game_time;
        let fields = [
            self.secs(),
            day.clone(),
            time.clone(),
            command.subsystem.label().french().to_string(),
            command.variable.clone(),
            value.to_string(),
            result,
        ];
        self.sink.csv(CsvKind::Commands, row(&fields));
    }

    /// Le jeu ne répond plus : noté une fois par coupure.
    pub fn link_lost(&mut self, error: &str) {
        if self.link_lost {
            return;
        }
        self.link_lost = true;
        let fields = [self.secs(), String::new(), String::new(), String::new(), format!("LIAISON PERDUE : {error}")];
        self.sink.csv(CsvKind::Trace, row(&fields));
    }
}

/// `coeur.csv` → `coeur-1.csv` → … → `coeur-5.csv` (le plus ancien est effacé).
fn rotate(dir: &Path, name: &str) {
    let path = |n: usize| -> PathBuf {
        if n == 0 { dir.join(format!("{name}.csv")) } else { dir.join(format!("{name}-{n}.csv")) }
    };
    let _ = fs::remove_file(path(KEEP));
    for n in (0..KEEP).rev() {
        if path(n).exists() {
            let _ = fs::rename(path(n), path(n + 1));
        }
    }
}

/// Une ligne de tableur : champs séparés par « ; » (retirés des champs eux-mêmes).
fn row(fields: &[String]) -> String {
    let cleaned: Vec<String> = fields.iter().map(|s| s.replace([';', '\r', '\n'], " ")).collect();
    cleaned.join(";")
}

/// Nombre avec une virgule décimale (tableur en français).
fn decimal(x: f64, digits: usize) -> String {
    format!("{x:.digits$}").replace('.', ",")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::journal::Journal;

    #[test]
    fn journaux_gardes_sur_plusieurs_lancements() {
        let dir = std::env::temp_dir().join(format!("pilote-journaux-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for _ in 0..(KEEP + 2) {
            let mut journal = Journal::start(&dir, "http://localhost:8785/", Duration::from_millis(100));
            let mut log = Logbook::new(journal.sender());
            log.link_lost("essai ; avec point-virgule");
            journal.finish();
        }
        let logs = dir.join(LOG_DIR);
        assert!(logs.join("coeur.csv").exists());
        assert!(logs.join(format!("coeur-{KEEP}.csv")).exists());
        assert!(!logs.join(format!("coeur-{}.csv", KEEP + 1)).exists());
        let text = fs::read_to_string(logs.join("coeur.csv")).unwrap();
        assert!(text.contains("LIAISON PERDUE : essai   avec point-virgule"), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn virgule_decimale() {
        assert_eq!(decimal(350.256, 2), "350,26");
    }
}
