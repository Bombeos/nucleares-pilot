//! La ville n'attend pas de courant : l'API du jeu donne quand même la demande habituelle.

use super::tests::{all_auto, run};
use super::*;
use crate::control::{CoreOrder, Phase, Pilot, Settings, TurbineStep};

fn alert_seen(pilot: &Pilot, text: &str) -> bool {
    pilot.report().alerts.iter().any(|a| a.message.contains(text))
}

/// Production la plus basse et la plus haute (MW) pendant `seconds`.
fn watch(sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, seconds: f64) -> (f64, f64) {
    let mut range = (f64::INFINITY, 0.0_f64);
    run(sim, pilot, settings, seconds, 0.5, |sim, _| range = (range.0.min(sim.grid_mw()), range.1.max(sim.grid_mw())));
    range
}

/// Centrale en puissance, turbines à la synchro, et rien demandé à la ville.
fn ready_to_couple(demand: f64) -> (Sim, Settings, Pilot) {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, demand)];
    sim.city_waits = false;
    sim.turbines_stopped();
    let (settings, mut pilot) = (all_auto(), Pilot::new());
    for _ in 0..1800 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        if pilot.turbine_step(0) == TurbineStep::Synchronizing && (sim.rpm[0] - SYNC_RPM).abs() <= 5.0 {
            break;
        }
    }
    assert_eq!(pilot.turbine_step(0), TurbineStep::Synchronizing, "turbine 1 à la synchro");
    (sim, settings, pilot)
}

#[test]
fn rien_demande_a_la_ville_la_demande_affichee_est_nulle() {
    // Partie du 31/12 : cœur à 17 °C, « Demande 295 MW, écart -295 MW » en rouge, rien demandé à la ville.
    let mut sim = Sim::cold_shutdown();
    sim.demand_profile = vec![(0.0, 295.0)];
    sim.city_waits = false;
    let (mut settings, mut pilot) = (all_auto(), Pilot::new());
    run(&mut sim, &mut pilot, &settings, 5.0, 0.5, |_, _| {});
    let key = pilot.report().key;
    assert_eq!((key.demand_mw, key.shown_demand(), key.stopping()), (Some(295.0), Some(0.0), true));
    // Pendant le démarrage aussi.
    settings.rods.order(CoreOrder::Start);
    for _ in 0..1800 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        assert_eq!(pilot.report().key.shown_demand(), Some(0.0));
        if pilot.report().key.phase.phase == Phase::Startup {
            break;
        }
    }
    assert_eq!(pilot.report().key.phase.phase, Phase::Startup);
    // La ville accepte : sa demande compte à l'heure dite, même cœur froid et sans turbine couplée.
    sim.city_waits = true;
    run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
    let key = pilot.report().key;
    assert_eq!((key.phase.phase, key.shown_demand()), (Phase::Startup, Some(295.0)));
}

#[test]
fn turbine_couplee_avant_l_accord_de_la_ville_reste_au_minimum() {
    let (mut sim, settings, mut pilot) = ready_to_couple(295.0);
    run(&mut sim, &mut pilot, &settings, 5.0, 0.5, |_, _| {});
    assert!(alert_seen(&pilot, "la ville n'attend pas de courant : demande-lui le démarrage"), "{:?}", pilot.report().alerts);
    // Couplée trop tôt : tout part aux bancs de résistances, elle ne monte pas vers les 295 MW annoncés.
    sim.close_breaker(0);
    watch(&mut sim, &mut pilot, &settings, 60.0);
    let (_, high) = watch(&mut sim, &mut pilot, &settings, 300.0);
    assert_eq!(pilot.turbine_step(0), TurbineStep::Loaded);
    assert!((1.0..40.0).contains(&high), "{high:.0} MW");
    assert!(alert_seen(&pilot, "restent à leur charge minimale"), "{:?}", pilot.report().alerts);
    assert!(!alert_seen(&pilot, "Demande (") && !alert_seen(&pilot, "loin de la consigne"), "{:?}", pilot.report().alerts);
    // La ville attend du courant : la demande est suivie.
    sim.city_waits = true;
    run(&mut sim, &mut pilot, &settings, 600.0, 0.5, |_, _| {});
    let (low, _) = watch(&mut sim, &mut pilot, &settings, 120.0);
    assert!(low >= 290.0, "{low:.0} MW");
    assert_eq!(pilot.report().key.shown_demand(), Some(295.0));
    // Son réseau tombe : la production redescend, le cœur reste en puissance ; puis tout reprend.
    sim.city_waits = false;
    run(&mut sim, &mut pilot, &settings, 600.0, 0.5, |_, _| {});
    let (_, high) = watch(&mut sim, &mut pilot, &settings, 120.0);
    let key = pilot.report().key;
    assert!(high < 40.0 && key.phase.phase == Phase::Power, "{high:.0} MW, {:?}", key.phase.phase);
    sim.city_waits = true;
    run(&mut sim, &mut pilot, &settings, 600.0, 0.5, |_, _| {});
    assert!(watch(&mut sim, &mut pilot, &settings, 60.0).0 >= 290.0);
}

#[test]
fn demande_totale_sans_la_ville_ne_pousse_pas_la_production() {
    use crate::control::settings::TotalDemandMode;
    let (mut sim, mut settings, mut pilot) = ready_to_couple(100.0);
    settings.turbine.total_demand = TotalDemandMode::Forced;
    sim.total_demand_event = true;
    sim.close_breaker(0);
    let (_, high) = watch(&mut sim, &mut pilot, &settings, 400.0);
    let key = pilot.report().key;
    assert!(high < 40.0 && key.total_demand.is_none() && key.total_demand_check.is_none(), "{high:.0} MW");
}

#[test]
fn derivation_reglee_a_la_main_la_demande_reste_suivie() {
    // 10 % vers les bancs : le seuil lu ne vaut pas la demande, et 0 si rien n'est produit.
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 300.0)];
    sim.manual_divert = Some(10.0);
    let (settings, mut pilot) = (all_auto(), Pilot::new());
    run(&mut sim, &mut pilot, &settings, 600.0, 0.5, |_, _| {});
    assert!(watch(&mut sim, &mut pilot, &settings, 60.0).0 >= 295.0);
    for i in 0..LOOPS {
        sim.open_breaker(i);
    }
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert_eq!((sim.grid_mw(), pilot.report().key.shown_demand()), (0.0, Some(300.0)));
}
