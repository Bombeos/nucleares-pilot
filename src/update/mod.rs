//! Mise à jour du pilote en un clic : il voit que son code a changé, se recompile et redémarre.
//!
//! - [`fingerprint`] : empreinte des sources, gravée dans le programme à la compilation (`build.rs`) ;
//! - [`compile`]     : compilation par `cargo`, à côté du programme en marche ;
//! - [`relaunch`]    : relais entre l'ancien programme et le nouveau.
//!
//! Déroulement : le thread « mise_a_jour » compare toutes les [`CHECK_INTERVAL`] les sources du dossier
//! à celles du programme en marche. Au clic, il compile **pendant que le pilote continue de conduire la
//! centrale** : une compilation ratée ne change donc rien pour elle. Une fois le nouveau programme
//! compilé et essayé (`--empreinte`), l'interface se ferme et le lance (voir `ui/app.rs`).

pub mod compile;
pub mod fingerprint;
pub mod relaunch;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use compile::Project;
use fingerprint::Source;
pub use relaunch::{Relaunch, Resume, WindowPlace};

/// Empreinte des sources de ce programme.
pub const BUILT_FROM: &str = env!("NUCLEARES_SOURCES");

/// Intervalle entre deux vérifications des sources (dates et tailles ; le contenu n'est relu que si
/// elles ont bougé).
const CHECK_INTERVAL: Duration = Duration::from_secs(3);
/// Calme demandé avant de proposer la mise à jour : une livraison dépose plusieurs fichiers.
const SETTLE: Duration = Duration::from_secs(10);
/// Sortie complète de la dernière compilation, dans le dossier de données.
pub const LOG_FILE: &str = "mise_a_jour.txt";

#[derive(Debug, Clone, PartialEq)]
pub enum UpdateState {
    /// Pas encore vérifié, ou pas de sources à côté du programme : rien à proposer.
    Unknown,
    UpToDate,
    /// Des fichiers sont en train de changer.
    Arriving,
    /// Le code a changé (date du fichier le plus récent).
    Changed { modified: SystemTime },
    Compiling { since: Instant },
    /// Compilé et essayé : reste à redémarrer sur ce programme. `previous` : celui qui tourne.
    Compiled { exe: PathBuf, previous: PathBuf },
    /// La compilation a échoué, le programme en marche continue.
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
    /// Démarre la surveillance des sources. `notify` est appelé à chaque changement d'état.
    pub fn spawn(data_dir: PathBuf, notify: impl Fn() + Send + 'static) -> Self {
        let state = Arc::new(Mutex::new(UpdateState::Unknown));
        let (orders, inbox) = mpsc::channel();
        if let Some(project) = Project::of_this_program() {
            let worker = Worker { project, data_dir, watch: Watch::new(BUILT_FROM), state: Arc::clone(&state), notify };
            // Sans ce thread, il n'y a pas de bouton « Mettre à jour » : le reste du pilote marche.
            let _ = thread::Builder::new().name("mise_a_jour".into()).spawn(move || worker.run(&inbox));
        }
        Self { state, orders }
    }

    pub fn state(&self) -> UpdateState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Lance la compilation (sans effet si elle est déjà en cours).
    pub fn start(&self) {
        let _ = self.orders.send(());
    }
}

struct Worker<N> {
    project: Project,
    data_dir: PathBuf,
    watch: Watch,
    state: Arc<Mutex<UpdateState>>,
    notify: N,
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

    fn set(&self, new: UpdateState) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if *state != new {
            *state = new;
            drop(state);
            (self.notify)();
        }
    }

    fn check(&mut self) {
        let Some((new, moved)) = self.watch.look(&self.project.root) else { return };
        let current = self.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match current {
            UpdateState::Compiled { .. } => {}
            // L'erreur reste affichée tant que personne n'a retouché le code.
            UpdateState::Failed { .. } if !moved => {}
            _ => self.set(new),
        }
    }

    fn update(&mut self) {
        self.set(UpdateState::Compiling { since: Instant::now() });
        let result = self.project.update();
        let log = self.data_dir.join(LOG_FILE);
        let _ = std::fs::create_dir_all(&self.data_dir).and_then(|()| std::fs::write(&log, &result.log));
        // Les sources vues par cette compilation : seul un changement ultérieur efface son erreur.
        let _ = self.watch.look(&self.project.root);
        self.set(match result.outcome {
            Ok(built) => UpdateState::Compiled { exe: built.exe, previous: built.previous },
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
