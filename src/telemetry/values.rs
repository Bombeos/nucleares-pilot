//! Valeurs renvoyées par le jeu et lecture de la réponse de `WEBSERVER_BATCH_GET`.

use crate::lang::tr;
use std::collections::BTreeMap;
use std::fmt;

use serde_json::Value as Json;

/// Une valeur de variable du jeu, typée autant que possible.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Number(f64),
    Bool(bool),
    Text(String),
    /// Variable présente mais sans valeur (`null` ou chaîne vide).
    Null,
    /// Objet ou tableau JSON, conservé sous forme de texte compact.
    Json(String),
}

impl Value {
    pub fn from_json(json: &Json) -> Self {
        match json {
            Json::Null => Value::Null,
            Json::Bool(b) => Value::Bool(*b),
            Json::Number(n) => n.as_f64().map_or_else(|| Value::Text(n.to_string()), Value::Number),
            Json::String(s) => Value::from_text(s),
            other => Value::Json(other.to_string()),
        }
    }

    /// Interprète un texte : nombre (avec point ou virgule décimale), booléen, vide, ou texte libre.
    pub fn from_text(text: &str) -> Self {
        let t = text.trim();
        if t.is_empty() || t.eq_ignore_ascii_case("null") {
            Value::Null
        } else if t.eq_ignore_ascii_case("true") {
            Value::Bool(true)
        } else if t.eq_ignore_ascii_case("false") {
            Value::Bool(false)
        } else if let Some(n) = parse_number(t) {
            Value::Number(n)
        } else {
            Value::Text(t.to_string())
        }
    }

    /// Nom court du type, affiché dans le tableau de bord.
    pub fn type_label(&self) -> &'static str {
        match self {
            Value::Number(_) => tr!("nombre"),
            Value::Bool(_) => tr!("booléen"),
            Value::Text(_) => tr!("texte"),
            Value::Null => tr!("vide"),
            Value::Json(_) => "json",
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Number(n) => f.write_str(&format_number(*n)),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Text(s) | Value::Json(s) => f.write_str(s),
            Value::Null => f.write_str("—"),
        }
    }
}

/// Lit un nombre. Accepte la virgule décimale des jeux en français (« 12,5 »),
/// mais refuse « nan », « inf » et les listes du type « 1,2,3 ».
fn parse_number(t: &str) -> Option<f64> {
    let first = t.chars().next()?;
    if !(first.is_ascii_digit() || matches!(first, '-' | '+' | '.')) {
        return None;
    }
    if let Ok(n) = t.parse::<f64>() {
        return n.is_finite().then_some(n);
    }
    if t.matches(',').count() == 1 && !t.contains('.') {
        return t.replace(',', ".").parse::<f64>().ok().filter(|n| n.is_finite());
    }
    None
}

/// Affiche un nombre lisiblement : entier sans décimales, sinon une précision adaptée à sa grandeur.
fn format_number(n: f64) -> String {
    let abs = n.abs();
    if n.fract() == 0.0 && abs < 1e15 {
        return format!("{n:.0}");
    }
    let text = if abs >= 1000.0 {
        format!("{n:.2}")
    } else if abs >= 1.0 {
        format!("{n:.3}")
    } else if abs >= 1e-3 {
        format!("{n:.5}")
    } else {
        return format!("{n:.3e}");
    };
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Contenu utile d'une réponse de `WEBSERVER_BATCH_GET`.
#[derive(Debug, Clone, Default)]
pub struct BatchData {
    /// Variables par nom (en majuscules), triées par ordre alphabétique.
    pub values: BTreeMap<String, Value>,
    /// Erreurs signalées par le jeu dans la réponse (clé `errors`), s'il y en a.
    pub errors: BTreeMap<String, String>,
}

/// Lit la réponse JSON de `WEBSERVER_BATCH_GET`.
///
/// Le jeu renvoie normalement `{"values": {...}, "errors": {...}}`. Par sécurité, un objet
/// plat `{"NOM": valeur, ...}` est aussi accepté.
pub fn parse_batch(body: &str) -> Result<BatchData, String> {
    let root: Json = serde_json::from_str(body.trim())
        .map_err(|e| tr!("JSON invalide ({e}) : « {} »", excerpt(body)))?;
    let object = root
        .as_object()
        .ok_or_else(|| tr!("objet JSON attendu, reçu « {} »", excerpt(body)))?;

    let (values, errors) = match object.get("values") {
        Some(Json::Object(values)) => (values, object.get("errors")),
        _ => (object, None),
    };

    let mut values: BTreeMap<String, Value> =
        values.iter().map(|(name, value)| (name.to_uppercase(), Value::from_json(value))).collect();
    // Une variable que le jeu n'a pas pu lire (ex. `"errors":{"500":["CHEM_TRUCK_IN_ZONE"]}`, valeur
    // « An error occurred… ») est retirée : les autres restent utilisables.
    if let Some(errors) = errors {
        for name in failed_variables(errors) {
            values.remove(&name);
        }
    }

    Ok(BatchData { values, errors: errors.map(collect_errors).unwrap_or_default() })
}

/// Noms des variables en erreur : clés de `errors` (`{"FOO":"not found"}`) et noms listés dans ses
/// tableaux (`{"500":["CHEM_TRUCK_IN_ZONE"]}`), en majuscules.
fn failed_variables(errors: &Json) -> Vec<String> {
    let mut names = Vec::new();
    let mut push_list = |list: &Json| {
        if let Json::Array(items) = list {
            names.extend(items.iter().filter_map(Json::as_str).map(str::to_uppercase));
        } else if let Json::String(name) = list {
            names.push(name.to_uppercase());
        }
    };
    match errors {
        Json::Object(map) => {
            for (key, value) in map {
                push_list(&Json::String(key.clone()));
                if value.is_array() {
                    push_list(value);
                }
            }
        }
        Json::Array(_) => push_list(errors),
        _ => {}
    }
    names
}

fn collect_errors(errors: &Json) -> BTreeMap<String, String> {
    let plain = |v: &Json| match v {
        Json::String(s) => s.clone(),
        // Liste de noms de variables : affichée « A, B » plutôt qu'en JSON.
        Json::Array(items) if items.iter().all(Json::is_string) => {
            items.iter().filter_map(Json::as_str).collect::<Vec<_>>().join(", ")
        }
        other => other.to_string(),
    };
    match errors {
        Json::Null => BTreeMap::new(),
        Json::Object(map) => map.iter().map(|(k, v)| (k.clone(), plain(v))).collect(),
        Json::Array(items) => items.iter().enumerate().map(|(i, v)| (i.to_string(), plain(v))).collect(),
        other => BTreeMap::from([("erreur".to_string(), plain(other))]),
    }
}

/// Début d'un texte, sur une ligne, pour les messages d'erreur.
pub fn excerpt(text: &str) -> String {
    const MAX: usize = 160;
    let flat: String = text.trim().chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if flat.chars().count() > MAX {
        format!("{}…", flat.chars().take(MAX).collect::<String>())
    } else {
        flat
    }
}

/// Groupe d'affichage d'une variable : le préfixe avant le premier `_` (CORE_TEMP → CORE).
pub fn group_of(name: &str) -> &str {
    name.split('_').next().filter(|p| !p.is_empty()).unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_la_forme_avec_values_et_errors() {
        let data = parse_batch(r#"{"values":{"CORE_TEMP":312.5,"RODS_POS_ACTUAL":"65,2","CORE_STATE":"ACTIVE"},"errors":{"FOO":"not found"}}"#).unwrap();
        assert_eq!(data.values["CORE_TEMP"], Value::Number(312.5));
        assert_eq!(data.values["RODS_POS_ACTUAL"], Value::Number(65.2));
        assert_eq!(data.values["CORE_STATE"], Value::Text("ACTIVE".into()));
        assert_eq!(data.errors["FOO"], "not found");
    }

    #[test]
    fn une_variable_en_erreur_n_empeche_pas_la_lecture() {
        // Réponse réelle du jeu (2026-12-18), servie avec un code HTTP 500.
        let body = r#"{"values":{"CORE_TEMP":250.9,"CHEM_TRUCK_IN_ZONE":"An error occurred. See game log for details.","RODS_STATUS":"","ROD_BANK_POS_1_ACTUAL":null},"errors":{"500":["CHEM_TRUCK_IN_ZONE"]}}"#;
        let data = parse_batch(body).unwrap();
        assert_eq!(data.values["CORE_TEMP"], Value::Number(250.9));
        assert!(!data.values.contains_key("CHEM_TRUCK_IN_ZONE"));
        assert_eq!(data.values["RODS_STATUS"], Value::Null);
        assert_eq!(data.values["ROD_BANK_POS_1_ACTUAL"], Value::Null);
        assert_eq!(data.errors["500"], "CHEM_TRUCK_IN_ZONE");
    }

    #[test]
    fn lit_un_objet_plat() {
        let data = parse_batch(r#"{"core_temp": "true", "X": null}"#).unwrap();
        assert_eq!(data.values["CORE_TEMP"], Value::Bool(true));
        assert_eq!(data.values["X"], Value::Null);
    }

    #[test]
    fn refuse_ce_qui_n_est_pas_un_objet() {
        assert!(parse_batch("NOT FOUND").is_err());
        assert!(parse_batch("[1,2]").is_err());
    }

    #[test]
    fn nombres() {
        assert_eq!(Value::from_text("nan"), Value::Text("nan".into()));
        assert_eq!(Value::from_text("1,2,3"), Value::Text("1,2,3".into()));
        assert_eq!(Value::from_text("-0,5"), Value::Number(-0.5));
        assert_eq!(format_number(12.0), "12");
        assert_eq!(format_number(12.5), "12.5");
        assert_eq!(format_number(0.000_012), "1.200e-5");
    }

    #[test]
    fn groupes() {
        assert_eq!(group_of("CORE_TEMP"), "CORE");
        assert_eq!(group_of("TIME"), "TIME");
        assert_eq!(group_of("_X"), "_X");
    }
}
