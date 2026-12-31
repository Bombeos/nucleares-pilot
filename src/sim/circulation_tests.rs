//! Pompe de circulation du condenseur face au faux jeu : même débit quelle que soit la pompe, jamais au-delà de sa
//! tuyauterie, et un condenseur aussi froid.

use super::core_target_tests::one_turbine;
use super::tests::{all_auto, producing_with_game_cooling, run, run_at_speed};
use super::*;
use crate::control::settings::{Adapt, Adaptation, CoreOrder, TotalDemandMode};
use crate::control::{CoreProgram, Pilot, Settings, Subsystem};

/// Une turbine en production, avec une pompe `factor` fois plus forte que celle d'origine. (Le condenseur du faux jeu
/// chauffe plus que le vrai : avec trois circuits, 33 % ne lui suffisent plus.)
fn producing(factor: f64) -> (Sim, Settings, Pilot) {
    let (mut sim, settings, mut pilot) = one_turbine(100.0);
    sim.upgrades.circulation_pump = factor;
    run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |_, _| {});
    (sim, settings, pilot)
}

/// La plus haute température du condenseur, les vitesses demandées à la pompe (la plus basse, la plus haute) et les
/// changements d'ordre, `seconds` s de jeu en ×4.
fn watch(sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, seconds: f64) -> (f64, (f64, f64), u32) {
    let (mut hottest, mut speeds, mut last, mut orders) = (0.0_f64, (1e9_f64, 0.0_f64), sim.circ_ordered, 0);
    run_at_speed(sim, pilot, settings, seconds, 0.65, 4.0, |sim| {
        hottest = hottest.max(sim.cond_temp);
        speeds = (speeds.0.min(sim.circ_ordered), speeds.1.max(sim.circ_ordered));
        orders += u32::from((sim.circ_ordered - last).abs() > 0.1);
        last = sim.circ_ordered;
    });
    eprintln!("condenseur {hottest:.1} °C au plus, pompe {speeds:.0?} %, {orders} ordres · {}", line(pilot, "Ordre circulation"));
    (hottest, speeds, orders)
}

fn line(pilot: &Pilot, label: &str) -> String {
    let report = pilot.report();
    let card = report.subsystems.iter().find(|r| r.subsystem == Subsystem::Condenser).unwrap();
    card.lines.iter().find(|(l, _)| l == label).map(|(_, v)| v.to_string()).unwrap_or_default()
}

#[test]
fn une_pompe_plus_forte_tourne_moins_vite_pour_un_condenseur_aussi_froid() {
    let mut coldest = None;
    // Classes A, B, B améliorée à fond et C améliorée à fond.
    for (factor, lowest) in [(1.0, 33.0), (1.5, 22.0), (2.25, 15.0), (4.5, 10.0)] {
        let (mut sim, settings, mut pilot) = producing(factor);
        let (hottest, speeds, _) = watch(&mut sim, &mut pilot, &settings, 900.0);
        let original = *coldest.get_or_insert(hottest);
        assert!((speeds.0 - lowest).abs() < 0.6, "×{factor} : {speeds:?}");
        assert!(speeds.1 <= (100.0 / factor).ceil(), "×{factor}, pas plus que la tuyauterie : {speeds:?}");
        assert!(hottest < original + 1.0 && hottest < settings.condenser.temp_target + 2.0, "×{factor} : {hottest:.1} °C");
    }
}

#[test]
fn la_plus_grosse_pompe_accelere_quand_le_condenseur_chauffe() {
    let mut settings = all_auto();
    settings.turbine.total_demand = TotalDemandMode::Forced;
    let (mut sim, mut pilot) = (Sim::new(), Pilot::new());
    sim.upgrades.circulation_pump = 4.5;
    sim.auto_couple = true;
    run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |_, _| {});
    let (hottest, speeds, _) = watch(&mut sim, &mut pilot, &settings, 900.0);
    let (_, _, orders) = watch(&mut sim, &mut pilot, &settings, 600.0);
    assert!(speeds.1 > 10.5 && speeds.1 <= 23.0, "{speeds:?}");
    assert!(hottest < settings.condenser.temp_target + 3.0 && orders < 60, "{hottest:.1} °C, {orders} ordres");
}

#[test]
fn au_demarrage_la_vitesse_de_la_procedure_du_jeu() {
    let settings = all_auto();
    let (mut sim, mut pilot) = (Sim::cold_shutdown(), Pilot::new());
    sim.upgrades.circulation_pump = 1.5;
    sim.player_starts_loop(0);
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    assert!(sim.circ_switch && (sim.circ_ordered - 33.0).abs() < 0.6, "{:.1} %", sim.circ_ordered);
}

#[test]
fn coeur_a_refroidir_pas_plus_vite_que_la_tuyauterie() {
    let (mut sim, mut settings, mut pilot) = producing_with_game_cooling();
    sim.upgrades.circulation_pump = 1.5;
    // Pompe abîmée : elle ne tourne qu'à 90 % de ce qu'on lui demande.
    sim.wear = [(Part::CirculationPump, (90.0, 20.0))].into();
    settings.rods.order(CoreOrder::Stop);
    let mut fastest: f64 = 0.0;
    for _ in 0..3600 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let program = pilot.report().key.core_program;
        if program == Some(CoreProgram::Cooldown) {
            fastest = fastest.max(sim.circ_ordered);
            if fastest > 74.9 && sim.time % 60.0 < 1.0 {
                break;
            }
        }
    }
    // 60 000 L/min pour une pompe de 90 000 à 90 % : 74,1 %.
    assert!((fastest - 75.0).abs() < 0.1, "{fastest:.1} %");
    assert!(line(&pilot, "Ordre circulation").contains("75 % pour refroidir le cœur (au-delà"), "{}", line(&pilot, "Ordre circulation"));
}

#[test]
fn pompe_remplacee_en_production_puis_ameliorations_ignorees() {
    let (mut sim, mut settings, mut pilot) = producing(1.0);
    assert_eq!(pilot.component_factors().circulation, 1.0);
    sim.upgrades.circulation_pump = 1.5;
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert_eq!(pilot.component_factors().circulation, 1.5);
    assert!((sim.circ_ordered - 22.0).abs() < 0.6, "{:.1} %", sim.circ_ordered);
    let told = pilot.report().alerts.iter().any(|a| a.message.contains("capacité 60000 → 90000 L/min"));
    assert!(told, "{:?}", pilot.report().alerts);
    assert!(line(&pilot, "Pompe de circulation").contains("L/min"), "{}", line(&pilot, "Pompe de circulation"));
    // « ignoré » : comme avant. « à la main » : le facteur du joueur.
    settings.components.circulation.mode = Adapt::Off;
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert!((sim.circ_ordered - 33.0).abs() < 0.6, "{:.1} %", sim.circ_ordered);
    settings.components.circulation = Adaptation { mode: Adapt::Manual, factor: 1.2 };
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert!((sim.circ_ordered - 28.0).abs() < 0.6, "{:.1} %", sim.circ_ordered);
}
