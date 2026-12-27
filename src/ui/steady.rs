//! Zones à hauteur stable, pour que l'écran ne saute pas quand les valeurs bougent.
//!
//! Quand un texte change de longueur (valeur qui passe d'une à deux lignes, ligne de mesure ou
//! alerte qui apparaît puis disparaît), la place qu'il prenait est gardée un moment au lieu de se
//! libérer aussitôt : sans cela, tout ce qui est dessous remonte et redescend plusieurs fois par
//! seconde.
//!
//! - Le contenu grandit : la zone suit tout de suite (rien n'est coupé ni recouvert).
//! - Il rétrécit : la zone garde sa hauteur jusqu'à ce qu'il soit resté plus petit [`HOLD_S`] s de
//!   suite. Un texte qui hésite entre une et deux lignes reste donc sur deux lignes.
//! - Clic, touche du clavier ou fenêtre redimensionnée : tout se resserre aussitôt (un changement
//!   voulu, comme décocher une option qui masque des lignes, se voit tout de suite).

use std::fmt::Debug;
use std::hash::Hash;
use std::time::Duration;

use eframe::egui;

/// Temps (s) pendant lequel une zone garde sa place après que son contenu a rétréci.
pub const HOLD_S: f64 = 10.0;
/// Après un clic, une touche ou un changement de largeur de la fenêtre, temps (s) pendant lequel
/// les zones se resserrent sans attendre.
const RELEASE_S: f64 = 0.5;

/// Hauteur gardée d'une zone.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Held {
    height: f32,
    /// Depuis quand (s, horloge d'egui) le contenu est plus petit que la hauteur gardée.
    smaller_since: Option<f64>,
}

/// Hauteur à garder, d'après la précédente et celle du contenu à cet affichage.
fn settle(previous: Option<Held>, natural: f32, now: f64, release: bool) -> Held {
    let fresh = Held { height: natural, smaller_since: None };
    let Some(p) = previous else { return fresh };
    if release || natural >= p.height - 0.5 {
        return fresh;
    }
    let since = p.smaller_since.unwrap_or(now);
    if now - since >= HOLD_S { fresh } else { Held { height: p.height, smaller_since: Some(since) } }
}

/// Dernière action du joueur et largeur de la fenêtre, communes à toutes les zones.
#[derive(Debug, Clone, Copy)]
struct Release {
    last: f64,
    window_width: Option<f32>,
}

/// Horloge d'egui (s), et vrai si les zones doivent se resserrer sans attendre : le joueur vient
/// de cliquer ou de taper, ou la fenêtre vient de changer de largeur.
fn clock(ui: &egui::Ui) -> (f64, bool) {
    let id = egui::Id::unique("hauteurs_stables_derniere_action");
    let (now, acted) = ui.input(|i| {
        let acted = i.pointer.any_pressed()
            || i.pointer.any_released()
            || i.events.iter().any(|e| matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Paste(_)));
        (i.time, acted)
    });
    let window_width = ui.ctx().content_rect().width();
    let mut state: Release = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(Release { last: f64::NEG_INFINITY, window_width: None });
    // Premier affichage ou fenêtre élargie/rétrécie : tout part de zéro.
    if acted || state.window_width.is_none_or(|w| (w - window_width).abs() > 0.5) {
        state.last = now;
    }
    state.window_width = Some(window_width);
    ui.ctx().data_mut(|d| d.insert_temp(id, state));
    (now, now - state.last <= RELEASE_S)
}

/// Total (px) de la place gardée par toutes les zones depuis le lancement : la différence avant et
/// après un contenu donne la place gardée à l'intérieur.
fn added_id() -> egui::Id {
    egui::Id::unique("hauteurs_stables_place_gardee")
}

fn added_before_or_now(d: &egui::util::IdTypeMap) -> f64 {
    d.get_temp(added_id()).unwrap_or(0.0)
}

fn added(ui: &egui::Ui) -> f64 {
    ui.ctx().data(added_before_or_now)
}

/// Vrai pour un affichage qui ne compte pas (passe de mesure d'egui, image redessinée aussitôt) :
/// on n'y mémorise rien, ses hauteurs ne sont pas celles de l'écran.
fn provisional(ui: &egui::Ui) -> bool {
    ui.is_sizing_pass() || ui.ctx().will_discard()
}

/// Dessine `add` dans une zone dont la hauteur ne rétrécit pas aussitôt (voir le module).
///
/// `key` identifie la zone dans toute la fenêtre (la même d'un affichage à l'autre). Dans une
/// disposition horizontale (case de grille, rangée), la zone est une colonne calée en haut.
pub fn steady<R>(ui: &mut egui::Ui, key: impl Hash + Debug, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let id = egui::Id::unique(("hauteur_stable", key));
    let layout = if ui.layout().is_vertical() { *ui.layout() } else { egui::Layout::top_down(egui::Align::Min) };
    ui.scope_builder(egui::UiBuilder::new().layout(layout), |ui| {
        let top = ui.max_rect().top();
        let added_before = added(ui);
        let inner = add(ui);
        let measured = (ui.min_rect().bottom() - top).max(0.0);
        // Hauteur du contenu lui-même, sans la place gardée par les zones qu'il contient : sinon
        // une carte attendrait que ses lignes se resserrent pour commencer à attendre à son tour.
        let natural = (measured - (added(ui) - added_before) as f32).max(0.0);
        let previous: Option<Held> = ui.ctx().data(|d| d.get_temp(id));
        let held = if provisional(ui) {
            previous.unwrap_or(Held { height: natural, smaller_since: None })
        } else {
            let (now, release) = clock(ui);
            let held = settle(previous, natural, now, release);
            if let Some(since) = held.smaller_since {
                ui.ctx().request_repaint_after(Duration::from_secs_f64((since + HOLD_S - now).max(0.0) + 0.05));
            }
            ui.ctx().data_mut(|d| d.insert_temp(id, held));
            held
        };
        if held.height > measured {
            ui.expand_to_include_y(top + held.height);
            ui.ctx().data_mut(|d| d.insert_temp(added_id(), added_before_or_now(d) + f64::from(held.height - measured)));
        }
        inner
    })
    .inner
}

/// Lignes « libellé : valeur » à afficher : celles reçues, plus celles disparues depuis moins de
/// [`HOLD_S`] s, gardées à leur place avec une valeur `None` (ligne laissée vide). Une ligne qui
/// apparaît et disparaît sans arrêt ne fait donc plus monter et descendre les suivantes.
pub fn recent_rows(ui: &egui::Ui, key: impl Hash + Debug, lines: &[(String, String)]) -> Vec<(String, Option<String>)> {
    if provisional(ui) {
        return lines.iter().map(|(l, v)| (l.clone(), Some(v.clone()))).collect();
    }
    let id = egui::Id::unique(("lignes_stables", key));
    let (now, release) = clock(ui);
    let mut rows: Vec<(String, Option<String>, f64)> = lines.iter().map(|(l, v)| (l.clone(), Some(v.clone()), now)).collect();
    let previous: Vec<(String, f64)> = if release { Vec::new() } else { ui.ctx().data(|d| d.get_temp(id)).unwrap_or_default() };
    // Chaque ligne disparue revient juste après celle qui la précédait.
    let mut anchor: Option<usize> = None;
    let mut oldest: Option<f64> = None;
    for (label, seen) in previous {
        if let Some(i) = rows.iter().position(|r| r.0 == label) {
            anchor = Some(i);
        } else if now - seen < HOLD_S {
            let at = anchor.map_or(0, |i| i + 1);
            rows.insert(at, (label, None, seen));
            anchor = Some(at);
            oldest = Some(oldest.map_or(seen, |o: f64| o.min(seen)));
        }
    }
    if let Some(seen) = oldest {
        ui.ctx().request_repaint_after(Duration::from_secs_f64((seen + HOLD_S - now).max(0.0) + 0.05));
    }
    let memory: Vec<(String, f64)> = rows.iter().map(|(l, _, seen)| (l.clone(), *seen)).collect();
    ui.ctx().data_mut(|d| d.insert_temp(id, memory));
    rows.into_iter().map(|(l, v, _)| (l, v)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grandit_aussitot_retrecit_apres_le_delai() {
        let one = settle(None, 20.0, 0.0, false);
        assert_eq!(one.height, 20.0);
        // Passe sur deux lignes : suit aussitôt.
        let two = settle(Some(one), 40.0, 0.1, false);
        assert_eq!(two, Held { height: 40.0, smaller_since: None });
        // Repasse sur une ligne : la place est gardée…
        let back = settle(Some(two), 20.0, 0.2, false);
        assert_eq!(back, Held { height: 40.0, smaller_since: Some(0.2) });
        let still = settle(Some(back), 20.0, 0.2 + HOLD_S - 0.1, false);
        assert_eq!(still.height, 40.0);
        // … et la revoilà sur deux lignes : le délai repart de zéro.
        let again = settle(Some(still), 40.0, 5.0, false);
        assert_eq!(again, Held { height: 40.0, smaller_since: None });
        // Restée plus petite tout le délai : la zone se resserre.
        let shrunk = settle(Some(back), 20.0, 0.2 + HOLD_S, false);
        assert_eq!(shrunk, Held { height: 20.0, smaller_since: None });
        // Après un clic : tout de suite.
        assert_eq!(settle(Some(two), 20.0, 0.3, true).height, 20.0);
    }
}
