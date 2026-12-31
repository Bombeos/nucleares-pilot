//! Mode maintenance face au faux jeu : la centrale entière, un circuit, les options et le retour.

use super::tests::{all_auto, relaunched, run, run_at_speed};
use super::*;
use crate::control::maintenance::{Job, MaintenanceReport, Stage, StepState};
use crate::control::{Level, LoopState, MaintenanceTarget, Mode, Phase, Pilot, Settings, Subsystem};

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

/// Remise en eau faite : aucune pompe de charge n'a démarré deux fois, ni tourné à sec ou vers une cuve pleine.
/// Celle du condenseur suit ensuite ses réglages de niveau, sur une réserve sans fin.
fn assert_filled_in_one_go(sim: &Sim) {
    assert!(sim.fill_starts[..3].iter().all(|starts| *starts <= 1), "démarrages des pompes de charge : {:?}", sim.fill_starts);
    assert_eq!(sim.fill_worn_s, 0.0, "pompes de charge à sec ou vers une cuve pleine");
}

/// Centrale en maintenance, tous ses circuits vidés.
fn emptied_plant() -> (Sim, Pilot, Settings) {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.enter_maintenance(MaintenanceTarget::Plant);
    let empty = |sim: &Sim| sim.core_water <= 0.0 && sim.store_water <= 0.0 && sim.cond_volume < 50.0 && vents(sim).iter().all(|(_, x)| *x < 0.5);
    assert!(wait(&mut sim, &mut pilot, &s, 4000.0, |sim, r| r.ready && empty(sim)), "{:?}", pilot.report().maintenance.steps);
    (sim, pilot, s)
}

/// Le pilote demande au joueur un geste qui contient ces mots.
fn asks(report: &MaintenanceReport, words: &str) -> bool {
    report.steps.iter().any(|step| matches!(&step.state, StepState::Player(gesture) if gesture.french().contains(words)))
}

const CORE_VENTS: [&str; 3] = ["Valvula_Core_Vent", "Valvula_Descargar_REF", "Valvula_Purgar_Coolant"];

/// Les dix évents et vidanges que la maintenance ouvre, et leur position (%).
fn vents(sim: &Sim) -> Vec<(&'static str, f64)> {
    let ours = |name: &str| {
        name.starts_with("VALVULA_VENT_TURBINA_0") || name.starts_with("VALVULA_DRAIN_EVA0") || name == "VALVULA_PURGA_C2_01" || CORE_VENTS.contains(&name)
    };
    let all: Vec<_> = sim.valves().into_iter().filter(|(name, _)| ours(name)).map(|(name, valve)| (name, valve.position)).collect();
    assert_eq!(all.len(), 10);
    all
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
    s.maintenance.empty_circuits = false;
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |_, r| r.ready), "{:?}", pilot.report().maintenance.steps);
    assert_repairable(&sim);
    // Sans option : ni pression, ni eau des GV, ni combustible touchés.
    assert!(sim.pz_pressure > 100.0 && sim.sg_liquid.iter().all(|l| *l > 30_000.0));
    assert!(vents(&sim).iter().all(|(_, position)| *position < 0.5));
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
    s.maintenance.empty_circuits = false;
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
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, |sim, _| sim.sg_liquid.iter().all(|l| *l < 50.0)), "{:?}", sim.sg_liquid);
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
    s.maintenance.empty_circuits = false;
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
    assert!(sim.sg_pressure[1] <= 5.0);
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, |sim, _| sim.sg_liquid[1] < 50.0 && sim.sg_drain[1].position < 0.5));
    let mut worst: f64 = 0.0;
    run(&mut sim, &mut pilot, &s, 900.0, 0.5, |sim, t| {
        // (Vitesse automatique : au moins le minimum réglé.)
        assert!(sim.prim_speed[0] > 19.0 && sim.prim_speed[2] > 19.0 && sim.prim_speed[1] < 0.5);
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
    let (mut pumps_off_hot, mut lit_at) = (false, 0.0);
    let ready = wait(&mut sim, &mut pilot, &s, 4000.0, |sim, r| {
        pumps_off_hot |= sim.core_temp > 60.0 && sim.prim_speed.iter().any(|x| *x < 40.0);
        // Évents et vidanges : jamais sur une turbine couplée ni un cœur chaud, et le cœur garde son eau tant
        // que son combustible chauffe encore (30 min de jeu).
        if sim.power_th > 1.0 {
            lit_at = sim.time;
        }
        for (name, position) in vents(sim) {
            let safe = sim.core_temp < 60.0 && sim.breaker_closed.iter().all(|b| !b);
            let cooled = sim.time - lit_at >= 29.0 * GAME_MINUTE_S;
            assert!(position < 0.5 || safe && (cooled || !CORE_VENTS.contains(&name)), "{name} ouverte à {:.0} °C", sim.core_temp);
        }
        r.ready
    });
    assert!(ready, "{:?}", pilot.report().maintenance.steps);
    assert!(!pumps_off_hot, "pompes primaires arrêtées avant la fin du refroidissement");
    assert_eq!((sim.trips, sim.stalls, sim.blackout_lit_s), (0, 0, 0.0));
    eprintln!("prête en {:.0} s, cœur à {:.0} °C", sim.time - 300.0, sim.core_temp);
    run(&mut sim, &mut pilot, &s, 1200.0, 0.5, |sim, _| assert_repairable(sim));
    eprintln!("20 min plus tard : {:.0} °C", sim.core_temp);
}

/// Les dix vannes s'ouvrent une fois tout arrêté et se referment chacune une fois son circuit vide, sans
/// retenir les réparations. Puis tout revient : l'eau, avant que les pompes repartent, puis le bore.
#[test]
fn les_circuits_se_vident_puis_se_remplissent() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.enter_maintenance(MaintenanceTarget::Plant);
    // De la vapeur est restée dans les turbines arrêtées.
    sim.turbine_bar = [8.0; LOOPS];
    let mut opened = std::collections::BTreeSet::new();
    let seen = |sim: &Sim, opened: &mut std::collections::BTreeSet<&str>| opened.extend(vents(sim).into_iter().filter(|(_, x)| *x > 0.5).map(|(name, _)| name));
    assert!(wait(&mut sim, &mut pilot, &s, 600.0, |sim, r| { seen(sim, &mut opened); r.ready }), "{:?}", pilot.report().maintenance.steps);
    assert_repairable(&sim);
    assert!(sim.core_water > 1000.0, "prête avant que l'eau soit partie");
    let drained = |sim: &Sim| sim.core_water < 50.0 && sim.store_water < 50.0 && sim.cond_volume < 50.0 && sim.sg_liquid.iter().all(|l| *l < 50.0);
    let empty = wait(&mut sim, &mut pilot, &s, 4000.0, |sim, r| {
        seen(sim, &mut opened);
        assert!(r.ready);
        // Une vanne ne se referme que sur un circuit vide.
        assert!(sim.core_drain.position > 0.5 || !opened.contains("Valvula_Descargar_REF") || sim.core_water < 200.0);
        drained(sim) && vents(sim).iter().all(|(_, x)| *x < 0.5)
    });
    assert!(empty, "{:?} {:?}", pilot.report().maintenance.steps, vents(&sim));
    assert_eq!(opened.len(), 10, "{opened:?}");
    eprintln!("vide en {:.0} s", sim.time);
    run(&mut sim, &mut pilot, &s, 5.0, 0.5, |_, _| {});
    assert!(pilot.report().maintenance.steps.iter().all(|step| step.state == StepState::Done), "{:?}", pilot.report().maintenance.steps);
    // Rien ne rouvre.
    run(&mut sim, &mut pilot, &s, 300.0, 0.5, |sim, _| assert!(vents(sim).iter().all(|(_, x)| *x < 0.5)));
    assert_repairable(&sim);

    let start = sim.time;
    s.maintenance.leave();
    // Le cœur peut redémarrer avant que la réserve soit pleine.
    assert!(wait(&mut sim, &mut pilot, &s, 3000.0, |_, r| r.job.as_ref().is_some_and(|j| j.released)), "{:?}", pilot.report().maintenance.steps);
    eprintln!("prête à redémarrer en {:.0} s", sim.time - start);
    assert_eq!(sim.fill_starts, [1, 1, 0, 1]);
    assert!(sim.core_water > 110_000.0 && !sim.core_fill && sim.store_water < 100_000.0, "{:.0} L", sim.core_water);
    assert!(sim.prim_speed.iter().all(|x| *x > 45.0) && !sim.mode_shutdown);
    assert!(wait(&mut sim, &mut pilot, &s, 4000.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    eprintln!("tout est rempli en {:.0} s", sim.time - start);
    assert!(sim.store_water > 147_000.0 && !sim.store_pump && !sim.reservoir_pump && sim.store_feed.position < 0.5);
    assert!(sim.sg_liquid.iter().all(|l| *l > 0.5 * SG_CAPACITY) && sim.boron_ppm > 650.0, "bore à {:.0} ppm", sim.boron_ppm);
    assert!(vents(&sim).iter().all(|(_, x)| *x < 0.5), "{:?}", vents(&sim));
    assert_eq!(sim.dry_running_s, 0.0, "pompes lancées à sec");
    assert_filled_in_one_go(&sim);
    assert!(sim.cond_volume > 0.2 * CONDENSER_CAPACITY && sim.cond_volume < 0.7 * CONDENSER_CAPACITY);
}

/// La pompe du cœur verse encore après sa coupure : le pilote la coupe avant, et le cadran du jeu finit à 2300, dans
/// toutes les vitesses, pour laisser la place à l'acide borique. Une seule mise en marche.
#[test]
fn le_coeur_se_remplit_jusqu_a_2300_sur_le_cadran() {
    for (speed, wall_dt) in [(1.0, 0.2), (2.0, 0.2), (4.0, 0.16)] {
        let (mut sim, mut pilot, mut s) = emptied_plant();
        sim.store_water = 149_000.0;
        s.maintenance.leave();
        run_at_speed(&mut sim, &mut pilot, &s, 700.0, wall_dt, speed, |_| {});
        let gauge = sim.core_water / 48.0;
        eprintln!("×{speed} : {gauge:.0} sur le cadran");
        assert!(!sim.core_fill && (2300.0..=2350.0).contains(&gauge), "×{speed} : {gauge:.0}, {:?}", pilot.report().maintenance.steps);
        assert_filled_in_one_go(&sim);
    }
}

/// Pendant le sommeil du joueur, la pompe du cœur le remplirait à ras bord en un instant : elle attend le réveil.
#[test]
fn le_coeur_attend_le_reveil_pour_se_remplir() {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    sim.store_water = 149_000.0;
    s.maintenance.leave();
    run_at_speed(&mut sim, &mut pilot, &s, 600.0, 0.04, 20.0, |sim| assert!(!sim.core_fill && sim.core_water < 50.0));
    let steps = &pilot.report().maintenance.steps;
    assert!(steps.iter().any(|step| matches!(&step.state, StepState::Doing(why) if why.french().contains("réveilles"))), "{steps:?}");
    run_at_speed(&mut sim, &mut pilot, &s, 700.0, 0.2, 1.0, |_| {});
    assert!((110_350.0..=111_000.0).contains(&sim.core_water), "{:.0} L", sim.core_water);
    assert_filled_in_one_go(&sim);
}

/// Niveau du condenseur (%).
fn condenser_level(sim: &Sim) -> f64 {
    sim.cond_volume / CONDENSER_CAPACITY * 100.0
}

/// Remise en service jusqu'à `level` % d'eau dans le condenseur, sa pompe en marche, en vitesse ×4. La réserve du cœur est
/// vide : les automatismes ne reprennent la main que bien plus tard.
fn condenser_filling(level: f64) -> (Sim, Pilot, Settings) {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    s.maintenance.leave();
    while condenser_level(&sim) < level {
        run_at_speed(&mut sim, &mut pilot, &s, 0.64, 0.16, 4.0, |_| {});
    }
    assert!(sim.makeup);
    (sim, pilot, s)
}

/// Le joueur dort : le jeu passe en ×20 pendant ce temps réel (s). Le pilote ne le voit qu'à sa lecture suivante, 0,12 s
/// plus tard, puis lit le jeu 25 fois par seconde.
fn sleep(sim: &mut Sim, pilot: &mut Pilot, s: &Settings, wall_s: f64, watch: impl FnMut(&Sim)) {
    sim.speed = 20.0;
    sim.step(0.12 * 20.0);
    run_at_speed(sim, pilot, s, (wall_s - 0.12) * 20.0, 0.04, 20.0, watch);
}

/// Le 30/12/2026, le joueur s'endort pendant que la pompe du condenseur tourne, à 13 % : il finit à 85 %, et y reste
/// vingt minutes. Le pilote coupe la pompe tout de suite, puis évacue le trop-plein dès le réveil.
#[test]
fn le_condenseur_trop_plein_au_reveil_se_vide() {
    let (mut sim, mut pilot, s) = condenser_filling(13.0);
    sleep(&mut sim, &mut pilot, &s, 0.36, |_| {});
    let awake = condenser_level(&sim);
    let start = sim.time;
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |sim, _| condenser_level(sim) <= 65.0), "{:?}", pilot.report().maintenance.steps);
    eprintln!("condenseur à {awake:.1} % au réveil, sous 65 % après {:.0} s", sim.time - start);
    assert!((66.0..80.0).contains(&awake), "{awake:.1} %");
    run_at_speed(&mut sim, &mut pilot, &s, 200.0, 0.5, 1.0, |sim| assert!(!sim.makeup));
    assert!(sim.purge.position < 0.5 && condenser_level(&sim) > 60.0, "{:?}", pilot.report().maintenance.steps);
    assert!(pilot.report().maintenance.job.is_some_and(|j| !j.released), "les automatismes n'ont pas encore repris la main");
    assert!(wait(&mut sim, &mut pilot, &s, 4000.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    assert!(sim.purge.position < 0.5 && (30.0..65.0).contains(&condenser_level(&sim)), "{:.1} %", condenser_level(&sim));
    assert_eq!(sim.dry_running_s, 0.0);
}

/// La pompe du condenseur ne démarre ni pendant le sommeil, ni entre deux sommeils rapprochés.
#[test]
fn le_condenseur_attend_le_reveil_pour_se_remplir() {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    sleep(&mut sim, &mut pilot, &s, 0.2, |_| {});
    s.maintenance.leave();
    for _ in 0..3 {
        sleep(&mut sim, &mut pilot, &s, 1.8, |sim| assert!(!sim.makeup && sim.cond_volume < 50.0));
        run_at_speed(&mut sim, &mut pilot, &s, 20.0, 0.5, 1.0, |sim| assert!(!sim.makeup));
    }
    let steps = &pilot.report().maintenance.steps;
    assert!(steps.iter().any(|step| matches!(&step.state, StepState::Doing(why) if why.french().contains("ton sommeil"))), "{steps:?}");
    run_at_speed(&mut sim, &mut pilot, &s, 800.0, 0.5, 1.0, |_| {});
    assert!(!sim.makeup && (44.0..65.0).contains(&condenser_level(&sim)), "{:.1} %", condenser_level(&sim));
}

/// La purge ouverte pour le trop-plein ne reste jamais ouverte sans le pilote, et la mise à jour la reprend.
#[test]
fn la_purge_du_condenseur_ne_reste_pas_ouverte_sans_le_pilote() {
    let draining = || {
        let (mut sim, mut pilot, s) = condenser_filling(30.0);
        sleep(&mut sim, &mut pilot, &s, 0.36, |_| {});
        assert!(wait(&mut sim, &mut pilot, &s, 60.0, |sim, _| sim.purge.position > 99.0), "{:?}", pilot.report().maintenance.steps);
        (sim, pilot, s)
    };
    // Pilote relancé.
    let (mut sim, mut pilot, s) = draining();
    let (mut pilot, s) = relaunched(&mut pilot, &mut sim, &s);
    assert_eq!(sim.purge.actuator, "CLOSE");
    assert!(wait(&mut sim, &mut pilot, &s, 1000.0, |sim, _| condenser_level(sim) < 63.0));
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    assert!(sim.purge.position < 0.5 && condenser_level(&sim) > 55.0);
    // Condenseur rendu au joueur.
    let (mut sim, mut pilot, mut s) = draining();
    s.modes.set(Subsystem::Condenser, Mode::Manual);
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    assert!(sim.purge.position < 0.5);
    // Remise en service annulée, sans vider les circuits.
    let (mut sim, mut pilot, mut s) = draining();
    s.maintenance.empty_circuits = false;
    s.enter_maintenance(MaintenanceTarget::Plant);
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    assert!(sim.purge.position < 0.5 && condenser_level(&sim) > 60.0, "{:.1} %", condenser_level(&sim));
}

/// Réserve du cœur gardée : sa vidange se referme dès que le cœur est vide, et le redémarrage vient plus vite.
#[test]
fn la_reserve_du_coeur_peut_etre_gardee() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.maintenance.empty_store = false;
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 2500.0, |sim, _| sim.core_water < 50.0 && sim.store_drain.position < 0.5 && sim.core_drain.position < 0.5));
    run(&mut sim, &mut pilot, &s, 300.0, 0.5, |sim, _| assert!(sim.store_drain.position < 0.5 && sim.store_water > 145_000.0));
    s.maintenance.leave();
    let start = sim.time;
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, |_, r| r.job.as_ref().is_some_and(|j| j.released)), "{:?}", pilot.report().maintenance.steps);
    eprintln!("prête à redémarrer en {:.0} s", sim.time - start);
    assert!(sim.core_water > 110_000.0 && sim.dry_running_s == 0.0);
    assert!(wait(&mut sim, &mut pilot, &s, 3000.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    assert!(sim.store_water > 137_000.0);
    assert_filled_in_one_go(&sim);
}

/// Réservoir extérieur bas : sa pompe est lancée avec l'autre, puis arrêtée. Une vanne que le joueur avait
/// ouverte reste ouverte.
#[test]
fn le_reservoir_exterieur_bas_est_rempli_aussi() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 4000.0, |sim, _| sim.store_water < 50.0 && sim.store_drain.position < 0.5));
    sim.reservoir = 5_000.0;
    sim.store_feed = SimValve::opened();
    s.maintenance.leave();
    let mut helped = false;
    let done = wait(&mut sim, &mut pilot, &s, 5000.0, |sim, r| {
        helped |= sim.reservoir_pump;
        r.job.is_none()
    });
    assert!(done && helped, "{:?}", pilot.report().maintenance.steps);
    assert!(!sim.reservoir_pump && !sim.store_pump && sim.store_water > 147_000.0 && sim.store_feed.position > 99.0);
    assert_filled_in_one_go(&sim);
}

/// Un seul circuit : son évent de turbine et sa vidange de GV, rien d'autre. Les autres produisent.
#[test]
fn un_circuit_seul_ne_vide_que_le_sien() {
    let (mut sim, mut pilot, mut s) = (Sim::new(), Pilot::new(), all_auto());
    sim.auto_couple = true;
    sim.demand_profile = vec![(0.0, 500.0)];
    run(&mut sim, &mut pilot, &s, 300.0, 0.5, |_, _| {});
    s.enter_maintenance(MaintenanceTarget::Loop(1));
    let mine = ["VALVULA_VENT_TURBINA_02", "VALVULA_DRAIN_EVA02"];
    let asked = |r: &MaintenanceReport| matches!(&r.steps[0].state, StepState::Player(gesture) if gesture.french().contains("disjoncteur"));
    assert!(wait(&mut sim, &mut pilot, &s, 600.0, |sim, r| vents(sim).iter().all(|(_, x)| *x < 0.5) && asked(r)));
    sim.open_breaker(1);
    let ready = wait(&mut sim, &mut pilot, &s, 4000.0, |sim, r| {
        assert!(vents(sim).iter().all(|(name, x)| *x < 0.5 || mine.contains(name) && !sim.breaker_closed[1]), "{:?}", vents(sim));
        r.ready
    });
    assert!(ready, "{:?}", pilot.report().maintenance.steps);
    // Prêt sans attendre l'eau du GV, puis les deux vannes se referment.
    assert!(wait(&mut sim, &mut pilot, &s, 2000.0, |sim, _| sim.sg_liquid[1] < 50.0 && vents(sim).iter().all(|(_, x)| *x < 0.5)));
    s.maintenance.leave();
    let back = wait(&mut sim, &mut pilot, &s, 4000.0, |sim, r| r.job.is_none() && sim.breaker_closed[1]);
    assert!(back, "{:?}", pilot.report().maintenance.steps);
    assert!(vents(&sim).iter().all(|(_, x)| *x < 0.5));
    assert_eq!((sim.trips, sim.stalls, sim.bad_syncs, sim.dry_running_s), (0, 0, 0, 0.0));
}

/// Revenir en maintenance en plein remplissage : la pompe de charge s'arrête et les vidanges rouvrent.
#[test]
fn revenir_en_maintenance_arrete_le_remplissage() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 2500.0, |sim, r| r.ready && sim.core_water <= 0.0), "{:?}", pilot.report().maintenance.steps);
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |sim, _| sim.core_water > 50_000.0));
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, |sim, r| r.ready && sim.core_water <= 0.0), "{:?}", pilot.report().maintenance.steps);
    assert!(!sim.core_fill && sim.prim_speed.iter().all(|x| *x < 0.5));
}

/// La réserve ne se remplit pas (réservoir extérieur vide) : le pilote arrête la pompe, le dit et attend. Elle
/// remonte : il reprend. Circuit primaire mis sur OFF : ses pompes de charge s'arrêtent.
#[test]
fn le_remplissage_attend_la_reserve_et_s_arrete_sur_off() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 4000.0, |sim, r| r.ready && sim.core_water <= 0.0 && sim.store_water <= 0.0 && sim.store_drain.position < 0.5));
    sim.reservoir_blocked = true;
    s.maintenance.leave();
    let asks = |r: &MaintenanceReport| r.steps.iter().any(|step| matches!(&step.state, StepState::Player(g) if g.french().contains("ne se remplit pas")));
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |_, r| asks(r)), "{:?}", pilot.report().maintenance.steps);
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |sim, _| assert!(sim.prim_speed.iter().all(|x| *x < 0.5)));
    assert!(!sim.core_fill && !sim.store_pump);
    // Le joueur relance la pompe lui-même.
    sim.reservoir_blocked = false;
    sim.store_pump = true;
    assert!(wait(&mut sim, &mut pilot, &s, 2000.0, |sim, r| !asks(r) && sim.core_fill && sim.core_water > 30_000.0), "{:?}", pilot.report().maintenance.steps);
    s.modes.set(Subsystem::Primary, Mode::Manual);
    run(&mut sim, &mut pilot, &s, 5.0, 0.5, |_, _| {});
    assert!(!sim.core_fill && !sim.store_pump, "les pompes de charge continuent sans le pilote");
}

/// Pilote fermé pendant la maintenance puis rouvert : il referme les vannes et remet l'eau. Relancé par une
/// mise à jour en plein remplissage, il le finit et arrête la pompe.
#[test]
fn la_remise_en_eau_survit_au_pilote() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 2500.0, |sim, r| r.ready && sim.core_water <= 0.0));
    let (mut pilot, mut s) = (Pilot::new(), all_auto());
    s.modes.all_manual();
    run(&mut sim, &mut pilot, &s, 5.0, 0.5, |_, _| {});
    assert!(pilot.report().maintenance.leftover);
    s.recover_from_maintenance();
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |sim, _| sim.core_water > 105_000.0), "{:?}", pilot.report().maintenance.steps);
    let (mut pilot, s) = relaunched(&mut pilot, &mut sim, &s);
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    assert!(vents(&sim).iter().all(|(_, x)| *x < 0.5), "{:?}", vents(&sim));
    assert!(!sim.core_fill && (110_350.0..=111_000.0).contains(&sim.core_water), "{:.0} L", sim.core_water);
    assert!(sim.prim_speed.iter().all(|x| *x > 45.0) && sim.dry_running_s == 0.0);
}

/// Pilote fermé en plein remplissage : ses pompes s'arrêtent. Rouvert par une mise à jour, il reprend.
#[test]
fn fermer_le_pilote_arrete_les_remplissages() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 4000.0, |sim, _| sim.store_water < 50.0 && sim.store_drain.position < 0.5));
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 2000.0, |sim, _| sim.core_fill && sim.store_pump));
    let (mut pilot, s) = relaunched(&mut pilot, &mut sim, &s);
    assert!(!sim.core_fill && !sim.store_pump && !sim.reservoir_pump);
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |sim, _| sim.core_fill && sim.store_pump), "{:?}", pilot.report().maintenance.steps);
}

/// Un évent que le joueur avait ouvert lui-même se referme aussi une fois son circuit vide.
#[test]
fn une_vanne_deja_ouverte_se_referme_aussi() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    sim.turbine_vent[0] = SimValve::opened();
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 600.0, |_, r| r.ready));
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, |_, r| r.job.is_none()));
    assert!(sim.turbine_vent.iter().all(|v| v.position < 0.5));
}

/// Réservoir extérieur vide lui aussi : le pilote le remplit d'abord, puis le CST, puis le cœur. Les vannes vers
/// les autres cuves, ouvertes, sont fermées le temps du remplissage.
#[test]
fn chaque_pompe_attend_la_cuve_ou_elle_puise() {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    sim.reservoir = 0.0;
    sim.store_branches = [SimValve::opened(); 2];
    s.maintenance.leave();
    let done = wait(&mut sim, &mut pilot, &s, 6000.0, |sim, r| {
        assert!(!sim.store_pump || sim.store_branches.iter().all(|v| v.position < 0.5) || sim.store_water > 147_000.0, "eau perdue vers les autres cuves");
        assert!(!r.steps.iter().any(|step| matches!(&step.state, StepState::Player(_))), "{:?}", r.steps);
        r.job.is_none()
    });
    assert!(done, "{:?}", pilot.report().maintenance.steps);
    assert!(sim.core_water > 110_000.0 && sim.store_water > 147_000.0 && sim.reservoir > 10_000.0);
    assert!(sim.store_branches.iter().all(|v| v.position > 99.0) && !sim.reservoir_pump && !sim.store_pump);
    assert_eq!(sim.fill_starts[..3], [1; 3]);
    assert_filled_in_one_go(&sim);
}

/// Réservoir extérieur vide, et sa pompe en panne : le pilote le dit et n'allume aucune pompe à sec. La panne
/// réparée et la pompe rallumée, il finit, puis arrête cette pompe.
#[test]
fn le_reservoir_exterieur_vide_est_signale() {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    sim.reservoir = 0.0;
    sim.fill_broken[2] = true;
    s.maintenance.leave();
    let words = "réservoir extérieur est vide";
    assert!(wait(&mut sim, &mut pilot, &s, 400.0, |_, r| asks(r, words)), "{:?}", pilot.report().maintenance.steps);
    assert!(asks(&pilot.report().maintenance, "CST"), "l'eau du cœur dépend du joueur aussi");
    run(&mut sim, &mut pilot, &s, 600.0, 0.5, |sim, _| assert!(!sim.core_fill && !sim.store_pump));
    assert!(sim.fill_starts[2] <= 1 && sim.fill_starts[..2] == [0, 0], "{:?}", sim.fill_starts);
    sim.fill_broken[2] = false;
    sim.reservoir_pump = true;
    assert!(wait(&mut sim, &mut pilot, &s, 6000.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    assert!(sim.store_water > 147_000.0 && !sim.reservoir_pump);
    assert_filled_in_one_go(&sim);
}

/// Pompes de charge du cœur et du condenseur sans courant : le pilote le dit, sans les éteindre et les rallumer.
#[test]
fn une_pompe_de_charge_qui_ne_tourne_pas_est_signalee() {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    sim.store_water = 149_000.0;
    sim.fill_broken = [true, false, false, true];
    s.maintenance.leave();
    let dead = |r: &MaintenanceReport| r.steps.iter().filter(|step| matches!(&step.state, StepState::Player(g) if g.french().contains("ne tourne pas"))).count();
    assert!(wait(&mut sim, &mut pilot, &s, 400.0, |_, r| dead(r) == 2), "{:?}", pilot.report().maintenance.steps);
    run(&mut sim, &mut pilot, &s, 300.0, 0.5, |_, _| {});
    sim.fill_broken = [false; 4];
    assert!(wait(&mut sim, &mut pilot, &s, 5000.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    assert!(sim.dry_running_s == 0.0 && sim.core_water > 110_000.0);
    assert_filled_in_one_go(&sim);
}

/// Condenseur vide et sur OFF : les pompes des GV, qui y prennent leur eau, attendent que le joueur le remplisse.
#[test]
fn les_pompes_des_gv_attendent_l_eau_du_condenseur() {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    s.modes.set(Subsystem::Condenser, Mode::Manual);
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 3000.0, |_, r| asks(r, "l'eau du condenseur")), "{:?}", pilot.report().maintenance.steps);
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |sim, _| assert!(sim.sec_speed.iter().all(|x| *x < 0.5)));
    assert_eq!(sim.dry_running_s, 0.0);
}

/// Plus d'acide borique : la remise du bore est demandée au joueur, au lieu d'attendre sans fin.
#[test]
fn l_acide_borique_manquant_est_signale() {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    sim.store_water = 149_000.0;
    sim.acid_empty = true;
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 3000.0, |_, r| asks(r, "acide borique")), "{:?}", pilot.report().maintenance.steps);
    sim.acid_empty = false;
    assert!(wait(&mut sim, &mut pilot, &s, 4000.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
}

/// Piscine vidée par le joueur pour changer le combustible : son eau est dans sa réserve.
fn empty_pool(sim: &mut Sim) {
    sim.pool_store += sim.pool;
    sim.pool = 0.0;
}

fn pool_done(report: &MaintenanceReport) -> bool {
    report.steps.iter().any(|step| step.label.french().contains("Piscine") && step.state == StepState::Done)
}

/// La piscine se remplit pendant que le cœur et le CST se remplissent, et sa pompe s'arrête une fois pleine. Le
/// pilote n'y touche pas pendant la maintenance.
#[test]
fn la_piscine_se_remplit_a_la_remise_en_service() {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    empty_pool(&mut sim);
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |sim, _| assert!(sim.pool_pump.is_none()));
    s.maintenance.leave();
    let start = sim.time;
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, |sim, _| sim.pool > 5_000.0));
    // Le jeu se fige un moment (sauvegarde automatique) : la piscine n'est pas crue pleine.
    let frozen = sim.values();
    for _ in 0..40 {
        assert!(pilot.step(&frozen, &s, 0.5).iter().all(|command| command.variable != "CORE_POOL_PUMP"));
    }
    assert!(wait(&mut sim, &mut pilot, &s, 600.0, |_, r| pool_done(r)), "{:?}", pilot.report().maintenance.steps);
    eprintln!("piscine remplie en {:.0} s", sim.time - start);
    assert_eq!((sim.pool, sim.pool_store), (150_000.0, 80_000.0));
    assert!(sim.pool_pump.is_none() && pilot.report().maintenance.job.as_ref().is_some_and(|j| !j.released));
    assert!(wait(&mut sim, &mut pilot, &s, 5000.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    assert_eq!(sim.pool_starts, 1);
    assert_filled_in_one_go(&sim);
    // Une nouvelle maintenance, piscine restée pleine : la pompe s'arrête avant de s'user.
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 3000.0, |_, r| r.ready), "{:?}", pilot.report().maintenance.steps);
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, |_, r| pool_done(r)), "{:?}", pilot.report().maintenance.steps);
    assert_eq!((sim.pool, sim.pool_starts, sim.fill_worn_s), (150_000.0, 2, 0.0));
}

/// Trappe du combustible ouverte : la pompe ne démarre pas, le pilote dit laquelle fermer. Porte de la piscine
/// ouverte, que le jeu ne montre pas : il dit de tout fermer, et l'eau monte dès que c'est fait.
#[test]
fn la_piscine_attend_que_tout_soit_ferme() {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    empty_pool(&mut sim);
    (sim.hatch_open[3], sim.pool_gate_open) = (true, true);
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, |_, r| asks(r, "referme la trappe du combustible : emplacement 4")), "{:?}", pilot.report().maintenance.steps);
    run(&mut sim, &mut pilot, &s, 120.0, 0.5, |sim, _| assert!(sim.pool_pump.is_none()));
    sim.hatch_open[3] = false;
    assert!(wait(&mut sim, &mut pilot, &s, 120.0, |_, r| asks(r, "les portes de la piscine")), "{:?}", pilot.report().maintenance.steps);
    // Il n'éteint pas la pompe et ne la rallume pas en attendant.
    run(&mut sim, &mut pilot, &s, 120.0, 0.5, |_, _| {});
    sim.pool_gate_open = false;
    // Une trappe rouverte en plein remplissage l'arrête.
    assert!(wait(&mut sim, &mut pilot, &s, 200.0, |sim, _| sim.pool > 50_000.0));
    sim.hatch_open[0] = true;
    assert!(wait(&mut sim, &mut pilot, &s, 10.0, |sim, r| sim.pool_pump.is_none() && asks(r, "emplacement 1")), "{:?}", pilot.report().maintenance.steps);
    sim.hatch_open[0] = false;
    assert!(wait(&mut sim, &mut pilot, &s, 5000.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    assert_eq!((sim.pool, sim.pool_starts), (150_000.0, 2));
    assert_filled_in_one_go(&sim);
}

/// Pendant le sommeil du joueur, la piscine serait pleine et sa pompe usée à vide en un instant : elle s'arrête, et
/// repart au réveil.
#[test]
fn la_piscine_attend_le_reveil() {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    empty_pool(&mut sim);
    s.maintenance.leave();
    run_at_speed(&mut sim, &mut pilot, &s, 60.0, 0.2, 1.0, |_| {});
    assert!(sim.pool > 5_000.0 && sim.pool_pump == Some(true));
    run_at_speed(&mut sim, &mut pilot, &s, 5.0, 0.04, 20.0, |_| {});
    run_at_speed(&mut sim, &mut pilot, &s, 300.0, 0.04, 20.0, |sim| assert!(sim.pool_pump.is_none()));
    let steps = &pilot.report().maintenance.steps;
    assert!(steps.iter().any(|step| matches!(&step.state, StepState::Doing(why) if why.french().contains("tournerait à vide"))), "{steps:?}");
    run_at_speed(&mut sim, &mut pilot, &s, 500.0, 0.2, 1.0, |_| {});
    assert!(pool_done(&pilot.report().maintenance), "{:?}", pilot.report().maintenance.steps);
    assert_eq!((sim.pool, sim.pool_starts, sim.fill_worn_s), (150_000.0, 2, 0.0));
}

/// Réserve trop basse : la pompe s'arrête avant de tourner à sec, sans repartir à chaque litre.
#[test]
fn la_reserve_vide_de_la_piscine_est_signalee() {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    (sim.pool, sim.pool_store) = (0.0, 60_000.0);
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 400.0, |_, r| asks(r, "réserve de la piscine")), "{:?}", pilot.report().maintenance.steps);
    assert!(sim.pool_pump.is_none() && sim.pool > 59_000.0);
    sim.pool_store = 5_000.0;
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |sim, _| assert!(sim.pool_pump.is_none()));
    sim.pool_store = 200_000.0;
    assert!(wait(&mut sim, &mut pilot, &s, 5000.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    assert_eq!((sim.pool, sim.pool_starts), (150_000.0, 2));
    assert_filled_in_one_go(&sim);
}

/// La pompe de la piscine ne tourne pas sans le pilote : élément remis sur OFF, pilote fermé (il reprend après une
/// mise à jour), ou remise en service annulée.
#[test]
fn la_pompe_de_la_piscine_ne_reste_pas_en_marche_sans_le_pilote() {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    empty_pool(&mut sim);
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, |sim, _| sim.pool > 5_000.0));
    let (mut pilot, mut s) = relaunched(&mut pilot, &mut sim, &s);
    assert!(sim.pool_pump.is_none());
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, |sim, _| sim.pool_pump == Some(true)));
    s.modes.set(Subsystem::Primary, Mode::Manual);
    run(&mut sim, &mut pilot, &s, 5.0, 0.5, |_, _| {});
    assert!(sim.pool_pump.is_none());
    s.modes.set(Subsystem::Primary, Mode::Auto);
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, |sim, _| sim.pool_pump == Some(true)));
    s.enter_maintenance(MaintenanceTarget::Plant);
    run(&mut sim, &mut pilot, &s, 10.0, 0.5, |_, _| {});
    assert!(sim.pool_pump.is_none() && sim.pool < POOL_MAX);
    // Le joueur la vide encore : le pilote le laisse faire.
    sim.pool_pump = Some(false);
    run(&mut sim, &mut pilot, &s, 30.0, 0.5, |sim, _| assert_eq!(sim.pool_pump, Some(false)));
}

/// Vidange de la piscine demandée pour changer une cellule : elle s'arrête un peu sous 50 %, la pompe coupée, et le jeu
/// laisse alors ouvrir la trappe. Remplie en réparant le cœur, elle est vidée de nouveau ; la remise en service la remplit.
#[test]
fn la_piscine_se_vide_a_moitie_pour_changer_une_cellule() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    (s.maintenance.lift_fuel, s.maintenance.half_pool) = (true, true);
    s.enter_maintenance(MaintenanceTarget::Plant);
    // Les autres étapes ne l'attendent pas.
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, |_, r| r.ready), "{:?}", pilot.report().maintenance.steps);
    assert!(wait(&mut sim, &mut pilot, &s, 400.0, |_, r| halved(r)), "{:?}", pilot.report().maintenance.steps);
    let half = |sim: &Sim| (0.40 * POOL_MAX..0.46 * POOL_MAX).contains(&sim.pool) && sim.pool_pump.is_none();
    assert!(half(&sim) && sim.pool_starts == 1, "{} L", sim.pool);
    assert_eq!(sim.bays, [2, 2, 2, 0, 0, 0, 0, 0, 0]);
    // Trappe ouverte, puis refermée : rien ne bouge.
    sim.hatch_open[0] = true;
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |sim, _| assert!(half(sim)));
    sim.hatch_open[0] = false;
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |sim, _| assert!(half(sim)));
    // Le jeu remplit la piscine en réparant le cœur.
    sim.pool = POOL_MAX;
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, |sim, _| sim.pool_pump == Some(false)));
    assert!(wait(&mut sim, &mut pilot, &s, 400.0, |_, r| halved(r)), "{:?}", pilot.report().maintenance.steps);
    assert!(half(&sim) && sim.pool_starts == 2, "{} L", sim.pool);
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 6000.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    assert_eq!((sim.pool, sim.pool_starts, sim.fill_worn_s), (POOL_MAX, 3, 0.0));
    assert_eq!(sim.bays, [1, 1, 1, 0, 0, 0, 0, 0, 0]);
}

fn halved(report: &MaintenanceReport) -> bool {
    report.steps.iter().any(|step| step.label.french().contains("à moitié vide") && step.state == StepState::Done)
}

/// Sans cette option, la piscine reste pleine. Cochée ou décochée en pleine maintenance, le pilote suit.
#[test]
fn la_piscine_ne_se_vide_qu_a_la_demande() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.maintenance.lift_fuel = true;
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, |_, r| r.ready), "{:?}", pilot.report().maintenance.steps);
    run(&mut sim, &mut pilot, &s, 120.0, 0.5, |sim, _| assert!(sim.pool_pump.is_none()));
    assert_eq!((sim.pool, sim.pool_starts), (POOL_MAX, 0));
    s.maintenance.half_pool = true;
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, |sim, _| sim.pool < 140_000.0));
    s.maintenance.half_pool = false;
    run(&mut sim, &mut pilot, &s, 5.0, 0.5, |_, _| {});
    let left = sim.pool;
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |sim, _| assert!(sim.pool_pump.is_none()));
    assert_eq!(sim.pool, left);
}

/// La vidange non plus ne reste pas en marche sans le pilote : élément sur OFF, pilote fermé (il reprend après une mise
/// à jour), sommeil du joueur. Remise en service avant la fin : la pompe repart dans l'autre sens.
#[test]
fn la_vidange_de_la_piscine_ne_tourne_pas_sans_le_pilote() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.maintenance.half_pool = true;
    s.enter_maintenance(MaintenanceTarget::Plant);
    let draining = |sim: &Sim, _: &MaintenanceReport| sim.pool_pump == Some(false) && sim.pool < POOL_MAX;
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, draining), "{:?}", pilot.report().maintenance.steps);
    let (mut pilot, mut s) = relaunched(&mut pilot, &mut sim, &s);
    assert!(sim.pool_pump.is_none());
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, draining));
    s.modes.set(Subsystem::Primary, Mode::Manual);
    run(&mut sim, &mut pilot, &s, 5.0, 0.5, |_, _| {});
    assert!(sim.pool_pump.is_none());
    s.modes.set(Subsystem::Primary, Mode::Auto);
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, draining));
    run_at_speed(&mut sim, &mut pilot, &s, 5.0, 0.04, 20.0, |_| {});
    run_at_speed(&mut sim, &mut pilot, &s, 60.0, 0.04, 20.0, |sim| assert!(sim.pool_pump.is_none()));
    assert_eq!(sim.fill_worn_s, 0.0);
    // Il en reste assez pour recommencer.
    sim.pool = POOL_MAX;
    run_at_speed(&mut sim, &mut pilot, &s, 60.0, 0.2, 1.0, |_| {});
    assert_eq!(sim.pool_pump, Some(false));
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, |sim, _| sim.pool_pump == Some(true)));
    assert!(wait(&mut sim, &mut pilot, &s, 600.0, |_, r| pool_done(r)), "{:?}", pilot.report().maintenance.steps);
    assert!(sim.pool == POOL_MAX && sim.pool_pump.is_none());
}

/// Le jeu ne donne pas le niveau de la piscine : le pilote compte l'eau rendue à la réserve, et reconnaît une piscine
/// déjà vide. Une porte ouverte bloque la pompe : il le dit.
#[test]
fn la_vidange_se_passe_du_niveau_de_la_piscine() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    sim.pool_hidden = true;
    s.maintenance.half_pool = true;
    sim.pool_gate_open = true;
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, |_, r| asks(r, "les portes de la piscine")), "{:?}", pilot.report().maintenance.steps);
    sim.pool_gate_open = false;
    assert!(wait(&mut sim, &mut pilot, &s, 400.0, |_, r| halved(r)), "{:?}", pilot.report().maintenance.steps);
    assert!((0.40 * POOL_MAX..0.46 * POOL_MAX).contains(&sim.pool), "{} L", sim.pool);
    // Le niveau revient, et le jeu a rempli la piscine entre-temps : c'est lui qui compte.
    (sim.pool_hidden, sim.pool) = (false, POOL_MAX);
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, |sim, _| sim.pool_pump == Some(false)));
    assert!(wait(&mut sim, &mut pilot, &s, 400.0, |_, r| halved(r)), "{:?}", pilot.report().maintenance.steps);
    assert!((0.40 * POOL_MAX..0.46 * POOL_MAX).contains(&sim.pool), "{} L", sim.pool);

    let (mut sim, mut pilot, mut s) = stopped_plant();
    sim.pool_hidden = true;
    empty_pool(&mut sim);
    s.maintenance.half_pool = true;
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 1500.0, |_, r| halved(r)), "{:?}", pilot.report().maintenance.steps);
    assert_eq!((sim.pool, sim.pool_starts, sim.fill_worn_s), (0.0, 1, 0.0));
}

/// Aucune cellule n'est dans le cœur, ni en route, sans ses barres enfoncées à fond : elle se rallumerait, pompes
/// arrêtées.
fn assert_fuel_held(sim: &Sim) {
    let rods = sim.banks_pos();
    for i in 0..FUEL_BAYS {
        let inside = sim.bays[i] == 1 || sim.bay_moves[i].is_some();
        assert!(!inside || rods[i].is_some_and(|x| x >= 99.0), "cellule {} dans le cœur, barres à {:?}", i + 1, rods[i]);
    }
    assert!(sim.core_temp < 60.0, "cœur à {:.0} °C", sim.core_temp);
}

fn rods_all_at(sim: &Sim, wanted: f64) -> bool {
    sim.banks_pos().iter().flatten().all(|x| (x - wanted).abs() < 0.2)
}

fn critical(pilot: &Pilot) -> Vec<String> {
    pilot.report().alerts.iter().filter(|a| a.level == Level::Critical).map(|a| a.message.french().to_string()).collect()
}

fn state_of(report: &MaintenanceReport, label: &str) -> Option<StepState> {
    report.steps.iter().find(|step| step.label.french() == label).map(|step| step.state.clone())
}

const RODS_UP: &str = "Barres de contrôle remontées à fond";
const RODS_DOWN: &str = "Barres de contrôle enfoncées à fond";

/// Centrale en maintenance, combustible puis barres remontés par le pilote.
fn rods_lifted() -> (Sim, Pilot, Settings) {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.maintenance.empty_circuits = false;
    s.maintenance.lift_rods = true;
    s.enter_maintenance(MaintenanceTarget::Plant);
    let up = |sim: &Sim, r: &MaintenanceReport| {
        assert_fuel_held(sim);
        let done = state_of(r, RODS_UP) == Some(StepState::Done);
        assert!(!r.ready || r.rods_awaited != done, "le joueur sait quand il peut changer les barres");
        r.ready && done
    };
    assert!(wait(&mut sim, &mut pilot, &s, 600.0, up), "{:?}", pilot.report().maintenance.steps);
    (sim, pilot, s)
}

/// Demande de l'auteur : pour changer les barres, le combustible sort, les barres remontent à fond ; au retour, elles
/// descendent, puis seulement les cellules.
#[test]
fn les_barres_remontent_pour_etre_changees_et_rentrent_avant_le_combustible() {
    let (mut sim, mut pilot, mut s) = rods_lifted();
    run(&mut sim, &mut pilot, &s, 5.0, 0.5, |_, _| {});
    assert!(rods_all_at(&sim, 0.0), "{:?}", sim.banks_pos());
    assert_eq!(sim.bays, [2, 2, 2, 0, 0, 0, 0, 0, 0]);
    assert_eq!(critical(&pilot), Vec::<String>::new());
    assert_eq!(missing(&pilot.report().maintenance, "Barres de contrôle"), None);

    // La grue y travaille : plus aucun ordre ne part, barres enlevées, puis neuves posées en haut.
    assert_eq!(run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {}), 0);
    let old = (sim.more_rods[1].take(), sim.more_rods[2].take());
    sim.rods_out = true;
    assert_eq!(run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {}), 0);
    (sim.more_rods[1], sim.more_rods[2], sim.rods_out) = (old.0, old.1, false);
    // Une cellule sortie aussi, puis remise : la centrale reste prête.
    sim.bays[1] = 0;
    run(&mut sim, &mut pilot, &s, 5.0, 0.5, |_, _| {});
    assert!(pilot.report().maintenance.ready, "{:?}", pilot.report().maintenance.steps);
    sim.bays[1] = 2;
    assert_eq!(run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {}), 0);
    assert!(rods_all_at(&sim, 0.0));
    assert_eq!(critical(&pilot), Vec::<String>::new());

    s.maintenance.leave();
    let back = |sim: &Sim, r: &MaintenanceReport| {
        assert_fuel_held(sim);
        r.job.is_none()
    };
    assert!(wait(&mut sim, &mut pilot, &s, 900.0, back), "{:?}", pilot.report().maintenance.steps);
    assert_eq!(sim.bays, [1, 1, 1, 0, 0, 0, 0, 0, 0]);
    run(&mut sim, &mut pilot, &s, 300.0, 0.5, |sim, _| assert_fuel_held(sim));
}

/// Barres remontées à la main par le joueur, sans l'option : le pilote les laisse, ne s'en alarme pas (aucune cellule
/// dans le cœur), et les enfonce avant de redescendre le combustible.
#[test]
fn les_barres_sorties_par_le_joueur_rentrent_avant_le_combustible() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.maintenance.empty_circuits = false;
    s.maintenance.lift_fuel = true;
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |sim, r| r.ready && sim.bays[..3] == [2, 2, 2]));
    assert!(rods_all_at(&sim, 100.0), "sans l'option, le pilote ne touche pas aux barres");
    sim.post("RODS_ALL_POS_ORDERED", "0").unwrap();
    run(&mut sim, &mut pilot, &s, 200.0, 0.5, |_, _| {});
    assert!(rods_all_at(&sim, 0.0), "{:?}", sim.banks_pos());
    assert_eq!(critical(&pilot), Vec::<String>::new());
    assert_eq!(missing(&pilot.report().maintenance, "Cœur"), None);

    s.maintenance.leave();
    // Contrôlées avant : tant qu'elles descendent, le combustible attend, et le pilote le dit.
    let waits = |sim: &Sim, r: &MaintenanceReport| {
        assert_fuel_held(sim);
        matches!(state_of(r, "Combustible redescendu"), Some(StepState::Doing(text)) if text.french().contains("barres"))
    };
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, waits), "{:?}", pilot.report().maintenance.steps);
    assert!(matches!(state_of(&pilot.report().maintenance, RODS_DOWN), Some(StepState::Doing(_))));
    let back = |sim: &Sim, r: &MaintenanceReport| {
        assert_fuel_held(sim);
        r.job.is_none()
    };
    assert!(wait(&mut sim, &mut pilot, &s, 900.0, back), "{:?}", pilot.report().maintenance.steps);
    assert_eq!(sim.bays, [1, 1, 1, 0, 0, 0, 0, 0, 0]);
}

/// Un banc que le joueur n'a pas activé n'obéit pas : le pilote le lui demande, dans les deux sens, et aucune cellule
/// ne descend avant.
#[test]
fn un_banc_inactif_retient_le_combustible() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.maintenance.empty_circuits = false;
    s.maintenance.lift_rods = true;
    sim.bank_active[1] = false;
    s.enter_maintenance(MaintenanceTarget::Plant);
    let asked = |sim: &Sim, r: &MaintenanceReport| {
        assert_fuel_held(sim);
        asks(r, "active leur banc") && asks(r, "emplacement 2")
    };
    assert!(wait(&mut sim, &mut pilot, &s, 600.0, asked), "{:?}", pilot.report().maintenance.steps);
    assert!(pilot.report().maintenance.ready, "les réparations n'attendent pas les barres");
    run(&mut sim, &mut pilot, &s, 120.0, 0.5, |_, _| {});
    sim.bank_active[1] = true;
    let up = |_: &Sim, r: &MaintenanceReport| state_of(r, RODS_UP) == Some(StepState::Done);
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, up), "{:?}", pilot.report().maintenance.steps);

    sim.bank_active[1] = false;
    s.maintenance.leave();
    assert!(wait(&mut sim, &mut pilot, &s, 600.0, asked), "{:?}", pilot.report().maintenance.steps);
    run(&mut sim, &mut pilot, &s, 300.0, 0.5, |sim, _| assert_eq!(sim.bays[..3], [2, 2, 2]));
    sim.bank_active[1] = true;
    let back = |sim: &Sim, r: &MaintenanceReport| {
        assert_fuel_held(sim);
        r.job.is_none()
    };
    assert!(wait(&mut sim, &mut pilot, &s, 900.0, back), "{:?}", pilot.report().maintenance.steps);
    assert_eq!(sim.bays, [1, 1, 1, 0, 0, 0, 0, 0, 0]);
}

/// Barres posées pendant la remise en service : elles sont en haut, et rentrent avant que leur cellule descende.
#[test]
fn des_barres_posees_en_haut_rentrent_avant_leur_cellule() {
    let (mut sim, mut pilot, mut s) = rods_lifted();
    let rods = sim.more_rods[1].take();
    s.maintenance.leave();
    let asked = |sim: &Sim, r: &MaintenanceReport| {
        assert_fuel_held(sim);
        asks(r, "installe les barres") && sim.bays[..3] == [1, 2, 1]
    };
    assert!(wait(&mut sim, &mut pilot, &s, 600.0, asked), "{:?}", pilot.report().maintenance.steps);
    sim.more_rods[1] = rods.map(|_| SimRods { pos: 0.0, ordered: 0.0, blocked: false });
    let back = |sim: &Sim, r: &MaintenanceReport| {
        assert_fuel_held(sim);
        r.job.is_none()
    };
    assert!(wait(&mut sim, &mut pilot, &s, 900.0, back), "{:?}", pilot.report().maintenance.steps);
    assert_eq!(sim.bays, [1, 1, 1, 0, 0, 0, 0, 0, 0]);
}

/// Changées, les barres sont au joueur : s'il les enfonce lui-même, le pilote ne les remonte pas.
#[test]
fn les_barres_ne_remontent_qu_une_fois() {
    let (mut sim, mut pilot, mut s) = rods_lifted();
    sim.post("RODS_ALL_POS_ORDERED", "100").unwrap();
    assert_eq!(run(&mut sim, &mut pilot, &s, 300.0, 0.5, |_, _| {}), 0);
    assert!(rods_all_at(&sim, 100.0));
    // Remise en service annulée en route : le combustible ressort d'abord, les barres remontent ensuite.
    s.maintenance.leave();
    let lowering = |sim: &Sim, _: &MaintenanceReport| {
        assert_fuel_held(sim);
        sim.bay_moves[0].is_some()
    };
    assert!(wait(&mut sim, &mut pilot, &s, 600.0, lowering), "{:?}", pilot.report().maintenance.steps);
    s.enter_maintenance(MaintenanceTarget::Plant);
    let up = |sim: &Sim, _: &MaintenanceReport| {
        assert_fuel_held(sim);
        rods_all_at(sim, 0.0)
    };
    assert!(wait(&mut sim, &mut pilot, &s, 900.0, up), "{:?}", pilot.report().maintenance.steps);
    assert_eq!(sim.bays, [2, 2, 2, 0, 0, 0, 0, 0, 0]);
}

/// Élément « Barres » sur OFF : le pilote ne bouge ni barres ni combustible, et le dit.
#[test]
fn barres_sur_off_rien_ne_bouge() {
    let (mut sim, mut pilot, mut s) = rods_lifted();
    s.modes.set(Subsystem::Rods, Mode::Manual);
    s.maintenance.leave();
    let told = |_: &Sim, r: &MaintenanceReport| matches!(state_of(r, RODS_DOWN), Some(StepState::Player(_)));
    assert!(wait(&mut sim, &mut pilot, &s, 5.0, told), "{:?}", pilot.report().maintenance.steps);
    run(&mut sim, &mut pilot, &s, 400.0, 0.5, |sim, _| {
        assert!(rods_all_at(sim, 0.0));
        assert_eq!(sim.bays[..3], [2, 2, 2]);
    });
}

/// Barres sorties sur une cellule restée dans le cœur, pompes arrêtées : elles rentrent aussitôt, et le joueur est
/// prévenu.
#[test]
fn des_barres_sorties_sur_une_cellule_rentrent_aussitot() {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.maintenance.empty_circuits = false;
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |_, r| r.ready));
    sim.post("RODS_ALL_POS_ORDERED", "0").unwrap();
    let mut alerted = false;
    for _ in 0..60 {
        run(&mut sim, &mut pilot, &s, 1.0, 0.5, |_, _| {});
        alerted |= critical(&pilot).iter().any(|a| a.contains("enfonce toutes les barres"));
    }
    assert!(alerted && rods_all_at(&sim, 100.0) && sim.core_temp < 60.0, "{:?}, {:.0} °C", sim.banks_pos(), sim.core_temp);
}

/// Remise en service sans cellule ni barres dans le cœur : la main n'est pas rendue barres sorties, sinon le pilote y
/// verrait un démarrage en cours. Posées en haut, elles rentrent, et rien ne démarre.
#[test]
fn la_main_n_est_pas_rendue_barres_sorties() {
    let (mut sim, mut pilot, mut s) = rods_lifted();
    let rods = (sim.more_rods[1].take(), sim.more_rods[2].take());
    sim.rods_out = true;
    sim.bays = [0; FUEL_BAYS];
    s.maintenance.leave();
    let asked = |_: &Sim, r: &MaintenanceReport| asks(r, "installe les barres de contrôle");
    assert!(wait(&mut sim, &mut pilot, &s, 60.0, asked), "{:?}", pilot.report().maintenance.steps);
    run(&mut sim, &mut pilot, &s, 400.0, 0.5, |_, _| {});
    assert!(!pilot.report().maintenance.job.as_ref().unwrap().released);
    (sim.more_rods[1], sim.more_rods[2], sim.rods_out) = (rods.0, rods.1, false);
    assert!(rods_all_at(&sim, 0.0), "posées en haut : {:?}", sim.banks_pos());
    let released = |_: &Sim, r: &MaintenanceReport| r.job.as_ref().is_none_or(|j| j.released);
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, released), "{:?}", pilot.report().maintenance.steps);
    assert!(rods_all_at(&sim, 100.0) || sim.banks_pos().iter().flatten().all(|x| *x >= 99.0));
    // Les cellules reviennent, posées par le joueur : le cœur reste éteint tant qu'il ne démarre pas.
    sim.bays[..3].fill(1);
    run(&mut sim, &mut pilot, &s, 300.0, 0.5, |sim, _| assert_fuel_held(sim));
}

/// Partie du 31/12/2026 : le joueur sort les barres à la main pour les changer, cœur sans combustible. La fenêtre
/// montrait « Démarrage, montée en température », la demande et des alertes de démarrage. Aucun ordre ne part.
#[test]
fn la_maintenance_ne_passe_pas_pour_un_demarrage() {
    let (mut sim, mut pilot, mut s) = emptied_plant();
    sim.bays[..3].fill(2);
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    (sim.rods_pos, sim.rods_ordered) = (0.0, 0.0);
    for r in sim.more_rods.iter_mut().flatten() {
        (r.pos, r.ordered) = (0.0, 0.0);
    }
    let sent = run(&mut sim, &mut pilot, &s, 120.0, 0.5, |_, _| {});
    let report = pilot.report();
    assert_eq!(sent, 0, "{:?}", report.journal.first());
    assert_eq!((report.key.phase.phase, report.key.phase.heating, report.key.shown_demand()), (Phase::Shutdown, false, None));
    let upkeep = report.key.phase.upkeep.expect("en maintenance");
    assert!(!upkeep.restoring && !upkeep.asks && upkeep.detail.french().contains("prêt"), "{upkeep:?}");
    let alerts: Vec<_> = report.alerts.iter().map(|a| a.message.french().to_string()).collect();
    let false_alarm = |text: &String| ["démarr", "Démarr", "condenseur", "Pompe secondaire", "GV"].iter().any(|word| text.contains(word));
    assert!(!alerts.iter().any(false_alarm), "{alerts:?}");

    // La remise en service se lit aussi, puis la phase mesurée revient avec les automatismes.
    s.maintenance.leave();
    run(&mut sim, &mut pilot, &s, 5.0, 0.5, |_, _| {});
    assert!(pilot.report().key.phase.upkeep.is_some_and(|u| u.restoring));
    assert!(wait(&mut sim, &mut pilot, &s, 4000.0, |_, r| r.job.as_ref().is_none_or(|j| j.released)), "{:?}", pilot.report().maintenance.steps);
    run(&mut sim, &mut pilot, &s, 1.0, 0.5, |_, _| {});
    let phase = pilot.report().key.phase;
    assert!(phase.upkeep.is_none() && phase.phase == Phase::Shutdown, "{phase:?}");
}

const CORE_LEVEL: &str = "Cuve du cœur entre 2300 et 2350 sur le cadran du jeu";

/// Cadran « Cuve du cœur » du jeu.
fn core_gauge(sim: &Sim) -> f64 {
    sim.core_water / 48.0
}

/// Maintenance finie sans vider les circuits, avec ces volumes (L) dans la cuve du cœur et le CST.
fn core_level_after_maintenance(core: f64, store: f64) -> (Sim, Pilot, Settings) {
    let (mut sim, mut pilot, mut s) = stopped_plant();
    s.maintenance.empty_circuits = false;
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |_, r| r.ready), "{:?}", pilot.report().maintenance.steps);
    (sim.core_water, sim.store_water) = (core, store);
    s.maintenance.leave();
    (sim, pilot, s)
}

fn assert_core_left_alone(sim: &Sim) {
    assert!(!sim.core_fill && sim.core_drain.position < 0.5 && sim.store_drain.position < 0.5, "{:?}", vents(sim));
}

/// Demande de l'auteur : à la remise en service, la cuve du cœur revient entre 2300 et 2350, trop pleine (le jeu la
/// remplit à 2428 en la réparant) ou trop basse (les pompes primaires remplissent leur circuit), dans toutes les
/// vitesses, que le CST ait de la place ou non.
#[test]
fn la_cuve_du_coeur_revient_a_son_niveau() {
    for (core, store) in [(116_500.0, 50_000.0), (116_500.0, 149_000.0), (113_000.0, 149_900.0), (102_500.0, 100_000.0), (110_200.0, 100_000.0)] {
        for (speed, wall_dt) in [(1.0, 0.2), (4.0, 0.16)] {
            let (mut sim, mut pilot, s) = core_level_after_maintenance(core, store);
            let (mut opened, mut was_open) = (0, false);
            run_at_speed(&mut sim, &mut pilot, &s, 900.0, wall_dt, speed, |sim| {
                let open = sim.core_drain.position > 0.5;
                opened += usize::from(open && !was_open);
                was_open = open;
            });
            let case = format!("{core:.0} L, CST {store:.0} L, ×{speed} : {:.0} sur le cadran", core_gauge(&sim));
            eprintln!("{case}");
            let report = pilot.report().maintenance;
            assert!((2300.0..=2350.0).contains(&core_gauge(&sim)), "{case}, {:?}", report.steps);
            assert!(report.job.is_none() || state_of(&report, CORE_LEVEL) == Some(StepState::Done), "{case}, {:?}", report.steps);
            assert_core_left_alone(&sim);
            // Une seule fois : ni la vanne ni la pompe n'hésitent.
            assert!(opened <= 1 && (core < 112_750.0 || opened == 1), "{case}, {opened} ouvertures");
            assert_filled_in_one_go(&sim);
        }
    }
}

/// Déjà bonne, la cuve du cœur n'est pas touchée.
#[test]
fn la_cuve_du_coeur_au_bon_niveau_reste_comme_elle_est() {
    let (mut sim, mut pilot, s) = core_level_after_maintenance(111_000.0, 100_000.0);
    run(&mut sim, &mut pilot, &s, 400.0, 0.5, |sim, _| assert!(sim.core_drain.position < 0.5 && !sim.core_fill));
    assert!(pilot.report().maintenance.job.is_none(), "{:?}", pilot.report().maintenance.steps);
}

/// Attend que le pilote vide la cuve du cœur trop pleine.
fn core_draining() -> (Sim, Pilot, Settings) {
    let (mut sim, mut pilot, s) = core_level_after_maintenance(116_500.0, 149_000.0);
    let open = |sim: &Sim, _: &MaintenanceReport| sim.core_drain.position > 90.0 && sim.store_drain.position > 90.0;
    assert!(wait(&mut sim, &mut pilot, &s, 400.0, open), "{:?}", pilot.report().maintenance.steps);
    (sim, pilot, s)
}

/// Les vannes ouvertes pour redescendre le niveau ne restent jamais ouvertes sans le pilote : joueur endormi, circuit
/// primaire sur OFF, pilote fermé, retour en maintenance.
#[test]
fn la_vidange_de_la_cuve_du_coeur_ne_reste_pas_ouverte() {
    let (mut sim, mut pilot, s) = core_draining();
    run_at_speed(&mut sim, &mut pilot, &s, 2_000.0, 0.04, 20.0, |_| {});
    assert_core_left_alone(&sim);
    assert!(core_gauge(&sim) > 2000.0, "vidée pendant le sommeil : {:.0}", core_gauge(&sim));
    run_at_speed(&mut sim, &mut pilot, &s, 900.0, 0.2, 1.0, |_| {});
    assert!((2300.0..=2350.0).contains(&core_gauge(&sim)), "au réveil : {:.0}", core_gauge(&sim));

    let (mut sim, mut pilot, mut s) = core_draining();
    s.modes.set(Subsystem::Primary, Mode::Manual);
    run(&mut sim, &mut pilot, &s, 30.0, 0.5, |_, _| {});
    assert_core_left_alone(&sim);

    let (mut sim, mut pilot, s) = core_draining();
    let (mut pilot, s) = relaunched(&mut pilot, &mut sim, &s);
    sim.step(10.0);
    assert_core_left_alone(&sim);
    assert!(wait(&mut sim, &mut pilot, &s, 900.0, |_, r| r.job.is_none()), "{:?}", pilot.report().maintenance.steps);
    assert_core_left_alone(&sim);
    assert!((2300.0..=2350.0).contains(&core_gauge(&sim)), "après une mise à jour : {:.0}", core_gauge(&sim));

    let (mut sim, mut pilot, mut s) = core_draining();
    s.enter_maintenance(MaintenanceTarget::Plant);
    assert!(wait(&mut sim, &mut pilot, &s, 300.0, |_, r| r.ready), "{:?}", pilot.report().maintenance.steps);
    run(&mut sim, &mut pilot, &s, 30.0, 0.5, |_, _| {});
    assert_core_left_alone(&sim);
}

/// La vanne ne coule pas (bloquée dans le jeu) : le pilote le dit au joueur.
#[test]
fn une_cuve_du_coeur_qui_ne_descend_pas_est_signalee() {
    let (mut sim, mut pilot, s) = core_draining();
    let held = sim.core_water;
    let mut seen = false;
    for _ in 0..300 {
        run(&mut sim, &mut pilot, &s, 0.5, 0.5, |_, _| {});
        sim.core_water = held;
        seen |= asks(&pilot.report().maintenance, "RCV Valve");
    }
    assert!(seen, "{:?}", pilot.report().maintenance.steps);
}

/// Partie du 31/12/2026 : deux circuits, pompes primaires neuves posées pendant la maintenance ou pendant la remise en
/// service. Allumées mais à 0 %, elles repartent, et la cuve du cœur finit entre 2300 et 2350.
#[test]
fn les_pompes_neuves_repartent_a_la_remise_en_service() {
    for (known, late) in [(true, false), (false, false), (true, true)] {
        let (mut sim, mut pilot, mut s) = (Sim::cold_shutdown().with_cells(&[90.0, 85.0, 80.0]), Pilot::new(), all_auto());
        s.maintenance.empty_circuits = false;
        sim.prim_switch = [false, known, known];
        run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
        s.enter_maintenance(MaintenanceTarget::Plant);
        assert!(wait(&mut sim, &mut pilot, &s, 400.0, |_, r| r.ready), "{:?}", pilot.report().maintenance.steps);
        if !late {
            (1..LOOPS).for_each(|i| sim.replace_primary_pump(i, true));
        }
        s.maintenance.leave();
        if late {
            sim.prim_switch = [false; LOOPS];
            let asked = wait(&mut sim, &mut pilot, &s, 400.0, |_, r| asks(r, "interrupteur de la pompe primaire"));
            assert!(asked, "{:?}", pilot.report().maintenance.steps);
            (1..LOOPS).for_each(|i| sim.replace_primary_pump(i, true));
        }
        let over = wait(&mut sim, &mut pilot, &s, 2000.0, |_, r| r.job.is_none());
        assert!(over, "known {known}, late {late} : {:?}", pilot.report().maintenance.steps);
        assert!(sim.prim_speed[1] > 49.0 && sim.prim_speed[2] > 49.0, "known {known}, late {late} : {:?}", sim.prim_ordered);
        assert!((2300.0..=2350.0).contains(&core_gauge(&sim)), "{}", core_gauge(&sim));
    }
}
