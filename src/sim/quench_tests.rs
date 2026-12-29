//! Barres usées et cellule neuve (partie de l'auteur du 29/12/2026) : barres à fond, le cœur chauffe encore un
//! peu et ne passe pas sous 55 °C. Le pilote finit l'arrêt avec du bore.

use super::tests::{all_auto, relaunched, run};
use super::*;
use crate::control::{Care, CoreOrder, CoreProgram, Level, MaintenanceTarget, Mode, Pilot, Settings, StepState, Subsystem};

/// Insertion qu'il faudrait pour éteindre une cellule neuve avec les barres usées de l'auteur : elles en
/// absorbent 99 %. CORE_FACTOR 0,55 barres à fond et 1 530 ppm, comme dans son journal.
const WORN: f64 = 101.0;
const WORN_SLOPE: f64 = 0.98;
/// Barres neuves.
const NEW: f64 = 96.46;

/// Cœur et circuits comme dans la partie de l'auteur : chaleur, refroidissement et dosage du vrai jeu.
fn core(onset: f64) -> Sim {
    let mut sim = Sim::cold_shutdown().with_game_heat().with_game_cooling();
    sim.auto_couple = true;
    sim.gc.onset = onset;
    sim.gc.slope_unit = WORN_SLOPE;
    sim.boron_ppm = 1530.0;
    sim.prim_ordered = [100.0; LOOPS];
    sim.prim_speed = [100.0; LOOPS];
    sim
}

/// La même centrale en puissance.
fn producing(onset: f64) -> (Sim, Settings, Pilot) {
    let (mut settings, mut pilot) = (all_auto(), Pilot::new());
    settings.rods.target_temp = 303.0;
    let mut sim = Sim::new().with_game_heat().with_game_cooling();
    sim.auto_couple = true;
    sim.demand_profile = vec![(0.0, 150.0)];
    sim.gc.onset = onset;
    sim.gc.slope_unit = WORN_SLOPE;
    sim.boron_ppm = 1530.0;
    sim.xenon = 0.0;
    sim.set_core_temp(303.0);
    sim.set_all_rods(onset - 3.65 / WORN_SLOPE / sim.gc.chemistry(1530.0, 0.0));
    sim.gc.factor = 3.65;
    sim.power_th = 3.65 * sim.gc.mw_per_factor;
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    (sim, settings, pilot)
}

/// Cellule neuve descendue, barres à fond : le cœur est allumé et froid.
fn new_cell(onset: f64, temp: f64) -> (Sim, Settings, Pilot) {
    let mut sim = core(onset);
    sim.set_core_temp(temp);
    let (settings, mut pilot) = (all_auto(), Pilot::new());
    run(&mut sim, &mut pilot, &settings, 30.0, 0.5, |_, _| {});
    (sim, settings, pilot)
}

fn alerts(pilot: &Pilot) -> Vec<(Level, String)> {
    pilot
        .report()
        .alerts
        .iter()
        .filter(|a| a.message.contains("Cœur encore allumé barres à fond"))
        .map(|a| (a.level, a.message.french().to_string()))
        .collect()
}

/// L'alerte du cœur encore allumé contient ces mots.
#[track_caller]
fn assert_alert(pilot: &Pilot, level: Level, words: &str) {
    let alerts = alerts(pilot);
    assert!(alerts.len() == 1 && alerts[0].0 == level && alerts[0].1.contains(words), "« {words} » attendu : {alerts:?}");
}

/// Jusqu'à la fin de l'arrêt, ou `max` s : durée.
fn until_done(name: &str, sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, max: f64) -> Option<f64> {
    let start = sim.time;
    let mut next = 0.0;
    while sim.time - start < max {
        run(sim, pilot, settings, 1.0, 0.5, |_, _| {});
        let key = pilot.report().key;
        if sim.time - start >= next {
            next += 300.0;
            eprintln!(
                "{name} {:5.0} s : {:?}, cœur {:.1} °C, chaleur {:.3}, bore {:.0} ppm, {:?}",
                sim.time - start, key.core_program, sim.core_temp, sim.gc.factor, sim.boron_ppm, key.still_lit
            );
        }
        if key.core_program == Some(CoreProgram::Shutdown) && key.core_cold == Some(true) {
            eprintln!("{name} : fini en {:.0} s, cœur {:.1} °C, bore {:.0} ppm", sim.time - start, sim.core_temp, sim.boron_ppm);
            return Some(sim.time - start);
        }
    }
    None
}

#[test]
fn le_bore_finit_l_arret_des_barres_usees() {
    let (mut sim, mut settings, mut pilot) = producing(WORN);
    settings.rods.order(CoreOrder::Stop);
    let before = sim.boron_ppm;
    let (mut warned, mut step) = (false, false);
    let start = sim.time;
    while pilot.report().key.core_program != Some(CoreProgram::Shutdown) {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let report = pilot.report();
        warned |= alerts(&pilot).iter().any(|(level, text)| *level == Level::Warning && text.contains("le pilote ajoute du bore"));
        step |= report.subsystems.iter().flat_map(|r| &r.lines).any(|(_, text)| text.contains("il faut du bore pour finir l'arrêt"));
        assert!(sim.time - start < 3600.0, "{:.1} °C, {:.0} ppm", sim.core_temp, sim.boron_ppm);
    }
    eprintln!("arrêt en {:.0} s : bore {before:.0} → {:.0} ppm, chaleur {:.3}, {:.1} °C", sim.time - start, sim.boron_ppm, sim.gc.factor, sim.core_temp);
    assert!(warned && step, "le joueur est prévenu, et c'est une étape de l'arrêt");
    assert!(sim.core_temp < 55.0 && sim.gc.factor > 0.0);
    assert!((2200.0..2600.0).contains(&sim.boron_ppm), "juste assez de bore : {:.0} ppm", sim.boron_ppm);
    assert!(pilot.report().alerts.iter().any(|a| a.message.contains("Arrêt à froid terminé") && a.message.contains("tenu froid par le bore")));

    // Il reste froid, avec quelques doses de plus à mesure que le xénon s'en va.
    run(&mut sim, &mut pilot, &settings, 7200.0, 0.5, |sim, _| assert!(sim.core_temp < 55.0));
    assert!(sim.boron_ppm < 2600.0, "{:.0} ppm", sim.boron_ppm);
    assert_alert(&pilot, Level::Info, "assez peu pour rester froid");
    assert_eq!(pilot.report().key.core_cold, Some(true));

    // Le redémarrage marche comme d'habitude.
    settings.rods.order(CoreOrder::Start);
    run(&mut sim, &mut pilot, &settings, 1500.0, 0.5, |_, _| {});
    assert_eq!(pilot.report().key.core_program, Some(CoreProgram::Run));
    assert!((sim.core_temp - 303.0).abs() < 5.0 && sim.grid_mw() > 140.0, "{:.0} °C, {:.0} MW", sim.core_temp, sim.grid_mw());
}

#[test]
fn des_barres_neuves_ne_changent_rien_a_l_arret() {
    let (mut sim, mut settings, mut pilot) = producing(NEW);
    settings.rods.order(CoreOrder::Stop);
    let dose = until_done("neuves", &mut sim, &mut pilot, &settings, 3600.0).map(|_| sim.boron_ppm);
    assert!(dose.is_some_and(|ppm| ppm < 2000.0), "{dose:?}");
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert_eq!((alerts(&pilot), pilot.report().key.still_lit), (Vec::new(), None));
    assert!(pilot.report().alerts.iter().any(|a| a.message.contains("tu peux maintenant les éteindre")));
}

#[test]
fn sans_le_bore_l_arret_ne_finit_pas_et_le_dit() {
    // Bore sur OFF, dose à l'arrêt décochée, maximum trop bas : le pilote respecte le réglage et dit quoi faire.
    std::thread::scope(|scope| {
        for (name, words) in [("OFF", "n'est pas en AUTO"), ("décochée", "décoché la dose à l'arrêt"), ("maximum", "ne suffira pas")] {
            scope.spawn(move || {
                let (mut sim, mut settings, mut pilot) = producing(WORN);
                match name {
                    "OFF" => settings.modes.set(Subsystem::Boron, Mode::Manual),
                    "décochée" => settings.boron.shutdown_boration = false,
                    _ => settings.boron.max_ppm = 1700.0,
                }
                settings.rods.order(CoreOrder::Stop);
                assert_eq!(until_done(name, &mut sim, &mut pilot, &settings, 3600.0), None);
                assert!(sim.boron_ppm < 1750.0, "{:.0} ppm", sim.boron_ppm);
                assert!((55.0..65.0).contains(&sim.core_temp), "{name} : {:.1} °C", sim.core_temp);
                assert_alert(&pilot, Level::Warning, words);
                assert_eq!(pilot.report().key.still_lit.unwrap().care, Care::Player);
                // Le conseil suivi, l'arrêt se finit.
                match name {
                    "OFF" => settings.modes.set(Subsystem::Boron, Mode::Auto),
                    "décochée" => settings.boron.shutdown_boration = true,
                    _ => settings.boron.max_ppm = 3000.0,
                }
                assert!(until_done(name, &mut sim, &mut pilot, &settings, 1800.0).is_some());
            });
        }
        // Le joueur injecte lui-même la concentration conseillée : l'arrêt se finit aussi.
        scope.spawn(|| {
            let (mut sim, mut settings, mut pilot) = producing(WORN);
            settings.modes.set(Subsystem::Boron, Mode::Manual);
            settings.rods.order(CoreOrder::Stop);
            run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |_, _| {});
            sim.boron_ppm = pilot.report().key.still_lit.unwrap().ppm_goal.unwrap() + 1.0;
            assert!(until_done("à la main", &mut sim, &mut pilot, &settings, 1800.0).is_some());
        });
    });
}

#[test]
fn une_dose_reglee_a_la_main_est_depassee_juste_ce_qu_il_faut() {
    let (mut sim, mut settings, mut pilot) = producing(WORN);
    settings.boron.auto_level = false;
    settings.boron.shutdown_ppm = 700.0;
    settings.rods.order(CoreOrder::Stop);
    assert!(until_done("dose fixe", &mut sim, &mut pilot, &settings, 3600.0).is_some());
    assert!((2200.0..2600.0).contains(&sim.boron_ppm), "{:.0} ppm", sim.boron_ppm);
}

/// Matin du 29/12 : cellule neuve descendue, le cœur chauffe barres à fond, puis l'arrêt est demandé alors
/// que le jeu le dit encore froid.
#[test]
fn cellule_neuve_qui_chauffe_barres_a_fond() {
    let (mut sim, mut settings, mut pilot) = new_cell(WORN, 34.0);
    let ppm = sim.boron_ppm;
    let key = pilot.report().key;
    assert_eq!((key.core_program, key.core_cold), (Some(CoreProgram::Shutdown), Some(false)), "froid, mais il se réchauffe");
    assert_alert(&pilot, Level::Warning, "Appuie sur « Refroidir le cœur »");
    // Sans ordre, le pilote prévient et n'ajoute rien.
    while sim.core_temp < 47.0 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        assert!(sim.time < 1800.0, "{:.1} °C", sim.core_temp);
    }
    assert!((sim.boron_ppm - ppm).abs() < 60.0, "{ppm:.0} → {:.0} ppm", sim.boron_ppm);

    settings.rods.order(CoreOrder::Stop);
    run(&mut sim, &mut pilot, &settings, 5.0, 0.5, |_, _| {});
    assert_eq!(pilot.report().key.core_program, Some(CoreProgram::Cooldown), "l'arrêt n'est pas fini");
    assert!(until_done("cellule neuve", &mut sim, &mut pilot, &settings, 1800.0).is_some());
    run(&mut sim, &mut pilot, &settings, 7200.0, 0.5, |sim, _| assert!(sim.core_temp < 55.0));

    // La cellule remontée, il n'y a plus rien à dire.
    sim.bays[0] = 2;
    run(&mut sim, &mut pilot, &settings, 30.0, 0.5, |_, _| {});
    assert_eq!((alerts(&pilot), pilot.report().key.still_lit), (Vec::new(), None));
}

#[test]
fn coeur_sur_off_ou_garde_chaud_le_pilote_previent_seulement() {
    let (mut sim, mut settings, mut pilot) = new_cell(WORN, 40.0);
    settings.modes.set(Subsystem::Rods, Mode::Manual);
    let ppm = sim.boron_ppm;
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    assert_alert(&pilot, Level::Warning, "Mets le cœur en AUTO");
    assert!((sim.boron_ppm - ppm).abs() < 60.0);
    // En ESSAI, le cœur ne fait pas doser pour de vrai.
    settings.modes.set(Subsystem::Rods, Mode::Trial);
    settings.rods.order(CoreOrder::Stop);
    run(&mut sim, &mut pilot, &settings, 10.0, 0.5, |_, _| {});
    settings.rods.order(CoreOrder::Stop);
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    assert!((sim.boron_ppm - ppm).abs() < 60.0, "{ppm:.0} → {:.0} ppm", sim.boron_ppm);

    // « Arrêter de refroidir » arrête aussi le bore.
    settings.modes.set(Subsystem::Rods, Mode::Auto);
    run(&mut sim, &mut pilot, &settings, 5.0, 0.5, |_, _| {});
    settings.rods.order(CoreOrder::Stop);
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert!(sim.dosage_rate > 0.0);
    assert_alert(&pilot, Level::Warning, "le pilote ajoute du bore");
    settings.rods.order(CoreOrder::KeepHot);
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert_eq!((sim.dosage_rate, pilot.report().key.core_program), (0.0, Some(CoreProgram::Shutdown)));
}

/// Le xénon et l'iode freinent le cœur au moment de l'arrêt, puis s'en vont en quelques jours de jeu.
#[test]
fn le_coeur_reste_froid_quand_le_xenon_s_en_va() {
    let (mut sim, mut settings, mut pilot) = producing(WORN);
    sim = sim.with_game_poison(50.0, 40.0);
    settings.rods.order(CoreOrder::Stop);
    assert!(until_done("xénon", &mut sim, &mut pilot, &settings, 3600.0).is_some());
    let (ppm, mut hottest) = (sim.boron_ppm, 0.0f64);
    for _ in 0..60 {
        run(&mut sim, &mut pilot, &settings, 60.0 * GAME_MINUTE_S, 1.0, |sim, _| hottest = hottest.max(sim.core_temp));
        sim.fuel[0] = 100.0; // une cellule qui s'use finirait par s'éteindre toute seule
    }
    eprintln!("60 h plus tard : xénon {:.1} %, bore {ppm:.0} → {:.0} ppm, {hottest:.1} °C au plus", sim.xenon_pct(), sim.boron_ppm);
    assert!(sim.xenon_pct() < 10.0 && sim.boron_ppm > ppm + 200.0);
    assert!(hottest < 55.0, "{hottest:.1} °C");
    assert_eq!(pilot.report().key.core_program, Some(CoreProgram::Shutdown));
}

/// Un cœur qui perd moins de chaleur que prévu : la chaleur visée d'abord est trop haute, le pilote la baisse
/// jusqu'à ce qu'il devienne froid.
#[test]
fn le_bore_va_plus_loin_quand_le_coeur_refroidit_mal() {
    let (mut sim, mut settings, mut pilot) = new_cell(WORN, 60.0);
    sim.passive_loss = PASSIVE_LOSS / 2.0;
    let first = pilot.report().key.still_lit.unwrap().goal;
    settings.rods.order(CoreOrder::Stop);
    let done = until_done("refroidit mal", &mut sim, &mut pilot, &settings, 3600.0);
    let goal = pilot.report().key.still_lit.map(|lit| lit.goal);
    eprintln!("refroidit mal : {done:?} s, chaleur visée {first:.3} → {goal:?}");
    assert!(done.is_some() && goal.is_some_and(|goal| goal < first));
    run(&mut sim, &mut pilot, &settings, 3600.0, 0.5, |_, _| {});
    assert!(sim.core_temp < 55.0 && pilot.report().key.core_program == Some(CoreProgram::Shutdown), "{:.1} °C", sim.core_temp);

    // Difficulté Avancée, 100 fois moins : le bore va à son maximum, et le joueur sait que ça ne suffit pas.
    let (mut sim, mut settings, mut pilot) = new_cell(WORN, 60.0);
    sim.passive_loss = PASSIVE_LOSS / 100.0;
    settings.rods.order(CoreOrder::Stop);
    assert_eq!(until_done("Avancée", &mut sim, &mut pilot, &settings, 1800.0), None);
    assert!((2960.0..3060.0).contains(&sim.boron_ppm), "{:.0} ppm", sim.boron_ppm);
    assert_alert(&pilot, Level::Warning, "ne suffira pas");
}

#[test]
fn cellule_sans_barres_le_bore_monte_au_maximum_et_ne_suffit_pas() {
    let mut sim = core(NEW).with_cells(&[100.0, 100.0]);
    sim.more_rods[1] = None;
    let (mut settings, mut pilot) = (all_auto(), Pilot::new());
    settings.rods.order(CoreOrder::Stop);
    run(&mut sim, &mut pilot, &settings, 5.0, 0.5, |_, _| {});
    settings.rods.order(CoreOrder::Stop);
    run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |_, _| {});
    eprintln!("{:.0} ppm, {:.0} °C, chaleur {:.2}", sim.boron_ppm, sim.core_temp, sim.gc.factor);
    assert!((2960.0..3060.0).contains(&sim.boron_ppm), "{:.0} ppm", sim.boron_ppm);
    assert_alert(&pilot, Level::Warning, "ne suffira pas");
    assert!(!alerts(&pilot)[0].1.contains("usées"), "la cause est dite par l'alerte de la cellule sans barres");
}

#[test]
fn maintenance_d_un_coeur_tenu_froid_par_le_bore() {
    let (mut sim, mut settings, mut pilot) = new_cell(WORN, 60.0);
    settings.enter_maintenance(MaintenanceTarget::Plant);
    assert!(until_done("maintenance", &mut sim, &mut pilot, &settings, 3600.0).is_some());
    run(&mut sim, &mut pilot, &settings, 5.0, 0.5, |_, _| {});
    let step = &pilot.report().maintenance.steps[0];
    assert!(matches!(&step.state, StepState::Player(what) if what.contains("remonte sa cellule")), "{:?}", step.state);
    // La cellule remontée, la maintenance continue.
    sim.mode_shutdown = true;
    sim.bays[0] = 2;
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    assert_eq!(pilot.report().maintenance.steps[0].state, StepState::Done);
}

#[test]
fn le_bore_continue_apres_une_mise_a_jour() {
    let (mut sim, mut settings, mut pilot) = new_cell(WORN, 60.0);
    settings.rods.order(CoreOrder::Stop);
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    let (mut pilot, settings) = relaunched(&mut pilot, &mut sim, &settings);
    assert!(until_done("mise à jour", &mut sim, &mut pilot, &settings, 1800.0).is_some());
    assert!(sim.boron_ppm > 2200.0);
}
