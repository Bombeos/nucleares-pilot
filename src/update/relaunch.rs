//! Relais entre l'ancien programme et le nouveau, une fois la fenêtre de l'ancien fermée.
//!
//! L'ancien a rendu la main au jeu comme à une fermeture normale, puis lance le nouveau avec
//! `--reprise` : les modes à remettre et la place de la fenêtre. Il reste ensuite deux minutes en
//! arrière-plan : si le nouveau s'arrête sur une erreur, il relance l'ancienne version à sa place.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::lang::tr;
use crate::config::Config;
use crate::control::{Handover, Settings};

/// Durée pendant laquelle l'ancien programme surveille le nouveau (une erreur au démarrage attend que
/// le joueur ferme sa boîte de message).
pub(super) const WATCH_FOR: Duration = Duration::from_secs(120);
/// Au-delà, la reprise est périmée : la centrale, ou les choix du joueur, ont pu changer entre-temps.
const RESUME_MAX_AGE_S: u64 = 30;

/// Place de la fenêtre, en pixels de l'écran.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Pixels par point de l'écran où elle était.
    pub scale: f32,
    pub maximized: bool,
}

/// Ce que le programme relancé reçoit (`--reprise`, en JSON).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Resume {
    /// Heure du passage de relais (secondes depuis 1970).
    pub at_unix_s: u64,
    pub pilot: Handover,
    pub window: Option<WindowPlace>,
    /// La nouvelle version ne démarre pas : c'est l'ancienne qui est relancée.
    pub rolled_back: bool,
    /// Relancé après un plantage de la fenêtre : heures des plantages récents (voir [`super::rescue`]).
    pub crashes: Vec<u64>,
}

impl Resume {
    pub fn new(pilot: Handover, window: Option<WindowPlace>) -> Self {
        Self { at_unix_s: unix_now(), pilot, window, rolled_back: false, crashes: Vec::new() }
    }

    /// Lit l'argument `--reprise`. Illisible ou trop vieux : tout reste sur OFF, et on le dit.
    pub fn parse(text: &str) -> Self {
        let mut resume: Self = serde_json::from_str(text).unwrap_or_default();
        if unix_now().abs_diff(resume.at_unix_s) > RESUME_MAX_AGE_S {
            resume.pilot = Handover { notes: vec![tr!("reprise périmée : tout est resté sur OFF").into()], ..Handover::default() };
        }
        resume
    }
}

/// Réglages au lancement : ceux du disque, avec les modes de l'ancien pilote s'il faut prendre sa suite
/// (sinon tout est en MANUEL). Le texte signale un fichier de réglages illisible.
pub fn starting_settings(config: &Config) -> (Settings, Option<String>) {
    let (mut settings, warning) = Settings::load(&config.data_dir);
    settings.sanitize();
    if let Some(resume) = &config.resume {
        resume.pilot.apply(&mut settings);
    }
    (settings, warning)
}

pub(super) fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Le relais à passer quand la fenêtre est fermée.
#[derive(Debug, Clone)]
pub struct Relaunch {
    pub exe: PathBuf,
    /// Version qui tournait, relancée si la nouvelle ne démarre pas.
    pub previous: PathBuf,
    /// Options de la ligne de commande (adresse du jeu, dossier de données…).
    pub args: Vec<OsString>,
    pub resume: Resume,
}

impl Relaunch {
    /// Lance le nouveau programme et le surveille. `log` note un échec dans `data/erreurs.txt`.
    pub fn run(self, log: impl Fn(&str)) -> Result<(), String> {
        let why = match launch(&self.exe, &self.args, &self.resume) {
            Err(error) => error,
            Ok(mut child) => {
                let started = Instant::now();
                loop {
                    match child.try_wait() {
                        Ok(Some(status)) if !status.success() => break tr!("arrêt au démarrage, {status}"),
                        // Fermé normalement par le joueur, ou surveillance impossible.
                        Ok(Some(_)) | Err(_) => return Ok(()),
                        Ok(None) if started.elapsed() >= WATCH_FOR => return Ok(()),
                        Ok(None) => thread::sleep(Duration::from_millis(100)),
                    }
                }
            }
        };
        log(&tr!("La nouvelle version du pilote n'a pas démarré ({why}) : l'ancienne est relancée."));
        self.restore();
        let resume = Resume { rolled_back: true, ..self.resume.clone() };
        launch(&self.previous, &self.args, &resume).map(|_| ())
    }

    /// Remet l'ancienne version sous le nom habituel : le prochain lancement ne retombe pas sur celle qui
    /// ne démarre pas.
    fn restore(&self) {
        if self.exe != self.previous {
            // Effacé d'abord : cargo donne deux noms au même fichier, écrire dedans changerait les deux.
            let _ = fs::remove_file(&self.exe).and_then(|()| fs::copy(&self.previous, &self.exe));
        }
    }
}

/// Lance un pilote qui prend la suite de celui-ci.
pub(super) fn launch(exe: &Path, args: &[OsString], resume: &Resume) -> Result<Child, String> {
    let text = serde_json::to_string(resume).map_err(|e| e.to_string())?;
    Command::new(exe)
        .args(args)
        .arg("--reprise")
        .arg(text)
        .spawn()
        .map_err(|e| tr!("{} ne se lance pas : {e}", exe.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_version_qui_ne_demarre_pas_laisse_sa_place_a_l_ancienne() {
        let dir = std::env::temp_dir().join(format!("pilote-relais-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (exe, previous) = (dir.join("pilote.exe"), dir.join("pilote-ancien.exe"));
        // Ni l'un ni l'autre n'est un programme : aucun ne se lance.
        fs::write(&exe, "nouveau").unwrap();
        fs::write(&previous, "ancien").unwrap();
        let resume = Resume::new(Handover::default(), None);
        let relaunch = Relaunch { exe: exe.clone(), previous, args: Vec::new(), resume };
        let noted = std::cell::RefCell::new(String::new());
        assert!(relaunch.run(|message| noted.borrow_mut().push_str(message)).is_err());
        assert!(noted.borrow().contains("n'a pas démarré"), "{}", noted.borrow());
        assert_eq!(fs::read_to_string(&exe).unwrap(), "ancien");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn une_reprise_recente_est_relue_une_vieille_est_ignoree() {
        let pilot = Handover { modes: [("gv".to_string(), "AUTO".to_string())].into(), ..Handover::default() };
        let window = Some(WindowPlace { x: -1920.0, y: 40.0, width: 1280.0, height: 900.0, scale: 1.25, maximized: true });
        let resume = Resume::new(pilot, window);
        let text = serde_json::to_string(&resume).unwrap();
        assert_eq!(Resume::parse(&text), resume);

        let old = Resume { at_unix_s: resume.at_unix_s - 600, ..resume };
        let back = Resume::parse(&serde_json::to_string(&old).unwrap());
        assert!(back.pilot.modes.is_empty() && back.pilot.notes.len() == 1);
        assert_eq!(back.window, window, "la fenêtre garde sa place");

        for text in ["", "{", "[1]", r#"{"window":{"x":1}}"#] {
            assert!(Resume::parse(text).pilot.modes.is_empty(), "{text}");
        }
    }
}
