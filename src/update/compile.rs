//! Compilation du nouveau pilote par `cargo`, pendant que l'ancien tourne.
//!
//! Windows interdit d'écrire dans un programme en marche, mais permet de le renommer. Avant de
//! compiler, le pilote renomme donc son propre fichier (`nucleares-pilot-ancien.exe`) et en laisse une
//! copie à la place : `target\release\nucleares-pilot.exe` existe et se lance à tout moment, même si la
//! compilation échoue ou si le PC s'éteint au milieu. L'ancien fichier reste ensuite comme secours.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value as Json;

use crate::lang::tr;
use super::fingerprint;

const PROGRAM: &str = "nucleares-pilot";
/// Nom du programme en marche une fois mis de côté.
const PREVIOUS: &str = "nucleares-pilot-ancien";
/// Ajouté au fichier de `deps/` mis de côté (le même fichier que le programme, sous un autre nom).
const ASIDE_SUFFIX: &str = ".ancien";
/// Temps laissé au nouveau programme pour donner son empreinte (l'antivirus peut l'examiner avant).
const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

/// Le dossier du projet, et le programme en marche.
#[derive(Debug)]
pub struct Project {
    pub root: PathBuf,
    running: PathBuf,
}

/// Résultat d'une mise à jour, avec tout ce que cargo a écrit.
pub struct Update {
    pub outcome: Result<Built, String>,
    pub log: String,
}

#[derive(Debug)]
pub struct Built {
    pub exe: PathBuf,
    /// Programme en marche, à relancer si le nouveau ne démarre pas.
    pub previous: PathBuf,
}

impl Project {
    /// Projet de ce programme : le dossier qui contient son `target/`, sinon celui où il a été compilé.
    /// `None` s'il n'y a pas de sources (programme copié ailleurs) : pas de mise à jour possible.
    pub fn of_this_program() -> Option<Self> {
        let running = std::env::current_exe().ok()?;
        let built_in = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = running.ancestors().skip(1).chain([built_in]).find(|dir| is_project(dir))?.to_path_buf();
        Some(Self { root, running })
    }

    /// Efface ce que les mises à jour précédentes ont mis de côté, sauf un ancien programme (secours).
    /// Un fichier encore ouvert reste : il partira au lancement suivant.
    pub fn clean(&self) {
        let Some(dir) = self.running.parent() else { return };
        let twins = files(&dir.join("deps")).into_iter().filter(|p| file_name(p).ends_with(ASIDE_SUFFIX));
        let spares = files(dir).into_iter().filter(|p| file_name(p).starts_with(&format!("{PREVIOUS}-")) && *p != self.running);
        for path in twins.chain(spares) {
            let _ = fs::remove_file(path);
        }
    }

    /// Compile les sources actuelles et vérifie que le programme obtenu en vient et s'exécute.
    pub fn update(&mut self) -> Update {
        let mut log = String::new();
        let outcome = self.try_update(&mut log);
        if let Err(message) = &outcome {
            log.push_str(&tr!("\nÉchec : {message}\n"));
        }
        Update { outcome, log }
    }

    fn try_update(&mut self, log: &mut String) -> Result<Built, String> {
        let wanted = self.sources()?;
        let previous =
            self.step_aside().map_err(|e| tr!("Impossible de mettre de côté le programme en marche ({e})."))?;
        let mut exe = self.build(None, log)?;
        if probe_or_restore(&exe, &previous)? != wanted && self.sources()? == wanted {
            // cargo ne regarde que les dates : un fichier remplacé par une copie plus ancienne lui échappe.
            log.push_str(tr!("\ncargo n'a pas vu le changement : toutes les sources sont recompilées.\n"));
            exe = self.build(Some(&wanted), log)?;
            if probe_or_restore(&exe, &previous)? != wanted {
                return Err(tr!("cargo a rendu un programme qui ne vient pas du code actuel.").into());
            }
        }
        Ok(Built { exe, previous })
    }

    fn sources(&self) -> Result<String, String> {
        fingerprint::list(&self.root)
            .and_then(|sources| fingerprint::hash(&sources))
            .map_err(|e| tr!("Code source illisible ({e})."))
    }

    /// Libère les noms de fichier que cargo va écrire. Rend le nouveau chemin du programme en marche.
    fn step_aside(&mut self) -> io::Result<PathBuf> {
        let Some(dir) = self.running.parent().map(Path::to_path_buf) else { return Ok(self.running.clone()) };
        // Déjà fait (nouvel essai après un échec), ou programme lancé hors du dossier de cargo.
        if file_name(&self.running).starts_with(PREVIOUS) || !dir.join("deps").is_dir() {
            return Ok(self.running.clone());
        }
        // cargo donne deux noms au même fichier (lien dur) : `release\nucleares-pilot.exe` et
        // `release\deps\nucleares_pilot-….exe`. L'éditeur de liens écrit dans le second.
        let me = fs::metadata(&self.running)?;
        for path in files(&dir.join("deps")) {
            let name = file_name(&path);
            let twin = name.starts_with("nucleares_pilot-")
                && !name.ends_with(ASIDE_SUFFIX)
                && fs::metadata(&path).is_ok_and(|m| m.len() == me.len() && m.modified().ok() == me.modified().ok());
            if twin && path.extension() == self.running.extension() {
                fs::rename(&path, path.with_file_name(format!("{name}{ASIDE_SUFFIX}")))?;
            }
        }
        let previous = (1..10)
            .map(|n| dir.join(if n == 1 { exe_name(PREVIOUS) } else { exe_name(&format!("{PREVIOUS}-{n}")) }))
            // Un ancien programme encore ouvert (mise à jour toute récente) garde son nom.
            .find(|path| fs::remove_file(path).is_ok() || !path.exists())
            .ok_or_else(|| io::Error::other(tr!("trop d'anciennes versions encore ouvertes")))?;
        fs::rename(&self.running, &previous)?;
        if let Err(e) = fs::copy(&previous, &self.running) {
            let _ = fs::rename(&previous, &self.running);
            return Err(e);
        }
        self.running = previous.clone();
        Ok(previous)
    }

    /// Lance cargo, comme `lancer.bat`, et rend le chemin du programme compilé.
    fn build(&self, force: Option<&str>, log: &mut String) -> Result<PathBuf, String> {
        let mut args = vec!["build", "--bin", PROGRAM, "--color", "never", "--message-format", "json-render-diagnostics"];
        if !cfg!(debug_assertions) {
            args.push("--release");
        }
        log.push_str(&format!("> cargo {}\n", args.join(" ")));
        let mut command = cargo();
        command.args(&args).current_dir(&self.root);
        if let Some(value) = force {
            command.env(fingerprint::REBUILD_ENV, value);
        }
        quiet(&mut command);
        let output = command.stdin(Stdio::null()).output().map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => tr!("cargo est introuvable : Rust est-il installé sur ce PC ?").to_string(),
            _ => tr!("cargo ne se lance pas ({e})."),
        })?;
        log.push_str(&String::from_utf8_lossy(&output.stderr));
        if !output.status.success() {
            return Err(tr!("Le nouveau code ne compile pas.").into());
        }
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<Json>(line).ok())
            .filter(|m| m["reason"] == "compiler-artifact" && m["target"]["name"] == PROGRAM)
            .find_map(|m| m["executable"].as_str().map(PathBuf::from))
            .ok_or_else(|| tr!("cargo n'a pas indiqué où est le nouveau programme.").to_string())
    }
}

fn is_project(dir: &Path) -> bool {
    dir.join("build.rs").is_file()
        && fs::read_to_string(dir.join("Cargo.toml")).is_ok_and(|text| text.contains(&format!("name = \"{PROGRAM}\"")))
}

/// Empreinte du nouveau programme ; s'il ne s'exécute pas, une copie de l'ancien reprend sa place.
fn probe_or_restore(exe: &Path, previous: &Path) -> Result<String, String> {
    probe(exe, "--empreinte").inspect_err(|_| {
        // Effacé d'abord : écrire dedans changerait aussi le fichier de `deps/` (lien dur).
        let _ = fs::remove_file(exe).and_then(|()| fs::copy(previous, exe));
    })
}

/// Demande au nouveau programme son empreinte ou sa version : vérifie au passage qu'il s'exécute.
pub(super) fn probe(exe: &Path, question: &str) -> Result<String, String> {
    let fail = |why: String| tr!("Le nouveau programme ne s'exécute pas ({why}).");
    let mut command = Command::new(exe);
    quiet(&mut command);
    let mut child = command
        .arg(question)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| fail(e.to_string()))?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < PROBE_TIMEOUT => thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(fail(tr!("pas de réponse").into()));
            }
            Err(e) => return Err(fail(e.to_string())),
        }
    };
    if !status.success() {
        return Err(fail(status.to_string()));
    }
    let mut text = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        stdout.read_to_string(&mut text).map_err(|e| fail(e.to_string()))?;
    }
    Ok(text.trim().to_string())
}

/// `cargo` du PATH, sinon celui de l'installation habituelle de Rust.
fn cargo() -> Command {
    let on_path = std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(exe_name("cargo")).is_file()));
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| Some(std::env::home_dir()?.join(".cargo")));
    match home.map(|home| home.join("bin").join(exe_name("cargo"))) {
        Some(installed) if !on_path && installed.is_file() => Command::new(installed),
        _ => Command::new("cargo"),
    }
}

/// Sans fenêtre console, et en priorité basse (héritée par le compilateur) : le jeu et le pilote qui
/// conduit la centrale passent avant.
#[cfg(windows)]
fn quiet(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
    command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
}

#[cfg(not(windows))]
fn quiet(_command: &mut Command) {}

fn exe_name(stem: &str) -> String {
    format!("{stem}{}", std::env::consts::EXE_SUFFIX)
}

pub(super) fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

pub(super) fn files(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).collect()
}
