//! Grave dans le programme l'empreinte des sources qui ont servi à le compiler : le pilote la compare
//! aux sources du dossier pour savoir qu'il faut recompiler (bouton « Mettre à jour », voir `src/update`).

#[allow(dead_code)]
#[path = "src/update/fingerprint.rs"]
mod fingerprint;

use std::path::Path;

fn main() {
    let root = std::env::var("CARGO_MANIFEST_DIR").expect("cargo donne toujours le dossier du projet");
    let sources = fingerprint::list(Path::new(&root)).expect("sources lisibles");
    let hash = fingerprint::hash(&sources).expect("sources lisibles");
    println!("cargo:rustc-env=NUCLEARES_SOURCES={hash}");
    for path in fingerprint::WATCHED {
        println!("cargo:rerun-if-changed={path}");
    }
    // Le bouton « Mettre à jour » s'en sert quand cargo n'a pas vu un changement (fichier remplacé par
    // une copie plus ancienne : cargo ne regarde que les dates).
    println!("cargo:rerun-if-env-changed={}", fingerprint::REBUILD_ENV);
}
