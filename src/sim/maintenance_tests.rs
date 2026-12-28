//! Mode maintenance face au faux jeu : la centrale entière, un circuit, les options et le retour.

use super::tests::{all_auto, relaunched, run};
use super::*;
use crate::control::maintenance::{Job, MaintenanceReport, Stage, StepState};
use crate::control::{Level, LoopState, MaintenanceTarget, Mode, Pilot, Settings, Subsystem};

/// Une lecture toutes les 0,5 s ; s'arrête dès que `until` est vrai, au plus tard après `seconds`.
fn wait(sim: &mut Sim, pilot: &mut Pilot, s: &Settings, seconds: f64, mut until: impl FnMut(&Sim, &MaintenanceReport) -> bool) -> bool {
    for _ in 0..(seconds / 0.5) as usize {
        run(sim, pilot, s, 0.5, 0.5, |_, _| {});
        if until(sim, &pilot.report().maintenance) {
            return true;
        }
    }
    false
}

/// Centrale arrêtée et froide, pompes primaires en marche, comme à la fin de l'arrêt du cœur.
fn stopped_plant() -> (Sim, Pilot, Settings) {
    let (mut sim, mut pilot, settings) = (Sim::cold_shutdown().with_cells(&[90.0, 85.0, 80.0]), Pilot::new(), all_auto());
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    (sim, pilot, settings)
}

fn missing(report: &MaintenanceReport, name: &str) -> Option<String> {
    let row = report.rows.iter().find(|r| r.name.french() == name).unwrap_or_else(|| panic!("{name} absent du tableau"));
    row.missing.as_ref().map(|why| why.french().to_string())
}

/// Tout ce que le jeu exige pour réparer n'importe quel composant commandé par l'API.
fn assert_repairable(sim: &Sim) {
    assert!(sim.mode_shutdown && sim.rods_pos > 99.0 && sim.core_temp < 55.0);
    assert!(sim.prim_speed.iter().chain(&sim.sec_speed).chain([&sim.circ_speed]).all(|x| *x < 0.5), "pompes en marche");
    assert!(sim.sg_feed.iter().chain(&sim.core_outlet).all(|v| v.position < 0.5), "vannes des GV ouvertes");
    assert!(sim.mscv.iter().chain(&sim.bypass).all(|x| *x < 1.0));
    assert!(!sim.vacuum_pump && !sim.makeup && !sim.circ_switch);
    assert_eq!((sim.ejector_startup, sim.ejector_operational), (0.0, 0.0));
    let banks = sim.banks.as_ref().unwrap();
    assert!((0..BANKS).all(|i| !banks.connected(i)));
}

#[test]
fn centrale_en_maintenance_puis_remise_en_service() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |_, r| r.ready), "{:?}", pilot.report().maintenance.steps);
    assert_repairable(&sim);
    // Sans option : ni pression, ni eau des GV, ni combustible touchés.
    assert!(sim.pz_pressure > 100.0 && sim.sg_liquid.iter().all(|l| *l > 30_000.0));
    assert_eq!(sim.bays, [1, 1, 1, 0, 0, 0, 0, 0, 0]);
    let report = pilot.report();
    for sub in Subsystem::ALL {
        let state = &report.subsystems.iter().find(|r| r.subsystem == sub).unwrap().state;
        assert_eq!(matches!(state, LoopState::Held(_)), sub != Subsystem::Safety, "{sub:?} : {state:?}");
    }
    for name in ["Cœur", "Pompe primaire 2", "GV 1", "Turbine 3", "Alternateur 1", "Condenseur", "Pompe à vide", "Banc de résistances 4"] {
        assert_eq!(missing(&report.maintenance, name), None, "{name}");
    }
    assert!(missing(&report.maintenance, "Transformateur 1").is_some());

    // Tenue dans la durée, sans rien renvoyer.
    let sent = run(&mut sim, &mut pilot, &s, 900.0, 0.5, |sim, _| assert_repairable(sim));
    assert_eq!(sent, 0);

    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 400.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    assert!(!sim.mode_shutdown && sim.prim_speed.iter().all(|x| *x > 45.0));
    assert!(sim.sg_feed.iter().chain(&sim.core_outlet).all(|v| v.position > 99.0));
    let banks = sim.banks.as_ref().unwrap();
    assert!((0..BANKS).all(|i| banks.connected(i)));
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    assert!(pilot.is_engaged(Subsystem::Condenser) && sim.circ_switch, "le condenseur est de nouveau conduit");
    assert!(sim.rods_pos > 99.0, "le redémarrage reste au joueur");
}

/// Un élément relancé pendant la maintenance ferait échouer la réparation : il est arrêté de nouveau.
#[test]
fn ce_qui_est_arrete_reste_arrete() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |_, r| r.ready));
    sim.prim_ordered[1] = 40.0;
    sim.core_outlet[0].actuator = "OPEN";
    sim.vacuum_pump = true;
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    assert_repairable(&sim);
    assert!(pilot.report().maintenance.ready);
}

/// Le cœur encore chaud : rien n'est arrêté, les pompes le refroidissent.
#[test]
fn rien_ne_s_arrete_avant_que_le_coeur_soit_froid() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    sim.set_core_temp(140.0);
    s.enter_maintenance(MaintenanceTarget::Plant);
    run(&mut sim, &mut pilot, &s, 120.0, 0.5, |sim, _| {
        assert!(!sim.mode_shutdown && sim.prim_speed.iter().all(|x| *x > 45.0));
    });
    let report = pilot.report().maintenance;
    assert_eq!(report.job.as_ref().unwrap().stage, Stage::Stopping);
    assert!(matches!(report.steps[0].state, StepState::Doing(_)));
    // Annulée à ce stade, il n'y a rien à remettre en service.
    s.maintenance.leave();
    run(&mut sim, &mut pilot, &s, 1.0, 0.5, |_, _| {});
    assert_eq!(pilot.report().maintenance.job, None);
}

#[test]
fn options_pression_eau_des_gv_et_combustible() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.maintenance.depressurize = true;
    s.maintenance.drain = true;
    s.maintenance.lift_fuel = true;
    s.enter_maintenance(MaintenanceTarget::Plant);
    // Le chauffage du pressuriseur n'a pas de commande : le joueur doit le couper.
    let asks_heaters = |r: &MaintenanceReport| r.steps.iter().any(|step| matches!(&step.state, StepState::Player(g) if g.french().contains("chauffage")));
    assert!(wait(&mut sim, &mut pilot, &s, 400.0, |_, r| asks_heaters(r)), "{:?}", pilot.report().maintenance.steps);
    sim.heaters_switch = false;
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, |_, r| r.ready), "{:?}", pilot.report().maintenance.steps);
    assert_repairable(&sim);
    assert!(sim.pz_pressure <= 10.0, "{} bar", sim.pz_pressure);
    assert!(sim.sg_liquid.iter().all(|l| *l < 700.0), "{:?}", sim.sg_liquid);
    assert_eq!(sim.bays, [2, 2, 2, 0, 0, 0, 0, 0, 0]);
    // Rien ne reste ouvert une fois vidé.
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    assert!([sim.spray, sim.vent].iter().chain(&sim.sg_drain).all(|v| v.position < 0.5));

    // La remise en service redescend le combustible.
    sim.heaters_switch = true;
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 600.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    assert_eq!(sim.bays, [1, 1, 1, 0, 0, 0, 0, 0, 0]);
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, |sim, _| sim.sg_liquid.iter().all(|l| *l > 0.5 * SG_CAPACITY)), "GV pas remplis");
}

/// Barres de la cellule 2 enlevées pendant la maintenance (à changer) : sans elles, la cellule ne redescend
/// pas, et le pilote le dit. Elle redescend une fois ses barres posées.
#[test]
fn le_combustible_ne_redescend_pas_sans_ses_barres() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.maintenance.lift_fuel = true;
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, |_, r| r.ready), "{:?}", pilot.report().maintenance.steps);
    let rods = sim.more_rods[1].take();
    s.maintenance.leave();
    let asks_rods = |r: &MaintenanceReport| {
        r.steps.iter().any(|step| matches!(&step.state, StepState::Player(g) if g.french().contains("barres") && g.french().ends_with("emplacement 2")))
    };
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |_, r| asks_rods(r)), "{:?}", pilot.report().maintenance.steps);
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    assert_eq!(sim.bays, [1, 2, 1, 0, 0, 0, 0, 0, 0]);
    sim.more_rods[1] = rods;
    assert!(wait(&mut sim, &mut pilot, &s, 600.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    assert_eq!(sim.bays, [1, 1, 1, 0, 0, 0, 0, 0, 0]);
}

/// Un circuit retiré en pleine production : les deux autres turbines gardent la ville alimentée.
#[test]
fn un_circuit_en_maintenance_pendant_que_les_autres_produisent() {
    let (mut sim, mut pilot, mut s) = (Sim::new(), Pilot::new(), all_auto());
    sim.auto_couple = true;
    sim.demand_profile = vec![(0.0, 500.0)];
    run(&mut sim, &mut pilot, &s, 900.0, 0.5, |_, _| {});
    s.maintenance.drain = true;
    s.enter_maintenance(MaintenanceTarget::Loop(1));
    let (mut hottest, mut coldest, mut fewest) = (0.0_f64, 999.0_f64, 3);
    // Le joueur n'ouvre le disjoncteur que quand le pilote le lui demande.
    let asked = |r: &MaintenanceReport| matches!(&r.steps[0].state, StepState::Player(gesture) if gesture.french().contains("disjoncteur"));
    assert!(wait(&mut sim, &mut pilot, &s, 600.0, |_, r| asked(r)), "{:?}", pilot.report().maintenance.steps);
    assert!(sim.torque[1] < 7.0, "couple à {:.1} %", sim.torque[1]);
    sim.open_breaker(1);
    let ready = wait(&mut sim, &mut pilot, &s, 3000.0, |sim, r| {
        hottest = hottest.max(sim.core_temp);
        coldest = coldest.min(sim.core_temp);
        fewest = fewest.min(sim.breaker_closed.iter().filter(|b| **b).count());
        r.ready
    });
    assert!(ready, "{:?}", pilot.report().maintenance.steps);
    assert_eq!(fewest, 2, "les autres turbines restent couplées");
    assert!(hottest < 325.0 && coldest > 290.0, "cœur entre {coldest:.0} et {hottest:.0} °C");
    assert_eq!((sim.trips, sim.stalls, sim.scram), (0, 0, false));

    // Le circuit 2 est prêt, les autres tournent toujours.
    assert!(sim.prim_speed[1] < 0.5 && sim.sec_speed[1] < 0.5 && !sim.breaker_closed[1] && sim.rpm[1] <= 10.0);
    assert!(sim.sg_feed[1].position < 0.5 && sim.core_outlet[1].position < 0.5);
    assert!(sim.sg_pressure[1] <= 5.0 && sim.sg_liquid[1] < 700.0);
    let mut worst: f64 = 0.0;
    run(&mut sim, &mut pilot, &s, 900.0, 0.5, |sim, t| {
        assert!(sim.prim_speed[0] > 45.0 && sim.prim_speed[2] > 45.0 && sim.prim_speed[1] < 0.5);
        if t % 3600.0 > 0.0 {
            worst = worst.max((sim.grid_mw() - sim.demand_mw).abs());
        }
    });
    assert!(worst < 60.0, "écart de production {worst:.0} MW");
    let report = pilot.report();
    for name in ["Pompe primaire 2", "Pompe du GV 2", "GV 2", "Turbine 2", "Alternateur 2"] {
        assert_eq!(missing(&report.maintenance, name), None, "{name}");
    }
    assert!(missing(&report.maintenance, "GV 1").is_some() && missing(&report.maintenance, "Cœur").is_some());
    assert!(!report.alerts.iter().any(|a| a.level == Level::Critical), "{:?}", report.alerts);

    // Retour : GV rempli, pompes relancées, turbine recouplée.
    s.maintenance.leave();
    let (mut hottest, mut coldest) = (0.0_f64, 999.0_f64);
    let back = wait(&mut sim, &mut pilot, &s, 4000.0, |sim, r| {
        hottest = hottest.max(sim.core_temp);
        coldest = coldest.min(sim.core_temp);
        r.job.is_none() && sim.breaker_closed[1]
    });
    assert!(back, "{:?} {:?}", pilot.report().maintenance.steps, pilot.report().alerts);
    assert!(hottest < 325.0 && coldest > 285.0, "cœur entre {coldest:.0} et {hottest:.0} °C");
    assert_eq!((sim.trips, sim.stalls, sim.bad_syncs), (0, 0, 0));
}

/// La dernière turbine couplée donne le courant de la centrale : son circuit ne se retire pas.
#[test]
fn le_seul_circuit_qui_produit_ne_se_retire_pas() {
    let (mut sim, mut pilot, mut s) = (Sim::new(), Pilot::new(), all_auto());
    sim.open_breaker(0);
    sim.open_breaker(2);
    s.turbine.in_service = vec![false, true, false].try_into().unwrap();
    run(&mut sim, &mut pilot, &s, 5.0, 0.5, |_, _| {});
    assert!(pilot.report().maintenance.loops[1].is_some());
    s.enter_maintenance(MaintenanceTarget::Loop(1));
    run(&mut sim, &mut pilot, &s, 5.0, 0.5, |_, _| {});
    let report = pilot.report().maintenance;
    assert!(report.job.is_none() && report.notice.is_some());
}

/// Les autres turbines perdues pendant la décharge : celle-ci garde sa charge.
#[test]
fn la_decharge_s_arrete_si_les_autres_turbines_sont_perdues() {
    let (mut sim, mut pilot, mut s) = (Sim::new(), Pilot::new(), all_auto());
    sim.demand_profile = vec![(0.0, 300.0)];
    run(&mut sim, &mut pilot, &s, 300.0, 0.5, |_, _| {});
    s.enter_maintenance(MaintenanceTarget::Loop(1));
    run(&mut sim, &mut pilot, &s, 20.0, 0.5, |_, _| {});
    s.turbine.in_service = vec![false, true, false].try_into().unwrap();
    sim.open_breaker(0);
    sim.open_breaker(2);
    run(&mut sim, &mut pilot, &s, 300.0, 0.5, |sim, _| assert!(sim.breaker_closed[1]));
    assert!(sim.gen_kw[1] > 200_000.0, "{:.0} MW", sim.gen_kw[1] / 1000.0);
    assert_eq!(pilot.report().maintenance.job.unwrap().stage, Stage::Stopping);
}

/// Mise à jour du pilote pendant une maintenance : le nouveau la reprend et sait quoi remettre.
#[test]
fn la_maintenance_survit_a_une_mise_a_jour() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |_, r| r.ready));
    let before: Job = pilot.maintenance_job().unwrap().clone();
    let (mut pilot, mut s) = relaunched(&mut pilot, &mut sim, &s);
    assert_eq!(pilot.maintenance_job(), Some(&before));
    run(&mut sim, &mut pilot, &s, 120.0, 0.5, |sim, _| assert_repairable(sim));
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 400.0, |_, r| r.job.is_none()));
    assert!(sim.prim_speed.iter().all(|x| *x > 45.0) && sim.core_outlet.iter().all(|v| v.position > 99.0));
}

/// Pilote fermé puis rouvert normalement : il propose de remettre en service ce qu'il trouve fermé.
#[test]
fn une_centrale_laissee_en_maintenance_se_remet_en_service() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |_, r| r.ready));
    let (mut pilot, mut s) = (Pilot::new(), all_auto());
    s.modes.all_manual();
    run(&mut sim, &mut pilot, &s, 5.0, 0.5, |_, _| {});
    assert!(pilot.report().maintenance.leftover);
    s.recover_from_maintenance();
    assert!(wait(&mut sim, &mut pilot, &s, 400.0, |_, r| r.job.is_none() && !r.leftover), "{:?}", pilot.report().maintenance.steps);
    assert!(!sim.mode_shutdown && sim.prim_speed.iter().all(|x| *x > 45.0) && sim.core_outlet.iter().all(|v| v.position > 99.0));
}

/// Un élément laissé sur OFF : le pilote n'y touche pas et dit au joueur ce qui manque.
#[test]
fn un_element_sur_off_est_laisse_au_joueur() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.enter_maintenance(MaintenanceTarget::Plant);
    s.modes.set(Subsystem::Primary, Mode::Manual);
    run(&mut sim, &mut pilot, &s, 200.0, 0.5, |sim, _| assert!(sim.prim_speed.iter().all(|x| *x > 45.0)));
    let report = pilot.report().maintenance;
    let step = report.steps.iter().find(|step| step.subsystem == Subsystem::Primary).unwrap();
    assert!(!report.ready && matches!(step.state, StepState::Player(_)), "{:?}", report.steps);
    // En ESSAI, rien n'est envoyé non plus.
    let (mut sim, mut pilot, mut s) = stopped_plant();
    let trial = |s: &mut Settings| Subsystem::ALL.into_iter().for_each(|sub| s.modes.set(sub, Mode::Trial));
    trial(&mut s);
    // La sortie d'AUTO, elle, part pour de vrai.
    run(&mut sim, &mut pilot, &s, 1.0, 0.5, |_, _| {});
    s.enter_maintenance(MaintenanceTarget::Plant);
    trial(&mut s);
    assert_eq!(run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {}), 0);
}

/// De la pleine production à la centrale prête, comme dans le vrai jeu : décharge, découplage, barres,
/// refroidissement, puis arrêt de tout. Le réglage « ne pas refroidir » ne la bloque pas.
#[test]
fn de_la_production_a_la_maintenance() {
    let mut sim = Sim::new().with_game_cooling();
    sim.demand_profile = vec![(0.0, 800.0)];
    sim.auto_couple = true;
    let (mut s, mut pilot) = (all_auto(), Pilot::new());
    run(&mut sim, &mut pilot, &s, 300.0, 0.5, |_, _| {});
    s.rods.cool_down = false;
    s.enter_maintenance(MaintenanceTarget::Plant);
    let mut pumps_off_hot = false;
    let ready = wait(&mut sim, &mut pilot, &s, 4000.0, |sim, r| {
        pumps_off_hot |= sim.core_temp > 60.0 && sim.prim_speed.iter().any(|x| *x < 40.0);
        r.ready
    });
    assert!(ready, "{:?}", pilot.report().maintenance.steps);
    assert!(!pumps_off_hot, "pompes primaires arrêtées avant la fin du refroidissement");
    assert_eq!((sim.trips, sim.stalls, sim.blackout_lit_s), (0, 0, 0.0));
    eprintln!("prête en {:.0} s, cœur à {:.0} °C", sim.time - 300.0, sim.core_temp);
    run(&mut sim, &mut pilot, &s, 1200.0, 0.5, |sim, _| assert_repairable(sim));
    eprintln!("20 min plus tard : {:.0} °C", sim.core_temp);
}
