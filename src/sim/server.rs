//! Petit serveur HTTP du faux jeu : mêmes adresses et mêmes réponses que le serveur web de Nucleares.
//!
//! - `GET  /?variable=WEBSERVER_BATCH_GET`      → JSON `{"values": {...}, "errors": {}}`
//! - `GET  /?variable=WEBSERVER_LIST_VARIABLES` → texte `GET:...` / `POST:...`
//! - `GET  /?variable=VALVE_PANEL_JSON`         → JSON des vannes
//! - `GET  /?variable=MAINTENANCE_REPORT_HTML`  → rapport d'entretien (usure des composants)
//! - `GET  /?variable=RESISTOR_BANKS_JSON`      → JSON des bancs de résistances
//! - `GET  /?variable=NOM`                      → valeur en texte, ou `NOT FOUND`
//! - `POST /?variable=NOM&value=VALEUR`         → applique la commande, HTTP 200 ou 400

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use super::Sim;

/// Démarre l'écoute sur `addr` (ex. `127.0.0.1:8786`) ; un thread par connexion.
pub fn serve(addr: &str, sim: Arc<Mutex<Sim>>, log_commands: bool) -> io::Result<thread::JoinHandle<()>> {
    let listener = TcpListener::bind(addr)?;
    Ok(thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let sim = Arc::clone(&sim);
            thread::spawn(move || {
                let _ = handle(stream, &sim, log_commands);
            });
        }
    }))
}

fn handle(mut stream: TcpStream, sim: &Mutex<Sim>, log_commands: bool) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 2048];
    while !buffer.windows(4).any(|w| w == b"\r\n\r\n") && buffer.len() < 16 * 1024 {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..n]);
    }
    let request = String::from_utf8_lossy(&buffer);
    let mut first = request.lines().next().unwrap_or("").split_whitespace();
    let method = first.next().unwrap_or("");
    let target = first.next().unwrap_or("/");
    let query = target.split_once('?').map_or("", |(_, q)| q);
    let params = parse_query(query);
    let get = |key: &str| params.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    let variable = get("variable").unwrap_or("").to_ascii_uppercase();

    let (status, content_type, body) = {
        let mut sim = sim.lock().unwrap_or_else(|e| e.into_inner());
        match method {
            "GET" => match variable.as_str() {
                "WEBSERVER_BATCH_GET" => (200, "application/json", sim.batch_json()),
                "WEBSERVER_LIST_VARIABLES" => (200, "text/plain", sim.list_variables()),
                "VALVE_PANEL_JSON" => (200, "application/json", sim.valve_panel_json()),
                "MAINTENANCE_REPORT_HTML" => (200, "text/html", sim.maintenance_report()),
                "INVENTORY_HTML" => (200, "text/html", sim.inventory()),
                "RESISTOR_BANKS_JSON" => (200, "application/json", sim.resistor_banks_json()),
                name => match sim.values().get(name) {
                    Some(value) => (200, "text/plain", value.to_string()),
                    None => (404, "text/plain", "NOT FOUND".to_string()),
                },
            },
            "POST" => {
                let value = get("value").unwrap_or("");
                match sim.post(&variable, value) {
                    Ok(()) => {
                        if log_commands {
                            println!("[t = {:>7.1} s] commande reçue : {variable} = {value}", sim.time);
                        }
                        (200, "text/plain", "OK".to_string())
                    }
                    Err(error) => {
                        println!("[t = {:>7.1} s] commande REFUSÉE : {variable} = {value} ({error})", sim.time);
                        (400, "text/plain", error)
                    }
                }
            }
            _ => (405, "text/plain", "méthode non gérée".to_string()),
        }
    };
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Method Not Allowed",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

/// Découpe `a=1&b=x+y` en paires décodées (`+` et `%XX`).
fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(k), decode(v))
        })
        .collect()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = |c: u8| (c as char).to_digit(16);
                match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    (Some(hi), Some(lo)) => {
                        out.push((hi * 16 + lo) as u8);
                        i += 2;
                    }
                    _ => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodage() {
        assert_eq!(decode("65%2C5"), "65,5");
        assert_eq!(decode("a+b"), "a b");
        assert_eq!(decode("100%"), "100%");
        let p = parse_query("variable=RODS_ALL_POS_ORDERED&value=42.5");
        assert_eq!(p[1], ("value".to_string(), "42.5".to_string()));
    }

    #[test]
    fn dialogue_avec_le_vrai_client() {
        let sim = Arc::new(Mutex::new(Sim::new()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        serve(&addr.to_string(), Arc::clone(&sim), false).unwrap();
        let client = crate::telemetry::GameClient::new(&format!("http://{addr}/"), Duration::from_secs(2)).unwrap();
        let batch = client.batch_get().unwrap();
        assert!(batch.data.values.contains_key("CORE_TEMP"));
        client.post("RODS_ALL_POS_ORDERED", "42.5").unwrap();
        assert_eq!(sim.lock().unwrap().rods_ordered, 42.5);
        assert!(client.post("FUN_PUMP_JAM", "True").is_err());
        assert!(client.list_variables().unwrap().starts_with("GET:"));
    }
}
