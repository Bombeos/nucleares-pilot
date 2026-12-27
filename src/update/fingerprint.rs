//! Empreinte des sources du pilote : la même fonction sert à la compilation (`build.rs`, qui la grave
//! dans le programme) et au pilote en marche (qui la recalcule pour voir si le code a changé).
//!
//! Le contenu compte, pas les dates : un fichier réécrit à l'identique ne propose pas de mise à jour.
//! Ce fichier est inclus tel quel par `build.rs` : il ne dépend que de la bibliothèque standard.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Ce qui entre dans le programme, depuis le dossier du projet.
pub const WATCHED: [&str; 4] = ["src", "Cargo.toml", "Cargo.lock", "build.rs"];

/// Variable d'environnement qui force cargo à relire toutes les sources (sa valeur change).
pub const REBUILD_ENV: &str = "NUCLEARES_REBUILD";

/// Un fichier source, avec de quoi voir sans le lire qu'il a changé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// Chemin depuis le dossier du projet, avec des « / ».
    pub name: String,
    pub path: PathBuf,
    pub len: u64,
    pub modified: SystemTime,
}

/// Les sources du projet, triées par nom.
pub fn list(root: &Path) -> io::Result<Vec<Source>> {
    let mut sources = Vec::new();
    for name in WATCHED {
        collect(&root.join(name), name.to_string(), &mut sources)?;
    }
    sources.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(sources)
}

fn collect(path: &Path, name: String, sources: &mut Vec<Source>) -> io::Result<()> {
    let meta = fs::metadata(path)?;
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let child = format!("{name}/{}", entry.file_name().to_string_lossy());
            collect(&entry.path(), child, sources)?;
        }
    } else {
        sources.push(Source { name, path: path.to_path_buf(), len: meta.len(), modified: meta.modified()? });
    }
    Ok(())
}

/// Empreinte des noms et du contenu des fichiers (FNV-1a 64 bits, en hexadécimal).
pub fn hash(sources: &[Source]) -> io::Result<String> {
    let mut state: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            state = (state ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for source in sources {
        let content = fs::read(&source.path)?;
        feed(source.name.as_bytes());
        feed(&(content.len() as u64).to_le_bytes());
        feed(&content);
    }
    Ok(format!("{state:016x}"))
}
