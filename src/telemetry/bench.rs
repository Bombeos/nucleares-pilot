//! Mesure de la liaison avec le jeu (`nucleares-pilot --mesure`) : temps de réponse de
//! `WEBSERVER_BATCH_GET`, réutilisation des connexions, requêtes simultanées, rythme auquel le jeu
//! rafraîchit ses valeurs. Uniquement des lectures (GET) : aucune commande n'est envoyée.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::lang::{self, tr};
use super::client::{BATCH_GET, ClientError, GameClient};
use super::values::{Value, parse_batch};

/// Délai des requêtes pendant la mesure.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Résumé d'une série de durées.
#[derive(Debug, Clone, Copy)]
pub struct Spread {
    pub count: usize,
    pub min: f64,
    pub median: f64,
    pub p95: f64,
    pub max: f64,
    pub mean: f64,
}

impl Spread {
    /// Durées en millisecondes ; `None` si la série est vide.
    pub fn of_ms(samples: &[f64]) -> Option<Self> {
        if samples.is_empty() {
            return None;
        }
        let mut sorted = samples.to_vec();
        sorted.sort_by(f64::total_cmp);
        let at = |q: f64| sorted[((sorted.len() - 1) as f64 * q).round() as usize];
        Some(Self {
            count: sorted.len(),
            min: sorted[0],
            median: at(0.5),
            p95: at(0.95),
            max: sorted[sorted.len() - 1],
            mean: sorted.iter().sum::<f64>() / sorted.len() as f64,
        })
    }

    fn describe(&self) -> String {
        tr!(
            "médiane {} ms · moyenne {} ms · min {} · 95 % sous {} · max {} ({} mesures)",
            ms(self.median),
            ms(self.mean),
            ms(self.min),
            ms(self.p95),
            ms(self.max),
            self.count
        )
    }
}

fn ms(x: f64) -> String {
    if x < 10.0 { lang::decimal(&format!("{x:.1}")) } else { format!("{x:.0}") }
}

fn elapsed_ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// Ce que la mesure a trouvé d'utile pour régler la boucle de lecture.
#[derive(Debug, Clone, Default)]
pub struct Findings {
    /// Temps de réponse médian de BATCH_GET avec connexion gardée (ms).
    pub batch_median_ms: Option<f64>,
    /// Intervalle médian entre deux changements des valeurs du jeu (ms).
    pub refresh_median_ms: Option<f64>,
    /// Lectures par seconde obtenues en lisant sans pause.
    pub reads_per_s: Option<f64>,
    /// Vitesse du jeu lue pendant la mesure.
    pub sim_speeds: Vec<f64>,
}

/// Mesure complète ; renvoie le texte du rapport. `progress` reçoit une ligne par étape.
pub fn measure(base_url: &str, watch: Duration, progress: &mut dyn FnMut(&str)) -> Result<(String, Findings), ClientError> {
    let mut out = String::new();
    let mut findings = Findings::default();
    let _ = writeln!(out, "{}", tr!("Mesure de la liaison avec le jeu sur {base_url}"));
    let _ = writeln!(out, "{}\n", tr!("(lectures seulement, aucune commande envoyée)"));

    // 1. Résolution du nom et connexions TCP brutes.
    progress(tr!("Adresses du jeu…"));
    if let Ok(url) = reqwest::Url::parse(base_url)
        && let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default())
    {
        let host = host.trim_start_matches('[').trim_end_matches(']').to_string();
        let started = Instant::now();
        match (host.as_str(), port).to_socket_addrs() {
            Ok(addrs) => {
                let addrs: Vec<_> = addrs.collect();
                let _ = writeln!(out, "{}", tr!("Résolution de « {host} » : {} ms → {addrs}", ms(elapsed_ms(started)), addrs = format!("{addrs:?}")));
                for addr in addrs {
                    let started = Instant::now();
                    let result = TcpStream::connect_timeout(&addr, Duration::from_millis(1500));
                    let verdict = match result {
                        Ok(_) => tr!("accepte").to_string(),
                        Err(e) => tr!("refuse ({e})"),
                    };
                    let _ = writeln!(out, "{}", tr!("  connexion à {addr} : {verdict} en {} ms", ms(elapsed_ms(started)), addr = addr.to_string()));
                }
            }
            Err(e) => {
                let _ = writeln!(out, "{}", tr!("Résolution de « {host} » impossible : {e}"));
            }
        }
    }

    // 2. Client gardé ouvert : comme la boucle du pilote.
    progress(tr!("Lectures avec connexion gardée…"));
    let client = Arc::new(GameClient::new(base_url, TIMEOUT)?);
    let (body, first) = client.fetch_batch()?;
    let _ = client.fetch_batch()?;
    if let Ok((version, connection, size)) = client.probe(BATCH_GET) {
        let _ = writeln!(
            out, "\n{}", tr!("Réponse de {BATCH_GET} : {} variables, {size} octets, {version}, en-tête Connection : {}",
            first.values.len(),
            connection.as_deref().unwrap_or(tr!("absent (connexion gardée ouverte)"))));
    }
    let mut persistent = Vec::new();
    for _ in 0..40 {
        let started = Instant::now();
        client.batch_get()?;
        persistent.push(elapsed_ms(started));
    }
    let parse_started = Instant::now();
    for _ in 0..20 {
        let _ = parse_batch(&body);
    }
    let parse_ms = elapsed_ms(parse_started) / 20.0;
    if let Some(s) = Spread::of_ms(&persistent) {
        findings.batch_median_ms = Some(s.median);
        let _ = writeln!(out, "{}", tr!("BATCH_GET, connexion gardée : {}", s.describe()));
    }
    let _ = writeln!(out, "{}", tr!("  dont lecture du JSON par le pilote : {} ms", ms(parse_ms)));

    // 3. Nouvelle connexion à chaque fois (ce que coûte une connexion refermée par le jeu).
    progress(tr!("Lectures avec une nouvelle connexion à chaque fois…"));
    let mut fresh = Vec::new();
    for _ in 0..10 {
        let started = Instant::now();
        let one = GameClient::new(base_url, TIMEOUT)?;
        one.batch_get()?;
        fresh.push(elapsed_ms(started));
    }
    if let Some(s) = Spread::of_ms(&fresh) {
        let _ = writeln!(out, "{}", tr!("BATCH_GET, nouvelle connexion : {}", s.describe()));
    }

    // 4. Deux lectures en même temps : le jeu les sert-il en parallèle ?
    progress(tr!("Lectures simultanées…"));
    let started = Instant::now();
    let workers: Vec<_> = (0..2)
        .map(|_| {
            let client = Arc::clone(&client);
            thread::spawn(move || {
                (0..15)
                    .map(|_| {
                        let t = Instant::now();
                        client.batch_get().map(|_| elapsed_ms(t))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
        })
        .collect();
    let mut parallel = Vec::new();
    for worker in workers {
        parallel.extend(worker.join().map_err(|_| ClientError::Setup(tr!("thread de mesure").into()))??);
    }
    let parallel_wall = elapsed_ms(started);
    if let Some(s) = Spread::of_ms(&parallel) {
        let _ = writeln!(
            out, "{}", tr!("BATCH_GET, 2 lectures à la fois : {} ; 30 lectures en {} ms (seules, il faudrait ~{} ms)",
            s.describe(),
            ms(parallel_wall),
            ms(30.0 * findings.batch_median_ms.unwrap_or(0.0))));
    }

    // 5. Tableau des vannes (réponse volumineuse).
    progress(tr!("Tableau des vannes…"));
    let mut valves = Vec::new();
    let mut valve_bytes = 0;
    for _ in 0..3 {
        let started = Instant::now();
        match client.get_text("VALVE_PANEL_JSON", None) {
            Ok(body) => {
                valve_bytes = body.len();
                valves.push(elapsed_ms(started));
            }
            Err(e) => {
                let _ = writeln!(out, "VALVE_PANEL_JSON : {e}");
                break;
            }
        }
    }
    if let Some(s) = Spread::of_ms(&valves) {
        let _ = writeln!(out, "{}", tr!("VALVE_PANEL_JSON ({valve_bytes} octets) : {}", s.describe()));
    }

    // 6. Rythme de rafraîchissement des valeurs du jeu : lecture sans pause pendant `watch`.
    progress(&tr!("Observation du jeu pendant {} s…", watch.as_secs()));
    let mut reads = 0usize;
    let mut changes: Vec<f64> = Vec::new();
    let mut core_changes: Vec<f64> = Vec::new();
    let mut last_fingerprint: Option<Vec<u64>> = None;
    let mut last_change: Option<Instant> = None;
    let mut last_core: Option<(f64, Instant)> = None;
    let mut speeds = BTreeSet::new();
    let mut stamps = BTreeSet::new();
    let started = Instant::now();
    while started.elapsed() < watch {
        let response = client.batch_get()?;
        reads += 1;
        let values = &response.data.values;
        if let Some(Value::Number(s)) = values.get("GAME_SIM_SPEED") {
            speeds.insert(s.to_bits());
        }
        if let Some(Value::Number(t)) = values.get("TIME_STAMP") {
            stamps.insert(t.to_bits());
        }
        let fingerprint: Vec<u64> = values
            .values()
            .filter_map(|v| if let Value::Number(n) = v { Some(n.to_bits()) } else { None })
            .collect();
        if last_fingerprint.as_ref().is_some_and(|f| *f != fingerprint) {
            if let Some(t) = last_change {
                changes.push((response.at - t).as_secs_f64() * 1000.0);
            }
            last_change = Some(response.at);
        } else if last_change.is_none() {
            last_change = Some(response.at);
        }
        last_fingerprint = Some(fingerprint);
        if let Some(Value::Number(c)) = values.get("CORE_TEMP") {
            match last_core {
                Some((v, t)) if v != *c => {
                    core_changes.push((response.at - t).as_secs_f64() * 1000.0);
                    last_core = Some((*c, response.at));
                }
                None => last_core = Some((*c, response.at)),
                _ => {}
            }
        }
    }
    let seconds = started.elapsed().as_secs_f64();
    findings.reads_per_s = Some(reads as f64 / seconds);
    findings.sim_speeds = speeds.iter().map(|b| f64::from_bits(*b)).collect();
    let _ = writeln!(
        out, "\n{}", tr!("Observation : {reads} lectures en {} s, soit {} lectures par seconde en lisant sans pause",
        ms(seconds),
        ms(reads as f64 / seconds)));
    let _ = writeln!(out, "{}", tr!("Vitesse du jeu (GAME_SIM_SPEED) vue : {}", format!("{:?}", findings.sim_speeds)));
    let _ = writeln!(out, "{}", tr!("Minutes de jeu (TIME_STAMP) vues : {}", stamps.len()));
    match Spread::of_ms(&changes) {
        Some(s) => {
            findings.refresh_median_ms = Some(s.median);
            let _ = writeln!(out, "{}", tr!("Intervalle entre deux changements des valeurs du jeu : {}", s.describe()));
        }
        None => {
            let _ = writeln!(out, "{}", tr!("Aucune valeur n'a bougé pendant l'observation (jeu en pause ?)"));
        }
    }
    if let Some(s) = Spread::of_ms(&core_changes) {
        let _ = writeln!(out, "{}", tr!("Intervalle entre deux changements de CORE_TEMP : {}", s.describe()));
    }

    let _ = writeln!(out, "\n{}", conclusion(&findings));
    Ok((out, findings))
}

/// Phrase de conclusion pour régler la cadence de lecture.
fn conclusion(f: &Findings) -> String {
    match (f.batch_median_ms, f.refresh_median_ms) {
        (Some(batch), Some(refresh)) => tr!(
            "Conclusion : une lecture prend ~{} ms et le jeu change ses valeurs toutes les ~{} ms ; \
             lire plus souvent que toutes les {} ms n'apporte rien.",
            ms(batch),
            ms(refresh),
            ms(refresh.max(batch))
        ),
        (Some(batch), None) => tr!("Conclusion : une lecture prend ~{} ms (jeu en pause pendant l'observation).", ms(batch)),
        _ => tr!("Conclusion : pas assez de mesures.").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{Sim, server};
    use std::net::TcpListener;
    use std::sync::Mutex;

    #[test]
    fn statistiques() {
        let s = Spread::of_ms(&[5.0, 1.0, 3.0, 2.0, 4.0]).unwrap();
        assert_eq!((s.min, s.median, s.max, s.mean), (1.0, 3.0, 5.0, 3.0));
        assert!(Spread::of_ms(&[]).is_none());
    }

    #[test]
    fn mesure_le_faux_jeu() {
        let sim = Arc::new(Mutex::new(Sim::new()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        server::serve(&addr.to_string(), Arc::clone(&sim), false).unwrap();
        let (report, findings) = measure(&format!("http://{addr}/"), Duration::from_millis(300), &mut |_| {}).unwrap();
        assert!(report.contains("BATCH_GET, connexion gardée"), "{report}");
        assert!(findings.batch_median_ms.is_some());
        assert!(findings.reads_per_s.unwrap() > 1.0);
    }
}
