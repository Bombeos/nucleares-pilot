//! Instruments et boutons de l'écran, dessinés à la main : cadrans, jauges, mesures, interrupteur
//! OFF / ESSAI / AUTO.
//!
//! Règle des couleurs, comme dans un cockpit : tout ce qui va bien reste ivoire et champagne, la
//! couleur (orange, rouge) n'apparaît que pour ce qui demande de l'attention.

use std::f32::consts::TAU;

use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Rect, Response, RichText, Sense, Stroke, StrokeKind, Vec2, WidgetInfo, Role, pos2, vec2};

use crate::lang::{Text, tr};
use super::theme;
use crate::control::Mode;

/// Marge intérieure des cartes (px).
pub const CARD_MARGIN: f32 = 18.0;

/// Fond d'une carte.
pub fn card_background(painter: &egui::Painter, rect: Rect, line: Color32) {
    let radius = CornerRadius::same(theme::CARD_RADIUS);
    painter.rect(rect, radius, theme::CARD, Stroke::new(1.0, line), StrokeKind::Inside);
    // Filet de lumière sur l'arête du haut.
    let inset = f32::from(theme::CARD_RADIUS);
    painter.hline((rect.left() + inset)..=(rect.right() - inset), rect.top() + 0.5, Stroke::new(1.0, Color32::from_white_alpha(14)));
}

/// Carte de hauteur libre, de toute la largeur disponible.
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> egui::InnerResponse<R> {
    let background = ui.painter().add(egui::Shape::Noop);
    let inner = egui::Frame::new().inner_margin(CARD_MARGIN).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.0;
        add(ui)
    });
    let rect = inner.response.rect;
    let radius = CornerRadius::same(theme::CARD_RADIUS);
    ui.painter().set(
        background,
        egui::epaint::RectShape::new(rect, radius, theme::CARD, Stroke::new(1.0, theme::LINE), StrokeKind::Inside),
    );
    let inset = f32::from(theme::CARD_RADIUS);
    ui.painter().hline((rect.left() + inset)..=(rect.right() - inset), rect.top() + 0.5, Stroke::new(1.0, Color32::from_white_alpha(14)));
    inner
}

/// Dessine `add` dans un cadre fixe : rien n'en dépasse, et son contenu ne déplace rien autour.
pub fn fixed<R>(ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, rect: Rect, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect).layout(egui::Layout::top_down(Align::Min)));
    child.set_clip_rect(ui.clip_rect().intersect(rect.expand(3.0)));
    add(&mut child)
}

/// Espace entre les cartes (px).
pub const GAP: f32 = 14.0;
/// Au-dessous de cette largeur, la seconde colonne passe sous la première.
pub const TWO_COLUMNS_MIN_WIDTH: f32 = 980.0;

/// Deux colonnes de cartes, ou une seule si la place manque. Chaque colonne a sa propre zone : rien
/// de ce qui est dans l'une ne peut élargir ou recouvrir l'autre.
#[derive(Debug, Clone, Copy)]
pub struct Columns {
    origin: egui::Pos2,
    width: f32,
    column: f32,
    side_by_side: bool,
}

pub fn two_columns(ui: &egui::Ui) -> Columns {
    let width = ui.available_width();
    let side_by_side = width >= TWO_COLUMNS_MIN_WIDTH;
    let column = if side_by_side { ((width - GAP) / 2.0).floor() } else { width };
    Columns { origin: ui.cursor().min, width, column, side_by_side }
}

impl Columns {
    /// Zone de la première colonne.
    pub fn left(&self) -> Rect {
        Rect::from_min_max(self.origin, pos2(self.origin.x + self.column, f32::INFINITY))
    }
    /// Zone de la seconde, une fois la première dessinée dans `left`.
    pub fn right(&self, left: Rect) -> Rect {
        let min = if self.side_by_side { self.origin + vec2(self.column + GAP, 0.0) } else { pos2(self.origin.x, left.bottom() + GAP) };
        Rect::from_min_max(min, pos2(min.x + self.column, f32::INFINITY))
    }
    /// Réserve la place des deux colonnes dans la page.
    pub fn finish(&self, ui: &mut egui::Ui, left: Rect, right: Rect) {
        let bottom = left.bottom().max(right.bottom());
        ui.advance_cursor_after_rect(Rect::from_min_max(self.origin, pos2(self.origin.x + self.width, bottom)));
    }
}

/// Dessine une colonne dans sa zone, coupée à ses bords. Rend le cadre occupé.
pub fn column(ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, zone: Rect, add: impl FnOnce(&mut egui::Ui)) -> Rect {
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(zone).layout(egui::Layout::top_down(Align::Min)));
    child.spacing_mut().item_spacing.y = 0.0;
    child.set_clip_rect(ui.clip_rect().intersect(Rect::from_x_y_ranges((zone.left() - 2.0)..=(zone.right() + 2.0), ui.clip_rect().y_range())));
    add(&mut child);
    child.min_rect()
}

/// Texte d'une ligne, coupé par « … » s'il est trop long (le texte entier s'affiche au survol).
pub fn one_line(ui: &mut egui::Ui, text: RichText) -> Response {
    ui.add(egui::Label::new(text).truncate())
}

/// Nombre, ou « — » s'il n'est pas connu.
pub fn number(value: Option<f64>, decimals: usize) -> String {
    match value {
        Some(x) if x.is_finite() => {
            let text = format!("{x:.decimals$}");
            // Pas de « -0 » pour une valeur qui frôle zéro.
            if text.trim_start_matches('-').chars().all(|c| c == '0' || c == '.') { text.trim_start_matches('-').to_string() } else { text }
        }
        _ => "—".to_string(),
    }
}

/// Part de `value` dans `range`, entre 0 et 1.
fn share(value: f64, range: (f64, f64)) -> f32 {
    let span = range.1 - range.0;
    if !value.is_finite() || span.abs() < f64::EPSILON { 0.0 } else { (((value - range.0) / span) as f32).clamp(0.0, 1.0) }
}

/// Un cadran, façon instrument : graduations, arc jusqu'à la valeur, repère de la valeur visée.
pub struct Dial<'a> {
    pub label: &'a str,
    /// Libellé quand la place manque.
    pub short: &'a str,
    pub value: Option<f64>,
    pub decimals: usize,
    pub unit: &'a str,
    /// Précision sous le libellé.
    pub note: String,
    pub range: (f64, f64),
    /// Valeur visée : petit repère champagne sur les graduations.
    pub target: Option<f64>,
    /// Plages colorées des graduations (alarme, limite…).
    pub zones: Vec<(f64, f64, Color32)>,
    /// État de la mesure (champagne : normal).
    pub color: Color32,
    pub hint: &'a str,
}

/// Début et étendue de l'arc d'un cadran (tours, sens des aiguilles depuis la droite).
const DIAL_START: f32 = 0.375;
const DIAL_SWEEP: f32 = 0.75;
const DIAL_TICKS: usize = 40;

pub fn dial(ui: &mut egui::Ui, size: Vec2, dial: &Dial<'_>) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    // Le cadran et son texte, centrés ensemble dans la place donnée. L'arc est ouvert en bas : le
    // libellé remonte dans l'ouverture.
    let text_height = 42.0;
    let radius = ((size.y - text_height) / 1.80).min(size.x / 2.0 - 8.0).max(20.0);
    let height = radius * 1.78 + text_height;
    let top = rect.top() + ((size.y - height) / 2.0).max(0.0);
    let center = pos2(rect.center().x, top + radius);
    let at = |t: f32, r: f32| {
        let angle = (DIAL_START + DIAL_SWEEP * t) * TAU;
        center + r * vec2(angle.cos(), angle.sin())
    };
    // Graduations, teintées dans les plages d'alarme.
    for i in 0..=DIAL_TICKS {
        let t = i as f32 / DIAL_TICKS as f32;
        let major = i % 10 == 0;
        let v = dial.range.0 + f64::from(t) * (dial.range.1 - dial.range.0);
        let zone = dial.zones.iter().find(|(from, to, _)| v >= *from && v <= *to).map(|z| z.2);
        let color = zone.unwrap_or(if major { theme::MUTED } else { theme::LINE_STRONG });
        let length = if major { 7.0 } else { 4.0 };
        painter.line_segment([at(t, radius), at(t, radius - length)], Stroke::new(if major { 1.4 } else { 1.0 }, color));
    }
    // Piste puis arc de la valeur, avec un léger halo.
    let track = radius - 13.0;
    let arc = |from: f32, to: f32| -> Vec<egui::Pos2> {
        let steps = ((to - from).abs() * 96.0).ceil().max(2.0) as usize;
        (0..=steps).map(|i| at(from + (to - from) * i as f32 / steps as f32, track)).collect()
    };
    painter.line(arc(0.0, 1.0), Stroke::new(3.0, theme::TRACK));
    if let Some(v) = dial.value.filter(|v| v.is_finite()) {
        // Par crans d'un cinq-centième : une mesure qui frémit ne fait pas redessiner la fenêtre sans arrêt.
        let share = (share(v, dial.range) * 500.0).round() / 500.0;
        let t = ui.ctx().animate_value_with_time(ui.scope_id().with(("cadran", dial.label)), share, 0.35);
        if t > 0.004 {
            let points = arc(0.0, t);
            painter.line(points.clone(), Stroke::new(8.0, theme::tint(dial.color, 0.16)));
            painter.line(points, Stroke::new(3.0, dial.color));
        }
        painter.circle(at(t, track), 5.0, theme::CARD, Stroke::new(2.0, dial.color));
    }
    if let Some(target) = dial.target.filter(|v| v.is_finite()) {
        let t = share(target, dial.range);
        painter.line_segment([at(t, radius + 2.0), at(t, radius - 9.0)], Stroke::new(2.4, theme::GOLD));
    }
    // Valeur au centre, unité dessous ; libellé et précision sous l'arc.
    let value_size = (radius * 0.44).clamp(18.0, 38.0);
    let color = if dial.color == theme::GOLD { theme::IVORY } else { dial.color };
    let value = number(dial.value, dial.decimals);
    // Un nombre long (« 348.25 ») rétrécit pour ne pas toucher l'arc. Mesuré avec des zéros : sa taille ne
    // dépend que du nombre de chiffres, elle ne bouge pas quand ils changent.
    let widest = value.replace(|c: char| c.is_ascii_digit(), "0");
    let width = text_width(&painter, &widest, FontId::new(value_size, theme::display()));
    let size_to_fit = value_size * ((track - 9.0) * 1.80 / width.max(1.0)).min(1.0);
    painter.text(center - vec2(0.0, 2.0), Align2::CENTER_CENTER, value, FontId::new(size_to_fit, theme::display()), color);
    painter.text(center + vec2(0.0, value_size * 0.62 + 5.0), Align2::CENTER_CENTER, dial.unit, FontId::new(12.0, theme::medium()), theme::MUTED);
    let label_y = top + height - text_height + 14.0;
    let label_font = FontId::new(13.0, theme::semibold());
    let label = if text_width(&painter, dial.label, label_font.clone()) <= size.x - 6.0 { dial.label } else { dial.short };
    for (dy, text, font, color) in [
        (0.0, label, label_font, theme::TEXT),
        (17.0, dial.note.as_str(), FontId::new(11.5, egui::FontFamily::Proportional), theme::MUTED),
    ] {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(size.x - 6.0);
        let galley = painter.layout_job(job);
        painter.galley(pos2(center.x, label_y + dy) - galley.size() / 2.0, galley, color);
    }
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, tr!("{} : {} {}", dial.label, number(dial.value, dial.decimals), dial.unit)));
    response.on_hover_text(dial.hint)
}

/// Largeur d'un texte d'une ligne (px).
pub fn text_width(painter: &egui::Painter, text: &str, font: FontId) -> f32 {
    painter.layout_no_wrap(text.to_owned(), font, theme::TEXT).size().x
}

/// Précision assez courte pour la place : les morceaux après « · » tombent un par un, en partant
/// de la fin, avant de couper un mot.
fn shorten<'a>(painter: &egui::Painter, note: &'a str, font: &FontId, max: f32) -> &'a str {
    let mut text = note;
    while text_width(painter, text, font.clone()) > max {
        let Some(cut) = text.rfind(" · ") else { break };
        text = &text[..cut];
    }
    text
}

/// Jauge horizontale fine.
#[derive(Debug, Clone, Default)]
pub struct Bar {
    /// Remplissage, de 0 à 1.
    pub fill: Option<f64>,
    /// Plage normale, de 0 à 1.
    pub band: Option<(f64, f64)>,
    /// Valeur visée, de 0 à 1.
    pub target: Option<f64>,
}

impl Bar {
    pub fn percent(value: Option<f64>) -> Self {
        Self { fill: value.map(|v| v / 100.0), ..Self::default() }
    }
    pub fn band_percent(mut self, low: f64, high: f64) -> Self {
        self.band = Some((low / 100.0, high / 100.0));
        self
    }
    pub fn target_percent(mut self, target: f64) -> Self {
        self.target = Some(target / 100.0);
        self
    }
}

const BAR_HEIGHT: f32 = 4.0;

pub fn paint_bar(painter: &egui::Painter, rect: Rect, bar: &Bar, color: Color32) {
    let radius = rect.height() / 2.0;
    let x = |f: f64| rect.left() + rect.width() * share(f, (0.0, 1.0));
    painter.rect_filled(rect, radius, theme::TRACK);
    if let Some((low, high)) = bar.band {
        painter.rect_filled(Rect::from_min_max(pos2(x(low), rect.top()), pos2(x(high), rect.bottom())), 0.0, theme::tint(theme::GOLD, 0.34));
    }
    if let Some(fill) = bar.fill.filter(|f| f.is_finite()) {
        let right = x(fill);
        if right > rect.left() + 0.5 {
            painter.rect_filled(Rect::from_min_max(rect.min, pos2(right.max(rect.left() + rect.height()), rect.bottom())), radius, color);
        }
        // Avec une plage, un curseur montre où l'on est dedans.
        if bar.band.is_some() {
            painter.rect_filled(Rect::from_center_size(pos2(right, rect.center().y), vec2(3.0, rect.height() + 6.0)), 1.5, theme::IVORY);
        }
    }
    if let Some(target) = bar.target {
        painter.rect_filled(Rect::from_center_size(pos2(x(target), rect.center().y), vec2(2.0, rect.height() + 5.0)), 1.0, theme::GOLD);
    }
}

/// Une mesure d'une carte : libellé, grande valeur, jauge éventuelle, précision.
#[derive(Debug, Clone)]
pub struct Metric {
    pub label: String,
    pub value: String,
    pub unit: &'static str,
    pub note: String,
    pub bar: Option<Bar>,
    /// État (champagne : normal).
    pub color: Color32,
    pub hint: &'static str,
}

impl Metric {
    pub fn new(label: impl Into<String>, value: String, unit: &'static str, note: impl Into<String>) -> Self {
        Self { label: label.into(), value, unit, note: note.into(), bar: None, color: theme::GOLD, hint: "" }
    }
    pub fn bar(mut self, bar: Bar) -> Self {
        self.bar = Some(bar);
        self
    }
    pub fn color(mut self, color: Color32) -> Self {
        self.color = color;
        self
    }
    pub fn hint(mut self, hint: &'static str) -> Self {
        self.hint = hint;
        self
    }
}

/// Hauteur d'une rangée de mesures (px), toujours la même.
pub const METRIC_HEIGHT: f32 = 74.0;

/// Mesures côte à côte, en colonnes égales. Hauteur fixe : une valeur ou une précision plus longue
/// est coupée (« … »), elle ne pousse rien.
pub fn metrics(ui: &mut egui::Ui, items: &[Metric]) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, METRIC_HEIGHT), Sense::hover());
    let gap = 20.0;
    let count = items.len().max(1) as f32;
    let column = ((width - gap * (count - 1.0)) / count).max(1.0);
    for (i, m) in items.iter().enumerate() {
        let left = rect.left() + i as f32 * (column + gap);
        let zone = Rect::from_min_size(pos2(left, rect.top()), vec2(column, METRIC_HEIGHT));
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(zone.expand(3.0)));
        let text = |pos: egui::Pos2, text: &str, font: FontId, color: Color32, max: f32| -> Rect {
            let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(max.max(1.0));
            let galley = painter.layout_job(job);
            let rect = Rect::from_min_size(pos, galley.size());
            painter.galley(pos, galley, color);
            rect
        };
        let small = |size: f32| FontId::new(size, egui::FontFamily::Proportional);
        text(zone.min, &m.label, small(12.0), theme::SOFT, column);
        let color = if m.color == theme::GOLD { theme::IVORY } else { m.color };
        let value = text(zone.min + vec2(0.0, 15.0), &m.value, FontId::new(23.0, theme::display()), color, column);
        if m.value != "—" {
            text(pos2(value.right() + 4.0, zone.top() + 25.0), m.unit, small(12.0), theme::MUTED, zone.right() - value.right() - 4.0);
        }
        if let Some(bar) = &m.bar {
            let bar_rect = Rect::from_min_size(pos2(left, zone.top() + 47.0), vec2(column, BAR_HEIGHT));
            paint_bar(&painter, bar_rect, bar, m.color);
        } else {
            painter.hline(left..=(left + column), zone.top() + 49.0, Stroke::new(1.0, theme::LINE));
        }
        text(zone.min + vec2(0.0, 58.0), shorten(&painter, &m.note, &small(11.5), column), small(11.5), theme::MUTED, column);
        let response = ui.interact(zone, ui.scope_id().with(("mesure", i)), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Label, true, tr!("{} : {} {}", m.label, m.value, m.unit)));
        if !m.hint.is_empty() {
            response.on_hover_text(m.hint);
        }
    }
}

/// Nom d'un mode à l'écran (les journaux gardent le nom français).
pub fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Manual => "OFF",
        Mode::Trial => tr!("ESSAI"),
        Mode::Auto => "AUTO",
    }
}

const SWITCH_HEIGHT: f32 = 26.0;

/// Largeur de l'interrupteur OFF / ESSAI / AUTO (px) : trois cases égales, à la mesure du plus long
/// des trois noms dans la langue de l'écran.
pub fn switch_width(ui: &egui::Ui) -> f32 {
    let longest = [Mode::Manual, Mode::Trial, Mode::Auto]
        .into_iter()
        .map(|mode| text_width(ui.painter(), mode_name(mode), mode_font()))
        .fold(0.0, f32::max);
    (3.0 * (longest.ceil() + 14.0)).max(144.0)
}

fn mode_font() -> FontId {
    FontId::new(11.5, theme::semibold())
}

/// Interrupteur à trois positions OFF | ESSAI | AUTO. Rend la position cliquée.
pub fn mode_switch(ui: &mut egui::Ui, current: Mode) -> Option<Mode> {
    let (rect, _) = ui.allocate_exact_size(vec2(switch_width(ui), SWITCH_HEIGHT), Sense::hover());
    let radius = SWITCH_HEIGHT / 2.0;
    ui.painter().rect(rect, radius, theme::RAIL, Stroke::new(1.0, theme::LINE), StrokeKind::Inside);
    let segments = [
        (Mode::Manual, "OFF", theme::OFF_FILL, theme::IVORY, tr!("Pilote coupé pour cet élément : tu gardes la main, il n'envoie rien")),
        (
            Mode::Trial,
            mode_name(Mode::Trial),
            theme::TRIAL_FILL,
            theme::AMBER,
            tr!("Le pilote calcule comme en AUTO et note ce qu'il ferait dans le journal, sans rien envoyer au jeu"),
        ),
        (Mode::Auto, "AUTO", theme::AUTO_FILL, theme::GREEN, tr!("Le pilote régule cet élément et envoie ses commandes au jeu")),
    ];
    let width = rect.width() / segments.len() as f32;
    let mut clicked = None;
    for (i, (mode, text, fill, ink, hint)) in segments.into_iter().enumerate() {
        let zone = Rect::from_min_size(pos2(rect.left() + i as f32 * width, rect.top()), vec2(width, rect.height()));
        let response = ui.interact(zone, ui.scope_id().with(("mode", i)), Sense::click());
        response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, mode == current, text));
        let on = mode == current;
        if on {
            ui.painter().rect(zone.shrink(2.0), radius - 2.0, fill, Stroke::new(1.0, theme::tint(ink, 0.35)), StrokeKind::Inside);
        }
        if response.has_focus() {
            ui.painter().rect_stroke(zone.shrink(1.0), radius - 1.0, Stroke::new(1.5, theme::GOLD), StrokeKind::Inside);
        }
        let color = if on {
            ink
        } else if response.hovered() {
            theme::IVORY
        } else {
            theme::MUTED
        };
        ui.painter().text(zone.center(), Align2::CENTER_CENTER, text, mode_font(), color);
        if response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(hint).clicked() {
            clicked = Some(mode);
        }
    }
    clicked
}

/// Bouton teinté : `fill` et `ink` donnent son rôle (démarrer, arrêter…).
pub fn tinted_button(text: &str, fill: Color32, ink: Color32) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).family(theme::semibold()).size(12.5).color(ink))
        .fill(fill)
        .stroke(Stroke::new(1.0, theme::tint(ink, 0.30)))
        .corner_radius(theme::BUTTON_RADIUS)
}

/// Clé plate, au trait des autres pictogrammes.
pub fn wrench(painter: &egui::Painter, center: egui::Pos2, size: f32, color: Color32) {
    let stroke = Stroke::new(size * 0.075, color);
    let head = center + vec2(0.17, -0.17) * size;
    let radius = 0.24 * size;
    // Mâchoire ouverte vers le haut à droite, puis le manche vers le bas à gauche.
    let jaw = |angle: f32| head + vec2(angle.cos(), -angle.sin()) * radius;
    let open = TAU / 8.0;
    let mut outline: Vec<egui::Pos2> = Vec::new();
    outline.push(head + vec2(0.02, -0.02) * size);
    outline.extend((0..=24).map(|i| jaw(open + 0.55 + (TAU - 1.10) * i as f32 / 24.0)));
    painter.add(egui::Shape::closed_line(outline, stroke));
    let foot = center + vec2(-0.36, 0.36) * size;
    let grip = head + vec2(-1.0, 1.0) * (radius * std::f32::consts::FRAC_1_SQRT_2);
    painter.line_segment([grip, foot], Stroke::new(size * 0.17, color));
}

/// Choix entre quelques valeurs, en boutons collés.
pub fn choice<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, Text, &str)]) {
    // (`vertical` : dans une grille, des boutons passés à la ligne comptent dans la hauteur de la rangée.)
    ui.vertical(|ui| ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (option, text, hint) in options {
            let text = text.shown();
            let on = *value == *option;
            let button = egui::Button::new(RichText::new(text).family(theme::medium()).color(if on { theme::GOLD } else { theme::SOFT }))
                .fill(if on { theme::GOLD_FILL } else { theme::FIELD })
                .stroke(Stroke::new(1.0, if on { theme::GOLD_DIM } else { theme::LINE }))
                .corner_radius(theme::BUTTON_RADIUS);
            let response = ui.add(button);
            response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, text));
            if response.on_hover_text(*hint).clicked() {
                *value = *option;
            }
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nombres_affiches() {
        assert_eq!(number(Some(303.26), 1), "303.3");
        assert_eq!(number(Some(-0.004), 2), "0.00", "pas de « -0.00 »");
        assert_eq!(number(Some(-0.02), 2), "-0.02");
        assert_eq!(number(None, 1), "—");
        assert_eq!(number(Some(f64::NAN), 1), "—");
    }

    #[test]
    fn les_chiffres_qui_changent_ne_deplacent_pas_la_valeur() {
        // La température du cœur change au centième plusieurs fois par seconde.
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0))), ..Default::default() };
        for _ in 0..2 {
            ctx.run_ui(input.clone(), |ui| {
                let font = FontId::new(30.0, theme::display());
                let width = |text: &str| text_width(ui.painter(), text, font.clone());
                let all = width("000.00");
                assert!(all > 60.0, "police chargée : {all}");
                for text in ["348.25", "111.11", "347.71", "349.99", "404.17"] {
                    assert!((width(text) - all).abs() < 0.01, "{text} : {} px au lieu de {all}", width(text));
                }
            })
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn part_dans_une_plage_toujours_entre_0_et_1() {
        assert_eq!(share(250.0, (0.0, 500.0)), 0.5);
        assert_eq!(share(900.0, (0.0, 500.0)), 1.0);
        assert_eq!(share(-1.0, (0.0, 500.0)), 0.0);
        assert_eq!(share(f64::NAN, (0.0, 1.0)), 0.0);
        assert_eq!(share(3.0, (2.0, 2.0)), 0.0);
    }
}
