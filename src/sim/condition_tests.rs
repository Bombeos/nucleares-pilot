//! État des composants face au faux jeu : couleurs, conseils et temps restant, sans que le pilote n'arrête rien.

use super::tests::{all_auto, run};
use super::*;
use crate::control::condition::{Grade, ServiceRow};
use crate::control::core_model::CoreModel;
use crate::control::{Level, MaintenanceTarget, Pilot, Settings, Subsystem};

/// Trois circuits en puissance, turbines couplées.
fn producing() -> (Sim, Pilot, Settings) {
    let (mut sim, mut pilot, settings) = (Sim::new(), Pilot::new(), all_auto());
    sim.auto_couple = true;
    sim.demand_profile = vec![(0.0, 500.0)];
    run(&mut sim, &mut pilot, &settings, 600.0, 0.5, |_, _| {});
    (sim, pilot, settings)
}

/// Le tableau, le rapport une fois relu.
fn read(sim: &mut Sim, pilot: &mut Pilot, s: &Settings) -> Vec<ServiceRow> {
    run(sim, pilot, s, 31.0, 0.5, |_, _| {});
    pilot.report().maintenance.rows
}

fn row(rows: &[ServiceRow], part: Part) -> &ServiceRow {
    rows.iter().find(|r| r.part == part).unwrap_or_else(|| panic!("{part:?} absent du tableau"))
}

#[test]
fn les_couleurs_et_les_conseils_suivent_l_usure() {
    let (mut sim, mut pilot, s) = producing();
    let rows = read(&mut sim, &mut pilot, &s);
    assert!(rows.iter().all(|r| r.grade() <= Grade::Serviceable), "{rows:#?}");
    assert_eq!(row(&rows, Part::Core).grade(), Grade::Good);
    assert_eq!(row(&rows, Part::VacuumPump).advice, "rien ne presse, le jeu accepte déjà l'entretien");

    let everything = "toute la centrale";
    for (part, integrity, wear, grade, words) in [
        // Une pompe primaire peut tomber en panne au-dessus de 70 % ; son circuit s'arrête seul.
        (Part::PrimaryPump(1), 100.0, 49.9, Grade::Serviceable, "rien ne presse"),
        (Part::PrimaryPump(1), 100.0, 50.0, Grade::Plan, "prévois une maintenance du circuit 2"),
        (Part::PrimaryPump(1), 100.0, 70.0, Grade::Stop, "mets le circuit 2 en maintenance sans attendre"),
        // La pompe d'un GV n'est jamais arrêtée par une panne.
        (Part::SgPump(1), 100.0, 72.0, Grade::Plan, "circuit 2"),
        (Part::SgPump(1), 100.0, 90.0, Grade::Stop, "circuit 2"),
        // La pompe à vide s'abîme dès 50 %, et se répare en marche.
        (Part::VacuumPump, 100.0, 35.0, Grade::Plan, "la centrale peut rester en marche"),
        (Part::VacuumPump, 100.0, 52.0, Grade::Stop, "fais l'entretien sans attendre, la centrale peut rester en marche"),
        (Part::Ejectors, 100.0, 51.0, Grade::Stop, everything),
        (Part::CirculationPump, 100.0, 60.0, Grade::Plan, everything),
        (Part::Core, 99.0, 9.0, Grade::Good, "un peu abîmé"),
        (Part::Core, 97.0, 9.0, Grade::Plan, everything),
        (Part::Core, 94.0, 9.0, Grade::Stop, everything),
        (Part::Condenser, 89.0, 0.0, Grade::Plan, everything),
        (Part::Turbine(0), 45.0, 20.0, Grade::Stop, "circuit 1"),
        (Part::Heaters, 0.0, 80.0, Grade::Stop, "hors service"),
    ] {
        sim.wear = [(part, (integrity, wear))].into();
        let rows = read(&mut sim, &mut pilot, &s);
        let found = row(&rows, part);
        assert_eq!(found.grade(), grade, "{part:?} {integrity} {wear}");
        assert!(found.advice.contains(words), "{part:?} {integrity} {wear} : {}", found.advice);
        assert_eq!(rows.iter().filter(|r| r.grade() >= Grade::Plan).count(), usize::from(grade >= Grade::Plan), "les autres vont bien");
        // Une alerte pour le rouge seulement, sur l'élément concerné.
        let alerts = pilot.report().alerts;
        let warned = alerts.iter().any(|a| a.level == Level::Warning && a.subsystem == part.subsystem() && a.message.starts_with(found.name.french()));
        assert_eq!(warned, grade == Grade::Stop, "{part:?} : {alerts:?}");
    }
    // Ce ne sont que des conseils.
    assert!(pilot.report().maintenance.job.is_none() && sim.breaker_closed.iter().all(|b| *b) && !sim.scram);
    assert!(Subsystem::ALL.iter().all(|sub| pilot.is_engaged(*sub)));
}

/// Sans autre turbine couplée, un circuit ne s'arrête pas seul.
#[test]
fn le_seul_circuit_qui_produit_demande_l_arret_de_la_centrale() {
    let (mut sim, mut pilot, s) = producing();
    sim.open_breaker(0);
    sim.open_breaker(1);
    sim.auto_couple = false;
    sim.wear = [(Part::Turbine(2), (100.0, 60.0))].into();
    run(&mut sim, &mut pilot, &s, 5.0, 0.5, |_, _| {});
    let rows = pilot.report().maintenance.rows;
    assert_eq!(row(&rows, Part::Turbine(2)).advice, "prévois un arrêt de toute la centrale");
}

/// Pendant la maintenance, le conseil suit : attendre, puis réparer.
#[test]
fn le_conseil_suit_la_maintenance() {
    let (mut sim, mut pilot, mut s) = (Sim::cold_shutdown(), Pilot::new(), all_auto());
    sim.wear = [(Part::PrimaryPump(0), (100.0, 75.0))].into();
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    s.enter_maintenance(MaintenanceTarget::Plant);
    run(&mut sim, &mut pilot, &s, 1.0, 0.5, |_, _| {});
    let rows = pilot.report().maintenance.rows;
    assert!(row(&rows, Part::PrimaryPump(0)).advice.contains("l'arrêt est en cours"), "{}", row(&rows, Part::PrimaryPump(0)).advice);
    run(&mut sim, &mut pilot, &s, 300.0, 0.5, |_, _| {});
    let report = pilot.report();
    let pump = row(&report.maintenance.rows, Part::PrimaryPump(0));
    assert!(report.maintenance.ready && pump.missing.is_none());
    assert!(pump.advice.starts_with("c'est le moment"), "{}", pump.advice);
    assert!(!report.alerts.iter().any(|a| a.message.starts_with("Pompe primaire 1")), "plus d'alerte une fois prête : {:?}", report.alerts);
}

/// Les barres : leur usure vient de la sauvegarde, et dit si elles éteignent le cœur.
#[test]
fn l_usure_des_barres_de_controle() {
    for (onset, grade, words) in [
        (96.46, Grade::Good, "elles éteignent une cellule neuve pendant encore ≈ 6 jours de marche"),
        (98.9, Grade::Plan, "pendant encore ≈ 44 h de marche"),
        // État de 95,2 % : les barres de l'auteur le 29/12/2026.
        (101.0, Grade::Stop, "elles n'éteignent plus le cœur"),
    ] {
        let (mut sim, mut pilot, s) = (Sim::cold_shutdown(), Pilot::new(), all_auto());
        sim.gc.onset = onset;
        sim.save_game(0.0);
        run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
        let rows = pilot.report().maintenance.rows;
        let rods = row(&rows, Part::Rods);
        assert_eq!(rods.grade(), grade, "{onset} : {rods:?}");
        assert!(rods.details.iter().any(|d| d.contains(words)), "{onset} : {:?}", rods.details);
        assert!(rods.details.iter().any(|d| d.contains("sauvegarde, il y a moins d'une heure")), "{onset} : {:?}", rods.details);
        assert_eq!(rods.wear.unwrap().wear, Some(100.0 - sim.rods_state()));
        assert!(rods.estimated);
    }
}

/// Sans sauvegarde de cette partie, le pilote ne devine rien ; des barres changées se voient à la suivante.
#[test]
fn les_barres_attendent_une_sauvegarde_de_la_partie() {
    let (mut sim, mut pilot, s) = (Sim::cold_shutdown(), Pilot::new(), Settings::default());
    let rods = |sim: &mut Sim, pilot: &mut Pilot| row(&read(sim, pilot, &s), Part::Rods).clone();
    let unknown = rods(&mut sim, &mut pilot);
    assert_eq!((unknown.grade(), unknown.wear.unwrap().wear), (Grade::Unknown, None));
    assert!(unknown.details.iter().any(|d| d.contains("enregistre ta partie")), "{:?}", unknown.details);
    // Une autre partie, à la même heure : ses pompes n'ont pas la même usure.
    sim.gc.onset = 101.0;
    sim.wear = (0..3).flat_map(|i| [Part::PrimaryPump(i), Part::SgPump(i)]).map(|pump| (pump, (100.0, 3.21))).collect();
    sim.save_game(0.0);
    sim.wear.clear();
    assert_eq!(rods(&mut sim, &mut pilot).wear.unwrap().wear, None);
    sim.save_game(0.0);
    assert!(rods(&mut sim, &mut pilot).grade() >= Grade::Plan);
    sim.gc.onset = 96.46;
    sim.save_game(0.0);
    assert_eq!(rods(&mut sim, &mut pilot).grade(), Grade::Good);
}

/// Des barres de `state` % dans un cœur à l'arrêt, et le modèle que le pilote en a appris.
fn worn_rods(state: f64) -> (Sim, Pilot) {
    let mut sim = Sim::cold_shutdown();
    sim.gc.onset = 100.0 * 100.0 / (1.04 * state);
    let learned = CoreModel { rod_worth: Some(1.04 * state / 100.0), cells: 1, onset_samples: 639, ..CoreModel::default() };
    (sim, Pilot::new().with_core_model(learned, None))
}

fn rods_warning(pilot: &Pilot) -> bool {
    pilot.report().alerts.iter().any(|a| a.message.starts_with("Barres de contrôle"))
}

/// Partie de l'auteur du 29/12/2026 : cellule remontée, barres sorties, analyse de maintenance faite sans
/// elles, barres neuves posées, partie enregistrée. Le pilote les disait encore à changer.
#[test]
fn des_barres_neuves_ne_sont_plus_signalees() {
    let ((mut sim, mut pilot), s) = (worn_rods(95.2), Settings::default());
    sim.save_game(0.0);
    let worn = row(&read(&mut sim, &mut pilot, &s), Part::Rods).clone();
    assert_eq!(worn.grade(), Grade::Stop, "{worn:?}");
    assert!(rods_warning(&pilot));

    // Cellule remontée : elles sont toujours à changer, avant la prochaine.
    sim.bays[0] = 2;
    let worn = row(&read(&mut sim, &mut pilot, &s), Part::Rods).clone();
    assert_eq!(worn.grade(), Grade::Plan, "{worn:?}");
    assert!(worn.details.iter().any(|d| d.contains("n'éteignent plus une cellule neuve")), "{:?}", worn.details);

    // Le jeu écrit une intégrité de 0 % quand il n'y a pas de barres.
    sim.rods_out = true;
    run(&mut sim, &mut pilot, &s, 5.0 * GAME_MINUTE_S, 0.5, |_, _| {});
    sim.old_report = Some(sim.maintenance_report());
    let none = row(&read(&mut sim, &mut pilot, &s), Part::Rods).clone();
    assert_eq!((none.grade(), none.wear), (Grade::Unknown, None), "{none:?}");

    // Barres neuves : rien ne dit encore leur usure, mais celle des anciennes ne compte plus.
    sim.rods_out = false;
    sim.gc.onset = 96.46;
    run(&mut sim, &mut pilot, &s, 5.0 * GAME_MINUTE_S, 0.5, |_, _| {});
    let new = row(&read(&mut sim, &mut pilot, &s), Part::Rods).clone();
    assert_eq!((new.grade(), new.wear), (Grade::Unknown, None), "{new:?}");
    assert!(new.details.iter().any(|d| d.contains("enregistre ta partie")), "{:?}", new.details);
    assert!(!rods_warning(&pilot));

    // Partie enregistrée : l'usure et l'intégrité en viennent, le rapport d'avant ne compte pas.
    let report_at = (sim.time / GAME_MINUTE_S).floor() - 6.0;
    sim.save_game(report_at);
    let new = row(&read(&mut sim, &mut pilot, &s), Part::Rods).clone();
    assert_eq!((new.grade(), new.wear.unwrap().integrity), (Grade::Good, Some(100.0)), "{new:?}");
    assert_eq!(new.advice, "bon état");

    // Pilote rouvert : il ne les a pas vues changer, le modèle est encore celui des anciennes.
    let mut pilot = worn_rods(95.2).1;
    let new = row(&read(&mut sim, &mut pilot, &s), Part::Rods).clone();
    assert_eq!(new.grade(), Grade::Good, "{new:?}");
    // Même avec une cellule neuve, qu'elles éteignent.
    sim.bays[0] = 1;
    let new = row(&read(&mut sim, &mut pilot, &s), Part::Rods).clone();
    assert_eq!(new.grade(), Grade::Good, "{new:?}");
    assert!(!rods_warning(&pilot));
}

/// D'anciennes barres remises dans le cœur : la sauvegarde suivante le dit.
#[test]
fn des_barres_usees_remises_sont_signalees() {
    let ((mut sim, mut pilot), s) = (worn_rods(100.0), Settings::default());
    sim.mode_shutdown = true;
    sim.save_game(0.0);
    assert_eq!(row(&read(&mut sim, &mut pilot, &s), Part::Rods).grade(), Grade::Good);
    sim.rods_out = true;
    sim.bays[0] = 2;
    read(&mut sim, &mut pilot, &s);
    sim.rods_out = false;
    sim.gc.onset = 101.0;
    run(&mut sim, &mut pilot, &s, 2.0 * GAME_MINUTE_S, 0.5, |_, _| {});
    sim.save_game(0.0);
    let worn = row(&read(&mut sim, &mut pilot, &s), Part::Rods).clone();
    assert_eq!((worn.grade(), worn.advice.french()), (Grade::Plan, "c'est le moment : change-les"), "{worn:?}");
    sim.bays[0] = 1;
    assert_eq!(row(&read(&mut sim, &mut pilot, &s), Part::Rods).grade(), Grade::Stop);
}

/// Sans aucune sauvegarde, le cœur qui reste allumé barres à fond suffit à le savoir.
#[test]
fn un_coeur_allume_barres_a_fond_se_voit_sans_sauvegarde() {
    let (mut sim, mut pilot, s) = (Sim::cold_shutdown(), Pilot::new(), Settings::default());
    let rods = |sim: &mut Sim, pilot: &mut Pilot| {
        run(sim, pilot, &s, 3.0 * GAME_MINUTE_S, 0.5, |_, _| {});
        row(&pilot.report().maintenance.rows, Part::Rods).clone()
    };
    assert_eq!(rods(&mut sim, &mut pilot).grade(), Grade::Unknown);
    sim.gc.onset = 101.0;
    let worn = rods(&mut sim, &mut pilot);
    assert!(sim.game_factor() > 0.0 && sim.saves.is_empty());
    assert_eq!(worn.grade(), Grade::Stop, "{worn:?}");
    assert!(worn.details.iter().any(|d| d.contains("n'éteignent plus le cœur")), "{:?}", worn.details);
    assert!(rods_warning(&pilot));
}

/// Barres abîmées, puis changées : l'intégrité du rapport d'avant n'est plus la leur.
#[test]
fn l_integrite_d_un_vieux_rapport_n_est_pas_celle_des_nouvelles_barres() {
    let (mut sim, mut pilot, s) = (Sim::cold_shutdown(), Pilot::new(), Settings::default());
    sim.wear = [(Part::Rods, (40.0, 0.0))].into();
    sim.old_report = Some(sim.maintenance_report());
    let bent = row(&read(&mut sim, &mut pilot, &s), Part::Rods).clone();
    assert_eq!((bent.grade(), bent.wear.unwrap().integrity), (Grade::Stop, Some(40.0)));
    sim.rods_out = true;
    sim.bays[0] = 2;
    read(&mut sim, &mut pilot, &s);
    sim.rods_out = false;
    sim.wear.clear();
    run(&mut sim, &mut pilot, &s, 2.0 * GAME_MINUTE_S, 0.5, |_, _| {});
    assert_eq!(row(&read(&mut sim, &mut pilot, &s), Part::Rods).grade(), Grade::Unknown);
    // Une nouvelle analyse, ou une sauvegarde, la redonne.
    sim.save_game(0.0);
    assert_eq!(row(&read(&mut sim, &mut pilot, &s), Part::Rods).grade(), Grade::Good);
}

/// Le rapport ne bouge pas entre deux analyses : le pilote dit de quand il date.
#[test]
fn l_age_du_rapport() {
    let (mut sim, mut pilot, s) = (Sim::cold_shutdown(), Pilot::new(), Settings::default());
    sim.time = 30.0 * 60.0 * GAME_MINUTE_S;
    sim.old_report = Some(sim.maintenance_report());
    let mut reading = |sim: &mut Sim| {
        read(sim, &mut pilot, &s);
        let (text, old) = pilot.report().maintenance.reading.expect("un rapport est lu");
        (text.french().to_string(), old)
    };
    assert_eq!(reading(&mut sim), ("Usure relevée par une analyse de maintenance faite avant l'ouverture du pilote.".to_string(), false));
    // La sauvegarde contient ce rapport, et sa date.
    sim.save_game(17.0 * 60.0);
    let (text, old) = reading(&mut sim);
    assert_eq!(text, "Usure relevée par l'analyse de maintenance du jour 0 à 17:00, il y a ≈ 13 h de jeu.");
    assert!(!old);
    sim.saves.clear();
    sim.save_game(5.0 * 60.0);
    assert_eq!(reading(&mut sim), ("Usure relevée par l'analyse de maintenance du jour 0 à 05:00, il y a ≈ 25 h de jeu.".to_string(), true));
    // Une nouvelle analyse, sous nos yeux ; la sauvegarde contient encore l'ancienne.
    sim.wear = (0..3).map(|i| (Part::PrimaryPump(i), (100.0, 31.4 + i as f64))).collect();
    sim.old_report = Some(sim.maintenance_report());
    let (text, old) = reading(&mut sim);
    assert!(text.starts_with("Usure relevée par l'analyse de maintenance du jour 1 à 06:") && text.contains("moins d'une heure") && !old, "{text}");
    // Rapport effacé par le joueur.
    sim.old_report = Some(without_values(&sim.maintenance_report()));
    assert_eq!(reading(&mut sim), ("Le jeu n'a pas encore de rapport de maintenance.".to_string(), true));
}

/// Le même rapport, sans aucune valeur.
fn without_values(report: &str) -> String {
    let mut out = String::new();
    for piece in report.split_inclusive('%') {
        match piece.strip_suffix('%') {
            Some(text) => out += &format!("{}---%", text.trim_end().trim_end_matches(|c: char| c.is_ascii_digit() || c == ',')),
            None => out += piece,
        }
    }
    out
}

/// Le temps qu'il reste vient de la vitesse d'usure, mesurée d'une analyse à l'autre.
#[test]
fn le_temps_restant() {
    let (mut sim, mut pilot, s) = (Sim::cold_shutdown(), Pilot::new(), Settings::default());
    let forecast = |rows: &[ServiceRow], part: Part| {
        row(rows, part).details.iter().map(|d| d.french().to_string()).find(|d| d.contains(" avant ") || d.contains("dépassés"))
    };
    let analyse = |sim: &mut Sim, pump: f64| {
        sim.wear = [(Part::PrimaryPump(0), (100.0, pump)), (Part::SgPump(0), (100.0, pump / 7.0)), (Part::Core, (100.0, 20.0))].into();
        sim.wear.insert(Part::Turbine(0), (100.0, pump.floor()));
        sim.old_report = Some(sim.maintenance_report());
    };
    analyse(&mut sim, 40.0);
    sim.save_game(0.0);
    let rows = read(&mut sim, &mut pilot, &s);
    assert_eq!(forecast(&rows, Part::PrimaryPump(0)), None, "rien n'est encore mesuré");
    // 5 h plus tard, quatre points d'usure de plus : 0,8 % par heure de jeu.
    let hours = |sim: &mut Sim, pilot: &mut Pilot, h: f64| {
        // Le pilote lit le jeu sans arrêt : dix minutes de jeu par lecture.
        for _ in 0..(h * 6.0) as usize {
            sim.time += 10.0 * GAME_MINUTE_S - 1.0;
            run(sim, pilot, &s, 1.0, 0.5, |_, _| {});
        }
    };
    hours(&mut sim, &mut pilot, 5.0);
    analyse(&mut sim, 44.0);
    let rows = read(&mut sim, &mut pilot, &s);
    assert_eq!(forecast(&rows, Part::PrimaryPump(0)).as_deref(), Some("≈ 8 h de jeu avant 50 % d'usure"));
    assert_eq!(forecast(&rows, Part::Core), None, "son usure ne bouge pas");
    // Le rapport vieillit, pas le calcul.
    hours(&mut sim, &mut pilot, 4.0);
    assert_eq!(forecast(&read(&mut sim, &mut pilot, &s), Part::PrimaryPump(0)).as_deref(), Some("≈ 3 h de jeu avant 50 % d'usure"));
    hours(&mut sim, &mut pilot, 5.0);
    let rows = read(&mut sim, &mut pilot, &s);
    assert_eq!(forecast(&rows, Part::PrimaryPump(0)).as_deref(), Some("50 % sans doute dépassés depuis : demande une nouvelle analyse"));
    // Réparée : la mesure recommence.
    analyse(&mut sim, 0.0);
    assert_eq!(forecast(&read(&mut sim, &mut pilot, &s), Part::PrimaryPump(0)), None);
}

/// L'ordre des parties du rapport change d'une partie du jeu à l'autre : le tableau, lui, reste le même.
#[test]
fn l_ordre_du_rapport_ne_change_rien() {
    let mut sim = Sim::new();
    sim.wear = [(Part::Heaters, (100.0, 61.0)), (Part::Bank(1), (88.0, 12.0)), (Part::Ejectors, (100.0, 33.0))].into();
    let expected = crate::control::wear::WearReport::parse(&sim.maintenance_report()).unwrap();
    for shift in 1..25 {
        sim.report_shift = shift;
        assert_eq!(crate::control::wear::WearReport::parse(&sim.maintenance_report()).unwrap(), expected, "décalage de {shift}");
    }
}

/// Une mise à jour du jeu renomme une partie du rapport : le pilote ne dit pas « rien à réparer » de ce qu'il n'a
/// pas lu.
#[test]
fn une_partie_non_reconnue_n_est_pas_dite_en_bon_etat() {
    let (mut sim, mut pilot, s) = producing();
    let whole = sim.maintenance_report();
    sim.old_report = Some(whole.replace(">CONDENSEUR<", ">CONDENSEUR PRINCIPAL<"));
    let rows = read(&mut sim, &mut pilot, &s);
    let condenser = row(&rows, Part::Condenser);
    assert_eq!((condenser.grade(), condenser.wear), (Grade::Unknown, None), "{condenser:?}");
    assert!(condenser.advice.contains("n'a pas reconnu"), "{}", condenser.advice);
    assert_eq!(row(&rows, Part::Core).grade(), Grade::Good);
    let report = pilot.report().maintenance;
    assert_eq!((report.unread, report.filtered), (vec!["CONDENSEUR PRINCIPAL".to_string()], false));
    // Filtre de la tablette : là, ce qui manque n'a rien à réparer.
    let start = whole.find("<b><span style=\"color: yellow;\">POMPE À VIDE").unwrap();
    sim.old_report = Some(whole[start..].to_string());
    let rows = read(&mut sim, &mut pilot, &s);
    assert_eq!(row(&rows, Part::Condenser).advice, "rien à réparer");
    assert!(pilot.report().maintenance.filtered);
}

#[test]
fn les_remarques_du_jeu_et_les_vannes() {
    let (mut sim, mut pilot, s) = producing();
    sim.wear_notes.insert(Part::Alternator(1), "Surcharge électrique".into());
    sim.bad_valves = 2;
    let rows = read(&mut sim, &mut pilot, &s);
    assert_eq!(row(&rows, Part::Alternator(1)).note.as_deref(), Some("Surcharge électrique"));
    assert_eq!(row(&rows, Part::Alternator(0)).note, None);
    assert_eq!(row(&rows, Part::Valves).grade(), Grade::Plan);
    assert!(row(&rows, Part::Valves).advice.contains("2 bloquée(s)"));
}
