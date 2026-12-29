//! Langues du pilote.
//!
//! Les textes s'écrivent en français dans le code, à l'endroit où ils servent, avec deux macros qui
//! s'emploient comme `format!` :
//!
//! - [`tr!`] : texte de l'écran, rendu dans la langue choisie ;
//! - [`text!`] : [`Text`], pour ce qui va à la fois à l'écran et dans les journaux (cartes, alertes).
//!   Les journaux restent en français quelle que soit la langue du joueur : un journal reçu d'un autre
//!   pays se lit et s'analyse comme les autres.
//!
//! Chaque langue a son fichier `src/lang/<code>.json`, « texte français » : « traduction ». Les valeurs
//! (`{niveau:.0}`) s'y écrivent comme en français, dans l'ordre qu'on veut ; une place sans nom (`{}`)
//! peut porter son numéro (`{0}`, `{1:.0}`). Un texte absent d'une langue s'affiche en anglais, et
//! l'anglais est toujours complet (vérifié par les tests, avec la liste de ce qui manque).
//!
//! Ajouter une langue : un fichier `.json`, une ligne dans [`Lang`] et dans [`Lang::ALL`], et la police
//! qui l'écrit dans `ui/theme.rs` si ce n'est pas l'alphabet latin.

mod text;

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

pub use lang_macros::{text, tr};
pub use text::{Arg, Joined, Text};
use text::render;

/// Langue de l'écran. Enregistrée sous son code ; un code inconnu (réglages d'une version plus
/// récente) donne l'anglais, sans perdre les autres réglages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(into = "String", from = "String")]
pub enum Lang {
    #[default]
    English,
    French,
    German,
    Spanish,
    Portuguese,
    Italian,
    Dutch,
    Polish,
    Czech,
    Turkish,
    Russian,
    Ukrainian,
    Chinese,
    Japanese,
    Korean,
}

impl Lang {
    /// Dans l'ordre du menu des réglages.
    pub const ALL: [Lang; 15] = [
        Lang::English,
        Lang::French,
        Lang::German,
        Lang::Spanish,
        Lang::Portuguese,
        Lang::Italian,
        Lang::Dutch,
        Lang::Polish,
        Lang::Czech,
        Lang::Turkish,
        Lang::Russian,
        Lang::Ukrainian,
        Lang::Chinese,
        Lang::Japanese,
        Lang::Korean,
    ];

    /// Code de la langue, qui est aussi le nom de son fichier.
    pub fn code(self) -> &'static str {
        match self {
            Lang::English => "en",
            Lang::French => "fr",
            Lang::German => "de",
            Lang::Spanish => "es",
            Lang::Portuguese => "pt-BR",
            Lang::Italian => "it",
            Lang::Dutch => "nl",
            Lang::Polish => "pl",
            Lang::Czech => "cs",
            Lang::Turkish => "tr",
            Lang::Russian => "ru",
            Lang::Ukrainian => "uk",
            Lang::Chinese => "zh-Hans",
            Lang::Japanese => "ja",
            Lang::Korean => "ko",
        }
    }

    /// Nom de la langue, écrit dans cette langue.
    pub fn name(self) -> &'static str {
        match self {
            Lang::English => "English",
            Lang::French => "Français",
            Lang::German => "Deutsch",
            Lang::Spanish => "Español",
            Lang::Portuguese => "Português (Brasil)",
            Lang::Italian => "Italiano",
            Lang::Dutch => "Nederlands",
            Lang::Polish => "Polski",
            Lang::Czech => "Čeština",
            Lang::Turkish => "Türkçe",
            Lang::Russian => "Русский",
            Lang::Ukrainian => "Українська",
            Lang::Chinese => "简体中文",
            Lang::Japanese => "日本語",
            Lang::Korean => "한국어",
        }
    }

    /// Son nom en anglais, pour qui ne la lit pas.
    pub fn english_name(self) -> &'static str {
        match self {
            Lang::English => "English",
            Lang::French => "French",
            Lang::German => "German",
            Lang::Spanish => "Spanish",
            Lang::Portuguese => "Portuguese (Brazil)",
            Lang::Italian => "Italian",
            Lang::Dutch => "Dutch",
            Lang::Polish => "Polish",
            Lang::Czech => "Czech",
            Lang::Turkish => "Turkish",
            Lang::Russian => "Russian",
            Lang::Ukrainian => "Ukrainian",
            Lang::Chinese => "Chinese (Simplified)",
            Lang::Japanese => "Japanese",
            Lang::Korean => "Korean",
        }
    }

    /// Traductions, au format JSON ; aucune pour le français, langue du code.
    fn file(self) -> &'static str {
        match self {
            Lang::English => include_str!("en.json"),
            Lang::French => "{}",
            Lang::German => include_str!("de.json"),
            Lang::Spanish => include_str!("es.json"),
            Lang::Portuguese => include_str!("pt-BR.json"),
            Lang::Italian => include_str!("it.json"),
            Lang::Dutch => include_str!("nl.json"),
            Lang::Polish => include_str!("pl.json"),
            Lang::Czech => include_str!("cs.json"),
            Lang::Turkish => include_str!("tr.json"),
            Lang::Russian => include_str!("ru.json"),
            Lang::Ukrainian => include_str!("uk.json"),
            Lang::Chinese => include_str!("zh-Hans.json"),
            Lang::Japanese => include_str!("ja.json"),
            Lang::Korean => include_str!("ko.json"),
        }
    }

    /// Traductions, lues une seule fois, à la première utilisation de la langue.
    fn catalog(self) -> &'static HashMap<String, String> {
        static CATALOGS: [OnceLock<HashMap<String, String>>; Lang::ALL.len()] = [const { OnceLock::new() }; Lang::ALL.len()];
        CATALOGS[self as usize].get_or_init(|| serde_json::from_str(self.file()).unwrap_or_default())
    }

    /// Langues à proposer : une langue ajoutée mais pas encore traduite attend sa traduction.
    pub fn offered() -> impl Iterator<Item = Lang> {
        Lang::ALL.into_iter().filter(|lang| *lang == Lang::French || !lang.catalog().is_empty())
    }

    /// Le texte français du code dans cette langue, à défaut en anglais.
    fn translate(self, french: &'static str) -> &'static str {
        if self == Lang::French {
            return french;
        }
        self.catalog().get(french).or_else(|| Lang::English.catalog().get(french)).map_or(french, String::as_str)
    }

    /// Séparateur décimal.
    pub fn decimal(self) -> char {
        match self {
            Lang::English | Lang::Chinese | Lang::Japanese | Lang::Korean => '.',
            _ => ',',
        }
    }

    /// Texte en capitales. En turc, « i » donne « İ » et « ı » donne « I ».
    pub fn uppercase(self, text: &str) -> String {
        if self == Lang::Turkish { text.replace('i', "İ").to_uppercase() } else { text.to_uppercase() }
    }
}

impl From<Lang> for String {
    fn from(lang: Lang) -> Self {
        lang.code().into()
    }
}

impl From<String> for Lang {
    fn from(code: String) -> Self {
        Lang::ALL.into_iter().find(|lang| lang.code() == code).unwrap_or_default()
    }
}

/// Langue en cours, par son rang dans l'énumération. Français, donc rien à traduire, tant que
/// [`set`] n'a pas été appelée.
static CURRENT: AtomicU8 = AtomicU8::new(Lang::French as u8);

#[cfg(test)]
thread_local! {
    /// Les tests tournent en même temps : chacun choisit sa langue sans gêner les autres.
    static IN_TEST: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) };
}

/// Choisit la langue de l'écran, pour tout le programme.
pub fn set(lang: Lang) {
    #[cfg(test)]
    IN_TEST.set(Some(lang));
    #[cfg(not(test))]
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

/// Langue de l'écran.
pub fn current() -> Lang {
    #[cfg(test)]
    if let Some(lang) = IN_TEST.get() {
        return lang;
    }
    let rank = CURRENT.load(Ordering::Relaxed);
    Lang::ALL.into_iter().find(|lang| *lang as u8 == rank).unwrap_or_default()
}

/// Nombre affiché avec le séparateur décimal de la langue : « 0,4 » ou « 0.4 ».
pub fn decimal(number: &str) -> String {
    number.replace('.', current().decimal().encode_utf8(&mut [0; 4]))
}

/// Le même texte, avec une majuscule au début : une alerte (« Pompe à vide : prévois… ») sert aussi de phrase.
pub fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |first| current().uppercase(first.encode_utf8(&mut [0; 4])) + chars.as_str())
}

/// Séparateur de deux phrases mises bout à bout : l'espace avant « ; » est propre au français.
pub fn semicolon() -> &'static str {
    if current() == Lang::French { " ; " } else { "; " }
}

/// Derrière [`tr!`] sans valeur.
#[doc(hidden)]
pub fn t(french: &'static str) -> &'static str {
    current().translate(french)
}

/// Derrière [`tr!`] avec des valeurs.
#[doc(hidden)]
pub fn tr(french: &'static str, values: &[(&str, &dyn Arg)]) -> String {
    render(t(french), values, true)
}

/// Derrière [`text!`] sans valeur.
#[doc(hidden)]
pub fn literal(french: &'static str) -> Text {
    text(french, &[])
}

/// Derrière [`text!`] avec des valeurs.
#[doc(hidden)]
pub fn text(french: &'static str, values: &[(&str, &dyn Arg)]) -> Text {
    let lang = current();
    let french_text = render(french, values, false);
    if lang == Lang::French { Text::raw(french_text) } else { Text::translated(french_text, render(lang.translate(french), values, true)) }
}

#[cfg(test)]
mod tests;
