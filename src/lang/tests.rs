use std::collections::BTreeMap;
use std::path::Path;

use super::text::{Piece, pieces, spec_is_known};
use super::*;
use crate::control::{LoopState, Mode, Pilot, Settings, Subsystem};
use crate::sim::Sim;

/// Textes du code : chaque `tr!("…")` et `text!("…")` de `src/`, tel que Rust le lit, et où il est.
fn source_texts() -> BTreeMap<String, String> {
    fn visit(dir: &Path, found: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "lang") {
                    visit(&path, found);
                }
            } else if path.extension().is_some_and(|x| x == "rs") {
                let source = std::fs::read_to_string(&path).unwrap();
                for macro_name in ["tr!(", "text!("] {
                    for (at, _) in source.match_indices(macro_name) {
                        // « text!( » contient « t!( », pas « tr!( » : seul le caractère d'avant compte.
                        let glued = source[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_');
                        if let Some(literal) = source[at + macro_name.len()..].trim_start().strip_prefix('"').filter(|_| !glued) {
                            let line = source[..at].matches('\n').count() + 1;
                            found.entry(read_literal(literal)).or_insert_with(|| format!("{}:{line}", path.display()));
                        }
                    }
                }
            }
        }
    }
    let mut found = BTreeMap::new();
    visit(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
    assert!(found.len() > 1000, "{} textes trouvés", found.len());
    found
}

/// Une chaîne du code source, à partir du caractère qui suit son guillemet ouvrant.
fn read_literal(source: &str) -> String {
    let mut out = String::new();
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('\n' | '\r') => while chars.next_if(|c| c.is_whitespace()).is_some() {},
                Some(c) => out.push(c),
                None => break,
            },
            c => out.push(c),
        }
    }
    out
}

/// Places d'un texte à remplir (nom et mise en forme), triées.
fn places(text: &str) -> Vec<(String, &str)> {
    let mut places: Vec<_> = pieces(text)
        .into_iter()
        .filter_map(|piece| if let Piece::Place(name, spec) = piece { Some((name, spec)) } else { None })
        .collect();
    places.sort();
    places
}

/// Liste à recopier dans un message d'erreur.
fn list(texts: &[String]) -> String {
    texts.iter().take(40).fold(format!("{} :", texts.len()), |out, text| out + "\n  " + text)
}

#[test]
fn l_anglais_traduit_tous_les_textes_du_code() {
    let english = Lang::English.catalog();
    let missing: Vec<_> =
        source_texts().iter().filter(|(text, _)| !english.contains_key(*text)).map(|(text, at)| format!("{at} : {text:?}")).collect();
    assert!(missing.is_empty(), "textes sans traduction dans src/lang/en.json, {}", list(&missing));
}

#[test]
fn les_traductions_gardent_les_memes_places_que_le_francais() {
    let texts = source_texts();
    for lang in Lang::ALL {
        let mut wrong = Vec::new();
        for (french, translated) in lang.catalog() {
            if !texts.contains_key(french) {
                wrong.push(format!("n'est plus dans le code : {french:?}"));
            }
            if places(french) != places(translated) {
                wrong.push(format!("places différentes : {french:?} → {translated:?}"));
            }
            if let Some((_, spec)) = places(translated).into_iter().find(|(_, spec)| !spec_is_known(spec)) {
                wrong.push(format!("mise en forme inconnue « {spec} » : {translated:?}"));
            }
            if translated.trim().is_empty() || (french.ends_with(' ') && !translated.ends_with(' ')) {
                wrong.push(format!("vide, ou sans son espace à la fin : {french:?} → {translated:?}"));
            }
        }
        assert!(wrong.is_empty(), "src/lang/{}.json, {}", lang.code(), list(&wrong));
    }
}

#[test]
fn chaque_fichier_de_langue_se_lit() {
    for lang in Lang::ALL {
        let read = serde_json::from_str::<HashMap<String, String>>(lang.file());
        assert!(read.is_ok(), "src/lang/{}.json : {}", lang.code(), read.unwrap_err());
    }
    assert!(Lang::offered().any(|lang| lang == Lang::English) && Lang::offered().any(|lang| lang == Lang::French));
}

#[test]
fn anglais_par_defaut_et_code_inconnu_sans_perdre_les_reglages() {
    assert_eq!(Settings::default().language, Lang::English);
    // Réglages d'avant les langues, puis d'une version plus récente qui en connaît une autre.
    let old: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(old.language, Lang::English);
    let mut saved = serde_json::to_value(Settings { language: Lang::Ukrainian, ..Settings::default() }).unwrap();
    assert_eq!(saved["language"], "uk");
    assert_eq!(serde_json::from_value::<Settings>(saved.clone()).unwrap().language, Lang::Ukrainian);
    saved["language"] = "xx".into();
    saved["rods"]["target_temp"] = 333.0.into();
    let newer: Settings = serde_json::from_value(saved).unwrap();
    assert_eq!((newer.language, newer.rods.target_temp), (Lang::English, 333.0));
}

#[test]
fn l_ecran_dans_la_langue_choisie_et_les_journaux_en_francais() {
    let values = |t: f64| (text!("cœur à {t:.0} °C, près de l'alarme ({alarm:.0} °C)", alarm = 390.0), tr!("{n:.0} MW installés", n = 1200.5));
    set(Lang::English);
    let (text, title) = values(388.2);
    assert_eq!(text.shown(), "core at 388 °C, close to the alarm (390 °C)");
    assert_eq!(text.french(), "cœur à 388 °C, près de l'alarme (390 °C)");
    assert_eq!(title, tr!("{n:.0} MW installés", n = 1200.5));
    set(Lang::French);
    assert_eq!(values(388.2).0.shown(), "cœur à 388 °C, près de l'alarme (390 °C)");
}

#[test]
fn une_traduction_peut_changer_l_ordre_des_valeurs() {
    let values: [(&str, &dyn Arg); 2] = [("0", &"a"), ("1", &2.5_f64)];
    assert_eq!(render("{1:.1} / {0}", &values, false), "2.5 / a");
    assert_eq!(places("{1:.1} / {0}"), places("{} / {:.1}"));
}

/// Ce que le pilote dit pendant une partie, écran en anglais : aucun texte ne doit rester en français
/// (texte oublié hors des macros `tr!` et `text!`).
#[test]
fn rien_ne_reste_en_francais_quand_l_ecran_est_en_anglais() {
    set(Lang::English);
    let french = |text: &str| text.contains(|c| "àâçéèêëîïôûùœÀÉÈÊ«»".contains(c)) || text.contains(" ; ") || text.contains(" : ");
    let mut left = std::collections::BTreeSet::new();
    let mut check = |text: &Text| {
        if french(text.shown()) {
            left.insert(text.shown().to_string());
        }
    };
    for (mut sim, seconds) in [(Sim::new(), 1500.0), (Sim::cold_shutdown(), 2500.0), (Sim::cold_unprepared(), 600.0)] {
        let mut settings = Settings::default();
        settings.rods.target_temp = 310.0;
        Subsystem::ALL.into_iter().for_each(|sub| settings.modes.set(sub, Mode::Auto));
        let mut pilot = Pilot::new();
        let steps = (seconds / 0.5) as usize;
        for step in 0..steps {
            pilot.set_valves(sim.panel());
            for command in pilot.step(&sim.values(), &settings, 0.5) {
                let _ = sim.post(&command.variable, &command.value.format(&settings.commands));
            }
            sim.step(0.5);
            if step % 20 != 0 {
                continue;
            }
            let report = pilot.report();
            report.alerts.iter().for_each(|alert| check(&alert.message));
            for sub in &report.subsystems {
                if let LoopState::Waiting(why) | LoopState::Forced(why) | LoopState::Held(why) = &sub.state {
                    check(why);
                }
                sub.lines.iter().for_each(|(label, value)| {
                    check(label);
                    check(value);
                });
            }
        }
    }
    let left: Vec<_> = left.into_iter().collect();
    assert!(left.is_empty(), "encore en français, {}", list(&left));
}
