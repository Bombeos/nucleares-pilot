//! Textes à valeurs : le modèle (« GV {n} : niveau bas ({level:.0} %) ») vient du code ou d'un fichier de
//! langue, lu à l'exécution, d'où ce petit équivalent de `format!`.

use std::fmt::{self, Write};

use serde::{Serialize, Serializer};

/// Texte destiné à l'écran ([`Text::shown`], dans la langue choisie) et aux journaux ([`Text::french`]).
/// Il ne se lit pas comme un `&str` : il faut dire laquelle des deux versions on veut.
#[derive(Debug, Clone, Default)]
pub struct Text {
    french: String,
    /// `None` : le même qu'en français.
    shown: Option<String>,
}

impl Text {
    /// Texte à ne pas traduire : nombre, nom de variable, message du jeu.
    pub fn raw(text: impl Into<String>) -> Self {
        Self { french: text.into(), shown: None }
    }

    pub(super) fn translated(french: String, shown: String) -> Self {
        Self { french, shown: Some(shown) }
    }

    /// Pour l'écran.
    pub fn shown(&self) -> &str {
        self.shown.as_deref().unwrap_or(&self.french)
    }

    /// Pour les journaux, et pour reconnaître un texte.
    pub fn french(&self) -> &str {
        &self.french
    }

    pub fn is_empty(&self) -> bool {
        self.french.is_empty()
    }

    /// Le texte français contient `words`.
    pub fn contains(&self, words: &str) -> bool {
        self.french.contains(words)
    }

    /// Le texte français commence par `words`.
    pub fn starts_with(&self, words: &str) -> bool {
        self.french.starts_with(words)
    }

    /// Ajoute un texte à la suite.
    pub fn push(&mut self, other: Text) {
        if self.shown.is_some() || other.shown.is_some() {
            let shown = format!("{}{}", self.shown(), other.shown());
            self.shown = Some(shown);
        }
        self.french.push_str(&other.french);
    }
}

/// Collage de plusieurs textes, comme `join` pour des `String`.
pub trait Joined {
    fn joined(&self, separator: &str) -> Text;
}

impl Joined for [Text] {
    fn joined(&self, separator: &str) -> Text {
        let shown = if separator == " ; " { super::semicolon() } else { separator };
        let mut joined = Text::default();
        for (i, text) in self.iter().enumerate() {
            if i > 0 {
                joined.push(Text::translated(separator.to_string(), shown.to_string()));
            }
            joined.push(text.clone());
        }
        joined
    }
}

/// Deux textes sont les mêmes s'ils disent la même chose en français.
impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        self.french == other.french
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.french == other
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.french == *other
    }
}

/// Dans les messages des tests ; le programme, lui, choisit entre [`Text::shown`] et [`Text::french`].
#[cfg(test)]
impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.french)
    }
}

impl Serialize for Text {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.french)
    }
}

/// Mise en forme d'une valeur : ce que le pilote emploie de `format!` (`{:+.1}`, `{:02}`…).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Spec {
    plus: bool,
    zeros: bool,
    width: usize,
    decimals: Option<usize>,
}

impl Spec {
    /// `None` si l'écriture n'est pas connue.
    fn parse(spec: &str) -> Option<Self> {
        let mut parsed = Self::default();
        let mut rest = spec;
        if let Some(after) = rest.strip_prefix('+') {
            (parsed.plus, rest) = (true, after);
        }
        if let Some(after) = rest.strip_prefix('0') {
            (parsed.zeros, rest) = (true, after);
        }
        let (width, decimals) = rest.split_once('.').map_or((rest, None), |(w, d)| (w, Some(d)));
        if !width.is_empty() {
            parsed.width = width.parse().ok()?;
        }
        if let Some(decimals) = decimals {
            parsed.decimals = Some(decimals.parse().ok()?);
        }
        Some(parsed)
    }

    fn number(self, value: impl fmt::Display, out: &mut String) {
        let Self { plus, zeros, width, decimals } = self;
        let _ = match (plus, zeros, decimals) {
            (false, false, None) => write!(out, "{value:width$}"),
            (false, true, None) => write!(out, "{value:0width$}"),
            (true, false, None) => write!(out, "{value:+width$}"),
            (true, true, None) => write!(out, "{value:+0width$}"),
            (false, false, Some(d)) => write!(out, "{value:width$.d$}"),
            (false, true, Some(d)) => write!(out, "{value:0width$.d$}"),
            (true, false, Some(d)) => write!(out, "{value:+width$.d$}"),
            (true, true, Some(d)) => write!(out, "{value:+0width$.d$}"),
        };
    }
}

/// Valeur à placer dans un texte.
pub trait Arg {
    /// `shown` : pour l'écran, sinon en français. Seul [`Text`] fait la différence.
    fn write(&self, spec: Spec, shown: bool, out: &mut String);
}

macro_rules! numbers {
    ($($kind:ty),*) => {
        $(impl Arg for $kind {
            fn write(&self, spec: Spec, _shown: bool, out: &mut String) {
                spec.number(self, out);
            }
        })*
    };
}

numbers!(f32, f64, u8, u16, u32, u64, u128, usize, i32, i64);

/// Valeurs écrites telles quelles.
macro_rules! plain {
    ($($kind:ty),*) => {
        $(impl Arg for $kind {
            fn write(&self, _spec: Spec, _shown: bool, out: &mut String) {
                let _ = write!(out, "{self}");
            }
        })*
    };
}

plain!(
    str,
    String,
    char,
    std::path::Display<'_>,
    std::io::Error,
    std::process::ExitStatus,
    serde_json::Error,
    reqwest::Error,
    reqwest::StatusCode,
    crate::telemetry::client::ClientError,
    crate::update::release::Version
);

impl Arg for Text {
    fn write(&self, _spec: Spec, shown: bool, out: &mut String) {
        out.push_str(if shown { self.shown() } else { &self.french });
    }
}

impl<T: Arg + ?Sized> Arg for &T {
    fn write(&self, spec: Spec, shown: bool, out: &mut String) {
        (**self).write(spec, shown, out);
    }
}

/// Un morceau de modèle.
#[derive(Debug, PartialEq)]
pub(super) enum Piece<'a> {
    Words(&'a str),
    /// Accolade écrite `{{` ou `}}`.
    Brace(char),
    /// Nom, ou numéro, de la valeur et sa mise en forme.
    Place(String, &'a str),
}

/// Découpe un modèle. Une accolade isolée est rendue telle quelle.
pub(super) fn pieces(template: &str) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    let mut unnamed = 0;
    let mut rest = template;
    while let Some(at) = rest.find(['{', '}']) {
        if at > 0 {
            pieces.push(Piece::Words(&rest[..at]));
        }
        rest = &rest[at..];
        if rest.starts_with("{{") || rest.starts_with("}}") {
            pieces.push(Piece::Brace(if rest.starts_with('{') { '{' } else { '}' }));
            rest = &rest[2..];
            continue;
        }
        let Some(end) = rest.find('}').filter(|end| *end > 0) else {
            pieces.push(Piece::Words(&rest[..1]));
            rest = &rest[1..];
            continue;
        };
        let (name, spec) = rest[1..end].split_once(':').unwrap_or((&rest[1..end], ""));
        let name = if name.is_empty() {
            unnamed += 1;
            (unnamed - 1).to_string()
        } else {
            name.to_string()
        };
        pieces.push(Piece::Place(name, spec));
        rest = &rest[end + 1..];
    }
    if !rest.is_empty() {
        pieces.push(Piece::Words(rest));
    }
    pieces
}

/// Le modèle, ses places remplies par `values`. Une place inconnue reste visible telle quelle.
pub(super) fn render(template: &str, values: &[(&str, &dyn Arg)], shown: bool) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    for piece in pieces(template) {
        match piece {
            Piece::Words(words) => out.push_str(words),
            Piece::Brace(brace) => out.push(brace),
            Piece::Place(name, spec) => match (values.iter().find(|(n, _)| *n == name), Spec::parse(spec)) {
                (Some((_, value)), Some(spec)) => value.write(spec, shown, &mut out),
                _ => {
                    let _ = write!(out, "{{{name}}}");
                }
            },
        }
    }
    out
}

/// Vrai si la mise en forme d'une place est comprise.
#[cfg(test)]
pub(super) fn spec_is_known(spec: &str) -> bool {
    Spec::parse(spec).is_some()
}
