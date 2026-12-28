//! Client HTTP du serveur web du jeu : lectures (GET) et commandes (POST).
//!
//! Un même client sert à toutes les requêtes et garde ses connexions ouvertes d'une requête à
//! l'autre (si le jeu l'accepte) : pas de nouvelle connexion ni de résolution de « localhost » à
//! chaque lecture. Toutes les méthodes prennent `&self` : le client peut être partagé entre le
//! thread de lecture, celui des commandes et celui des vannes (`Arc<GameClient>`).

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use reqwest::StatusCode;
use reqwest::blocking::Client;

use crate::lang::tr;
use super::values::{BatchData, excerpt, parse_batch};

/// Variable spéciale qui renvoie toutes les variables du jeu en une seule réponse JSON.
pub const BATCH_GET: &str = "WEBSERVER_BATCH_GET";
/// Variable spéciale qui renvoie la liste des variables lisibles (GET) et modifiables (POST).
pub const LIST_VARIABLES: &str = "WEBSERVER_LIST_VARIABLES";

#[derive(Debug, Clone)]
pub enum ClientError {
    /// Rien n'écoute à l'adresse indiquée (jeu fermé ou serveur web désactivé).
    Unreachable,
    /// Le jeu n'a pas répondu dans le délai imparti.
    Timeout,
    /// Le jeu a répondu avec un code HTTP d'erreur.
    HttpStatus(u16, String),
    /// La réponse n'a pas pu être lue.
    InvalidBody(String),
    /// Autre erreur réseau.
    Request(String),
    /// Le client HTTP n'a pas pu être créé.
    Setup(String),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            ClientError::Unreachable => {
                tr!("jeu injoignable : lance Nucleares et active le serveur web (tablette, onglet Status)").to_string()
            }
            ClientError::Timeout => tr!("le jeu ne répond pas (délai dépassé)").to_string(),
            ClientError::HttpStatus(code, body) => tr!("le jeu a répondu HTTP {code} : « {body} »"),
            ClientError::InvalidBody(msg) => tr!("réponse illisible : {msg}"),
            ClientError::Request(msg) => tr!("erreur réseau : {msg}"),
            ClientError::Setup(msg) => tr!("impossible de créer le client HTTP : {msg}"),
        };
        f.write_str(&text)
    }
}

impl std::error::Error for ClientError {}

fn map_error(error: reqwest::Error) -> ClientError {
    if error.is_timeout() {
        ClientError::Timeout
    } else if error.is_connect() {
        ClientError::Unreachable
    } else {
        ClientError::Request(error.to_string())
    }
}

/// Résultat d'une lecture groupée, avec le temps de réponse du jeu.
#[derive(Debug, Clone)]
pub struct BatchResponse {
    pub data: BatchData,
    pub latency: Duration,
    /// Milieu de la requête : meilleure estimation de l'instant où le jeu a relevé ses valeurs.
    pub at: Instant,
    /// Taille de la réponse (octets).
    pub bytes: usize,
}

pub struct GameClient {
    http: Client,
    base_url: String,
    /// Le jeu attend le joker `value=*` avec `WEBSERVER_BATCH_GET` (découvert à la première lecture vide).
    batch_wildcard: AtomicBool,
}

impl GameClient {
    pub fn new(base_url: &str, timeout: Duration) -> Result<Self, ClientError> {
        let mut builder = Client::builder()
            .timeout(timeout)
            .connect_timeout(timeout.min(Duration::from_secs(1)))
            .user_agent(concat!("nucleares-pilot/", env!("CARGO_PKG_VERSION")))
            // Le jeu est sur la même machine : jamais de proxy, et pas d'attente de Nagle.
            .no_proxy()
            .tcp_nodelay(true)
            // Connexions gardées ouvertes entre deux lectures (une par thread qui interroge le jeu).
            .pool_max_idle_per_host(4)
            .pool_idle_timeout(Duration::from_secs(30));
        if is_localhost(base_url) {
            // « localhost » résolu une fois pour toutes, IPv6 d'abord : le jeu n'écoute que sur ::1
            // (constaté le 2026-12-17), et l'en-tête Host doit rester « localhost ».
            builder = builder.resolve_to_addrs(
                "localhost",
                &[SocketAddr::from((Ipv6Addr::LOCALHOST, 0)), SocketAddr::from((Ipv4Addr::LOCALHOST, 0))],
            );
        }
        let http = builder.build().map_err(|e| ClientError::Setup(e.to_string()))?;
        Ok(Self { http, base_url: base_url.to_string(), batch_wildcard: AtomicBool::new(false) })
    }

    /// Le jeu tourne sur ce PC.
    pub fn is_local(&self) -> bool {
        ["localhost", "127.0.0.1", "[::1]"].iter().any(|host| {
            let rest = self.base_url.trim_start_matches("http://").strip_prefix(host);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// `GET ?variable=<variable>[&value=<value>]` : renvoie le corps de la réponse en texte.
    pub fn get_text(&self, variable: &str, value: Option<&str>) -> Result<String, ClientError> {
        let (status, body) = self.get_raw(variable, value)?;
        if !status.is_success() {
            return Err(ClientError::HttpStatus(status.as_u16(), excerpt(&body)));
        }
        Ok(body)
    }

    /// `GET` brut : code HTTP et corps, sans juger le code.
    fn get_raw(&self, variable: &str, value: Option<&str>) -> Result<(StatusCode, String), ClientError> {
        let mut request = self.http.get(&self.base_url).query(&[("variable", variable)]);
        if let Some(value) = value {
            request = request.query(&[("value", value)]);
        }
        let response = request.send().map_err(map_error)?;
        let status = response.status();
        let body = response.text().map_err(map_error)?;
        Ok((status, body))
    }

    /// Une lecture groupée. Le jeu répond HTTP 500 dès qu'UNE variable plante de son côté (constaté le
    /// 2026-12-18 : `"errors":{"500":["CHEM_TRUCK_IN_ZONE"]}`), mais le corps contient quand même
    /// toutes les autres valeurs : on les garde (la variable en erreur est retirée par `parse_batch`).
    /// Seule une réponse sans aucune valeur lisible reste une erreur.
    fn read_batch(&self, wildcard: bool) -> Result<(String, BatchData), ClientError> {
        let (status, body) = self.get_raw(BATCH_GET, wildcard.then_some("*"))?;
        batch_from_response(status, body)
    }

    /// `POST ?variable=<variable>&value=<value>` sans corps (commande d'un actionneur) ; succès = HTTP 200.
    pub fn post(&self, variable: &str, value: &str) -> Result<String, ClientError> {
        let response = self
            .http
            .post(&self.base_url)
            .query(&[("variable", variable), ("value", value)])
            // Corps vide mais explicite (Content-Length: 0) : sans lui, le jeu peut répondre 411.
            .body("")
            .send()
            .map_err(map_error)?;
        let status = response.status();
        let body = response.text().map_err(map_error)?;
        if !status.is_success() {
            return Err(ClientError::HttpStatus(status.as_u16(), excerpt(&body)));
        }
        Ok(body)
    }

    /// Lit toutes les variables d'un coup et renvoie aussi la réponse brute (pour l'enregistrer).
    pub fn fetch_batch(&self) -> Result<(String, BatchData), ClientError> {
        let wildcard = self.batch_wildcard.load(Ordering::Relaxed);
        let (body, data) = self.read_batch(wildcard)?;

        if data.values.is_empty() && !wildcard {
            // Si le jeu attend un filtre explicite, on réessaie une fois avec le joker « * ».
            if let Ok((retry_body, retry)) = self.read_batch(true)
                && !retry.values.is_empty()
            {
                self.batch_wildcard.store(true, Ordering::Relaxed);
                return Ok((retry_body, retry));
            }
        }
        Ok((body, data))
    }

    /// Lecture groupée utilisée par la boucle de télémétrie.
    pub fn batch_get(&self) -> Result<BatchResponse, ClientError> {
        let started = Instant::now();
        let (body, data) = self.fetch_batch()?;
        let latency = started.elapsed();
        Ok(BatchResponse { data, latency, at: started + latency / 2, bytes: body.len() })
    }

    /// Liste brute des variables du jeu, telle que renvoyée par `WEBSERVER_LIST_VARIABLES`.
    pub fn list_variables(&self) -> Result<String, ClientError> {
        self.get_text(LIST_VARIABLES, None)
    }

    /// Requête GET brute, pour la mesure de la liaison : version HTTP, en-tête `Connection`, taille.
    pub fn probe(&self, variable: &str) -> Result<(String, Option<String>, usize), ClientError> {
        let response = self.http.get(&self.base_url).query(&[("variable", variable)]).send().map_err(map_error)?;
        let version = format!("{:?}", response.version());
        let connection = response.headers().get("connection").and_then(|v| v.to_str().ok()).map(str::to_string);
        let body = response.bytes().map_err(map_error)?;
        Ok((version, connection, body.len()))
    }
}

/// Réponse de `WEBSERVER_BATCH_GET` → valeurs. Code d'erreur HTTP accepté si le corps contient des
/// valeurs ; sinon, l'erreur HTTP (ou le JSON illisible) est remontée telle quelle.
fn batch_from_response(status: StatusCode, body: String) -> Result<(String, BatchData), ClientError> {
    match parse_batch(&body) {
        Ok(data) if status.is_success() || !data.values.is_empty() => Ok((body, data)),
        Err(error) if status.is_success() => Err(ClientError::InvalidBody(error)),
        _ => Err(ClientError::HttpStatus(status.as_u16(), excerpt(&body))),
    }
}

/// Vrai si l'adresse désigne « localhost » (le seul nom que le jeu accepte dans l'en-tête Host).
fn is_localhost(base_url: &str) -> bool {
    reqwest::Url::parse(base_url).ok().and_then(|u| u.host_str().map(|h| h.eq_ignore_ascii_case("localhost"))).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_500_avec_des_valeurs_est_accepte() {
        let body = r#"{"values":{"CORE_TEMP":250.9,"CHEM_TRUCK_IN_ZONE":"An error occurred. See game log for details."},"errors":{"500":["CHEM_TRUCK_IN_ZONE"]}}"#;
        let (_, data) = batch_from_response(StatusCode::INTERNAL_SERVER_ERROR, body.to_string()).unwrap();
        assert_eq!(data.values.len(), 1);
        assert!(data.values.contains_key("CORE_TEMP"));
        assert_eq!(data.errors["500"], "CHEM_TRUCK_IN_ZONE");
    }

    #[test]
    fn un_500_sans_valeurs_reste_une_erreur() {
        for body in ["Internal Server Error", r#"{"values":{},"errors":{"500":["X"]}}"#] {
            let result = batch_from_response(StatusCode::INTERNAL_SERVER_ERROR, body.to_string());
            assert!(matches!(result, Err(ClientError::HttpStatus(500, _))), "{body}");
        }
        let result = batch_from_response(StatusCode::OK, "pas du json".to_string());
        assert!(matches!(result, Err(ClientError::InvalidBody(_))));
    }

    #[test]
    fn reconnait_localhost() {
        assert!(is_localhost("http://localhost:8785/"));
        assert!(is_localhost("http://LocalHost:8785/"));
        assert!(!is_localhost("http://127.0.0.1:8786/"));
        assert!(!is_localhost("pas une adresse"));
    }
}
