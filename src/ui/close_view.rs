//! Fermeture de la fenêtre pendant que le pilote conduit : une question avant, et sa cause au journal.

use eframe::egui::{self, RichText};

use super::{theme, widgets};
use crate::control::{Mode, Modes, Subsystem};
use crate::lang::tr;

const WIDTH: f32 = 420.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Close,
    Stay,
}

/// D'où vient la demande de fermeture, en français pour le journal. Windows ne le dit pas : on note ce
/// qui permet de le deviner. Une fenêtre qui n'est pas au premier plan a été fermée depuis la barre des
/// tâches ou par un autre programme.
pub fn origin(ctx: &egui::Context) -> String {
    let (focused, alt) = ctx.input(|i| (i.viewport().focused.unwrap_or(i.focused), i.modifiers.alt));
    let how = match (focused, alt) {
        (true, true) => "Alt+F4 probable",
        (true, false) => "fenêtre au premier plan, croix probable",
        (false, _) => "fenêtre à l'arrière-plan, barre des tâches ou autre programme",
    };
    format!("fermeture de la fenêtre ({how})")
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
