//! Sauvetage : la fenêtre a planté, le pilote continue de conduire et se relance tout seul.
//!
//! Le cas courant n'est pas une faute du pilote : le gestionnaire d'affichage de Windows ou le pilote de
//! la carte graphique redémarre, la fenêtre perd l'accès à la carte et la bibliothèque d'affichage plante.
//! La régulation, dans son propre thread, marche encore : elle continue pendant que l'affichage revient.
//!
//! La fenêtre dit à chaque passage où en est le pilote ([`Rescue::follow`]). Au plantage, le crochet de
//! `main.rs` appelle [`Rescue::relaunch`] : après [`SETTLE_S`], la régulation s'arrête proprement et un
//! nouveau pilote reprend la suite avec `--reprise`, comme à une mise à jour. Rien n'est demandé à la
//! fenêtre plantée.
//!
//! Au-delà de [`MAX_CRASHES`] relances en [`CRASH_WINDOW_S`], la régulation continue sans fenêtre et le
//! joueur choisit : rouvrir la fenêtre ([`Rescue::retry`]) ou arrêter le pilote ([`Rescue::stop`]).

use std::ffi::OsString;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use super::relaunch::{Resume, WATCH_FOR, WindowPlace, launch, starting_settings, unix_now};
use crate::config::Config;
use crate::control::{Handover, Modes, PilotReport};
use crate::telemetry::Poller;
use crate::telemetry::poller::Stopper;

/// Relances permises pendant [`CRASH_WINDOW_S`].
pub const MAX_CRASHES: usize = 3;
/// Durée pendant laquelle un plantage compte (s).
const CRASH_WINDOW_S: u64 = 600;
/// Temps laissé à Windows et au pilote graphique pour se rétablir avant d'ouvrir la nouvelle fenêtre : au
/// premier plantage, au deuxième, au troisième (s). La régulation continue pendant ce temps.
const SETTLE_S: [u64; MAX_CRASHES] = [3, 10, 30];
/// Temps laissé à la régulation pour envoyer ses dernières commandes : deux pilotes ne commandent
/// jamais la centrale en même temps.
const STOP_GRACE: Duration = Duration::from_secs(6);

/// Ce que devient le pilote après un plantage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Un nouveau pilote est lancé : celui-ci n'a plus qu'à disparaître.
    Relaunched,
    /// Trop de plantages d'affilée : la régulation continue sans fenêtre, au joueur de choisir.
    Windowless,
    /// Trop de plantages d'affilée, et la régulation ne répond plus : le pilote reste fermé.
    TooMany,
    /// Rien à reprendre : plantage au tout premier démarrage, pendant la fermeture, ou juste après une
    /// mise à jour (l'ancienne version surveille la nouvelle et la remplace, voir `relaunch.rs`).
    NotMine,
    Failed(String),
}

struct State {
    /// Présent dès que la fenêtre est ouverte et que la régulation tourne.
    stopper: Option<Stopper>,
    args: Vec<OsString>,
    pilot: Handover,
    /// Modes choisis par le joueur, et lectures suspendues ou non : de quoi refaire `pilot` au relais.
    modes: Modes,
    paused: bool,
    window: Option<WindowPlace>,
    /// Heures des plantages précédents (secondes depuis 1970).
    crashes: Vec<u64>,
    /// L'ancienne version surveille celle-ci jusque-là.
    watched_until: Option<Instant>,
    closing: bool,
}

pub struct Rescue(Mutex<State>);

impl Rescue {
    pub fn new(config: &Config) -> Self {
        let resume = config.resume.clone().unwrap_or_default();
        let from_update = config.resume.is_some() && resume.crashes.is_empty() && !resume.rolled_back;
        Self(Mutex::new(State {
            stopper: None,
            args: config.to_args(),
            pilot: resume.pilot,
            modes: Modes::default(),
            paused: false,
            window: resume.window,
            crashes: resume.crashes,
            watched_until: from_update.then(|| Instant::now() + WATCH_FOR),
            closing: false,
        }))
    }

    /// La fenêtre est ouverte et la régulation tourne.
    pub fn arm(&self, stopper: Stopper, modes: Modes) {
        let mut state = self.state();
        state.stopper = Some(stopper);
        state.modes = modes;
    }

    /// Ce que le nouveau pilote devra reprendre.
    pub fn follow(&self, args: Vec<OsString>, modes: Modes, report: Option<&PilotReport>, paused: bool, window: Option<WindowPlace>) {
        let mut state = self.state();
        state.args = args;
        state.modes = modes;
        state.paused = paused;
        // Avant le premier rapport, ce que ce pilote a lui-même reçu en reprise reste valable.
        if report.is_some() {
            state.pilot = Handover::capture(modes, report, paused);
        }
        state.window = window;
    }

    /// Le pilote se ferme pour de bon : un plantage pendant la fermeture ne le relance pas.
    pub fn disarm(&self) {
        self.state().closing = true;
    }

    /// La fenêtre ne s'est pas rouverte après un plantage : plus rien ne conduit la centrale. La régulation
    /// reprend sans elle, le temps de réessayer. À garder en vie jusque-là.
    pub fn take_over(&self, config: &Config) -> Option<Poller> {
        let mut state = self.state();
        if state.closing || state.crashes.is_empty() || state.is_regulating() {
            return None;
        }
        let settings = starting_settings(config).0;
        state.modes = settings.modes;
        let poller = Poller::spawn(config, Arc::new(Mutex::new(settings)), || ()).ok()?;
        state.stopper = Some(poller.stopper());
        Some(poller)
    }

    /// Passe la main à un nouveau pilote. Appelé depuis le crochet de plantage : ne doit ni planter, ni
    /// attendre un verrou que le thread planté tiendrait.
    pub fn relaunch(&self) -> Outcome {
        let mut state = match self.0.try_lock() {
            Ok(state) => state,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return Outcome::NotMine,
        };
        let started = state.stopper.is_some() || !state.crashes.is_empty();
        let watched = state.watched_until.is_some_and(|until| Instant::now() < until);
        if state.closing || !started || watched {
            return Outcome::NotMine;
        }
        // Une seule relance par programme, même si un autre plantage suit celui-ci.
        state.closing = true;
        match count_crash(&state.crashes, unix_now()) {
            Some(crashes) => state.hand_over(crashes, "plantage de la fenêtre, le pilote se relance"),
            None if state.is_regulating() => Outcome::Windowless,
            None => {
                state.stop("plantage de la fenêtre");
                Outcome::TooMany
            }
        }
    }

    /// Après [`Outcome::Windowless`], le joueur veut rouvrir la fenêtre : le compte des plantages repart.
    pub fn retry(&self) -> Outcome {
        self.state().hand_over(vec![unix_now()], "fenêtre plantée, rouverte par le joueur")
    }

    /// Après [`Outcome::Windowless`], le joueur veut arrêter le pilote.
    pub fn stop(&self) {
        self.state().stop("fenêtre plantée, pilote arrêté par le joueur");
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    fn is_regulating(&self) -> bool {
        self.stopper.as_ref().is_some_and(|s| s.is_alive(STOP_GRACE))
    }

    fn stop(&mut self, reason: &str) {
        let Some(stopper) = self.stopper.take() else { return };
        stopper.stop(STOP_GRACE, reason);
        // Une turbine déclenchée ou un arrêt d'urgence pendant l'attente ne doit pas être défait.
        if let Some(report) = stopper.unread_report() {
            self.pilot = Handover::capture(self.modes, Some(&report), self.paused);
        }
    }

    fn hand_over(&mut self, crashes: Vec<u64>, reason: &str) -> Outcome {
        // La régulation continue pendant ce temps.
        thread::sleep(Duration::from_secs(SETTLE_S[crashes.len().clamp(1, MAX_CRASHES) - 1]));
        self.stop(reason);
        let resume = Resume { crashes, ..Resume::new(self.pilot.clone(), self.window) };
        let launched = std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| launch(&exe, &self.args, &resume));
        launched.map_or_else(Outcome::Failed, |_| Outcome::Relaunched)
    }
}

/// Ajoute le plantage de maintenant à ceux qui comptent encore. `None` : il y en a trop, on s'arrête.
fn count_crash(before: &[u64], now: u64) -> Option<Vec<u64>> {
    let mut recent: Vec<u64> = before.iter().copied().filter(|at| now.abs_diff(*at) < CRASH_WINDOW_S).collect();
    if recent.len() >= MAX_CRASHES {
        return None;
    }
    recent.push(now);
    Some(recent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rescue(resume: Option<Resume>) -> Rescue {
        Rescue::new(&Config { resume, ..Config::default() })
    }

    #[test]
    fn trois_relances_en_dix_minutes_puis_le_pilote_reste_ferme() {
        let mut crashes = Vec::new();
        for n in 1..=MAX_CRASHES {
            crashes = count_crash(&crashes, 1000 + n as u64 * 20).expect("relance permise");
            assert_eq!(crashes.len(), n);
        }
        assert_eq!(count_crash(&crashes, 1100), None);
        // Dix minutes plus tard, les anciens plantages ne comptent plus.
        assert_eq!(count_crash(&crashes, 1060 + CRASH_WINDOW_S), Some(vec![1060 + CRASH_WINDOW_S]));
    }

    #[test]
    fn pas_de_relance_au_premier_demarrage_a_la_fermeture_ni_sous_surveillance() {
        assert_eq!(rescue(None).relaunch(), Outcome::NotMine, "la fenêtre ne s'est jamais ouverte");
        // Juste après une mise à jour, c'est l'ancienne version qui prend la suite.
        assert_eq!(rescue(Some(Resume::new(Handover::default(), None))).relaunch(), Outcome::NotMine);
        let crashed = Resume { crashes: vec![unix_now()], ..Resume::default() };
        let closing = rescue(Some(crashed));
        closing.disarm();
        assert_eq!(closing.relaunch(), Outcome::NotMine);
    }

    #[test]
    fn trop_de_plantages_arretent_la_regulation_sans_relancer() {
        let now = unix_now();
        let rescue = rescue(Some(Resume { crashes: vec![now; MAX_CRASHES], ..Resume::default() }));
        assert_eq!(rescue.relaunch(), Outcome::TooMany);
        assert_eq!(rescue.relaunch(), Outcome::NotMine, "une seule décision par programme");
    }
}
