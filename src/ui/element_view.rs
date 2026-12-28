//! Page d'un élément de la centrale : ses mesures détaillées à gauche, ses réglages à droite.

use eframe::egui::{self, Align, Layout, Rect, RichText, Sense, Stroke, pos2, vec2};

use crate::lang::tr;
use super::overview::{self, Notice};
use super::steady::{self, steady};
use super::widgets::{self, CARD_MARGIN, GAP};
use super::{cells_view, pilot_view, theme};
use crate::control::{PilotReport, Settings, Subsystem};

/// Hauteur de l'en-tête de la page (px).
const HEADER_HEIGHT: f32 = 2.0 * CARD_MARGIN + 44.0;

pub fn show(ui: &mut egui::Ui, sub: Subsystem, settings: &mut Settings, report: Option<&PilotReport>, notices: &[Notice]) {
    egui::ScrollArea::vertical().id_salt(("page", sub.index())).auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        header(ui, sub, settings, report);
        ui.add_space(GAP);
        // Alertes de cet élément : la place n'est rendue qu'après un moment (voir `steady`).
        steady(ui, ("alertes", sub.index()), |ui| {
            let mine: Vec<&Notice> = notices.iter().filter(|n| n.subsystem == Some(sub)).collect();
            if !mine.is_empty() {
                widgets::card(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    for notice in mine {
                        overview::alert_row(ui, notice, false);
                    }
                });
                ui.add_space(GAP);
            }
        });
        widgets::card(ui, |ui| widgets::metrics(ui, &overview::metrics(sub, settings, report)));
        ui.add_space(GAP);
        columns(ui, sub, settings, report);
        ui.add_space(GAP);
    });
}

fn header(ui: &mut egui::Ui, sub: Subsystem, settings: &mut Settings, report: Option<&PilotReport>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER_HEIGHT), Sense::hover());
    widgets::card_background(ui.painter(), rect, theme::LINE);
    let inner = rect.shrink(CARD_MARGIN);
    let mode = settings.modes.get(sub);
    overview::emblem(ui, Rect::from_min_size(inner.min, vec2(44.0, 44.0)), sub, mode);
    let switch_width = widgets::switch_width(ui);
    let switch = Rect::from_min_size(pos2(inner.right() - switch_width, inner.top() + 9.0), vec2(switch_width, 26.0));
    widgets::fixed(ui, "interrupteur", switch, |ui| {
        if let Some(mode) = widgets::mode_switch(ui, mode) {
            settings.modes.set(sub, mode);
        }
    });
    let order = Rect::from_min_max(pos2(inner.left() + 56.0, inner.top() + 9.0), pos2(switch.left() - 14.0, inner.bottom()));
    let order = widgets::fixed(ui, "ordre", order, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| overview::quick_order(ui, sub, settings, report)).inner
    });
    let right = order.map_or(switch.left(), |r| r.left()) - 14.0;
    let text = Rect::from_min_max(pos2(inner.left() + 58.0, inner.top()), pos2(right, inner.bottom()));
    widgets::fixed(ui, "titre", text, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        widgets::one_line(ui, theme::title(overview::name(sub), 20.0));
        let (state, color) = overview::state_text(mode, overview::subsystem_report(report, sub));
        widgets::one_line(ui, RichText::new(state).size(13.0).color(color));
    });
}

/// Mesures et réglages, côte à côte si la place le permet.
fn columns(ui: &mut egui::Ui, sub: Subsystem, settings: &mut Settings, report: Option<&PilotReport>) -> [Rect; 2] {
    let zones = widgets::two_columns(ui);
    let left = widgets::column(ui, ("mesures", sub.index()), zones.left(), |ui| {
        if let Some(k) = report.map(|r| &r.key).filter(|k| sub == Subsystem::Rods && cells_view::known(k)) {
            widgets::card(ui, |ui| {
                section(ui, tr!("Cellules de combustible"));
                cells_view::map(ui, k, settings.commands.rods_100_is_inserted);
            });
            ui.add_space(GAP);
        }
        widgets::card(ui, |ui| {
            section(ui, tr!("Mesures"));
            // Garde sa hauteur un moment quand le contenu rétrécit : en une colonne, les réglages
            // ne remontent pas pour redescendre aussitôt.
            steady(ui, ("page_mesures", sub.index()), |ui| match overview::subsystem_report(report, sub) {
                Some(rep) => {
                    let lines: Vec<_> = rep.lines.iter().map(|(l, v)| (l.shown().to_string(), v.shown().to_string())).collect();
                    measures(ui, sub, &lines);
                }
                None => {
                    ui.label(RichText::new(tr!("En attente des premières mesures du jeu…")).color(theme::MUTED));
                }
            });
            ui.add_space(10.0);
            section(ui, tr!("Ce que fait le pilote"));
            ui.add(egui::Label::new(RichText::new(sub.description().shown()).size(13.0).color(theme::SOFT)).wrap());
        });
    });
    let right = widgets::column(ui, ("reglages", sub.index()), zones.right(left), |ui| {
        widgets::card(ui, |ui| {
            section(ui, tr!("Réglages"));
            pilot_view::setpoints(ui, sub, settings, report);
            ui.add_space(6.0);
            egui::CollapsingHeader::new(RichText::new(tr!("Réglages avancés")).family(theme::medium()).color(theme::TEXT))
                .id_salt(("avance", sub.index()))
                .show(ui, |ui| pilot_view::advanced(ui, sub, settings));
        });
    });
    zones.finish(ui, left, right);
    [left, right]
}

pub fn section(ui: &mut egui::Ui, title: &str) {
    ui.label(theme::overline(title));
    ui.add_space(4.0);
}

/// Mesures, une par ligne : libellé à gauche, valeur à droite, séparés par un filet. Les valeurs
/// passent à la ligne dans la largeur de la carte ; chaque ligne garde sa hauteur un moment quand sa
/// valeur raccourcit, et une ligne qui disparaît laisse sa place vide un moment : rien ne saute quand
/// une valeur hésite entre une et deux lignes.
fn measures(ui: &mut egui::Ui, sub: Subsystem, lines: &[(String, String)]) {
    let rows = steady::recent_rows(ui, ("mesures", sub.index()), lines);
    let width = ui.available_width();
    let label_width = (width * 0.30).clamp(110.0, 220.0);
    let value_width = (width - label_width - 16.0).max(60.0);
    ui.spacing_mut().item_spacing = vec2(16.0, 0.0);
    let mut seen: Vec<&str> = Vec::with_capacity(rows.len());
    for (label, value) in &rows {
        // Même libellé plusieurs fois : chaque occurrence garde sa propre hauteur.
        let nth = seen.iter().filter(|l| **l == label.as_str()).count();
        if !seen.is_empty() {
            let y = ui.cursor().top();
            ui.painter().hline(ui.cursor().left()..=(ui.cursor().left() + width), y, Stroke::new(1.0, theme::LINE));
        }
        seen.push(label);
        ui.add_space(6.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(label_width, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(label_width);
                ui.add_visible(value.is_some(), egui::Label::new(RichText::new(label).size(13.0).color(theme::MUTED)).wrap());
            });
            ui.allocate_ui_with_layout(vec2(value_width, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(value_width);
                steady(ui, ("mesure", sub.index(), label.as_str(), nth), |ui| {
                    if let Some(value) = value {
                        ui.add(egui::Label::new(RichText::new(value).size(13.5).color(theme::IVORY)).wrap());
                    }
                });
            });
        });
        ui.add_space(6.0);
    }
}
