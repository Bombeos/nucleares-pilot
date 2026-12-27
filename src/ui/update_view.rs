//! Bandeau de mise à jour, en haut de la fenêtre : visible seulement quand il y a quelque chose à dire.

use std::time::SystemTime;

use eframe::egui::{self, Color32, RichText};

use crate::lang::tr;
use super::theme;
use crate::update::{RELEASE, UpdateState, release};

/// Hauteur maximale du texte de l'erreur, au-delà il défile (px).
const ERROR_HEIGHT: f32 = 260.0;

/// Ce que le joueur a demandé dans le bandeau.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Update,
    RestartNow,
    DismissNotice,
    /// Ouvrir une page dans le navigateur.
    OpenPage(&'static str),
}

/// Vrai s'il y a quelque chose à afficher.
pub fn is_visible(state: &UpdateState, notice: Option<&(bool, String)>) -> bool {
    notice.is_some() || !matches!(state, UpdateState::Unknown | UpdateState::UpToDate)
}

/// `blocker` : alerte critique qui retarde le redémarrage. `notice` : résultat de la mise à jour qui
/// vient de relancer le pilote.
pub fn banner(ui: &mut egui::Ui, state: &UpdateState, blocker: Option<&str>, notice: Option<&(bool, String)>) -> Option<Action> {
    let mut action = None;
    if let Some((ok, text)) = notice {
        frame(ui, if *ok { theme::GREEN } else { theme::RED }, |ui| {
            if ui.button("OK").clicked() {
                action = Some(Action::DismissNotice);
            }
            ui.label(strong(text));
        });
    }
    match state {
        UpdateState::Unknown | UpdateState::UpToDate => {}
        UpdateState::Published { version } => frame(ui, theme::AMBER, |ui| {
            if ui.add(button(tr!("Mettre à jour"))).clicked() {
                action = Some(Action::Update);
            }
            if ui.button(tr!("Voir les nouveautés")).clicked() {
                action = Some(Action::OpenPage(release::LATEST_PAGE));
            }
            ui.label(strong(tr!("La version {version} est sortie.")));
            ui.label(RichText::new(tr!("Le pilote continue pendant le téléchargement, puis redémarre avec les mêmes modes.")).color(theme::SOFT));
        }),
        UpdateState::Downloading { version, percent } => frame(ui, theme::BLUE, |ui| {
            ui.spinner();
            ui.label(strong(tr!("Téléchargement de la version {version}… {percent} %.")));
            ui.label(RichText::new(tr!("Le pilote continue de conduire la centrale.")).color(theme::SOFT));
        }),
        UpdateState::Arriving => frame(ui, theme::MUTED, |ui| {
            ui.spinner();
            ui.label(strong(tr!("Le code du pilote est en train de changer…")));
        }),
        UpdateState::Changed { modified } => frame(ui, theme::AMBER, |ui| {
            if ui.add(button(tr!("Mettre à jour"))).clicked() {
                action = Some(Action::Update);
            }
            ui.label(strong(tr!("Nouvelle version du code ({}).", ago(*modified))));
            ui.label(RichText::new(tr!("Le pilote continue pendant la compilation, puis redémarre avec les mêmes modes.")).color(theme::SOFT));
        }),
        UpdateState::Compiling { since } => frame(ui, theme::BLUE, |ui| {
            ui.spinner();
            ui.label(strong(tr!("Compilation de la nouvelle version… {} s.", since.elapsed().as_secs())));
            ui.label(RichText::new(tr!("Le pilote continue de conduire la centrale.")).color(theme::SOFT));
        }),
        UpdateState::Ready { .. } => frame(ui, theme::BLUE, |ui| match blocker {
            Some(alert) => {
                if ui.add(button(tr!("Redémarrer maintenant"))).clicked() {
                    action = Some(Action::RestartNow);
                }
                ui.label(strong(tr!("Nouvelle version prête. Elle démarre à la fin de cette alerte, ou dans une minute au plus : {alert}")));
            }
            None => {
                ui.spinner();
                ui.label(strong(tr!("Redémarrage sur la nouvelle version…")));
            }
        }),
        UpdateState::Failed { message, detail } => frame(ui, theme::RED, |ui| {
            if ui.button(tr!("Réessayer")).clicked() {
                action = Some(Action::Update);
            }
            if RELEASE.is_some() && ui.button(tr!("Télécharger à la main")).clicked() {
                action = Some(Action::OpenPage(release::LATEST_PAGE));
            }
            if ui.button(tr!("Copier l'erreur")).clicked() {
                ui.ctx().copy_text(detail.clone());
            }
            ui.label(RichText::new(tr!("Mise à jour ratée. {message}")).color(theme::RED).strong());
            ui.label(RichText::new(tr!("La version actuelle continue normalement.")).color(theme::SOFT));
            ui.end_row();
            egui::CollapsingHeader::new(tr!("Voir l'erreur (aussi dans data/mise_a_jour.txt)")).id_salt("erreur_mise_a_jour").show(ui, |ui| {
                egui::ScrollArea::both().max_height(ERROR_HEIGHT).auto_shrink([false, true]).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(detail).monospace()).extend());
                });
            });
        }),
    }
    action
}

fn frame(ui: &mut egui::Ui, color: Color32, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(theme::CARD)
        .stroke(egui::Stroke::new(1.0, theme::tint(color, 0.45)))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| ui.horizontal_wrapped(add));
}

fn button(text: &str) -> egui::Button<'_> {
    super::widgets::tinted_button(text, theme::AUTO_FILL, theme::GREEN)
}

fn strong(text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::IVORY)
}

/// « modifiée il y a 3 min ».
fn ago(time: SystemTime) -> String {
    let seconds = time.elapsed().map_or(0, |age| age.as_secs());
    match seconds {
        0..60 => tr!("modifiée à l'instant").to_string(),
        60..3600 => tr!("modifiée il y a {} min", seconds / 60),
        3600..86_400 => tr!("modifiée il y a {} h", seconds / 3600),
        _ => tr!("modifiée il y a {} j", seconds / 86_400),
    }
}
