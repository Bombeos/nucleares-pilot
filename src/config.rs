//! Configuration du pilote : adresse du jeu, cadence d'interrogation, dossier de données.
//!
//! Tout se règle par la ligne de commande ou par la variable d'environnement
//! `NUCLEARES_URL`. Exemple : `nucleares-pilot --port 8785 --interval-ms 100`.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use crate::lang::tr;
use crate::update::{RELEASE, Resume};

/// Port par défaut du serveur web du jeu.
pub const DEFAULT_PORT: u16 = 8785;
/// Intervalle par défaut entre deux lectures, à vitesse ×1 (ms).
pub const DEFAULT_INTERVAL_MS: u64 = 100;
/// Intervalle minimal accepté en ligne de commande (ms).
const MIN_INTERVAL_MS: u64 = 20;

/// Ce que le programme doit faire au lancement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunMode {
    /// Ouvre le tableau de bord (comportement normal).
    Gui,
    /// Interroge le jeu une fois, enregistre les fichiers dans `data/` et affiche les variables dans la console.
    Dump,
    /// Mesure la liaison avec le jeu (temps de réponse, rafraîchissement des valeurs), en lecture seule.
    Measure,
    /// Écrit l'empreinte des sources de ce programme et quitte (contrôle après une compilation).
    Fingerprint,
    /// Écrit la version de ce programme et quitte (contrôle après un téléchargement).
    Version,
    /// Affiche l'aide de la ligne de commande.
    Help,
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Adresse de base du serveur web du jeu, terminée par `/`.
    pub base_url: String,
    /// Intervalle entre deux lectures de `WEBSERVER_BATCH_GET` à vitesse ×1 (divisé par la
    /// vitesse du jeu quand elle est plus grande).
    pub poll_interval: Duration,
    /// Délai maximal d'une requête HTTP.
    pub request_timeout: Duration,
    /// Dossier où sont enregistrées les réponses brutes du jeu.
    pub data_dir: PathBuf,
    /// Relancé par une mise à jour ou après un plantage : ce qu'il faut reprendre de l'ancien programme.
    pub resume: Option<Resume>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            // « localhost » obligatoire : le serveur du jeu n'écoute que sur l'IPv6 (::1) et
            // refuse les requêtes dont l'en-tête Host n'est pas « localhost » (constaté le 2026-12-17).
            base_url: format!("http://localhost:{DEFAULT_PORT}/"),
            poll_interval: Duration::from_millis(DEFAULT_INTERVAL_MS),
            request_timeout: Duration::from_secs(2),
            data_dir: PathBuf::from("data"),
            resume: None,
        }
    }
}

impl Config {
    /// Lit la configuration depuis `NUCLEARES_URL` puis depuis les arguments de la ligne de commande.
    pub fn from_env_and_args() -> Result<(Self, RunMode), String> {
        let mut config = Self::default();
        if RELEASE.is_some()
            && let Some(data_dir) = data_beside_program()
        {
            config.data_dir = data_dir;
        }
        let mut mode = RunMode::Gui;

        if let Ok(url) = std::env::var("NUCLEARES_URL")
            && !url.trim().is_empty()
        {
            config.base_url = normalize_url(&url);
        }

        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--dump" => mode = RunMode::Dump,
                "--mesure" => mode = RunMode::Measure,
                "--empreinte" => mode = RunMode::Fingerprint,
                "--version" => mode = RunMode::Version,
                "-h" | "--help" => mode = RunMode::Help,
                "--url" => {
                    let url = args.next().ok_or(tr!("--url attend une adresse, ex. http://localhost:8785"))?;
                    config.base_url = normalize_url(&url);
                }
                "--port" => {
                    let port: u16 = args
                        .next()
                        .ok_or(tr!("--port attend un numéro de port"))?
                        .parse()
                        .map_err(|_| tr!("--port attend un nombre entre 1 et 65535").to_string())?;
                    config.base_url = format!("http://localhost:{port}/");
                }
                "--interval-ms" => {
                    let ms: u64 = args
                        .next()
                        .ok_or(tr!("--interval-ms attend une durée en millisecondes"))?
                        .parse()
                        .map_err(|_| tr!("--interval-ms attend un nombre entier").to_string())?;
                    config.poll_interval = Duration::from_millis(ms.max(MIN_INTERVAL_MS));
                }
                "--data-dir" => {
                    config.data_dir = PathBuf::from(args.next().ok_or(tr!("--data-dir attend un dossier"))?);
                }
                "--reprise" => config.resume = Some(Resume::parse(&args.next().unwrap_or_default())),
                other => return Err(tr!("argument inconnu : {other} (essaie --help)")),
            }
        }

        Ok((config, mode))
    }

    /// Options qui redonnent cette configuration (adresse en cours comprise) au programme relancé par
    /// une mise à jour.
    pub fn to_args(&self) -> Vec<OsString> {
        vec![
            "--url".into(),
            self.base_url.clone().into(),
            "--interval-ms".into(),
            self.poll_interval.as_millis().to_string().into(),
            "--data-dir".into(),
            self.data_dir.clone().into(),
        ]
    }
}

/// Programme publié : ses données sont dans `data`, à côté de lui, d'où qu'il soit lancé (raccourci,
/// menu Démarrer…). Compilé depuis le dossier du projet, il garde le `data` de ce dossier.
fn data_beside_program() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("data"))
}

/// Ajoute `http://` et le `/` final si besoin : « localhost:8785 » devient « http://localhost:8785/ ».
pub fn normalize_url(input: &str) -> String {
    let mut url = input.trim().to_string();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        url = format!("http://{url}");
    }
    if !url.ends_with('/') {
        url.push('/');
    }
    url
}

/// Aide de la ligne de commande.
pub fn help() -> &'static str {
    tr!("\
Nucleares Pilot : tableau de bord et pilote automatique pour le jeu Nucleares.

Utilisation : nucleares-pilot [options]

Options :
  --dump              Interroge le jeu une fois, enregistre les réponses dans data/ et quitte
  --mesure            Mesure la liaison avec le jeu (temps de réponse, rafraîchissement des
                      valeurs) en lecture seule, écrit data/mesure_liaison.txt et quitte
  --url <ADRESSE>     Adresse du serveur web du jeu (défaut : http://localhost:8785/)
  --port <PORT>       Raccourci pour http://localhost:<PORT>/
  --interval-ms <MS>  Intervalle entre deux lectures à vitesse x1 (défaut : 100 ms, minimum 20 ms) ;
                      divisé par la vitesse du jeu en x2, x3 (jamais sous 40 ms)
  --data-dir <DOSSIER> Dossier des fichiers enregistrés (défaut : data, à côté du programme)
  --version           Écrit la version de ce programme et quitte
  --empreinte         Écrit l'empreinte du code dont vient ce programme et quitte
  --reprise <JSON>    Ajoutée par le pilote quand il se relance (mise à jour, plantage de la fenêtre)
  -h, --help          Affiche cette aide

La variable d'environnement NUCLEARES_URL peut aussi donner l'adresse du jeu.")
}
