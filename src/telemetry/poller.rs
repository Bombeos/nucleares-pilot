//! Boucle de télémétrie et de régulation, répartie sur trois threads pour que rien n'attende rien :
//!
//! - « telemetrie » lit `WEBSERVER_BATCH_GET` à cadence régulière, fait tourner le pilote
//!   ([`Pilot`]) sur chaque lecture et publie le résultat pour l'interface ;
//! - « commandes » envoie au jeu les commandes (POST) du pilote, dans l'ordre, sans retarder la
//!   lecture suivante ; une commande pas encore partie est remplacée par une plus récente sur la
//!   même variable, et celles des sécurités passent devant ;
//! - « vannes » relit `VALVE_PANEL_JSON` (réponse volumineuse) toutes les 5 s et `RESISTOR_BANKS_JSON`
//!   (état des bancs de résistances, petite réponse) toutes les secondes ;
//! - « journal » écrit sur le disque le journal complet et les tableurs (voir `journal.rs`) : le
//!   thread de télémétrie lui passe seulement des copies, sans jamais attendre le disque.
//!
//! La cadence suit la vitesse du jeu : à ×3, le jeu avance trois fois plus vite, le pilote lit donc
//! trois fois plus souvent (dans la limite de [`MIN_PERIOD`]), pour garder le même pas en temps de
//! jeu. Jeu en pause : lecture lente, les régulateurs sont gelés (voir [`Pilot::step`]).
//!
//! L'interface reçoit seulement le dernier état : si elle est masquée ou occupée, les lectures
//! intermédiaires ne s'accumulent pas en mémoire.
//!
//! La régulation tourne ici et non dans l'interface : elle continue même si la fenêtre est
//! réduite ou masquée.
//!
//! Ce que le pilote apprend des composants (améliorations, voir `control/components.rs`) est relu au
//! lancement et réécrit dans `data/composants.json` : tout de suite quand une référence ou une
//! capacité change, sinon au plus toutes les [`COMPONENTS_SAVE_INTERVAL`], et à la fermeture. Même
//! chose pour le modèle du cœur (`control/core_model.rs`, `data/modele_coeur.json`), réécrit tout de
//! suite après chaque allumage du cœur.
//!
//! Un plantage (panic) dans un cycle n'arrête plus le thread : il est rattrapé (voir [`guarded`]),
//! noté dans `data/erreurs.txt` par `main.rs`, et le pilote repart de zéro depuis les valeurs du jeu
//! (voir [`Worker::recover`]), avec une alerte dans la fenêtre. Avant, le thread s'arrêtait : plus
//! aucune lecture ni régulation jusqu'à la relance du programme.

use std::cell::Cell;
use std::collections::VecDeque;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::lang::{text, tr};
use super::client::{ClientError, GameClient};
use super::journal::{Journal, JournalMonitor, JournalStatus};
use super::logbook::Logbook;
use super::saves::SaveFolder;
use super::values::BatchData;
use crate::config::Config;
use crate::control::inventory::Inventory;
use crate::control::plant::{ValvePanel, num, parse_resistor_banks, parse_valve_panel};
use crate::control::savegame::SaveNote;
use crate::control::wear::WearReport;
use crate::control::{Alert, Command, ComponentBook, CoreModel, Level, Outcome, Pilot, PilotReport, Settings, Subsystem};

/// Intervalle minimal entre deux tentatives quand le jeu ne répond pas.
const RETRY_INTERVAL: Duration = Duration::from_secs(1);
/// Cadence la plus rapide, même à grande vitesse de jeu (le jeu doit aussi répondre aux autres).
pub const MIN_PERIOD: Duration = Duration::from_millis(40);
/// Cadence quand le jeu est en pause : les valeurs ne bougent pas, inutile de le solliciter.
const PAUSED_PERIOD: Duration = Duration::from_millis(500);
/// Intervalle de relecture de l'état des vannes (VALVE_PANEL_JSON, réponse volumineuse).
const VALVE_PANEL_INTERVAL: Duration = Duration::from_secs(5);
/// Intervalle de relecture de l'usure des composants (MAINTENANCE_REPORT_HTML) et de l'inventaire
/// (INVENTORY_HTML), qui changent lentement.
const WEAR_INTERVAL: Duration = Duration::from_secs(30);
/// Intervalle de relecture de l'état des bancs de résistances (RESISTOR_BANKS_JSON, petite réponse) :
/// après une manœuvre d'un interrupteur, la carte suit en une seconde au lieu de cinq.
const RESISTOR_BANKS_INTERVAL: Duration = Duration::from_secs(1);
/// Temps laissé au thread, à la fermeture, pour rendre la main proprement (bore, vannes).
pub const SHUTDOWN_GRACE: Duration = Duration::from_millis(1500);
/// Échecs de lecture gardés pour l'interface tant qu'elle ne les a pas lus.
const MAX_FAILURES_QUEUED: usize = 8;
/// Constante de temps des moyennes glissantes de la cadence et du temps de réponse (s).
const STATS_TAU_S: f64 = 3.0;
/// Écriture des mesures des composants au plus à cet intervalle (hors changement de référence).
pub const COMPONENTS_SAVE_INTERVAL: Duration = Duration::from_secs(60);
/// Durée d'affichage de l'alerte après le dernier plantage rattrapé.
const CAUGHT_ALERT_FOR: Duration = Duration::from_secs(120);

thread_local! {
    /// Vrai pendant un passage protégé par [`guarded`] dans ce thread.
    static GUARDED: Cell<bool> = const { Cell::new(false) };
}

/// Vrai si un plantage dans le thread courant va être rattrapé : le crochet de plantage de
/// `main.rs` le note alors dans `erreurs.txt` sans boîte de message, et le programme continue.
pub fn panic_is_caught() -> bool {
    GUARDED.with(Cell::get)
}

/// Exécute `f` en rattrapant un plantage : rend son message au lieu d'arrêter le thread.
fn guarded<R>(f: impl FnOnce() -> R) -> Result<R, String> {
    let outer = GUARDED.with(|g| g.replace(true));
    let result = panic::catch_unwind(AssertUnwindSafe(f));
    GUARDED.with(|g| g.set(outer));
    result.map_err(|payload| {
        payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_string()))
            .unwrap_or_else(|| tr!("plantage sans message").to_string())
    })
}

/// Plantages rattrapés dans le pilote, pour l'alerte de la fenêtre.
#[derive(Debug, Default)]
struct Caught {
    message: String,
    /// Cycles plantés d'affilée (remis à zéro par un cycle réussi).
    streak: u64,
    total: u64,
    last: Option<Instant>,
}

impl Caught {
    fn alert(&self) -> Option<Alert> {
        let last = self.last.filter(|at| at.elapsed() <= CAUGHT_ALERT_FOR)?;
        let ago = last.elapsed().as_secs();
        let message = if self.streak >= 2 {
            text!(
                "Erreur interne du pilote à chaque cycle ({} fois d'affilée) : les automatismes n'envoient plus rien, \
                 reprends la main. Détail : {} (voir data/erreurs.txt)",
                self.streak, self.message
            )
        } else {
            text!(
                "Erreur interne du pilote rattrapée il y a {ago} s ({} depuis le lancement) : automatismes relancés depuis \
                 les valeurs du jeu, vérifie la centrale. Détail : {} (voir data/erreurs.txt)",
                self.total, self.message
            )
        };
        Some(Alert { level: Level::Critical, subsystem: Subsystem::Safety, message })
    }
}

/// Santé de la boucle de lecture, affichée en haut de la fenêtre.
#[derive(Debug, Clone, Copy, Default)]
pub struct LinkStats {
    /// Lectures réussies depuis le lancement (ou le dernier changement d'adresse).
    pub reads: u64,
    /// Lectures par seconde (moyenne glissante).
    pub reads_per_s: f64,
    /// Temps de réponse du jeu (moyenne glissante, ms).
    pub latency_ms: f64,
    /// Cadence visée en ce moment (ms) : réglage, divisé par la vitesse du jeu.
    pub target_ms: f64,
    /// Durée du calcul du pilote au dernier cycle (ms).
    pub compute_ms: f64,
    /// Commandes en attente d'envoi.
    pub queued_commands: usize,
    /// Temps de réponse du jeu au dernier envoi de commande (ms).
    pub last_post_ms: Option<f64>,
    /// Vitesse du jeu (GAME_SIM_SPEED) à la dernière lecture.
    pub sim_speed: Option<f64>,
}

/// Message envoyé par le thread de télémétrie.
#[derive(Debug)]
pub enum PollEvent {
    /// Lecture réussie ; `at` est l'instant estimé où le jeu a relevé ses valeurs.
    Batch { data: BatchData, latency: Duration, at: Instant, stats: LinkStats },
    /// Lecture en échec (jeu fermé, délai dépassé, réponse illisible…).
    Failure { error: String },
    /// État du pilote après un cycle de régulation.
    Pilot(Box<PilotReport>),
}

/// Ordre envoyé au thread de télémétrie.
#[derive(Debug)]
pub enum PollerCommand {
    /// Change l'adresse du jeu (prend effet immédiatement).
    SetBaseUrl(String),
    /// Suspend ou reprend les lectures (et donc la régulation).
    SetPaused(bool),
    /// Arrête le thread. Le texte (en français) va à la fin du journal : ce qui a fermé le pilote.
    Shutdown(String),
    /// Répond dès que le thread écoute ses ordres : il marche encore.
    Ping(Sender<()>),
}

/// De quoi arrêter la régulation sans tenir le [`Poller`] : la fenêtre s'en sert à la fermeture, le
/// sauvetage après un plantage (voir `update/rescue.rs`).
#[derive(Clone)]
pub struct Stopper {
    commands: Sender<PollerCommand>,
    mailbox: Arc<Mailbox>,
    done: Arc<Mutex<Receiver<()>>>,
}

impl Stopper {
    /// Vrai si le thread de régulation répond en moins de `within`.
    pub fn is_alive(&self, within: Duration) -> bool {
        let (reply, answer) = mpsc::channel();
        self.commands.send(PollerCommand::Ping(reply)).is_ok() && answer.recv_timeout(within).is_ok()
    }

    /// Arrête la régulation et attend que ses dernières commandes soient parties, au plus `grace`.
    /// Sans effet si elle est déjà arrêtée.
    pub fn stop(&self, grace: Duration, reason: &str) {
        let _ = self.commands.send(PollerCommand::Shutdown(reason.to_string()));
        // Verrou pris : le même arrêt est déjà en cours.
        if let Ok(done) = self.done.try_lock() {
            let _ = done.recv_timeout(grace);
        }
    }

    /// Dernier état du pilote que la fenêtre n'a pas lu : ce qui s'est passé depuis qu'elle a planté.
    pub fn unread_report(&self) -> Option<Box<PilotReport>> {
        self.mailbox.take().into_iter().find_map(|event| match event {
            PollEvent::Pilot(report) => Some(report),
            _ => None,
        })
    }
}

/// Boîte aux lettres de l'interface : seuls la dernière lecture et le dernier état du pilote sont
/// gardés (les précédents, pas encore lus, sont remplacés), avec les derniers échecs.
#[derive(Debug, Default)]
struct Mailbox(Mutex<Vec<PollEvent>>);

impl Mailbox {
    fn push(&self, event: PollEvent) {
        let Ok(mut events) = self.0.lock() else { return };
        match &event {
            PollEvent::Batch { .. } => events.retain(|e| !matches!(e, PollEvent::Batch { .. })),
            PollEvent::Pilot(_) => events.retain(|e| !matches!(e, PollEvent::Pilot(_))),
            PollEvent::Failure { .. } => {
                let failures = events.iter().filter(|e| matches!(e, PollEvent::Failure { .. })).count();
                if failures >= MAX_FAILURES_QUEUED
                    && let Some(i) = events.iter().position(|e| matches!(e, PollEvent::Failure { .. }))
                {
                    events.remove(i);
                }
            }
        }
        events.push(event);
    }

    fn take(&self) -> Vec<PollEvent> {
        self.0.lock().map(|mut events| std::mem::take(&mut *events)).unwrap_or_default()
    }
}

pub struct Poller {
    stopper: Stopper,
    mailbox: Arc<Mailbox>,
    journal: JournalMonitor,
}

impl Poller {
    /// Démarre les threads. `settings` est partagé avec l'interface (modes, consignes) ;
    /// `notify` est appelé après chaque lecture (l'interface s'en sert pour se redessiner).
    pub fn spawn(config: &Config, settings: Arc<Mutex<Settings>>, notify: impl Fn() + Send + 'static) -> Result<Self, ClientError> {
        let client = Arc::new(GameClient::new(&config.base_url, config.request_timeout)?);
        let (command_tx, command_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let mailbox = Arc::new(Mailbox::default());
        let interval = config.poll_interval;
        let timeout = config.request_timeout;
        let data_dir = config.data_dir.clone();
        let handover = config.resume.as_ref().map(|r| r.pilot.clone()).unwrap_or_default();

        let sender = CommandSender::spawn()?;
        let valves = ValveReader::spawn(Arc::clone(&client))?;
        let journal = Journal::start(&data_dir, &config.base_url, interval);
        let monitor = journal.monitor();
        let worker_mailbox = Arc::clone(&mailbox);
        thread::Builder::new()
            .name("telemetrie".into())
            .spawn(move || {
                let (book, message) = ComponentBook::load(&data_dir);
                let (model, model_message) = CoreModel::load(&data_dir);
                let mut worker = Worker {
                    client,
                    pilot: Pilot::with_components(book, message)
                        .with_core_model(model, model_message)
                        .with_handover(&handover),
                    logbook: Logbook::new(journal.sender()),
                    journal,
                    data_dir,
                    components_saved: Instant::now(),
                    settings,
                    mailbox: worker_mailbox,
                    sender,
                    valves,
                    last_batch: None,
                    stats: LinkStats::default(),
                    caught: Caught::default(),
                };
                worker.run(interval, timeout, command_rx, notify);
                let _ = done_tx.send(());
            })
            .map_err(|e| ClientError::Setup(e.to_string()))?;

        let stopper = Stopper { commands: command_tx, mailbox: Arc::clone(&mailbox), done: Arc::new(Mutex::new(done_rx)) };
        Ok(Self { stopper, mailbox, journal: monitor })
    }

    /// État du journal sur le disque (fichier en cours, taille, erreur).
    pub fn journal_status(&self) -> JournalStatus {
        self.journal.status()
    }

    /// Récupère les messages arrivés depuis le dernier appel, sans attendre.
    pub fn drain(&self) -> impl Iterator<Item = PollEvent> + use<> {
        self.mailbox.take().into_iter()
    }

    pub fn send(&self, command: PollerCommand) {
        // Si le thread est déjà arrêté, il n'y a rien à faire.
        let _ = self.stopper.commands.send(command);
    }

    pub fn stopper(&self) -> Stopper {
        self.stopper.clone()
    }
}

impl Drop for Poller {
    fn drop(&mut self) {
        // On laisse au thread un court délai pour arrêter proprement les injections de bore et
        // rendre les vannes au jeu ; au-delà, on ferme quand même.
        self.stopper.stop(SHUTDOWN_GRACE, "fermeture du pilote");
    }
}

/// Cadence de lecture : le réglage, divisé par la vitesse du jeu (même pas en temps de jeu),
/// jamais plus vite que [`MIN_PERIOD`] ; lente quand le jeu est en pause.
pub fn period_for(interval: Duration, sim_speed: Option<f64>, game_paused: bool) -> Duration {
    if game_paused {
        return interval.max(PAUSED_PERIOD);
    }
    let speed = sim_speed.filter(|s| s.is_finite() && *s >= 1.0).unwrap_or(1.0);
    interval.div_f64(speed).max(MIN_PERIOD.min(interval))
}

struct Worker {
    client: Arc<GameClient>,
    pilot: Pilot,
    /// Tableurs (data/journaux/) : cœur chaque seconde, et toutes les commandes.
    logbook: Logbook,
    /// Journal complet (data/journaux/journal_*.jsonl.gz).
    journal: Journal,
    /// Dossier de données (mesures des composants).
    data_dir: PathBuf,
    components_saved: Instant,
    settings: Arc<Mutex<Settings>>,
    mailbox: Arc<Mailbox>,
    sender: CommandSender,
    valves: ValveReader,
    /// Instant estimé de la lecture précédente (milieu de la requête).
    last_batch: Option<Instant>,
    stats: LinkStats,
    caught: Caught,
}

impl Worker {
    fn settings(&self) -> Settings {
        // Un verrou empoisonné (panique dans l'interface) : par prudence, tout en MANUEL.
        self.settings.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn run(&mut self, interval: Duration, timeout: Duration, commands: Receiver<PollerCommand>, notify: impl Fn()) {
        let mut paused = false;
        let mut next = Instant::now();
        loop {
            if !paused {
                let cycle_start = Instant::now();
                // Dernier filet : un plantage hors du pilote (journal, tableurs…) n'arrête pas non plus
                // la lecture.
                let period = match guarded(|| self.cycle(interval)) {
                    Ok(Some(period)) => period,
                    Ok(None) => RETRY_INTERVAL,
                    Err(error) => {
                        self.recover(error);
                        RETRY_INTERVAL
                    }
                };
                notify();
                // Cadence régulière : le prochain cycle part une période après le début de celui-ci
                // (tout de suite si le cycle a duré plus longtemps que la période).
                next = cycle_start + period;
            }

            // Attente du prochain cycle, en restant à l'écoute des ordres de l'interface.
            loop {
                let wait = if paused { Duration::from_secs(3600) } else { next.saturating_duration_since(Instant::now()) };
                match commands.recv_timeout(wait) {
                    Err(RecvTimeoutError::Timeout) => break,
                    Ok(PollerCommand::Shutdown(reason)) => {
                        self.shutdown(&reason);
                        return;
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        self.shutdown("fermeture du pilote");
                        return;
                    }
                    Ok(PollerCommand::Ping(reply)) => {
                        let _ = reply.send(());
                    }
                    Ok(PollerCommand::SetPaused(p)) => {
                        paused = p;
                        self.valves.set_target(if paused { None } else { Some(Arc::clone(&self.client)) });
                        if !paused {
                            break; // Reprise : on relit tout de suite.
                        }
                    }
                    Ok(PollerCommand::SetBaseUrl(url)) => match GameClient::new(&url, timeout) {
                        Ok(new_client) => {
                            self.journal.new_address(&url);
                            self.client = Arc::new(new_client);
                            // Nouveau pilote : il repart des mesures des composants enregistrées.
                            self.save_components(true);
                            let (book, message) = ComponentBook::load(&self.data_dir);
                            let (model, model_message) = CoreModel::load(&self.data_dir);
                            self.pilot = Pilot::with_components(book, message).with_core_model(model, model_message);
                            self.last_batch = None;
                            self.stats = LinkStats::default();
                            self.sender.clear();
                            self.valves.set_target(if paused { None } else { Some(Arc::clone(&self.client)) });
                            if !paused {
                                break;
                            }
                        }
                        Err(error) => {
                            self.mailbox.push(PollEvent::Failure { error: error.to_string() });
                            notify();
                        }
                    },
                }
            }
        }
    }

    /// Résultats des commandes envoyées depuis le dernier cycle : journal du pilote et journal sur disque.
    fn collect_sent(&mut self) {
        for sent in self.sender.results() {
            self.stats.last_post_ms = Some(sent.took.as_secs_f64() * 1000.0);
            self.logbook.command(&sent.command, &sent.text, &sent.outcome);
            self.journal.command(&sent.command, &sent.text, &sent.outcome, Some(sent.took));
            self.pilot.record(&sent.command, sent.text, sent.outcome);
        }
    }

    /// Une lecture, un cycle de régulation, la remise des commandes au thread d'envoi. Renvoie la
    /// période jusqu'au cycle suivant, ou `None` si le jeu n'a pas répondu.
    fn cycle(&mut self, interval: Duration) -> Option<Duration> {
        self.collect_sent();
        if let Some(valves) = self.valves.take() {
            self.pilot.set_valves(valves);
        }
        let settings = self.settings();
        self.journal.settings(&settings);
        let response = match self.client.batch_get() {
            Ok(response) => response,
            Err(error) => {
                self.logbook.link_lost(&error.to_string());
                self.journal.link_lost(&error.to_string());
                self.pilot.link_lost(&settings);
                self.last_batch = None;
                self.mailbox.push(PollEvent::Failure { error: error.to_string() });
                self.mailbox.push(PollEvent::Pilot(Box::new(self.pilot.report())));
                return None;
            }
        };
        // Pas de temps réel entre deux relevés du jeu (milieux des requêtes : la latence ne s'y ajoute pas).
        let dt_wall = self.last_batch.map_or(0.0, |t| response.at.saturating_duration_since(t).as_secs_f64());
        self.last_batch = Some(response.at);

        self.logbook.observe(&response.data.values);
        let compute_start = Instant::now();
        let commands = match guarded(|| self.pilot.step(&response.data.values, &settings, dt_wall)) {
            Ok(commands) => {
                self.caught.streak = 0;
                commands
            }
            Err(error) => {
                self.recover(error);
                Vec::new()
            }
        };
        self.dispatch(commands, &settings);
        self.save_components(false);
        let mut report = self.pilot.report();
        if let Some(alert) = self.caught.alert() {
            report.alerts.insert(0, alert);
        }
        self.stats.compute_ms = compute_start.elapsed().as_secs_f64() * 1000.0;
        self.logbook.trace(&report, &settings);

        let sim_speed = num(&response.data.values, "GAME_SIM_SPEED");
        let period = period_for(interval, sim_speed, report.game_paused);
        self.update_stats(dt_wall, response.latency, sim_speed, period);
        // Journal complet : une copie au rythme réglé, écrite par le thread « journal ».
        self.journal.cycle(&self.pilot, &response.data.values, &report, &self.stats);

        self.mailbox.push(PollEvent::Batch {
            data: response.data,
            latency: response.latency,
            at: response.at,
            stats: self.stats,
        });
        self.mailbox.push(PollEvent::Pilot(Box::new(report)));
        Some(period)
    }

    fn update_stats(&mut self, dt_wall: f64, latency: Duration, sim_speed: Option<f64>, period: Duration) {
        let s = &mut self.stats;
        s.reads += 1;
        let latency_ms = latency.as_secs_f64() * 1000.0;
        if dt_wall > 0.0 {
            let alpha = dt_wall / (STATS_TAU_S + dt_wall);
            let rate = 1.0 / dt_wall;
            s.reads_per_s = if s.reads_per_s > 0.0 { s.reads_per_s + alpha * (rate - s.reads_per_s) } else { rate };
            s.latency_ms += alpha * (latency_ms - s.latency_ms);
        } else {
            s.latency_ms = latency_ms;
        }
        s.target_ms = period.as_secs_f64() * 1000.0;
        s.queued_commands = self.sender.queued();
        s.sim_speed = sim_speed;
    }

    /// Commandes d'ESSAI : notées tout de suite. Les autres partent dans le thread d'envoi.
    fn dispatch(&mut self, commands: Vec<Command>, settings: &Settings) {
        let mut outgoing = Vec::new();
        for command in commands {
            let text = command.value.format(&settings.commands);
            if command.trial {
                self.logbook.command(&command, &text, &Outcome::DryRun);
                self.journal.command(&command, &text, &Outcome::DryRun, None);
                self.pilot.record(&command, text, Outcome::DryRun);
            } else {
                outgoing.push(Outgoing { client: Arc::clone(&self.client), command, text });
            }
        }
        self.sender.send(outgoing);
    }

    /// Plantage rattrapé : le pilote repart de zéro, comme au lancement (composants et modèle du cœur
    /// relus dans `data/`, tableau des vannes gardé) ; chaque automatisme en AUTO reprend sans à-coup
    /// depuis les valeurs actuelles du jeu au cycle suivant. Rien du cycle planté n'est envoyé.
    fn recover(&mut self, error: String) {
        self.caught.message = error;
        self.caught.streak += 1;
        self.caught.total += 1;
        self.caught.last = Some(Instant::now());
        let valves = (*self.pilot.valves()).clone();
        let (book, message) = ComponentBook::load(&self.data_dir);
        let (model, model_message) = CoreModel::load(&self.data_dir);
        let job = self.pilot.maintenance_job().cloned();
        self.pilot = Pilot::with_components(book, message).with_core_model(model, model_message).with_maintenance(job);
        self.pilot.set_valves(valves);
    }

    /// Fermeture : comme un passage de tout en MANUEL ; on attend que ces dernières commandes soient parties.
    fn shutdown(&mut self, reason: &str) {
        self.valves.stop();
        let settings = self.settings();
        let commands = guarded(|| self.pilot.shutdown(&settings)).unwrap_or_default();
        self.dispatch(commands, &settings);
        self.sender.finish();
        self.collect_sent();
        self.save_components(true);
        self.journal.finish_because(reason);
    }

    /// Écrit les mesures des composants si elles ont changé : tout de suite après un changement de
    /// référence ou de capacité, sinon au plus toutes les [`COMPONENTS_SAVE_INTERVAL`] (ou si `now`).
    fn save_components(&mut self, now: bool) {
        let due = now || self.components_saved.elapsed() >= COMPONENTS_SAVE_INTERVAL;
        if let Some(book) = self.pilot.components_to_save(due) {
            self.components_saved = Instant::now();
            let message = book.save(&self.data_dir).err().map(|e| tr!("composants.json non enregistré : {e}"));
            self.pilot.components_file_message(message);
        }
        if let Some(model) = self.pilot.core_model_to_save(due) {
            self.components_saved = Instant::now();
            let message = model.save(&self.data_dir).err().map(|e| tr!("modele_coeur.json non enregistré : {e}"));
            self.pilot.core_model_file_message(message);
        }
    }
}

/// Une commande à envoyer, avec le client de l'adresse du jeu au moment où elle a été calculée.
struct Outgoing {
    client: Arc<GameClient>,
    command: Command,
    text: String,
}

/// Résultat d'un envoi, rendu au thread de télémétrie.
struct Sent {
    command: Command,
    text: String,
    outcome: Outcome,
    took: Duration,
}

enum SenderMessage {
    Send(Vec<Outgoing>),
    /// Oublie les commandes pas encore parties (changement d'adresse du jeu).
    Clear,
}

/// Thread « commandes » : envoie les POST un par un, dans l'ordre d'arrivée.
struct CommandSender {
    tx: Option<Sender<SenderMessage>>,
    results: Receiver<Sent>,
    queued: Arc<AtomicUsize>,
    handle: Option<JoinHandle<()>>,
}

impl CommandSender {
    fn spawn() -> Result<Self, ClientError> {
        let (tx, rx) = mpsc::channel();
        let (result_tx, results) = mpsc::channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&queued);
        let handle = thread::Builder::new()
            .name("commandes".into())
            .spawn(move || send_loop(&rx, &result_tx, &counter))
            .map_err(|e| ClientError::Setup(e.to_string()))?;
        Ok(Self { tx: Some(tx), results, queued, handle: Some(handle) })
    }

    fn send(&self, outgoing: Vec<Outgoing>) {
        if outgoing.is_empty() {
            return;
        }
        self.queued.fetch_add(outgoing.len(), Ordering::Relaxed);
        if let Some(tx) = &self.tx {
            let _ = tx.send(SenderMessage::Send(outgoing));
        }
    }

    fn clear(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(SenderMessage::Clear);
        }
    }

    fn queued(&self) -> usize {
        self.queued.load(Ordering::Relaxed)
    }

    fn results(&self) -> Vec<Sent> {
        self.results.try_iter().collect()
    }

    /// Envoie ce qui reste, puis arrête le thread.
    fn finish(&mut self) {
        self.tx = None;
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Ajoute des commandes à la file : une commande pas encore partie sur la même variable est
/// remplacée par la nouvelle (à sa place) ; celles des sécurités passent devant les autres.
fn enqueue(queue: &mut VecDeque<Outgoing>, outgoing: Vec<Outgoing>) {
    for item in outgoing {
        if let Some(slot) = queue.iter_mut().find(|q| q.command.key == item.command.key) {
            *slot = item;
        } else if item.command.subsystem == Subsystem::Safety {
            let at = queue.iter().position(|q| q.command.subsystem != Subsystem::Safety).unwrap_or(queue.len());
            queue.insert(at, item);
        } else {
            queue.push_back(item);
        }
    }
}

fn send_loop(rx: &Receiver<SenderMessage>, results: &Sender<Sent>, queued: &AtomicUsize) {
    let mut queue: VecDeque<Outgoing> = VecDeque::new();
    let mut open = true;
    loop {
        if queue.is_empty() {
            if !open {
                return;
            }
            match rx.recv() {
                Ok(message) => apply(&mut queue, message),
                Err(_) => return,
            }
        }
        loop {
            match rx.try_recv() {
                Ok(message) => apply(&mut queue, message),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    open = false;
                    break;
                }
            }
        }
        queued.store(queue.len(), Ordering::Relaxed);
        let Some(item) = queue.pop_front() else { continue };
        let started = Instant::now();
        let outcome = match item.client.post(&item.command.variable, &item.text) {
            Ok(_) => Outcome::Sent,
            Err(error) => Outcome::Failed(error.to_string()),
        };
        queued.store(queue.len(), Ordering::Relaxed);
        let _ = results.send(Sent { command: item.command, text: item.text, outcome, took: started.elapsed() });
    }
}

fn apply(queue: &mut VecDeque<Outgoing>, message: SenderMessage) {
    match message {
        SenderMessage::Send(outgoing) => enqueue(queue, outgoing),
        SenderMessage::Clear => queue.clear(),
    }
}

enum ValveMessage {
    /// Nouvelle adresse du jeu (ou `None` : lectures suspendues) ; relecture immédiate.
    Target(Option<Arc<GameClient>>),
    Stop,
}

/// Thread « vannes » : relit VALVE_PANEL_JSON toutes les 5 s et RESISTOR_BANKS_JSON toutes les secondes,
/// et garde le dernier tableau lu.
struct ValveReader {
    tx: Sender<ValveMessage>,
    latest: Arc<Mutex<Option<ValvePanel>>>,
}

impl ValveReader {
    fn spawn(client: Arc<GameClient>) -> Result<Self, ClientError> {
        let (tx, rx) = mpsc::channel();
        let latest = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&latest);
        thread::Builder::new()
            .name("vannes".into())
            .spawn(move || {
                let mut target = Some(client);
                // Dernier tableau des vannes lu, et quand on l'a demandé.
                let mut panel: Option<ValvePanel> = None;
                let mut panel_asked: Option<Instant> = None;
                let mut wear: Option<WearReport> = None;
                let mut wear_blank = false;
                let mut wear_asked: Option<Instant> = None;
                let mut inventory: Option<Inventory> = None;
                let folder_of = |target: &Option<Arc<GameClient>>| target.as_ref().and_then(|c| SaveFolder::locate(c.is_local()));
                let mut folder = folder_of(&target);
                let mut saves: Arc<[SaveNote]> = Arc::default();
                loop {
                    if let Some(client) = &target {
                        if panel_asked.is_none_or(|at| at.elapsed() >= VALVE_PANEL_INTERVAL) {
                            panel_asked = Some(Instant::now());
                            if let Ok(body) = client.get_text("VALVE_PANEL_JSON", None)
                                && let Some(fresh) = parse_valve_panel(&body)
                            {
                                panel = Some(fresh);
                            }
                            if let Some(folder) = &mut folder {
                                saves = folder.refresh();
                            }
                        }
                        if wear_asked.is_none_or(|at| at.elapsed() >= WEAR_INTERVAL) {
                            wear_asked = Some(Instant::now());
                            // Une lecture ratée garde la précédente : sans elle, la page Maintenance se viderait,
                            // et la capacité des transformateurs retomberait sur le réglage de secours.
                            if let Ok(body) = client.get_text("MAINTENANCE_REPORT_HTML", None) {
                                let fresh = WearReport::parse(&body);
                                // Pendant une analyse, le jeu rend un rapport vide : une seule lecture vide ne compte pas.
                                let blank = fresh.as_ref().is_some_and(WearReport::is_empty);
                                if !blank || wear_blank || wear.is_none() {
                                    wear = fresh;
                                }
                                wear_blank = blank;
                            }
                            if let Some(fresh) = client.get_text("INVENTORY_HTML", None).ok().and_then(|body| Inventory::parse(&body)) {
                                inventory = Some(fresh);
                            }
                        }
                        if let Some(panel) = &mut panel {
                            panel.wear = wear.clone();
                            panel.inventory = inventory.clone();
                            panel.saves = Arc::clone(&saves);
                            // Bancs de résistances : petite réponse, relue à chaque tour (une illisible
                            // est notée absente, jamais remplacée par l'ancienne).
                            panel.resistor_banks =
                                client.get_text("RESISTOR_BANKS_JSON", None).ok().and_then(|body| parse_resistor_banks(&body));
                            if let Ok(mut slot) = slot.lock() {
                                *slot = Some(panel.clone());
                            }
                        }
                    }
                    match rx.recv_timeout(RESISTOR_BANKS_INTERVAL) {
                        Err(RecvTimeoutError::Timeout) => {}
                        Ok(ValveMessage::Target(new)) => {
                            if let Ok(mut slot) = slot.lock() {
                                *slot = None;
                            }
                            target = new;
                            panel = None;
                            panel_asked = None;
                            wear = None;
                            wear_asked = None;
                            inventory = None;
                            folder = folder_of(&target);
                            saves = Arc::default();
                        }
                        Ok(ValveMessage::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            })
            .map_err(|e| ClientError::Setup(e.to_string()))?;
        Ok(Self { tx, latest })
    }

    fn set_target(&self, client: Option<Arc<GameClient>>) {
        let _ = self.tx.send(ValveMessage::Target(client));
    }

    fn stop(&self) {
        let _ = self.tx.send(ValveMessage::Stop);
    }

    /// Dernier tableau lu depuis l'appel précédent, s'il y en a un.
    fn take(&self) -> Option<ValvePanel> {
        self.latest.lock().ok().and_then(|mut slot| slot.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{CommandValue, Mode};
    use crate::sim::{Sim, server};

    fn outgoing(key: &str, sub: Subsystem, value: f64) -> Outgoing {
        Outgoing {
            client: Arc::new(GameClient::new("http://127.0.0.1:1/", Duration::from_millis(10)).unwrap()),
            command: Command { subsystem: sub, variable: key.into(), value: CommandValue::Number(value), key: key.into(), trial: false },
            text: value.to_string(),
        }
    }

    #[test]
    fn plantage_rattrape_sans_arreter_le_thread() {
        assert!(!panic_is_caught());
        let caught: Result<(), String> = guarded(|| {
            assert!(panic_is_caught());
            panic!("boum {}", 1)
        });
        assert_eq!(caught, Err("boum 1".to_string()));
        assert!(!panic_is_caught(), "le drapeau est remis après le plantage");
        assert_eq!(guarded(|| 4), Ok(4));
        // Le plantage du 17/12 : `clamp` avec une borne NaN.
        let nan = f64::NAN;
        let message = guarded(|| 1.0_f64.clamp(nan, 20.0)).unwrap_err();
        assert!(message.contains("NaN"), "{message}");
        // Alerte : seulement après un plantage, plus forte s'il se répète.
        let mut c = Caught::default();
        assert!(c.alert().is_none());
        c.message = message;
        c.streak = 1;
        c.total = 1;
        c.last = Some(Instant::now());
        let alert = c.alert().unwrap();
        assert_eq!(alert.level, Level::Critical);
        assert!(alert.message.contains("relancés"), "{}", alert.message);
        c.streak = 5;
        assert!(c.alert().unwrap().message.contains("reprends la main"));
    }

    #[test]
    fn file_des_commandes() {
        let mut queue = VecDeque::new();
        enqueue(
            &mut queue,
            vec![outgoing("A", Subsystem::Rods, 1.0), outgoing("B", Subsystem::Condenser, 2.0)],
        );
        // Une commande plus récente sur A remplace l'ancienne, à sa place ; la sécurité passe devant.
        enqueue(&mut queue, vec![outgoing("A", Subsystem::Rods, 3.0), outgoing("SCRAM", Subsystem::Safety, 1.0)]);
        let order: Vec<(&str, &str)> = queue.iter().map(|q| (q.command.key.as_str(), q.text.as_str())).collect();
        assert_eq!(order, [("SCRAM", "1"), ("A", "3"), ("B", "2")]);
    }

    #[test]
    fn cadence_selon_la_vitesse_du_jeu() {
        let base = Duration::from_millis(150);
        assert_eq!(period_for(base, Some(1.0), false), base);
        assert_eq!(period_for(base, None, false), base);
        assert_eq!(period_for(base, Some(3.0), false), Duration::from_millis(50));
        assert_eq!(period_for(base, Some(10.0), false), MIN_PERIOD);
        assert_eq!(period_for(base, Some(0.0), true), PAUSED_PERIOD);
        // Ralenti (< ×1) : on garde la cadence normale.
        assert_eq!(period_for(base, Some(0.5), false), base);
    }

    #[test]
    fn boite_aux_lettres_garde_le_dernier_etat() {
        let mailbox = Mailbox::default();
        for i in 0..5 {
            mailbox.push(PollEvent::Batch {
                data: BatchData::default(),
                latency: Duration::from_millis(i),
                at: Instant::now(),
                stats: LinkStats::default(),
            });
            mailbox.push(PollEvent::Pilot(Box::default()));
        }
        for _ in 0..20 {
            mailbox.push(PollEvent::Failure { error: "x".into() });
        }
        let events = mailbox.take();
        assert_eq!(events.len(), 2 + MAX_FAILURES_QUEUED);
        assert!(matches!(events[0], PollEvent::Batch { latency, .. } if latency == Duration::from_millis(4)));
        assert!(mailbox.take().is_empty());
    }

    #[test]
    fn boucle_complete_avec_le_faux_jeu() {
        let sim = Arc::new(Mutex::new(Sim::new()));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        server::serve(&addr.to_string(), Arc::clone(&sim), false).unwrap();
        let dir = std::env::temp_dir().join(format!("nucleares-pilot-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let config = Config {
            base_url: format!("http://{addr}/"),
            poll_interval: Duration::from_millis(50),
            request_timeout: Duration::from_secs(1),
            data_dir: dir.clone(),
            resume: None,
        };
        let mut settings = Settings::default();
        // Les pompes primaires en AUTO : leurs consignes partent dès le premier cycle.
        settings.modes.set(Subsystem::Primary, Mode::Auto);
        let poller = Poller::spawn(&config, Arc::new(Mutex::new(settings)), || {}).unwrap();
        thread::sleep(Duration::from_millis(1200));
        let events: Vec<PollEvent> = poller.drain().collect();
        let status = poller.journal_status();
        let stopper = poller.stopper();
        assert!(stopper.is_alive(SHUTDOWN_GRACE));
        stopper.stop(SHUTDOWN_GRACE, "essai");
        assert!(!stopper.is_alive(SHUTDOWN_GRACE));
        drop(poller);
        // Journal complet écrit par son thread, fermé proprement avec le pilote.
        assert!(status.recording && status.error.is_none(), "{status:?}");
        let path = dir.join(super::super::logbook::LOG_DIR).join(status.file.expect("un journal"));
        let records = super::super::journal::read_records(&path).unwrap();
        let kinds: Vec<&str> = records.iter().filter_map(|r| r["type"].as_str()).collect();
        assert_eq!(kinds.first(), Some(&"debut"), "{kinds:?}");
        assert_eq!(kinds.last(), Some(&"fin"), "{kinds:?}");
        assert_eq!(records.last().unwrap()["raison"], "essai", "le journal dit ce qui a fermé le pilote");
        assert!(kinds.contains(&"etat") && kinds.contains(&"commande"), "{kinds:?}");
        assert!(dir.join("journaux").join("coeur.csv").exists());
        let _ = std::fs::remove_dir_all(&dir);

        // Seuls le dernier état et la dernière lecture sont gardés pour l'interface.
        assert!(events.len() <= 2, "{} messages", events.len());
        let stats = events
            .iter()
            .find_map(|e| if let PollEvent::Batch { stats, .. } = e { Some(*stats) } else { None })
            .expect("une lecture");
        assert!(stats.reads >= 15, "lectures toutes les 50 ms : {} en 1,2 s", stats.reads);
        assert!(stats.reads_per_s > 10.0, "{} lectures par seconde", stats.reads_per_s);
        let report = events
            .iter()
            .find_map(|e| if let PollEvent::Pilot(r) = e { Some(r) } else { None })
            .expect("un état du pilote");
        assert!(
            report.journal.iter().any(|e| e.outcome == Outcome::Sent && e.variable.starts_with("COOLANT_CORE_CIRCULATION_PUMP")),
            "les commandes sont parties par le thread d'envoi"
        );
    }
}
