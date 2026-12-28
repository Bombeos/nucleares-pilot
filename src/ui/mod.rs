//! Interface graphique (egui, thème sombre).
//!
//! - [`app`] : la fenêtre, avec son menu à gauche et sa barre du haut (phase, modes, « Tout sur OFF ») ;
//! - [`overview`] : page « Vue d'ensemble », tout ce qui se surveille d'un coup d'œil ;
//! - [`element_view`] : page d'un élément de la centrale, mesures détaillées et réglages ;
//! - [`cells_view`] : carte des cellules de combustible, sur la page du cœur ;
//! - [`pilot_view`] : les réglages eux-mêmes, les outils et la page « Commandes » ;
//! - [`maintenance_view`] : page « Maintenance », de l'arrêt de la centrale à sa remise en service ;
//! - [`widgets`], [`trend`], [`icons`], [`theme`] : instruments, courbe, pictogrammes, couleurs et polices ;
//! - [`steady`] : zones dont la hauteur ne saute pas.

mod app;
mod cells_view;
mod close_view;
mod element_view;
mod icons;
mod maintenance_view;
mod overview;
mod pilot_view;
mod steady;
mod theme;
mod trend;
mod update_view;
mod widgets;

pub use app::PilotApp;

/// Rapport du faux jeu après 20 s, bancs de résistances restés débranchés (lignes longues sur la
/// page du poste électrique, comme chez l'auteur le 18/12).
#[cfg(test)]
fn sample_report(settings: &crate::control::Settings) -> crate::control::PilotReport {
    let mut sim = crate::sim::Sim::new();
    if let Some(banks) = sim.banks.as_mut() {
        banks.linked = [false; crate::control::plant::BANKS];
    }
    let mut pilot = crate::control::Pilot::new();
    for _ in 0..40 {
        let values = sim.values();
        pilot.set_valves(sim.panel());
        let _ = pilot.step(&values, settings, 0.5);
        sim.step(0.5);
    }
    pilot.report()
}
