//! Lecture du dossier des sauvegardes du jeu, sur ce PC, en lecture seule ([`crate::control::savegame`]).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::control::savegame::SaveNote;

/// Dossier des sauvegardes, sous le dossier de l'utilisateur Windows.
const FOLDER: &str = "AppData/LocalLow/Aerilian/Nucleares/Savegames";
/// Une sauvegarde illisible n'est relue que si elle est plus récente que ça : le jeu l'écrivait peut-être.
const WRITING: Duration = Duration::from_secs(60);
/// Taille d'un fichier au-delà de laquelle ce n'est pas une sauvegarde (elles font moins de 1 Mo).
const MAX_FILE: u64 = 64 * 1024 * 1024;

/// Sauvegardes déjà lues : un fichier n'est relu que s'il a changé.
#[derive(Debug)]
pub struct SaveFolder {
    dir: PathBuf,
    read: BTreeMap<PathBuf, (SystemTime, u64, Option<SaveNote>)>,
}

impl SaveFolder {
    /// Dossier du jeu, s'il tourne sur ce PC (`local`) et s'il existe.
    pub fn locate(local: bool) -> Option<Self> {
        // Les tests ne lisent pas les vraies sauvegardes.
        if !local || cfg!(test) {
            return None;
        }
        let dir = Path::new(&std::env::var_os("USERPROFILE")?).join(FOLDER);
        dir.is_dir().then(|| Self::new(dir))
    }

    fn new(dir: PathBuf) -> Self {
        Self { dir, read: BTreeMap::new() }
    }

    /// Relit ce qui a changé et renvoie ce que disent toutes les sauvegardes.
    pub fn refresh(&mut self) -> Arc<[SaveNote]> {
        let mut found = BTreeMap::new();
        for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            let Ok(modified) = meta.modified() else { continue };
            if !meta.is_file() || meta.len() > MAX_FILE || path.extension().is_none_or(|ext| ext != "xml") {
                continue;
            }
            let same = self.read.remove(&path).filter(|(at, size, note)| {
                (*at, *size) == (modified, meta.len()) && (note.is_some() || modified.elapsed().is_ok_and(|age| age > WRITING))
            });
            let known = same.unwrap_or_else(|| {
                (modified, meta.len(), fs::read(&path).ok().and_then(|bytes| SaveNote::parse(&bytes, modified)))
            });
            found.insert(path, known);
        }
        self.read = found;
        self.read.values().filter_map(|(_, _, note)| note.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::savegame::tests::{EVENT, file};

    #[test]
    fn dossier_relu_seulement_si_une_sauvegarde_change() {
        let dir = std::env::temp_dir().join(format!("nucleares_saves_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("savegame_026_00001.xml"), file(true)).unwrap();
        fs::write(dir.join("savegame_026_00001.xml.stats"), b"stats").unwrap();
        let whole = file(false);
        fs::write(dir.join("savegame_026_AUTOSAVE.xml"), &whole[..40]).unwrap();
        let mut folder = SaveFolder::new(dir.clone());
        let saves = folder.refresh();
        assert_eq!(saves.iter().map(|save| save.event).collect::<Vec<_>>(), [Some(EVENT)]);
        // Le jeu a fini d'écrire la sauvegarde automatique.
        fs::write(dir.join("savegame_026_AUTOSAVE.xml"), &whole).unwrap();
        assert_eq!(folder.refresh().iter().map(|save| save.event).collect::<Vec<_>>(), [Some(EVENT), None]);
        // Sauvegarde effacée par le joueur, puis dossier disparu.
        fs::remove_file(dir.join("savegame_026_00001.xml")).unwrap();
        assert_eq!(folder.refresh().len(), 1);
        fs::remove_dir_all(&dir).unwrap();
        assert!(folder.refresh().is_empty());
    }
}
