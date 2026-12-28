//! Nouvelle version publiée sur GitHub : la trouver, la télécharger et la mettre en place.
//!
//! À chaque envoi de code sur GitHub, `.github/workflows/release.yml` compile le pilote et publie une
//! version : une étiquette `v0.1.12`, le setup pour les joueurs, et le programme seul sous le nom
//! [`ASSET`], pour les mises à jour. Le programme publié connaît son numéro ([`super::RELEASE`]) et le
//! compare à celui de la dernière version.
//!
//! Le fichier téléchargé ne remplace le programme en marche que si son empreinte SHA-256 est celle que
//! donne GitHub et s'il répond à `--version` par le bon numéro.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::blocking::Client;
use serde_json::Value as Json;
use sha2::{Digest, Sha256};

use crate::lang::tr;
use super::compile::{Built, file_name, files, probe};

/// Page de la dernière version, pour la télécharger à la main.
pub const LATEST_PAGE: &str = "https://github.com/Bombeos/nucleares-pilot/releases/latest";
/// La même, pour un programme. Une autre adresse peut être gravée à la compilation, pour les essais.
const LATEST_API: &str = match option_env!("NUCLEARES_RELEASE_API") {
    Some(url) => url,
    None => "https://api.github.com/repos/Bombeos/nucleares-pilot/releases/latest",
};
/// Nom du programme dans chaque version publiée. Pas « .exe » : sur la page de la version, un joueur ne
/// peut pas le prendre pour le setup.
const ASSET: &str = "update.bin";

/// Temps laissé à GitHub pour répondre, ou pour envoyer la suite du fichier.
const TIMEOUT: Duration = Duration::from_secs(30);
/// Un pilote pèse quelques dizaines de Mo : au-delà, ce n'en est pas un.
const MAX_SIZE: u64 = 300 * 1024 * 1024;
/// L'antivirus garde parfois un programme tout neuf ouvert quelques secondes : on réessaie.
const BUSY_RETRIES: u32 = 20;
const BUSY_WAIT: Duration = Duration::from_millis(250);

/// Fichier en cours de téléchargement, et programme en marche une fois mis de côté.
const INCOMING: &str = "-nouveau";
const PREVIOUS: &str = "-ancien";

/// Numéro de version : « 0.1.12 », ou « v0.1.12 » pour une étiquette GitHub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim().trim_start_matches('v').split('.').map(|part| part.parse().ok());
        let version = Self([parts.next()??, parts.next()??, parts.next()??]);
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

/// Une version publiée, avec de quoi la télécharger et la vérifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    url: String,
    size: u64,
    sha256: String,
}

impl Release {
    /// Lit la réponse de GitHub. `Ok(None)` : la version n'a pas (encore) de programme à télécharger.
    fn parse(json: &Json) -> Result<Option<Self>, String> {
        let tag = json["tag_name"].as_str().ok_or(tr!("la réponse de GitHub n'indique pas de version"))?;
        let version = Version::parse(tag).ok_or_else(|| tr!("numéro de version inattendu : « {tag} »"))?;
        let assets = json["assets"].as_array().map(Vec::as_slice).unwrap_or_default();
        let Some(asset) = assets.iter().find(|a| a["name"] == ASSET && a["state"] == "uploaded") else { return Ok(None) };
        let sha256 = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:"));
        let (Some(url), Some(size), Some(sha256)) = (asset["browser_download_url"].as_str(), asset["size"].as_u64(), sha256)
        else {
            return Err(tr!("GitHub ne donne pas l'adresse, la taille ou l'empreinte de la version {version}"));
        };
        Ok(Some(Self { version, url: url.into(), size, sha256: sha256.to_ascii_lowercase() }))
    }
}

/// Les versions publiées, et le programme à remplacer.
pub struct Channel {
    http: Client,
    api: String,
    current: Version,
    running: PathBuf,
}

impl Channel {
    /// `None` si ce programme n'est pas une version publiée.
    pub fn of_this_program() -> Option<Self> {
        let current = Version::parse(super::RELEASE?)?;
        Self::new(LATEST_API, current, std::env::current_exe().ok()?)
    }

    pub(super) fn new(api: &str, current: Version, running: PathBuf) -> Option<Self> {
        let http = Client::builder()
            .timeout(TIMEOUT)
            .user_agent(format!("nucleares-pilot/{current}"))
            // Redirections comprises : le programme ne voyage jamais en clair.
            .https_only(api.starts_with("https://"))
            .build()
            .ok()?;
        Some(Self { http, api: api.into(), current, running })
    }

    /// Version de ce programme.
    pub fn current(&self) -> Version {
        self.current
    }

    /// La dernière version publiée, si elle est plus récente que ce programme.
    pub fn newer(&self) -> Result<Option<Release>, String> {
        let response = self
            .http
            .get(&self.api)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .map_err(|e| network(&e))?;
        match response.status() {
            StatusCode::OK => {}
            // Rien n'est encore publié.
            StatusCode::NOT_FOUND => return Ok(None),
            status => return Err(tr!("GitHub a répondu {status}")),
        }
        let text = response.text().map_err(|e| network(&e))?;
        let json = serde_json::from_str(&text).map_err(|e| tr!("réponse de GitHub illisible ({e})"))?;
        Ok(Release::parse(&json)?.filter(|release| release.version > self.current))
    }

    /// Télécharge `release`, la vérifie et la met à la place du programme en marche, qui continue sous un
    /// autre nom. `progress` reçoit la part déjà téléchargée, en %.
    pub fn install(&mut self, release: &Release, progress: impl FnMut(u8)) -> Result<Built, String> {
        let place = Place::of(&self.running).ok_or(tr!("Le dossier du pilote est introuvable."))?;
        let incoming = place.file(INCOMING);
        let result = self
            .download(release, &incoming, progress)
            .and_then(|()| check_version(&incoming, release.version))
            .and_then(|()| {
                place.swap(&self.running, &incoming).map_err(|e| tr!("Impossible de remplacer le programme ({e})."))
            });
        match result {
            Ok(previous) => {
                self.running = previous.clone();
                Ok(Built { exe: place.file(""), previous })
            }
            Err(message) => {
                let _ = fs::remove_file(&incoming);
                Err(message)
            }
        }
    }

    fn download(&self, release: &Release, to: &Path, mut progress: impl FnMut(u8)) -> Result<(), String> {
        if release.size > MAX_SIZE {
            return Err(tr!("Le fichier publié est trop gros pour être le pilote ({} octets).", release.size));
        }
        let interrupted = |why: String| tr!("Téléchargement interrompu ({why}).");
        let mut response = self.http.get(&release.url).send().map_err(|e| interrupted(network(&e)))?;
        if !response.status().is_success() {
            return Err(interrupted(tr!("GitHub a répondu {}", response.status())));
        }
        let unwritable =
            |e: io::Error| tr!("Impossible d'écrire dans le dossier du pilote ({e}). Déplace-le par exemple dans tes Documents.");
        let mut file = File::create(to).map_err(unwritable)?;
        let mut hash = Sha256::new();
        let mut done = 0;
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let read = response.read(&mut buffer).map_err(|e| interrupted(e.to_string()))?;
            if read == 0 {
                break;
            }
            done += read as u64;
            if done > release.size {
                return Err(tr!("Le fichier reçu est plus gros que celui publié sur GitHub.").into());
            }
            hash.update(&buffer[..read]);
            file.write_all(&buffer[..read]).map_err(unwritable)?;
            progress((done * 100 / release.size.max(1)) as u8);
        }
        file.sync_all().map_err(unwritable)?;
        if done != release.size {
            return Err(interrupted(tr!("{done} octets reçus sur {}", release.size)));
        }
        let received: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        if received != release.sha256 {
            return Err(tr!("Le fichier reçu n'est pas celui publié sur GitHub (empreinte différente).").into());
        }
        Ok(())
    }

    /// Efface les restes des mises à jour précédentes, sauf l'ancien programme, gardé comme secours.
    /// Un fichier encore ouvert reste : il partira au lancement suivant.
    pub fn clean(&self) {
        let Some(place) = Place::of(&self.running) else { return };
        let (incoming, spares) = (place.file(INCOMING), format!("{}{PREVIOUS}-", place.stem));
        for path in files(&place.dir) {
            if path != self.running && (path == incoming || file_name(&path).starts_with(&spares)) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

/// Vérifie que le programme téléchargé s'exécute et qu'il est bien la version annoncée.
fn check_version(exe: &Path, wanted: Version) -> Result<(), String> {
    let answer = probe(exe, "--version")?;
    if Version::parse(&answer) == Some(wanted) {
        Ok(())
    } else {
        Err(tr!("Le programme téléchargé se dit en version « {answer} » au lieu de {wanted}."))
    }
}

/// Où le pilote est rangé, et sous quel nom le joueur le lance.
struct Place {
    dir: PathBuf,
    /// Nom sans « .exe » ni la marque d'un ancien programme (« pilote-ancien-2.exe » : « pilote »).
    stem: String,
}

impl Place {
    fn of(running: &Path) -> Option<Self> {
        let stem = running.file_stem()?.to_str()?;
        let stem = match stem.rsplit_once(PREVIOUS) {
            Some((name, rest)) if !name.is_empty() && (rest.is_empty() || is_rank(rest)) => name,
            _ => stem,
        };
        Some(Self { dir: running.parent()?.to_path_buf(), stem: stem.into() })
    }

    fn file(&self, mark: &str) -> PathBuf {
        self.dir.join(format!("{}{mark}{}", self.stem, std::env::consts::EXE_SUFFIX))
    }

    /// Met `incoming` sous le nom habituel. Windows interdit d'écrire dans un programme en marche mais
    /// permet de le renommer : `running` est mis de côté. Rend son nouveau chemin.
    fn swap(&self, running: &Path, incoming: &Path) -> io::Result<PathBuf> {
        let usual = self.file("");
        if running != usual {
            // L'ancien programme tourne déjà sous son nom de secours (la version d'avant n'a pas démarré).
            // Le renommage remplace le fichier du nom habituel.
            when_free(|| fs::rename(incoming, &usual))?;
            return Ok(running.to_path_buf());
        }
        let previous = (1..10)
            .map(|n| self.file(&if n == 1 { PREVIOUS.to_string() } else { format!("{PREVIOUS}-{n}") }))
            // Un ancien programme encore ouvert (mise à jour toute récente) garde son nom.
            .find(|path| fs::remove_file(path).is_ok() || !path.exists())
            .ok_or_else(|| io::Error::other(tr!("trop d'anciennes versions encore ouvertes")))?;
        when_free(|| fs::rename(running, &previous))?;
        if let Err(e) = when_free(|| fs::rename(incoming, &usual)) {
            let _ = when_free(|| fs::rename(&previous, &usual));
            return Err(e);
        }
        Ok(previous)
    }
}

/// « -2 », « -3 »…
fn is_rank(text: &str) -> bool {
    text.strip_prefix('-').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Recommence tant que le fichier est retenu par un autre programme, quelques secondes au plus.
fn when_free<T>(mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..BUSY_RETRIES {
        match attempt() {
            // Refus d'accès ou fichier ouvert ailleurs (codes Windows 5, 32 et 33).
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => thread::sleep(BUSY_WAIT),
            result => return result,
        }
    }
    attempt()
}

fn network(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        tr!("GitHub ne répond pas").into()
    } else if error.is_connect() {
        tr!("GitHub est injoignable").into()
    } else {
        tr!("erreur réseau : {error}")
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    const V1: Version = Version([0, 1, 1]);
    const V2: Version = Version([0, 1, 2]);

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pilote-version-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sha256(content: &[u8]) -> String {
        Sha256::digest(content).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    pub fn answer(tag: &str, url: &str, size: usize, sha256: &str) -> Json {
        serde_json::json!({
            "tag_name": tag,
            "assets": [
                { "name": "notes.txt", "state": "uploaded" },
                { "name": ASSET, "state": "uploaded", "size": size, "digest": format!("sha256:{sha256}"), "browser_download_url": url },
            ],
        })
    }

    /// Petit GitHub : répond à chaque requête par `reply(chemin)`, sur un port libre. Rend son adresse.
    pub fn serve(reply: impl Fn(&str, &str) -> (u16, Vec<u8>) + Send + 'static) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let address = base.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
                let path = lines.next().and_then(|line| line.split(' ').nth(1).map(String::from)).unwrap_or_default();
                while lines.next().is_some_and(|line| !line.is_empty()) {}
                drop(lines);
                let (status, body) = reply(&address, &path);
                let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = (&stream).write_all(head.as_bytes()).and_then(|()| (&stream).write_all(&body));
            }
        });
        base
    }

    #[test]
    fn les_versions_se_comparent_par_nombres() {
        assert_eq!(Version::parse("v0.1.12"), Version::parse("0.1.12\r\n"));
        assert!(Version::parse("0.1.12") > Version::parse("0.1.9"));
        assert!(Version::parse("0.2.0") > Version::parse("0.1.99"));
        assert_eq!(Version::parse("v0.1.12").unwrap().to_string(), "0.1.12");
        for text in ["", "v", "0.1", "0.1.2.3", "0.1.x", "0.1.-2", "compilé sur ce PC"] {
            assert_eq!(Version::parse(text), None, "{text}");
        }
    }

    #[test]
    fn seule_une_version_complete_est_proposee() {
        let full = answer("v0.1.2", "https://exemple/x.exe", 10, "AB");
        assert_eq!(Release::parse(&full).unwrap().unwrap().sha256, "ab");
        let mut uploading = full.clone();
        uploading["assets"][1]["state"] = "starter".into();
        assert_eq!(Release::parse(&uploading), Ok(None), "programme en cours d'envoi");
        let mut unsigned = full.clone();
        unsigned["assets"][1]["digest"] = Json::Null;
        assert!(Release::parse(&unsigned).is_err(), "pas d'empreinte : rien à vérifier");
        assert!(Release::parse(&serde_json::json!({ "message": "Not Found" })).is_err());
    }

    #[test]
    fn github_annonce_une_version_plus_recente() {
        let channel = |tag: &'static str, current| {
            let api = serve(move |_, _| (200, answer(tag, "x", 1, "00").to_string().into_bytes()));
            Channel::new(&api, current, PathBuf::from("pilote.exe")).unwrap()
        };
        assert_eq!(channel("v0.1.2", V1).newer().unwrap().unwrap().version, V2);
        assert_eq!(channel("v0.1.2", V2).newer(), Ok(None), "déjà à jour");
        assert_eq!(channel("v0.1.1", V2).newer(), Ok(None), "jamais de retour en arrière");
        let status = |code| Channel::new(&serve(move |_, _| (code, Vec::new())), V1, PathBuf::from("pilote.exe")).unwrap();
        assert_eq!(status(404).newer(), Ok(None), "rien de publié");
        assert!(status(403).newer().unwrap_err().contains("403"), "trop de demandes");
    }

    #[test]
    fn un_fichier_abime_ne_remplace_rien() {
        let dir = temp_dir("abime");
        let running = dir.join("pilote.exe");
        fs::write(&running, "ancien").unwrap();
        let content = b"nouveau programme".to_vec();
        let (size, good) = (content.len(), sha256(&content));
        let sent = content.clone();
        let base = serve(move |_, _| (200, sent.clone()));
        let mut channel = Channel::new(&base, V1, running.clone()).unwrap();
        let release = |size: usize, sha256: &str| Release { version: V2, url: base.clone(), size: size as u64, sha256: sha256.into() };
        for (bad, why) in [
            (release(size, &sha256(b"autre")), "empreinte différente"),
            (release(size - 1, &good), "plus gros"),
            (release(size + 1, &good), "interrompu"),
            // Le bon fichier, mais ce n'est pas un programme.
            (release(size, &good), "ne s'exécute pas"),
        ] {
            let error = channel.install(&bad, |_| {}).unwrap_err();
            assert!(error.contains(why), "{error}");
            assert_eq!(fs::read_to_string(&running).unwrap(), "ancien");
            assert_eq!(files(&dir).len(), 1, "le téléchargement est effacé");
        }
        let to = dir.join("recu.exe");
        let mut last = 0;
        channel.download(&release(size, &good), &to, |percent| last = percent).unwrap();
        assert_eq!((fs::read(&to).unwrap(), last), (content, 100));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn le_nouveau_programme_prend_le_nom_de_l_ancien() {
        let dir = temp_dir("place");
        let name = |stem: &str| dir.join(format!("{stem}{}", std::env::consts::EXE_SUFFIX));
        let (usual, incoming) = (name("mon pilote (1)"), name("mon pilote (1)-nouveau"));
        let read = |path: &Path| fs::read_to_string(path).unwrap();
        fs::write(&usual, "v1").unwrap();

        fs::write(&incoming, "v2").unwrap();
        let previous = Place::of(&usual).unwrap().swap(&usual, &incoming).unwrap();
        assert_eq!(previous, name("mon pilote (1)-ancien"));
        assert_eq!((read(&usual), read(&previous)), ("v2".into(), "v1".into()));

        // v2 n'a pas démarré : v1 tourne sous son nom de secours quand v3 arrive.
        fs::write(&incoming, "v3").unwrap();
        assert_eq!(Place::of(&previous).unwrap().swap(&previous, &incoming).unwrap(), previous);
        assert_eq!((read(&usual), read(&previous)), ("v3".into(), "v1".into()));

        // Au lancement suivant, il ne reste que le programme et son secours.
        fs::write(&incoming, "coupé en route").unwrap();
        fs::write(name("mon pilote (1)-ancien-2"), "v0").unwrap();
        fs::write(name("autre programme"), "x").unwrap();
        Channel::new("http://localhost", V1, usual.clone()).unwrap().clean();
        let mut left = files(&dir);
        left.sort();
        let mut kept = vec![name("autre programme"), usual, previous];
        kept.sort();
        assert_eq!(left, kept);
        let _ = fs::remove_dir_all(&dir);
    }
}
