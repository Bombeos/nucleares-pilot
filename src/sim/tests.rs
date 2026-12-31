//! Tests en boucle fermée : le pilote pilote le faux jeu, comme il piloterait le vrai.

use super::*;
use crate::control::{CommandValue, Handover, Level, LoopState, Mode, Outcome, Pilot, Settings, Subsystem};

/// Fait tourner pilote + faux jeu pendant `seconds` secondes de jeu, avec une lecture toutes les `dt` s.
/// `watch` est appelé après chaque cycle. Renvoie le nombre de commandes réellement envoyées.
pub(super) fn run(sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, seconds: f64, dt: f64, mut watch: impl FnMut(&Sim, f64)) -> usize {
    let mut sent = 0;
    let steps = (seconds / dt).round() as usize;
    for _ in 0..steps {
        let values = sim.values();
        pilot.set_valves(sim.panel());
        for command in pilot.step(&values, settings, dt) {
            let text = command.value.format(&settings.commands);
            if command.trial {
                // ESSAI : comme le vrai pilote, on note sans envoyer.
                pilot.record(&command, text, Outcome::DryRun);
                continue;
            }
            sim.post(&command.variable, &text).unwrap_or_else(|e| panic!("commande refusée : {e}"));
            pilot.record(&command, text, Outcome::Sent);
            sent += 1;
        }
        sim.step(dt);
        watch(sim, sim.time);
    }
    sent
}

/// Centrale en production, barres à `extraction` % : le bore est recalé pour que la chaleur reste
/// la même (cœur comme le jeu : chaleur ∝ (1 − ppm/3500) × (extraction − allumage)).
fn at_extraction(sim: &mut Sim, extraction: f64) {
    sim.rods_pos = 100.0 - extraction;
    sim.rods_ordered = sim.rods_pos;
    sim.boron_ppm = sim.gc.ppm_for(sim.gc.factor, sim.rods_pos, sim.xenon_pct());
}

pub(super) fn all_auto() -> Settings {
    let mut settings = Settings::default();
    // Le faux jeu est calé autour de 300-310 °C (le vrai vise plutôt 350 °C).
    settings.rods.target_temp = 310.0;
    for s in Subsystem::ALL {
        settings.modes.set(s, Mode::Auto);
    }
    settings
}

#[test]
fn le_faux_jeu_est_a_l_equilibre() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    let t0 = sim.core_temp;
    sim.step(60.0);
    assert!((sim.core_temp - t0).abs() < 1.0, "dérive : {} → {}", t0, sim.core_temp);
    let mw: f64 = sim.grid_mw();
    assert!((mw - 800.0).abs() < 15.0, "{mw} MW");
}

#[test]
fn en_manuel_rien_n_est_envoye() {
    let mut sim = Sim::new();
    let mut pilot = Pilot::new();
    let settings = Settings::default();
    let sent = run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    assert_eq!(sent, 0);
    let report = pilot.report();
    assert!(report.subsystems.iter().all(|s| s.state == LoopState::Manual));
}

#[test]
fn tout_en_auto_suit_la_demande_du_reseau() {
    let mut sim = Sim::new();
    let mut pilot = Pilot::new();
    let settings = all_auto();
    let mut max_temp: f64 = 0.0;
    let mut min_level: f64 = 100.0;
    let mut max_pz: f64 = 0.0;
    // Une heure de jeu : la demande passe par 800, 950, 700 et 850 MW.
    let mut worst_late_error: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 3600.0, 0.5, |sim, t| {
        max_temp = max_temp.max(sim.core_temp);
        max_pz = max_pz.max(sim.pz_pressure);
        for l in sim.sg_liquid {
            min_level = min_level.min(l / SG_CAPACITY * 100.0);
        }
        // Erreur de puissance en fin de chaque palier (les 60 dernières secondes avant un changement).
        let phase = t % 3600.0;
        if [540.0..600.0, 1440.0..1500.0, 2340.0..2400.0, 3540.0..3600.0].iter().any(|r| r.contains(&phase)) {
            let mw: f64 = sim.grid_mw();
            worst_late_error = worst_late_error.max((mw - sim.demand_mw).abs());
        }
    });
    let report = pilot.report();
    for sub in &report.subsystems {
        assert!(matches!(sub.state, LoopState::Active), "{:?} : {:?}", sub.subsystem, sub.state);
    }
    let mw: f64 = sim.grid_mw();
    eprintln!(
        "fin : {:.1} °C, {mw:.0} MW pour {:.0}, barres {:.1} %, bore {:.0} ppm, GV {:?}, pz {:.1} bar, vide {:.1} %, \
         max T {max_temp:.1}, min GV {min_level:.1}, max pz {max_pz:.1}, pire écart fin de palier {worst_late_error:.1} MW",
        sim.core_temp,
        sim.demand_mw,
        sim.extraction(),
        sim.boron_ppm,
        sim.sg_liquid.map(|l| (l / SG_CAPACITY * 100.0).round()),
        sim.pz_pressure,
        sim.vacuum(),
    );
    assert!((sim.core_temp - settings.rods.target_temp).abs() < 3.0, "cœur à {:.1} °C", sim.core_temp);
    assert!(max_temp < settings.safety.alarm_temp, "pic à {max_temp:.1} °C");
    assert!(worst_late_error < 0.03 * 950.0, "écart de puissance {worst_late_error:.1} MW");
    for l in sim.sg_liquid {
        let level = l / SG_CAPACITY * 100.0;
        assert!((level - settings.steam_gen.target_power).abs() < 5.0, "GV à {level:.1} %");
    }
    assert!(min_level > 30.0, "GV descendu à {min_level:.1} %");
    assert!(max_pz < PRESSURIZER_OPERATIVE + settings.safety.relief_open_above, "pressuriseur à {max_pz:.1} bar");
    assert!(sim.vacuum() > 98.0, "vide {:.2} %", sim.vacuum());
    let per_minute = report.key.secs_per_game_minute.expect("rythme du temps de jeu mesuré");
    assert!((per_minute - 8.0).abs() < 0.5, "{per_minute:.2} s par minute de jeu");
    assert!(
        !report.alerts.iter().any(|a| a.level == Level::Critical),
        "alertes : {:?}",
        report.alerts
    );
}

#[test]
fn le_bore_ramene_les_barres_dans_la_plage() {
    // Peu de bore : à 800 MW, les barres tiennent le cœur sorties à 35 % seulement (seuil 40 %).
    // Dans le jeu, les ramener à 60 % demande des centaines de ppm : à-coups longs tant qu'elles
    // sont loin de la plage, puis plus courts.
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    at_extraction(&mut sim, 35.0);
    let ppm0 = sim.boron_ppm;
    let mut pilot = Pilot::new();
    let mut settings = all_auto();
    settings.rods.target_temp = 303.0;
    // (Pompes primaires tenues à 50 % : ralenties, le cœur chaufferait moins et ferait moins de xénon.)
    settings.primary.auto = false;
    let mut max_temp: f64 = 0.0;
    let mut min_temp: f64 = 1000.0;
    let mut first_in_band = None;
    run(&mut sim, &mut pilot, &settings, 3.0 * 3600.0, 1.0, |sim, t| {
        if t > 120.0 {
            max_temp = max_temp.max(sim.core_temp);
            min_temp = min_temp.min(sim.core_temp);
        }
        if first_in_band.is_none() && sim.extraction() >= settings.boron.band_low {
            first_in_band = Some(t);
        }
    });
    eprintln!(
        "bore {:.0} ppm, barres {:.1} %, cœur entre {min_temp:.1} et {max_temp:.1} °C, plage atteinte à {:?} s",
        sim.boron_ppm,
        sim.extraction(),
        first_in_band
    );
    assert!(sim.boron_ppm > ppm0 + 300.0, "bore injecté : {ppm0:.0} → {:.0} ppm", sim.boron_ppm);
    assert!(first_in_band.is_some(), "barres restées à {:.1} %", sim.extraction());
    let line = boron_line(&pilot, "Bore pour le milieu de la plage");
    assert!(line.contains("ppm"), "bore visé par le modèle : {line}");
    assert!(sim.extraction() > settings.boron.too_inserted && sim.extraction() < settings.boron.too_withdrawn);
    assert!(max_temp - min_temp < 6.0, "le cœur a bougé de {:.1} °C", max_temp - min_temp);
    assert_eq!(sim.dosage_rate, 0.0, "plus d'injection une fois dans la plage");
}

#[test]
fn la_dilution_ramene_des_barres_trop_sorties() {
    // Trop de bore : les barres doivent être très sorties (~88 %).
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    at_extraction(&mut sim, 88.4);
    let ppm0 = sim.boron_ppm;
    let mut pilot = Pilot::new();
    let mut settings = all_auto();
    settings.rods.target_temp = 303.0;
    run(&mut sim, &mut pilot, &settings, 3.0 * 3600.0, 1.0, |_, _| {});
    eprintln!("dilution : bore {ppm0:.0} → {:.0} ppm, barres {:.1} %", sim.boron_ppm, sim.extraction());
    assert!(sim.boron_ppm < ppm0 - 50.0);
    assert!(sim.extraction() <= settings.boron.too_withdrawn, "barres à {:.1} %", sim.extraction());
    assert_eq!(sim.filter_speed, settings.boron.filter_idle);
}

#[test]
fn passer_le_bore_en_manuel_arrete_l_injection() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    at_extraction(&mut sim, 30.0);
    let mut pilot = Pilot::new();
    let mut settings = all_auto();
    settings.rods.target_temp = 303.0;
    // (Pompes primaires tenues à 50 % : ralenties, le cœur chaufferait moins et ferait moins de xénon.)
    settings.primary.auto = false;
    let mut injecting_seen = false;
    // On avance jusqu'au premier à-coup d'injection (le pilote attend d'abord que le xénon soit stable).
    for _ in 0..3600 {
        run(&mut sim, &mut pilot, &settings, 1.0, 1.0, |_, _| {});
        if sim.dosage_rate > 0.0 {
            injecting_seen = true;
            break;
        }
    }
    assert!(injecting_seen);
    settings.modes.set(Subsystem::Boron, Mode::Manual);
    run(&mut sim, &mut pilot, &settings, 1.0, 1.0, |_, _| {});
    assert_eq!(sim.dosage_rate, 0.0);
}

#[test]
fn la_securite_enfonce_les_barres_si_le_coeur_s_emballe() {
    // Ancien cœur « cinétique » : le cœur comme le jeu ne s'emballe pas (sa chaleur est fixée par
    // les barres), il faut un cœur qui diverge pour voir la sécurité agir.
    let mut sim = Sim::new().kinetic();
    sim.demand_profile = vec![(0.0, 800.0)];
    let mut pilot = Pilot::new();
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::Safety, Mode::Auto);
    // Le joueur sort les barres beaucoup trop (en MANUEL).
    sim.rods_ordered = 100.0 - 80.0;
    let mut max_temp: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 600.0, 0.5, |sim, _| max_temp = max_temp.max(sim.core_temp));
    eprintln!("emballement : max {max_temp:.1} °C, barres {:.1} %", sim.extraction());
    assert!(sim.extraction() < 80.0 - settings.safety.insert_step, "barres non enfoncées ({:.1} %)", sim.extraction());
    assert!(max_temp < 400.0, "pic à {max_temp:.1} °C");
    assert!(!sim.scram, "pas de SCRAM tant que l'option n'est pas cochée");
}

#[test]
fn le_pressuriseur_asperge_en_surpression() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    sim.pz_pressure = PRESSURIZER_OPERATIVE + 8.0;
    let mut pilot = Pilot::new();
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::Pressurizer, Mode::Auto);
    let mut spray_opened = false;
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |sim, _| spray_opened |= sim.spray.actuator == "OPEN");
    assert!(spray_opened);
    assert!(sim.pz_pressure < PRESSURIZER_OPERATIVE + settings.pressurizer.spray_open_above);
    assert_eq!(sim.spray.actuator, "OFF", "vanne refermée puis commutateur remis sur OFF");
    assert!(sim.spray.position <= 0.5);
    // En MANUEL, le pilote ne touche plus à la vanne.
    settings.modes.set(Subsystem::Pressurizer, Mode::Manual);
    sim.pz_pressure = PRESSURIZER_OPERATIVE + 8.0;
    let sent = run(&mut sim, &mut pilot, &settings, 30.0, 0.5, |_, _| {});
    assert_eq!(sent, 0);
}

#[test]
fn le_condenseur_relance_le_vide_et_purge_le_trop_plein() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    // Pompe à vide arrêtée par le joueur, beaucoup d'air (vide à 80 %), condenseur trop plein.
    sim.vacuum_pump = false;
    sim.cond_air = 0.2;
    sim.cond_volume = 0.74 * CONDENSER_CAPACITY;
    let mut pilot = Pilot::new();
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::Condenser, Mode::Auto);
    let mut startup_seen = false;
    let mut purge_seen = false;
    run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |sim, _| {
        startup_seen |= sim.vacuum_pump && sim.vacuum_startup;
        purge_seen |= sim.purge.position > 50.0;
    });
    let level = sim.cond_volume / CONDENSER_CAPACITY * 100.0;
    eprintln!("condenseur : vide {:.2} %, niveau {level:.1} %, purge {:.0} %", sim.vacuum(), sim.purge.position);
    assert!(sim.vacuum_pump, "pompe à vide relancée (START)");
    assert!(startup_seen, "mode STARTUP quand le vide est faible");
    assert!(!sim.vacuum_startup, "mode OPERATIONAL une fois le vide revenu");
    assert_eq!(pilot.report().key.condenser_ready, Some(true), "vide établi ({:.3} bar)", cond_pressure(&sim));
    assert!(purge_seen, "purge ouverte quand le niveau est trop haut");
    assert!(sim.purge.position <= 0.5, "purge refermée ensuite");
    assert!(level < settings.condenser.purge_open_above);
}

/// Sans bore, chaque % de barres pèse 1,4 fois plus qu'à 700 ppm : le modèle du cœur en tient
/// compte (chaleur demandée traduite en position), les barres bougent par petits pas, sans yo-yo.
#[test]
fn sans_bore_les_barres_restent_calmes() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0), (900.0, 900.0)];
    sim.boron_ppm = 0.0;
    sim.rods_pos = sim.gc.onset - sim.gc.factor / (sim.gc.slope_unit * sim.gc.chemistry(0.0, sim.xenon_pct()));
    sim.rods_ordered = sim.rods_pos;
    let mut pilot = Pilot::new();
    // Toute la centrale en AUTO sauf le bore : consigne relevée de 303 à 310 °C, puis +100 MW.
    let mut settings = all_auto();
    settings.modes.set(Subsystem::Boron, Mode::Manual);
    let target = settings.rods.target_temp;
    let mut max_step: f64 = 0.0;
    let mut last = sim.rods_ordered;
    let mut max_temp: f64 = 0.0;
    let (rev0, starts0) = (sim.rod_reversals, sim.rod_starts);
    let mut late = (0, 0);
    let mut late_err: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 2400.0, 0.5, |sim, t| {
        max_step = max_step.max((sim.rods_ordered - last).abs());
        last = sim.rods_ordered;
        max_temp = max_temp.max(sim.core_temp);
        if (t - 1800.0).abs() < 0.25 {
            late = (sim.rod_reversals, sim.rod_starts);
        }
        if t > 1800.0 {
            late_err = late_err.max((sim.core_temp - target).abs());
        }
    });
    let late = (sim.rod_reversals - late.0, sim.rod_starts - late.1);
    let gains = rods_line(&pilot, "Gains");
    let (rev, starts) = (sim.rod_reversals - rev0, sim.rod_starts - starts0);
    eprintln!(
        "sans bore : pas max {max_step:.2} %, cœur {:.2} °C (max {max_temp:.2}, écart final {late_err:.2}), \
         mouvements {starts}, inversions {rev}, dans les 10 dernières minutes {late:?} ; {gains}",
        sim.core_temp
    );
    assert!(gains.contains("chaleur demandée"), "{gains}");
    assert!(max_step <= settings.rods.max_lead + 0.11, "pas de {max_step:.2} %");
    assert!(late_err < 1.0, "cœur à {late_err:.2} °C de sa consigne");
    assert!(max_temp < target + 2.0, "dépassement : {max_temp:.2} °C");
    assert!(late.0 <= 2, "barres en yo-yo : {} inversions en 10 min", late.0);
    assert!(starts <= 120, "barres qui claquent : {starts} mouvements en 40 min");
}

#[test]
fn une_alarme_de_temperature_du_jeu_fait_enfoncer_les_barres() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    let mut pilot = Pilot::new();
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::Safety, Mode::Auto);
    let mut values = sim.values();
    values.insert("ALARMS_ACTIVE".into(), Value::Text("CŒUR - CŒUR HAUTE TEMP".into()));
    let commands = pilot.step(&values, &settings, 0.5);
    assert!(commands.iter().any(|c| c.variable == "RODS_ALL_POS_ORDERED"), "{commands:?}");
    let report = pilot.report();
    assert!(report.alerts.iter().any(|a| a.message.contains("Alarme du jeu")));
    // Sans l'option, l'alarme est seulement affichée.
    let mut pilot = Pilot::new();
    settings.safety.act_on_game_alarm = false;
    let commands = pilot.step(&values, &settings, 0.5);
    assert!(commands.is_empty(), "{commands:?}");
}

#[test]
fn une_alarme_du_condenseur_ne_fait_pas_enfoncer_les_barres() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::Safety, Mode::Auto);
    let mut values = sim.values();
    // Jeu en allemand : condenseur à plus de 60 °C, puis la même alarme avec celle du cœur.
    for (alarms, inserts) in [
        ("KONDENSATOR - KONDENSATOR HOHE TEMPERATUR", false),
        ("KONDENSATOR - KONDENSATOR HOHE TEMPERATUR,KERN - HOHE TEMP.", true),
    ] {
        values.insert("ALARMS_ACTIVE".into(), Value::Text(alarms.into()));
        let mut pilot = Pilot::new();
        let commands = pilot.step(&values, &settings, 0.5);
        assert_eq!(commands.iter().any(|c| c.variable == "RODS_ALL_POS_ORDERED"), inserts, "{alarms} : {commands:?}");
        // Elle reste affichée dans tous les cas.
        assert!(pilot.report().alerts.iter().any(|a| a.message.contains("KONDENSATOR HOHE TEMPERATUR")));
    }
}

#[test]
fn l_essai_calcule_sans_rien_envoyer() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0), (60.0, 950.0)];
    let mut pilot = Pilot::new();
    let mut settings = Settings::default();
    settings.rods.target_temp = 310.0;
    for s in Subsystem::ALL {
        settings.modes.set(s, Mode::Trial);
    }
    let rods_before = sim.rods_ordered;
    let mscv_before = sim.mscv_ordered;
    let sent = run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    assert_eq!(sent, 0, "rien ne doit partir au jeu en ESSAI");
    assert_eq!(sim.rods_ordered, rods_before);
    assert_eq!(sim.mscv_ordered, mscv_before);
    let report = pilot.report();
    assert!(report.journal.iter().any(|e| e.outcome == Outcome::DryRun && e.variable.starts_with("MSCV_")));
    assert!(report.subsystems.iter().all(|s| s.state != LoopState::Manual));
    assert!(!report.alerts.iter().any(|a| a.message.contains("sans effet")), "{:?}", report.alerts);
}

#[test]
fn passer_de_l_essai_a_l_auto_sans_a_coup() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    let mut pilot = Pilot::new();
    let mut settings = Settings::default();
    settings.rods.target_temp = 310.0;
    settings.modes.set(Subsystem::Rods, Mode::Trial);
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    settings.modes.set(Subsystem::Rods, Mode::Auto);
    let mut first: Option<f64> = None;
    for _ in 0..10 {
        let values = sim.values();
        for command in pilot.step(&values, &settings, 0.5) {
            assert!(!command.trial);
            if command.variable == "RODS_ALL_POS_ORDERED"
                && let CommandValue::Number(v) = command.value
            {
                first.get_or_insert(v);
                sim.post(&command.variable, &command.value.format(&settings.commands)).unwrap();
            }
        }
        sim.step(0.5);
    }
    let first = first.expect("le pilote a pris la main");
    assert!((first - 46.6).abs() <= settings.rods.max_lead + 0.1, "premier ordre {first:.2} %");
}

#[test]
fn quitter_l_auto_arrete_le_bore_pour_de_vrai() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    // Peu de bore, barres très enfoncées (à l'équilibre) : le bore veut injecter.
    at_extraction(&mut sim, 30.0);
    let mut pilot = Pilot::new();
    let mut settings = Settings::default();
    settings.rods.target_temp = 303.0;
    settings.modes.set(Subsystem::Boron, Mode::Auto);
    // On avance jusqu'à ce qu'un à-coup d'injection soit en cours.
    for _ in 0..1200 {
        run(&mut sim, &mut pilot, &settings, 0.5, 0.5, |_, _| {});
        if sim.dosage_rate > 0.0 {
            break;
        }
    }
    assert!(sim.dosage_rate > 0.0, "injection en cours");
    // AUTO → ESSAI : l'injection est arrêtée pour de vrai, puis plus rien n'est envoyé.
    settings.modes.set(Subsystem::Boron, Mode::Trial);
    run(&mut sim, &mut pilot, &settings, 1.0, 1.0, |_, _| {});
    assert_eq!(sim.dosage_rate, 0.0);
    // ESSAI → MANUEL : le joueur remet une injection à la main, le pilote n'y touche pas.
    settings.modes.set(Subsystem::Boron, Mode::Manual);
    sim.dosage_rate = 10.0;
    let sent = run(&mut sim, &mut pilot, &settings, 10.0, 0.5, |_, _| {});
    assert_eq!(sent, 0);
    assert_eq!(sim.dosage_rate, 10.0);
}

/// Ligne de la carte du bore.
fn boron_line(pilot: &Pilot, label: &str) -> String {
    let report = pilot.report();
    let boron = report.subsystems.iter().find(|r| r.subsystem == Subsystem::Boron).unwrap();
    boron.lines.iter().find(|(l, _)| l == label).map(|(_, v)| v.to_string()).unwrap_or_default()
}

/// Phase affichée par le pilote et ligne « Action » de la carte du bore.
fn boron_status(pilot: &Pilot) -> (crate::control::Phase, String, LoopState) {
    let report = pilot.report();
    let boron = report.subsystems.iter().find(|r| r.subsystem == Subsystem::Boron).unwrap();
    let action = boron.lines.iter().find(|(label, _)| label == "Action").map(|(_, v)| v.to_string()).unwrap_or_default();
    (report.key.phase.phase, action, boron.state.clone())
}

#[test]
fn a_l_arret_le_bore_prepare_la_dose() {
    // Comme dans la partie de l'auteur : barres enfoncées à fond, presque pas de bore.
    let mut sim = Sim::cold_shutdown();
    let mut pilot = Pilot::new();
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::Boron, Mode::Auto);
    let mut max_filter: f64 = 0.0;
    let mut injecting_seen = false;
    let mut max_temp: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |sim, _| {
        max_filter = max_filter.max(sim.filter_speed);
        injecting_seen |= sim.dosage_rate > 0.0;
        max_temp = max_temp.max(sim.core_temp);
    });
    let (phase, action, state) = boron_status(&pilot);
    eprintln!("préborication : {:.0} ppm, {action}, {state:?}", sim.boron_ppm);
    assert_eq!(phase, crate::control::Phase::Shutdown);
    assert!(injecting_seen, "préborication attendue");
    assert!(sim.boron_ppm >= settings.boron.shutdown_ppm, "bore à {:.0} ppm", sim.boron_ppm);
    assert!(sim.boron_ppm < settings.boron.shutdown_ppm + 20.0, "dépassement : {:.0} ppm", sim.boron_ppm);
    assert_eq!(sim.dosage_rate, 0.0, "injection arrêtée une fois la dose atteinte");
    assert_eq!(max_filter, 0.0, "jamais de dilution à l'arrêt");
    assert_eq!(sim.rods_ordered, 100.0, "le bore ne touche pas aux barres");
    assert!(max_temp < 30.0, "le cœur est resté froid ({max_temp:.1} °C)");
    assert!(matches!(&state, LoopState::Waiting(r) if r.contains("dose prête")), "{state:?}");
}

#[test]
fn la_dose_a_l_arret_respecte_off_essai_et_l_option() {
    let mut settings = Settings::default();
    // Option décochée : rien ne part.
    settings.boron.shutdown_boration = false;
    settings.modes.set(Subsystem::Boron, Mode::Auto);
    let mut sim = Sim::cold_shutdown();
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    assert_eq!(sim.dosage_rate, 0.0);
    // En ESSAI : calculé et noté, jamais envoyé.
    settings.boron.shutdown_boration = true;
    settings.modes.set(Subsystem::Boron, Mode::Trial);
    let sent = run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert_eq!(sent, 0);
    assert_eq!(sim.dosage_rate, 0.0);
    let report = pilot.report();
    assert!(report.journal.iter().any(|e| e.outcome == Outcome::DryRun && e.variable == "CHEM_BORON_DOSAGE_ORDERED_RATE"));
    // En AUTO puis OFF : l'injection continue est arrêtée pour de vrai.
    settings.modes.set(Subsystem::Boron, Mode::Auto);
    run(&mut sim, &mut pilot, &settings, 5.0, 0.5, |_, _| {});
    assert!(sim.dosage_rate > 0.0, "préborication en cours");
    settings.modes.set(Subsystem::Boron, Mode::Manual);
    run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
    assert_eq!(sim.dosage_rate, 0.0, "OFF arrête l'injection");
}

#[test]
fn demarrage_complet_du_bore() {
    // Arrêt à froid, puis le joueur sort les barres : le pilote prépare la dose ; comme dans le jeu,
    // le cœur s'allume à la même position des barres quel que soit le bore (le bore ne change que
    // leur force) : pas de dilution au démarrage. En puissance sans turbines, les barres restent
    // près de l'allumage : le bore n'injecte pas pour rien.
    let mut sim = Sim::cold_shutdown();
    let mut pilot = Pilot::new();
    let mut settings = Settings::default();
    settings.rods.target_temp = 310.0;
    settings.boron.shutdown_ppm = 1500.0;
    for sub in [Subsystem::Boron, Subsystem::Rods, Subsystem::Safety] {
        settings.modes.set(sub, Mode::Auto);
    }
    run(&mut sim, &mut pilot, &settings, 1200.0, 0.5, |_, _| {});
    assert!(sim.boron_ppm >= 1500.0, "dose préparée : {:.0} ppm", sim.boron_ppm);
    let ppm_before = sim.boron_ppm;

    // Le joueur sort lui-même les barres à 10 % d'insertion : le pilote des barres voit un démarrage
    // et prend la suite (approche par paliers, puis montée en température limitée).
    sim.rods_ordered = 10.0;
    let mut phases = Vec::new();
    let mut diluted_while_heating = false;
    let mut startup_dilution = false;
    let mut max_temp: f64 = 0.0;
    let mut max_rate: f64 = 0.0;
    let mut last_temp = sim.core_temp;
    let mut t_power = None;
    let mut injected_before_power = false;
    for _ in 0..(4 * 3600) {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let (phase, _, _) = boron_status(&pilot);
        if phases.last() != Some(&phase) {
            phases.push(phase);
            eprintln!("t={:.0} s : {phase:?}, cœur {:.1} °C, bore {:.0} ppm, barres {:.1} %", sim.time, sim.core_temp, sim.boron_ppm, sim.extraction());
        }
        let rate = sim.core_temp - last_temp;
        last_temp = sim.core_temp;
        max_rate = max_rate.max(rate);
        max_temp = max_temp.max(sim.core_temp);
        if phase == crate::control::Phase::Startup && sim.filter_speed > 0.0 {
            startup_dilution = true;
            let report = pilot.report();
            diluted_while_heating |= report.key.phase.heating && report.key.temp_rate.is_some_and(|r| r > 0.5);
        }
        if phase != crate::control::Phase::Power && sim.dosage_rate > 0.0 && sim.extraction() > 10.0 {
            injected_before_power = true;
        }
        if phase == crate::control::Phase::Power && t_power.is_none() {
            t_power = Some(sim.time);
        }
    }
    let (phase, action, _) = boron_status(&pilot);
    eprintln!(
        "fin : {phase:?}, cœur {:.1} °C, bore {:.0} ppm (avant {ppm_before:.0}), barres {:.1} %, max {max_temp:.1} °C, \
         chauffe max {max_rate:.2} °C/s, puissance à {t_power:?} s, {action}",
        sim.core_temp,
        sim.boron_ppm,
        sim.extraction()
    );
    use crate::control::Phase::*;
    assert_eq!(phases, vec![Shutdown, Startup, Power], "phases vues");
    assert!(!startup_dilution, "pas de dilution au démarrage : le cœur s'allume malgré le bore");
    assert!(!diluted_while_heating, "pas de dilution pendant que le cœur chauffe vite");
    assert!(!injected_before_power, "pas d'injection pendant le démarrage");
    assert_eq!(phase, Power, "le réacteur arrive en puissance");
    assert!((sim.boron_ppm - ppm_before).abs() < 5.0, "bore inchangé à faible puissance : {:.0} ppm", sim.boron_ppm);
    assert!(action.contains("faible puissance"), "{action}");
    assert!(max_temp < settings.safety.alarm_temp, "pic à {max_temp:.1} °C");
    assert!(sim.extraction() < 10.0, "barres près de l'allumage : {:.1} %", sim.extraction());
}

#[test]
fn faible_puissance_le_bore_n_injecte_pas_pour_rien() {
    // Partie de l'auteur du 18/12 : une seule turbine, faible demande, ~1 000 ppm ; les barres tiennent
    // le cœur à ~91 % d'insertion, 5 % au-dessus de l'allumage (l'ancien critère, 2 %, ne voyait pas
    // la faible puissance). Les ramener à 40 % d'insertion demanderait plus que le maximum réglé :
    // le bore ne doit pas injecter. Quand la centrale demande plus de chaleur au cœur, il reprend.
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 20.0)];
    sim.xenon = 0.1;
    // Un quart de la chaleur par unité de CORE_FACTOR : le cœur tient la centrale avec les barres
    // près de l'allumage, comme dans la partie de l'auteur.
    sim.gc.mw_per_factor *= 4.0;
    sim.gc.factor /= 4.0;
    at_extraction(&mut sim, 9.0);
    let mut pilot = Pilot::new();
    let mut settings = all_auto();
    settings.rods.target_temp = 303.0;
    // La centrale se pose à la faible demande, bore sur OFF.
    settings.modes.set(Subsystem::Boron, Mode::Manual);
    run(&mut sim, &mut pilot, &settings, 1800.0, 1.0, |_, _| {});
    let ppm0 = sim.boron_ppm;
    let ext0 = sim.extraction();
    eprintln!("faible puissance : barres {ext0:.1} % de sortie, CORE_FACTOR {:.2}, bore {ppm0:.0} ppm", sim.gc.factor);
    assert!(ext0 > 6.0 && ext0 < 15.0, "barres à {ext0:.1} % de sortie");

    settings.modes.set(Subsystem::Boron, Mode::Auto);
    let mut injected = false;
    run(&mut sim, &mut pilot, &settings, 2.0 * 3600.0, 1.0, |sim, _| injected |= sim.dosage_rate > 0.0);
    let (phase, action, state) = boron_status(&pilot);
    eprintln!("après 2 h : {phase:?}, bore {:.0} ppm, barres {:.1} %, {action} ; {state:?}", sim.boron_ppm, sim.extraction());
    assert_eq!(phase, crate::control::Phase::Power);
    assert!(!injected, "pas d'injection à faible puissance");
    assert!((sim.boron_ppm - ppm0).abs() < 5.0, "bore {ppm0:.0} → {:.0} ppm", sim.boron_ppm);
    assert!(action.contains("faible puissance"), "{action}");
    assert!(
        matches!(&state, LoopState::Waiting(w) if w.contains("ppm") && w.contains("maximum réglé")),
        "raison affichée : {state:?}"
    );

    // La centrale demande quatre fois plus de chaleur au cœur : les barres sortent, la plage
    // redevient atteignable sous le maximum, le bore reprend.
    sim.gc.mw_per_factor /= 4.0;
    run(&mut sim, &mut pilot, &settings, 3600.0, 1.0, |sim, _| injected |= sim.dosage_rate > 0.0);
    eprintln!("chaleur ×4 : bore {:.0} ppm, barres {:.1} %, {}", sim.boron_ppm, sim.extraction(), boron_status(&pilot).1);
    assert!(injected, "injection attendue quand la plage est atteignable");
    assert!(sim.boron_ppm > ppm0 + 100.0, "bore {ppm0:.0} → {:.0} ppm", sim.boron_ppm);
}

/// La partie de l'auteur du 22/12 : réseau à 20 MW, 2 074 ppm, iode 34,8 % et xénon 9,3 % en hausse,
/// barres vers 84 % d'insertion, CORE_FACTOR vers 3,6.
fn partie_22_12() -> (Sim, Settings, Pilot) {
    let mut sim = Sim::new().with_game_poison(34.8, 9.3);
    sim.demand_profile = vec![(0.0, 20.0)];
    sim.gc.onset = 96.25;
    sim.gc.slope_unit = 0.97;
    // Chaleur par unité de CORE_FACTOR : le cœur tient la centrale avec un CORE_FACTOR vers 3,6.
    sim.gc.mw_per_factor = 616.0;
    sim.gc.factor = sim.power_th / sim.gc.mw_per_factor;
    sim.boron_ppm = 2074.0;
    sim.rods_pos = 84.0;
    sim.rods_ordered = 84.0;
    let mut settings = all_auto();
    settings.rods.target_temp = 303.0;
    // (Pompes primaires tenues à 50 % : ralenties, le cœur chaufferait moins et ferait moins de xénon.)
    settings.primary.auto = false;
    // La centrale se pose à la faible demande, bore sur OFF ; puis on remet le bore et le poison
    // du moment où l'auteur a lancé le pilote.
    settings.modes.set(Subsystem::Boron, Mode::Manual);
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 1800.0, 1.0, |_, _| {});
    let mut sim = sim.with_game_poison(34.8, 9.3);
    sim.boron_ppm = 2074.0;
    run(&mut sim, &mut pilot, &settings, 300.0, 1.0, |_, _| {});
    settings.modes.set(Subsystem::Boron, Mode::Auto);
    (sim, settings, pilot)
}

#[test]
fn le_bore_ne_monte_pas_quand_le_xenon_s_accumule_a_faible_puissance() {
    let (mut sim, settings, mut pilot) = partie_22_12();
    let (ppm0, xenon0) = (sim.boron_ppm, sim.xenon_pct());
    let mut next = 0.0;
    let mut injected = None;
    // 30 h de jeu.
    let start = sim.time;
    run(&mut sim, &mut pilot, &settings, 30.0 * 60.0 * 8.0, 1.0, |sim, t| {
        if sim.dosage_rate > 0.0 && injected.is_none() {
            injected = Some(((t - start) / 480.0, sim.xenon_pct()));
        }
        if t >= next {
            next = t + 1440.0;
            eprintln!(
                "{:4.1} h : CF {:.2}, xénon {:.1}, iode {:.1}, bore {:.0} ppm, insertion {:.1} %, cœur {:.1} °C",
                (t - start) / 480.0, sim.gc.factor, sim.xenon_pct(), sim.gc.iodine_pct, sim.boron_ppm, sim.rods_pos, sim.core_temp
            );
        }
    });
    let (_, action, state) = boron_status(&pilot);
    eprintln!("{action} ; {state:?} ; première injection {injected:?}");
    assert!(sim.xenon_pct() > xenon0 + 30.0, "le xénon s'est accumulé : {:.1} %", sim.xenon_pct());
    assert_eq!(injected, None, "pas d'injection pendant que le xénon monte (h, xénon)");
    assert!(sim.boron_ppm <= ppm0 + 1.0, "bore {ppm0:.0} → {:.0} ppm", sim.boron_ppm);
    assert!(action.contains("aucune"), "{action}");
}

#[test]
fn le_xenon_qui_s_accumule_fait_diluer_sans_eteindre_le_coeur() {
    // La suite de la même partie, avec trop de bore déjà injecté (2 900 ppm) : le xénon fait sortir
    // les barres jusque sous 20 % d'insertion, le pilote retire du bore et le cœur reste à sa
    // température.
    let (mut sim, settings, mut pilot) = partie_22_12();
    sim.boron_ppm = 2900.0;
    let (mut min_temp, mut max_temp, mut max_ext, mut min_factor) = (1000.0f64, 0.0f64, 0.0f64, 100.0f64);
    let (mut diluted, mut injected) = (false, false);
    let start = sim.time;
    run(&mut sim, &mut pilot, &settings, 40.0 * 60.0 * 8.0, 1.0, |sim, t| {
        diluted |= sim.filter_speed > 0.0;
        injected |= sim.dosage_rate > 0.0;
        if t > start + 600.0 {
            min_temp = min_temp.min(sim.core_temp);
            max_temp = max_temp.max(sim.core_temp);
            min_factor = min_factor.min(sim.gc.factor);
            max_ext = max_ext.max(sim.extraction());
        }
    });
    eprintln!(
        "xénon {:.1} %, bore 2900 → {:.0} ppm, barres sorties à {:.1} % (max {max_ext:.1}), cœur {min_temp:.1}-{max_temp:.1} °C, CF min {min_factor:.2}",
        sim.xenon_pct(),
        sim.boron_ppm,
        sim.extraction()
    );
    assert!(diluted, "dilution attendue");
    assert!(!injected, "pas d'injection");
    assert!(sim.boron_ppm < 2800.0, "bore {:.0} ppm", sim.boron_ppm);
    assert!(max_ext < 90.0, "barres sorties à {max_ext:.1} %");
    assert!(max_temp - min_temp < 6.0, "le cœur a bougé de {:.1} °C", max_temp - min_temp);
    assert!(min_factor > 1.0, "le cœur s'est presque éteint : CORE_FACTOR {min_factor:.2}");
}

#[test]
fn la_filtration_est_annoncee_des_heures_a_l_avance() {
    // Trop de bore (2 900 ppm), iode déjà haut, carte du bore sur OFF : le pilote annonce quand les barres passeront
    // sous 20 % d'insertion, et jusqu'où monte le xénon. On laisse faire pour comparer.
    // (Barres gardées dans leur plage idéale : sinon, le pilote annonce le meilleur niveau de bore.)
    let (sim, mut settings, mut pilot) = partie_22_12();
    settings.boron.auto_level = false;
    settings.modes.set(Subsystem::Boron, Mode::Manual);
    let mut sim = sim.with_game_poison(60.0, 28.0);
    sim.boron_ppm = 2900.0;
    sim.gc.mw_per_factor = 660.0;
    run(&mut sim, &mut pilot, &settings, 900.0, 1.0, |_, _| {});
    let card = |pilot: &Pilot| {
        let report = pilot.report();
        report.subsystems.iter().find(|s| s.subsystem == Subsystem::Boron).unwrap().lines.clone()
    };
    let outlook = pilot.xenon_forecast().outlook.expect("prévision");
    eprintln!("{outlook:?}\n{:#?}", card(&pilot));
    let Some(crate::control::xenon::Verdict::Filter { in_min, ppm }) = outlook.verdict else { panic!("{:?}", outlook.verdict) };
    assert!(in_min > 180.0, "annoncé {in_min:.0} min avant");
    assert!((1700.0..2650.0).contains(&ppm), "jusqu'à {ppm:.0} ppm");
    assert!(card(&pilot).iter().any(|(l, v)| l == "Barres prévues" && v.contains("filtrer")));
    let warned = |pilot: &Pilot| pilot.report().alerts.iter().any(|a| a.message.contains("remets la carte Bore sur AUTO"));
    assert!(warned(&pilot), "{:?}", pilot.report().alerts);

    let start = sim.time;
    let mut crossed = None;
    run(&mut sim, &mut pilot, &settings, (in_min + 120.0) * 8.0, 1.0, |sim, t| {
        if sim.extraction() > 80.0 && crossed.is_none() {
            crossed = Some((t - start) / 8.0);
        }
    });
    let crossed = crossed.expect("les barres ont passé le seuil");
    eprintln!("seuil passé après {crossed:.0} min, prévu {in_min:.0}");
    assert!((crossed - in_min).abs() < 0.2 * in_min, "seuil passé après {crossed:.0} min, prévu {in_min:.0}");
    let (label, value) = card(&pilot).into_iter().find(|(l, _)| l == "Prévision vérifiée").expect("contrôle");
    eprintln!("{label} : {value}");
}

#[test]
fn a_forte_puissance_le_bore_attend_que_le_xenon_se_stabilise() {
    // 800 MW, barres sorties à 35 % seulement : le bore peut les ramener dans la plage, mais le
    // xénon s'accumule encore. Le pilote attend qu'il se stabilise, puis injecte.
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    sim.xenon = 0.6;
    at_extraction(&mut sim, 32.0);
    let ppm0 = sim.boron_ppm;
    let mut pilot = Pilot::new();
    let mut settings = all_auto();
    settings.rods.target_temp = 303.0;
    // (Pompes primaires tenues à 50 % : ralenties, le cœur chaufferait moins et ferait moins de xénon.)
    settings.primary.auto = false;
    let mut first = None;
    let mut waiting = String::new();
    for _ in 0..40 {
        run(&mut sim, &mut pilot, &settings, 600.0, 1.0, |sim, t| {
            if sim.dosage_rate > 0.0 && first.is_none() {
                first = Some((t, sim.xenon));
            }
        });
        if first.is_none() && sim.time > 900.0 {
            waiting = format!("{:?}", boron_status(&pilot).2);
        }
    }
    let equilibrium = sim.power_th / 3000.0;
    eprintln!(
        "première injection {first:?} (xénon à l'équilibre {equilibrium:.3}), bore {ppm0:.0} → {:.0} ppm, barres {:.1} % ; {waiting}",
        sim.boron_ppm,
        sim.extraction()
    );
    let (at, xenon) = first.expect("injection une fois le xénon stable");
    assert!(at > 1800.0 && xenon > 0.95 * equilibrium, "injection à {at:.0} s, xénon {xenon:.3}");
    assert!(waiting.contains("xénon monte encore"), "{waiting}");
    assert!(sim.boron_ppm > ppm0 + 100.0, "bore {ppm0:.0} → {:.0} ppm", sim.boron_ppm);
    assert!(sim.extraction() > settings.boron.too_inserted, "barres à {:.1} %", sim.extraction());
}

#[test]
fn a_l_arret_suivant_le_bore_remet_la_dose() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    let mut pilot = Pilot::new();
    let mut settings = Settings::default();
    settings.rods.target_temp = 303.0;
    // Dose d'arrêt au-dessus du bore de la production (~1990 ppm dans le faux jeu).
    let dose = (sim.boron_ppm / 100.0).ceil() * 100.0 + 300.0;
    settings.boron.shutdown_ppm = dose;
    settings.modes.set(Subsystem::Boron, Mode::Auto);
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    assert_eq!(boron_status(&pilot).0, crate::control::Phase::Power);
    // Le joueur enfonce les barres : rien tant qu'elles ne sont pas en bas, puis reborication.
    sim.rods_ordered = 100.0;
    let mut injected_while_moving = false;
    let mut reboration_seen = false;
    for _ in 0..1200 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        if sim.dosage_rate > 0.0 && sim.extraction() > 5.0 {
            injected_while_moving = true;
        }
        let (_, action, _) = boron_status(&pilot);
        reboration_seen |= action.starts_with("reborication");
    }
    let (phase, action, _) = boron_status(&pilot);
    eprintln!("reborication : {phase:?}, {:.0} ppm, {action}", sim.boron_ppm);
    assert!(!injected_while_moving, "pas d'injection avant que les barres soient en bas");
    assert!(reboration_seen, "reborication attendue");
    assert_eq!(phase, crate::control::Phase::Shutdown);
    assert!(sim.boron_ppm >= dose, "{:.0} ppm", sim.boron_ppm);
    assert_eq!(sim.dosage_rate, 0.0);
}

#[test]
fn trop_de_bore_pour_demarrer_fait_diluer() {
    // Barres sorties à fond, mais trop de bore : le cœur n'atteint pas sa consigne.
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    sim.boron_ppm = 3000.0;
    sim.rods_pos = 0.0;
    sim.rods_ordered = 0.0;
    let mut pilot = Pilot::new();
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::Boron, Mode::Auto);
    let mut filtering = false;
    run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |sim, _| filtering |= sim.filter_speed > 0.0);
    eprintln!("démarrage impossible : bore {:.0} ppm, cœur {:.1} °C", sim.boron_ppm, sim.core_temp);
    assert!(filtering, "dilution attendue");
    assert!(sim.boron_ppm < 3000.0);
}

// ---------------------------------------------------------------------------------------------
// Cœur : démarrage et arrêt sur ordre du joueur, comme dans un vrai REP.

use crate::control::{CoreOrder, CoreProgram, Phase};

/// Arrêt à froid avec la dose de bore déjà prête (1500 ppm suffisent au faux jeu barres sorties).
fn cold_with_dose() -> (Sim, Settings) {
    let mut sim = Sim::cold_shutdown();
    sim.boron_ppm = 1500.0;
    let mut settings = Settings::default();
    settings.rods.target_temp = 310.0;
    settings.boron.shutdown_ppm = 1500.0;
    for sub in [Subsystem::Boron, Subsystem::Rods, Subsystem::Safety] {
        settings.modes.set(sub, Mode::Auto);
    }
    (sim, settings)
}

fn rods_report(pilot: &Pilot) -> crate::control::SubsystemReport {
    pilot.report().subsystems.iter().find(|r| r.subsystem == Subsystem::Rods).unwrap().clone()
}

pub(super) fn rods_line(pilot: &Pilot, label: &str) -> String {
    rods_report(pilot).lines.iter().find(|(l, _)| l == label).map(|(_, v)| v.to_string()).unwrap_or_default()
}

#[test]
fn sans_ordre_le_coeur_reste_a_l_arret() {
    let (mut sim, settings) = cold_with_dose();
    let mut pilot = Pilot::new();
    let mut max_temp: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 1800.0, 0.5, |sim, _| max_temp = max_temp.max(sim.core_temp));
    let report = pilot.report();
    assert_eq!(report.key.core_program, Some(CoreProgram::Shutdown));
    assert_eq!(sim.rods_ordered, 100.0, "le pilote ne sort pas les barres tout seul");
    assert!(max_temp < 25.0, "cœur resté froid ({max_temp:.1} °C)");
    let state = rods_report(&pilot).state;
    assert!(matches!(&state, LoopState::Waiting(r) if r.contains("Démarrer le réacteur")), "{state:?}");
}

#[test]
fn le_demarrage_attend_les_pompes_primaires_et_la_dose_de_bore() {
    let mut sim = Sim::cold_shutdown();
    let pumps = sim.prim_ordered;
    sim.prim_ordered = [0.0; LOOPS];
    sim.prim_speed = [0.0; LOOPS];
    let (_, mut settings) = cold_with_dose();
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 10.0, 0.5, |_, _| {});
    settings.rods.order(CoreOrder::Start);
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    let state = rods_report(&pilot).state;
    eprintln!("avant démarrage : {state:?}");
    assert!(matches!(&state, LoopState::Waiting(r) if r.contains("pompe primaire") && r.contains("dose de bore")), "{state:?}");
    assert_eq!(sim.rods_ordered, 100.0, "pas de retrait tant que les vérifications ne sont pas bonnes");
    assert_eq!(pilot.report().key.core_program, Some(CoreProgram::Run), "l'ordre est retenu");

    // Le joueur démarre les pompes ; le bore finit sa dose ; alors seulement les barres sortent.
    sim.prim_ordered = pumps;
    let mut withdrawn_before_dose = false;
    let mut t_withdraw = None;
    for _ in 0..1500 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        if sim.rods_ordered < 100.0 && t_withdraw.is_none() {
            t_withdraw = Some(sim.time);
            withdrawn_before_dose |= sim.boron_ppm < settings.boron.shutdown_ppm - settings.boron.shutdown_band.max(1.0);
        }
    }
    eprintln!("retrait à {t_withdraw:?} s, bore {:.0} ppm, barres {:.1} %", sim.boron_ppm, sim.extraction());
    assert!(t_withdraw.is_some(), "le démarrage a commencé");
    assert!(!withdrawn_before_dose, "dose prête avant de sortir les barres");
    let programme = rods_line(&pilot, "Programme");
    assert!(programme.contains("approche") || programme.contains("montée en température"), "{programme}");
}

#[test]
fn demarrage_puis_mise_a_l_arret_sur_ordre() {
    let (mut sim, mut settings) = cold_with_dose();
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    settings.rods.order(CoreOrder::Start);

    // Démarrage : approche par paliers, puis chauffe à vitesse limitée jusqu'à la consigne.
    let mut steps_seen = Vec::new();
    let mut max_temp: f64 = 0.0;
    let mut temps = std::collections::VecDeque::new();
    let mut max_rate_30s: f64 = 0.0;
    let mut t_power = None;
    let mut critical = Vec::new();
    for _ in 0..(3 * 3600) {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let programme = rods_line(&pilot, "Programme");
        let step = programme.split(" : ").nth(1).unwrap_or("").to_string();
        if steps_seen.last() != Some(&step) {
            eprintln!("t={:.0} s : {programme}, cœur {:.1} °C, barres {:.1} %, bore {:.0} ppm", sim.time, sim.core_temp, sim.extraction(), sim.boron_ppm);
            steps_seen.push(step);
        }
        max_temp = max_temp.max(sim.core_temp);
        temps.push_back(sim.core_temp);
        if temps.len() > 30 {
            let first = temps.pop_front().unwrap();
            max_rate_30s = max_rate_30s.max((sim.core_temp - first) / 30.0);
        }
        let report = pilot.report();
        if report.key.phase.phase == Phase::Power && t_power.is_none() {
            t_power = Some(sim.time);
        }
        // Le pressuriseur est sur OFF ici (sa surpression n'est pas l'affaire du cœur) : seules
        // comptent les alertes des barres et celles de la température du cœur.
        critical.extend(
            report
                .alerts
                .iter()
                .filter(|a| a.level == Level::Critical && (a.subsystem == Subsystem::Rods || a.message.contains("cœur")))
                .map(|a| a.message.to_string()),
        );
    }
    eprintln!("en puissance à {t_power:?} s, max {max_temp:.1} °C, chauffe max sur 30 s {max_rate_30s:.2} °C/s");
    assert!(steps_seen.iter().any(|s| s.contains("approche")), "{steps_seen:?}");
    assert!(steps_seen.iter().any(|s| s.contains("montée en température")), "{steps_seen:?}");
    assert!(steps_seen.last().unwrap().contains("maintien"), "{steps_seen:?}");
    assert!(t_power.is_some(), "le réacteur arrive en puissance");
    assert!(max_temp < settings.safety.alarm_temp, "pic à {max_temp:.1} °C");
    assert!(max_rate_30s < 2.0 * settings.rods.heatup_rate, "chauffe trop rapide : {max_rate_30s:.2} °C/s");
    assert!((sim.core_temp - settings.rods.target_temp).abs() < 10.0, "cœur à {:.1} °C", sim.core_temp);
    assert!(critical.is_empty(), "{critical:?}");

    // Mise à l'arrêt : insertion de toutes les barres (aucune turbine couplée ici), refroidissement
    // comme dans le jeu, puis reborication.
    let mut sim = sim.with_game_cooling();
    settings.rods.order(CoreOrder::Stop);
    let mut stop_steps = Vec::new();
    let mut reboration_seen = false;
    let mut withdrawn_again = false;
    let mut t_shutdown = None;
    for _ in 0..3600 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let programme = rods_line(&pilot, "Programme");
        if stop_steps.last() != Some(&programme) {
            eprintln!("t={:.0} s : {programme}, cœur {:.1} °C, barres {:.1} %, bore {:.0} ppm", sim.time, sim.core_temp, sim.extraction(), sim.boron_ppm);
            stop_steps.push(programme.clone());
        }
        let report = pilot.report();
        if report.key.core_program == Some(CoreProgram::Shutdown) && t_shutdown.is_none() {
            t_shutdown = Some(sim.time);
        }
        withdrawn_again |= t_shutdown.is_some() && sim.rods_ordered < 100.0;
        let (_, action, _) = boron_status(&pilot);
        reboration_seen |= action.starts_with("reborication");
    }
    assert!(!stop_steps.iter().any(|s| s.contains("découplage")), "rien à découpler : {stop_steps:?}");
    assert!(stop_steps.iter().any(|s| s.contains("insertion")), "{stop_steps:?}");
    assert!(t_shutdown.is_some(), "mise à l'arrêt terminée");
    assert_eq!(sim.rods_ordered, 100.0, "toutes les barres enfoncées");
    assert!(!withdrawn_again, "pas de redémarrage tout seul");
    // Bore inchangé à faible puissance : la dose d'arrêt est restée en place (sinon reborication).
    assert!(
        reboration_seen || sim.boron_ppm >= settings.boron.shutdown_ppm - settings.boron.shutdown_band,
        "le bore remet la dose d'arrêt ({:.0} ppm)",
        sim.boron_ppm
    );
    let report = pilot.report();
    assert_eq!(report.key.phase.phase, Phase::Shutdown);
}

/// Démarrage complet sur ordre, cœur « comme le jeu » (voir [`Sim::cold_touchy_core`]). Renvoie
/// (température max, chauffe max sur 30 s, SCRAM vu, injection d'urgence vue, extraction mini en
/// régulation) et laisse le faux jeu dans son état final.
fn touchy_startup(settings: &mut Settings, sim: &mut Sim, pilot: &mut Pilot, seconds: f64) -> (f64, f64, bool, bool, f64) {
    run(sim, pilot, settings, 60.0, 0.5, |_, _| {});
    settings.rods.order(CoreOrder::Start);
    let mut max_temp: f64 = 0.0;
    let mut steps_seen = Vec::new();
    let mut temps = std::collections::VecDeque::new();
    let mut max_rate_30s: f64 = 0.0;
    let mut scram_seen = false;
    let mut emergency_seen = false;
    let mut min_ext_hot: f64 = 100.0;
    for _ in 0..(seconds as usize) {
        run(sim, pilot, settings, 1.0, 0.5, |_, _| {});
        let programme = rods_line(pilot, "Programme");
        if steps_seen.last() != Some(&programme) {
            eprintln!(
                "t={:.0} s : {programme}, cœur {:.1} °C, barres {:.1} % (insertion {:.1} %), bore {:.0} ppm",
                sim.time,
                sim.core_temp,
                sim.extraction(),
                sim.rods_pos,
                sim.boron_ppm
            );
            steps_seen.push(programme);
        }
        max_temp = max_temp.max(sim.core_temp);
        temps.push_back(sim.core_temp);
        if temps.len() > 30 {
            let first = temps.pop_front().unwrap();
            max_rate_30s = max_rate_30s.max((sim.core_temp - first) / 30.0);
        }
        scram_seen |= sim.scram;
        let (_, action, _) = boron_status(pilot);
        emergency_seen |= action.contains("URGENCE");
        if sim.core_temp > 300.0 {
            min_ext_hot = min_ext_hot.min(sim.extraction());
        }
    }
    eprintln!(
        "fin : cœur {:.1} °C, barres {:.1} %, bore {:.0} ppm, max {max_temp:.1} °C, chauffe max sur 30 s {max_rate_30s:.2} °C/s, \
         SCRAM {scram_seen}, urgence {emergency_seen}, extraction mini à chaud {min_ext_hot:.1} %",
        sim.core_temp,
        sim.extraction(),
        sim.boron_ppm,
    );
    (max_temp, max_rate_30s, scram_seen, emergency_seen, min_ext_hot)
}

pub(super) fn touchy_settings() -> Settings {
    // Réglages par défaut (cœur visé 350 °C, dose d'arrêt 700 ppm), cœur, bore et sécurités en AUTO.
    let mut settings = Settings::default();
    for sub in [Subsystem::Boron, Subsystem::Rods, Subsystem::Safety] {
        settings.modes.set(sub, Mode::Auto);
    }
    settings
}

/// Défaut constaté dans le jeu le 2026-12-17 et reproduit ici : avec l'ancien plancher du
/// régulateur (94 % d'insertion) et des paliers de 5 %, le cœur restait sur-critique barres au
/// plancher, et le bore attendait que la température se stabilise : emballement jusqu'au SCRAM.
#[test]
fn cœur_comme_le_jeu_l_ancien_plancher_laissait_le_coeur_s_emballer() {
    let mut settings = touchy_settings();
    settings.rods.regulation_floor = 6.0;
    settings.rods.approach_increment = 5.0;
    settings.modes.set(Subsystem::Boron, Mode::Manual);
    settings.modes.set(Subsystem::Safety, Mode::Manual);
    let mut sim = Sim::cold_touchy_core();
    let mut pilot = Pilot::new();
    let (max_temp, ..) = touchy_startup(&mut settings, &mut sim, &mut pilot, 3600.0);
    assert!(max_temp > 420.0, "le défaut n'est plus reproduit : max {max_temp:.1} °C");
}

/// Même cœur, réglages par défaut : approche par paliers de 1 %, régulateur jusqu'à 99 %
/// d'insertion. Le cœur est tenu à 350 °C sans alarme ni SCRAM.
#[test]
fn cœur_comme_le_jeu_demarrage_tenu_a_350() {
    let mut settings = touchy_settings();
    let mut sim = Sim::cold_touchy_core();
    let mut pilot = Pilot::new();
    let (max_temp, max_rate_30s, scram, _, min_ext_hot) = touchy_startup(&mut settings, &mut sim, &mut pilot, 2.0 * 3600.0);
    assert!(!scram, "pas de SCRAM");
    assert!(max_temp < settings.safety.alarm_temp, "pic à {max_temp:.1} °C");
    assert!(max_rate_30s < 2.0 * settings.rods.heatup_rate, "chauffe trop rapide : {max_rate_30s:.2} °C/s");
    assert!((sim.core_temp - 350.0).abs() < 5.0, "cœur à {:.1} °C", sim.core_temp);
    assert!(min_ext_hot < 6.0, "le régulateur est bien descendu sous l'ancien plancher ({min_ext_hot:.1} %)");
    assert!(rods_line(&pilot, "Programme").contains("maintien"), "{}", rods_line(&pilot, "Programme"));
}

/// Barres sorties à fond à la main sur la centrale en production : le cœur monte vers 410 °C. Le
/// bore en AUTO lance la borication d'urgence dès l'alarme (390 °C), sans attendre que la
/// température se stabilise, et le cœur redescend sous l'alarme sans SCRAM.
#[test]
fn borication_d_urgence_si_le_coeur_depasse_l_alarme() {
    // Ancien cœur « cinétique » (voir la_securite_enfonce_les_barres_si_le_coeur_s_emballe) : avec
    // le cœur comme le jeu, barres sorties à fond, il faudrait des centaines de ppm, c'est le
    // SCRAM qui protège.
    let mut sim = Sim::new().kinetic();
    sim.demand_profile = vec![(0.0, 800.0)];
    sim.rods_ordered = 0.0;
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::Boron, Mode::Auto);
    let mut pilot = Pilot::new();
    let mut max_temp: f64 = 0.0;
    let mut t_emergency = None;
    let mut back_under_alarm = false;
    let mut before_alarm = false;
    for _ in 0..3600 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |sim, _| max_temp = max_temp.max(sim.core_temp));
        let (_, action, _) = boron_status(&pilot);
        if action.contains("URGENCE") {
            if t_emergency.is_none() {
                t_emergency = Some(sim.core_temp);
            }
        } else if sim.dosage_rate > 0.0 && t_emergency.is_none() {
            before_alarm = true;
        }
        back_under_alarm |= t_emergency.is_some() && sim.core_temp < settings.safety.alarm_temp - 5.0;
    }
    let (_, action, _) = boron_status(&pilot);
    eprintln!("urgence à {t_emergency:?} °C, max {max_temp:.1} °C, fin {:.1} °C, bore {:.0} ppm, {action}", sim.core_temp, sim.boron_ppm);
    let at = t_emergency.expect("borication d'urgence attendue");
    assert!(at >= settings.safety.alarm_temp - 1.0, "déclenchée trop tôt ({at:.1} °C)");
    assert!(!before_alarm, "pas d'injection avant l'alarme : les barres ne sont pas au plancher");
    assert!(max_temp < settings.safety.scram_temp, "pic à {max_temp:.1} °C");
    assert!(back_under_alarm, "le cœur est redescendu sous l'alarme");
    assert!(!sim.scram);
}

/// Seuil de SCRAM : sécurités en AUTO, insertion et SCRAM réglés au même seuil (420 °C) pour voir
/// le SCRAM partir. Sécurités sur OFF : pas de SCRAM, mais une alerte le dit.
#[test]
fn scram_automatique_a_420() {
    let start = || {
        let mut sim = Sim::cold_touchy_core();
        sim.set_core_temp(380.0);
        sim.power_th = 300.0;
        sim.rods_pos = 90.0;
        sim.rods_ordered = 90.0;
        sim
    };
    let mut settings = Settings::default();
    assert_eq!((settings.safety.alarm_temp, settings.safety.action_temp, settings.safety.scram_temp), (390.0, 400.0, 420.0));
    settings.safety.action_temp = 420.0;
    // Sinon la sécurité enfonce les barres dès que le cœur monte de plus de 2 °C/s, avant 420 °C.
    settings.safety.temp_rate_act = 50.0;
    settings.modes.set(Subsystem::Safety, Mode::Auto);
    let mut sim = start();
    let mut pilot = Pilot::new();
    // Le pilote lit la température, puis le faux jeu avance : le SCRAM part au cycle qui a lu 420 °C.
    let mut seen = (sim.core_temp, sim.core_temp);
    let mut scram_at = None;
    run(&mut sim, &mut pilot, &settings, 600.0, 0.5, |sim, _| {
        if sim.scram && scram_at.is_none() {
            scram_at = Some(seen);
        }
        seen = (seen.1, sim.core_temp);
    });
    eprintln!("SCRAM : cœur lu à {scram_at:?} °C (avant-dernière et dernière lecture)");
    let (before, read) = scram_at.expect("SCRAM attendu");
    assert!(before < 420.0 && read >= 420.0, "SCRAM envoyé dès la première lecture à 420 °C ({before:.1} puis {read:.1} °C)");

    settings.modes.set(Subsystem::Safety, Mode::Manual);
    let mut sim = start();
    let mut pilot = Pilot::new();
    let mut warned = false;
    for _ in 0..600 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        warned |= pilot.report().alerts.iter().any(|a| a.message.contains("Sécurités » est sur OFF"));
        if sim.core_temp > 430.0 {
            break;
        }
    }
    assert!(!sim.scram, "OFF : rien n'est envoyé");
    assert!(warned, "le joueur est prévenu");
}

#[test]
fn apres_un_scram_le_pilote_ne_redemarre_pas() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    let mut pilot = Pilot::new();
    let mut settings = Settings::default();
    settings.rods.target_temp = sim.core_temp;
    settings.modes.set(Subsystem::Rods, Mode::Auto);
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert_eq!(pilot.report().key.core_program, Some(CoreProgram::Run), "en puissance, le pilote garde la production");

    // SCRAM dans le jeu, puis le joueur réarme.
    sim.scram = true;
    run(&mut sim, &mut pilot, &settings, 30.0, 0.5, |_, _| {});
    sim.scram = false;
    let mut warned = false;
    let mut withdrawn = false;
    for _ in 0..900 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |sim, _| withdrawn |= sim.rods_ordered < 100.0);
        warned |= pilot
            .report()
            .alerts
            .iter()
            .any(|a| a.level == Level::Warning && a.subsystem == Subsystem::Rods && a.message.contains("ne redémarre pas seul"));
    }
    let report = pilot.report();
    eprintln!("après SCRAM : {:?}, {}", report.key.core_program, rods_line(&pilot, "Programme"));
    assert!(!withdrawn, "les barres restent enfoncées");
    assert_eq!(report.key.core_program, Some(CoreProgram::Shutdown));
    assert!(warned, "le joueur est prévenu");

    // Le joueur donne l'ordre : alors seulement le pilote redémarre.
    settings.rods.order(CoreOrder::Start);
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    assert!(sim.rods_ordered < 100.0, "redémarrage sur ordre");
}

#[test]
fn l_essai_du_demarrage_n_envoie_rien() {
    let (mut sim, mut settings) = cold_with_dose();
    settings.modes.set(Subsystem::Rods, Mode::Trial);
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 10.0, 0.5, |_, _| {});
    settings.rods.order(CoreOrder::Start);
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    assert_eq!(sim.rods_ordered, 100.0, "ESSAI : rien d'envoyé au jeu");
    let report = pilot.report();
    assert!(report.journal.iter().any(|e| e.outcome == Outcome::DryRun && e.variable == "RODS_ALL_POS_ORDERED"));
    assert!(!report.journal.iter().any(|e| e.outcome == Outcome::Sent && e.variable == "RODS_ALL_POS_ORDERED"));
}

#[test]
fn un_ordre_donne_sur_off_est_oublie() {
    let (mut sim, mut settings) = cold_with_dose();
    settings.modes.set(Subsystem::Rods, Mode::Manual);
    let mut pilot = Pilot::new();
    settings.rods.order(CoreOrder::Start);
    run(&mut sim, &mut pilot, &settings, 10.0, 0.5, |_, _| {});
    settings.modes.set(Subsystem::Rods, Mode::Auto);
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    assert_eq!(sim.rods_ordered, 100.0, "l'ordre donné sur OFF n'est pas rejoué");
    assert_eq!(pilot.report().key.core_program, Some(CoreProgram::Shutdown));
}



// --- Générateurs de vapeur : conduite par phase.

fn sg_report(pilot: &Pilot) -> crate::control::SubsystemReport {
    pilot.report().subsystems.iter().find(|r| r.subsystem == Subsystem::SteamGen).unwrap().clone()
}

fn sg_line(pilot: &Pilot, label: &str) -> String {
    sg_report(pilot).lines.iter().find(|(l, _)| l == label).map(|(_, v)| v.to_string()).unwrap_or_default()
}

fn sg_levels(sim: &Sim) -> [f64; LOOPS] {
    sim.sg_liquid.map(|l| l / SG_CAPACITY * 100.0)
}

/// Écart maximal du niveau des GV à leur consigne (65 %) pendant une heure de suivi de la demande.
fn level_swing(feedforward: bool) -> f64 {
    let mut sim = Sim::new();
    let mut pilot = Pilot::new();
    let mut settings = all_auto();
    settings.steam_gen.feedforward = feedforward;
    let target = settings.steam_gen.target_power;
    let mut worst: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 3600.0, 0.5, |sim, _| {
        for level in sg_levels(sim) {
            worst = worst.max((level - target).abs());
        }
    });
    worst
}

#[test]
fn gv_trois_elements_tiennent_le_niveau_quand_la_demande_change() {
    // La demande passe par 800, 950, 700 et 850 MW : la vapeur qui sort change, la pompe suit.
    let with_ff = level_swing(true);
    let without_ff = level_swing(false);
    eprintln!("écart max du niveau : {with_ff:.2} points avec anticipation, {without_ff:.2} sans");
    assert!(with_ff < 1.0, "niveau à {with_ff:.2} points de la consigne");
    assert!(with_ff < without_ff, "l'anticipation doit faire mieux que le niveau seul");
}

#[test]
fn gv_procedure_complete_demarrage_puissance_arret() {
    // Comme dans la partie de l'auteur : arrêt à froid, évents des GV ouverts.
    let (mut sim, mut settings) = cold_with_dose();
    sim.sg_vent = [true; LOOPS];
    // Turbines et condenseur en AUTO, comme une vraie centrale : le contournement vers le condenseur
    // tient la pression des GV pendant le démarrage, puis les turbines prennent la vapeur.
    sim.demand_profile = vec![(0.0, 300.0)];
    sim.auto_couple = true;
    settings.turbine.steam_pressure_max = 70.0;
    for sub in [Subsystem::SteamGen, Subsystem::Turbine, Subsystem::Condenser] {
        settings.modes.set(sub, Mode::Auto);
    }
    let mut pilot = Pilot::new();

    // À l'arrêt, le pilote ne touche pas aux évents.
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    assert_eq!(pilot.report().key.phase.phase, Phase::Shutdown);
    assert_eq!(sim.sg_vent, [true; LOOPS], "évents laissés au joueur à l'arrêt");
    assert!(!pilot.report().journal.iter().any(|e| e.variable.contains("VENT_SWITCH")));
    assert!(sg_line(&pilot, "Phase").starts_with("Arrêt : niveau visé 65 %"), "{}", sg_line(&pilot, "Phase"));

    settings.rods.order(CoreOrder::Start);
    let mut vents_closed_at = None;
    let mut t_startup = None;
    let mut t_power = None;
    let mut startup_target_seen = false;
    let (mut min_level, mut max_level): (f64, f64) = (100.0, 0.0);
    let mut max_pressure: f64 = 0.0;
    let mut max_at = (0.0, Phase::Unknown, 0.0, 0.0, 0.0, 0.0);
    for _ in 0..(3 * 3600) {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let phase = pilot.report().key.phase.phase;
        if phase == Phase::Startup && t_startup.is_none() {
            t_startup = Some(sim.time);
        }
        if t_startup.is_some() && vents_closed_at.is_none() && sim.sg_vent == [false; LOOPS] {
            vents_closed_at = Some(sim.time);
        }
        startup_target_seen |= phase == Phase::Startup && sg_line(&pilot, "Phase").contains("niveau visé 62 %");
        if phase == Phase::Power && t_power.is_none() {
            t_power = Some(sim.time);
        }
        for level in sg_levels(&sim) {
            min_level = min_level.min(level);
            if level > max_level {
                max_at = (sim.time, phase, sim.core_temp, sim.sg_pressure[0], sim.bypass[0], sim.mscv[0]);
            }
            max_level = max_level.max(level);
        }
        max_pressure = max_pressure.max(sim.sg_pressure[0]);
    }
    eprintln!("niveau max à {max_at:?}");
    let report = pilot.report();
    eprintln!(
        "démarrage à {t_startup:?} s, évents fermés à {vents_closed_at:?} s, puissance à {t_power:?} s, \
         niveaux {min_level:.1}-{max_level:.1} %, pression max {max_pressure:.1} bar, fin {:?} · {}",
        sg_levels(&sim).map(|l| (l * 10.0).round() / 10.0),
        sg_line(&pilot, "GV 1")
    );
    let (t_startup, vents_closed_at) = (t_startup.expect("démarrage"), vents_closed_at.expect("évents refermés"));
    assert!(vents_closed_at - t_startup < 5.0, "les évents se ferment dès le démarrage");
    assert!(startup_target_seen, "niveau visé de démarrage");
    assert!(t_power.is_some(), "le réacteur arrive en puissance");
    assert!(max_pressure > 30.0, "évents fermés : la pression monte ({max_pressure:.1} bar)");
    assert!(min_level > 55.0 && max_level < 71.0, "niveaux {min_level:.1}-{max_level:.1} % (bande du jeu 60-70 %)");
    for level in sg_levels(&sim) {
        assert!((level - 65.0).abs() < 2.0, "en puissance, niveau à {level:.1} %");
    }
    assert!(sg_line(&pilot, "Phase").starts_with("Puissance : niveau visé 65 %"), "{}", sg_line(&pilot, "Phase"));
    assert!(
        !report.alerts.iter().any(|a| a.subsystem == Subsystem::SteamGen && a.level == Level::Critical),
        "{:?}",
        report.alerts
    );

    // Mise à l'arrêt : les GV restent remplis, sans déborder quand ils ne donnent plus de vapeur.
    settings.rods.order(CoreOrder::Stop);
    let mut min_level_after: f64 = 100.0;
    let mut max_level_after: f64 = 0.0;
    for _ in 0..3600 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        for level in sg_levels(&sim) {
            min_level_after = min_level_after.min(level);
            max_level_after = max_level_after.max(level);
        }
    }
    eprintln!("après l'arrêt : {:?}, pompes {:?}, {}", sg_levels(&sim), sim.sec_ordered, sg_line(&pilot, "Phase"));
    assert!(sg_line(&pilot, "Phase").starts_with("Arrêt : niveau visé 65 %"), "{}", sg_line(&pilot, "Phase"));
    assert!(min_level_after > 55.0, "niveau descendu à {min_level_after:.1} %");
    assert_eq!(pilot.report().key.phase.phase, Phase::Shutdown);
    assert!(max_level_after < 72.0, "niveau monté à {max_level_after:.1} %");
    assert_eq!(sim.sg_vent, [false; LOOPS], "le pilote ne rouvre pas les évents à l'arrêt");
}

#[test]
fn gv_a_l_arret_remplissage_sans_toucher_aux_events() {
    // GV bas, centrale froide : la pompe reste limitée, le GV est rempli à 65 % avant le démarrage.
    let mut sim = Sim::cold_shutdown();
    sim.sg_liquid = [12_000.0; LOOPS];
    sim.sg_vent = [true; LOOPS];
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::SteamGen, Mode::Auto);
    let mut pilot = Pilot::new();
    let mut max_order: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |sim, _| max_order = max_order.max(sim.sec_ordered[0]));
    eprintln!("remplissage : {:?} %, pompe max {max_order:.1} %, fin {:?}", sg_levels(&sim), sim.sec_ordered);
    assert!(max_order <= settings.steam_gen.fill_max_speed + 0.01, "pompe à {max_order:.1} %");
    for level in sg_levels(&sim) {
        assert!((level - 65.0).abs() < 3.0, "niveau à {level:.1} %");
    }
    assert!(sim.sec_ordered.iter().all(|&o| o < 5.0), "plus besoin de pomper : {:?}", sim.sec_ordered);
    assert_eq!(sim.sg_vent, [true; LOOPS], "évents laissés au joueur");
    assert!(!pilot.report().alerts.iter().any(|a| a.subsystem == Subsystem::SteamGen && a.level >= Level::Warning));
}

#[test]
fn gv_a_l_arret_les_pompes_finissent_a_zero() {
    // Défaut corrigé : la commande des pompes a un pas minimal de 0,5 % et le dernier petit pas
    // vers 0 n'était jamais envoyé ; les pompes restaient à quelques dixièmes de % et les GV
    // montaient lentement au-dessus de leur consigne (de 50 à 55 % dans la partie de l'auteur).
    let mut sim = Sim::cold_shutdown();
    sim.sg_liquid = [0.55 * SG_CAPACITY; LOOPS];
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::SteamGen, Mode::Auto);
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |_, _| {});
    let filled = sg_levels(&sim);
    run(&mut sim, &mut pilot, &settings, 2.0 * 3600.0, 0.5, |_, _| {});
    let later = sg_levels(&sim);
    eprintln!("à l'arrêt : niveaux {filled:?} puis {later:?} deux heures plus tard, pompes {:?}", sim.sec_ordered);
    assert_eq!(sim.sec_ordered, [0.0; LOOPS], "pompes arrêtées pour de bon");
    for (before, after) in filled.iter().zip(later) {
        assert!((after - before).abs() < 0.05, "le niveau a bougé de {before:.2} à {after:.2} %");
        assert!((after - 65.0).abs() < 3.0, "niveau à {after:.1} %");
    }
    let last_sent: Vec<String> = (0..LOOPS)
        .map(|i| {
            let var = format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_ORDERED_SPEED");
            // Le journal commence par les envois les plus récents.
            pilot.report().journal.iter().find(|e| e.variable == var).map(|e| e.value.clone()).unwrap_or_default()
        })
        .collect();
    assert!(last_sent.iter().all(|v| v == "0"), "derniers ordres envoyés : {last_sent:?}");
}

/// GV au-dessus de leur consigne à l'arrêt, pompes secondaires en marche : le pilote les met à 0 %.
fn sg_parked() -> (Sim, Pilot, Settings) {
    let mut sim = Sim::cold_shutdown();
    sim.sg_liquid = [0.68 * SG_CAPACITY; LOOPS];
    sim.sec_ordered = [20.0; LOOPS];
    sim.sec_speed = [20.0; LOOPS];
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::SteamGen, Mode::Auto);
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    (sim, pilot, settings)
}

fn sg_alerts(pilot: &Pilot) -> Vec<String> {
    pilot
        .report()
        .alerts
        .iter()
        .filter(|a| a.subsystem == Subsystem::SteamGen && a.level >= Level::Warning)
        .map(|a| a.message.to_string())
        .collect()
}

#[test]
fn gv_pompe_mise_a_zero_par_le_pilote_n_est_pas_une_panne() {
    // Partie de l'auteur (17/12) : GV 1 à 65 % pour 62 % visés, le pilote a mis la pompe secondaire à
    // 0 %. Le jeu l'affiche alors arrêtée (statut 0, « sans courant » dans le tableau des pompes) et
    // la carte disait « pompe ARRÊTÉE (sans courant…) », « pompe secondaire 1 à allumer ». La pompe
    // repart pourtant d'elle-même dès qu'on lui redonne 1 %.
    let (mut sim, mut pilot, settings) = sg_parked();
    assert_eq!(sim.sec_ordered, [0.0; LOOPS], "GV pleins : pompes à 0 %");
    let status = sim.values().get("COOLANT_SEC_CIRCULATION_PUMP_0_STATUS").cloned();
    assert!(matches!(status, Some(crate::telemetry::values::Value::Number(n)) if n == 0.0), "le jeu l'affiche arrêtée : {status:?}");
    let line = sg_line(&pilot, "GV 1");
    eprintln!("GV plein : {line}");
    assert!(line.contains("pompe à 0 %") && line.contains("niveau atteint"), "{line}");
    assert!(!line.contains("ARRÊTÉE") && !line.contains("courant") && !line.contains("allumer"), "{line}");
    assert_eq!(sg_report(&pilot).state, LoopState::Active);
    assert!(sg_alerts(&pilot).is_empty(), "{:?}", sg_alerts(&pilot));

    // Le niveau baisse : la pompe repart d'elle-même, en douceur (avant : coup de pompe à 60 %, et à
    // 100 % au démarrage, qui faisait monter le GV de l'auteur de 61 à 73 %).
    sim.sg_liquid[0] = 0.59 * SG_CAPACITY;
    let mut max_order: f64 = 0.0;
    let mut max_level: f64 = 0.0;
    let mut restarted = false;
    run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |sim, _| {
        max_order = max_order.max(sim.sec_ordered[0]);
        max_level = max_level.max(sg_levels(sim)[0]);
        restarted |= sim.sec_speed[0] > 0.5;
    });
    let level = sg_levels(&sim)[0];
    eprintln!("après la baisse : niveau {level:.1} % (max {max_level:.1} %), pompe max {max_order:.0} %, {}", sg_line(&pilot, "GV 1"));
    assert!(restarted, "la pompe est repartie");
    assert!(max_order <= 30.0, "pompe poussée à {max_order:.0} %");
    assert!((level - 65.0).abs() < 2.0, "niveau à {level:.1} %");
    assert!(max_level < 67.5, "dépassement jusqu'à {max_level:.1} %");
    assert!(sg_alerts(&pilot).is_empty(), "{:?}", sg_alerts(&pilot));
}

#[test]
fn gv_pompe_qui_ne_demarre_pas_est_signalee() {
    // Pompe à 0 % (GV plein), puis le joueur coupe son interrupteur. Quand le niveau baisse, le pilote
    // lui redonne de la vitesse : elle ne démarre pas, la carte demande alors de l'allumer.
    let (mut sim, mut pilot, settings) = sg_parked();
    sim.sec_switch[0] = false;
    sim.sg_liquid[0] = 0.55 * SG_CAPACITY;
    run(&mut sim, &mut pilot, &settings, 10.0, 0.5, |_, _| {});
    let line = sg_line(&pilot, "GV 1");
    eprintln!("interrupteur coupé : {line} ; {:?}", sg_report(&pilot).state);
    assert!(line.contains("ARRÊTÉE") && line.contains("interrupteur"), "{line}");
    assert!(sim.sec_ordered[0] >= 1.0, "vitesse préparée pour son démarrage : {}", sim.sec_ordered[0]);
    match sg_report(&pilot).state {
        LoopState::Waiting(w) => assert!(w.contains("pompe secondaire 1 à allumer"), "{w}"),
        other => panic!("état {other:?}"),
    }
    assert!(sg_alerts(&pilot).iter().any(|a| a.contains("interrupteur")), "{:?}", sg_alerts(&pilot));

    // Le joueur la rallume : elle repart et le GV revient à sa consigne.
    sim.sec_switch[0] = true;
    run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |_, _| {});
    let level = sg_levels(&sim)[0];
    assert!((level - 65.0).abs() < 2.5, "niveau à {level:.1} %");
    assert_eq!(sg_report(&pilot).state, LoopState::Active);
}

#[test]
fn gv_surpression_ouvre_l_event_puis_le_referme() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    let mut settings = Settings::default();
    settings.rods.target_temp = 310.0;
    // Le faux jeu travaille vers 65-70 bar (le vrai vers 60) : seuils adaptés.
    settings.steam_gen.vent_open_above = 76.0;
    settings.steam_gen.vent_close_below = 70.0;
    for sub in [Subsystem::SteamGen, Subsystem::Condenser] {
        settings.modes.set(sub, Mode::Auto);
    }
    let mut pilot = Pilot::new();
    // Le joueur referme en partie l'admission des turbines : la vapeur sort moins, la pression monte.
    sim.mscv_ordered = [30.0; LOOPS];
    let mut opened = false;
    let mut max_pressure: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |sim, _| {
        opened |= sim.sg_vent.iter().any(|&v| v);
        max_pressure = max_pressure.max(sim.sg_pressure[0]);
    });
    eprintln!("surpression : max {max_pressure:.1} bar, condenseur {:.0}, {}", sim.cond_volume, sg_line(&pilot, "GV 1"));
    assert!(opened, "évent ouvert en surpression");
    assert!(max_pressure < 80.0, "pression montée à {max_pressure:.1} bar");
    assert!(
        pilot.report().alerts.iter().any(|a| a.subsystem == Subsystem::SteamGen && a.message.contains("surpression"))
            || sim.sg_vent.iter().all(|&v| !v),
        "le joueur est prévenu pendant que l'évent est ouvert"
    );

    // Passage sur OFF pendant que l'évent est ouvert : le pilote le referme.
    let mut guard = 0;
    while !sim.sg_vent[0] && guard < 600 {
        run(&mut sim, &mut pilot, &settings, 0.5, 0.5, |_, _| {});
        guard += 1;
    }
    assert!(sim.sg_vent[0], "l'évent se rouvre tant que la pression remonte");
    settings.modes.set(Subsystem::SteamGen, Mode::Manual);
    run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
    assert!(!sim.sg_vent[0], "évent refermé en quittant AUTO");

    // De retour en AUTO, le joueur rouvre l'admission : la pression redescend, les évents restent fermés.
    settings.modes.set(Subsystem::SteamGen, Mode::Auto);
    sim.mscv_ordered = [51.6; LOOPS];
    let mut reopened = false;
    let t_back = sim.time;
    // (Une minute pour que la pression retombe : avec le cœur comme le jeu, sa chaleur ne baisse
    // pas d'elle-même pendant la surpression.)
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |sim, t| reopened |= t - t_back > 60.0 && sim.sg_vent.iter().any(|&v| v));
    assert!(!reopened, "plus de surpression, plus d'évent");
    assert_eq!(sim.sg_vent, [false; LOOPS]);
    assert!(sim.sg_pressure[0] < 76.0, "{:.1} bar", sim.sg_pressure[0]);
}

#[test]
fn gv_pression_haute_signalee_au_dela_de_80_bar() {
    // Partie de l'auteur du 29/12/2026 : cœur à 350 °C, GV 3 vers 72 bar (76,5 au plus), encore dans le
    // vert du cadran ou à peine dans le jaune. Pas d'alerte ; au-delà de 80 bar, elle vient toujours.
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    let mut settings = Settings::default();
    settings.rods.target_temp = 310.0; // le faux jeu tourne vers 303 °C : phase « Puissance »
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 10.0, 0.5, |_, _| {});
    for (pressure, expected) in [(72.0, false), (76.5, false), (79.5, false), (83.0, true), (97.0, true)] {
        for _ in 0..6 {
            sim.sg_pressure[2] = pressure;
            run(&mut sim, &mut pilot, &settings, 0.5, 0.5, |_, _| {});
        }
        let seen = sg_alerts(&pilot).iter().any(|a| a.contains("GV 3 : pression haute"));
        assert_eq!(seen, expected, "à {pressure} bar : {:?}", sg_alerts(&pilot));
    }
}

/// Le 29/12/2026, en marche normale : appoint lancé à 45 %, le joueur s'endort, le condenseur finit à 100 %. Le
/// trop-plein part au réveil, jusqu'au niveau normal. L'appoint ne démarre pas pendant un sommeil.
#[test]
fn l_appoint_attend_que_le_joueur_soit_reveille() {
    let (mut sim, mut pilot, settings) = (Sim::new(), Pilot::new(), all_auto());
    let level = |sim: &Sim| sim.cond_volume / CONDENSER_CAPACITY * 100.0;
    run(&mut sim, &mut pilot, &settings, 60.0, 0.25, |_, _| {});
    sim.cond_volume = 0.44 * CONDENSER_CAPACITY;
    run_at_speed(&mut sim, &mut pilot, &settings, 24.0, 0.04, 20.0, |sim| assert!(!sim.makeup));
    run_at_speed(&mut sim, &mut pilot, &settings, 60.0, 0.25, 1.0, |_| {});
    assert!(sim.makeup, "l'appoint repart après le réveil");
    run_at_speed(&mut sim, &mut pilot, &settings, 12.0, 0.04, 20.0, |_| {});
    let awake = level(&sim);
    run_at_speed(&mut sim, &mut pilot, &settings, 600.0, 0.25, 1.0, |_| {});
    eprintln!("condenseur à {awake:.1} % au réveil, puis {:.1} %", level(&sim));
    assert!(awake > 65.0 && level(&sim) < 65.0 && sim.purge.position < 0.5, "{awake:.1} puis {:.1} %", level(&sim));
}

/// Un sommeil d'une heure dure 0,3 s et peut passer entre deux lectures : le pilote le voit au saut de l'heure du jeu.
#[test]
fn un_sommeil_entre_deux_lectures_coupe_l_appoint() {
    let (mut sim, mut pilot, settings) = (Sim::new(), Pilot::new(), all_auto());
    run(&mut sim, &mut pilot, &settings, 60.0, 0.25, |_, _| {});
    sim.cond_volume = 0.44 * CONDENSER_CAPACITY;
    run(&mut sim, &mut pilot, &settings, 120.0, 0.25, |_, _| {});
    assert!(sim.makeup, "l'heure du jeu qui avance normalement n'est pas un sommeil");
    sim.time += 60.0 * GAME_MINUTE_S;
    run(&mut sim, &mut pilot, &settings, 20.0, 0.25, |_, _| {});
    assert!(!sim.makeup);
    run(&mut sim, &mut pilot, &settings, 20.0, 0.25, |_, _| {});
    assert!(sim.makeup);
}

/// Liaison coupée pendant que la purge est ouverte : au retour, le pilote la referme au bon niveau.
#[test]
fn la_purge_du_condenseur_se_referme_apres_une_coupure() {
    let (mut sim, mut pilot, settings) = (Sim::new(), Pilot::new(), all_auto());
    sim.cond_volume = 0.72 * CONDENSER_CAPACITY;
    run(&mut sim, &mut pilot, &settings, 40.0, 0.25, |_, _| {});
    assert!(sim.purge.position > 99.0 && sim.cond_volume < 0.70 * CONDENSER_CAPACITY);
    pilot.link_lost(&settings);
    run(&mut sim, &mut pilot, &settings, 300.0, 0.25, |_, _| {});
    assert!(sim.purge.position < 0.5 && sim.cond_volume > 0.58 * CONDENSER_CAPACITY, "{:.0} L", sim.cond_volume);
}

#[test]
fn gv_trop_plein_reduit_la_pompe_et_purge() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    sim.sg_liquid[0] = 0.86 * SG_CAPACITY;
    let mut settings = Settings::default();
    settings.rods.target_temp = 310.0; // le faux jeu tourne vers 303 °C : phase « Puissance »
    settings.modes.set(Subsystem::SteamGen, Mode::Auto);
    let mut pilot = Pilot::new();
    let mut min_order: f64 = 100.0;
    let mut drained = false;
    let mut max_level: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |sim, _| {
        min_order = min_order.min(sim.sec_ordered[0]);
        drained |= sim.sg_drain[0].position > 0.0;
        max_level = max_level.max(sim.sg_liquid[0] / SG_CAPACITY * 100.0);
    });
    let level = sg_levels(&sim)[0];
    eprintln!("trop plein : max {max_level:.1} %, fin {level:.1} %, pompe min {min_order:.1} %, purge {:?}", sim.sg_drain[0]);
    assert!(drained, "purge ouverte");
    assert!(sim.sg_drain[0].position < 0.5, "purge refermée");
    assert!(min_order < 10.0, "alimentation réduite au-dessus de la limite haute ({min_order:.1} %)");
    assert!(sim.sec_ordered[0] >= settings.steam_gen.power_min_speed, "revenue dans la plage, la pompe tourne ({:.1} %)", sim.sec_ordered[0]);
    assert!(max_level < 87.0, "niveau monté à {max_level:.1} %");
    assert!((level - 65.0).abs() < 3.0, "niveau final {level:.1} %");
    assert_eq!(sim.sg_drain[1].position, 0.0, "les autres GV ne sont pas purgés");
}

#[test]
fn gv_l_essai_n_envoie_rien() {
    let mut sim = Sim::new();
    sim.sg_vent = [true; LOOPS];
    sim.sg_liquid[1] = 0.40 * SG_CAPACITY;
    let pumps = sim.sec_ordered;
    let mut settings = Settings::default();
    settings.rods.target_temp = 310.0;
    settings.modes.set(Subsystem::SteamGen, Mode::Trial);
    let mut pilot = Pilot::new();
    let sent = run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert_eq!(sent, 0);
    assert_eq!(sim.sg_vent, [true; LOOPS]);
    assert_eq!(sim.sec_ordered, pumps);
    let journal = pilot.report().journal;
    assert!(journal.iter().any(|e| e.outcome == Outcome::DryRun && e.variable == "STEAM_GEN_0_VENT_SWITCH"));
    assert!(journal.iter().any(|e| e.outcome == Outcome::DryRun && e.variable == "COOLANT_SEC_CIRCULATION_PUMP_1_ORDERED_SPEED"));
}

// ---------------------------------------------------------------------------------------------
// Condenseur par phase : mise en service depuis l'arrêt à froid, éjecteurs, rétention, appoint.

fn cond_report(pilot: &Pilot) -> crate::control::SubsystemReport {
    pilot.report().subsystems.iter().find(|r| r.subsystem == Subsystem::Condenser).unwrap().clone()
}

fn cond_line(pilot: &Pilot, label: &str) -> String {
    cond_report(pilot).lines.iter().find(|(l, _)| l == label).map(|(_, v)| v.to_string()).unwrap_or_default()
}

fn cond_level(sim: &Sim) -> f64 {
    sim.cond_volume / CONDENSER_CAPACITY * 100.0
}

fn cond_pressure(sim: &Sim) -> f64 {
    psat_bar(sim.cond_temp) + sim.cond_air
}

fn cond_alert(pilot: &Pilot, text: &str) -> Option<crate::control::Alert> {
    pilot.report().alerts.into_iter().find(|a| a.subsystem == Subsystem::Condenser && a.message.contains(text))
}

/// Centrale chaude, turbines arrêtées, la vapeur passe par le contournement (comme pendant un
/// démarrage, ou à l'arrêt à chaud), et le vide est perdu (80 %).
fn hot_on_bypass_without_vacuum() -> (Sim, Settings) {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    sim.turbines_stopped();
    sim.bypass_ordered = [100.0; LOOPS];
    sim.bypass = [100.0; LOOPS];
    sim.cond_air = 0.2;
    let mut settings = Settings::default();
    settings.rods.target_temp = 310.0;
    settings.modes.set(Subsystem::Condenser, Mode::Auto);
    (sim, settings)
}

#[test]
fn condenseur_mise_en_service_depuis_l_arret_a_froid() {
    // Comme la partie de l'auteur : condenseur à l'air, toutes les pompes éteintes, GV vides (GV en
    // AUTO aussi). Tant qu'aucun circuit n'est en service, le pilote ne touche à rien.
    let mut sim = Sim::cold_unprepared();
    let level0 = cond_level(&sim);
    let mut settings = Settings::default();
    for sub in [Subsystem::Condenser, Subsystem::SteamGen] {
        settings.modes.set(sub, Mode::Auto);
    }
    let mut pilot = Pilot::new();
    let sent = run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    assert_eq!(sent, 0, "aucun circuit en service : rien n'est envoyé");
    assert!(cond_line(&pilot, "Phase").contains("aucun circuit en service"), "{}", cond_line(&pilot, "Phase"));
    assert!(sg_line(&pilot, "GV 1").contains("circuit pas en service"), "{}", sg_line(&pilot, "GV 1"));

    // Le joueur allume les pompes primaire et secondaire du circuit 1, comme au début d'une partie.
    sim.player_starts_loop(0);
    let (mut t_circ, mut pump_ever, mut smsi_ever) = (None, false, false);
    let mut min_level: f64 = 100.0;
    let mut max_level: f64 = 0.0;
    for _ in 0..900 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |sim, t| {
            if sim.circ_switch && t_circ.is_none() {
                t_circ = Some(t);
            }
            pump_ever |= sim.vacuum_pump;
            smsi_ever |= sim.ejector_startup > 0.0;
        });
        min_level = min_level.min(cond_level(&sim));
        max_level = max_level.max(cond_level(&sim));
    }
    let report = pilot.report();
    eprintln!(
        "circuit 1 : circulation à {t_circ:?} s ({:.0} %), niveau {level0:.1} → {:.1} % (min {min_level:.1}, max {max_level:.1}), \
         GV {:?}, pompes secondaires {:?}, rétention {:.0} L · {} · {}",
        sim.circ_ordered,
        cond_level(&sim),
        sg_levels(&sim).map(|l| l.round()),
        sim.sec_ordered,
        sim.retention,
        cond_line(&pilot, "Ordre pompe à vide"),
        sg_line(&pilot, "GV 2")
    );
    assert!(t_circ.is_some(), "circulation en marche dès qu'un circuit est en service");
    assert!(sim.circ_ordered >= settings.condenser.circ_min_speed - 0.5, "33 % au moins ({:.1} %)", sim.circ_ordered);
    assert!(!pump_ever, "pas de vapeur : la pompe à vide reste arrêtée (elle viderait la rétention)");
    assert!(!smsi_ever, "pas de vapeur : SMSI fermée");
    assert!((sim.retention - 472.0).abs() < 1.0, "rétention intacte ({:.0} L)", sim.retention);
    assert!(cond_line(&pilot, "Ordre pompe à vide").contains("attend la vapeur des GV"), "{}", cond_line(&pilot, "Ordre pompe à vide"));
    // Seul le GV du circuit 1 est rempli ; les autres ne sont jamais commandés.
    let levels = sg_levels(&sim);
    assert!((levels[0] - 65.0).abs() < 3.0, "GV 1 à {:.1} %", levels[0]);
    assert_eq!((levels[1], levels[2]), (0.0, 0.0), "GV 2 et 3 pas en service");
    assert_eq!((sim.sec_ordered[1], sim.sec_ordered[2]), (0.0, 0.0));
    assert!(!report.journal.iter().any(|e| e.variable.contains("SEC_CIRCULATION_PUMP_1") || e.variable.contains("SEC_CIRCULATION_PUMP_2")));
    assert!(sg_line(&pilot, "GV 2").contains("circuit pas en service"), "{}", sg_line(&pilot, "GV 2"));
    // L'appoint a suivi, en avance : le niveau ne passe pas sous le seuil de marche.
    assert!(min_level > settings.condenser.makeup_on_below - 1.0, "niveau du condenseur descendu à {min_level:.1} %");
    assert!(max_level < settings.condenser.level_high_alert, "niveau monté à {max_level:.1} %");
    assert!(
        !report.alerts.iter().any(|a| a.subsystem == Subsystem::Condenser && a.level >= Level::Warning),
        "{:?}",
        report.alerts
    );
}

#[test]
fn gv_pompe_secondaire_eteinte_le_pilote_previent_et_le_demarrage_attend() {
    // Partie de l'auteur du 2026-12-17 : la pompe primaire 1 allumée à la main, la pompe secondaire 1
    // jamais allumée. Le GV 1 restait vide pendant que le cœur chauffait.
    let mut sim = Sim::cold_unprepared();
    sim.prim_switch[0] = true;
    sim.boron_ppm = 1500.0;
    let mut settings = Settings::default();
    settings.rods.target_temp = 310.0;
    settings.boron.shutdown_ppm = 1500.0;
    for sub in [Subsystem::SteamGen, Subsystem::Condenser, Subsystem::Rods, Subsystem::Boron, Subsystem::Safety] {
        settings.modes.set(sub, Mode::Auto);
    }
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 30.0, 0.5, |_, _| {});
    settings.rods.order(CoreOrder::Start);
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    let alert = pilot
        .report()
        .alerts
        .into_iter()
        .find(|a| a.subsystem == Subsystem::SteamGen && a.message.contains("pompe secondaire 1 arrêtée"))
        .expect("alerte sur la pompe secondaire");
    assert!(alert.message.contains("interrupteur"), "{}", alert.message);
    let checks = rods_line(&pilot, "Avant de sortir les barres");
    assert!(checks.contains("pompe secondaire 1 arrêtée"), "{checks}");
    assert_eq!(sim.rods_pos, 100.0, "les barres attendent le GV");
    assert!(sim.sec_ordered[0] > 0.0, "vitesse préparée pour le démarrage de la pompe");
    assert_eq!(sim.sec_speed[0], 0.0, "le pilote ne peut pas l'allumer");

    // Le joueur l'allume : le GV se remplit, puis le démarrage reprend.
    sim.sec_switch[0] = true;
    let mut t_rods = None;
    for _ in 0..600 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        if sim.rods_pos < 99.9 && t_rods.is_none() {
            t_rods = Some(sim.time);
            let level = sg_levels(&sim)[0];
            assert!(level >= settings.steam_gen.ready_level - 0.5, "barres sorties avec le GV 1 à {level:.1} %");
        }
    }
    eprintln!("barres sorties à {t_rods:?} s, GV {:?} · {}", sg_levels(&sim).map(|l| l.round()), rods_line(&pilot, "Programme"));
    assert!(t_rods.is_some(), "démarrage repris une fois le GV rempli");
    assert_eq!(sg_levels(&sim)[1], 0.0, "le GV 2 n'est pas en service");
}

/// Centrale chaude, turbines arrêtées, la vapeur passe par le contournement (comme pendant un
/// démarrage), pompe à vide arrêtée, rétention presque vide : la procédure du jeu doit être suivie.
fn hot_without_vacuum_low_retention() -> (Sim, Settings) {
    let (mut sim, settings) = hot_on_bypass_without_vacuum();
    sim.vacuum_pump = false;
    sim.vacuum_startup = true;
    sim.retention = 0.15 * RETENTION_CAPACITY;
    sim.ejector_operational = 0.0;
    (sim, settings)
}

#[test]
fn condenseur_procedure_du_jeu_retention_puis_pompe_a_vide() {
    let (mut sim, settings) = hot_without_vacuum_low_retention();
    let mut pilot = Pilot::new();
    let mut t_fill = None;
    let mut retention_at_start = None;
    let mut t_ready = None;
    let mut low_with_pump = 0.0;
    let mut return_opened = false;
    let mut max_retention: f64 = 0.0;
    for _ in 0..900 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |sim, t| {
            if sim.ejector_startup >= 99.0 && !sim.vacuum_pump && t_fill.is_none() {
                t_fill = Some(t);
            }
            if sim.vacuum_pump && retention_at_start.is_none() {
                retention_at_start = Some(sim.retention / RETENTION_CAPACITY * 100.0);
            }
            if sim.vacuum_pump && sim.retention < 0.25 * RETENTION_CAPACITY {
                low_with_pump += 0.5; // l'alarme « rétention basse » du jeu
            }
            return_opened |= sim.return_valve > 0.0;
            if retention_at_start.is_some() {
                max_retention = max_retention.max(sim.retention / RETENTION_CAPACITY * 100.0);
            }
        });
        if pilot.report().key.condenser_ready == Some(true) && t_ready.is_none() {
            t_ready = Some(sim.time);
        }
    }
    let retention = sim.retention / RETENTION_CAPACITY * 100.0;
    eprintln!(
        "procédure : SMSI à 100 % à {t_fill:?} s, pompe à vide démarrée avec {retention_at_start:?} % de rétention, prêt à \
         {t_ready:?} s ({:.3} bar), rétention {retention:.0} % (max {max_retention:.0}), SMSI {:.0} %, OMSI {:.0} % · {}",
        cond_pressure(&sim),
        sim.ejector_startup,
        sim.ejector_operational,
        cond_line(&pilot, "Ordre éjecteurs")
    );
    assert!(t_fill.is_some(), "SMSI à 100 % pour remplir la rétention, pompe à vide arrêtée");
    let at_start = retention_at_start.expect("pompe à vide démarrée");
    assert!(at_start >= settings.condenser.retention_start - 0.5, "démarrée avec {at_start:.1} % de rétention");
    assert!(t_ready.is_some_and(|t| t < 600.0), "vide établi à {t_ready:?} s");
    assert!(cond_pressure(&sim) <= settings.condenser.vacuum_ready_pressure, "{:.3} bar", cond_pressure(&sim));
    assert!(!sim.vacuum_startup, "pompe en OPERATIONAL une fois le vide établi");
    assert_eq!(low_with_pump, 0.0, "jamais de pompe à vide en marche sous 25 % de rétention");
    assert!(!return_opened, "vanne de retour toujours fermée");
    assert!((retention - settings.condenser.retention_target).abs() < 5.0, "rétention tenue à {retention:.0} %");
    assert!(sim.ejector_startup <= settings.condenser.smsi_max + 0.5, "SMSI en régulation : {:.0} %", sim.ejector_startup);
    assert_eq!(sim.ejector_operational, settings.condenser.omsi_base, "OMSI à sa base (étape P12_C5)");
    assert_eq!(cond_report(&pilot).state, LoopState::Active);
}

/// Temps pour refaire le vide (pression ≤ 0,1 bar) avec la vapeur sur le contournement.
fn vacuum_recovery(ejectors: bool) -> (f64, bool, bool, Sim, Pilot) {
    let (mut sim, mut settings) = hot_on_bypass_without_vacuum();
    settings.condenser.ejectors = ejectors;
    let mut pilot = Pilot::new();
    let mut t_ok = None;
    let mut startup_ejector = false;
    let mut alert_seen = false;
    for _ in 0..300 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        startup_ejector |= sim.ejector_startup > 0.0;
        alert_seen |= cond_alert(&pilot, "De la vapeur part au condenseur").is_some();
        if cond_pressure(&sim) <= 0.1 && t_ok.is_none() {
            t_ok = Some(sim.time);
        }
    }
    (t_ok.expect("vide refait"), startup_ejector, alert_seen, sim, pilot)
}

#[test]
fn condenseur_vide_perdu_avec_de_la_vapeur_smsi_et_retention() {
    let (with, startup_with, alert_with, sim, pilot) = vacuum_recovery(true);
    let (without, startup_without, alert_without, _, _) = vacuum_recovery(false);
    eprintln!(
        "vide refait en {with:.0} s avec les éjecteurs, {without:.0} s sans · {} · {} · rétention {:.0} L",
        cond_line(&pilot, "Ordre éjecteurs"),
        cond_line(&pilot, "Pour la vapeur"),
        sim.retention
    );
    assert!(startup_with, "la SMSI prend la vapeur des GV");
    assert!(!startup_without, "éjecteurs décochés : le pilote n'y touche pas");
    assert!(with <= without, "les éjecteurs aident à refaire le vide ({with:.0} s contre {without:.0} s)");
    // La vapeur au contournement pendant que la SMSI fait le vide, c'est la procédure du jeu (la SMSI
    // prend sa vapeur sur cette ligne) : pas d'alerte. Sans les éjecteurs, la vapeur part pour rien.
    assert!(!alert_with, "pas d'alerte pendant que la SMSI fait le vide avec la vapeur du contournement");
    assert!(alert_without, "éjecteurs laissés au joueur : il est prévenu que la vapeur arrive sans vide");
    let retention = sim.retention / RETENTION_CAPACITY * 100.0;
    assert!((retention - 50.0).abs() < 8.0, "rétention tenue vers 50 % ({retention:.0} %)");
    assert!(sim.ejector_startup <= 50.5, "SMSI en régulation ({:.0} %)", sim.ejector_startup);
    assert!(!sim.vacuum_startup, "pompe économe une fois le vide établi");
    assert_eq!(sim.return_valve, 0.0);
    assert!(cond_alert(&pilot, "De la vapeur part au condenseur").is_none(), "plus d'alerte une fois prêt");
}

/// La partie de l'auteur du 17/12 à 22h44 : cœur à sa température (phase Puissance), turbines en AUTO
/// arrêtées, admission et contournement fermés par le pilote, GV à 75 bar, pompe à vide arrêtée,
/// rétention à 24 %, SMSI à 100 %. Dans le jeu, la SMSI prend sa vapeur sur la ligne du contournement :
/// vapeur motrice à 0, la rétention ne montait jamais à 45 %, les turbines attendaient le vide.
fn partie_17_12_sans_vapeur_motrice() -> (Sim, Settings) {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 20.0)];
    sim.turbines_stopped();
    sim.bypass_ordered = [0.0; LOOPS];
    sim.bypass = [0.0; LOOPS];
    sim.sg_pressure = [75.0; LOOPS];
    sim.cond_air = AIR_MAX;
    sim.vacuum_pump = false;
    sim.vacuum_startup = true;
    sim.retention = 472.0;
    sim.ejector_startup = 100.0;
    sim.ejector_operational = 0.0;
    (sim, all_auto())
}

#[test]
fn condenseur_fait_le_vide_avec_la_vapeur_du_contournement_partie_du_17_12() {
    use crate::control::TurbineStep;
    let (mut sim, settings) = partie_17_12_sans_vapeur_motrice();
    let cs = settings.condenser.clone();
    let mut pilot = Pilot::new();
    let (mut t_motive, mut t_pump, mut t_vacuum, mut t_roll) = (None, None, None, None);
    let mut retention_at_pump = None;
    let mut min_retention_pump_on: f64 = 100.0;
    let mut max_bypass_before_vacuum: f64 = 0.0;
    let mut admitted_without_vacuum = false;
    for _ in 0..900 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |sim, t| {
            let retention = sim.retention / RETENTION_CAPACITY * 100.0;
            if sim.ejector_motive > 0.0 && t_motive.is_none() {
                t_motive = Some(t);
            }
            if sim.vacuum_pump {
                if t_pump.is_none() {
                    t_pump = Some(t);
                    retention_at_pump = Some(retention);
                }
                min_retention_pump_on = min_retention_pump_on.min(retention);
            }
            let pressure = cond_pressure(sim);
            if t_vacuum.is_none() && pressure <= cs.vacuum_ready_pressure + 1e-3 {
                t_vacuum = Some(t);
            }
            if t_vacuum.is_none() {
                max_bypass_before_vacuum = max_bypass_before_vacuum.max(sim.bypass_ordered[0]);
                admitted_without_vacuum |= sim.mscv_ordered.iter().any(|&o| o > 0.0);
            }
        });
        if t_roll.is_none() && pilot.turbine_step(0) == TurbineStep::Rolling {
            t_roll = Some(sim.time);
        }
    }
    eprintln!(
        "17/12 : vapeur motrice à {t_motive:?} s, pompe à vide à {t_pump:?} s (rétention {retention_at_pump:?} %), vide à \
         {t_vacuum:?} s, turbine 1 lancée à {t_roll:?} s ; contournement max avant le vide {max_bypass_before_vacuum:.0} %, \
         rétention min pompe en marche {min_retention_pump_on:.1} % · {} · {}",
        cond_line(&pilot, "Phase"),
        turb_line(&pilot, "Contournement")
    );
    assert!(max_bypass_before_vacuum >= cs.smsi_bypass_opening - 0.5, "contournement ouvert pour la SMSI ({max_bypass_before_vacuum:.0} %)");
    assert!(t_motive.is_some_and(|t| t < 30.0), "la vapeur motrice arrive : {t_motive:?}");
    assert!(retention_at_pump.expect("la pompe à vide démarre") >= cs.retention_start - 0.5, "pompe démarrée à {retention_at_pump:?} %");
    assert!(min_retention_pump_on > 25.0, "rétention descendue à {min_retention_pump_on:.1} % pompe en marche (alarme du jeu)");
    let t_vacuum = t_vacuum.expect("le vide se fait");
    assert!(t_vacuum < 300.0, "vide fait à {t_vacuum:.0} s");
    assert!(!admitted_without_vacuum, "pas de vapeur aux turbines avant le vide");
    assert!(t_roll.expect("la turbine 1 se lance") >= t_vacuum, "turbine lancée avant le vide");
    assert!(cond_alert(&pilot, "aucune vapeur motrice").is_none());
    assert!(cond_line(&pilot, "Phase").contains("tenu"), "{}", cond_line(&pilot, "Phase"));
}

#[test]
fn condenseur_previent_si_la_smsi_n_a_pas_de_vapeur() {
    // Même situation, turbines laissées au joueur avec le contournement fermé : le pilote ne peut pas
    // ouvrir le contournement. Il le dit, garde la rétention (pompe à vide arrêtée) et la phase
    // affichée ne prétend pas que le vide est tenu.
    let (mut sim, mut settings) = partie_17_12_sans_vapeur_motrice();
    settings.modes.set(Subsystem::Turbine, Mode::Manual);
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    let alert = cond_alert(&pilot, "aucune vapeur motrice").expect("alerte : SMSI sans vapeur");
    assert_eq!(alert.level, Level::Warning);
    assert!(alert.message.contains("contournement"), "{}", alert.message);
    assert!(cond_line(&pilot, "Ordre pompe à vide").contains("aucune vapeur"), "{}", cond_line(&pilot, "Ordre pompe à vide"));
    assert!(!sim.vacuum_pump, "pompe à vide arrêtée : elle viderait la rétention");
    assert!((sim.retention - 472.0).abs() < 1.0, "rétention gardée ({:.0} L)", sim.retention);
    let phase = cond_line(&pilot, "Phase");
    assert!(phase.contains("PAS ENCORE FAIT"), "{phase}");

    // Le joueur ouvre le contournement à 30 % : la vapeur arrive, la rétention se remplit, le vide se fait.
    sim.bypass_ordered[0] = 30.0;
    sim.bypass[0] = 30.0;
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    eprintln!("contournement ouvert à la main : {:.3} bar · {}", cond_pressure(&sim), cond_line(&pilot, "Ordre pompe à vide"));
    assert!(cond_pressure(&sim) <= settings.condenser.vacuum_ready_pressure + 1e-3, "{:.3} bar", cond_pressure(&sim));
    assert!(cond_alert(&pilot, "aucune vapeur motrice").is_none());
}

#[test]
fn condenseur_en_production_omsi_d_abord_et_retention_tenue() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    // Fuites plus fortes que ce que la pompe économe retire seule, rétention haute.
    sim.air_leak = 0.0015;
    sim.retention = 0.74 * RETENTION_CAPACITY;
    let mut settings = Settings::default();
    settings.rods.target_temp = 310.0;
    settings.modes.set(Subsystem::Condenser, Mode::Auto);
    let mut pilot = Pilot::new();
    let (mut max_return, mut max_smsi): (f64, f64) = (0.0, 0.0);
    let (mut min_omsi, mut max_omsi): (f64, f64) = (100.0, 0.0);
    let mut max_pressure: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 1800.0, 0.5, |sim, t| {
        max_return = max_return.max(sim.return_valve);
        max_smsi = max_smsi.max(sim.ejector_startup);
        if t > 120.0 {
            min_omsi = min_omsi.min(sim.ejector_operational);
            max_omsi = max_omsi.max(sim.ejector_operational);
            max_pressure = max_pressure.max(cond_pressure(sim));
        }
    });
    let retention = sim.retention / RETENTION_CAPACITY * 100.0;
    eprintln!(
        "production : vide {:.2} % ({:.3} bar, max {max_pressure:.3}), OMSI {min_omsi:.0}-{max_omsi:.0} %, SMSI max {max_smsi:.0} %, \
         rétention {retention:.0} % · {}",
        sim.vacuum(),
        cond_pressure(&sim),
        cond_line(&pilot, "Ordre éjecteurs")
    );
    assert!(max_pressure <= settings.condenser.vacuum_ready_pressure, "vide tenu ({max_pressure:.3} bar)");
    assert!(min_omsi >= settings.condenser.omsi_min - 0.5 && max_omsi <= settings.condenser.omsi_base + 0.5, "OMSI {min_omsi:.0}-{max_omsi:.0} %");
    assert!(max_smsi < 1.0, "turbines en marche : l'OMSI suffit, SMSI fermée ({max_smsi:.0} %)");
    assert_eq!(max_return, 0.0, "vanne de retour jamais ouverte (alarme du jeu avec la pompe en marche)");
    // Comme dans le jeu, la OMSI ne descend pas sous 15 % : à ce débit les éjecteurs remplissent
    // presque autant que la pompe économe retire, la rétention trop haute ne baisse que lentement.
    assert!(retention < 73.0, "rétention trop haute : elle baisse ({retention:.0} %)");
    assert!(sim.vacuum_pump && !sim.vacuum_startup, "pompe en marche, économe");

    // Rétention basse (30 %) : la OMSI remonte (jusqu'à 30 %) et la rétention revient vers 50 %
    // sans passer sous le seuil d'alarme du jeu (25 %).
    sim.retention = 0.30 * RETENTION_CAPACITY;
    let mut min_retention: f64 = 100.0;
    run(&mut sim, &mut pilot, &settings, 1200.0, 0.5, |sim, _| {
        min_retention = min_retention.min(sim.retention / RETENTION_CAPACITY * 100.0);
    });
    let retention = sim.retention / RETENTION_CAPACITY * 100.0;
    eprintln!("rétention basse : remontée à {retention:.1} % (min {min_retention:.1}) · {}", cond_line(&pilot, "Ordre éjecteurs"));
    assert!(min_retention > 25.0, "rétention descendue à {min_retention:.1} %");
    assert!((retention - settings.condenser.retention_target).abs() < 5.0, "rétention à {retention:.0} %");
    assert!(cond_pressure(&sim) <= settings.condenser.vacuum_ready_pressure, "vide tenu");
}

#[test]
fn condenseur_l_omsi_ne_bat_pas_entre_deux_crans() {
    // Journal du 18/12 (13h24) : rétention à 49,8 %, l'équilibre demandait une OMSI de ≈ 15,6 %. Le
    // jeu ne prend que des % entiers : le pilote envoyait 15 puis 16 toutes les 0,25 s (460 ordres
    // en 6 minutes). Le cran tenu ne change plus que si la demande s'en écarte franchement.
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    sim.air_leak = 0.0015;
    sim.retention = 0.50 * RETENTION_CAPACITY;
    let mut settings = Settings::default();
    settings.rods.target_temp = 310.0;
    settings.modes.set(Subsystem::Condenser, Mode::Auto);
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 600.0, 0.25, |_, _| {});
    let mut last = sim.ejector_operational;
    let mut changes = 0;
    let (mut min_ret, mut max_ret): (f64, f64) = (100.0, 0.0);
    let (mut min_omsi, mut max_omsi): (f64, f64) = (100.0, 0.0);
    let mut max_pressure: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 1200.0, 0.25, |sim, _| {
        if sim.ejector_operational != last {
            changes += 1;
            last = sim.ejector_operational;
        }
        let r = sim.retention / RETENTION_CAPACITY * 100.0;
        min_ret = min_ret.min(r);
        max_ret = max_ret.max(r);
        min_omsi = min_omsi.min(sim.ejector_operational);
        max_omsi = max_omsi.max(sim.ejector_operational);
        max_pressure = max_pressure.max(cond_pressure(sim));
    });
    eprintln!(
        "OMSI : {changes} changements en 1 200 s ({min_omsi:.0}-{max_omsi:.0} %), rétention {min_ret:.2}-{max_ret:.2} %, \
         pression max {max_pressure:.3} bar · {}",
        cond_line(&pilot, "Ordre éjecteurs")
    );
    assert!(changes <= 40, "l'OMSI bat entre deux crans : {changes} changements en 1 200 s");
    assert!(max_omsi - min_omsi <= 2.0, "OMSI {min_omsi:.0}-{max_omsi:.0} % : elle devrait rester sur deux crans voisins");
    let target = settings.condenser.retention_target;
    assert!(min_ret > target - 3.0 && max_ret < target + 3.0, "rétention {min_ret:.1}-{max_ret:.1} % (visée {target:.0} %)");
    assert!(max_pressure <= settings.condenser.vacuum_ready_pressure, "vide tenu ({max_pressure:.3} bar)");
}

#[test]
fn condenseur_sur_off_referme_la_smsi() {
    let (mut sim, mut settings) = hot_without_vacuum_low_retention();
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 10.0, 0.5, |_, _| {});
    assert_eq!(sim.ejector_startup, 100.0, "remplissage de la rétention");
    assert!(!sim.vacuum_pump);
    settings.modes.set(Subsystem::Condenser, Mode::Manual);
    run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
    assert_eq!(sim.ejector_startup, 0.0, "SMSI refermée en quittant AUTO");
}

#[test]
fn condenseur_arrete_une_pompe_a_vide_qui_vide_la_retention_a_froid() {
    // Ce qui arrivait dans la partie de l'auteur : pompe à vide en marche à froid, sans vapeur, elle
    // vidait la rétention (alarme « rétention basse » du jeu). Le pilote l'arrête.
    let mut sim = Sim::cold_unprepared();
    sim.player_starts_loop(0);
    sim.circ_switch = true;
    sim.circ_ordered = 33.0;
    sim.vacuum_pump = true;
    let mut settings = Settings::default();
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    let alert = cond_alert(&pilot, "Rétention à").expect("alerte sur OFF");
    assert_eq!(alert.level, Level::Warning);
    settings.modes.set(Subsystem::Condenser, Mode::Auto);
    let before = sim.retention;
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert!(!sim.vacuum_pump, "pompe à vide arrêtée : pas de vapeur pour la rétention");
    assert!((sim.retention - before).abs() < 30.0, "rétention gardée ({before:.0} → {:.0} L)", sim.retention);
}

#[test]
fn condenseur_verifie_les_vannes_manuelles_sans_y_toucher() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    sim.cond_suction = SimValve { position: 0.0, actuator: "OFF" };
    sim.cond_air = 0.3;
    let mut settings = Settings::default();
    settings.rods.target_temp = 310.0;
    settings.modes.set(Subsystem::Condenser, Mode::Auto);
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    let alert = cond_alert(&pilot, "VALVULA_VACIO_CONDENSADOR").expect("alerte sur l'aspiration fermée");
    assert_eq!(alert.level, Level::Warning);
    assert!(sim.vacuum() < 97.0, "aspiration fermée : pas de vide ({:.1} %)", sim.vacuum());
    assert!(!pilot.report().journal.iter().any(|e| e.value.contains("VALVULA_VACIO_CONDENSADOR")), "le pilote n'y touche pas");

    // Le joueur la rouvre : le vide revient, l'alerte disparaît.
    sim.cond_suction = SimValve { position: 100.0, actuator: "OFF" };
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    assert!(cond_pressure(&sim) <= 0.1, "{:.3} bar", cond_pressure(&sim));
    assert!(cond_alert(&pilot, "VALVULA_VACIO_CONDENSADOR").is_none());
}

#[test]
fn condenseur_sur_off_previent_si_la_vapeur_arrive_sans_vide() {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    sim.vacuum_pump = false;
    sim.cond_air = 0.3;
    let settings = Settings::default();
    let mut pilot = Pilot::new();
    let sent = run(&mut sim, &mut pilot, &settings, 30.0, 0.5, |_, _| {});
    assert_eq!(sent, 0);
    let alert = cond_alert(&pilot, "De la vapeur part au condenseur").expect("alerte même sur OFF");
    assert_eq!(alert.level, Level::Warning);
    assert_eq!(pilot.report().key.condenser_ready, Some(false));
}

#[test]
fn condenseur_l_essai_n_envoie_rien() {
    let mut sim = Sim::cold_unprepared();
    sim.player_starts_loop(0);
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::Condenser, Mode::Trial);
    let mut pilot = Pilot::new();
    let sent = run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert_eq!(sent, 0);
    assert!(!sim.circ_switch && !sim.vacuum_pump && !sim.makeup);
    let journal = pilot.report().journal;
    assert!(journal.iter().any(|e| e.outcome == Outcome::DryRun && e.variable == "CONDENSER_CIRCULATION_PUMP_SWITCH"));
    // En essai, la circulation ne démarre pas pour de vrai : la pompe à vide l'attend, comme en vrai.
    assert!(cond_line(&pilot, "Ordre pompe à vide").contains("attend la pompe de circulation"), "{}", cond_line(&pilot, "Ordre pompe à vide"));
}

// --- Turbines et production.

fn turb_report(pilot: &Pilot) -> crate::control::SubsystemReport {
    pilot.report().subsystems.iter().find(|r| r.subsystem == Subsystem::Turbine).unwrap().clone()
}

fn turb_line(pilot: &Pilot, label: &str) -> String {
    turb_report(pilot).lines.iter().find(|(l, _)| l == label).map(|(_, v)| v.to_string()).unwrap_or_default()
}

fn turb_alert(pilot: &Pilot, text: &str) -> Option<crate::control::Alert> {
    pilot.report().alerts.into_iter().find(|a| a.subsystem == Subsystem::Turbine && a.message.contains(text))
}

fn total_mw(sim: &Sim) -> f64 {
    sim.grid_mw()
}

/// Toute la centrale en AUTO depuis l'arrêt à froid, admission et contournement ouverts comme dans
/// la partie de l'auteur ; le « joueur » simulé couple et découple les alternateurs.
fn cold_plant_all_auto() -> (Sim, Settings) {
    let (mut sim, mut settings) = cold_with_dose();
    sim.mscv_ordered = [100.0; LOOPS];
    sim.mscv = [100.0; LOOPS];
    sim.bypass_ordered = [100.0; LOOPS];
    sim.bypass = [100.0; LOOPS];
    sim.demand_profile = vec![(0.0, 300.0)];
    sim.auto_couple = true;
    settings.turbine.steam_pressure_max = 70.0;
    for sub in Subsystem::ALL {
        settings.modes.set(sub, Mode::Auto);
    }
    (sim, settings)
}

#[test]
fn turbines_procedure_complete_lancement_couplage_charge_et_arret() {
    use crate::control::TurbineStep;
    let (mut sim, mut settings) = cold_plant_all_auto();
    let mut pilot = Pilot::new();

    // À l'arrêt : l'admission se ferme avant que la vapeur arrive, le contournement aussi (pas de vapeur).
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert_eq!(sim.mscv_ordered, [0.0; LOOPS], "admission fermée à l'arrêt");
    assert_eq!(sim.bypass_ordered, [0.0; LOOPS], "contournement fermé tant qu'il n'y a pas de vapeur");
    assert!(turb_line(&pilot, "Programme").starts_with("Arrêt"), "{}", turb_line(&pilot, "Programme"));

    settings.rods.order(CoreOrder::Start);
    let mut steps_seen: Vec<[TurbineStep; LOOPS]> = Vec::new();
    let mut turning_before_power = false;
    let mut rolled_without_vacuum = false;
    let mut bypass_before_coupling = false;
    let mut max_rpm_uncoupled: f64 = 0.0;
    let mut max_sg_pressure: f64 = 0.0;
    let mut t_power = None;
    let mut t_roll = None;
    let mut t_coupled = None;
    let mut sync_asked = false;
    let mut worst_late_error: f64 = 0.0;
    for k in 0..(4 * 3600) {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let phase = pilot.report().key.phase.phase;
        if phase == Phase::Power && t_power.is_none() {
            t_power = Some(sim.time);
        }
        let steps: [TurbineStep; LOOPS] = std::array::from_fn(|i| pilot.turbine_step(i));
        if steps_seen.last() != Some(&steps) {
            eprintln!(
                "t={:.0} s ({:?}) : {steps:?}, {:?} tr/min, {:.0} MW, admission {:?}, contournement {:?}, GV {:?} bar, vide {:.1} %",
                sim.time,
                phase,
                sim.rpm.map(|r| r.round()),
                total_mw(&sim),
                sim.mscv_ordered.map(|o| (o * 10.0).round() / 10.0),
                sim.bypass_ordered.map(|o| o.round()),
                sim.sg_pressure.map(|p| p.round()),
                sim.vacuum()
            );
            steps_seen.push(steps);
        }
        if steps.contains(&TurbineStep::Rolling) && t_roll.is_none() {
            t_roll = Some(sim.time);
            rolled_without_vacuum |= cond_pressure(&sim) > settings.condenser.vacuum_lost_pressure;
        }
        if sim.breaker_closed.iter().any(|&b| b) && t_coupled.is_none() {
            t_coupled = Some(sim.time);
        }
        turning_before_power |= t_power.is_none() && sim.rpm.iter().any(|&r| r > 10.0);
        bypass_before_coupling |= t_coupled.is_none() && sim.bypass.iter().any(|&b| b > 5.0);
        for i in 0..LOOPS {
            if !sim.breaker_closed[i] {
                max_rpm_uncoupled = max_rpm_uncoupled.max(sim.rpm[i]);
            }
        }
        if t_power.is_some() {
            max_sg_pressure = max_sg_pressure.max(sim.sg_pressure[0]);
        }
        sync_asked |= turb_alert(&pilot, "prête à coupler").is_some();
        // Erreur de production sur la dernière heure.
        if k >= 3 * 3600 {
            worst_late_error = worst_late_error.max((total_mw(&sim) - 300.0 * 1.02).abs());
        }
    }
    eprintln!(
        "puissance à {t_power:?} s, lancement à {t_roll:?} s, couplage à {t_coupled:?} s, vitesse max à vide {max_rpm_uncoupled:.0} tr/min, \
         GV max {max_sg_pressure:.1} bar, pire écart sur la dernière heure {worst_late_error:.1} MW · {}",
        turb_line(&pilot, "Turbine 1")
    );
    let (t_power, t_roll) = (t_power.expect("puissance"), t_roll.expect("lancement des turbines"));
    assert!(!turning_before_power, "aucune turbine ne tourne avant la puissance");
    assert!(t_roll >= t_power, "lancement en puissance seulement");
    assert!(!rolled_without_vacuum, "pas de lancement sans vide");
    assert!(bypass_before_coupling, "avant le couplage, la vapeur part au condenseur par le contournement");
    assert!(sync_asked, "le pilote demande au joueur de coupler");
    assert!(t_coupled.is_some(), "alternateurs couplés");
    assert_eq!(sim.bad_syncs, 0, "couplages toujours faits à la vitesse de synchro");
    assert_eq!(sim.trips, 0, "aucun déclenchement");
    assert!(max_rpm_uncoupled < SYNC_RPM + 10.0, "dépassement de la vitesse de synchro : {max_rpm_uncoupled:.0} tr/min");
    assert!(sim.breaker_closed.iter().all(|&b| b), "les trois turbines couplées");
    for i in 0..LOOPS {
        assert_eq!(pilot.turbine_step(i), TurbineStep::Loaded);
    }
    assert!(worst_late_error < 0.03 * 306.0, "production à {:.0} MW pour 306 (écart {worst_late_error:.1})", total_mw(&sim));
    assert!(max_sg_pressure < settings.steam_gen.vent_open_above, "GV monté à {max_sg_pressure:.1} bar : le contournement doit suffire");
    assert_eq!(turb_report(&pilot).state, LoopState::Active);

    // Mise à l'arrêt : baisse de charge, demande de découplage, admission fermée une fois découplée.
    settings.rods.order(CoreOrder::Stop);
    let mut unloading_seen = false;
    let mut decouple_asked = false;
    let mut t_all_open = None;
    for _ in 0..3600 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        unloading_seen |= (0..LOOPS).any(|i| pilot.turbine_step(i) == TurbineStep::Unloading);
        decouple_asked |= turb_alert(&pilot, "attend le disjoncteur").is_some();
        if sim.breaker_closed.iter().all(|&b| !b) && t_all_open.is_none() {
            t_all_open = Some(sim.time);
        }
    }
    eprintln!(
        "arrêt : découplées à {t_all_open:?} s, {:?} tr/min, admission {:?}, contournement {:?}, GV {:?} bar · {}",
        sim.rpm.map(|r| r.round()),
        sim.mscv_ordered,
        sim.bypass_ordered.map(|b| b.round()),
        sim.sg_pressure.map(|p| p.round()),
        turb_line(&pilot, "Programme")
    );
    assert!(unloading_seen, "baisse de charge avant découplage");
    assert!(decouple_asked, "le pilote demande au joueur de découpler");
    assert!(t_all_open.is_some(), "toutes découplées");
    assert_eq!(sim.mscv_ordered, [0.0; LOOPS], "admission fermée après le découplage");
    assert!(sim.rpm.iter().all(|&r| r < 1000.0), "les turbines ralentissent : {:?}", sim.rpm);
    assert_eq!(sim.trips, 0);
    for i in 0..LOOPS {
        assert_eq!(pilot.turbine_step(i), TurbineStep::Stopped);
    }
}

/// Centrale en puissance (faux jeu à l'équilibre, alternateurs couplés), tout en AUTO, demande fixe.
fn hot_all_auto(demand: f64) -> (Sim, Settings) {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, demand)];
    (sim, all_auto())
}

#[test]
fn turbines_attendent_le_vide_pour_admettre_la_vapeur() {
    use crate::control::TurbineStep;
    // Centrale chaude, turbines arrêtées, vide perdu : le contournement est fermé (le condenseur ne
    // peut pas prendre la vapeur) et les turbines attendent que le condenseur refasse le vide.
    let (mut sim, _) = hot_on_bypass_without_vacuum();
    let settings = all_auto();
    let mut pilot = Pilot::new();
    let mut admitted_without_vacuum = false;
    let mut dumped_without_vacuum = false;
    let mut dumped_for_smsi = false;
    let mut waited_for_condenser = false;
    let mut roll = None;
    // Le vide est « fait » à 0,1 bar ; une fois fait, il n'est perdu qu'au-dessus de 0,2 bar. Le
    // contournement peut rouvrir plus tôt, dès que le condenseur n'est plus en défaut (vide ≥ 90 %).
    let cs = &settings.condenser;
    let mut vacuum_made = false;
    for _ in 0..900 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let pressure = cond_pressure(&sim);
        vacuum_made |= pressure <= cs.vacuum_ready_pressure + 1e-3;
        if !vacuum_made || pressure > cs.vacuum_lost_pressure {
            admitted_without_vacuum |= sim.mscv_ordered.iter().any(|&o| o > 0.0);
        }
        if pressure > cs.vacuum_lost_pressure || sim.vacuum() < cs.vacuum_low_alert {
            // Sans vide, le contournement ne s'ouvre que pour la SMSI, qui y prend sa vapeur.
            let dumping = sim.bypass_ordered.iter().any(|&b| b > 0.0);
            dumped_without_vacuum |= dumping && sim.ejector_startup < 1.0;
            dumped_for_smsi |= dumping && sim.ejector_startup >= 1.0;
        }
        waited_for_condenser |= matches!(turb_report(&pilot).state, LoopState::Waiting(ref m) if m.contains("condenseur"));
        if roll.is_none() && (0..LOOPS).any(|i| pilot.turbine_step(i) == TurbineStep::Rolling) {
            roll = Some((sim.time, pressure));
        }
    }
    eprintln!("lancement à {roll:?} (s, bar) · {}", turb_line(&pilot, "Condenseur"));
    assert!(waited_for_condenser, "le pilote dit attendre le condenseur");
    assert!(!admitted_without_vacuum, "pas de vapeur aux turbines sans vide");
    assert!(!dumped_without_vacuum, "contournement fermé sans vide, sauf pour la SMSI");
    assert!(dumped_for_smsi, "contournement ouvert pour la SMSI pendant que le vide se fait");
    let (_, pressure_at_roll) = roll.expect("les turbines se lancent une fois le vide refait");
    assert!(pressure_at_roll <= cs.vacuum_lost_pressure, "lancées à {pressure_at_roll:.3} bar au condenseur");
}

#[test]
fn turbines_perte_de_charge_retenue_a_la_synchro_puis_recouplage() {
    use crate::control::TurbineStep;
    let (mut sim, settings) = hot_all_auto(800.0);
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    assert_eq!(pilot.turbine_step(0), TurbineStep::Loaded);
    let mw_before = sim.gen_kw[0] / 1000.0;
    // Le disjoncteur de la turbine 1 s'ouvre en charge.
    sim.open_breaker(0);
    let mut max_rpm: f64 = 0.0;
    let mut max_bypass: f64 = 0.0;
    let mut warned = false;
    for _ in 0..600 {
        run(&mut sim, &mut pilot, &settings, 0.5, 0.5, |_, _| {});
        max_rpm = max_rpm.max(sim.rpm[0]);
        max_bypass = max_bypass.max(sim.bypass[0]);
        warned |= turb_alert(&pilot, "découplée en charge").is_some();
    }
    eprintln!(
        "perte de {mw_before:.0} MW : pointe à {max_rpm:.0} tr/min, contournement jusqu'à {max_bypass:.0} %, {:.0} tr/min ensuite · {} MW au total · {}",
        sim.rpm[0],
        total_mw(&sim).round(),
        turb_line(&pilot, "Turbine 1")
    );
    assert!(warned, "le joueur est prévenu");
    assert_eq!(sim.trips, 0, "pas de déclenchement");
    assert!(max_rpm < settings.turbine.trip_rpm, "pointe à {max_rpm:.0} tr/min");
    assert!(max_bypass > 20.0, "la vapeur de la turbine part au contournement");
    assert_eq!(pilot.turbine_step(0), TurbineStep::Synchronizing, "retenue à la vitesse de synchro");
    assert!((sim.rpm[0] - SYNC_RPM).abs() <= settings.turbine.sync_band);
    assert!((total_mw(&sim) - 816.0).abs() < 0.03 * 816.0, "les deux autres reprennent la demande : {:.0} MW", total_mw(&sim));
    // Le joueur recouple : la turbine reprend sa part en rampe.
    sim.close_breaker(0);
    run(&mut sim, &mut pilot, &settings, 600.0, 0.5, |_, _| {});
    assert_eq!(sim.bad_syncs, 0);
    assert_eq!(pilot.turbine_step(0), TurbineStep::Loaded);
    assert!(sim.gen_kw[0] / 1000.0 > 0.8 * mw_before, "turbine 1 à {:.0} MW", sim.gen_kw[0] / 1000.0);
    assert!((total_mw(&sim) - 816.0).abs() < 0.03 * 816.0, "{:.0} MW", total_mw(&sim));
}

#[test]
fn turbine_en_montee_garde_sa_vapeur_et_ne_se_croit_pas_couplee() {
    use crate::control::TurbineStep;
    // Partie de l'auteur (17/12, 20 h) : demande 20 MW, turbine 1 découplée qui affiche déjà des kW
    // (comme le jeu), GV 1 qui fait plus de vapeur qu'il ne peut en sortir (jusqu'à 71 bar). Le pilote
    // s'est cru couplé, a refermé l'admission pour tenir 20 MW, le contournement s'est ouvert à 100 %
    // et a pris toute la vapeur : la turbine est retombée à 0 tr/min et n'est jamais repartie.
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 20.0)];
    sim.turbines_stopped();
    // Comme au début de l'incident : la vapeur part déjà au condenseur par le contournement.
    sim.bypass_ordered = [60.0; LOOPS];
    sim.bypass = [60.0; LOOPS];
    sim.sg_outlet_max[0] = 450.0;
    let mut settings = all_auto();
    settings.primary.auto = false;
    let mut pilot = Pilot::new();
    let mut loaded_uncoupled = false;
    let mut t_sync = None;
    let mut min_rpm_after_sync = f64::INFINITY;
    let mut max_rpm: f64 = 0.0;
    let mut starved_for: f64 = 0.0;
    let mut worst_starved: f64 = 0.0;
    let mut max_pressure: f64 = 0.0;
    let mut ready = false;
    let mut yielded = false;
    for _ in 0..1200 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let step = pilot.turbine_step(0);
        loaded_uncoupled |= matches!(step, TurbineStep::Loaded | TurbineStep::Unloading);
        max_rpm = max_rpm.max(sim.rpm[0]);
        if sim.time > 30.0 {
            max_pressure = sim.sg_pressure.iter().fold(max_pressure, |m, &p| m.max(p));
        }
        if t_sync.is_none() && (sim.rpm[0] - SYNC_RPM).abs() <= settings.turbine.sync_band {
            t_sync = Some(sim.time);
        }
        if t_sync.is_some() {
            min_rpm_after_sync = min_rpm_after_sync.min(sim.rpm[0]);
        }
        // Une turbine lancée qui n'a plus de quoi tenir sa vitesse (couple sous le minimum du jeu).
        if step == TurbineStep::Rolling && sim.rpm[0] > 50.0 && sim.torque[0] < TORQUE_MIN {
            starved_for += 1.0;
            worst_starved = worst_starved.max(starved_for);
        } else {
            starved_for = 0.0;
        }
        ready |= turb_alert(&pilot, "prête à coupler").is_some();
        yielded |= !turb_line(&pilot, "Vapeur aux turbines").is_empty();
    }
    eprintln!(
        "synchro à {t_sync:?} s, pointe {max_rpm:.0} tr/min, ensuite au moins {min_rpm_after_sync:.0}, GV jusqu'à {max_pressure:.1} bar, \
         pire manque de vapeur {worst_starved:.0} s, contournement cédé : {yielded} · {} · {}",
        turb_line(&pilot, "Turbine 1"),
        turb_line(&pilot, "Vapeur aux turbines")
    );
    assert!(!loaded_uncoupled, "disjoncteur ouvert : la turbine n'est jamais « en charge », même avec des kW affichés");
    assert!(t_sync.is_some(), "la turbine atteint la vitesse de synchro");
    assert!(max_rpm < SYNC_RPM + 10.0, "dépassement : {max_rpm:.0} tr/min");
    assert!(min_rpm_after_sync > SYNC_RPM - 3.0 * settings.turbine.sync_band, "retombée à {min_rpm_after_sync:.0} tr/min après la synchro");
    assert!(worst_starved <= 15.0, "turbine privée de vapeur pendant {worst_starved:.0} s");
    assert!(max_pressure < settings.steam_gen.vent_open_above, "GV monté à {max_pressure:.1} bar");
    assert_eq!(pilot.turbine_step(0), TurbineStep::Synchronizing);
    assert!(ready, "le pilote demande au joueur de coupler");
    assert!(sim.mscv_ordered[0] > 0.0, "admission ouverte à la synchro");

    // Le joueur couple : la turbine garde au moins le couple minimal (pas de décrochage) et suit la
    // demande (20 MW) plus la marge et la consommation de la centrale : plus de 44 MW pour 20 demandés
    // (18/12, ancien plancher de 12 % de couple).
    sim.close_breaker(0);
    let mut min_torque = f64::INFINITY;
    let mut late = (f64::INFINITY, f64::NEG_INFINITY);
    for k in 0..600 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        min_torque = min_torque.min(sim.torque[0]);
        if k >= 300 {
            let mw = sim.gen_kw[0] / 1000.0;
            late = (late.0.min(mw), late.1.max(mw));
        }
    }
    eprintln!(
        "couplée : {:.1} MW, couple min {min_torque:.1} %, {} · {}",
        sim.gen_kw[0] / 1000.0,
        turb_line(&pilot, "Turbine 1"),
        turb_line(&pilot, "Charge minimale")
    );
    eprintln!("production sur les 5 dernières minutes : {:.1} à {:.1} MW · {}", late.0, late.1, turb_line(&pilot, "Production"));
    assert_eq!(sim.stalls, 0, "l'alternateur ne décroche pas");
    assert_eq!(sim.bad_syncs, 0);
    assert!(sim.breaker_closed[0]);
    assert_eq!(pilot.turbine_step(0), TurbineStep::Loaded);
    assert!(min_torque >= TORQUE_MIN, "couple descendu à {min_torque:.1} %");
    // 20 MW + 2 % + 0,3 MW pour la centrale = 20,7 MW visés ; vannes au % près : jamais sous la
    // demande plus la consommation de la centrale (18/12 : 19,2 MW tenus pour 20 demandés).
    let wanted = 20.0 * 1.02 + sim.consumption_kw / 1000.0;
    let floor = 20.0 + sim.consumption_kw / 1000.0;
    assert!(late.0 >= floor && late.1 <= wanted + 5.0, "production {:.1} à {:.1} MW pour {wanted:.1} visés", late.0, late.1);
    assert!(turb_line(&pilot, "Charge minimale").is_empty(), "20 MW est au-dessus de la charge minimale (≈ 16 MW)");
    assert!(turb_line(&pilot, "Production").contains("pour la centrale"), "{}", turb_line(&pilot, "Production"));
}

#[test]
fn turbine_en_montee_garde_sa_vapeur_gv_au_plafond() {
    use crate::control::TurbineStep;
    // Partie de l'auteur (17/12, 23 h 53) : GV 1 à 72-78 bar (sortie du GV au plafond, c'est le cœur
    // qui fixe sa pression), turbine 1 à 1 250 tr/min. L'ancienne règle « GV prioritaire à +10 bar »
    // a rouvert le contournement jusqu'à 100 % : servi avant la turbine, il a pris toute la vapeur, la
    // turbine est retombée à 0 tr/min puis est repartie deux minutes plus tard. Et en montée, couple
    // jusqu'à 30-38 % : ≈ 100 MW découplés, qui ne vont que dans les bancs de résistances.
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 20.0)];
    sim.turbines_stopped();
    sim.bypass_ordered = [60.0; LOOPS];
    sim.bypass = [60.0; LOOPS];
    sim.bypass_rate = 1.25;
    // Sortie du GV 1 au plafond : il monte vers 75-80 bar, comme le 17/12.
    sim.sg_outlet_max[0] = 380.0;
    // Barres de résistance pas activées : le jeu annonce 0 MW de capacité. Comme l'autopilote du jeu, le
    // pilote ne lance pas la turbine (son courant découplé userait l'alternateur) et demande de les brancher.
    sim.resistor_capacity_mw = Some(0.0);
    let settings = all_auto();
    let mut pilot = Pilot::new();
    let mut rolled_without_banks = false;
    let mut asked_banks = false;
    for _ in 0..120 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        rolled_without_banks |= pilot.turbine_step(0) != TurbineStep::Stopped || sim.rpm[0] > 1.0;
        asked_banks |= turb_alert(&pilot, "Bancs de résistances à 0 MW").is_some();
    }
    let waiting = turb_line(&pilot, "Lancement en attente");
    eprintln!("bancs à 0 MW : {waiting} · {:?}", turb_report(&pilot).state);
    assert!(!rolled_without_banks, "turbine lancée sans bancs de résistances");
    assert!(asked_banks, "le pilote demande de brancher les bancs");
    assert!(waiting.contains("branche-les"), "{waiting}");
    assert!(matches!(turb_report(&pilot).state, LoopState::Waiting(ref m) if m.contains("bancs de résistances")));
    // Le joueur branche les bancs (partie de test de l'auteur : 1 000 MW).
    sim.resistor_capacity_mw = Some(1000.0);
    let mut t_sync = None;
    let mut max_pressure: f64 = 0.0;
    let mut max_bypass_turning: f64 = 0.0;
    let mut starved_for: f64 = 0.0;
    let mut worst_starved: f64 = 0.0;
    let mut min_rpm_after_1000 = f64::INFINITY;
    let mut passed_1000 = false;
    let mut max_mw_uncoupled: f64 = 0.0;
    let mut gv_high_alert = false;
    let mut no_capacity_alert = false;
    for _ in 0..1200 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let step = pilot.turbine_step(0);
        if step == TurbineStep::Rolling && sim.rpm[0] > 300.0 {
            max_pressure = max_pressure.max(sim.sg_pressure[0]);
            max_bypass_turning = max_bypass_turning.max(sim.bypass[0]);
        }
        if step == TurbineStep::Rolling && sim.rpm[0] > 50.0 && sim.torque[0] < TORQUE_MIN {
            starved_for += 1.0;
            worst_starved = worst_starved.max(starved_for);
        } else {
            starved_for = 0.0;
        }
        passed_1000 |= sim.rpm[0] > 1000.0;
        if passed_1000 {
            min_rpm_after_1000 = min_rpm_after_1000.min(sim.rpm[0]);
        }
        if t_sync.is_none() && (sim.rpm[0] - SYNC_RPM).abs() <= settings.turbine.sync_band {
            t_sync = Some(sim.time);
        }
        if !sim.breaker_closed[0] {
            max_mw_uncoupled = max_mw_uncoupled.max(sim.gen_kw[0] / 1000.0);
        }
        gv_high_alert |= turb_alert(&pilot, "au-dessus des").is_some();
    }
    eprintln!(
        "synchro à {t_sync:?} s, GV jusqu'à {max_pressure:.1} bar, contournement jusqu'à {max_bypass_turning:.0} %, \
         pire manque de vapeur {worst_starved:.0} s, au moins {min_rpm_after_1000:.0} tr/min après 1 000, \
         {max_mw_uncoupled:.0} MW découplée au plus · {} · {}",
        turb_line(&pilot, "Turbine 1"),
        turb_line(&pilot, "Courant à vide")
    );
    assert!(max_pressure >= 75.0, "essai à refaire : GV seulement à {max_pressure:.1} bar");
    assert!(t_sync.is_some(), "la turbine atteint la vitesse de synchro");
    assert!(max_bypass_turning <= 90.5, "contournement à {max_bypass_turning:.0} % turbine lancée");
    assert!(worst_starved <= 5.0, "turbine privée de vapeur pendant {worst_starved:.0} s");
    assert!(min_rpm_after_1000 > 900.0, "retombée à {min_rpm_after_1000:.0} tr/min");
    let roll_max = settings.turbine.roll_torque_max;
    assert!(
        max_mw_uncoupled <= ALTERNATOR_MW * (roll_max + 3.0) / 100.0,
        "{max_mw_uncoupled:.0} MW découplée (couple de montée {roll_max:.0} %)"
    );
    assert!(gv_high_alert, "le pilote explique que c'est le cœur qui fixe la pression du GV");
    assert_eq!(pilot.turbine_step(0), TurbineStep::Synchronizing);
    // Bancs débranchés pendant que la turbine attend le couplage : alerte (son courant use l'alternateur).
    sim.resistor_capacity_mw = Some(0.0);
    for _ in 0..30 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        no_capacity_alert |= turb_alert(&pilot, "0 MW de capacité").is_some();
    }
    assert!(no_capacity_alert, "le pilote prévient que les bancs de résistances n'absorbent rien");
    assert_eq!(pilot.turbine_step(0), TurbineStep::Synchronizing, "la turbine reste à la synchro, au couple plancher");
}

/// Montée en vitesse avec des bancs de résistances de `capacity` MW, turbines `in_service`, demande
/// `demand` MW, le « joueur » couple à la synchro. Renvoie le faux jeu, le pilote, la plus forte puissance découplée totale (MW),
/// le plus grand nombre de turbines découplées lancées en même temps, et la vitesse la plus basse
/// d'une turbine découplée une fois passée 1 000 tr/min.
fn roll_with_resistors(capacity: f64, in_service: [bool; LOOPS], demand: f64, seconds: f64) -> (Sim, Pilot, f64, usize, f64) {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, demand)];
    sim.turbines_stopped();
    sim.bypass_ordered = [60.0; LOOPS];
    sim.bypass = [60.0; LOOPS];
    sim.resistor_capacity_mw = Some(capacity);
    sim.auto_couple = true;
    let mut settings = all_auto();
    settings.turbine.in_service = in_service;
    let mut pilot = Pilot::new();
    let mut max_uncoupled: f64 = 0.0;
    let mut max_spinning = 0;
    let mut passed = [false; LOOPS];
    let mut min_rpm_after_1000 = f64::INFINITY;
    for _ in 0..(seconds as usize) {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |sim, _| {
            let uncoupled: f64 = (0..LOOPS).filter(|&i| !sim.breaker_closed[i]).map(|i| sim.gen_kw[i] / 1000.0).sum();
            max_uncoupled = max_uncoupled.max(uncoupled);
            let spinning = (0..LOOPS).filter(|&i| !sim.breaker_closed[i] && sim.rpm[i] > 50.0).count();
            max_spinning = max_spinning.max(spinning);
            for i in 0..LOOPS {
                passed[i] |= sim.rpm[i] > 1000.0;
                if passed[i] && !sim.breaker_closed[i] {
                    min_rpm_after_1000 = min_rpm_after_1000.min(sim.rpm[i]);
                }
            }
        });
    }
    (sim, pilot, max_uncoupled, max_spinning, min_rpm_after_1000)
}

#[test]
fn montee_en_vitesse_bridee_par_de_petits_bancs_de_resistances() {
    use crate::control::TurbineStep;
    // Partie en début de jeu (18/12) : bancs de résistances peu améliorés. Avec l'ancien plancher de 12-13 %
    // de couple, la turbine découplée envoyait 40-50 MW aux bancs près de la synchro, bien plus qu'ils
    // n'absorbent. Ici 25 MW de capacité : le pilote vise 80 % (20 MW) sur la puissance mesurée, au couple
    // plancher de 4 % au plus bas (≈ 16 MW à la synchro), et la turbine monte quand même jusqu'à 3 060 tr/min.
    let (sim, pilot, max_uncoupled, _, min_rpm) = roll_with_resistors(25.0, [true, false, false], 20.0, 1500.0);
    eprintln!(
        "25 MW de bancs : {max_uncoupled:.1} MW découplée au plus, au moins {min_rpm:.0} tr/min après 1 000 · {} · {}",
        turb_line(&pilot, "Turbine 1"),
        turb_line(&pilot, "Production")
    );
    assert!(sim.breaker_closed[0], "la turbine atteint la synchro et le joueur la couple");
    assert_eq!(pilot.turbine_step(0), TurbineStep::Loaded);
    assert_eq!(sim.stalls, 0);
    assert_eq!(sim.bad_syncs, 0);
    assert!(max_uncoupled <= 25.0, "{max_uncoupled:.1} MW découplée pour 25 MW de bancs");
    assert!(min_rpm > 900.0, "retombée à {min_rpm:.0} tr/min pendant la montée");
    // Couplée : la demande (20 MW) plus la marge et la consommation, pas 44 MW.
    let mw = sim.gen_kw[0] / 1000.0;
    assert!((19.5..=26.0).contains(&mw), "couplée à {mw:.1} MW pour 20 MW demandés");
}

#[test]
fn montee_en_vitesse_une_turbine_a_la_fois_si_les_bancs_sont_petits() {
    use crate::control::TurbineStep;
    // 30 MW de bancs, trois turbines, 150 MW demandés : 80 % = 24 MW, pas assez pour deux turbines au
    // couple plancher près de la synchro (≈ 16 MW chacune). Elles se lancent l'une après l'autre, chacune
    // une fois la précédente couplée, sans jamais dépasser la capacité des bancs.
    let (sim, pilot, max_uncoupled, max_spinning, min_rpm) = roll_with_resistors(30.0, [true; LOOPS], 150.0, 3600.0);
    eprintln!(
        "30 MW de bancs, 3 turbines : {max_uncoupled:.1} MW découplées au plus, {max_spinning} lancée(s) à la fois, \
         au moins {min_rpm:.0} tr/min après 1 000 · couplées {:?}",
        sim.breaker_closed
    );
    assert_eq!(max_spinning, 1, "une seule montée à la fois");
    assert!(max_uncoupled <= 30.0, "{max_uncoupled:.1} MW découplées pour 30 MW de bancs");
    assert!(sim.breaker_closed.iter().all(|&b| b), "les trois turbines couplées l'une après l'autre");
    for i in 0..LOOPS {
        assert_eq!(pilot.turbine_step(i), TurbineStep::Loaded);
    }
    assert_eq!(sim.stalls, 0);
    assert!(min_rpm > 900.0, "retombée à {min_rpm:.0} tr/min pendant une montée");
}

#[test]
fn montee_en_vitesse_grands_bancs_couple_max_de_montee() {
    // Partie de test de l'auteur : 1 000 MW de bancs. La capacité ne bride pas, le couple max de montée
    // (15 %) oui : la montée reste rapide, et la puissance découplée ne dépasse pas ce couple.
    let (sim, _pilot, max_uncoupled, _, _) = roll_with_resistors(1000.0, [true, false, false], 20.0, 900.0);
    eprintln!("1 000 MW de bancs : {max_uncoupled:.1} MW découplée au plus, couplée : {}", sim.breaker_closed[0]);
    assert!(sim.breaker_closed[0], "couplée en moins de 15 min");
    assert!(max_uncoupled <= ALTERNATOR_MW * (15.0 + 3.0) / 100.0, "{max_uncoupled:.1} MW découplée");
}

/// Turbine 2 découplée et emballée à 3 320 tr/min (admission fermée côté jeu pour que seule la
/// commande du pilote puisse la déclencher). Dans le jeu, une turbine découplée plafonne à sa vitesse
/// max : elle ne s'emballe qu'avec plus de 100 % de couple (imposé ici).
fn runaway_turbine(trip_enabled: bool) -> (Sim, Settings, Pilot) {
    let (mut sim, mut settings) = hot_all_auto(800.0);
    settings.turbine.trip_enabled = trip_enabled;
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    sim.open_breaker(1);
    sim.mscv_ordered[1] = 0.0;
    sim.mscv[1] = 0.0;
    sim.torque_forced[1] = Some(110.0);
    sim.torque[1] = 110.0;
    sim.rpm[1] = 3320.0;
    run(&mut sim, &mut pilot, &settings, 30.0, 0.5, |_, _| {});
    (sim, settings, pilot)
}

#[test]
fn turbines_survitesse_declenchement_puis_rearmement() {
    use crate::control::TurbineStep;
    let (mut sim, mut settings, mut pilot) = runaway_turbine(true);
    assert_eq!(sim.trips, 1, "STEAM_TURBINE_TRIP envoyé une fois");
    assert!(turb_alert(&pilot, "déclenchées").is_some());
    assert!(matches!(turb_report(&pilot).state, LoopState::Forced(_)));
    assert!(pilot.report().key.turbine_tripped);
    for i in 0..LOOPS {
        assert_eq!(pilot.turbine_step(i), TurbineStep::Tripped);
    }
    // Rien ne repart tout seul, et le déclenchement n'est pas répété.
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    assert_eq!(sim.trips, 1);
    assert_eq!(sim.mscv_ordered, [0.0; LOOPS]);
    assert!(sim.breaker_closed.iter().all(|&b| !b));
    // Le joueur réarme depuis le tableau de bord : le pilote relance la procédure.
    settings.turbine.rearm();
    run(&mut sim, &mut pilot, &settings, 10.0, 0.5, |_, _| {});
    eprintln!("après réarmement : {:?} · {}", (0..LOOPS).map(|i| pilot.turbine_step(i)).collect::<Vec<_>>(), turb_line(&pilot, "Turbine 2"));
    assert!(!pilot.report().key.turbine_tripped);
    assert!((0..LOOPS).all(|i| pilot.turbine_step(i) != TurbineStep::Tripped));
    assert!(!matches!(turb_report(&pilot).state, LoopState::Forced(_)));
}

#[test]
fn sans_l_option_de_declenchement_le_pilote_ferme_seulement_l_admission() {
    let (sim, _, pilot) = runaway_turbine(false);
    assert_eq!(sim.trips, 0, "pas de STEAM_TURBINE_TRIP");
    assert_eq!(sim.mscv_ordered[1], 0.0, "admission fermée");
    assert!(pilot.report().journal.iter().all(|e| e.variable != "STEAM_TURBINE_TRIP"));
    assert!(!pilot.report().key.turbine_tripped);
}

#[test]
fn une_turbine_decochee_est_laissee_au_joueur() {
    use crate::control::TurbineStep;
    let (mut sim, mut settings) = hot_all_auto(800.0);
    settings.turbine.in_service[1] = false;
    // Valeurs repères : le pilote ne doit pas y toucher.
    sim.mscv_ordered[1] = 50.0;
    sim.bypass_ordered[1] = 3.0;
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 600.0, 0.5, |_, _| {});
    eprintln!("{:.0} MW au total, turbine 2 à {:.0} MW · {}", total_mw(&sim), sim.gen_kw[1] / 1000.0, turb_line(&pilot, "Turbine 2"));
    assert_eq!(pilot.turbine_step(1), TurbineStep::Player);
    assert_eq!((sim.mscv_ordered[1], sim.bypass_ordered[1]), (50.0, 3.0));
    assert_eq!(pilot.turbine_step(0), TurbineStep::Loaded);
    assert_eq!(pilot.turbine_step(2), TurbineStep::Loaded);
    assert!((total_mw(&sim) - 816.0).abs() < 0.03 * 816.0, "les deux autres complètent : {:.0} MW", total_mw(&sim));
}

#[test]
fn turbines_l_essai_n_envoie_rien() {
    let (mut sim, mut settings) = cold_plant_all_auto();
    for sub in Subsystem::ALL {
        settings.modes.set(sub, Mode::Manual);
    }
    settings.modes.set(Subsystem::Turbine, Mode::Trial);
    let mut pilot = Pilot::new();
    let mut sent = run(&mut sim, &mut pilot, &settings, 2.0, 0.5, |_, _| {});
    // À l'arrêt, le pilote fermerait l'admission… mais en ESSAI il ne fait que le noter.
    let journal = pilot.report().journal;
    assert!(journal.iter().any(|e| e.outcome == Outcome::DryRun && e.variable == "MSCV_0_OPENING_ORDERED" && e.value == "0"));
    sent += run(&mut sim, &mut pilot, &settings, 58.0, 0.5, |_, _| {});
    assert_eq!(sent, 0);
    assert_eq!(sim.mscv_ordered, [100.0; LOOPS]);
    assert_eq!(sim.bypass_ordered, [100.0; LOOPS]);
}

/// Comme [`run`], mais avec le jeu réglé à la vitesse `speed` (GAME_SIM_SPEED) : le pilote lit le jeu
/// toutes les `wall_dt` secondes réelles, pendant lesquelles le jeu avance de `wall_dt × speed`.
pub(super) fn run_at_speed(
    sim: &mut Sim,
    pilot: &mut Pilot,
    settings: &Settings,
    game_seconds: f64,
    wall_dt: f64,
    speed: f64,
    mut watch: impl FnMut(&Sim),
) {
    sim.speed = speed;
    let steps = (game_seconds / (wall_dt * speed)).round() as usize;
    for _ in 0..steps {
        let values = sim.values();
        pilot.set_valves(crate::control::plant::parse_valve_panel(&sim.valve_panel_json()).unwrap());
        for command in pilot.step(&values, settings, wall_dt) {
            let text = command.value.format(&settings.commands);
            sim.post(&command.variable, &text).unwrap_or_else(|e| panic!("commande refusée : {e}"));
            pilot.record(&command, text, Outcome::Sent);
        }
        sim.step(wall_dt * speed);
        watch(sim);
    }
}

/// Trajectoire (température du cœur, puissance) pendant 15 minutes de jeu, demande 800 → 950 MW.
fn trajectory(wall_dt: f64, speed: f64) -> Vec<(f64, f64)> {
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0), (300.0, 950.0)];
    let mut pilot = Pilot::new();
    let settings = all_auto();
    let mut points = Vec::new();
    run_at_speed(&mut sim, &mut pilot, &settings, 900.0, wall_dt, speed, |sim| {
        points.push((sim.core_temp, sim.grid_mw()));
    });
    points
}

#[test]
fn a_x3_le_pilote_fait_la_meme_chose_qu_a_x1() {
    // Même pas en temps de jeu (0,15 s) : à ×1 une lecture toutes les 150 ms, à ×3 toutes les 50 ms,
    // comme le fait la boucle de lecture. Le pilote compte en temps de jeu : mêmes décisions.
    // (0,15 / 3 et non 0,05 : 3 × 0,05 vaut 0,15000000000000002 en flottant ; les cycles de fission
    // du faux jeu, toutes les 0,8 s, tomberaient alors un pas plus tôt de temps en temps.)
    let x1 = trajectory(0.15, 1.0);
    let x3 = trajectory(0.15 / 3.0, 3.0);
    assert_eq!(x1.len(), x3.len());
    let worst_temp = x1.iter().zip(&x3).map(|(a, b)| (a.0 - b.0).abs()).fold(0.0, f64::max);
    let worst_mw = x1.iter().zip(&x3).map(|(a, b)| (a.1 - b.1).abs()).fold(0.0, f64::max);
    eprintln!("écart maximal entre ×1 et ×3 : {worst_temp:.4} °C, {worst_mw:.3} MW");
    assert!(worst_temp < 0.05, "cœur : {worst_temp} °C d'écart");
    assert!(worst_mw < 1.0, "puissance : {worst_mw} MW d'écart");
    let last = x3.last().unwrap();
    assert!((last.1 - 950.0).abs() < 0.05 * 950.0, "à ×3 la demande est suivie : {:.0} MW", last.1);
}

#[test]
fn en_pause_tout_est_gele() {
    let mut sim = Sim::new();
    let mut pilot = Pilot::new();
    let settings = all_auto();
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    let before = pilot.report().key;
    // Le joueur met le jeu en pause : GAME_SIM_SPEED = 0, rien ne bouge dans le jeu.
    sim.speed = 0.0;
    for cycle in 0..100 {
        let values = sim.values();
        let commands = pilot.step(&values, &settings, 0.1);
        assert!(pilot.report().game_paused, "pause vue dès la lecture n° {cycle}");
        assert!(commands.is_empty(), "rien n'est envoyé pendant la pause : {:?}", commands.iter().map(|c| &c.variable).collect::<Vec<_>>());
    }
    let paused = pilot.report().key;
    assert_eq!(paused.sim_speed, Some(0.0));
    assert_eq!(paused.temp_rate, before.temp_rate, "la vitesse de chauffe est gelée");
    // Reprise : la régulation repart sans à-coup.
    sim.speed = 1.0;
    let mut max_temp: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |sim, _| max_temp = max_temp.max(sim.core_temp));
    assert!(!pilot.report().game_paused);
    assert!(max_temp < 320.0, "pas d'emballement après la pause : {max_temp:.1} °C");
}

// --- Composants améliorés -------------------------------------------------------------------

/// Mouvements cumulés des commandes (pompe GV 1, admission turbine 1), niveau GV le plus éloigné de
/// 50 % et pire écart en MW pendant les paliers de demande, sur `seconds` s après `settle` s.
struct Upgraded {
    pump_moves: f64,
    mscv_moves: f64,
    worst_level: f64,
    worst_mw: f64,
}

fn run_upgraded(sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, seconds: f64) -> Upgraded {
    let mut m = Upgraded { pump_moves: 0.0, mscv_moves: 0.0, worst_level: 0.0, worst_mw: 0.0 };
    let start = sim.time;
    let mut last_pump = sim.sec_ordered[0];
    let mut last_mscv = sim.mscv_ordered[0];
    run(sim, pilot, settings, seconds, 0.5, |sim, t| {
        m.pump_moves += (sim.sec_ordered[0] - last_pump).abs();
        last_pump = sim.sec_ordered[0];
        m.mscv_moves += (sim.mscv_ordered[0] - last_mscv).abs();
        last_mscv = sim.mscv_ordered[0];
        if t - start > 600.0 {
            for l in sg_levels(sim) {
                m.worst_level = m.worst_level.max((l - settings.steam_gen.target_power).abs());
            }
        }
        // Dernière minute de chaque palier de la demande (changements à 600, 1500, 2400 et 3600 s).
        let phase = t % 3600.0;
        if t - start > 600.0 && [540.0..600.0, 1440.0..1500.0, 2340.0..2400.0, 3540.0..3600.0].iter().any(|r| r.contains(&phase)) {
            m.worst_mw = m.worst_mw.max((total_mw(sim) - sim.demand_mw).abs());
        }
    });
    m
}

/// Faux jeu calé 5 min avec les composants d'origine, puis amélioré.
fn plant_then_upgrade(upgrades: Upgrades, settings: &Settings) -> (Sim, Pilot) {
    let mut sim = Sim::new();
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, settings, 300.0, 0.5, |_, _| {});
    sim.upgrades = upgrades;
    (sim, pilot)
}

#[test]
fn composants_turbines_ameliorees_sans_battement() {
    // Le cumul des mouvements varie d'environ 10 % pour 0,05 °C de consigne en plus : comparaison sur la moyenne
    // de six essais presque pareils, pas sur un seul.
    let trials = [0.0, 0.1, 0.2, 0.3, 0.4, 0.5];
    let one = |shift: f64, compensated: bool| {
        let mut settings = all_auto();
        settings.rods.target_temp += shift;
        if !compensated {
            // Sans compensation : la même ouverture donne deux fois plus de MW, la régulation bat.
            settings.components.turbines.mode = crate::control::settings::Adapt::Off;
        }
        // Avec : le pilote mesure les MW par % d'admission et adoucit ses gains d'autant. (Depuis le 18/12,
        // près de la consigne, le pilote choisit lui-même le cran d'admission : ça bat moins sans
        // compensation, mais la compensation reste utile pour les grands mouvements.)
        let (mut sim, mut pilot) = plant_then_upgrade(Upgrades { turbines: [2.0; LOOPS], ..Upgrades::default() }, &settings);
        let moves = run_upgraded(&mut sim, &mut pilot, &settings, 2400.0);
        (moves, pilot.component_factors().turbines)
    };
    let results: Vec<_> = std::thread::scope(|scope| {
        let runs: Vec<_> = trials.iter().map(|&shift| scope.spawn(move || (one(shift, false).0, one(shift, true)))).collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    let (mut raw_moves, mut adapted_moves) = (0.0, 0.0);
    for (raw, (adapted, factors)) in &results {
        eprintln!(
            "turbines ×2 : facteurs {factors:.2?}, admission bougée {:.0} % (sans compensation {:.0} %), écart {:.1} MW (sans {:.1} MW)",
            adapted.mscv_moves, raw.mscv_moves, adapted.worst_mw, raw.worst_mw
        );
        for f in factors {
            assert!((1.7..2.3).contains(f), "facteur turbine mesuré : {f:.2}");
        }
        assert!(adapted.mscv_moves < 300.0, "admission bougée de {:.0} %", adapted.mscv_moves);
        assert!(adapted.worst_mw < 30.0, "écart à la demande : {:.1} MW", adapted.worst_mw);
        raw_moves += raw.mscv_moves / trials.len() as f64;
        adapted_moves += adapted.mscv_moves / trials.len() as f64;
    }
    assert!(raw_moves > adapted_moves, "admission bougée de {adapted_moves:.0} % en moyenne, {raw_moves:.0} % sans compensation");
}

#[test]
fn composants_pompes_gv_capacite_lue_tout_de_suite_puis_mesuree() {
    let mut settings = all_auto();
    // (Pompes primaires tenues à 50 % : ralenties, le cœur chaufferait moins et ferait moins de xénon.)
    settings.primary.auto = false;
    let (mut sim, mut pilot) = plant_then_upgrade(Upgrades { sec_pumps: [3.0; LOOPS], ..Upgrades::default() }, &settings);
    // Le jeu annonce la nouvelle capacité : le facteur suit dès la lecture suivante.
    run(&mut sim, &mut pilot, &settings, 2.0, 0.5, |_, _| {});
    let now = pilot.component_factors().sg_pumps;
    let report = pilot.report();
    assert!(
        report.alerts.iter().any(|a| a.level == Level::Info && a.message.contains("capacité")),
        "le changement de capacité est annoncé : {:?}",
        report.alerts
    );
    let m = run_upgraded(&mut sim, &mut pilot, &settings, 2400.0);
    let later = pilot.component_factors().sg_pumps;
    eprintln!(
        "pompes GV ×3 : facteurs {now:.2?} tout de suite, {later:.2?} après mesure ; niveau ±{:.2} %, pompe bougée {:.0} %",
        m.worst_level, m.pump_moves
    );
    for f in now.into_iter().chain(later) {
        assert!((2.6..3.4).contains(&f), "facteur pompe GV : {f:.2}");
    }
    assert!(m.worst_level < 1.5, "niveau GV à ±{:.2} %", m.worst_level);
    assert!(m.pump_moves < 300.0, "la pompe bat : {:.0} %", m.pump_moves);
    let row = pilot.report().components.rows.into_iter().find(|r| r.name.contains("GV")).expect("ligne des pompes GV");
    assert!(row.factor > 2.5, "{row:?}");
}

#[test]
fn composants_reglage_a_la_main_ignore_et_nouvelle_reference() {
    use crate::control::settings::{Adapt, Adaptation};
    let mut settings = all_auto();
    let (mut sim, mut pilot) = plant_then_upgrade(Upgrades { sec_pumps: [2.0; LOOPS], ..Upgrades::default() }, &settings);
    run(&mut sim, &mut pilot, &settings, 30.0, 0.5, |_, _| {});
    assert!((pilot.component_factors().sg_pumps[0] - 2.0).abs() < 0.3);
    // À la main : le facteur du joueur, quoi que dise la mesure.
    settings.components.sg_pumps = Adaptation { mode: Adapt::Manual, factor: 1.5 };
    run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
    assert_eq!(pilot.component_factors().sg_pumps, [1.5; LOOPS]);
    // Ignoré : réglages d'origine.
    settings.components.sg_pumps.mode = Adapt::Off;
    run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
    assert_eq!(pilot.component_factors().sg_pumps, [1.0; LOOPS]);
    // Retour à la mesure, puis « Prendre l'état actuel comme référence » : tout repart de 1.
    settings.components.sg_pumps.mode = Adapt::Measured;
    run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
    assert!(pilot.component_factors().sg_pumps[0] > 1.7);
    settings.components.recalibrate();
    run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
    for f in pilot.component_factors().sg_pumps {
        assert!((f - 1.0).abs() < 0.05, "après nouvelle référence : {f:.2}");
    }
    let book = pilot.components_book();
    assert!(book.sg_pumps[0].capacity_ref.is_some_and(|c| (c - 180.0).abs() < 1.0), "{:?}", book.sg_pumps[0]);
}

#[test]
fn composants_pompe_de_bore_amelioree_a_coups_plus_courts() {
    // 1re partie : pompe d'origine, le pilote injecte et prend sa référence (g/min → ppm).
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    at_extraction(&mut sim, 35.0);
    let mut pilot = Pilot::new();
    let mut settings = all_auto();
    settings.rods.target_temp = 303.0;
    // Pompes primaires tenues à 50 % : ralenties, elles feraient bouger ce que l'essai mesure.
    settings.primary.auto = false;
    run(&mut sim, &mut pilot, &settings, 3600.0, 1.0, |_, _| {});
    let book = pilot.components_book().clone();
    let reference = book.dosing.reference.expect("référence du dosage prise pendant l'injection");
    assert!(pilot.component_factors().dosing > 0.8 && pilot.component_factors().dosing < 1.25);

    // 2e partie : on relance le pilote (avec son fichier) sur une centrale dont la pompe de
    // dosage a été améliorée : même situation de départ, la pompe injecte deux fois plus vite.
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 800.0)];
    at_extraction(&mut sim, 35.0);
    sim.upgrades.dosing_pump = 2.0;
    let mut pilot = Pilot::with_components(book, None);
    let mut max_temp: f64 = 0.0;
    let mut min_temp: f64 = 1000.0;
    run(&mut sim, &mut pilot, &settings, 3.0 * 3600.0, 1.0, |sim, t| {
        if t > 120.0 {
            max_temp = max_temp.max(sim.core_temp);
            min_temp = min_temp.min(sim.core_temp);
        }
    });
    let f = pilot.component_factors().dosing;
    let boron = pilot.report().subsystems.into_iter().find(|r| r.subsystem == Subsystem::Boron).unwrap();
    eprintln!(
        "dosage ×2 : référence {reference:.4} ppm/g, facteur {f:.2}, bore {:.0} ppm, barres {:.1} %, cœur {min_temp:.1}-{max_temp:.1} °C ; {:?}",
        sim.boron_ppm,
        sim.extraction(),
        boron.lines
    );
    assert!((1.75..2.25).contains(&f), "facteur du dosage : {f:.2}");
    assert!(sim.extraction() > settings.boron.too_inserted && sim.extraction() < settings.boron.too_withdrawn);
    assert!(max_temp - min_temp < 6.0, "le cœur a bougé de {:.1} °C", max_temp - min_temp);
}

#[test]
fn composants_pompes_primaires_debit_garde_sur_option() {
    let mut settings = all_auto();
    settings.primary.auto = false;
    let (mut sim, mut pilot) = plant_then_upgrade(Upgrades { primary_pumps: [2.0; LOOPS], ..Upgrades::default() }, &settings);
    let normal = settings.primary.speed;
    // Par défaut on profite du débit en plus : vitesse inchangée.
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert!((sim.prim_ordered[0] - normal).abs() < 1.0, "vitesse {:.1} %", sim.prim_ordered[0]);
    assert!((pilot.component_factors().primary_pumps[0] - 2.0).abs() < 0.01);
    // Option « garder le débit d'origine » : vitesse divisée par le facteur, en rampe douce.
    settings.components.keep_primary_flow = true;
    run(&mut sim, &mut pilot, &settings, 600.0, 0.5, |_, _| {});
    eprintln!("pompes primaires ×2 : vitesse {:.1} % (normale {normal:.0} %)", sim.prim_ordered[0]);
    assert!((sim.prim_ordered[0] - normal / 2.0).abs() < 1.0, "vitesse {:.1} %", sim.prim_ordered[0]);
}

#[test]
fn composants_d_origine_facteurs_a_un() {
    let settings = all_auto();
    let mut sim = Sim::new();
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 1200.0, 0.5, |_, _| {});
    let f = pilot.component_factors();
    eprintln!("composants d'origine : {f:.3?}");
    for x in f.sg_pumps.into_iter().chain(f.turbines).chain(f.primary_pumps) {
        assert!((x - 1.0).abs() < 0.05, "facteur {x:.3} sur des composants d'origine");
    }
    let book = pilot.components_book();
    assert!(book.sg_pumps.iter().all(|l| l.reference.is_some()), "référence des pompes GV prise");
    assert!(book.turbines.iter().all(|l| l.reference.is_some()), "référence des turbines prise");
}

#[test]
#[ignore]
fn diag_demarrage_coeur_jeu() {
    let mut settings = touchy_settings();
    let mut sim = Sim::cold_touchy_core();
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    settings.rods.order(CoreOrder::Start);
    for i in 0..900 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.25, |_, _| {});
        if i % 3 == 0 {
            eprintln!(
                "t={:.0} ordre {:.2} ins {:.2} CF {:.3} T {:.1} rate {:.2} peaks {} flips {} starts {} rev {} | {}",
                sim.time, sim.rods_ordered, sim.rods_pos, sim.gc.factor, sim.core_temp, pilot.report().key.temp_rate.unwrap_or(0.0),
                sim.gc.peaks, sim.gc.flips, sim.rod_starts, sim.rod_reversals, rods_line(&pilot, "Programme")
            );
        }
    }
}

/// Mesures d'un démarrage sur le cœur comme le jeu.
#[derive(Debug, Default)]
pub(super) struct StartupStats {
    /// Cœur allumé (CORE_FACTOR > 0), en s après l'ordre de démarrage.
    pub(super) lit_at: Option<f64>,
    /// Vitesse de chauffe atteinte (80 % de la vitesse visée, sur 30 s).
    pub(super) rate_ok_at: Option<f64>,
    /// Cible atteinte (à 2 °C près).
    pub(super) at_target: Option<f64>,
    pub(super) max_rate_30s: f64,
    pub(super) max_temp: f64,
    /// Allumages/extinctions, mouvements et changements de sens des barres jusqu'à la cible.
    pub(super) flips_heatup: u32,
    pub(super) starts_heatup: u32,
    pub(super) reversals_heatup: u32,
    /// Mouvements des barres, changements de sens, allumages/extinctions, pics de puissance.
    pub(super) starts: u32,
    pub(super) reversals: u32,
    pub(super) flips: u32,
    pub(super) peaks: u32,
    pub(super) end_temp: f64,
}

/// Démarrage sur ordre, `seconds` après l'ordre. `pilot` : pilote à utiliser (modèle déjà appris…).
pub(super) fn startup_with(pilot: &mut Pilot, settings: &mut Settings, sim: &mut Sim, seconds: f64) -> StartupStats {
    run(sim, pilot, settings, 60.0, 0.5, |_, _| {});
    let (s0, r0, f0, p0) = (sim.rod_starts, sim.rod_reversals, sim.gc.flips, sim.gc.peaks);
    settings.rods.order(CoreOrder::Start);
    let mut st = StartupStats::default();
    let mut window: std::collections::VecDeque<(f64, f64)> = Default::default();
    let target = settings.rods.target_temp;
    let t_start = sim.time;
    run(sim, pilot, settings, seconds, 0.25, |sim, t| {
        if st.lit_at.is_none() && sim.gc.factor > 0.0 {
            st.lit_at = Some(t - t_start);
        }
        window.push_back((t, sim.core_temp));
        while window.front().is_some_and(|(t0, _)| t - t0 > 30.0) {
            window.pop_front();
        }
        if let Some((t0, x0)) = window.front()
            && t - t0 > 29.0
        {
            let r = (sim.core_temp - x0) / (t - t0);
            if st.at_target.is_none() {
                st.max_rate_30s = st.max_rate_30s.max(r);
            }
            if st.rate_ok_at.is_none() && st.lit_at.is_some() && r >= 0.8 * settings.startup().heatup_rate {
                st.rate_ok_at = Some(t - t_start);
            }
        }
        if st.at_target.is_none() && sim.core_temp >= target - 2.0 {
            st.at_target = Some(t - t_start);
            st.flips_heatup = sim.gc.flips - f0;
            st.starts_heatup = sim.rod_starts - s0;
            st.reversals_heatup = sim.rod_reversals - r0;
        }
        st.max_temp = st.max_temp.max(sim.core_temp);
    });
    st.starts = sim.rod_starts - s0;
    st.reversals = sim.rod_reversals - r0;
    st.flips = sim.gc.flips - f0;
    st.peaks = sim.gc.peaks - p0;
    st.end_temp = sim.core_temp;
    st
}

/// Le yo-yo du 2026-12-17 (journal de l'auteur : barres entre 91 et 98 % d'insertion, cœur
/// « un coup réactif un coup pas ») : même cœur, à 700 et à 2000 ppm. Le cœur s'allume vite et
/// une seule fois, chauffe à la vitesse visée sans pic de puissance, les barres restent calmes,
/// et le modèle du cœur a appris la position d'allumage et la sensibilité des barres.
#[test]
fn demarrage_sans_yoyo_ni_pic_de_puissance() {
    for ppm in [700.0, 2000.0] {
        let mut settings = touchy_settings();
        settings.boron.shutdown_ppm = ppm;
        let mut sim = Sim::cold_touchy_core();
        sim.boron_ppm = ppm;
        let mut pilot = Pilot::new();
        let st = startup_with(&mut pilot, &mut settings, &mut sim, 2400.0);
        let model = pilot.core_model();
        eprintln!(
            "{ppm} ppm : {st:?} ; modèle : allumage à {:.2} % de sortie, {:.3} par % sans chimie, {} allumage(s) noté(s)",
            model.onset_extraction,
            model.slope_unit,
            model.starts.len()
        );
        let target = settings.rods.target_temp;
        assert!(st.lit_at.is_some_and(|t| t < 60.0), "{ppm} ppm : cœur allumé à {:?} s", st.lit_at);
        assert!(st.rate_ok_at.is_some_and(|t| t < 120.0), "{ppm} ppm : vitesse de chauffe à {:?} s", st.rate_ok_at);
        assert!(st.max_rate_30s < 1.5 * settings.rods.heatup_rate, "{ppm} ppm : chauffe à {:.2} °C/s", st.max_rate_30s);
        assert_eq!(st.peaks, 0, "{ppm} ppm : pics de puissance");
        assert_eq!(st.flips_heatup, 1, "{ppm} ppm : cœur allumé/éteint pendant la montée");
        // Ensuite, cœur chaud sans turbines : gardé allumé au minimum, éteint s'il dépasse sa cible
        // de 4 °C, rallumé une fois refroidi (un cycle lent, pas un yo-yo).
        assert!(st.flips <= 3, "{ppm} ppm : cœur allumé/éteint {} fois", st.flips);
        // Montée (~23 min) : un mouvement toutes les 40 s environ.
        assert!(st.starts_heatup <= 45, "{ppm} ppm : {} mouvements des barres pendant la montée", st.starts_heatup);
        assert!(st.reversals_heatup <= 20, "{ppm} ppm : {} changements de sens pendant la montée", st.reversals_heatup);
        assert!(st.starts <= 100, "{ppm} ppm : {} mouvements des barres", st.starts);
        assert!(st.reversals <= 25, "{ppm} ppm : {} changements de sens des barres", st.reversals);
        assert!(st.at_target.is_some(), "{ppm} ppm : cible pas atteinte ({:.1} °C)", st.end_temp);
        assert!(st.max_temp < target + 5.0, "{ppm} ppm : {:.1} °C", st.max_temp);
        assert!(!sim.scram);
        assert!((sim.boron_ppm - ppm).abs() < 5.0, "{ppm} ppm : bore touché ({:.0} ppm), borication d'urgence ?", sim.boron_ppm);
        let truth = 100.0 - sim.gc.onset;
        assert!((model.onset_extraction - truth).abs() < 0.15, "{ppm} ppm : allumage appris {:.2} % pour {truth:.2} %", model.onset_extraction);
        assert!((model.slope_unit / sim.gc.slope_unit - 1.0).abs() < 0.1, "{ppm} ppm : pente apprise {:.3}", model.slope_unit);
        assert!(!model.starts.is_empty(), "{ppm} ppm : allumage noté dans l'historique");
        assert!((model.starts[0].ppm - ppm).abs() < 20.0);
    }
}

/// Profils de démarrage (carte du cœur), même cœur que le yo-yo du 2026-12-17, à 700 et 2000 ppm.
/// Moyen et Rapide chauffent 2 et 3 fois plus vite que Lent, sans pic de puissance (pas de surplus
/// de xénon), sans dépasser la cible, sans alerte ni sécurité, sans toucher au bore ; Lent reste le
/// démarrage d'avant les profils.
#[test]
fn profils_de_demarrage_lent_moyen_rapide() {
    use crate::control::settings::StartupProfile;
    for ppm in [700.0, 2000.0] {
        let mut durations = Vec::new();
        for profile in StartupProfile::ALL {
            let mut settings = touchy_settings();
            settings.boron.shutdown_ppm = ppm;
            settings.rods.startup_profile = profile;
            let rate = settings.startup().heatup_rate;
            let mut sim = Sim::cold_touchy_core();
            sim.boron_ppm = ppm;
            let mut pilot = Pilot::new();
            let mut alerts: Vec<String> = Vec::new();
            let st = startup_with(&mut pilot, &mut settings, &mut sim, 2400.0);
            for a in pilot.report().alerts {
                if a.level >= Level::Warning && matches!(a.subsystem, Subsystem::Rods | Subsystem::Boron | Subsystem::Safety) {
                    alerts.push(a.message.to_string());
                }
            }
            eprintln!("{ppm} ppm, profil {} ({rate:.2} °C/s) : {st:?}", profile.label());
            let target = settings.rods.target_temp;
            let name = format!("{ppm} ppm, profil {}", profile.label());
            assert!(st.lit_at.is_some_and(|t| t < 60.0), "{name} : cœur allumé à {:?} s", st.lit_at);
            assert!(st.rate_ok_at.is_some(), "{name} : vitesse de chauffe jamais atteinte");
            assert!(st.max_rate_30s < 1.5 * rate, "{name} : chauffe à {:.2} °C/s pour {rate:.2}", st.max_rate_30s);
            assert!(st.max_rate_30s < 0.5 * settings.safety.temp_rate_act, "{name} : chauffe à {:.2} °C/s", st.max_rate_30s);
            assert_eq!(st.peaks, 0, "{name} : pics de puissance");
            assert_eq!(st.flips_heatup, 1, "{name} : cœur allumé/éteint pendant la montée");
            assert!(st.max_temp < target + 5.0, "{name} : {:.1} °C", st.max_temp);
            assert!(st.reversals_heatup <= 20, "{name} : {} changements de sens pendant la montée", st.reversals_heatup);
            assert!(!sim.scram, "{name} : SCRAM");
            assert!((sim.boron_ppm - ppm).abs() < 5.0, "{name} : bore touché ({:.0} ppm)", sim.boron_ppm);
            assert!(alerts.is_empty(), "{name} : alertes {alerts:?}");
            durations.push(st.at_target.unwrap_or_else(|| panic!("{name} : cible pas atteinte ({:.1} °C)", st.end_temp)));
        }
        let (slow, medium, fast) = (durations[0], durations[1], durations[2]);
        eprintln!("{ppm} ppm : cible atteinte en {slow:.0} s (Lent), {medium:.0} s (Moyen), {fast:.0} s (Rapide)");
        assert!(medium < 0.65 * slow, "{ppm} ppm : Moyen en {medium:.0} s pour {slow:.0} s en Lent");
        assert!(fast < 0.75 * medium, "{ppm} ppm : Rapide en {fast:.0} s pour {medium:.0} s en Moyen");
    }
}

/// Au démarrage suivant, le modèle appris (gardé dans data/modele_coeur.json) sert : la sortie
/// rapide va plus près de l'allumage, le cœur s'allume plus tôt.
#[test]
fn le_demarrage_suivant_profite_du_modele_appris() {
    // Cœur un peu différent des valeurs par défaut : allumage à 95,9 % d'insertion.
    let cold = || {
        let mut sim = Sim::cold_touchy_core();
        sim.gc.onset = 95.9;
        sim
    };
    let mut settings = touchy_settings();
    let mut sim = cold();
    let mut pilot = Pilot::new();
    let first = startup_with(&mut pilot, &mut settings, &mut sim, 600.0);
    let model = pilot.core_model().clone();
    let mut settings = touchy_settings();
    let mut sim = cold();
    let mut pilot = Pilot::new().with_core_model(model.clone(), None);
    let second = startup_with(&mut pilot, &mut settings, &mut sim, 600.0);
    eprintln!("1er démarrage : allumé à {:?} s ; 2e : {:?} s ; modèle {:.2} %", first.lit_at, second.lit_at, model.onset_extraction);
    assert!((model.onset_extraction - 4.1).abs() < 0.15, "allumage appris : {:.2} %", model.onset_extraction);
    let (a, b) = (first.lit_at.unwrap(), second.lit_at.unwrap());
    assert!(b < a - 10.0, "2e allumage à {b:.0} s contre {a:.0} s");
    assert_eq!(second.peaks, 0);
    assert!(second.flips <= 1);
    let card = rods_line(&pilot, "Le cœur s'allume à");
    assert!(!card.is_empty(), "le modèle est affiché sur la carte du cœur");
}

/// Sans CORE_FACTOR (ancienne version du jeu, variable absente) : approche par paliers comme avant,
/// le démarrage se fait quand même, sans emballement.
#[test]
fn sans_core_factor_le_demarrage_se_fait_par_paliers() {
    let mut settings = touchy_settings();
    let mut sim = Sim::cold_touchy_core();
    let mut pilot = Pilot::new();
    let mut max_temp: f64 = 0.0;
    let mut programmes = Vec::new();
    let step = |sim: &mut Sim, pilot: &mut Pilot, settings: &Settings| {
        let mut values = sim.values();
        values.remove("CORE_FACTOR");
        pilot.set_valves(crate::control::plant::parse_valve_panel(&sim.valve_panel_json()).unwrap());
        for command in pilot.step(&values, settings, 0.5) {
            let text = command.value.format(&settings.commands);
            sim.post(&command.variable, &text).unwrap();
            pilot.record(&command, text, Outcome::Sent);
        }
        sim.step(0.5);
    };
    for _ in 0..120 {
        step(&mut sim, &mut pilot, &settings);
    }
    settings.rods.order(CoreOrder::Start);
    for i in 0..(2 * 2400) {
        step(&mut sim, &mut pilot, &settings);
        max_temp = max_temp.max(sim.core_temp);
        if i % 20 == 0 {
            let p = rods_line(&pilot, "Programme");
            if programmes.last() != Some(&p) {
                programmes.push(p);
            }
        }
    }
    eprintln!("sans CORE_FACTOR : {programmes:?}, cœur {:.1} °C (max {max_temp:.1}), barres {:.2} % d'insertion", sim.core_temp, sim.rods_pos);
    assert!(programmes.iter().any(|p| p.contains("montée en température")), "{programmes:?}");
    assert!(sim.core_temp > 100.0, "le cœur chauffe : {:.1} °C", sim.core_temp);
    assert!(max_temp < settings.safety.alarm_temp, "pic à {max_temp:.1} °C");
    assert!(!sim.scram);
}

#[test]
fn demarrage_complet_a_froid_avec_un_seul_circuit() {
    use crate::control::TurbineStep;
    // Début de partie : un seul circuit. Le joueur allume les pompes primaire et secondaire du
    // circuit 1 et demande le démarrage, tout en AUTO. Le pilote suit l'ordre du jeu : GV 1 rempli
    // (60 %) et eau de refroidissement du condenseur avant la criticité ; puis vapeur dans le GV →
    // rétention remplie à 45 % par la SMSI → pompe à vide → vide (0,1 bar) → turbine 1.
    let mut sim = Sim::cold_unprepared();
    sim.demand_profile = vec![(0.0, 300.0)];
    sim.auto_couple = true; // le « joueur » couple l'alternateur à la synchro
    let prim_ordered0 = sim.prim_ordered;
    let mut settings = all_auto();
    let cs = settings.condenser.clone();
    let mut pilot = Pilot::new();
    sim.player_starts_loop(0);
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    settings.rods.order(CoreOrder::Start);
    let (mut t_withdraw, mut t_pump, mut t_vacuum, mut t_power, mut t_roll) = (None, None, None, None, None);
    let mut withdrawn_too_early = None;
    let mut retention_at_pump = None;
    let mut min_retention_pump_on: f64 = 100.0;
    let mut other_turbines = false;
    let mut critical = Vec::new();
    for _ in 0..(3 * 3600) {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let retention = sim.retention / RETENTION_CAPACITY * 100.0;
        if sim.rods_ordered < 100.0 && t_withdraw.is_none() {
            t_withdraw = Some(sim.time);
            let sg1 = sg_levels(&sim)[0];
            if sg1 < settings.steam_gen.ready_level - 0.5 || !sim.circ_switch {
                withdrawn_too_early = Some((sg1, sim.circ_switch));
            }
        }
        if sim.vacuum_pump {
            if t_pump.is_none() {
                t_pump = Some(sim.time);
                retention_at_pump = Some(retention);
            }
            min_retention_pump_on = min_retention_pump_on.min(retention);
        }
        if t_vacuum.is_none() && cond_pressure(&sim) <= cs.vacuum_ready_pressure + 1e-3 {
            t_vacuum = Some(sim.time);
        }
        let report = pilot.report();
        if report.key.phase.phase == Phase::Power && t_power.is_none() {
            t_power = Some(sim.time);
        }
        if t_roll.is_none() && pilot.turbine_step(0) == TurbineStep::Rolling {
            t_roll = Some(sim.time);
        }
        // Turbines 2 et 3 : laissées au joueur (circuit pas en service), jamais admises.
        other_turbines |= (1..LOOPS).any(|i| {
            !matches!(pilot.turbine_step(i), TurbineStep::Stopped | TurbineStep::Player) || sim.rpm[i] > 1.0 || sim.mscv_ordered[i] > 0.0
        });
        critical.extend(
            report
                .alerts
                .iter()
                .filter(|a| a.level == Level::Critical && matches!(a.subsystem, Subsystem::SteamGen | Subsystem::Condenser))
                .map(|a| a.message.to_string()),
        );
    }
    let report = pilot.report();
    eprintln!(
        "retrait des barres à {t_withdraw:?} s, pompe à vide à {t_pump:?} s (rétention {retention_at_pump:?} %), vide à {t_vacuum:?} s, \
         puissance à {t_power:?} s, turbine 1 lancée à {t_roll:?} s ; rétention min pompe en marche {min_retention_pump_on:.1} %, \
         GV {:?} %, {:.0} MW, cœur {:.1} °C · {}",
        sg_levels(&sim).map(|l| l.round()),
        total_mw(&sim),
        sim.core_temp,
        cond_line(&pilot, "Ordre pompe à vide")
    );
    let t_withdraw = t_withdraw.expect("les barres sortent");
    assert_eq!(withdrawn_too_early, None, "barres sorties avant le GV 1 à 60 % et la circulation du condenseur");
    let t_pump = t_pump.expect("la pompe à vide démarre");
    assert!(t_pump > t_withdraw, "pas de pompe à vide avant la vapeur");
    assert!(retention_at_pump.unwrap() >= cs.retention_start - 0.5, "pompe à vide démarrée à {retention_at_pump:?} % de rétention");
    assert!(min_retention_pump_on > 25.0, "rétention descendue à {min_retention_pump_on:.1} % pompe en marche (alarme du jeu)");
    let t_vacuum = t_vacuum.expect("le vide se fait");
    let t_roll = t_roll.expect("la turbine 1 se lance");
    assert!(t_roll >= t_vacuum, "turbine lancée avant le vide");
    assert!(t_power.is_some(), "en puissance");
    assert!(!other_turbines, "turbines 2 et 3 jamais lancées");
    // Circuits 2 et 3 jamais commandés.
    assert_eq!(&sim.sec_ordered[1..], &[0.0, 0.0]);
    assert_eq!(&sim.prim_ordered[1..], &prim_ordered0[1..], "consigne des pompes primaires 2 et 3 inchangée");
    assert!(!report.journal.iter().any(|e| ["_PUMP_1", "_PUMP_2"].iter().any(|p| e.variable.contains(p))), "commande envoyée au circuit 2 ou 3");
    assert!((sg_levels(&sim)[0] - settings.steam_gen.target_power).abs() < 5.0, "GV 1 à {:.1} %", sg_levels(&sim)[0]);
    assert!(critical.is_empty(), "{critical:?}");
}

// --- Transformateur & bancs de résistances.

fn grid_auto() -> Settings {
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::Grid, Mode::Auto);
    settings
}

fn grid_report(pilot: &Pilot) -> crate::control::SubsystemReport {
    pilot.report().subsystems.iter().find(|r| r.subsystem == Subsystem::Grid).unwrap().clone()
}

fn grid_line(pilot: &Pilot, label: &str) -> String {
    grid_report(pilot).lines.iter().find(|(l, _)| l == label).map(|(_, v)| v.to_string()).unwrap_or_default()
}

fn grid_alerts(pilot: &Pilot, level: Level) -> Vec<String> {
    pilot
        .report()
        .alerts
        .iter()
        .filter(|a| a.subsystem == Subsystem::Grid && a.level == level)
        .map(|a| a.message.to_string())
        .collect()
}

/// Bancs reconstruits pendant que leur interrupteur était déjà sur marche : le jeu les laisse
/// débranchés (situation 3), comme chez l'auteur le 18/12 (capacité 0 MW, interrupteurs sur marche).
fn sim_with_stuck_banks(stuck: &[usize]) -> Sim {
    let mut sim = Sim::new();
    let banks = sim.banks.as_mut().unwrap();
    for &i in stuck {
        banks.linked[i] = false;
    }
    sim
}

#[test]
fn transfo_auto_rearme_les_bancs_restes_debranches() {
    let mut sim = sim_with_stuck_banks(&[0, 2]);
    let mut pilot = Pilot::new();
    let settings = grid_auto();
    run(&mut sim, &mut pilot, &settings, 5.0, 0.5, |_, _| {});
    let line = grid_line(&pilot, "Capacité actuelle");
    assert!(line.starts_with("500 MW branchés (2 sur 4)"), "{line}");
    let line = grid_line(&pilot, "Capacité max");
    assert_eq!(line, "1000 MW (somme des 4 bancs posés, lue dans le jeu)");
    assert_eq!(sim.banks.as_ref().unwrap().toggles, 0, "pas de réarmement avant le délai");
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    let banks = sim.banks.as_ref().unwrap();
    assert!((0..BANKS).all(|i| banks.connected(i)), "{banks:?}");
    assert_eq!(banks.switch, [true; BANKS]);
    assert_eq!(banks.toggles, 4, "une coupure et une remise par banc débranché");
    let line = grid_line(&pilot, "Capacité actuelle");
    assert!(line.starts_with("1000 MW branchés (4 sur 4)"), "{line}");
    assert!(grid_line(&pilot, "Banc 1").starts_with("branché ≈ 250 MW"), "{}", grid_line(&pilot, "Banc 1"));
    assert_eq!(grid_line(&pilot, "Capacité max"), "1000 MW (somme des 4 bancs posés, lue dans le jeu)");
    assert!(grid_alerts(&pilot, Level::Warning).is_empty(), "{:?}", grid_alerts(&pilot, Level::Warning));
    assert!(grid_alerts(&pilot, Level::Info).is_empty(), "{:?}", grid_alerts(&pilot, Level::Info));
    let key = pilot.report().key.grid;
    assert_eq!(key.available_mw, Some(1000.0));
    assert_eq!(key.nominal_mw, Some(1000.0));
    assert_eq!((key.banks_built, key.banks_connected), (4, 4));
    assert_eq!(grid_report(&pilot).state, LoopState::Active);
}

/// Comme `run`, mais le tableau des vannes (avec l'état des bancs, RESISTOR_BANKS_JSON) n'est relu
/// que tous les `every` cycles, comme par le thread « vannes » du vrai pilote : l'état des bancs
/// est en retard sur le lot de variables (interrupteurs, capacité). `watch` voit chaque cycle.
fn run_with_slow_panel(
    sim: &mut Sim,
    pilot: &mut Pilot,
    settings: &Settings,
    seconds: f64,
    dt: f64,
    every: usize,
    mut watch: impl FnMut(&Sim, &Pilot),
) {
    let steps = (seconds / dt).round() as usize;
    for k in 0..steps {
        let values = sim.values();
        if k % every.max(1) == 0 {
            pilot.set_valves(sim.panel());
        }
        for command in pilot.step(&values, settings, dt) {
            let text = command.value.format(&settings.commands);
            if command.trial {
                pilot.record(&command, text, Outcome::DryRun);
                continue;
            }
            sim.post(&command.variable, &text).unwrap_or_else(|e| panic!("commande refusée : {e}"));
            pilot.record(&command, text, Outcome::Sent);
        }
        sim.step(dt);
        watch(sim, pilot);
    }
}

#[test]
fn transfo_rearmement_reussi_jamais_annonce_sans_effet_si_l_etat_des_bancs_tarde() {
    // Chez l'auteur le 18/12 : réarmement réussi (1000 MW tout de suite), mais l'état des bancs, relu
    // à part, disait encore « débranché » : la carte affichait « 1000 MW branchés (0 sur 4) »
    // et « réarmé 1 fois sans effet ». Relu toutes les secondes (2 cycles) puis toutes les 5 s (10).
    for every in [2, 10] {
        let mut sim = sim_with_stuck_banks(&[0, 1, 2, 3]);
        let mut pilot = Pilot::new();
        let mut seen_rereading = false;
        run_with_slow_panel(&mut sim, &mut pilot, &grid_auto(), 90.0, 0.5, every, |_, pilot| {
            let capacity = grid_line(pilot, "Capacité actuelle");
            seen_rereading |= capacity.contains("en cours de relecture");
            // Capacité lue par le pilote (lot de variables) : « 1000 MW branchés (…) ».
            let read_mw: f64 = capacity.split(" MW").next().and_then(|n| n.parse().ok()).unwrap_or(0.0);
            if read_mw > 0.0 {
                assert!(!capacity.contains("(0 banc"), "relu tous les {every} cycles : {capacity}");
            }
            for i in 1..=BANKS {
                let line = grid_line(pilot, &format!("Banc {i}"));
                assert!(!line.contains("sans effet"), "relu tous les {every} cycles, banc {i} : {line}");
            }
            let warnings = grid_alerts(pilot, Level::Warning);
            assert!(warnings.is_empty(), "relu tous les {every} cycles : {warnings:?}");
        });
        assert!(seen_rereading, "relu tous les {every} cycles : la carte annonce la relecture");
        let banks = sim.banks.as_ref().unwrap();
        assert!((0..BANKS).all(|i| banks.connected(i)), "{banks:?}");
        assert_eq!(banks.toggles, 8, "un seul réarmement par banc (coupure + remise)");
        let line = grid_line(&pilot, "Capacité actuelle");
        assert!(line.starts_with("1000 MW branchés (4 sur 4)"), "relu tous les {every} cycles : {line}");
        assert!(grid_line(&pilot, "Banc 1").starts_with("branché ≈ 250 MW"), "{}", grid_line(&pilot, "Banc 1"));
    }
}

#[test]
fn transfo_banc_bloque_annonce_sans_effet_meme_si_l_etat_des_bancs_tarde() {
    let mut sim = Sim::new();
    {
        let banks = sim.banks.as_mut().unwrap();
        banks.linked[2] = false;
        banks.blocked[2] = true;
    }
    let mut pilot = Pilot::new();
    run_with_slow_panel(&mut sim, &mut pilot, &grid_auto(), 200.0, 0.5, 10, |_, _| {});
    assert_eq!(sim.banks.as_ref().unwrap().toggles, 4, "deux réarmements puis abandon");
    let warnings = grid_alerts(&pilot, Level::Warning);
    assert!(warnings.iter().any(|a| a.contains("Banc de résistances 3 toujours débranché (réarmé 2 fois")), "{warnings:?}");
    assert!(grid_line(&pilot, "Banc 3").contains("réarmé 2 fois sans effet"), "{}", grid_line(&pilot, "Banc 3"));
}

#[test]
fn transfo_sur_off_ne_rearme_pas_mais_previent() {
    let mut sim = sim_with_stuck_banks(&[1]);
    let mut pilot = Pilot::new();
    let sent = run(&mut sim, &mut pilot, &Settings::default(), 30.0, 0.5, |_, _| {});
    assert_eq!(sent, 0);
    assert_eq!(sim.banks.as_ref().unwrap().toggles, 0);
    let info = grid_alerts(&pilot, Level::Info);
    assert!(info.iter().any(|a| a.contains("Banc de résistances 2 débranché") && a.contains("AUTO")), "{info:?}");
    assert!(grid_line(&pilot, "Banc 2").starts_with("débranché"), "{}", grid_line(&pilot, "Banc 2"));
    assert_eq!(grid_report(&pilot).state, LoopState::Manual);
}

#[test]
fn transfo_en_essai_rien_n_est_envoye() {
    let mut sim = sim_with_stuck_banks(&[1]);
    let mut settings = Settings::default();
    settings.modes.set(Subsystem::Grid, Mode::Trial);
    let mut pilot = Pilot::new();
    let sent = run(&mut sim, &mut pilot, &settings, 180.0, 0.5, |_, _| {});
    assert_eq!(sent, 0);
    assert_eq!(sim.banks.as_ref().unwrap().toggles, 0);
    let report = pilot.report();
    assert!(
        report.journal.iter().any(|e| e.variable == "RESISTOR_BANK_02_SWITCH" && e.outcome == Outcome::DryRun),
        "le réarmement est noté dans le journal"
    );
    assert!(grid_alerts(&pilot, Level::Warning).is_empty(), "{:?}", grid_alerts(&pilot, Level::Warning));
    let info = grid_alerts(&pilot, Level::Info);
    assert!(info.iter().any(|a| a.contains("Banc de résistances 2") && a.contains("ESSAI")), "{info:?}");
    assert!(!grid_line(&pilot, "Banc 2").contains("sans effet"), "{}", grid_line(&pilot, "Banc 2"));
}

#[test]
fn transfo_auto_remet_l_interrupteur_principal() {
    let mut sim = Sim::new();
    sim.banks.as_mut().unwrap().main = false;
    let mut pilot = Pilot::new();
    // Sur OFF : alerte, les turbines tournent et rien n'absorbe leur surplus.
    run(&mut sim, &mut pilot, &Settings::default(), 5.0, 0.5, |_, _| {});
    let warnings = grid_alerts(&pilot, Level::Warning);
    assert!(warnings.iter().any(|a| a.contains("Interrupteur principal")), "{warnings:?}");
    assert!(grid_line(&pilot, "Interrupteur principal").starts_with("COUPÉ"));
    run(&mut sim, &mut pilot, &grid_auto(), 10.0, 0.5, |_, _| {});
    let banks = sim.banks.as_ref().unwrap();
    assert!(banks.main);
    assert_eq!(banks.capacity(), 1000.0);
    assert_eq!(banks.toggles, 0, "les bancs n'avaient pas besoin d'être réarmés");
    assert!(grid_alerts(&pilot, Level::Warning).is_empty(), "{:?}", grid_alerts(&pilot, Level::Warning));
}

#[test]
fn transfo_banc_detruit_laisse_et_banc_bloque_abandonne() {
    let mut sim = Sim::new();
    {
        let banks = sim.banks.as_mut().unwrap();
        // Banc 1 détruit, interrupteur coupé par le joueur : à reconstruire, le pilote n'y touche pas.
        banks.destroyed[0] = true;
        banks.switch[0] = false;
        banks.linked[0] = false;
        // Banc 4 en maintenance : le réarmer ne sert à rien.
        banks.blocked[3] = true;
    }
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &grid_auto(), 150.0, 0.5, |_, _| {});
    let banks = sim.banks.as_ref().unwrap();
    assert!(!banks.switch[0], "interrupteur du banc détruit remis");
    assert!(banks.switch[3]);
    assert_eq!(banks.toggles, 4, "banc 4 : deux réarmements (coupure + remise) puis abandon");
    let warnings = grid_alerts(&pilot, Level::Warning);
    assert!(warnings.iter().any(|a| a.contains("Banc de résistances 4 toujours débranché (réarmé 2 fois")), "{warnings:?}");
    let info = grid_alerts(&pilot, Level::Info);
    assert!(info.iter().any(|a| a.contains("Banc de résistances 1 détruit")), "{info:?}");
    assert!(grid_line(&pilot, "Banc 1").starts_with("détruit"), "{}", grid_line(&pilot, "Banc 1"));
    assert!(grid_line(&pilot, "Banc 4").contains("réarmé 2 fois sans effet"), "{}", grid_line(&pilot, "Banc 4"));
    // Plus aucune manœuvre ensuite.
    run(&mut sim, &mut pilot, &grid_auto(), 120.0, 0.5, |_, _| {});
    assert_eq!(sim.banks.as_ref().unwrap().toggles, 4);
}

#[test]
fn transfo_quitter_l_auto_pendant_un_rearmement_remet_le_banc() {
    let mut sim = sim_with_stuck_banks(&[1]);
    let mut pilot = Pilot::new();
    let settings = grid_auto();
    let mut cut = false;
    for _ in 0..60 {
        run(&mut sim, &mut pilot, &settings, 0.5, 0.5, |_, _| {});
        if !sim.banks.as_ref().unwrap().switch[1] {
            cut = true;
            break;
        }
    }
    assert!(cut, "le pilote coupe le banc 2 pour le réarmer");
    // Le joueur repasse sur OFF juste après la coupure.
    run(&mut sim, &mut pilot, &Settings::default(), 5.0, 0.5, |_, _| {});
    let banks = sim.banks.as_ref().unwrap();
    assert!(banks.switch[1], "interrupteur du banc 2 remis en marche");
    assert!(banks.connected(1));
    run(&mut sim, &mut pilot, &Settings::default(), 60.0, 0.5, |_, _| {});
    assert_eq!(sim.banks.as_ref().unwrap().toggles, 2);
}

#[test]
fn transfo_alerte_si_les_bancs_sont_trop_charges() {
    let mut sim = Sim::new();
    sim.banks.as_mut().unwrap().capacity_mw = [10.0; BANKS];
    // ≈ 100 MW au-delà de la demande pour 40 MW de capacité.
    sim.demand_profile = vec![(0.0, 700.0)];
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &Settings::default(), 10.0, 0.5, |_, _| {});
    assert!(grid_alerts(&pilot, Level::Warning).is_empty(), "pas d'alerte avant 20 s");
    run(&mut sim, &mut pilot, &Settings::default(), 30.0, 0.5, |_, _| {});
    let warnings = grid_alerts(&pilot, Level::Warning);
    assert!(warnings.iter().any(|a| a.contains("chargés à 100 %")), "{warnings:?}");
    let line = grid_line(&pilot, "Absorbé maintenant");
    assert!(line.starts_with("40.0 MW (100 %"), "{line}");
}

#[test]
fn transfo_estime_la_charge_des_transformateurs() {
    // Demande au-dessus de la production : tout part vers le réseau.
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 2000.0)];
    sim.transformers = SimTransformers::new([Some(500.0), None, None]);
    let settings = Settings::default();
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 10.0, 0.5, |_, _| {});
    let key = pilot.report().key.grid;
    let mw = sim.grid_mw();
    assert!((key.to_grid_mw.unwrap() - mw).abs() < 5.0, "{key:?} pour {mw:.0} MW");
    assert!((key.transformer_load_pct.unwrap() - mw / 5.0).abs() < 2.0, "{key:?}");
    assert!(grid_alerts(&pilot, Level::Warning).is_empty(), "pas d'alerte avant 30 s");
    run(&mut sim, &mut pilot, &settings, 40.0, 0.5, |_, _| {});
    let warnings = grid_alerts(&pilot, Level::Warning);
    assert!(warnings.iter().any(|a| a.contains("Transformateurs chargés")), "{warnings:?}");

    // Demande en dessous : le surplus part dans les bancs, les transformateurs ne voient que la demande.
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 700.0)];
    let settings = Settings::default();
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    let key = pilot.report().key.grid;
    assert!((key.to_grid_mw.unwrap() - 700.0).abs() < 5.0, "{key:?}");
    assert_eq!(key.transformer_capacity_mw, Some(1050.0));
    assert!(grid_alerts(&pilot, Level::Warning).is_empty(), "{:?}", grid_alerts(&pilot, Level::Warning));
    let line = grid_line(&pilot, "Transformateurs");
    assert!(line.contains("vers le réseau") && line.contains("des 1050 MW"), "{line}");
    assert!(grid_line(&pilot, "Transformateur 3").starts_with("350 MW"), "{}", grid_line(&pilot, "Transformateur 3"));
}

/// Boucle 1 réglée comme le jeu (journal du 18/12 à 12h13) : le contournement et la vanne d'admission
/// débitent autant l'un que l'autre, et la sortie du GV est plafonnée à 100 % de vanne vers 73 bar
/// (contournement servi en premier) ; ≈ 6 MW par % d'admission. La turbine 1 est lancée par le
/// pilote, puis couplée par le « joueur » à `demand` MW demandés.
fn game_like_coupled(demand: f64, cap: f64) -> (Sim, Settings, Pilot) {
    use crate::control::TurbineStep;
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, demand)];
    sim.turbines_stopped();
    sim.bypass_ordered = [60.0; LOOPS];
    sim.bypass = [60.0; LOOPS];
    sim.bypass_rate = 1.25;
    sim.sg_outlet_max[0] = cap;
    sim.bypass_k[0] = cap / 73.0;
    sim.mscv_k[0] = cap / 73.0;
    let settings = all_auto();
    let mut pilot = Pilot::new();
    for _ in 0..1800 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        if pilot.turbine_step(0) == TurbineStep::Synchronizing && (sim.rpm[0] - SYNC_RPM).abs() <= 5.0 {
            break;
        }
    }
    assert_eq!(pilot.turbine_step(0), TurbineStep::Synchronizing, "turbine 1 à la synchro");
    sim.close_breaker(0);
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    assert_eq!(pilot.turbine_step(0), TurbineStep::Loaded);
    (sim, settings, pilot)
}

#[test]
fn turbine_couplee_au_cran_juste_au_dessus_de_la_demande() {
    // Partie de l'auteur (18/12, 12h13) : une turbine couplée, vanne d'admission au % près (≈ 6,4 MW
    // par cran), 20 MW demandés : le pilote tenait 3 % = 19,2 MW, sous la demande, parce que la
    // production restait à moins d'un tiers de cran de la visée (20,7 MW). Le pilote choisit
    // maintenant le cran le plus juste au-dessus de la demande (plus la consommation de la centrale),
    // et n'en change plus tant que la demande ne bouge pas.
    let (mut sim, settings, mut pilot) = game_like_coupled(20.0, 1200.0);
    let consumption = sim.consumption_kw / 1000.0;
    for demand in [20.0, 25.0, 18.0, 30.0, 20.0] {
        sim.demand_profile = vec![(0.0, demand)];
        let floor = demand + consumption;
        let mut late = (f64::INFINITY, f64::NEG_INFINITY);
        let mut notches = Vec::new();
        for k in 0..300 {
            run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
            if k >= 60 {
                let mw = sim.gen_kw[0] / 1000.0;
                late = (late.0.min(mw), late.1.max(mw));
                let notch = sim.mscv[0];
                if notches.last() != Some(&notch) {
                    notches.push(notch);
                }
            }
        }
        let notch = sim.mscv[0];
        let per_notch = sim.gen_kw[0] / 1000.0 / notch;
        eprintln!(
            "demande {demand} MW : {:.2} à {:.2} MW, crans {notches:?} ({per_notch:.1} MW par cran) · {}",
            late.0,
            late.1,
            turb_line(&pilot, "Turbine 1")
        );
        assert_eq!(notch.fract(), 0.0, "cran entier : {notch}");
        assert_eq!(notches.len(), 1, "demande {demand} MW : le cran a bougé {notches:?}");
        assert!(late.0 >= floor, "demande {demand} MW : production descendue à {:.2} MW (plancher {floor:.2})", late.0);
        assert!(
            late.1 - per_notch < floor + 0.5,
            "demande {demand} MW : {:.2} MW, le cran du dessous ({:.2} MW) suffisait",
            late.1,
            late.1 - per_notch
        );
        assert!(turb_line(&pilot, "Turbine 1").contains("le plus juste au-dessus de la demande"), "{}", turb_line(&pilot, "Turbine 1"));
    }
    assert_eq!(sim.stalls, 0);
}

#[test]
fn turbine_suit_une_forte_hausse_de_demande_le_contournement_cede_d_avance() {
    // Comme dans le jeu : GV au-dessus de la consigne du contournement (70 bar), contournement à 90 %
    // qui jette au condenseur presque toute la vapeur, sortie du GV au plafond. Quand la demande monte
    // de 20 à 150 MW, la turbine prend sa part de cette vapeur : le contournement lui laisse la place de
    // son admission d'avance (contournement + admission ≤ 98 %), la sortie du GV ne bouge pas, donc ni
    // la pression du GV, ni le cœur. Avant, il ne cédait qu'une fois la turbine à court de vapeur.
    // Pompe primaire de nouveau à 50 %, comme ce jour-là : le pilote l'avait ralentie, faute de demande.
    let (mut sim, mut settings, mut pilot) = game_like_coupled(20.0, 600.0);
    settings.primary.auto = false;
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    let consumption = sim.consumption_kw / 1000.0;
    let p0 = sim.sg_pressure[0];
    let out0 = sim.sg_outlet[0];
    assert!(sim.bypass[0] > 85.0 && p0 > settings.turbine.steam_pressure_max, "départ : contournement {:.0} %, GV {p0:.1} bar", sim.bypass[0]);
    sim.demand_profile = vec![(0.0, 150.0)];
    let floor = 150.0 + consumption;
    let mut reached = None;
    let mut below_after = 0.0;
    let mut worst_sum: f64 = 0.0;
    let mut p_range = (p0, p0);
    let mut out_range = (out0, out0);
    for k in 0..300 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |sim, _| {
            worst_sum = worst_sum.max(sim.bypass_ordered[0] + sim.mscv_ordered[0]);
        });
        let mw = sim.gen_kw[0] / 1000.0;
        if reached.is_none() && mw >= floor {
            reached = Some(k);
        } else if reached.is_some() && mw < floor {
            below_after += 1.0;
        }
        p_range = (p_range.0.min(sim.sg_pressure[0]), p_range.1.max(sim.sg_pressure[0]));
        out_range = (out_range.0.min(sim.sg_outlet[0]), out_range.1.max(sim.sg_outlet[0]));
    }
    eprintln!(
        "150 MW atteints en {reached:?} s (rampe de {} MW/s), {below_after} s sous la demande ensuite, contournement + admission \
         {worst_sum:.1} % au plus, GV {:.1} à {:.1} bar, sortie du GV {:.0} à {:.0} · {} · {}",
        settings.turbine.ramp_pct_s / 100.0 * ALTERNATOR_MW,
        p_range.0,
        p_range.1,
        out_range.0,
        out_range.1,
        turb_line(&pilot, "Turbine 1"),
        turb_line(&pilot, "Vapeur aux turbines")
    );
    // Rampe en % de l'alternateur par seconde (une seule turbine couplée, alternateur de 400 MW).
    let ramp_s = (floor - 20.0) / (settings.turbine.ramp_pct_s / 100.0 * ALTERNATOR_MW);
    let reached = reached.expect("150 MW jamais atteints");
    assert!((reached as f64) < ramp_s + 40.0, "150 MW atteints en {reached} s");
    assert!(below_after <= 5.0, "{below_after} s sous la demande une fois atteinte");
    assert!(worst_sum <= 100.0 - 2.0 + 0.5, "contournement + admission jusqu'à {worst_sum:.1} %");
    assert!(p_range.1 - p_range.0 < 3.0, "pression du GV de {:.1} à {:.1} bar", p_range.0, p_range.1);
    assert!(out_range.1 - out_range.0 < 0.05 * out0, "sortie du GV de {:.0} à {:.0}", out_range.0, out_range.1);
    assert!(sim.bypass[0] < 60.0, "le contournement a cédé : {:.0} %", sim.bypass[0]);
    // Retour à 20 MW : le contournement reprend la vapeur, la turbine revient au cran juste au-dessus.
    sim.demand_profile = vec![(0.0, 20.0)];
    run(&mut sim, &mut pilot, &settings, 240.0, 0.5, |_, _| {});
    let mw = sim.gen_kw[0] / 1000.0;
    let per_notch = mw / sim.mscv[0];
    eprintln!("retour à 20 MW : {mw:.2} MW au cran de {:.0} %, contournement {:.0} %", sim.mscv[0], sim.bypass[0]);
    assert!(mw >= 20.0 + consumption && mw - per_notch < 20.0 + consumption + 0.5, "{mw:.2} MW pour 20 demandés");
    assert!(sim.bypass[0] > 85.0, "le contournement reprend la vapeur : {:.0} %", sim.bypass[0]);
    assert_eq!(sim.stalls, 0);
}

/// Puissance de la turbine 1 (MW) et puissance absorbée par les bancs de résistances (MW).
fn mw_and_banks(sim: &Sim) -> (f64, f64) {
    (sim.gen_kw[0] / 1000.0, sim.banks.as_ref().map_or(0.0, |b| b.absorbed_mw))
}

#[test]
fn demande_totale_reperee_production_au_maximum_puis_retour_a_la_demande() {
    // Événement « Demande totale » du jeu (18/12) : la ville prend tout, et le jeu cesse d'envoyer aux
    // bancs de résistances le surplus au-delà de la demande. L'API ne le dit pas : le pilote (mode Auto,
    // par défaut) le repère à ce surplus qui n'est plus dérivé, pousse la production jusqu'au couple max
    // des alternateurs (100 %), en rampe, puis revient à la demande quand le surplus repart aux bancs.
    use crate::control::settings::TotalDemandMode;
    let (mut sim, settings, mut pilot) = game_like_coupled(20.0, 1200.0);
    assert_eq!(settings.turbine.total_demand, TotalDemandMode::Auto);
    let consumption = sim.consumption_kw / 1000.0;
    // Sans l'événement : rien ne change, la turbine reste au cran juste au-dessus de la demande.
    let mut worst: f64 = 0.0;
    for _ in 0..300 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        worst = worst.max(sim.gen_kw[0] / 1000.0);
        assert!(!pilot.total_demand().0, "événement vu à tort : {}", turb_line(&pilot, "Demande totale"));
    }
    let per_notch = sim.gen_kw[0] / 1000.0 / sim.mscv[0];
    eprintln!("sans événement : {worst:.1} MW au plus · {}", turb_line(&pilot, "Demande totale"));
    assert!(worst < 20.0 + consumption + per_notch + 1.0, "{worst:.1} MW sans événement");
    assert!(turb_line(&pilot, "Demande totale").contains("en veille"), "{}", turb_line(&pilot, "Demande totale"));

    // L'événement commence.
    sim.total_demand_event = true;
    let mut seen_at = None;
    let mut max_torque: f64 = 0.0;
    let mut max_temp: f64 = 0.0;
    let mut p_range = (f64::INFINITY, f64::NEG_INFINITY);
    let mut mw_at = Vec::new();
    for k in 0..900 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |sim, _| {
            max_torque = max_torque.max(sim.torque[0]);
            max_temp = max_temp.max(sim.core_temp);
        });
        if seen_at.is_none() && pilot.total_demand().0 {
            seen_at = Some(k);
        }
        if seen_at.is_some() {
            p_range = (p_range.0.min(sim.sg_pressure[0]), p_range.1.max(sim.sg_pressure[0]));
        }
        if k % 60 == 59 {
            mw_at.push((sim.gen_kw[0] / 1000.0).round());
        }
    }
    let (mw, banks) = mw_and_banks(&sim);
    eprintln!(
        "événement vu après {seen_at:?} s ; MW par minute {mw_at:?} ; fin {mw:.0} MW, couple max {max_torque:.1} %, bancs {banks:.1} MW, \
         GV {:.1} à {:.1} bar, cœur max {max_temp:.1} °C · {} · {}",
        p_range.0,
        p_range.1,
        turb_line(&pilot, "Demande totale"),
        turb_line(&pilot, "Turbine 1")
    );
    let seen_at = seen_at.expect("événement jamais repéré");
    // Le jeu annonce la puissance dérivée avec ≈ 35 s de retard, puis il faut 20 s pour en être sûr.
    assert!(seen_at <= 70, "repéré après {seen_at} s");
    assert!(mw >= 0.9 * ALTERNATOR_MW, "production {mw:.0} MW pendant l'événement");
    assert!(max_torque <= 101.0, "couple jusqu'à {max_torque:.1} %");
    assert!(max_temp < settings.safety.alarm_temp - 10.0, "cœur jusqu'à {max_temp:.1} °C");
    // Seul le courant des turbines 2 et 3, découplées à la synchro, va encore aux bancs.
    let decoupled: f64 = (0..LOOPS).filter(|&i| !sim.breaker_closed[i]).map(|i| sim.gen_kw[i] / 1000.0).sum();
    assert!(banks <= decoupled + 1.0, "pendant l'événement, bancs à {banks:.1} MW pour {decoupled:.1} MW découplés");
    // Montée progressive : pas plus vite que la rampe réglée (0,25 %/s de l'alternateur couplé, soit 1 MW/s
    // pour 400 MW), à un cran près.
    let first_minute = mw_at[0];
    let rise_mw_s = settings.turbine.total_demand_rise_pct_s / 100.0 * ALTERNATOR_MW;
    assert!(first_minute <= 20.0 + 60.0 * rise_mw_s + per_notch + 40.0, "{first_minute} MW après une minute");
    assert!(turb_line(&pilot, "Demande totale").contains("événement en cours"), "{}", turb_line(&pilot, "Demande totale"));
    assert!(pilot.report().alerts.iter().any(|a| a.message.starts_with("Demande totale en cours")));
    assert_eq!(sim.stalls, 0);

    // Fin de l'événement : le surplus repart aux bancs, la production redescend vite à la demande.
    sim.total_demand_event = false;
    let mut gone_at = None;
    let mut banks_max: f64 = 0.0;
    for k in 0..300 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |sim, _| {
            banks_max = banks_max.max(mw_and_banks(sim).1);
        });
        if gone_at.is_none() && !pilot.total_demand().0 {
            gone_at = Some(k);
        }
    }
    let (mw, _) = mw_and_banks(&sim);
    let per_notch = mw / sim.mscv[0];
    eprintln!(
        "fin vue après {gone_at:?} s ; {mw:.1} MW au cran de {:.0} %, bancs jusqu'à {banks_max:.0} MW · {}",
        sim.mscv[0],
        turb_line(&pilot, "Demande totale")
    );
    assert!(gone_at.expect("fin jamais repérée") <= 25, "fin repérée après {gone_at:?} s");
    assert!(mw >= 20.0 + consumption && mw - per_notch < 20.0 + consumption + 0.5, "{mw:.1} MW après l'événement");
    assert!(pilot.total_demand().1.is_none());
    assert_eq!(sim.stalls, 0);
}

#[test]
fn hausse_de_la_demande_sans_emballement_de_la_production() {
    // Parties de l'auteur du 18 au 27/12 : la demande monte (24 → 30 MW), la turbine prend le cran
    // juste au-dessus, mais le jeu annonce encore 0 MW aux bancs de résistances (≈ 30 s de retard). Le
    // pilote y voyait l'événement « Demande totale » et montait à 97 MW avant de redescendre.
    let (mut sim, settings, mut pilot) = game_like_coupled(20.0, 1200.0);
    let consumption = sim.consumption_kw / 1000.0;
    let per_notch = sim.gen_kw[0] / 1000.0 / sim.mscv[0];
    let mut from = 20.0;
    // Demandes au ras des crans, là où la production passe un moment sous la demande.
    for step in 0..24 {
        let notch = 3.0 + (step * 5 % 7) as f64;
        let to = notch * per_notch - consumption - [0.5, 1.0, 2.0, 4.0][step % 4];
        sim.demand_profile = vec![(0.0, to)];
        let start = sim.gen_kw[0] / 1000.0;
        let mut worst: f64 = 0.0;
        for _ in 0..200 {
            run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
            worst = worst.max(sim.gen_kw[0] / 1000.0);
            assert!(!pilot.total_demand().0, "{from:.1} → {to:.1} MW, événement vu à tort : {}", turb_line(&pilot, "Demande totale"));
        }
        let top = start.max(to + consumption + 2.0 * per_notch);
        eprintln!("{from:.1} → {to:.1} MW : {worst:.1} MW au plus, fin {:.1} MW", sim.gen_kw[0] / 1000.0);
        assert!(worst <= top + 0.5, "{from:.1} → {to:.1} MW : production jusqu'à {worst:.1} MW");
        from = to;
    }
    assert_eq!(sim.stalls, 0);
}

#[test]
fn demande_totale_limite_reglee_et_transformateurs() {
    // Mode forcé, limite à 20 % de la puissance installée (1 200 MW dans le faux jeu) : 240 MW au plus.
    // Puis des transformateurs plus petits (1 × 150 MW) : la production reste sous leur capacité.
    use crate::control::settings::TotalDemandMode;
    let (mut sim, mut settings, mut pilot) = game_like_coupled(20.0, 1200.0);
    let consumption = sim.consumption_kw / 1000.0;
    settings.turbine.total_demand = TotalDemandMode::Forced;
    settings.turbine.total_demand_limit_pct = 20.0;
    // 5 MW/s pour l'alternateur couplé de 400 MW.
    settings.turbine.total_demand_rise_pct_s = 5.0 / ALTERNATOR_MW * 100.0;
    sim.total_demand_event = true;
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    let mw = sim.gen_kw[0] / 1000.0;
    let per_notch = mw / sim.mscv[0];
    eprintln!("limite 20 % : {mw:.1} MW ({per_notch:.1} MW par cran) · {}", turb_line(&pilot, "Demande totale"));
    assert!(mw <= 240.0 + 0.5 && mw >= 240.0 - per_notch - 1.0, "{mw:.1} MW pour 240 MW de limite");
    assert!(turb_line(&pilot, "Demande totale").contains("limite atteinte"), "{}", turb_line(&pilot, "Demande totale"));

    sim.transformers = SimTransformers::new([Some(150.0), None, None]);
    run(&mut sim, &mut pilot, &settings, 240.0, 0.5, |_, _| {});
    let mw = sim.gen_kw[0] / 1000.0;
    eprintln!("transformateur de 150 MW : {mw:.1} MW · {}", turb_line(&pilot, "Demande totale"));
    assert!(mw <= 150.0 + consumption + 0.5 && mw >= 150.0 - per_notch - 1.0, "{mw:.1} MW pour 150 MW de transformateurs");
    assert!(turb_line(&pilot, "Demande totale").contains("transformateurs"), "{}", turb_line(&pilot, "Demande totale"));
    assert_eq!(sim.stalls, 0);
}

/// Joue l'événement « Demande totale » pendant `seconds` : charge des transformateurs la plus haute (%),
/// production la plus haute (MW), et temps passé avec l'alarme de surcharge du jeu (s).
fn total_demand_event(sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, seconds: usize) -> (f64, f64, f64) {
    sim.total_demand_event = true;
    let (mut load, mut mw, mut alarm): (f64, f64, f64) = (0.0, 0.0, 0.0);
    for _ in 0..seconds {
        run(sim, pilot, settings, 1.0, 0.5, |_, _| {});
        load = load.max(sim.transformer_load_pct());
        mw = mw.max(sim.gen_kw[0] / 1000.0);
        alarm += f64::from(u8::from(sim.transformers.overloaded()));
    }
    assert!(pilot.total_demand().0, "événement pas repéré : {}", turb_line(pilot, "Demande totale"));
    assert_eq!(sim.stalls, 0);
    (load, mw, alarm)
}

#[test]
fn demande_totale_ne_surcharge_pas_un_petit_transformateur() {
    // Partie de l'auteur du 28/12/2026 : alternateur de 400 MW, un seul transformateur de 150 MW. Le pilote
    // visait 400 MW (réglage d'origine de 3 × 350 MW) et l'a surchargé à 207 MW. Réglages d'origine.
    let (mut sim, settings, mut pilot) = game_like_coupled(20.0, 1200.0);
    sim.transformers = SimTransformers::new([Some(150.0), None, None]);
    let consumption = sim.consumption_kw / 1000.0;
    let (load, mw, alarm) = total_demand_event(&mut sim, &mut pilot, &settings, 900);
    let end = sim.gen_kw[0] / 1000.0;
    eprintln!("150 MW : {load:.1} % au plus, {mw:.1} MW au plus, fin {end:.1} MW · {}", turb_line(&pilot, "Demande totale"));
    assert!(load <= 100.5 && alarm == 0.0, "transformateur chargé à {load:.1} %, alarme {alarm} s");
    // L'événement sert quand même : la production monte jusqu'à ce que le transformateur peut porter.
    assert!(end >= 0.9 * (150.0 + consumption), "{end:.1} MW seulement");
    let line = turb_line(&pilot, "Demande totale");
    assert!(line.contains("transformateurs"), "{line}");
    // L'écran montre l'événement et le maximum visé, celui des transformateurs et pas des turbines.
    let gauge = pilot.report().key.total_demand.expect("événement montré à l'écran");
    assert!(gauge.limited_by_transformers() && gauge.turbines_mw > 380.0, "{gauge:?}");
    assert!((gauge.max_mw.unwrap() - 150.0 - consumption).abs() < 0.01, "{gauge:?}");
    let alerts: Vec<_> = pilot.report().alerts.into_iter().map(|a| a.message.to_string()).collect();
    assert!(alerts.iter().any(|a| a.contains("150 MW, le maximum des transformateurs")), "{alerts:?}");
    assert!(alerts.iter().all(|a| !a.contains("les turbines couplées sont à leur maximum")), "{alerts:?}");
    // Les deux limites sont affichées, chacune à part.
    let line = turb_line(&pilot, "Capacité");
    assert!(line.contains("1200 MW installés") && line.contains("transformateurs : 1 (150 MW vers le réseau)"), "{line}");
}

#[test]
fn demande_totale_stable_avec_ou_sans_le_compensateur_de_couple() {
    // Partie de l'auteur du 30/12/2026 : alternateur de 400 MW, un transformateur de 350 MW, compensateur de
    // couple du jeu. Le couple restait figé pendant que les MW suivaient la vanne : le pilote en tirait un
    // maximum de turbine faux, de 341 à 358 MW, et le poursuivait entre 52 et 55 % d'admission (329 à 348 MW,
    // toutes les 170 s de jeu) pendant tout l'événement.
    for compensator in [true, false] {
        let (mut sim, mut settings, mut pilot) = game_like_coupled(95.0, 1200.0);
        sim.torque_compensator = compensator;
        // ≈ 7 MW par cran, et de la vapeur en trop, comme dans sa partie : avant, 332 à 348 MW en 23 crans.
        for k in [&mut sim.sg_outlet_max[0], &mut sim.bypass_k[0], &mut sim.mscv_k[0]] {
            *k *= 1.45;
        }
        settings.primary.speed = 65.0;
        sim.transformers = SimTransformers::new([Some(350.0), None, None]);
        total_demand_event(&mut sim, &mut pilot, &settings, 1200);
        let consumption = sim.consumption_kw / 1000.0;
        let (mut low, mut high, mut torque): (f64, f64, f64) = (f64::INFINITY, 0.0, 0.0);
        let mut notches = vec![sim.mscv[0]];
        for _ in 0..1200 {
            run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
            let mw = sim.gen_kw[0] / 1000.0;
            (low, high, torque) = (low.min(mw), high.max(mw), torque.max(sim.torque[0]));
            if notches.last() != Some(&sim.mscv[0]) {
                notches.push(sim.mscv[0]);
            }
        }
        let per_notch = high / sim.mscv[0];
        eprintln!(
            "compensateur {compensator} : {low:.1} à {high:.1} MW, couple {torque:.1} % au plus, crans {notches:?} · {} · {}",
            turb_line(&pilot, "Turbine 1"),
            turb_line(&pilot, "Capacité")
        );
        assert!(notches.len() <= 2, "admission qui va et vient : {notches:?}");
        assert!(high <= 350.0 + consumption + 1.0 && torque <= 100.5, "{high:.1} MW, couple {torque:.1} %");
        // Au dernier cran sous le plafond (transformateur, ou 100 % de couple).
        assert!(low >= 350.0 + consumption - 1.1 * per_notch, "{low:.1} MW seulement");
    }
}

#[test]
fn demande_totale_suit_des_transformateurs_differents_ameliores_en_cours_d_evenement() {
    let (mut sim, settings, mut pilot) = game_like_coupled(20.0, 1200.0);
    // Classe A améliorée une fois (165 MW), et classe A à 80 % d'intégrité (120 MW).
    sim.transformers = SimTransformers::new([Some(165.0), None, Some(150.0)]);
    sim.transformers.integrity[2] = 80.0;
    assert_eq!(sim.transformers.capacity(), 285.0);
    let (load, mw, alarm) = total_demand_event(&mut sim, &mut pilot, &settings, 900);
    eprintln!("285 MW : {load:.1} %, {mw:.1} MW · {}", turb_line(&pilot, "Demande totale"));
    assert!(load <= 100.5 && load > 90.0 && alarm == 0.0, "{load:.1} %, alarme {alarm} s");
    // Le joueur en pose un troisième pendant l'événement : la production monte sans réglage à refaire.
    sim.transformers.mw[1] = Some(250.0);
    let (load, mw, _) = total_demand_event(&mut sim, &mut pilot, &settings, 600);
    eprintln!("535 MW : {load:.1} %, {mw:.1} MW · {}", turb_line(&pilot, "Demande totale"));
    assert!(mw >= 0.9 * ALTERNATOR_MW, "{mw:.1} MW pour un alternateur de {ALTERNATOR_MW} MW");
}

#[test]
fn demande_totale_baisse_si_le_jeu_annonce_une_surcharge() {
    // Le jeu annonce deux transformateurs, mais le levier du second est baissé : l'API ne le montre pas.
    let (mut sim, settings, mut pilot) = game_like_coupled(20.0, 1200.0);
    sim.transformers = SimTransformers::new([Some(150.0), Some(250.0), None]);
    sim.transformers.lever[1] = false;
    let (load, mw, alarm) = total_demand_event(&mut sim, &mut pilot, &settings, 1200);
    let end = sim.transformer_load_pct();
    eprintln!("levier baissé : {load:.0} % et {mw:.0} MW au plus, alarme {alarm} s, fin {end:.0} % · {}", turb_line(&pilot, "Demande totale"));
    assert!(end <= 120.0 && !sim.transformers.overloaded(), "encore {end:.0} % à la fin");
    assert!(alarm < 180.0, "alarme pendant {alarm} s");
    let alerts: Vec<_> = pilot.report().alerts.into_iter().map(|a| a.message.to_string()).collect();
    assert!(alerts.iter().any(|a| a.starts_with("Alarme de surcharge des transformateurs")), "{alerts:?}");
    // La production ne remonte pas tant que rien n'a changé.
    let (load, _, alarm) = total_demand_event(&mut sim, &mut pilot, &settings, 600);
    assert!(load <= 120.0 && alarm == 0.0, "{load:.0} %, alarme {alarm} s");
}

#[test]
fn demande_totale_sans_inventaire_prend_le_reglage_de_secours() {
    let (mut sim, settings, mut pilot) = game_like_coupled(20.0, 1200.0);
    sim.has_inventory = false;
    let (_, mw, _) = total_demand_event(&mut sim, &mut pilot, &settings, 600);
    eprintln!("sans inventaire : {mw:.1} MW · {}", turb_line(&pilot, "Demande totale"));
    assert!((130.0..=151.0).contains(&mw), "{mw:.1} MW pour un transformateur de secours de 150 MW");
    // Capacité supposée : pas d'alerte, même si la demande la dépasse.
    sim.total_demand_event = false;
    sim.demand_profile = vec![(0.0, 300.0)];
    run(&mut sim, &mut pilot, &settings, 240.0, 0.5, |_, _| {});
    assert!(sim.gen_kw[0] / 1000.0 > 250.0, "{:.1} MW", sim.gen_kw[0] / 1000.0);
    assert!(grid_alerts(&pilot, Level::Warning).iter().all(|a| !a.contains("Transformateurs chargés")), "{:?}", grid_alerts(&pilot, Level::Warning));
    assert!(grid_line(&pilot, "Transformateurs").contains("réglage de secours"), "{}", grid_line(&pilot, "Transformateurs"));
}

/// Événement en cours depuis `seconds`, production au maximum d'un transformateur de 150 MW.
fn total_demand_running(seconds: usize) -> (Sim, Settings, Pilot) {
    let (mut sim, settings, mut pilot) = game_like_coupled(56.0, 1200.0);
    sim.transformers = SimTransformers::new([Some(150.0), None, None]);
    total_demand_event(&mut sim, &mut pilot, &settings, seconds);
    assert!(sim.gen_kw[0] / 1000.0 > 135.0, "{:.1} MW", sim.gen_kw[0] / 1000.0);
    (sim, settings, pilot)
}

/// Horloge du jeu (minutes), comme TIME_STAMP.
fn game_stamp(sim: &Sim) -> f64 {
    crate::control::plant::num(&sim.values(), "TIME_STAMP").unwrap()
}

/// Le joueur charge une partie : le jeu ne répond plus pendant une vingtaine de secondes.
fn load_game(sim: &mut Sim, pilot: &mut Pilot, settings: &Settings) {
    pilot.set_valves(sim.panel());
    pilot.step(&sim.values(), settings, 20.0);
}

/// Suit un pilote qui ne sait pas encore si l'événement est en cours : production la plus basse (MW),
/// moment où il le repère (s), et secondes où l'écran a montré la vérification.
fn watch_check(sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, seconds: usize) -> (f64, Option<usize>, usize) {
    let (mut lowest, mut seen, mut shown) = (f64::INFINITY, None, 0);
    for k in 1..=seconds {
        run(sim, pilot, settings, 1.0, 0.5, |_, _| {});
        lowest = lowest.min(sim.gen_kw[0] / 1000.0);
        let key = pilot.report().key;
        if pilot.total_demand().0 {
            seen.get_or_insert(k);
        }
        if let Some(check) = key.total_demand_check {
            assert!(key.total_demand.is_none() && check.elapsed_s <= check.total_s, "{check:?}");
            shown += 1;
        }
    }
    (lowest, seen, shown)
}

#[test]
fn demande_totale_deja_en_cours_au_demarrage_du_pilote() {
    // Partie de l'auteur du 28/12/2026 : rechargée en plein événement, 148 MW pour 56 MW demandés. Le
    // pilote redescendait vers la demande pendant les 80 s qu'il lui fallait pour repérer l'événement.
    // Sans sauvegarde lisible, il lui en faut 45, et il garde la production en attendant.
    let (mut sim, settings, _) = total_demand_running(500);
    let start = sim.gen_kw[0] / 1000.0;
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 30.0, 0.5, |_, _| {});
    let line = turb_line(&pilot, "Demande totale");
    assert!(line.contains("vérification (30 s sur 45 s de jeu)") || line.contains("vérification (29 s sur 45 s de jeu)"), "{line}");
    assert!(turb_line(&pilot, "Production").contains("gardée à"), "{}", turb_line(&pilot, "Production"));
    let (lowest, seen, shown) = watch_check(&mut sim, &mut pilot, &settings, 200);
    let load = sim.transformer_load_pct();
    eprintln!("{start:.1} MW au départ, {lowest:.1} au plus bas, repéré après {seen:?} s, vérification {shown} s, charge {load:.0} %");
    assert!(lowest >= start - 7.0, "production descendue à {lowest:.1} MW depuis {start:.1} MW");
    assert!(seen.is_some_and(|k| k <= 17), "repéré après {seen:?} s de plus");
    assert!(pilot.report().key.total_demand.is_some_and(|g| g.limited_by_transformers()));
    assert!(load <= 100.5 && sim.stalls == 0, "{load:.1} %");
}

#[test]
fn demande_totale_lue_dans_la_sauvegarde_chargee() {
    // Même rechargement, sauvegarde trouvée sur le PC : l'événement est connu dès la première lecture, et
    // sa fin aussi.
    use crate::control::savegame::{EventWindow, tests::note};
    let (mut sim, settings, _) = total_demand_running(500);
    let start = sim.gen_kw[0] / 1000.0;
    let now = game_stamp(&sim);
    let event = EventWindow { start: now - 600.0, end: now + 30.0 };
    sim.saves = vec![note(now - 4000.0, 900, None), note(now - 2.0, 100, Some(event))];
    let mut pilot = Pilot::new();
    let (lowest, seen, shown) = watch_check(&mut sim, &mut pilot, &settings, 150);
    assert_eq!((seen, shown), (Some(1), 0));
    assert!(lowest >= start - 7.0, "production descendue à {lowest:.1} MW depuis {start:.1} MW");
    let line = turb_line(&pilot, "Demande totale");
    assert!(line.contains("lu dans ta sauvegarde") && line.contains("en cours jusqu'au jour"), "{line}");
    // Fin à l'heure annoncée : la production redescend, le retard du jeu ne relance pas l'événement.
    while event.contains(game_stamp(&sim)) {
        run(&mut sim, &mut pilot, &settings, 0.5, 0.5, |_, _| {});
        assert!(pilot.total_demand().0);
    }
    sim.total_demand_event = false;
    run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
    assert!(!pilot.total_demand().0, "{}", turb_line(&pilot, "Demande totale"));
    let (_, seen, shown) = watch_check(&mut sim, &mut pilot, &settings, 200);
    let mw = sim.gen_kw[0] / 1000.0;
    eprintln!("après la fin annoncée : {mw:.1} MW");
    assert!((seen, shown) == (None, 0) && mw < 75.0, "{seen:?}, {shown} s, {mw:.1} MW");
}

#[test]
fn demande_totale_annoncee_par_la_sauvegarde_automatique() {
    // Le jeu programme l'événement à minuit et enregistre juste après : le pilote, déjà ouvert, le connaît
    // avant qu'il commence et pousse la production dès la première minute.
    use crate::control::savegame::{EventWindow, tests::note};
    let (mut sim, settings, mut pilot) = game_like_coupled(56.0, 1200.0);
    sim.saves = vec![note(0.0, 900, None)];
    run(&mut sim, &mut pilot, &settings, 5.0, 0.5, |_, _| {});
    let now = game_stamp(&sim);
    let event = EventWindow { start: now + 20.0, end: now + 200.0 };
    sim.saves.push(note(now, 100, Some(event)));
    run(&mut sim, &mut pilot, &settings, 5.0, 0.5, |_, _| {});
    let line = turb_line(&pilot, "Demande totale");
    assert!(line.contains("prévue du jour") && !pilot.total_demand().0, "{line}");
    while game_stamp(&sim) < event.start {
        run(&mut sim, &mut pilot, &settings, 0.5, 0.5, |_, _| {});
    }
    sim.total_demand_event = true;
    let (_, seen, _) = watch_check(&mut sim, &mut pilot, &settings, 120);
    let mw = sim.gen_kw[0] / 1000.0;
    eprintln!("annoncé : repéré après {seen:?} s, {mw:.1} MW deux minutes plus tard");
    assert_eq!(seen, Some(1));
    assert!(mw > 120.0, "{mw:.1} MW");
}

#[test]
fn demande_totale_mauvaise_sauvegarde_dementie_par_le_jeu() {
    // Sauvegarde d'une autre partie à la même heure de jeu : le surplus part aux bancs, le pilote n'insiste pas.
    use crate::control::savegame::{EventWindow, tests::note};
    let (mut sim, settings, _) = game_like_coupled(56.0, 1200.0);
    let now = game_stamp(&sim);
    sim.saves = vec![note(now, 100, Some(EventWindow { start: now - 60.0, end: now + 900.0 }))];
    let mut pilot = Pilot::new();
    let mut highest: f64 = 0.0;
    for _ in 0..300 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        highest = highest.max(sim.gen_kw[0] / 1000.0);
    }
    let mw = sim.gen_kw[0] / 1000.0;
    eprintln!("mauvaise sauvegarde : {highest:.1} MW au plus, fin {mw:.1} MW");
    assert!(!pilot.total_demand().0 && mw < 75.0, "{mw:.1} MW");
    assert!(highest < 150.0, "{highest:.1} MW");
}

#[test]
fn demande_totale_partie_rechargee_pilote_ouvert() {
    // Le pilote suit une partie sans événement, puis le joueur charge une sauvegarde où il est en cours.
    let (mut event, settings, _) = total_demand_running(500);
    let (mut sim, _, mut pilot) = game_like_coupled(56.0, 1200.0);
    run(&mut sim, &mut pilot, &settings, 1500.0, 0.5, |_, _| {});
    assert!(!pilot.total_demand().0 && pilot.report().key.total_demand_check.is_none());
    let start = event.gen_kw[0] / 1000.0;
    load_game(&mut event, &mut pilot, &settings);
    let (lowest, seen, _) = watch_check(&mut event, &mut pilot, &settings, 100);
    eprintln!("partie avec événement : {start:.1} MW, {lowest:.1} au plus bas, repéré après {seen:?} s");
    assert!(lowest >= start - 7.0, "production descendue à {lowest:.1} MW depuis {start:.1} MW");
    assert!(seen.is_some_and(|k| (44..=48).contains(&k)), "repéré après {seen:?} s");
    // L'inverse : retour à la partie sans événement, il ne reste rien de ce que le pilote savait.
    load_game(&mut sim, &mut pilot, &settings);
    assert!(!pilot.total_demand().0 && pilot.report().key.total_demand.is_none());
    let (_, seen, _) = watch_check(&mut sim, &mut pilot, &settings, 200);
    let mw = sim.gen_kw[0] / 1000.0;
    assert!(seen.is_none() && mw < 75.0, "{mw:.1} MW, {seen:?}");
}

#[test]
fn demande_totale_demarrage_sans_evenement_ne_garde_pas_la_production() {
    // Forte production au démarrage du pilote parce que la demande vient de tomber : le surplus part aux
    // bancs dès que le jeu l'affiche, le pilote redescend vers la demande.
    let (mut sim, settings, mut pilot) = game_like_coupled(150.0, 1200.0);
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    sim.demand_profile = vec![(0.0, 56.0)];
    let mut pilot = Pilot::new();
    let (_, seen, shown) = watch_check(&mut sim, &mut pilot, &settings, 200);
    let mw = sim.gen_kw[0] / 1000.0;
    eprintln!("sans événement : vérification {shown} s, fin {mw:.1} MW");
    assert!(seen.is_none() && shown <= 40, "{seen:?}, vérification {shown} s");
    assert!(mw < 75.0, "{mw:.1} MW pour 56 MW demandés");
}

#[test]
fn demande_totale_forcee_sans_evenement_previent() {
    // Forcé alors que l'événement n'est pas en cours : le jeu envoie le surplus aux bancs. Le pilote
    // produit quand même (choix du joueur) mais prévient.
    use crate::control::settings::TotalDemandMode;
    let (mut sim, mut settings, mut pilot) = game_like_coupled(20.0, 1200.0);
    settings.turbine.total_demand = TotalDemandMode::Forced;
    settings.turbine.total_demand_limit_pct = 10.0;
    run(&mut sim, &mut pilot, &settings, 200.0, 0.5, |_, _| {});
    let (mw, banks) = mw_and_banks(&sim);
    let alert = pilot.report().alerts.into_iter().find(|a| a.message.starts_with("Demande totale forcée"));
    eprintln!("forcé sans événement : {mw:.0} MW, bancs {banks:.0} MW · {alert:?}");
    assert!(mw > 80.0, "{mw:.0} MW");
    assert!(banks > 50.0, "{banks:.0} MW aux bancs");
    let alert = alert.expect("alerte : pas d'événement en cours");
    assert_eq!(alert.level, Level::Warning);
    // Retour sur Non : la production revient à la demande.
    settings.turbine.total_demand = TotalDemandMode::Off;
    run(&mut sim, &mut pilot, &settings, 200.0, 0.5, |_, _| {});
    let mw = sim.gen_kw[0] / 1000.0;
    assert!(mw < 20.0 + 2.0 * mw / sim.mscv[0], "{mw:.1} MW après retour sur Non");
}

#[test]
fn demande_totale_pas_reperee_sans_bancs_ni_en_derivation_manuelle() {
    // Interrupteur principal des bancs coupé : le jeu ne dérive rien, événement ou non. Le pilote ne
    // doit pas y voir l'événement, et dit pourquoi il ne peut pas le repérer.
    let (mut sim, settings, mut pilot) = game_like_coupled(20.0, 1200.0);
    if let Some(banks) = &mut sim.banks {
        banks.main = false;
    }
    let mut grid_settings = settings.clone();
    grid_settings.modes.set(Subsystem::Grid, Mode::Manual);
    run(&mut sim, &mut pilot, &grid_settings, 120.0, 0.5, |_, _| {});
    assert!(!pilot.total_demand().0);
    let line = turb_line(&pilot, "Demande totale");
    assert!(line.contains("repérage impossible") && line.contains("interrupteur principal"), "{line}");
    let mw = sim.gen_kw[0] / 1000.0;
    assert!(mw < 40.0, "{mw:.1} MW");
}

/// Relance comme le fait une mise à jour : le relais passe en texte, les réglages par le fichier (sans
/// les modes ni les ordres), et le nouveau pilote ne sait rien d'autre de l'ancien.
pub(super) fn relaunched(old: &mut Pilot, sim: &mut Sim, settings: &Settings) -> (Pilot, Settings) {
    let text = serde_json::to_string(&Handover::capture(settings.modes, Some(&old.report()), false)).unwrap();
    for command in old.shutdown(settings) {
        sim.post(&command.variable, &command.value.format(&settings.commands)).unwrap();
    }
    let handover: Handover = serde_json::from_str(&text).unwrap();
    let mut settings: Settings = serde_json::from_str(&serde_json::to_string(settings).unwrap()).unwrap();
    assert!(!settings.modes.any_active());
    handover.apply(&mut settings);
    // Deux secondes sans pilote, le temps que le nouveau programme s'ouvre.
    sim.step(2.0);
    (Pilot::new().with_handover(&handover), settings)
}

#[test]
fn la_production_continue_apres_une_mise_a_jour() {
    let (mut sim, settings, mut pilot) = (Sim::new(), all_auto(), Pilot::new());
    run(&mut sim, &mut pilot, &settings, 1200.0, 0.25, |_, _| {});
    let before = pilot.report().key;
    let (mut pilot, resumed) = relaunched(&mut pilot, &mut sim, &settings);
    assert_eq!(resumed.modes, settings.modes);
    let mut temps = Vec::new();
    for _ in 0..300 {
        run(&mut sim, &mut pilot, &resumed, 1.0, 0.25, |_, _| {});
        let key = pilot.report().key;
        assert_eq!(key.core_program, Some(CoreProgram::Run));
        assert!(!key.turbine_tripped);
        temps.push(key.core_temp.unwrap());
    }
    let after = pilot.report().key;
    let worst = temps.iter().map(|t| (t - before.core_temp.unwrap()).abs()).fold(0.0, f64::max);
    println!("cœur : écart max {worst:.2} °C ; {:?} puis {:?} MW", before.power_mw, after.power_mw);
    assert!(worst < 5.0, "écart de température : {worst:.1} °C");
    assert!((after.power_mw.unwrap() - before.power_mw.unwrap()).abs() < 10.0);
}

#[test]
fn une_mise_a_l_arret_continue_apres_une_mise_a_jour() {
    let (mut sim, mut settings, mut pilot) = (Sim::new(), all_auto(), Pilot::new());
    run(&mut sim, &mut pilot, &settings, 300.0, 0.25, |_, _| {});
    settings.rods.order(CoreOrder::Stop);
    run(&mut sim, &mut pilot, &settings, 60.0, 0.25, |_, _| {});
    let before = pilot.report().key;
    assert_eq!(before.core_program, Some(CoreProgram::Stop));
    let (mut pilot, resumed) = relaunched(&mut pilot, &mut sim, &settings);
    for _ in 0..180 {
        run(&mut sim, &mut pilot, &resumed, 1.0, 0.25, |_, _| {});
        let key = pilot.report().key;
        assert!(
            matches!(key.core_program, Some(CoreProgram::Stop | CoreProgram::Cooldown | CoreProgram::Shutdown)),
            "{:?}",
            key.core_program
        );
        assert_ne!(key.phase.phase, Phase::Startup, "une baisse ne devient pas un démarrage");
    }
    let after = pilot.report().key;
    assert!(after.core_temp.unwrap() < before.core_temp.unwrap(), "le cœur continue de refroidir");
}

// ---- Arrêt complet du cœur : découplage, barres, refroidissement.

/// Le refroidissement du faux jeu, calé sur l'arrêt de l'auteur du 27/12/2026 (circuit 3 seul, barres
/// enfoncées, pompe primaire à 100 %, contournement à 4 %, circulation arrêtée).
#[test]
fn le_faux_jeu_refroidit_comme_la_partie_de_l_auteur() {
    let mut sim = Sim::cold_shutdown();
    sim.sg_liquid = [0.0, 0.0, 39_000.0];
    sim.sg_pressure = [1.0, 1.0, 25.9];
    sim.set_core_temp(195.6);
    sim.prim_ordered = [0.0, 0.0, 100.0];
    sim.prim_speed = [0.0, 0.0, 100.0];
    sim.bypass_ordered[2] = 4.0;
    sim.bypass[2] = 4.0;
    sim.circ_switch = false;
    let mut sim = sim.with_game_cooling();
    // (secondes, température relevée dans le journal)
    for (at, seen) in [(80.0, 156.2), (242.0, 101.3), (322.0, 80.2), (484.0, 54.5)] {
        sim.step(at - sim.time);
        eprintln!("t={at:.0} s : {:.1} °C (journal {seen:.1}), GV à {:.1} bar", sim.core_temp, sim.sg_pressure[2]);
        assert!((sim.core_temp - seen).abs() < 12.0, "à {at:.0} s : {:.1} °C, journal {seen:.1}", sim.core_temp);
    }
}

/// Centrale en production, cœur et GV qui refroidissent comme dans le jeu, alternateurs découplés par le
/// « joueur » quand le pilote les a déchargés.
pub(super) fn producing_with_game_cooling() -> (Sim, Settings, Pilot) {
    let mut sim = Sim::new().with_game_cooling();
    sim.demand_profile = vec![(0.0, 800.0)];
    sim.auto_couple = true;
    let (settings, mut pilot) = (all_auto(), Pilot::new());
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    (sim, settings, pilot)
}

/// Fait tourner jusqu'à ce que le cœur soit arrêté et froid (ou `max` s), et renvoie la durée (s).
fn until_cold(sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, max: f64) -> f64 {
    let start = sim.time;
    while sim.time - start < max {
        run(sim, pilot, settings, 1.0, 0.5, |_, _| {});
        let key = pilot.report().key;
        if key.core_program == Some(CoreProgram::Shutdown) && key.core_cold == Some(true) {
            break;
        }
    }
    sim.time - start
}

fn alert_seen(pilot: &Pilot, text: &str) -> bool {
    pilot.report().alerts.iter().any(|a| a.message.contains(text))
}

#[test]
fn arret_complet_decouplage_barres_puis_refroidissement_a_fond() {
    let (mut sim, mut settings, mut pilot) = producing_with_game_cooling();
    let start = sim.time;
    settings.rods.order(CoreOrder::Stop);
    let (mut waited, mut reminded, mut inserted_while_coupled, mut lit_after_decoupling) = (false, false, false, 0.0);
    let (mut most, mut min_level): ([f64; 3], f64) = ([0.0; 3], 100.0);
    let mut programs = Vec::new();
    let mut t_in = None;
    while sim.time - start < 3600.0 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let report = pilot.report();
        let program = report.key.core_program.unwrap();
        if programs.last() != Some(&program) {
            eprintln!("t={:.0} s : {program:?}, cœur {:.0} °C, barres {:.0} %", sim.time - start, sim.core_temp, sim.extraction());
            programs.push(program);
        }
        reminded |= alert_seen(&pilot, "alimentation externe") && alert_seen(&pilot, "arrêt de maintenance à la ville");
        let coupled = sim.breaker_closed.contains(&true);
        waited |= report.key.core_waits_for_breaker;
        inserted_while_coupled |= coupled && sim.extraction() < 60.0;
        if !coupled && sim.core_factor() > 0.0 {
            lit_after_decoupling += 1.0;
        }
        if sim.rods_pos >= 100.0 && t_in.is_none() {
            t_in = Some(sim.time - start);
        }
        if program == CoreProgram::Cooldown {
            most = [most[0].max(sim.prim_speed[0]), most[1].max(sim.circ_speed), most[2].max(sim.bypass[0])];
        }
        min_level = sg_levels(&sim).into_iter().fold(min_level, f64::min);
        assert!(!report.alerts.iter().any(|a| a.level == Level::Critical), "{:?}", report.alerts);
        if program == CoreProgram::Shutdown {
            break;
        }
    }
    let cold = sim.time - start;
    eprintln!(
        "barres enfoncées à {t_in:?} s, cœur froid à {cold:.0} s ({lit_after_decoupling:.0} s allumé une fois découplé), \
         pompes / circulation / contournement au plus {most:?}, GV {min_level:.0} % au moins"
    );
    assert_eq!(programs, [CoreProgram::Stop, CoreProgram::Cooldown, CoreProgram::Shutdown]);
    assert!(reminded, "le joueur est prévenu de ce que lui seul peut faire");
    assert!(waited && !inserted_while_coupled, "les barres attendent le découplage");
    assert!(lit_after_decoupling < 90.0, "barres enfoncées d'un coup (1 % par seconde ici)");
    assert!(most.iter().all(|&x| x > 99.0), "tout à fond pour refroidir : {most:?}");
    assert!(min_level > 55.0, "les GV gardent leur eau : {min_level:.0} %");
    assert_eq!((sim.trips, sim.bad_syncs, sim.stalls), (0, 0, 0));
    assert!(alert_seen(&pilot, "Arrêt à froid terminé"));

    // L'état laissé : barres enfoncées, turbines découplées et fermées, pompes à leur vitesse normale.
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    assert_eq!(pilot.report().key.core_cold, Some(true));
    assert_eq!((sim.rods_ordered, sim.mscv_ordered, sim.breaker_closed), (100.0, [0.0; LOOPS], [false; LOOPS]));
    assert_eq!(sim.bypass_ordered, [0.0; LOOPS], "contournement refermé");
    assert_eq!(sim.prim_ordered, [settings.primary.speed; LOOPS]);
    assert!(sim.circ_switch && sim.circ_ordered < 60.0, "circulation à {:.0} %", sim.circ_ordered);

    // Sans le refroidissement, le même arrêt est plus long et rien n'est mis à fond.
    let (mut sim, mut settings, mut pilot) = producing_with_game_cooling();
    settings.rods.cool_down = false;
    settings.rods.order(CoreOrder::Stop);
    let mut fastest: f64 = 0.0;
    let mut elapsed = 0.0;
    while sim.core_temp > 55.0 && elapsed < 7200.0 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        elapsed += 1.0;
        fastest = fastest.max(sim.prim_speed[0]);
        assert_ne!(pilot.report().key.core_program, Some(CoreProgram::Cooldown));
    }
    eprintln!("sans refroidissement forcé : cœur froid à {elapsed:.0} s");
    assert!(fastest <= settings.primary.speed + 0.5, "pompes à {fastest:.0} %");
    assert!(elapsed > 1.3 * cold, "{elapsed:.0} s contre {cold:.0} s");
}

#[test]
fn arret_complet_avec_un_seul_circuit() {
    // La centrale de l'auteur : un seul circuit, une seule turbine, qui donne aussi son courant à la centrale.
    // Son arrêt du 27/12, avec l'ancienne baisse lente : 850 s de l'ordre au cœur froid.
    let (mut sim, mut settings, mut pilot) = producing_with_one_loop(30.0);
    settings.rods.order(CoreOrder::Stop);
    let cold = until_cold(&mut sim, &mut pilot, &settings, 3600.0);
    eprintln!("un seul circuit : cœur froid en {cold:.0} s");
    assert!(cold < 600.0, "cœur froid en {cold:.0} s");
    assert_eq!(sim.blackout_lit_s, 0.0, "jamais sans courant avec le cœur allumé");
    assert_eq!((sim.prim_ordered[1], sim.bypass_ordered[1]), (sim.prim_ordered[2], sim.bypass_ordered[2]));
    assert!(sim.prim_speed[1..].iter().all(|&v| v == 0.0), "circuits 2 et 3 laissés tranquilles : {:?}", sim.prim_speed);
}

#[test]
fn arret_sans_alimentation_externe_les_pompes_tiennent_tant_que_le_coeur_est_allume() {
    // Partie du 27/12 : admission refermée dès le découplage, alimentation externe pas branchée, pompes
    // primaires à 3 % avec le cœur allumé. Ici la dernière turbine garde le courant jusqu'aux barres.
    let (mut sim, mut settings, mut pilot) = producing_with_game_cooling();
    sim.external_supply = false;
    sim.rods_speed = 3.6; // vitesse relevée dans le journal : 73 % en 20 s
    settings.rods.order(CoreOrder::Stop);
    let mut warned = false;
    let mut fed_by_house = false;
    for _ in 0..600 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let uncoupled = !sim.breaker_closed.contains(&true);
        fed_by_house |= uncoupled && sim.core_factor() > 0.0 && !sim.blackout();
        if sim.core_factor() > 0.0 {
            assert!(!alert_seen(&pilot, "Ni turbine ni alimentation externe"));
        }
        if alert_seen(&pilot, "Ni turbine ni alimentation externe") {
            warned = true;
            break;
        }
    }
    eprintln!("coupure à {:.0} s, cœur {:.0} °C, pompe primaire {:.0} %", sim.time, sim.core_temp, sim.prim_speed[0]);
    assert!(fed_by_house, "la dernière turbine découplée alimente la centrale");
    assert_eq!(sim.blackout_lit_s, 0.0, "jamais de coupure avec le cœur allumé");
    assert!(warned, "plus de vapeur : le joueur est prévenu");
    assert_eq!(sim.extraction(), 0.0);

    // Il branche l'alimentation externe : l'alerte s'en va et le refroidissement va au bout.
    sim.external_supply = true;
    run(&mut sim, &mut pilot, &settings, 200.0, 0.5, |_, _| {});
    assert!(!alert_seen(&pilot, "Ni turbine ni alimentation externe"));
    assert!(sim.prim_speed[0] > 99.0, "pompes reparties : {:.0} %", sim.prim_speed[0]);
    assert!(until_cold(&mut sim, &mut pilot, &settings, 3600.0) < 3600.0);
}

#[test]
fn arret_annule_ou_accelere_par_le_joueur() {
    // Annulé pendant l'attente du découplage : la production reprend, les barres n'ont pas bougé.
    let (mut sim, mut settings, mut pilot) = producing_with_game_cooling();
    settings.rods.order(CoreOrder::Stop);
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert!(pilot.report().key.core_waits_for_breaker);
    settings.rods.order(CoreOrder::Start);
    run(&mut sim, &mut pilot, &settings, 600.0, 0.5, |sim, _| assert!(sim.extraction() > 50.0));
    assert_eq!(pilot.report().key.core_program, Some(CoreProgram::Run));
    assert!(sim.grid_mw() > 780.0, "production reprise : {:.0} MW", sim.grid_mw());

    // Sans attendre : les barres s'enfoncent, turbines encore couplées.
    settings.rods.order(CoreOrder::Stop);
    run(&mut sim, &mut pilot, &settings, 20.0, 0.5, |_, _| {});
    settings.rods.order(CoreOrder::Insert);
    run(&mut sim, &mut pilot, &settings, 5.0, 0.5, |_, _| {});
    assert_eq!((sim.rods_ordered, sim.breaker_closed), (100.0, [true; LOOPS]));
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    assert_eq!(pilot.report().key.core_program, Some(CoreProgram::Cooldown));
    assert!(sim.prim_speed[0] > 99.0);

    // Garder le cœur chaud : pompes à leur vitesse normale, barres enfoncées.
    settings.rods.order(CoreOrder::KeepHot);
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    let key = pilot.report().key;
    assert_eq!((key.core_program, key.core_cold), (Some(CoreProgram::Shutdown), Some(false)));
    assert_eq!((sim.rods_ordered, sim.prim_ordered[0]), (100.0, settings.primary.speed));

    // Refroidir quand même, puis redémarrer avant la fin.
    settings.rods.order(CoreOrder::Stop);
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert_eq!(pilot.report().key.core_program, Some(CoreProgram::Cooldown));
    settings.rods.order(CoreOrder::Start);
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    assert_eq!(pilot.report().key.core_program, Some(CoreProgram::Run));
    assert_eq!(sim.prim_ordered[0], settings.primary.speed);
}

#[test]
fn apres_un_scram_le_coeur_se_refroidit_sur_ordre_seulement() {
    let (mut sim, mut settings, mut pilot) = producing_with_game_cooling();
    sim.scram = true;
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    sim.scram = false;
    run(&mut sim, &mut pilot, &settings, 30.0, 0.5, |_, _| {});
    let key = pilot.report().key;
    assert_eq!((key.core_program, key.core_cold), (Some(CoreProgram::Shutdown), Some(false)));
    assert_eq!(sim.prim_ordered[0], settings.primary.speed, "rien de lui-même");
    // L'option décochée ne compte que pour la suite d'un arrêt : ici, c'est demandé.
    settings.rods.cool_down = false;
    settings.rods.order(CoreOrder::Stop);
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert_eq!(pilot.report().key.core_program, Some(CoreProgram::Cooldown));
    assert!(sim.prim_speed[0] > 99.0 && sim.bypass[0] > 80.0);
    assert!(until_cold(&mut sim, &mut pilot, &settings, 3600.0) < 3600.0);
}

#[test]
fn un_refroidissement_continue_apres_une_mise_a_jour() {
    let (mut sim, mut settings, mut pilot) = producing_with_game_cooling();
    settings.rods.order(CoreOrder::Stop);
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    let (mut pilot, mut settings) = relaunched(&mut pilot, &mut sim, &settings);
    run(&mut sim, &mut pilot, &settings, 10.0, 0.5, |sim, _| assert!(sim.extraction() > 50.0));
    assert!(pilot.report().key.core_waits_for_breaker, "attend toujours le découplage");
    settings.rods.order(CoreOrder::Insert);
    run(&mut sim, &mut pilot, &settings, 20.0, 0.5, |_, _| {});
    // Pendant l'insertion, puis pendant le refroidissement.
    let (mut pilot, settings) = relaunched(&mut pilot, &mut sim, &settings);
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |sim, _| assert_eq!(sim.rods_ordered, 100.0));
    assert_eq!(pilot.report().key.core_program, Some(CoreProgram::Cooldown));
    let (mut pilot, settings) = relaunched(&mut pilot, &mut sim, &settings);
    run(&mut sim, &mut pilot, &settings, 10.0, 0.5, |_, _| {});
    assert_eq!(pilot.report().key.core_program, Some(CoreProgram::Cooldown));
    assert!(until_cold(&mut sim, &mut pilot, &settings, 3600.0) < 3600.0);
}

#[test]
fn un_arret_qui_attend_un_disjoncteur_le_dit_clairement() {
    // Partie du 28/12 : ligne vers la ville coupée, turbine 3 encore couplée à 17 MW. L'arrêt a attendu 95 s ;
    // l'écran disait « Puissance, stable », la demande habituelle, et l'alerte se perdait au milieu de quatre autres.
    for production in [Mode::Auto, Mode::Manual] {
        let (mut sim, mut settings, mut pilot) = producing_with_game_cooling();
        let key = pilot.report().key;
        assert!(!key.stopping() && key.shown_demand().is_some() && key.holds_temp());
        sim.auto_couple = false; // le joueur n'ouvre rien
        if production == Mode::Manual {
            // Production sur OFF : le joueur a déchargé ses turbines lui-même.
            settings.modes.set(Subsystem::Turbine, production);
            sim.demand_profile = vec![(0.0, 20.0)];
            sim.mscv_ordered = [4.0; LOOPS];
        }
        settings.rods.order(CoreOrder::Stop);
        run(&mut sim, &mut pilot, &settings, 2.0, 0.5, |_, _| {});
        let key = pilot.report().key;
        assert!(key.stopping() && key.demand_mw.is_some() && key.shown_demand().is_none(), "la demande n'est plus montrée");
        // Toute la baisse de charge, puis la demande tient sans clignoter malgré les crans de la vanne.
        run(&mut sim, &mut pilot, &settings, 400.0, 0.5, |_, _| {});
        for _ in 0..300 {
            run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
            assert_eq!(pilot.report().key.breakers_to_open, [true; LOOPS], "Production en {production:?}");
        }
        let report = pilot.report();
        assert_eq!(report.key.breakers_to_open, [true; LOOPS], "Production en {production:?}, {:.0} MW", sim.grid_mw());
        assert!(report.key.core_waits_for_breaker && report.key.holds_temp(), "les barres tiennent encore le cœur");
        // En Auto, c'est la première alerte. Production sur OFF, la pression des GV (que plus rien ne tient) passe avant.
        let place = report.alerts.iter().position(|a| a.message.contains("attend le disjoncteur de la turbine 1"));
        let place = place.unwrap_or_else(|| panic!("rappel absent : {:?}", report.alerts));
        assert_eq!(report.alerts[place].level, Level::Warning);
        assert!(place == 0 || production == Mode::Manual, "{:?}", report.alerts);

        // Un disjoncteur ouvert, puis tous : le rappel suit, et disparaît.
        sim.open_breaker(0);
        run(&mut sim, &mut pilot, &settings, 2.0, 0.5, |_, _| {});
        assert_eq!(pilot.report().key.breakers_to_open, [false, true, true]);
        sim.open_breaker(1);
        sim.open_breaker(2);
        run(&mut sim, &mut pilot, &settings, 150.0, 0.5, |_, _| {});
        let key = pilot.report().key;
        assert_eq!((key.core_program, key.breakers_to_open), (Some(CoreProgram::Cooldown), [false; LOOPS]));
        assert!(!key.holds_temp() && key.core_cold_temp > 0.0 && key.shown_demand().is_none());
        assert!(!alert_seen(&pilot, "attend le disjoncteur"));
    }
}

/// Centrale de l'auteur : un seul circuit, une seule turbine couplée, qui produit `demand` MW.
fn producing_with_one_loop(demand: f64) -> (Sim, Settings, Pilot) {
    let mut sim = Sim::cold_unprepared().with_game_cooling();
    sim.demand_profile = vec![(0.0, demand)];
    sim.auto_couple = true;
    let (mut settings, mut pilot) = (all_auto(), Pilot::new());
    sim.player_starts_loop(0);
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    settings.rods.order(CoreOrder::Start);
    run(&mut sim, &mut pilot, &settings, 5400.0, 0.5, |_, _| {});
    assert_eq!(sim.breaker_closed, [true, false, false], "la turbine 1 produit");
    (sim, settings, pilot)
}

#[test]
fn l_alimentation_externe_libere_la_derniere_turbine_et_le_contournement() {
    // Partie du 28/12 à 22h26 : alimentation externe branchée. Une fois le GV à 45 bar, la turbine gardée
    // pour les pompes ne donnait plus rien, l'alimentation externe donnait tout ; le pilote a pourtant
    // refermé le contournement de 90 à 0 % pour elle, jusqu'à ce que le GV passe sous 33 bar.
    let (mut sim, mut settings, mut pilot) = producing_with_one_loop(50.0);
    sim.feeble_under_bar = 50.0;
    settings.rods.order(CoreOrder::Stop);
    let (mut external_since, mut bypass): (Option<f64>, f64) = (None, 0.0);
    while sim.time < 7200.0 {
        run(&mut sim, &mut pilot, &settings, 1.0, 0.5, |_, _| {});
        let program = pilot.report().key.core_program;
        if program == Some(CoreProgram::Shutdown) {
            break;
        }
        if program != Some(CoreProgram::Cooldown) || sim.supplied_by_turbine() {
            continue;
        }
        let since = *external_since.get_or_insert(sim.time);
        if sim.time - since > 2.0 {
            let gv = sim.sg_pressure[0];
            assert_eq!(sim.mscv_ordered[0], 0.0, "la turbine ne prend plus de vapeur, GV à {gv:.0} bar");
            assert!(sim.bypass_ordered[0] >= bypass, "contournement refermé de {bypass:.0} à {:.0} %", sim.bypass_ordered[0]);
        }
        bypass = sim.bypass_ordered[0];
    }
    eprintln!("alimentation externe seule dès {external_since:?} s, contournement à {bypass:.0} % ensuite");
    assert!(external_since.is_some() && bypass > 99.0, "contournement à {bypass:.0} %");
    assert_eq!(sim.blackout_s, 0.0);
}
