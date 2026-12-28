//! Mise à jour du pilote en un clic. Selon d'où vient le programme :
//!
//! - version publiée sur GitHub (`nucleares-pilot.exe` téléchargé) : il regarde toutes les
//!   [`RELEASE_CHECK_INTERVAL`] si une version plus récente est publiée, la télécharge et redémarre ;
//! - compilé depuis le dossier du projet (`lancer.bat`) : il voit que le code du dossier a changé, se
//!   recompile et redémarre.
//!
//! - [`release`]     : versions publiées sur GitHub ;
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
pub use relaunch::{Relaunch, Resume, WindowPlace};
use release::{Channel, Release, Version};
pub use rescue::Rescue;

/// Empreinte des sources de ce programme.
pub const BUILT_FROM: &str = env!("NUCLEARES_SOURCES");

/// Numéro de ce programme s'il a été publié sur GitHub (gravé par `.github/workflows/release.yml`).
pub const RELEASE: Option<&str> = option_env!("NUCLEARES_RELEASE");
/// Réponse à `--version` d'un programme qui n'a pas été publié.
pub const LOCAL_BUILD: &str = "local build";

/// Intervalle entre deux questions à GitHub (qui en accepte 60 par heure et par connexion Internet).
const RELEASE_CHECK_INTERVAL: Duration = Duration::from_secs(10 * 60);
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
    orders: Sender<()>,
}

impl Updater {
    /// Démarre la surveillance de GitHub ou des sources. `notify` est appelé à chaque changement d'état.
    pub fn spawn(data_dir: PathBuf, notify: impl Fn() + Send + 'static) -> Self {
        let state = Arc::new(Mutex::new(UpdateState::Unknown));
        let (orders, inbox) = mpsc::channel();
        let board = Board { state: Arc::clone(&state), log: data_dir.join(LOG_FILE), notify };
        // Sans ce thread, il n'y a pas de bouton « Mettre à jour » : le reste du pilote marche.
        let _ = thread::Builder::new().name("mise_a_jour".into()).spawn(move || {
            if RELEASE.is_some() {
                if let Some(channel) = Channel::of_this_program() {
                    Follower { channel, latest: None, board }.run(&inbox);
                }
            } else if let Some(project) = Project::of_this_program() {
                Worker { project, watch: Watch::new(BUILT_FROM), board }.run(&inbox);
            }
        });
        Self { state, orders }
    }

    pub fn state(&self) -> UpdateState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Lance la mise à jour (sans effet si elle est déjà en cours).
    pub fn start(&self) {
        let _ = self.orders.send(());
    }
}

/// Ce que le thread montre à l'interface, et son compte rendu.
struct Board<N> {
    state: Arc<Mutex<UpdateState>>,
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

    fn write_log(&self, text: &str) {
        let _ = self.log.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&self.log, text));
    }
}

/// Programme publié : suit les versions de GitHub.
struct Follower<N> {
    channel: Channel,
    /// Version plus récente que ce programme, une fois trouvée.
    latest: Option<Release>,
    board: Board<N>,
}

impl<N: Fn()> Follower<N> {
    fn run(mut self, orders: &Receiver<()>) {
        self.channel.clean();
        self.check();
        loop {
            match orders.recv_timeout(RELEASE_CHECK_INTERVAL) {
                Ok(()) => {
                    self.update();
                    // Clics arrivés pendant le téléchargement.
                    while orders.try_recv().is_ok() {}
                }
                Err(RecvTimeoutError::Timeout) => self.check(),
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// GitHub injoignable : rien ne change à l'écran, on redemandera.
    fn check(&mut self) {
        if matches!(self.board.get(), UpdateState::Ready { .. }) {
            return;
        }
        match self.channel.newer() {
            Ok(None) => {
                self.latest = None;
                self.board.set(UpdateState::UpToDate);
            }
            // L'erreur reste affichée tant qu'une autre version n'est pas publiée.
            Ok(found) if found == self.latest && matches!(self.board.get(), UpdateState::Failed { .. }) => {}
            Ok(Some(release)) => {
                self.board.set(UpdateState::Published { version: release.version });
                self.latest = Some(release);
            }
            Err(error) => self.board.write_log(&tr!("Recherche d'une nouvelle version sur GitHub : {error}.\n")),
        }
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
    fn run(mut self, orders: &Receiver<()>) {
        self.project.clean();
        self.check();
        loop {
            match orders.recv_timeout(CHECK_INTERVAL) {
                Ok(()) => {
                    self.update();
                    // Clics arrivés pendant la compilation.
                    while orders.try_recv().is_ok() {}
                }
                Err(RecvTimeoutError::Timeout) => self.check(),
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
}
