//! Carte des cellules de combustible, sur la page du cœur : les 9 emplacements, rangés comme sur la
//! carte de puissance du réacteur dans le jeu.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Rect, Role, Sense, Stroke, StrokeKind, WidgetInfo, pos2, vec2};

use super::theme;
use super::widgets::{self, Bar, number};
use crate::control::{CellGauge, KeyValues};
use crate::lang::tr;

/// Numéros des emplacements, rangée par rangée, comme dans le jeu.
const MAP: [[usize; 3]; 3] = [[9, 2, 3], [8, 1, 4], [7, 6, 5]];
const TILE_HEIGHT: f32 = 78.0;
const TILE_GAP: f32 = 8.0;

/// Y a-t-il quelque chose à montrer ? (Rien avec une version du jeu qui ne donne pas ces valeurs.)
pub fn known(k: &KeyValues) -> bool {
    k.cells.iter().any(|c| c.loaded || c.bank.known)
}

/// Cellules qui réagissent dans le cœur.
pub fn in_core(k: &KeyValues) -> usize {
    k.cells.iter().filter(|c| c.active).count()
}

/// Ce qu'une case dit de sa cellule : texte du bas et couleur.
fn state(cell: &CellGauge, inserted_100: bool) -> (String, Color32) {
    if cell.loaded && cell.bank.missing() {
        return (tr!("sans barres").to_string(), if cell.active { theme::RED } else { theme::AMBER });
    }
    let Some(position) = cell.bank.position else { return (String::new(), theme::MUTED) };
    let text = if inserted_100 { tr!("insertion {} %", number(Some(100.0 - position), 1)) } else { tr!("sorties à {} %", number(Some(position), 1)) };
    (text, if cell.active && !cell.bank.follows { theme::AMBER } else { theme::MUTED })
}

pub fn map(ui: &mut egui::Ui, k: &KeyValues, inserted_100: bool) {
    let width = ui.available_width();
    let rows = MAP.len() as f32;
    let (area, _) = ui.allocate_exact_size(vec2(width, rows * TILE_HEIGHT + (rows - 1.0) * TILE_GAP), Sense::hover());
    let tile_width = ((width - 2.0 * TILE_GAP) / 3.0).max(1.0);
    for (r, row) in MAP.iter().enumerate() {
        for (c, n) in row.iter().enumerate() {
            let min = area.min + vec2(c as f32 * (tile_width + TILE_GAP), r as f32 * (TILE_HEIGHT + TILE_GAP));
            tile(ui, Rect::from_min_size(min, vec2(tile_width, TILE_HEIGHT)), *n, &k.cells[n - 1], inserted_100);
        }
    }
}

fn tile(ui: &mut egui::Ui, rect: Rect, n: usize, cell: &CellGauge, inserted_100: bool) {
    let (below, color) = state(cell, inserted_100);
    let trouble = color != theme::MUTED;
    let radius = CornerRadius::same(theme::BUTTON_RADIUS);
    let line = if trouble { color } else { theme::LINE };
    ui.painter().rect(rect, radius, if cell.loaded { theme::FIELD } else { theme::CARD }, Stroke::new(1.0, line), StrokeKind::Inside);

    let inner = rect.shrink2(vec2(10.0, 8.0));
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    // Texte d'une ligne, coupé à la largeur donnée ; à droite, il est calé sur le bord.
    let text = |top: f32, right: bool, text: &str, font: FontId, color: Color32, max: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(max.max(1.0));
        let galley = painter.layout_job(job);
        let x = if right { inner.right() - galley.size().x } else { inner.left() };
        painter.galley(pos2(x, inner.top() + top), galley, color);
    };
    let small = |size: f32| FontId::new(size, FontFamily::Proportional);
    let half = inner.width() / 2.0;
    text(0.0, false, &n.to_string(), small(12.0), theme::SOFT, half);
    let middle = if cell.active {
        text(0.0, true, &format!("{} °C", number(cell.temperature, 0)), small(12.0), theme::SOFT, half);
        let bar = Rect::from_min_size(pos2(inner.left(), inner.top() + 41.0), vec2(inner.width(), 4.0));
        widgets::paint_bar(&painter, bar, &Bar::percent(cell.fuel), theme::GOLD);
        let fuel = format!("{} %", number(cell.fuel, 0));
        text(14.0, false, &fuel, FontId::new(19.0, theme::display()), theme::IVORY, inner.width());
        fuel
    } else {
        let what = if cell.raised {
            tr!("remontée")
        } else if cell.loaded {
            tr!("pas encore active")
        } else {
            tr!("vide")
        };
        text(18.0, false, what, small(13.0), theme::MUTED, inner.width());
        what.to_string()
    };
    text(49.0, false, &below, small(11.5), color, inner.width());

    let response = ui.interact(rect, ui.scope_id().with(("cellule", n)), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, tr!("Cellule {n} : {middle}, {below}")));
    if cell.active || cell.loaded {
        response.on_hover_text(tr!(
            "Combustible restant, température de la cellule et position de ses barres. En orange ou en rouge : ses barres manquent ou ne \
             suivent pas les autres."
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chaque_emplacement_une_seule_fois() {
        let mut seen: Vec<usize> = MAP.iter().flatten().copied().collect();
        seen.sort_unstable();
        assert_eq!(seen, (1..=9).collect::<Vec<_>>());
    }

    #[test]
    fn etat_des_barres_d_une_cellule() {
        use crate::control::cells::RodBank;
        let bank = RodBank { known: true, position: Some(24.3), ordered: Some(24.3), follows: true };
        let cell = CellGauge { loaded: true, active: true, fuel: Some(87.1), temperature: Some(346.5), bank, ..CellGauge::default() };
        assert_eq!(state(&cell, true), ("insertion 75.7 %".to_string(), theme::MUTED));
        assert_eq!(state(&cell, false).0, "sorties à 24.3 %");
        let stuck = CellGauge { bank: RodBank { follows: false, ..bank }, ..cell };
        assert_eq!(state(&stuck, true).1, theme::AMBER);
        let bare = CellGauge { bank: RodBank { known: true, ..RodBank::default() }, ..cell };
        assert_eq!(state(&bare, true), ("sans barres".to_string(), theme::RED));
        assert_eq!(state(&CellGauge { active: false, raised: true, ..bare }, true).1, theme::AMBER);
        assert_eq!(state(&CellGauge::default(), true), (String::new(), theme::MUTED));
    }
}
