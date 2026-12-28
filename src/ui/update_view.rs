//! Bandeau de mise à jour, en haut de la fenêtre : visible seulement quand il y a quelque chose à dire. Et
//! la carte « Mises à jour » des réglages, pour vérifier à la main.

use std::time::SystemTime;

use eframe::egui::{self, Color32, RichText};

use crate::lang::tr;
use super::{element_view, theme, widgets};
use crate::update::{RELEASE, Search, UpdateState, release};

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

/// Carte des réglages : version en marche, résultat de la dernière vérification, et de quoi la refaire.
/// Vrai si le joueur demande une vérification.
pub fn card(ui: &mut egui::Ui, state: &UpdateState, search: &Search) -> bool {
    let mut check = false;
    widgets::card(ui, |ui| {
        element_view::section(ui, tr!("Mises à jour"));
        let small = |text: String| RichText::new(text).small().color(theme::MUTED);
        let Some(version) = RELEASE else {
            ui.label(small(tr!("Programme compilé sur ce PC : il suit le code de son dossier, pas GitHub.").into()));
            return;
        };
        ui.label(strong(tr!("Version {version}")));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            // Pendant un téléchargement ou un redémarrage, le bandeau dit où ça en est.
            let busy = search.running || matches!(state, UpdateState::Downloading { .. } | UpdateState::Ready { .. });
            check = ui.add_enabled(!busy, egui::Button::new(tr!("Vérifier maintenant"))).clicked();
            if search.running {
                ui.spinner();
                ui.label(tr!("Vérification en cours…"));
            } else if let Some(error) = &search.error {
                ui.label(RichText::new(tr!("Vérification impossible : {error}.")).color(theme::RED));
            } else if let UpdateState::Published { version } = state {
                ui.label(RichText::new(tr!("La version {version} est sortie.")).color(theme::AMBER));
            } else if *state == UpdateState::UpToDate {
                ui.label(RichText::new(tr!("Tu as la dernière version.")).color(theme::GREEN));
            }
        });
        ui.add_space(4.0);
        if let Some(last) = search.last {
            ui.label(small(checked(last)));
        }
        ui.label(small(tr!("Le pilote vérifie toutes les heures si une nouvelle version est publiée sur GitHub.").into()));
    });
    check
}

/// « Dernière vérification il y a 3 min. »
fn checked(time: SystemTime) -> String {
    match time.elapsed().map_or(0, |age| age.as_secs()) / 60 {
        0 => tr!("Dernière vérification à l'instant.").into(),
        minutes @ 1..60 => tr!("Dernière vérification il y a {} min.", minutes),
        minutes => tr!("Dernière vérification il y a {} h.", minutes / 60),
    }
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
