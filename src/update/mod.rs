//! Mise à jour du pilote en un clic. Selon d'où vient le programme :
//!
//! - version publiée sur GitHub (`nucleares-pilot.exe` téléchargé) : il regarde toutes les
//!   [`RELEASE_CHECK_INTERVAL`], ou quand le joueur le demande, si une version plus récente est publiée,
//!   la télécharge et redémarre ;
//! - compilé depuis le dossier du projet (`lancer.bat`) : il voit que le code du dossier a changé, se
//!   recompile et redémarre.
//!
//! - [`release`]     : versions publiées sur GitHub ;
//! - [`last_check`]  : heure de la dernière question à GitHub, gardée d'un lancement à l'autre ;
//! - [`fingerprint`] : empreinte des sources, gravée dans le programme à la compilation (`build.rs`) ;
//! - [`compile`]     : compilation par `cargo`, à côté du programme en marche ;
//! - [`relaunch`]    : relais entre l'ancien programme et le nouveau ;
//! - [`rescue`]      : le même relais après un plantage de la fenêtre.
//!
//! Déroulement : le thread « mise_a_jour » surveille GitHub ou les sources du dossier. Au clic, il
//! télécharge ou compile **pendant que le pilote continue de conduire la centrale** : une mise à jour
//! ratée ne change donc rien pour elle. Une fois le nouveau programme essayé (`--version` ou
//! `--empreinte`), l'interface se ferme et le lance (voir `ui/app.rs`).

pub mod compile;
pub mod fingerprint;
pub mod last_check;
pub mod relaunch;
pub mod release;
pub mod rescue;

use crate::lang::tr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use compile::Project;
use fingerprint::Source;
use last_check::LastCheck;
pub use relaunch::{Relaunch, Resume, WindowPlace};
use release::{Channel, Release, Version};
pub use rescue::Rescue;

/// Empreinte des sources de ce programme.
pub const BUILT_FROM: &str = env!("NUCLEARES_SOURCES");

/// Numéro de ce programme s'il a été publié sur GitHub (gravé par `.github/workflows/release.yml`).
pub const RELEASE: Option<&str> = option_env!("NUCLEARES_RELEASE");
/// Réponse à `--version` d'un programme qui n'a pas été publié.
pub const LOCAL_BUILD: &str = "local build";

/// Intervalle entre deux questions à GitHub, relances du pilote comprises (voir [`last_check`]). Le bouton
/// « Vérifier maintenant » n'attend pas.
pub const RELEASE_CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// Intervalle entre deux vérifications des sources (dates et tailles ; le contenu n'est relu que si
/// elles ont bougé).
const CHECK_INTERVAL: Duration = Duration::from_secs(3);
/// Calme demandé avant de proposer la mise à jour : une livraison dépose plusieurs fichiers.
const SETTLE: Duration = Duration::from_secs(10);
/// Compte rendu de la dernière mise à jour, dans le dossier de données.
pub const LOG_FILE: &str = "mise_a_jour.txt";

#[derive(Debug, Clone, PartialEq)]
pub enum UpdateState {
    /// Pas encore vérifié, GitHub injoignable, ou pas de sources à côté du programme : rien à proposer.
    Unknown,
    UpToDate,
    /// Une version plus récente est publiée sur GitHub.
    Published { version: Version },
    Downloading { version: Version, percent: u8 },
    /// Des fichiers sont en train de changer.
    Arriving,
    /// Le code a changé (date du fichier le plus récent).
    Changed { modified: SystemTime },
    Compiling { since: Instant },
    /// Prêt et essayé : reste à redémarrer sur ce programme. `previous` : celui qui tourne.
    Ready { exe: PathBuf, previous: PathBuf },
    /// La compilation ou le téléchargement a échoué, le programme en marche continue.
    Failed { message: String, detail: String },
}

/// Recherche d'une nouvelle version sur GitHub, pour la page des réglages.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Search {
    pub running: bool,
    /// Dernière fois que GitHub a répondu.
    pub last: Option<SystemTime>,
    /// Pourquoi la dernière question est restée sans réponse.
    pub error: Option<String>,
}

/// Ce que le joueur demande au thread « mise_a_jour ».
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    Update,
    Check,
}

/// Suit les sources du dossier et dit si elles diffèrent de celles du programme.
struct Watch {
    built_from: String,
    seen: Vec<Source>,
    changed: bool,
    stable_since: Instant,
}

impl Watch {
    fn new(built_from: &str) -> Self {
        Self { built_from: built_from.into(), seen: Vec::new(), changed: false, stable_since: Instant::now() }
    }

    /// État des sources, et vrai si elles ont bougé depuis l'appel précédent. `None` : illisibles en ce
    /// moment (fichier en cours de remplacement), on réessaiera.
    fn look(&mut self, root: &Path) -> Option<(UpdateState, bool)> {
        let sources = fingerprint::list(root).ok()?;
        let moved = sources != self.seen;
        if moved {
            self.changed = fingerprint::hash(&sources).ok()? != self.built_from;
            self.seen = sources;
            self.stable_since = Instant::now();
        }
        if !self.changed {
            return Some((UpdateState::UpToDate, moved));
        }
        let modified = self.seen.iter().map(|s| s.modified).max()?;
        let settled = self.stable_since.elapsed() >= SETTLE || modified.elapsed().is_ok_and(|age| age >= SETTLE);
        Some((if settled { UpdateState::Changed { modified } } else { UpdateState::Arriving }, moved))
    }
}

/// Côté interface : l'état de la mise à jour, et le bouton.
pub struct Updater {
    state: Arc<Mutex<UpdateState>>,
    search: Arc<Mutex<Search>>,
    orders: Sender<Order>,
}

impl Updater {
    /// Démarre la surveillance de GitHub ou des sources. `notify` est appelé à chaque changement d'état.
    pub fn spawn(data_dir: PathBuf, notify: impl Fn() + Send + 'static) -> Self {
        let state = Arc::new(Mutex::new(UpdateState::Unknown));
        let search = Arc::new(Mutex::new(Search::default()));
        let (orders, inbox) = mpsc::channel();
        let board = Board { state: Arc::clone(&state), search: Arc::clone(&search), log: data_dir.join(LOG_FILE), notify };
        // Sans ce thread, il n'y a pas de bouton « Mettre à jour » : le reste du pilote marche.
        let _ = thread::Builder::new().name("mise_a_jour".into()).spawn(move || {
            if RELEASE.is_some() {
                if let Some(channel) = Channel::of_this_program() {
                    let last_check = LastCheck { file: data_dir.join(last_check::FILE), version: channel.current() };
                    Follower { channel, latest: None, last_check, board }.run(&inbox);
                }
            } else if let Some(project) = Project::of_this_program() {
                Worker { project, watch: Watch::new(BUILT_FROM), board }.run(&inbox);
            }
        });
        Self { state, search, orders }
    }

    pub fn state(&self) -> UpdateState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn search(&self) -> Search {
        self.search.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Lance la mise à jour (sans effet si elle est déjà en cours).
    pub fn start(&self) {
        let _ = self.orders.send(Order::Update);
    }

    /// Demande tout de suite à GitHub s'il y a une nouvelle version.
    pub fn check(&self) {
        // Affichée en cours dès le clic, pour qu'un double clic ne demande pas deux fois.
        let running = |on| self.search.lock().unwrap_or_else(|e| e.into_inner()).running = on;
        running(true);
        if self.orders.send(Order::Check).is_err() {
            running(false);
        }
    }
}

/// Ce que le thread montre à l'interface, et son compte rendu.
struct Board<N> {
    state: Arc<Mutex<UpdateState>>,
    search: Arc<Mutex<Search>>,
    log: PathBuf,
    notify: N,
}

impl<N: Fn()> Board<N> {
    fn get(&self) -> UpdateState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(&self, new: UpdateState) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if *state != new {
            *state = new;
            drop(state);
            (self.notify)();
        }
    }

    fn edit_search(&self, edit: impl FnOnce(&mut Search)) {
        edit(&mut self.search.lock().unwrap_or_else(|e| e.into_inner()));
        (self.notify)();
    }

    fn write_log(&self, text: &str) {
        let _ = self.log.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&self.log, text));
    }
}

/// Programme publié : suit les versions de GitHub.
struct Follower<N> {
    channel: Channel,
    /// Version plus récente que ce programme, une fois trouvée.
    latest: Option<Release>,
    last_check: LastCheck,
    board: Board<N>,
}

impl<N: Fn()> Follower<N> {
    fn run(mut self, orders: &Receiver<Order>) {
        self.channel.clean();
        let mut next = Instant::now() + self.first_wait();
        loop {
            match orders.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(Order::Update) => {
                    self.update();
                    // Clics arrivés pendant le téléchargement.
                    while orders.try_recv().is_ok() {}
                    self.board.edit_search(|search| search.running = false);
                }
                Ok(Order::Check) | Err(RecvTimeoutError::Timeout) => {
                    self.check();
                    next = Instant::now() + RELEASE_CHECK_INTERVAL;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Attente avant la première question : aucune, sauf si ce programme vient de la poser lors d'un
    /// lancement précédent et n'avait rien de plus récent à proposer.
    fn first_wait(&self) -> Duration {
        let Some((at, age)) = self.last_check.recent(RELEASE_CHECK_INTERVAL) else { return Duration::ZERO };
        self.board.edit_search(|search| search.last = Some(at));
        self.board.set(UpdateState::UpToDate);
        RELEASE_CHECK_INTERVAL - age
    }

    fn check(&mut self) {
        let error = if matches!(self.board.get(), UpdateState::Ready { .. }) {
            None
        } else {
            self.board.edit_search(|search| search.running = true);
            self.ask().err()
        };
        self.board.edit_search(|search| {
            search.running = false;
            search.error = error;
        });
    }

    /// GitHub injoignable : le bandeau ne change pas, on redemandera.
    fn ask(&mut self) -> Result<(), String> {
        let found = self.channel.newer().inspect_err(|error| {
            self.board.write_log(&tr!("Recherche d'une nouvelle version sur GitHub : {error}.\n"));
        })?;
        let now = SystemTime::now();
        self.board.edit_search(|search| search.last = Some(now));
        match found {
            None => {
                self.last_check.save(now);
                self.latest = None;
                self.board.set(UpdateState::UpToDate);
            }
            Some(release) => {
                // Pas encore installée : elle sera reproposée dès le prochain lancement.
                self.last_check.forget();
                // L'erreur reste affichée tant qu'une autre version n'est pas publiée.
                let known = self.latest.as_ref() == Some(&release);
                if !(known && matches!(self.board.get(), UpdateState::Failed { .. })) {
                    self.board.set(UpdateState::Published { version: release.version });
                    self.latest = Some(release);
                }
            }
        }
        Ok(())
    }

    fn update(&mut self) {
        // Une version encore plus récente a pu sortir depuis la dernière vérification.
        if let Ok(Some(release)) = self.channel.newer() {
            self.latest = Some(release);
        }
        let Some(release) = self.latest.clone() else { return };
        let version = release.version;
        self.board.set(UpdateState::Downloading { version, percent: 0 });
        let board = &self.board;
        let result = self.channel.install(&release, |percent| board.set(UpdateState::Downloading { version, percent }));
        let detail = match &result {
            Ok(_) => tr!("Version {version} téléchargée, vérifiée et mise en place.\n"),
            Err(message) => tr!("Version {version} : {message}\nÀ télécharger à la main : {}\n", release::LATEST_PAGE),
        };
        self.board.write_log(&detail);
        self.board.set(match result {
            Ok(built) => UpdateState::Ready { exe: built.exe, previous: built.previous },
            Err(message) => UpdateState::Failed { message, detail },
        });
    }
}

/// Programme compilé depuis le dossier du projet : suit ses sources.
struct Worker<N> {
    project: Project,
    watch: Watch,
    board: Board<N>,
}

impl<N: Fn()> Worker<N> {
    fn run(mut self, orders: &Receiver<Order>) {
        self.project.clean();
        self.check();
        loop {
            match orders.recv_timeout(CHECK_INTERVAL) {
                Ok(Order::Update) => {
                    self.update();
                    // Clics arrivés pendant la compilation.
                    while orders.try_recv().is_ok() {}
                }
                Ok(Order::Check) | Err(RecvTimeoutError::Timeout) => self.check(),
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn check(&mut self) {
        let Some((new, moved)) = self.watch.look(&self.project.root) else { return };
        match self.board.get() {
            UpdateState::Ready { .. } => {}
            // L'erreur reste affichée tant que personne n'a retouché le code.
            UpdateState::Failed { .. } if !moved => {}
            _ => self.board.set(new),
        }
    }

    fn update(&mut self) {
        self.board.set(UpdateState::Compiling { since: Instant::now() });
        let result = self.project.update();
        self.board.write_log(&result.log);
        // Les sources vues par cette compilation : seul un changement ultérieur efface son erreur.
        let _ = self.watch.look(&self.project.root);
        self.board.set(match result.outcome {
            Ok(built) => UpdateState::Ready { exe: built.exe, previous: built.previous },
            Err(message) => UpdateState::Failed { message, detail: result.log },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Mini-projet dans un dossier temporaire, avec de quoi calculer son empreinte.
    pub(super) fn project_dir(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("pilote-maj-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/ui")).unwrap();
        for (file, text) in [("src/lib.rs", "// a"), ("src/ui/mod.rs", "// b"), ("Cargo.toml", "[package]"), ("Cargo.lock", ""), ("build.rs", "")] {
            fs::write(root.join(file), text).unwrap();
        }
        root
    }

    #[test]
    fn l_empreinte_suit_le_contenu_et_les_noms() {
        let root = project_dir("empreinte");
        let hash = || fingerprint::hash(&fingerprint::list(&root).unwrap()).unwrap();
        let first = hash();
        fs::write(root.join("src/lib.rs"), "// a").unwrap();
        assert_eq!(hash(), first, "réécrit à l'identique");
        fs::write(root.join("README.md"), "aide").unwrap();
        assert_eq!(hash(), first, "l'aide n'entre pas dans le programme");
        fs::rename(root.join("src/ui/mod.rs"), root.join("src/ui/vue.rs")).unwrap();
        let renamed = hash();
        assert_ne!(renamed, first);
        fs::write(root.join("src/lib.rs"), "// c").unwrap();
        assert_ne!(hash(), renamed);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn la_mise_a_jour_attend_la_fin_de_la_livraison() {
        let root = project_dir("livraison");
        let mut watch = Watch::new(&fingerprint::hash(&fingerprint::list(&root).unwrap()).unwrap());
        assert_eq!(watch.look(&root), Some((UpdateState::UpToDate, true)));
        assert_eq!(watch.look(&root), Some((UpdateState::UpToDate, false)));
        fs::write(root.join("src/lib.rs"), "// autre").unwrap();
        assert_eq!(watch.look(&root), Some((UpdateState::Arriving, true)));
        watch.stable_since = Instant::now().checked_sub(SETTLE).unwrap();
        assert!(matches!(watch.look(&root), Some((UpdateState::Changed { .. }, false))));
        // Un deuxième fichier arrive : on attend de nouveau.
        fs::write(root.join("src/ui/mod.rs"), "// autre aussi").unwrap();
        assert_eq!(watch.look(&root), Some((UpdateState::Arriving, true)));
        // Retour au code du programme en marche : plus rien à proposer.
        fs::write(root.join("src/lib.rs"), "// a").unwrap();
        fs::write(root.join("src/ui/mod.rs"), "// b").unwrap();
        assert_eq!(watch.look(&root), Some((UpdateState::UpToDate, true)));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ce_programme_connait_ses_sources() {
        let project = Project::of_this_program().expect("les tests tournent dans le dossier du projet");
        assert_eq!(fingerprint::hash(&fingerprint::list(&project.root).unwrap()).unwrap(), BUILT_FROM);
    }

    /// Un pilote en 0.1.1 qui suit un petit GitHub, et le nombre de questions reçues par celui-ci.
    fn follower(root: &Path, tag: &'static str, status: Arc<Mutex<u16>>) -> (Follower<fn()>, Arc<Mutex<u32>>) {
        let asked = Arc::new(Mutex::new(0));
        let count = Arc::clone(&asked);
        let api = release::tests::serve(move |_, _| {
            *count.lock().unwrap() += 1;
            (*status.lock().unwrap(), release::tests::answer(tag, "x", 1, "00").to_string().into_bytes())
        });
        let channel = Channel::new(&api, Version::parse("0.1.1").unwrap(), root.join("pilote")).unwrap();
        let last_check = LastCheck { file: root.join("data").join(last_check::FILE), version: channel.current() };
        let board = Board { state: Arc::new(Mutex::new(UpdateState::Unknown)), search: Arc::default(), log: root.join("journal.txt"), notify: (|| ()) as fn() };
        (Follower { channel, latest: None, last_check, board }, asked)
    }

    #[test]
    fn un_pilote_relance_attend_la_fin_de_l_heure_pour_redemander() {
        let root = project_dir("heure");
        let status = Arc::new(Mutex::new(200));
        let search = |f: &Follower<fn()>| f.board.search.lock().unwrap().clone();

        // Premier lancement : question tout de suite, rien de plus récent.
        let (mut first, _) = follower(&root, "v0.1.1", Arc::clone(&status));
        assert_eq!(first.first_wait(), Duration::ZERO);
        first.check();
        assert_eq!(first.board.get(), UpdateState::UpToDate);
        assert!(search(&first).last.is_some() && !search(&first).running);

        // Relancé juste après : il attend le reste de l'heure et dit quand il a vérifié.
        let (second, asked) = follower(&root, "v0.1.1", Arc::clone(&status));
        let wait = second.first_wait();
        assert!(wait > RELEASE_CHECK_INTERVAL - Duration::from_secs(60) && wait <= RELEASE_CHECK_INTERVAL, "{wait:?}");
        assert_eq!(second.board.get(), UpdateState::UpToDate);
        assert!(search(&second).last.is_some());
        assert_eq!(*asked.lock().unwrap(), 0);

        // Plus d'une heure, horloge reculée, autre version ou fichier abîmé : question tout de suite.
        let seconds = |ago: i64| SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() as i64 - ago;
        for text in [format!("0.1.1 {}", seconds(3601)), format!("0.1.1 {}", seconds(-600)), format!("0.1.2 {}", seconds(60)), "0.1.1".into(), String::new()] {
            fs::write(&second.last_check.file, &text).unwrap();
            assert_eq!(second.first_wait(), Duration::ZERO, "{text}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn une_version_trouvee_est_reproposee_au_lancement_suivant() {
        let root = project_dir("reproposee");
        let status = Arc::new(Mutex::new(200));
        let (mut pilot, _) = follower(&root, "v0.1.2", Arc::clone(&status));
        pilot.last_check.save(SystemTime::now());
        let published = UpdateState::Published { version: Version::parse("0.1.2").unwrap() };
        pilot.check();
        assert_eq!(pilot.board.get(), published);
        assert_eq!(pilot.first_wait(), Duration::ZERO, "pas installée : à reproposer");

        // GitHub ne répond plus : le bandeau reste, la page des réglages dit pourquoi.
        *status.lock().unwrap() = 403;
        let before = pilot.board.search.lock().unwrap().last;
        pilot.check();
        assert_eq!(pilot.board.get(), published);
        let search = pilot.board.search.lock().unwrap().clone();
        assert!(!search.running && search.error.unwrap().contains("403"));
        assert_eq!(search.last, before);

        *status.lock().unwrap() = 200;
        pilot.check();
        assert_eq!(pilot.board.search.lock().unwrap().error, None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn le_bouton_verifie_sans_attendre_l_heure() {
        let root = project_dir("bouton");
        let (pilot, asked) = follower(&root, "v0.1.1", Arc::new(Mutex::new(200)));
        // Vérifié il y a peu : rien ne part avant l'heure, sauf par le bouton.
        pilot.last_check.save(SystemTime::now());
        let (orders, inbox) = mpsc::channel();
        let updater = Updater { state: Arc::clone(&pilot.board.state), search: Arc::clone(&pilot.board.search), orders };
        let thread = thread::spawn(move || pilot.run(&inbox));
        thread::sleep(Duration::from_millis(200));
        assert_eq!(*asked.lock().unwrap(), 0);
        updater.check();
        let start = Instant::now();
        while updater.search().running && start.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!((*asked.lock().unwrap(), updater.search().error, updater.state()), (1, None, UpdateState::UpToDate));
        drop(updater);
        thread.join().unwrap();
        let _ = fs::remove_dir_all(&root);
    }
}
