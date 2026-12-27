//! Thème du tableau de bord : noir profond, texte ivoire, champagne pour ce qui se choisit ou se vise.
//!
//! Le champagne ne dit jamais un état : vert, orange, rouge et bleu sont réservés aux états de la
//! centrale et du pilote, pour qu'une alerte saute aux yeux sur un écran calme.

use std::path::PathBuf;
use std::sync::Arc;

use crate::lang::{self, Lang};
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, RichText, Stroke, TextStyle};

pub const GREEN: Color32 = Color32::from_rgb(98, 201, 151);
pub const AMBER: Color32 = Color32::from_rgb(245, 158, 66);
pub const RED: Color32 = Color32::from_rgb(244, 98, 92);
pub const BLUE: Color32 = Color32::from_rgb(122, 176, 232);
/// Accent : sélection, consignes, courbe de production.
pub const GOLD: Color32 = Color32::from_rgb(218, 193, 146);
/// Accent assombri : bordures et repères discrets.
pub const GOLD_DIM: Color32 = Color32::from_rgb(120, 104, 76);
/// Fond d'un élément choisi.
pub const GOLD_FILL: Color32 = Color32::from_rgb(38, 34, 27);

/// Valeurs et titres.
pub const IVORY: Color32 = Color32::from_rgb(243, 238, 227);
/// Texte courant.
pub const TEXT: Color32 = Color32::from_rgb(208, 203, 193);
/// Texte secondaire.
pub const SOFT: Color32 = Color32::from_rgb(166, 161, 151);
/// Précisions, unités, légendes.
pub const MUTED: Color32 = Color32::from_rgb(139, 134, 125);
/// Couleur d'une valeur qui vient de changer.
pub const CHANGED: Color32 = GOLD;
pub const TEXT_VALUE: Color32 = BLUE;

/// Fond de la fenêtre.
pub const BACKGROUND: Color32 = Color32::from_rgb(11, 12, 15);
/// Fond du menu de gauche.
pub const RAIL: Color32 = Color32::from_rgb(8, 9, 11);
/// Fond des cartes.
pub const CARD: Color32 = Color32::from_rgb(19, 21, 25);
/// Fond d'un champ ou d'un bouton posé sur une carte.
pub const FIELD: Color32 = Color32::from_rgb(29, 32, 38);
/// Le même, survolé.
pub const FIELD_HOVER: Color32 = Color32::from_rgb(38, 42, 49);
/// Traits de séparation et bord des cartes.
pub const LINE: Color32 = Color32::from_rgb(35, 38, 45);
pub const LINE_STRONG: Color32 = Color32::from_rgb(56, 60, 69);
/// Partie vide d'une jauge.
pub const TRACK: Color32 = Color32::from_rgb(37, 40, 47);

/// Fond du bouton ESSAI actif.
pub const TRIAL_FILL: Color32 = Color32::from_rgb(74, 48, 20);
/// Fond du bouton AUTO actif.
pub const AUTO_FILL: Color32 = Color32::from_rgb(24, 66, 49);
/// Fond du bouton OFF actif.
pub const OFF_FILL: Color32 = Color32::from_rgb(48, 51, 59);
/// Fond des boutons qui arrêtent (« Tout sur OFF », « Mettre à l'arrêt »).
pub const STOP_FILL: Color32 = Color32::from_rgb(88, 30, 31);

/// Arrondi des cartes et des boutons (px).
pub const CARD_RADIUS: u8 = 14;
pub const BUTTON_RADIUS: u8 = 8;

/// Titres et boutons.
pub fn semibold() -> FontFamily {
    FontFamily::Name("demi-gras".into())
}

/// Libellés courts.
pub fn medium() -> FontFamily {
    FontFamily::Name("moyen".into())
}

/// Grandes valeurs des instruments.
pub fn display() -> FontFamily {
    FontFamily::Name("grandes-valeurs".into())
}

/// Pictogrammes (voir le module `icons`).
pub fn icons() -> FontFamily {
    FontFamily::Name("pictogrammes".into())
}

/// Titre d'une carte ou d'une section.
pub fn title(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(semibold()).size(size).color(IVORY)
}

/// Petit libellé en capitales espacées, au-dessus d'une valeur ou d'un groupe.
pub fn overline(text: &str) -> RichText {
    RichText::new(lang::current().uppercase(text)).family(medium()).size(10.5).extra_letter_spacing(1.1).color(MUTED)
}

/// Pictogramme.
pub fn icon(glyph: &str, size: f32, color: Color32) -> RichText {
    RichText::new(glyph).family(icons()).size(size).color(color)
}

/// Couleur mélangée au fond des cartes (`share` : part de `color`, de 0 à 1) : fonds et halos
/// teintés, opaques, donc identiques quel que soit ce qu'il y a dessous.
pub fn tint(color: Color32, share: f32) -> Color32 {
    CARD.lerp_to_gamma(color, share)
}

/// Écritures que les polices embarquées n'ont pas : celles de Windows les fournissent (50 Mo de
/// fichiers, déjà sur le PC du joueur).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Script {
    Cyrillic,
    Chinese,
    Japanese,
    Korean,
}

impl Script {
    const ALL: [Script; 4] = [Script::Cyrillic, Script::Chinese, Script::Japanese, Script::Korean];

    /// Écriture d'une langue ; `None` pour l'alphabet latin, dans les polices embarquées.
    fn of(lang: Lang) -> Option<Self> {
        match lang {
            Lang::Russian | Lang::Ukrainian => Some(Script::Cyrillic),
            Lang::Chinese => Some(Script::Chinese),
            Lang::Japanese => Some(Script::Japanese),
            Lang::Korean => Some(Script::Korean),
            _ => None,
        }
    }

    /// Fichiers de Windows (et rang de la police dans le fichier) : texte, demi-gras, grandes valeurs.
    /// Une seule graisse pour les écritures de l'Asie, dont chaque fichier pèse 10 à 20 Mo en mémoire.
    fn files(self) -> [(&'static str, u32); 3] {
        match self {
            Script::Cyrillic => [("segoeui.ttf", 0), ("seguisb.ttf", 0), ("segoeuil.ttf", 0)],
            Script::Chinese => [("msyh.ttc", 1); 3],
            Script::Japanese => [("YuGothM.ttc", 1); 3],
            Script::Korean => [("malgun.ttf", 0); 3],
        }
    }

    /// Police lue dans Windows ; `None` si elle manque (egui a de quoi écrire le cyrillique sans elle).
    fn font((file, index): (&str, u32)) -> Option<FontData> {
        let bytes = std::fs::read(windows_font(file)).ok()?;
        Some(FontData { index, ..FontData::from_owned(bytes) })
    }
}

fn windows_font(file: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("Fonts").join(file)
}

/// Ce PC a-t-il de quoi écrire cette langue ? Sinon, elle s'afficherait en petits carrés.
pub fn can_write(lang: Lang) -> bool {
    match Script::of(lang) {
        None | Some(Script::Cyrillic) => true,
        Some(script) => script.files().iter().all(|(file, _)| windows_font(file).is_file()),
    }
}

/// Polices : Inter pour le texte et les valeurs (chiffres tous de la même largeur : une valeur qui
/// change ne tremble pas), JetBrains Mono pour les noms de variables, Phosphor pour les
/// pictogrammes, puis celles de Windows pour `scripts`. Celles d'egui restent en secours pour les
/// caractères rares.
fn fonts(scripts: &[Script]) -> FontDefinitions {
    const FILES: [(&str, &[u8]); 6] = [
        ("inter", include_bytes!("fonts/Inter-Regular.otf")),
        ("inter-moyen", include_bytes!("fonts/Inter-Medium.otf")),
        ("inter-demi-gras", include_bytes!("fonts/Inter-SemiBold.otf")),
        ("inter-grandes-valeurs", include_bytes!("fonts/InterDisplay-Light.otf")),
        ("jetbrains-mono", include_bytes!("fonts/JetBrainsMono-Regular.ttf")),
        ("phosphor", include_bytes!("fonts/Phosphor-Regular.ttf")),
    ];
    let mut fonts = FontDefinitions::default();
    for (name, bytes) in FILES {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }
    // Une police par usage (texte, demi-gras, grandes valeurs) et par écriture.
    let mut extra: [Vec<String>; 3] = Default::default();
    for (usage, file) in scripts.iter().flat_map(|script| script.files().into_iter().enumerate()) {
        let name = format!("windows {} {}", file.0, file.1);
        if !fonts.font_data.contains_key(&name) {
            let Some(data) = Script::font(file) else { continue };
            fonts.font_data.insert(name.clone(), Arc::new(data));
        }
        extra[usage].push(name);
    }
    let [text, bold, large] = extra;
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let family = |first: &str, extra: &[String]| -> Vec<String> {
        std::iter::once(first.to_owned()).chain(extra.iter().cloned()).chain(fallback.iter().cloned()).collect()
    };
    fonts.families.insert(FontFamily::Proportional, family("inter", &text));
    fonts.families.insert(medium(), family("inter-moyen", &text));
    fonts.families.insert(semibold(), family("inter-demi-gras", &bold));
    fonts.families.insert(display(), family("inter-grandes-valeurs", &large));
    fonts.families.insert(icons(), family("phosphor", &[]));
    if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
        mono.insert(0, "jetbrains-mono".to_owned());
        mono.extend(text);
    }
    fonts
}

/// Charge les polices de la langue de l'écran ; avec `every_script`, celles de toutes les langues, le
/// temps de montrer leurs noms dans le menu. Sans effet si c'est déjà fait : à appeler à chaque image.
pub fn load_fonts(ctx: &egui::Context, every_script: bool) {
    let own = Script::of(lang::current());
    let wanted = (own, every_script);
    let id = egui::Id::unique("polices");
    if ctx.data(|d| d.get_temp(id)) == Some(wanted) {
        return;
    }
    // Celle de la langue en premier : un même caractère chinois se dessine autrement au Japon.
    let others = Script::ALL.into_iter().filter(|script| every_script && Some(*script) != own);
    ctx.set_fonts(fonts(&own.into_iter().chain(others).collect::<Vec<_>>()));
    ctx.data_mut(|d| d.insert_temp(id, wanted));
}

pub fn apply(ctx: &egui::Context) {
    load_fonts(ctx, false);
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        let v = &mut style.visuals;
        v.panel_fill = BACKGROUND;
        v.window_fill = Color32::from_rgb(24, 26, 31);
        v.window_stroke = Stroke::new(1.0, LINE_STRONG);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(10);
        v.extreme_bg_color = Color32::from_rgb(13, 14, 17);
        v.faint_bg_color = Color32::from_rgb(23, 25, 30);
        v.selection.bg_fill = Color32::from_rgb(74, 64, 46);
        v.selection.stroke = Stroke::new(1.0, GOLD);
        v.hyperlink_color = GOLD;
        v.warn_fg_color = AMBER;
        v.error_fg_color = RED;

        let radius = CornerRadius::same(BUTTON_RADIUS);
        let w = &mut v.widgets;
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.noninteractive.corner_radius = radius;
        for (state, fill, line, text) in [
            (&mut w.inactive, FIELD, LINE, TEXT),
            (&mut w.hovered, FIELD_HOVER, GOLD_DIM, IVORY),
            (&mut w.active, FIELD_HOVER, GOLD, IVORY),
            (&mut w.open, FIELD_HOVER, GOLD_DIM, IVORY),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, line);
            state.fg_stroke = Stroke::new(1.2, text);
            state.corner_radius = radius;
            state.expansion = 0.0;
        }

        let s = &mut style.spacing;
        s.item_spacing = egui::vec2(8.0, 6.0);
        s.button_padding = egui::vec2(10.0, 4.0);
        s.interact_size = egui::vec2(40.0, 24.0);
        s.icon_width = 16.0;
        s.icon_width_inner = 9.0;
        s.icon_spacing = 7.0;
        s.tooltip_width = 420.0;
        s.scroll = egui::style::ScrollStyle::floating();

        style.text_styles = [
            (TextStyle::Heading, FontId::new(22.0, semibold())),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(13.5, medium())),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
            (TextStyle::Small, FontId::new(12.0, FontFamily::Proportional)),
        ]
        .into();
    });
}

/// Petite pastille de couleur (état de connexion, mode d'un élément).
pub fn status_dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 6.0, color.gamma_multiply(0.22));
    ui.painter().circle_filled(rect.center(), 3.5, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Contraste entre deux couleurs (WCAG : 4,5 au moins pour un petit texte).
    fn contrast(a: Color32, b: Color32) -> f32 {
        let luminance = |c: Color32| {
            let rgba = egui::Rgba::from(c);
            0.2126 * rgba.r() + 0.7152 * rgba.g() + 0.0722 * rgba.b()
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn textes_lisibles_sur_tous_les_fonds() {
        for text in [IVORY, TEXT, SOFT, MUTED, GOLD, GREEN, AMBER, RED, BLUE] {
            for back in [BACKGROUND, RAIL, CARD] {
                assert!(contrast(text, back) >= 4.5, "{text:?} sur {back:?} : {:.2}", contrast(text, back));
            }
        }
        for (text, back) in [(GREEN, AUTO_FILL), (AMBER, TRIAL_FILL), (IVORY, OFF_FILL), (IVORY, STOP_FILL), (IVORY, FIELD), (GOLD, GOLD_FILL)] {
            assert!(contrast(text, back) >= 4.5, "{text:?} sur {back:?} : {:.2}", contrast(text, back));
        }
    }
}
