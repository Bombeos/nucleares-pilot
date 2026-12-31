//! Journal complet d'une partie, pour analyser après coup ce qui s'est passé et améliorer les
//! réglages : `data/journaux/journal_<date>_<heure>.jsonl.gz`, un fichier par lancement du pilote.
//!
//! Contenu (une ligne JSON par enregistrement, décrit dans [`HELP`], recopié en tête de chaque fichier) :
//! - toutes les variables lues dans le jeu ;
//! - l'état du pilote : mode de chaque élément (OFF / ESSAI / AUTO), état et lignes de chaque carte
//!   (phase, étape, consignes…), PID (consigne, mesure, P, I, D, sortie, gains), facteurs des
//!   composants améliorés, alertes, santé de la liaison ;
//! - le tableau des vannes (VALVE_PANEL_JSON) quand il change ;
//! - à l'instant près : chaque commande (envoyée, ESSAI ou refusée), chaque changement de réglage, de
//!   mode ou ordre du joueur, chaque changement de phase, la pause et les coupures de liaison.
//!
//! Taille maîtrisée : une ligne « mesure » ne contient que ce qui a changé depuis la précédente,
//! avec un état complet toutes les minutes, le tout compressé (gzip). Le fichier est écrit par blocs
//! gzip complets toutes les 10 s : si le pilote est fermé brutalement, on perd au plus ces 10 s.
//! Au-delà de la taille maximale d'un fichier, le journal continue dans `…_suite2.jsonl.gz` ;
//! au-delà de la place maximale réglée, les journaux complets les plus anciens sont effacés.
//!
//! Rien ne ralentit la lecture du jeu : le thread de télémétrie ne fait que copier les valeurs (au
//! rythme réglé : une ligne toutes les 0,5 s de jeu par défaut) et les passe au thread « journal »
//! par une file bornée, sans jamais attendre. Si le disque n'arrive pas à suivre, des lignes sont
//! perdues (et comptées dans le journal) plutôt que de retarder la régulation. Le même thread écrit
//! les tableurs `coeur.csv` et `commandes.csv` (voir [`super::logbook`]).

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use flate2::Compression;
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;
use serde_json::{Map, Value as Json, json};

use super::logbook::{CsvFiles, CsvKind, LOG_DIR};
use super::poller::LinkStats;
use super::values::Value;
use crate::control::{
    Alert, Command, ComponentsReport, CoreOrder, Factors, KeyValues, Level, LoopState, MaintenanceTarget, Mode, Modes, Outcome, Phase,
    Pilot, PilotReport, Settings, Subsystem, SubsystemReport, ValvePanel,
};
use crate::pid::PidSnapshot;

/// Début et fin du nom des fichiers du journal complet.
pub const FILE_PREFIX: &str = "journal_";
pub const FILE_SUFFIX: &str = ".jsonl.gz";
/// Version du format (à augmenter si le sens d'un champ change).
pub const FORMAT_VERSION: u32 = 1;
/// Messages en attente d'écriture au plus : au-delà, les nouveaux sont perdus (et comptés).
const CHANNEL_CAPACITY: usize = 4096;
/// Un bloc gzip complet est écrit sur le disque au moins à cet intervalle.
const FLUSH_EVERY: Duration = Duration::from_secs(10);
/// Un état complet (toutes les valeurs) au moins à cet intervalle, pour pouvoir relire un morceau.
const KEYFRAME_EVERY: Duration = Duration::from_secs(60);
/// Après une erreur d'écriture, nouvel essai au plus tôt après ce délai.
const RETRY_AFTER: Duration = Duration::from_secs(30);

/// Description du format, recopiée en tête de chaque fichier (champ `aide`).
pub const HELP: &[&str] = &[
    "Journal complet du pilote Nucleares : une ligne JSON par enregistrement, fichier gzip (blocs gzip mis bout à bout).",
    "Champs communs : type ; t = secondes réelles depuis le lancement du pilote ; jeu = secondes de jeu (horloge du pilote, gelée en pause).",
    "debut : en-tête (version du format, heure locale et unix_ms du début, adresse du jeu, cadence de lecture, réglages complets, modes).",
    "etat : toutes les valeurs (d), au début de chaque fichier puis toutes les minutes ; unix_ms = heure de l'enregistrement.",
    "mesure : seulement les valeurs qui ont changé depuis la ligne etat/mesure précédente (d) ; absents = valeurs disparues.",
    "Clés de d : variables du jeu en MAJUSCULES (telles que lues) ; mode.<élément> = OFF/ESSAI/AUTO ; etat.<élément> = OFF, actif, attente : …, forcé : … ;",
    "<élément>.<libellé> = lignes de la carte de l'élément (texte affiché) ; pilote.* = phase, programme du cœur, vitesse de chauffe… ;",
    "pid.<nom>.consigne/mesure/p/i/d/sortie/kp/ki/kd = dernier calcul de chaque PID d'un élément en ESSAI ou AUTO (circulation du condenseur : consigne et mesure de signe inversé) ;",
    "facteur.* = facteurs des composants améliorés ; modele.* = modèle du cœur appris (extraction d'allumage en %, CORE_FACTOR par % sans chimie) ; composant.<nom>.* = mesure et origine ; alertes = alertes du pilote ; liaison.* = santé de la liaison ; vanne.<nom>.* = tableau des vannes.",
    "commande : élément, variable, valeur, resultat (envoyée / essai / refusée), ms = temps de réponse du jeu.",
    "reglages : changements = {chemin du réglage : [avant, après]}, y compris mode.<élément> et ordre.* (boutons du joueur).",
    "phase, pause, liaison, adresse : événements notés à l'instant où le pilote les voit ; perdus : lignes non écrites (disque trop lent) ; fin : fermeture du fichier et sa raison.",
    "Éléments : securites, barres, bore, primaire, pressuriseur, gv, turbines, condenseur.",
];

/// Horodatage d'un message : temps réel depuis le début du journal, et horloge du pilote.
#[derive(Debug, Clone, Copy, Default)]
struct Stamp {
    t: f64,
    game: f64,
}

/// Événement noté à l'instant près.
enum Event {
    Command { subsystem: Subsystem, variable: String, value: String, outcome: Outcome, ms: Option<f64> },
    Link { ok: bool, error: Option<String> },
    Phase { from: Phase, to: Phase, detail: String },
    Pause(bool),
    Address(String),
}

/// Ce que le thread de télémétrie sait du pilote au moment d'une ligne.
struct PilotState {
    modes: Modes,
    subsystems: Vec<SubsystemReport>,
    alerts: Vec<Alert>,
    key: KeyValues,
    components: ComponentsReport,
    factors: Factors,
    /// Modèle du cœur : extraction d'allumage (%), pente sans chimie, mesures prises en compte.
    model: (f64, f64, u32, u32),
    pids: Vec<(String, PidSnapshot)>,
    stats: LinkStats,
    commands_sent: u64,
    game_paused: bool,
}

struct Sample {
    stamp: Stamp,
    unix_ms: u64,
    values: BTreeMap<String, Value>,
    pilot: PilotState,
    /// Tableau des vannes, seulement s'il a été relu depuis la ligne précédente.
    valves: Option<Arc<ValvePanel>>,
}

enum Msg {
    Csv(CsvKind, String),
    Settings(Stamp, Box<Settings>),
    Sample(Box<Sample>),
    Event(Stamp, Event),
    /// Ferme le fichier en cours (journal désactivé) ; un nouveau sera ouvert s'il est réactivé.
    Close(Stamp, &'static str),
    Stop(Stamp, String),
}

/// État du journal, affiché dans la fenêtre.
#[derive(Debug, Clone, Default)]
pub struct JournalStatus {
    /// Dossier des journaux.
    pub dir: PathBuf,
    /// Journal complet en cours d'écriture.
    pub recording: bool,
    /// Nom du fichier en cours (ou du dernier fichier).
    pub file: Option<String>,
    /// Taille compressée du fichier en cours, sur le disque (octets).
    pub file_bytes: u64,
    /// Place prise par tous les journaux complets (octets).
    pub dir_bytes: u64,
    /// Nombre de journaux complets dans le dossier.
    pub files: usize,
    /// Lignes écrites depuis le lancement.
    pub records: u64,
    /// Messages perdus faute de place dans la file (disque trop lent).
    pub dropped: u64,
    pub error: Option<String>,
}

#[derive(Default)]
struct Shared {
    status: Mutex<JournalStatus>,
    dropped: AtomicU64,
}

/// Lecture de l'état du journal depuis l'interface.
#[derive(Clone, Default)]
pub struct JournalMonitor(Arc<Shared>);

impl JournalMonitor {
    pub fn status(&self) -> JournalStatus {
        let mut status = self.0.status.lock().map(|s| s.clone()).unwrap_or_default();
        status.dropped = self.0.dropped.load(Ordering::Relaxed);
        status
    }
}

/// Envoi au thread du journal, sans jamais attendre.
#[derive(Clone)]
pub struct JournalSender {
    tx: Option<SyncSender<Msg>>,
    shared: Arc<Shared>,
}

impl JournalSender {
    /// Rien n'est écrit (essais).
    pub fn disabled() -> Self {
        Self { tx: None, shared: Arc::default() }
    }

    fn send(&self, msg: Msg) {
        let Some(tx) = &self.tx else { return };
        match tx.try_send(msg) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            Err(TrySendError::Full(_)) => {
                self.shared.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// Une ligne de tableur (`coeur.csv` ou `commandes.csv`).
    pub fn csv(&self, kind: CsvKind, line: String) {
        self.send(Msg::Csv(kind, line));
    }
}

/// Réglages internes du thread d'écriture (raccourcis dans les tests).
#[derive(Debug, Clone, Copy)]
pub struct WriterTimings {
    pub flush_every: Duration,
    pub keyframe_every: Duration,
}

impl Default for WriterTimings {
    fn default() -> Self {
        Self { flush_every: FLUSH_EVERY, keyframe_every: KEYFRAME_EVERY }
    }
}

/// Le journal, côté thread de télémétrie : décide quand prendre une ligne et la passe au thread
/// d'écriture.
pub struct Journal {
    sender: JournalSender,
    handle: Option<JoinHandle<()>>,
    started: Instant,
    /// Horloge du pilote au dernier cycle (s de jeu).
    clock: f64,
    last_settings: Option<Settings>,
    /// Horloge du pilote à la dernière ligne.
    last_sample: Option<f64>,
    last_valves: Option<Arc<ValvePanel>>,
    last_phase: Option<Phase>,
    last_paused: Option<bool>,
    link_lost: bool,
}

impl Journal {
    /// Démarre le thread « journal », qui écrit dans `<data_dir>/journaux/`. `base_url` et
    /// `read_interval` sont recopiés dans l'en-tête des fichiers.
    pub fn start(data_dir: &Path, base_url: &str, read_interval: Duration) -> Self {
        Self::start_with(data_dir, base_url, read_interval, WriterTimings::default())
    }

    pub fn start_with(data_dir: &Path, base_url: &str, read_interval: Duration, timings: WriterTimings) -> Self {
        let dir = data_dir.join(LOG_DIR);
        let shared = Arc::new(Shared::default());
        if let Ok(mut status) = shared.status.lock() {
            status.dir = dir.clone();
        }
        let (tx, rx) = mpsc::sync_channel(CHANNEL_CAPACITY);
        let writer_shared = Arc::clone(&shared);
        let url = base_url.to_string();
        let read_ms = read_interval.as_millis() as u64;
        let handle = thread::Builder::new()
            .name("journal".into())
            .spawn(move || Writer::new(dir, writer_shared, url, read_ms, timings).run(&rx))
            .ok();
        let tx = handle.as_ref().map(|_| tx);
        Self {
            sender: JournalSender { tx, shared },
            handle,
            started: Instant::now(),
            clock: 0.0,
            last_settings: None,
            last_sample: None,
            last_valves: None,
            last_phase: None,
            last_paused: None,
            link_lost: false,
        }
    }

    /// Journal sans thread : rien n'est écrit (essais).
    pub fn disabled() -> Self {
        Self {
            sender: JournalSender::disabled(),
            handle: None,
            started: Instant::now(),
            clock: 0.0,
            last_settings: None,
            last_sample: None,
            last_valves: None,
            last_phase: None,
            last_paused: None,
            link_lost: false,
        }
    }

    /// Pour les tableurs (voir [`super::logbook::Logbook`]).
    pub fn sender(&self) -> JournalSender {
        self.sender.clone()
    }

    /// Pour l'interface.
    pub fn monitor(&self) -> JournalMonitor {
        JournalMonitor(Arc::clone(&self.sender.shared))
    }

    fn stamp(&self) -> Stamp {
        Stamp { t: self.started.elapsed().as_secs_f64(), game: self.clock }
    }

    fn enabled(&self) -> bool {
        self.last_settings.as_ref().is_some_and(|s| s.journal.enabled)
    }

    fn reset_sampling(&mut self) {
        self.last_sample = None;
        self.last_valves = None;
        self.last_phase = None;
        self.last_paused = None;
    }

    /// Réglages du cycle : notés s'ils ont changé (y compris les modes et les ordres du joueur).
    pub fn settings(&mut self, settings: &Settings) {
        if self.last_settings.as_ref() == Some(settings) {
            return;
        }
        let was_enabled = self.enabled();
        let stamp = self.stamp();
        self.sender.send(Msg::Settings(stamp, Box::new(settings.clone())));
        if was_enabled && !settings.journal.enabled {
            self.sender.send(Msg::Close(stamp, "journal désactivé"));
            self.reset_sampling();
        }
        self.last_settings = Some(settings.clone());
    }

    /// Après chaque cycle de régulation : une ligne si c'est le moment (rythme réglé, alerte
    /// critique, changement de phase ou pause), et les événements du cycle.
    pub fn cycle(&mut self, pilot: &Pilot, values: &BTreeMap<String, Value>, report: &PilotReport, stats: &LinkStats) {
        self.clock = pilot.clock();
        let Some(js) = self.last_settings.as_ref().map(|s| s.journal.clone()) else { return };
        if !js.enabled {
            return;
        }
        let stamp = self.stamp();
        let mut now = false;
        if self.link_lost {
            self.link_lost = false;
            self.sender.send(Msg::Event(stamp, Event::Link { ok: true, error: None }));
            now = true;
        }
        let phase = report.key.phase.phase;
        if self.last_phase != Some(phase) {
            if let Some(from) = self.last_phase {
                let detail = report.key.phase.detail.french().to_string();
                self.sender.send(Msg::Event(stamp, Event::Phase { from, to: phase, detail }));
            }
            self.last_phase = Some(phase);
            now = true;
        }
        if self.last_paused != Some(report.game_paused) {
            if self.last_paused.is_some() {
                self.sender.send(Msg::Event(stamp, Event::Pause(report.game_paused)));
            }
            self.last_paused = Some(report.game_paused);
            now = true;
        }
        let alert = js.every_read_on_alert && report.alerts.iter().any(|a| a.level == Level::Critical);
        // Rythme en temps de jeu (l'horloge du pilote est gelée en pause : pas de ligne en pause).
        let due = js.interval_s <= 0.0 || self.last_sample.is_none_or(|last| self.clock - last >= js.interval_s - 1e-9);
        if !(now || alert || due) {
            return;
        }
        self.last_sample = Some(self.clock);
        let valves = pilot.valves();
        let valves = if self.last_valves.as_ref().is_some_and(|v| Arc::ptr_eq(v, &valves)) {
            None
        } else {
            self.last_valves = Some(Arc::clone(&valves));
            Some(valves)
        };
        let sample = Sample {
            stamp,
            unix_ms: unix_ms(),
            values: values.clone(),
            pilot: PilotState {
                modes: self.last_settings.as_ref().map(|s| s.modes).unwrap_or_default(),
                subsystems: report.subsystems.clone(),
                alerts: report.alerts.clone(),
                key: report.key.clone(),
                components: report.components.clone(),
                factors: pilot.component_factors(),
                model: {
                    let m = pilot.core_model();
                    (m.onset_extraction, m.slope_unit, m.onset_samples, m.slope_samples)
                },
                pids: pilot.pid_snapshots(),
                stats: *stats,
                commands_sent: report.commands_sent,
                game_paused: report.game_paused,
            },
            valves,
        };
        self.sender.send(Msg::Sample(Box::new(sample)));
    }

    /// Une commande du pilote et ce qu'elle est devenue (`took` : durée de l'envoi).
    pub fn command(&mut self, command: &Command, value: &str, outcome: &Outcome, took: Option<Duration>) {
        if !self.enabled() {
            return;
        }
        let event = Event::Command {
            subsystem: command.subsystem,
            variable: command.variable.clone(),
            value: value.to_string(),
            outcome: outcome.clone(),
            ms: took.map(|d| d.as_secs_f64() * 1000.0),
        };
        self.sender.send(Msg::Event(self.stamp(), event));
    }

    /// Le jeu ne répond plus : noté une fois par coupure (le retour est noté au cycle suivant).
    pub fn link_lost(&mut self, error: &str) {
        if self.link_lost || !self.enabled() {
            return;
        }
        self.link_lost = true;
        self.sender.send(Msg::Event(self.stamp(), Event::Link { ok: false, error: Some(error.to_string()) }));
    }

    /// Nouvelle adresse du jeu : le pilote repart de zéro (son horloge aussi).
    pub fn new_address(&mut self, url: &str) {
        self.clock = 0.0;
        self.reset_sampling();
        if self.enabled() {
            self.sender.send(Msg::Event(self.stamp(), Event::Address(url.to_string())));
        }
    }

    /// Ferme proprement les fichiers et attend la fin du thread d'écriture.
    pub fn finish(&mut self) {
        self.finish_because("fermeture du pilote");
    }

    /// Comme [`Self::finish`] ; `reason` va dans la ligne « fin ».
    pub fn finish_because(&mut self, reason: &str) {
        let Some(handle) = self.handle.take() else { return };
        if let Some(tx) = self.sender.tx.take() {
            // Envoi bloquant : le thread vide la file, l'arrêt passe forcément.
            let _ = tx.send(Msg::Stop(self.stamp(), reason.to_string()));
        }
        let _ = handle.join();
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Fichier du journal en cours : une suite de blocs gzip complets.
struct GzFile {
    name: String,
    path: PathBuf,
    /// Bloc gzip en cours, ou le fichier entre deux blocs.
    encoder: Option<GzEncoder<Counting>>,
    file: Option<Counting>,
    block_started: Instant,
}

impl GzFile {
    fn bytes(&self) -> u64 {
        match (&self.encoder, &self.file) {
            (Some(e), _) => e.get_ref().written,
            (None, Some(f)) => f.written,
            _ => 0,
        }
    }

    fn write_line(&mut self, line: &[u8]) -> io::Result<()> {
        if self.encoder.is_none() {
            let file = self.file.take().ok_or_else(|| io::Error::other("fichier fermé"))?;
            self.encoder = Some(GzEncoder::new(file, Compression::new(6)));
            self.block_started = Instant::now();
        }
        let encoder = self.encoder.as_mut().expect("bloc ouvert");
        encoder.write_all(line)?;
        encoder.write_all(b"\n")
    }

    /// Termine le bloc gzip en cours : tout ce qui précède est lisible sur le disque.
    fn end_block(&mut self) -> io::Result<()> {
        if let Some(encoder) = self.encoder.take() {
            let mut file = encoder.finish()?;
            file.flush()?;
            self.file = Some(file);
        }
        Ok(())
    }
}

/// Fichier qui compte les octets écrits.
struct Counting {
    file: File,
    written: u64,
}

impl Write for Counting {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.file.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Thread « journal » : écrit les tableurs et le journal complet.
struct Writer {
    dir: PathBuf,
    shared: Arc<Shared>,
    timings: WriterTimings,
    csv: Option<CsvFiles>,
    /// Horodatage du lancement, dans le nom des fichiers (2026-12-17_15h32m10).
    session: String,
    started_local: String,
    started_unix_ms: u64,
    base_url: String,
    read_ms: u64,
    part: u32,
    file: Option<GzFile>,
    settings: Option<Settings>,
    /// Dernières valeurs écrites (pour n'écrire que ce qui change).
    state: BTreeMap<String, Json>,
    valves: Vec<(String, Json)>,
    last_keyframe: Option<Instant>,
    last_stamp: Stamp,
    retry_at: Option<Instant>,
    records: u64,
    dropped_noted: u64,
    /// Place prise par les autres journaux complets (octets), à l'ouverture du fichier en cours.
    others_bytes: u64,
    others_files: usize,
    error: Option<String>,
}

impl Writer {
    fn new(dir: PathBuf, shared: Arc<Shared>, base_url: String, read_ms: u64, timings: WriterTimings) -> Self {
        let now = local_now();
        Self {
            dir,
            shared,
            timings,
            csv: None,
            session: now.file_stamp(),
            started_local: now.display(),
            started_unix_ms: unix_ms(),
            base_url,
            read_ms,
            part: 0,
            file: None,
            settings: None,
            state: BTreeMap::new(),
            valves: Vec::new(),
            last_keyframe: None,
            last_stamp: Stamp::default(),
            retry_at: None,
            records: 0,
            dropped_noted: 0,
            others_bytes: 0,
            others_files: 0,
            error: None,
        }
    }

    fn run(mut self, rx: &Receiver<Msg>) {
        self.csv = Some(CsvFiles::open(&self.dir));
        self.publish();
        loop {
            let wait = match &self.file {
                Some(f) if f.encoder.is_some() => self.timings.flush_every.saturating_sub(f.block_started.elapsed()),
                _ => Duration::from_secs(1),
            };
            match rx.recv_timeout(wait) {
                Ok(Msg::Stop(stamp, reason)) => {
                    self.last_stamp = stamp;
                    self.close(&reason);
                    return;
                }
                Ok(msg) => self.handle(msg),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.close("fermeture du pilote");
                    return;
                }
            }
            self.housekeeping();
        }
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Csv(kind, line) => {
                if let Some(csv) = &mut self.csv {
                    csv.write(kind, &line);
                }
            }
            Msg::Settings(stamp, settings) => {
                self.last_stamp = stamp;
                if let Some(old) = self.settings.take()
                    && settings.journal.enabled
                    && self.ensure_open_with(&settings)
                {
                    let changes = settings_changes(&old, &settings);
                    if !changes.is_empty() {
                        self.write(&record("reglages", stamp, [("changements", Json::Object(changes))]));
                    }
                    if old.journal.max_total_mb != settings.journal.max_total_mb {
                        self.enforce_space(&settings);
                    }
                }
                self.settings = Some(*settings);
                self.publish();
            }
            Msg::Sample(sample) => self.sample(*sample),
            Msg::Event(stamp, event) => {
                self.last_stamp = stamp;
                if self.ensure_open() {
                    self.write(&event_record(stamp, event));
                }
            }
            Msg::Close(stamp, reason) => {
                self.last_stamp = stamp;
                self.close(reason);
            }
            Msg::Stop(..) => {}
        }
    }

    fn enabled(&self) -> bool {
        self.settings.as_ref().is_some_and(|s| s.journal.enabled)
    }

    fn ensure_open(&mut self) -> bool {
        match self.settings.clone() {
            Some(settings) if settings.journal.enabled => self.ensure_open_with(&settings),
            _ => false,
        }
    }

    /// Ouvre un nouveau fichier si besoin (premier enregistrement, suite après la taille maximale,
    /// journal réactivé), avec son en-tête.
    fn ensure_open_with(&mut self, settings: &Settings) -> bool {
        if self.file.is_some() {
            return true;
        }
        if self.retry_at.is_some_and(|t| Instant::now() < t) {
            return false;
        }
        match self.open_next(settings) {
            Ok(()) => {
                self.retry_at = None;
                true
            }
            Err(e) => {
                self.fail(format!("journal complet non écrit : {e}"));
                false
            }
        }
    }

    fn open_next(&mut self, settings: &Settings) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        self.part += 1;
        let base = if self.part == 1 { self.session.clone() } else { format!("{}_suite{}", self.session, self.part) };
        // Deux pilotes lancés dans la même seconde : le second prend un autre nom.
        let mut attempt = 1;
        let (name, file) = loop {
            let name = if attempt == 1 { format!("{FILE_PREFIX}{base}{FILE_SUFFIX}") } else { format!("{FILE_PREFIX}{base}-{attempt}{FILE_SUFFIX}") };
            match OpenOptions::new().write(true).create_new(true).open(self.dir.join(&name)) {
                Ok(file) => break (name, file),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempt < 20 => attempt += 1,
                Err(e) => return Err(e),
            }
        };
        self.file = Some(GzFile {
            path: self.dir.join(&name),
            name: name.clone(),
            encoder: None,
            file: Some(Counting { file, written: 0 }),
            block_started: Instant::now(),
        });
        self.state.clear();
        self.last_keyframe = None;
        let header = json!({
            "type": "debut",
            "format": FORMAT_VERSION,
            "programme": concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION")),
            "fichier": name,
            "suite": self.part,
            "debut_local": self.started_local,
            "debut_unix_ms": self.started_unix_ms,
            "t": round3(self.last_stamp.t),
            "jeu": round3(self.last_stamp.game),
            "adresse": self.base_url,
            "lecture_ms": self.read_ms,
            "echantillon_s": settings.journal.interval_s,
            "modes": modes_json(settings.modes),
            "reglages": serde_json::to_value(settings).unwrap_or(Json::Null),
            "aide": HELP,
        });
        self.write(&header);
        self.enforce_space(settings);
        self.publish();
        Ok(())
    }

    fn write(&mut self, record: &Json) {
        let Some(file) = &mut self.file else { return };
        let line = match serde_json::to_vec(record) {
            Ok(line) => line,
            Err(_) => return,
        };
        match file.write_line(&line) {
            Ok(()) => self.records += 1,
            Err(e) => self.fail(format!("journal complet interrompu : {e}")),
        }
    }

    fn fail(&mut self, message: String) {
        self.file = None;
        self.error = Some(message);
        self.retry_at = Some(Instant::now() + RETRY_AFTER);
        self.publish();
    }

    fn sample(&mut self, sample: Sample) {
        self.last_stamp = sample.stamp;
        if !self.ensure_open() {
            return;
        }
        if let Some(valves) = &sample.valves {
            self.valves = flatten_valves(valves);
        }
        let mut now: BTreeMap<String, Json> = sample.values.iter().map(|(k, v)| (k.clone(), value_json(v))).collect();
        flatten_pilot(&sample.pilot, &mut now);
        now.extend(self.valves.iter().cloned());

        let keyframe = self.last_keyframe.is_none_or(|t| t.elapsed() >= self.timings.keyframe_every);
        let rec = if keyframe {
            self.last_keyframe = Some(Instant::now());
            let d = Json::Object(now.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
            record("etat", sample.stamp, [("unix_ms", json!(sample.unix_ms)), ("d", d)])
        } else {
            let d: Map<String, Json> =
                now.iter().filter(|(k, v)| self.state.get(*k) != Some(*v)).map(|(k, v)| (k.clone(), v.clone())).collect();
            let absent: Vec<&String> = self.state.keys().filter(|k| !now.contains_key(*k)).collect();
            let mut rec = record("mesure", sample.stamp, [("d", Json::Object(d))]);
            if !absent.is_empty() {
                rec["absents"] = json!(absent);
            }
            rec
        };
        self.write(&rec);
        self.state = now;
    }

    /// Toutes les secondes environ : bloc gzip terminé toutes les 10 s, suite dans un nouveau
    /// fichier au-delà de la taille maximale, lignes perdues notées.
    fn housekeeping(&mut self) {
        let dropped = self.shared.dropped.load(Ordering::Relaxed);
        if dropped > self.dropped_noted && self.file.is_some() {
            let lost = dropped - self.dropped_noted;
            self.dropped_noted = dropped;
            self.write(&record("perdus", self.last_stamp, [("nombre", json!(lost))]));
        }
        let due = self.file.as_ref().is_some_and(|f| f.encoder.is_some() && f.block_started.elapsed() >= self.timings.flush_every);
        if !due {
            return;
        }
        self.end_block();
        let limit = self.settings.as_ref().map_or(u64::MAX, |s| mb(s.journal.max_file_mb));
        if self.file.as_ref().is_some_and(|f| f.bytes() >= limit) {
            self.close("taille maximale du fichier atteinte : suite dans le fichier suivant");
        }
        self.publish();
    }

    fn end_block(&mut self) {
        let Some(file) = &mut self.file else { return };
        if let Err(e) = file.end_block() {
            self.fail(format!("journal complet interrompu : {e}"));
        }
    }

    /// Ferme le fichier en cours avec une ligne « fin ».
    fn close(&mut self, reason: &str) {
        if self.file.is_some() {
            self.write(&record("fin", self.last_stamp, [("raison", json!(reason))]));
            self.end_block();
            if let Some(file) = self.file.take() {
                self.others_bytes += file.bytes();
                self.others_files += 1;
            }
        }
        self.publish();
    }

    /// Efface les journaux complets les plus anciens au-delà de la place maximale (jamais le fichier en cours).
    fn enforce_space(&mut self, settings: &Settings) {
        let limit = mb(settings.journal.max_total_mb);
        let current = self.file.as_ref().map(|f| f.path.clone());
        let mut files = list_journals(&self.dir);
        files.sort_by(|a, b| a.modified.cmp(&b.modified).then_with(|| a.path.cmp(&b.path)));
        let mut total: u64 = files.iter().map(|f| f.bytes).sum();
        let mut kept = files.len();
        for f in &files {
            if total <= limit {
                break;
            }
            if Some(&f.path) == current.as_ref() {
                continue;
            }
            if fs::remove_file(&f.path).is_ok() {
                total -= f.bytes;
                kept -= 1;
            }
        }
        let current_bytes = self.file.as_ref().map_or(0, GzFile::bytes);
        self.others_bytes = total.saturating_sub(current_bytes);
        self.others_files = kept.saturating_sub(usize::from(current.is_some()));
    }

    fn publish(&self) {
        let Ok(mut status) = self.shared.status.lock() else { return };
        status.dir = self.dir.clone();
        status.recording = self.file.is_some();
        if let Some(file) = &self.file {
            status.file = Some(file.name.clone());
        }
        status.file_bytes = self.file.as_ref().map_or(0, GzFile::bytes);
        status.dir_bytes = self.others_bytes + status.file_bytes;
        status.files = self.others_files + usize::from(self.file.is_some());
        status.records = self.records;
        status.error = if self.enabled() { self.error.clone() } else { None };
    }
}

/// Un journal complet trouvé dans le dossier.
struct Found {
    path: PathBuf,
    bytes: u64,
    modified: SystemTime,
}

fn list_journals(dir: &Path) -> Vec<Found> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    entries
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with(FILE_PREFIX) && name.ends_with(FILE_SUFFIX)
        })
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            meta.is_file().then(|| Found {
                path: e.path(),
                bytes: meta.len(),
                modified: meta.modified().unwrap_or(UNIX_EPOCH),
            })
        })
        .collect()
}

fn mb(x: f64) -> u64 {
    (x.max(0.0) * 1_000_000.0) as u64
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Un enregistrement : type, horodatage, puis les champs donnés.
fn record<const N: usize>(kind: &str, stamp: Stamp, fields: [(&str, Json); N]) -> Json {
    let mut map = Map::new();
    map.insert("type".into(), json!(kind));
    map.insert("t".into(), json!(round3(stamp.t)));
    map.insert("jeu".into(), json!(round3(stamp.game)));
    for (k, v) in fields {
        map.insert(k.into(), v);
    }
    Json::Object(map)
}

fn event_record(stamp: Stamp, event: Event) -> Json {
    match event {
        Event::Command { subsystem, variable, value, outcome, ms } => {
            let (result, error) = match outcome {
                Outcome::Sent => ("envoyée", None),
                Outcome::DryRun => ("essai", None),
                Outcome::Failed(e) => ("refusée", Some(e)),
            };
            let mut rec = record(
                "commande",
                stamp,
                [("element", json!(code(subsystem))), ("variable", json!(variable)), ("valeur", json!(value)), ("resultat", json!(result))],
            );
            if let Some(e) = error {
                rec["erreur"] = json!(e);
            }
            if let Some(ms) = ms {
                rec["ms"] = json!(round3(ms));
            }
            rec
        }
        Event::Link { ok, error } => {
            let mut rec = record("liaison", stamp, [("ok", json!(ok))]);
            if let Some(e) = error {
                rec["erreur"] = json!(e);
            }
            rec
        }
        Event::Phase { from, to, detail } => {
            record("phase", stamp, [("de", json!(from.label())), ("vers", json!(to.label())), ("detail", json!(detail))])
        }
        Event::Pause(paused) => record("pause", stamp, [("pause", json!(paused))]),
        Event::Address(url) => record("adresse", stamp, [("adresse", json!(url))]),
    }
}

/// Code court de chaque élément, dans les clés du journal.
pub fn code(sub: Subsystem) -> &'static str {
    match sub {
        Subsystem::Safety => "securites",
        Subsystem::Rods => "barres",
        Subsystem::Boron => "bore",
        Subsystem::Primary => "primaire",
        Subsystem::Pressurizer => "pressuriseur",
        Subsystem::SteamGen => "gv",
        Subsystem::Turbine => "turbines",
        Subsystem::Condenser => "condenseur",
        Subsystem::Grid => "transfo",
    }
}

/// Nom d'un mode, à l'écran et dans le journal.
pub fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Manual => "OFF",
        Mode::Trial => "ESSAI",
        Mode::Auto => "AUTO",
    }
}

fn modes_json(modes: Modes) -> Json {
    Json::Object(Subsystem::ALL.iter().map(|s| (code(*s).to_string(), json!(mode_name(modes.get(*s))))).collect())
}

fn value_json(value: &Value) -> Json {
    match value {
        Value::Number(n) => num(*n),
        Value::Bool(b) => Json::Bool(*b),
        Value::Text(s) | Value::Json(s) => Json::String(s.clone()),
        Value::Null => Json::Null,
    }
}

fn num(x: f64) -> Json {
    serde_json::Number::from_f64(x).map_or(Json::Null, Json::Number)
}

fn opt(x: Option<f64>) -> Json {
    x.map_or(Json::Null, num)
}

/// Arrondi à `digits` décimales (valeurs calculées par le pilote, pour garder le journal lisible).
fn rounded(x: f64, digits: i32) -> Json {
    let k = 10f64.powi(digits);
    num((x * k).round() / k)
}

fn state_text(state: &LoopState) -> String {
    match state {
        LoopState::Manual => "OFF".into(),
        LoopState::Active => "actif".into(),
        LoopState::Waiting(why) => format!("attente : {}", why.french()),
        LoopState::Forced(why) => format!("forcé : {}", why.french()),
        LoopState::Held(why) => format!("suspendu : {}", why.french()),
    }
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::Info => "info",
        Level::Warning => "alerte",
        Level::Critical => "CRITIQUE",
    }
}

/// L'état du pilote à plat : une clé par valeur.
fn flatten_pilot(p: &PilotState, out: &mut BTreeMap<String, Json>) {
    for sub in Subsystem::ALL {
        out.insert(format!("mode.{}", code(sub)), json!(mode_name(p.modes.get(sub))));
    }
    for rep in &p.subsystems {
        let c = code(rep.subsystem);
        out.insert(format!("etat.{c}"), json!(state_text(&rep.state)));
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for (label, value) in &rep.lines {
            let label = label.french();
            let n = seen.entry(label).or_insert(0);
            *n += 1;
            let key = if *n == 1 { format!("{c}.{label}") } else { format!("{c}.{label} #{n}") };
            out.insert(key, json!(value));
        }
    }
    let k = &p.key;
    let mut put = |key: &str, value: Json| {
        out.insert(format!("pilote.{key}"), value);
    };
    put("phase", json!(k.phase.phase.label()));
    put("phase_stable", json!(k.phase.stable));
    put("phase_chauffe", json!(k.phase.heating));
    put("phase_detail", json!(k.phase.detail));
    put("programme_coeur", k.core_program.map_or(Json::Null, |c| json!(c.label())));
    put("consigne_coeur", num(k.core_temp_target));
    put("vitesse_chauffe", k.temp_rate.map_or(Json::Null, |r| rounded(r, 5)));
    put("puissance_mw", opt(k.power_mw));
    put("barres_extraction", opt(k.rods_extraction));
    put("condenseur_pret", k.condenser_ready.map_or(Json::Null, Json::Bool));
    put("s_par_minute_de_jeu", k.secs_per_game_minute.map_or(Json::Null, |s| rounded(s, 2)));
    put("turbines_declenchees", json!(k.turbine_tripped));
    put("pause", json!(p.game_paused));
    put("commandes_envoyees", json!(p.commands_sent));

    let alerts: Vec<String> =
        p.alerts.iter().map(|a| format!("{} [{}] {}", level_name(a.level), code(a.subsystem), a.message.french())).collect();
    out.insert("alertes".into(), json!(alerts));

    for (name, s) in &p.pids {
        let mut put = |key: &str, value: Json| {
            out.insert(format!("pid.{name}.{key}"), value);
        };
        put("consigne", opt(s.setpoint));
        put("mesure", opt(s.measure));
        put("p", num(s.p));
        put("i", num(s.i));
        put("d", num(s.d));
        put("sortie", opt(s.output));
        put("kp", num(s.gains.kp));
        put("ki", num(s.gains.ki));
        put("kd", num(s.gains.kd));
    }

    let f = &p.factors;
    for i in 0..f.sg_pumps.len() {
        out.insert(format!("facteur.gv{}", i + 1), num(f.sg_pumps[i]));
        out.insert(format!("facteur.debit_gv{}", i + 1), opt(f.sg_flow_per_pct[i]));
        out.insert(format!("facteur.turbine{}", i + 1), num(f.turbines[i]));
        out.insert(format!("facteur.primaire{}", i + 1), num(f.primary_pumps[i]));
    }
    out.insert("facteur.dosage".into(), num(f.dosing));
    out.insert("facteur.filtration".into(), num(f.filter));
    out.insert("facteur.condenseur".into(), num(f.circulation));
    let (onset, slope, onset_samples, slope_samples) = p.model;
    out.insert("modele.allumage_extraction".into(), num(onset));
    out.insert("modele.pente_sans_chimie".into(), num(slope));
    out.insert("modele.mesures_allumage".into(), json!(onset_samples));
    out.insert("modele.mesures_pente".into(), json!(slope_samples));
    for row in &p.components.rows {
        out.insert(format!("composant.{}.source", row.name.french()), json!(row.source));
        out.insert(format!("composant.{}.mesure", row.name.french()), json!(row.detail));
    }

    let s = &p.stats;
    out.insert("liaison.lectures_par_s".into(), rounded(s.reads_per_s, 1));
    out.insert("liaison.reponse_ms".into(), rounded(s.latency_ms, 1));
    out.insert("liaison.calcul_ms".into(), rounded(s.compute_ms, 2));
    out.insert("liaison.cadence_ms".into(), rounded(s.target_ms, 0));
    out.insert("liaison.commandes_en_attente".into(), json!(s.queued_commands));
    out.insert("liaison.reponse_commande_ms".into(), s.last_post_ms.map_or(Json::Null, |ms| rounded(ms, 1)));
}

fn flatten_valves(valves: &ValvePanel) -> Vec<(String, Json)> {
    let mut out = Vec::with_capacity(valves.len() * 3 + valves.pumps.len());
    for (name, v) in valves.iter() {
        out.push((format!("vanne.{name}.position"), num(v.position)));
        out.push((format!("vanne.{name}.actionneur"), json!(v.actuator)));
        let state = match (v.opened, v.closed) {
            (Some(true), _) => json!("ouverte"),
            (_, Some(true)) => json!("fermée"),
            (None, None) => Json::Null,
            _ => json!("entre-deux"),
        };
        out.push((format!("vanne.{name}.etat"), state));
    }
    // Pompes : pourquoi l'une d'elles ne tourne pas (interrupteur, courant, construction…). Le jeu
    // met « EnergySufficent » à faux dès qu'une pompe ne tourne pas (interrupteur sur arrêt, ou 0 %
    // demandé) : « sans courant » seulement si elle est active sans courant.
    for (id, p) in &valves.pumps {
        let state = match p {
            p if p.destroyed == Some(true) => "détruite",
            p if p.construction == Some(true) => "en construction",
            p if p.maintenance == Some(true) => "maintenance",
            p if p.active == Some(true) && p.energy == Some(false) => "sans courant",
            p if p.active == Some(true) => "en marche",
            p if p.active == Some(false) => "arrêtée",
            _ => "?",
        };
        out.push((format!("pompe.{id}.etat"), json!(state)));
    }
    out
}

/// Réglages à plat : « rods.target_temp » → valeur.
fn flatten_json(prefix: &str, value: &Json, out: &mut BTreeMap<String, Json>) {
    match value {
        Json::Object(map) => {
            for (k, v) in map {
                let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
                flatten_json(&key, v, out);
            }
        }
        other => {
            out.insert(prefix.to_string(), other.clone());
        }
    }
}

/// Ce qui a changé entre deux réglages : chemin → [avant, après], modes et ordres du joueur compris.
fn settings_changes(old: &Settings, new: &Settings) -> Map<String, Json> {
    let flat = |s: &Settings| {
        let mut out = BTreeMap::new();
        flatten_json("", &serde_json::to_value(s).unwrap_or(Json::Null), &mut out);
        out
    };
    let (before, after) = (flat(old), flat(new));
    let mut changes = Map::new();
    for (key, value) in &after {
        let previous = before.get(key).cloned().unwrap_or(Json::Null);
        if &previous != value {
            changes.insert(key.clone(), json!([previous, value]));
        }
    }
    for sub in Subsystem::ALL {
        let (a, b) = (old.modes.get(sub), new.modes.get(sub));
        if a != b {
            changes.insert(format!("mode.{}", code(sub)), json!([mode_name(a), mode_name(b)]));
        }
    }
    if new.rods.request.seq != old.rods.request.seq {
        let order = match new.rods.request.order {
            Some(CoreOrder::Start) => "démarrer le réacteur",
            Some(CoreOrder::Stop) => "mettre à l'arrêt",
            Some(CoreOrder::Insert) => "enfoncer les barres sans attendre",
            Some(CoreOrder::KeepHot) => "arrêter de refroidir",
            None => "aucun",
        };
        changes.insert("ordre.coeur".into(), json!([Json::Null, order]));
    }
    if new.maintenance.request.seq != old.maintenance.request.seq {
        let order = match new.maintenance.request.target {
            Some(MaintenanceTarget::Plant) => "mettre la centrale en maintenance".to_string(),
            Some(MaintenanceTarget::Loop(i)) => format!("mettre le circuit {} en maintenance", i + 1),
            None => "remettre en service".to_string(),
        };
        changes.insert("ordre.maintenance".into(), json!([Json::Null, order]));
    }
    if new.turbine.rearm_seq != old.turbine.rearm_seq {
        changes.insert("ordre.turbines".into(), json!([Json::Null, "réarmer"]));
    }
    if new.components.recalibrate_seq != old.components.recalibrate_seq {
        changes.insert("ordre.composants".into(), json!([Json::Null, "prendre l'état actuel comme référence"]));
    }
    changes
}

/// Relit un journal complet : toutes les lignes lisibles, même si le dernier bloc est incomplet
/// (pilote fermé brutalement).
pub fn read_records(path: &Path) -> io::Result<Vec<Json>> {
    let reader = BufReader::new(MultiGzDecoder::new(BufReader::new(File::open(path)?)));
    let mut out = Vec::new();
    for line in reader.lines() {
        let Ok(line) = line else { break };
        if let Ok(record) = serde_json::from_str(&line) {
            out.push(record);
        }
    }
    Ok(out)
}

/// Reconstitue toutes les valeurs à chaque ligne « etat » ou « mesure » : (t, valeurs).
pub fn replay(records: &[Json]) -> Vec<(f64, BTreeMap<String, Json>)> {
    let mut state: BTreeMap<String, Json> = BTreeMap::new();
    let mut out = Vec::new();
    for rec in records {
        let kind = rec["type"].as_str().unwrap_or_default();
        if kind != "etat" && kind != "mesure" {
            continue;
        }
        if kind == "etat" {
            state.clear();
        }
        if let Some(d) = rec["d"].as_object() {
            for (k, v) in d {
                state.insert(k.clone(), v.clone());
            }
        }
        if let Some(absent) = rec["absents"].as_array() {
            for k in absent.iter().filter_map(Json::as_str) {
                state.remove(k);
            }
        }
        out.push((rec["t"].as_f64().unwrap_or_default(), state.clone()));
    }
    out
}

/// Date et heure locales (horloge de Windows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}

impl LocalTime {
    /// « 2026-12-17_15h32m10 » (nom de fichier, trié dans l'ordre chronologique).
    pub fn file_stamp(&self) -> String {
        format!("{:04}-{:02}-{:02}_{:02}h{:02}m{:02}", self.year, self.month, self.day, self.hour, self.minute, self.second)
    }

    /// « 2026-12-17 15:32:10 ».
    pub fn display(&self) -> String {
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", self.year, self.month, self.day, self.hour, self.minute, self.second)
    }
}

/// Heure locale du PC.
#[cfg(windows)]
pub fn local_now() -> LocalTime {
    /// SYSTEMTIME de Windows.
    #[repr(C)]
    #[derive(Default)]
    struct SystemTimeC {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(time: *mut SystemTimeC);
    }
    let mut t = SystemTimeC::default();
    // SAFETY : GetLocalTime remplit simplement la structure, qui est valide et à nous.
    unsafe { GetLocalTime(&mut t) };
    LocalTime { year: t.year, month: t.month, day: t.day, hour: t.hour, minute: t.minute, second: t.second }
}

/// Hors Windows : heure UTC (le pilote est fait pour Windows).
#[cfg(not(windows))]
pub fn local_now() -> LocalTime {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Jours depuis 1970 → date civile (algorithme de H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    LocalTime {
        year: year as u16,
        month: month as u16,
        day: day as u16,
        hour: (rest / 3600) as u16,
        minute: (rest % 3600 / 60) as u16,
        second: (rest % 60) as u16,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::plant::parse_valve_panel;
    use crate::sim::Sim;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pilote-journal-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn journals(dir: &Path) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = list_journals(&dir.join(LOG_DIR)).into_iter().map(|f| f.path).collect();
        files.sort();
        files
    }

    /// Fait tourner pilote + faux jeu, avec le journal, comme le thread de télémétrie
    /// (`seconds` de jeu, une lecture toutes les `dt` s). Renvoie le temps passé dans le journal (s).
    fn run(journal: &mut Journal, sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, seconds: f64, dt: f64) -> f64 {
        let mut spent = 0.0;
        let steps = (seconds / dt).round() as usize;
        for i in 0..steps {
            let values = sim.values();
            if i % 50 == 0 {
                pilot.set_valves(parse_valve_panel(&sim.valve_panel_json()).unwrap());
            }
            let start = Instant::now();
            journal.settings(settings);
            spent += start.elapsed().as_secs_f64();
            for command in pilot.step(&values, settings, dt) {
                let text = command.value.format(&settings.commands);
                let outcome = if command.trial {
                    Outcome::DryRun
                } else {
                    sim.post(&command.variable, &text).unwrap();
                    Outcome::Sent
                };
                let start = Instant::now();
                journal.command(&command, &text, &outcome, Some(Duration::from_millis(2)));
                spent += start.elapsed().as_secs_f64();
                pilot.record(&command, text, outcome);
            }
            let report = pilot.report();
            let start = Instant::now();
            journal.cycle(pilot, &values, &report, &LinkStats::default());
            spent += start.elapsed().as_secs_f64();
            sim.step(dt);
        }
        spent
    }

    fn all_auto() -> Settings {
        let mut settings = Settings::default();
        settings.rods.target_temp = 310.0;
        for s in Subsystem::ALL {
            settings.modes.set(s, Mode::Auto);
        }
        settings
    }

    #[test]
    fn le_journal_complet_se_relit_a_l_identique() {
        let dir = temp_dir("relu");
        let mut journal = Journal::start(&dir, "http://localhost:8785/", Duration::from_millis(100));
        let mut sim = Sim::new();
        let mut pilot = Pilot::new();
        let mut settings = all_auto();
        settings.modes.set(Subsystem::Boron, Mode::Trial);
        run(&mut journal, &mut sim, &mut pilot, &settings, 60.0, 0.1);
        // Un changement de réglage et de mode, noté à l'instant près.
        settings.rods.target_temp = 305.0;
        settings.modes.set(Subsystem::Turbine, Mode::Manual);
        run(&mut journal, &mut sim, &mut pilot, &settings, 30.0, 0.1);
        let last_values = sim.values();
        let last_clock = pilot.clock();
        let status = journal.monitor().status();
        journal.finish();

        let files = journals(&dir);
        assert_eq!(files.len(), 1, "un fichier par lancement : {files:?}");
        let name = files[0].file_name().unwrap().to_string_lossy().to_string();
        assert!(name.starts_with(FILE_PREFIX) && name.ends_with(FILE_SUFFIX), "{name}");
        assert_eq!(status.file.as_deref(), Some(name.as_str()));
        let records = read_records(&files[0]).unwrap();
        let kinds: Vec<&str> = records.iter().map(|r| r["type"].as_str().unwrap()).collect();
        assert_eq!(kinds.first(), Some(&"debut"));
        assert_eq!(kinds.last(), Some(&"fin"));
        assert_eq!(records[0]["format"], json!(FORMAT_VERSION));
        assert_eq!(records[0]["reglages"]["rods"]["target_temp"], json!(310.0));
        assert_eq!(records[0]["modes"]["bore"], json!("ESSAI"));

        // Une ligne toutes les 0,5 s de jeu : 90 s → environ 180 lignes (plus celles des changements).
        let samples = replay(&records);
        assert!((175..=200).contains(&samples.len()), "{} lignes", samples.len());
        assert!(kinds.iter().filter(|k| **k == "etat").count() >= 1);
        let deltas = records.iter().filter(|r| r["type"] == "mesure").map(|r| r["d"].as_object().unwrap().len());
        let full = records.iter().find(|r| r["type"] == "etat").unwrap()["d"].as_object().unwrap().len();
        assert!(deltas.clone().all(|n| n < full), "les lignes « mesure » ne gardent que ce qui change");

        // L'état reconstitué à la fin est celui du jeu et du pilote.
        let (_, last) = samples.last().unwrap();
        for name in ["CORE_TEMP", "RODS_POS_ACTUAL", "CHEM_BORON_PPM", "CONDENSER_VACUUM"] {
            let expected = value_json(&last_values[name]);
            let got = &last[name];
            let (Some(e), Some(g)) = (expected.as_f64(), got.as_f64()) else { panic!("{name} : {got} / {expected}") };
            assert!((e - g).abs() < 1.0, "{name} : {g} au lieu de {e}");
        }
        assert_eq!(last["mode.turbines"], json!("OFF"));
        assert_eq!(last["mode.barres"], json!("AUTO"));
        assert_eq!(last["pilote.consigne_coeur"], json!(305.0));
        assert!(last.contains_key("etat.barres") && last.contains_key("barres.Programme"), "cartes du pilote");
        assert!(last["pid.barres.sortie"].is_number() && last["pid.barres.kp"].is_number(), "PID des barres");
        assert!(last.keys().any(|k| k.starts_with("pid.gv1.")), "PID des GV");
        assert!(last.keys().any(|k| k.starts_with("vanne.")), "tableau des vannes");
        assert!(last["facteur.turbine1"].is_number());
        let jeu = records.iter().rev().find(|r| r["type"] == "mesure").unwrap()["jeu"].as_f64().unwrap();
        assert!((jeu - last_clock).abs() <= 0.6, "horloge de jeu {jeu} / {last_clock}");

        // Événements : commandes (envoyées et essais), réglages et modes.
        let commands: Vec<&Json> = records.iter().filter(|r| r["type"] == "commande").collect();
        assert!(commands.iter().any(|c| c["resultat"] == "envoyée" && c["element"] == "barres"));
        assert!(commands.iter().any(|c| c["resultat"] == "essai" && c["element"] == "bore"));
        let change = records.iter().find(|r| r["type"] == "reglages").expect("changement de réglages");
        assert_eq!(change["changements"]["rods.target_temp"], json!([310.0, 305.0]));
        assert_eq!(change["changements"]["mode.turbines"], json!(["AUTO", "OFF"]));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn suite_dans_un_nouveau_fichier_et_place_limitee() {
        let dir = temp_dir("rotation");
        let logs = dir.join(LOG_DIR);
        fs::create_dir_all(&logs).unwrap();
        // Trois vieux journaux de 300 ko (le plus ancien d'abord).
        let old = SystemTime::now() - Duration::from_secs(3600);
        for (i, name) in ["journal_2020-01-01_10h00m00", "journal_2020-01-02_10h00m00", "journal_2020-01-03_10h00m00"].iter().enumerate() {
            let path = logs.join(format!("{name}{FILE_SUFFIX}"));
            fs::write(&path, vec![0u8; 300_000]).unwrap();
            File::options().write(true).open(&path).unwrap().set_modified(old + Duration::from_secs(i as u64 * 60)).unwrap();
        }
        let timings = WriterTimings { flush_every: Duration::from_millis(20), keyframe_every: Duration::from_millis(100) };
        let mut journal = Journal::start_with(&dir, "", Duration::from_millis(100), timings);
        let mut settings = all_auto();
        // Fichiers de 10 ko au plus, 700 ko en tout (sans passer par `sanitize`, qui impose 1 Mo au moins).
        settings.journal.max_file_mb = 0.01;
        settings.journal.max_total_mb = 0.7;
        settings.journal.interval_s = 0.0;
        let mut sim = Sim::new();
        let mut pilot = Pilot::new();
        for _ in 0..40 {
            run(&mut journal, &mut sim, &mut pilot, &settings, 2.0, 0.1);
            thread::sleep(Duration::from_millis(30));
        }
        journal.finish();

        let files = journals(&dir);
        let names: Vec<String> = files.iter().map(|f| f.file_name().unwrap().to_string_lossy().to_string()).collect();
        assert!(!names.iter().any(|n| n.starts_with("journal_2020-01-01")), "le plus ancien est effacé : {names:?}");
        assert!(names.iter().any(|n| n.contains("_suite")), "suite dans un nouveau fichier : {names:?}");
        let sizes: Vec<u64> = files.iter().map(|f| fs::metadata(f).unwrap().len()).collect();
        let total: u64 = sizes.iter().sum();
        // Le fichier en cours n'est jamais effacé : la place peut dépasser d'un fichier au plus.
        let biggest = sizes.iter().copied().max().unwrap_or(0);
        assert!(total <= mb(settings.journal.max_total_mb) + biggest, "place limitée : {total} octets");
        // Chaque suite commence par un en-tête et un état complet, et se relit seule.
        let suite = files.iter().find(|f| f.to_string_lossy().contains("_suite")).unwrap();
        let records = read_records(suite).unwrap();
        assert_eq!(records[0]["type"], "debut");
        assert!(records[0]["suite"].as_u64().unwrap() >= 2);
        let first_sample = records.iter().find(|r| r["type"] == "etat" || r["type"] == "mesure").unwrap();
        assert_eq!(first_sample["type"], "etat");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn un_disque_trop_lent_ne_bloque_jamais_la_lecture() {
        // File pleine (thread d'écriture absent) : les envois reviennent tout de suite et sont comptés.
        let (tx, _rx) = mpsc::sync_channel(4);
        let sender = JournalSender { tx: Some(tx), shared: Arc::default() };
        let start = Instant::now();
        for i in 0..1000 {
            sender.csv(CsvKind::Trace, format!("ligne {i}"));
        }
        assert!(start.elapsed() < Duration::from_millis(200));
        assert_eq!(JournalMonitor(Arc::clone(&sender.shared)).status().dropped, 996);
    }

    #[test]
    fn journal_desactive_puis_reactive() {
        let dir = temp_dir("desactive");
        let mut journal = Journal::start(&dir, "", Duration::from_millis(100));
        let mut settings = all_auto();
        let mut sim = Sim::new();
        let mut pilot = Pilot::new();
        run(&mut journal, &mut sim, &mut pilot, &settings, 5.0, 0.1);
        settings.journal.enabled = false;
        run(&mut journal, &mut sim, &mut pilot, &settings, 5.0, 0.1);
        settings.journal.enabled = true;
        run(&mut journal, &mut sim, &mut pilot, &settings, 5.0, 0.1);
        journal.finish();
        let files = journals(&dir);
        assert_eq!(files.len(), 2, "un nouveau fichier après la réactivation : {files:?}");
        let first = read_records(&files[0]).unwrap();
        assert_eq!(first.last().unwrap()["raison"], "journal désactivé");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Taille et coût du journal sur une heure de faux jeu tout en AUTO, lu 10 fois par seconde
    /// (`cargo test --release -- --ignored --nocapture taille_du_journal`).
    #[test]
    #[ignore]
    fn taille_du_journal() {
        for interval in [0.0, 0.5, 1.0] {
            let dir = temp_dir(&format!("taille-{interval}"));
            let mut journal = Journal::start(&dir, "", Duration::from_millis(100));
            let mut settings = all_auto();
            settings.journal.interval_s = interval;
            let mut sim = Sim::new();
            let mut pilot = Pilot::new();
            let spent = run(&mut journal, &mut sim, &mut pilot, &settings, 3600.0, 0.1);
            journal.finish();
            let files = journals(&dir);
            let bytes: u64 = files.iter().map(|f| fs::metadata(f).unwrap().len()).sum();
            let records = read_records(&files[0]).unwrap();
            let keys = replay(&records).last().map_or(0, |(_, s)| s.len());
            println!(
                "ligne toutes les {interval} s : {:.1} Mo par heure de jeu, {} lignes, {keys} valeurs, {:.3} ms par lecture dans le thread de télémétrie",
                bytes as f64 / 1e6,
                records.len(),
                spent * 1000.0 / 36_000.0
            );
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn le_journal_coute_peu_au_thread_de_lecture() {
        let dir = temp_dir("cout");
        let mut journal = Journal::start(&dir, "", Duration::from_millis(100));
        let mut settings = all_auto();
        settings.journal.interval_s = 0.0; // une ligne à chaque lecture : le cas le plus lourd
        let mut sim = Sim::new();
        let mut pilot = Pilot::new();
        let spent = run(&mut journal, &mut sim, &mut pilot, &settings, 60.0, 0.1);
        journal.finish();
        let per_read_ms = spent * 1000.0 / 600.0;
        assert!(per_read_ms < 2.0, "{per_read_ms:.3} ms par lecture");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn heure_locale_lisible() {
        let t = LocalTime { year: 2026, month: 12, day: 17, hour: 9, minute: 5, second: 3 };
        assert_eq!(t.file_stamp(), "2026-12-17_09h05m03");
        assert_eq!(t.display(), "2026-12-17 09:05:03");
        let now = local_now();
        assert!(now.year >= 2024 && (1..=12).contains(&now.month) && (1..=31).contains(&now.day) && now.hour < 24);
    }
}
