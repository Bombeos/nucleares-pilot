//! Fermeture de la fenêtre pendant que le pilote conduit : une question avant, et sa cause au journal.

use eframe::egui::{self, Pos2, Rect, RichText, pos2};

use super::{theme, widgets};
use crate::control::{Mode, Modes, Subsystem};
use crate::lang::tr;

const WIDTH: f32 = 420.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Close,
    Stay,
}

/// Où est la souris quand la fermeture est demandée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Cross,
    Window,
    Outside,
}

/// `cursor` et `window` (bords compris) en pixels de l'écran.
fn spot(cursor: Pos2, window: Rect, scale: f32) -> Spot {
    // La croix de Windows : 46 × 32 points dans le coin, plus les bords d'une fenêtre agrandie.
    let cross = Rect::from_min_max(pos2(window.right() - 56.0 * scale, window.top()), pos2(window.right(), window.top() + 42.0 * scale));
    if cross.contains(cursor) {
        Spot::Cross
    } else if window.contains(cursor) {
        Spot::Window
    } else {
        Spot::Outside
    }
}

/// D'où vient la demande de fermeture, en français pour le journal. Windows ne le dit pas : on note ce
/// qui permet de le savoir (souris sur la croix, touche Alt, fenêtre au premier plan ou non).
pub fn origin(ctx: &egui::Context) -> String {
    let scale = ctx.pixels_per_point();
    let (focused, alt, outer) = ctx.input(|i| (i.viewport().focused.unwrap_or(i.focused), i.modifiers.alt, i.viewport().outer_rect));
    let mouse = cursor().zip(outer).map(|(at, outer)| spot(at, outer * scale, scale));
    let how = match mouse {
        _ if focused && alt => "touche Alt enfoncée, Alt+F4 probable",
        Some(Spot::Cross) => "souris sur la croix",
        Some(Spot::Window) => "souris dans la fenêtre mais pas sur la croix",
        Some(Spot::Outside) => "souris hors de la fenêtre : barre des tâches ou autre programme",
        None => "souris introuvable",
    };
    let place = if focused { "au premier plan" } else { "à l'arrière-plan" };
    format!("fermeture de la fenêtre ({how} ; fenêtre {place})")
}

/// Position de la souris sur l'écran, en pixels.
#[cfg(windows)]
fn cursor() -> Option<Pos2> {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(point: *mut Point) -> i32;
    }
    let mut at = Point { x: 0, y: 0 };
    // SAFETY : Windows écrit deux entiers dans `at`, qui vit pendant l'appel.
    (unsafe { GetCursorPos(&mut at) } != 0).then(|| pos2(at.x as f32, at.y as f32))
}

#[cfg(not(windows))]
fn cursor() -> Option<Pos2> {
    None
}

/// Pose la question ; `None` tant que le joueur n'a pas répondu. Échap ou un clic à côté : rester.
pub fn ask(ctx: &egui::Context, modes: &Modes) -> Option<Answer> {
    let driven: Vec<String> =
        Subsystem::ALL.into_iter().filter(|s| modes.get(*s) == Mode::Auto).map(|s| s.short().shown().to_string()).collect();
    let frame = egui::Frame::new()
        .fill(theme::CARD)
        .stroke(egui::Stroke::new(1.0, theme::tint(theme::AMBER, 0.45)))
        .corner_radius(10)
        .inner_margin(20);
    let modal = egui::Modal::new(egui::Id::unique("fermeture")).frame(frame).show(ctx, |ui| {
        ui.set_width(WIDTH.min(ui.ctx().content_rect().width() - 80.0));
        ui.label(RichText::new(tr!("Fermer le pilote ?")).family(theme::semibold()).size(17.0).color(theme::IVORY));
        ui.add_space(8.0);
        ui.label(RichText::new(tr!("Il conduit la centrale en ce moment. En AUTO : {}.", driven.join(", "))).color(theme::TEXT));
        ui.add_space(4.0);
        ui.label(RichText::new(tr!("Une fois fermé, il ne règle plus rien : la centrale garde ses derniers ordres.")).color(theme::SOFT));
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            let stay = ui.add(widgets::tinted_button(tr!("Laisser ouvert"), theme::AUTO_FILL, theme::GREEN)).clicked();
            let close = ui.add(widgets::tinted_button(tr!("Fermer le pilote"), theme::STOP_FILL, theme::IVORY)).clicked();
            if close { Some(Answer::Close) } else { stay.then_some(Answer::Stay) }
        })
        .inner
    });
    modal.inner.or(modal.should_close().then_some(Answer::Stay))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_souris_dit_d_ou_vient_la_fermeture() {
        // Deuxième écran à gauche du premier, échelle 125 %.
        let window = Rect::from_min_max(pos2(-1900.0, 40.0), pos2(-300.0, 1040.0));
        assert_eq!(spot(pos2(-325.0, 60.0), window, 1.25), Spot::Cross);
        assert_eq!(spot(pos2(-440.0, 60.0), window, 1.25), Spot::Window, "bouton Réduire ou Agrandir");
        assert_eq!(spot(pos2(-1000.0, 600.0), window, 1.25), Spot::Window);
        assert_eq!(spot(pos2(900.0, 1060.0), window, 1.25), Spot::Outside);
    }
}
