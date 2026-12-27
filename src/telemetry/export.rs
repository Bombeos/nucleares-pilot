//! Enregistrement des réponses brutes du jeu dans `data/`, pour cartographier les variables (étape 2).
//!
//! Uniquement des lectures (GET) : rien n'est envoyé au jeu.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value as Json;

use crate::lang::tr;
use super::client::{BATCH_GET, GameClient, LIST_VARIABLES};
use super::values::BatchData;

/// Autres variables spéciales de lecture, enregistrées si le jeu les connaît.
const EXTRA_ENDPOINTS: &[&str] = &[
    "WEBSERVER_LIST_VARIABLES_JSON",
    "VALVE_PANEL_JSON",
    "RESISTOR_BANKS_JSON",
    "INSTALLED_LOOPS_JSON",
    "WEATHER_FORECAST_JSON",
];

/// Ce qui a été enregistré.
#[derive(Debug)]
pub struct ExportReport {
    pub dir: PathBuf,
    /// Nombre de variables par section de la liste (GET, POST…).
    pub sections: BTreeMap<String, usize>,
    /// Variables lues par `WEBSERVER_BATCH_GET` au moment de l'export.
    pub batch: BatchData,
    pub extras_saved: Vec<String>,
    pub extras_missing: Vec<String>,
}

impl ExportReport {
    /// Résumé d'une ligne, pour l'interface.
    pub fn summary(&self) -> String {
        let sections = self
            .sections
            .iter()
            .map(|(name, count)| format!("{count} {name}"))
            .collect::<Vec<_>>()
            .join(", ");
        tr!(
            "Enregistré dans {} : liste ({}), {} valeurs lues, {} fichier(s) annexes",
            self.dir.display(),
            if sections.is_empty() { tr!("format non reconnu, voir variables_list.txt").to_string() } else { sections },
            self.batch.values.len(),
            self.extras_saved.len()
        )
    }
}

#[derive(Serialize)]
struct CatalogFile<'a> {
    source: &'a str,
    note: &'a str,
    sections: &'a BTreeMap<String, Vec<String>>,
}

/// Interroge le jeu et écrit dans `dir` :
/// - `variables_list.txt` : réponse brute de `WEBSERVER_LIST_VARIABLES` ;
/// - `variables.json` : la même liste, découpée par section (GET / POST) ;
/// - `batch_snapshot.json` : réponse de `WEBSERVER_BATCH_GET` (mise en forme) ;
/// - `extra/*` : autres variables spéciales de lecture, si le jeu les connaît.
pub fn export_all(client: &GameClient, dir: &Path) -> Result<ExportReport, String> {
    let io_error = |path: &Path, e: std::io::Error| tr!("écriture de {} impossible : {e}", path.display());
    fs::create_dir_all(dir).map_err(|e| io_error(dir, e))?;
    let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());

    let list_raw = client.list_variables().map_err(|e| tr!("{LIST_VARIABLES} : {e}"))?;
    let path = dir.join("variables_list.txt");
    fs::write(&path, &list_raw).map_err(|e| io_error(&path, e))?;

    let catalog = parse_variable_list(&list_raw);
    let catalog_json = serde_json::to_string_pretty(&CatalogFile {
        source: LIST_VARIABLES,
        note: tr!("Découpage automatique de variables_list.txt (GET = lecture, POST = commande)."),
        sections: &catalog,
    })
    .map_err(|e| e.to_string())?;
    let path = dir.join("variables.json");
    fs::write(&path, catalog_json).map_err(|e| io_error(&path, e))?;

    let (batch_raw, batch) = client.fetch_batch().map_err(|e| tr!("{BATCH_GET} : {e}"))?;
    let path = dir.join("batch_snapshot.json");
    fs::write(&path, pretty_json(&batch_raw)).map_err(|e| io_error(&path, e))?;

    let extra_dir = dir.join("extra");
    let mut extras_saved = Vec::new();
    let mut extras_missing = Vec::new();
    for name in EXTRA_ENDPOINTS {
        match client.get_text(name, None) {
            Ok(body) if !body.trim().is_empty() && !body.trim().eq_ignore_ascii_case("NOT FOUND") => {
                fs::create_dir_all(&extra_dir).map_err(|e| io_error(&extra_dir, e))?;
                let is_json = serde_json::from_str::<Json>(&body).is_ok();
                let path = extra_dir.join(format!("{name}.{}", if is_json { "json" } else { "txt" }));
                fs::write(&path, pretty_json(&body)).map_err(|e| io_error(&path, e))?;
                extras_saved.push((*name).to_string());
            }
            _ => extras_missing.push((*name).to_string()),
        }
    }

    Ok(ExportReport {
        dir,
        sections: catalog.iter().map(|(k, v)| (k.clone(), v.len())).collect(),
        batch,
        extras_saved,
        extras_missing,
    })
}

/// Remet en forme un JSON valide ; renvoie le texte tel quel sinon.
fn pretty_json(raw: &str) -> String {
    serde_json::from_str::<Json>(raw)
        .ok()
        .and_then(|json| serde_json::to_string_pretty(&json).ok())
        .unwrap_or_else(|| raw.to_string())
}

/// Découpe la réponse de `WEBSERVER_LIST_VARIABLES` en sections.
///
/// Format attendu : des lignes `GET: A,B,C` et `POST: D,E`. Un JSON (objet de listes ou liste)
/// est aussi accepté. Les noms trouvés hors section vont dans `AUTRES`.
pub fn parse_variable_list(raw: &str) -> BTreeMap<String, Vec<String>> {
    let mut sections: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut push = |section: &str, name: &str| {
        let list = sections.entry(section.to_string()).or_default();
        if !list.iter().any(|n| n == name) {
            list.push(name.to_string());
        }
    };

    if let Ok(json) = serde_json::from_str::<Json>(raw.trim()) {
        match &json {
            Json::Object(map) => {
                for (section, items) in map {
                    if let Json::Array(items) = items {
                        for name in items.iter().filter_map(Json::as_str) {
                            push(&section.to_uppercase(), name);
                        }
                    }
                }
            }
            Json::Array(items) => {
                for name in items.iter().filter_map(Json::as_str) {
                    push("AUTRES", name);
                }
            }
            _ => {}
        }
        return sections;
    }

    let text = raw.replace("<br>", "\n").replace("<br/>", "\n").replace("<br />", "\n");
    let mut section = String::from("AUTRES");
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let names = match line.split_once(':') {
            Some((head, rest)) if is_section_name(head) => {
                section = head.trim().to_uppercase();
                rest
            }
            _ => line,
        };
        for name in names.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            push(&section, name);
        }
    }
    sections
}

fn is_section_name(head: &str) -> bool {
    let head = head.trim();
    !head.is_empty() && head.len() <= 16 && head.chars().all(|c| c.is_ascii_alphabetic() || c == ' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoupe_get_et_post() {
        let parsed = parse_variable_list("GET: CORE_TEMP, RODS_POS_ACTUAL\nPOST:RODS_ALL_POS_ORDERED\n\n");
        assert_eq!(parsed["GET"], vec!["CORE_TEMP", "RODS_POS_ACTUAL"]);
        assert_eq!(parsed["POST"], vec!["RODS_ALL_POS_ORDERED"]);
    }

    #[test]
    fn noms_sur_plusieurs_lignes() {
        let parsed = parse_variable_list("GET:\nA\nB,C\nPOST:\nD");
        assert_eq!(parsed["GET"], vec!["A", "B", "C"]);
        assert_eq!(parsed["POST"], vec!["D"]);
    }

    #[test]
    fn json() {
        let parsed = parse_variable_list(r#"{"get":["A","B"],"post":["C"]}"#);
        assert_eq!(parsed["GET"], vec!["A", "B"]);
        assert_eq!(parsed["POST"], vec!["C"]);
    }
}
