//! Grave dans le programme l'empreinte des sources qui ont servi à le compiler : le pilote la compare
//! aux sources du dossier pour savoir qu'il faut recompiler (bouton « Mettre à jour », voir `src/update`).
//! Y met aussi l'icône et le nom que Windows montre (Explorateur, barre des tâches, gestionnaire des tâches).

#[allow(dead_code)]
#[path = "src/update/fingerprint.rs"]
mod fingerprint;

use std::path::Path;

/// Dessinée par `installer/images.py`, comme celle du setup.
const ICON: &str = "installer/nucleares-pilot.ico";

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
    windows_identity();
}

/// Sans elle le pilote marche aussi : une erreur (outil `rc.exe` absent du PC) ne bloque pas la compilation.
fn windows_identity() {
    println!("cargo:rerun-if-changed={ICON}");
    println!("cargo:rerun-if-env-changed=NUCLEARES_RELEASE");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon(ICON).set("FileDescription", "Nucleares Pilot").set("ProductName", "Nucleares Pilot");
    // Numéro de la version publiée (voir `src/update/release.rs`), sinon celui de Cargo.toml.
    if let Ok(version) = std::env::var("NUCLEARES_RELEASE") {
        let parts: Vec<u64> = version.split('.').filter_map(|part| part.parse().ok()).collect();
        if let [major, minor, patch] = parts[..] {
            let number = major << 48 | minor << 32 | patch << 16;
            resource
                .set_version_info(winresource::VersionInfo::FILEVERSION, number)
                .set_version_info(winresource::VersionInfo::PRODUCTVERSION, number)
                .set("FileVersion", &version)
                .set("ProductVersion", &version);
        }
    }
    if let Err(error) = resource.compile() {
        println!("cargo:warning=programme sans icône : {error}");
    }
}
