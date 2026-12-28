//! Dernière fois que GitHub a répondu « rien de plus récent », gardée dans le dossier de données : un
//! pilote relancé peu après ne redemande pas, il attend la fin de l'heure en cours.
//!
//! Une ligne : le numéro du programme qui a demandé, et l'heure (secondes depuis 1970). Un autre numéro
//! (mise à jour, retour à une ancienne version) ne compte pas : ce programme-là n'a pas encore demandé.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::release::Version;

/// Nom du fichier, dans le dossier de données.
pub const FILE: &str = "derniere_verification.txt";

pub struct LastCheck {
    pub file: PathBuf,
    /// Version de ce programme.
    pub version: Version,
}

impl LastCheck {
    /// Heure et âge de la dernière vérification, si elle a moins de `max_age`. Une heure à venir
    /// (horloge du PC corrigée depuis) ne compte pas.
    pub fn recent(&self, max_age: Duration) -> Option<(SystemTime, Duration)> {
        let text = fs::read_to_string(&self.file).ok()?;
        let (version, seconds) = text.trim().split_once(' ')?;
        if Version::parse(version)? != self.version {
            return None;
        }
        let at = UNIX_EPOCH.checked_add(Duration::from_secs(seconds.parse().ok()?))?;
        let age = at.elapsed().ok()?;
        (age < max_age).then_some((at, age))
    }

    /// Impossible à écrire : le prochain lancement redemandera, rien de plus.
    pub fn save(&self, at: SystemTime) {
        let seconds = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let _ = self.file.parent().map_or(Ok(()), fs::create_dir_all);
        let _ = fs::write(&self.file, format!("{} {seconds}\n", self.version));
    }

    /// Le prochain lancement redemandera tout de suite.
    pub fn forget(&self) {
        let _ = fs::remove_file(&self.file);
    }
}
