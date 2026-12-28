//! Plusieurs cellules de combustible dans le cœur, face au faux jeu : démarrage, puissance, cellule
//! ajoutée en marche, barres absentes ou qui ne suivent pas.

use super::tests::{all_auto, rods_line, run, startup_with, touchy_settings};
use super::*;
use crate::control::{CoreModel, Level, Pilot, Subsystem};

/// Alertes du cœur au moins au niveau donné, en français.
fn rods_alerts(pilot: &Pilot, level: Level) -> Vec<String> {
    pilot
        .report()
        .alerts
        .iter()
        .filter(|a| a.subsystem == Subsystem::Rods && a.level >= level)
        .map(|a| a.message.french().to_string())
        .collect()
}

/// Le même démarrage qu'avec une cellule (voir `demarrage_sans_yoyo_ni_pic_de_puissance`), avec 2, 3 et 9
/// cellules, pareilles ou inégalement usées : le cœur s'allume une fois, chauffe à la vitesse visée,
/// sans pic de puissance, et le modèle appris vaut pour une cellule de plus.
#[test]
fn demarrage_avec_plusieurs_cellules() {
    std::thread::scope(|scope| {
        for fuel in [vec![100.0; 2], vec![95.0, 88.0, 80.0], vec![90.0, 100.0], vec![100.0; 9], vec![97.0, 60.0, 92.0, 75.0, 99.0, 81.0, 70.0]] {
            scope.spawn(move || {
                let mut settings = touchy_settings();
                let mut sim = Sim::cold_touchy_core().with_cells(&fuel);
                let mut pilot = Pilot::new();
                let st = startup_with(&mut pilot, &mut settings, &mut sim, 2400.0);
                let model = pilot.core_model();
                eprintln!(
                    "{fuel:?} : {st:?}\n   allumage appris à {:.2} %, barres {:?}, chaleur {:.3} par particule",
                    model.onset_extraction, model.rod_worth, model.heat.unwrap()
                );
                let target = settings.rods.target_temp;
                assert!(st.lit_at.is_some_and(|t| t < 90.0), "{fuel:?} : cœur allumé à {:?} s", st.lit_at);
                assert!(st.rate_ok_at.is_some_and(|t| t < 160.0), "{fuel:?} : vitesse de chauffe à {:?} s", st.rate_ok_at);
                assert!(st.max_rate_30s < 1.5 * settings.rods.heatup_rate, "{fuel:?} : chauffe à {:.2} °C/s", st.max_rate_30s);
                assert_eq!(st.peaks, 0, "{fuel:?} : pics de puissance");
                assert_eq!(st.flips_heatup, 1, "{fuel:?} : cœur allumé/éteint pendant la montée");
                assert!(st.flips <= 5, "{fuel:?} : cœur allumé/éteint {} fois", st.flips);
                assert!(st.at_target.is_some(), "{fuel:?} : cible pas atteinte ({:.1} °C)", st.end_temp);
                assert!(st.max_temp < target + 5.0, "{fuel:?} : {:.1} °C", st.max_temp);
                assert!(st.reversals <= 40, "{fuel:?} : {} changements de sens des barres", st.reversals);
                assert!(!sim.scram);
                assert!((sim.boron_ppm - 700.0).abs() < 5.0, "{fuel:?} : bore touché ({:.0} ppm)", sim.boron_ppm);
                assert_eq!(rods_alerts(&pilot, Level::Warning), Vec::<String>::new(), "{fuel:?}");
            });
        }
    });
}

/// Une heure de production, demande de 700 à 950 MW, avec 3 et 9 cellules.
#[test]
fn puissance_avec_plusieurs_cellules() {
    std::thread::scope(|scope| {
        for fuel in [vec![95.0, 88.0, 80.0], vec![100.0; 9]] {
            scope.spawn(move || {
                let mut sim = Sim::new().with_cells(&fuel);
                let mut pilot = Pilot::new();
                let settings = all_auto();
                let (mut max_temp, mut worst): (f64, f64) = (0.0, 0.0);
                run(&mut sim, &mut pilot, &settings, 3600.0, 0.5, |sim, t| {
                    max_temp = max_temp.max(sim.core_temp);
                    if [540.0..600.0, 1440.0..1500.0, 2340.0..2400.0, 3540.0..3600.0].iter().any(|r| r.contains(&t)) {
                        worst = worst.max((sim.grid_mw() - sim.demand_mw).abs());
                    }
                });
                eprintln!(
                    "{fuel:?} : {:.1} °C (max {max_temp:.1}), écart {worst:.1} MW, barres {:.1} % sorties, bore {:.0} ppm, {} pics, {} mouvements, {} changements de sens",
                    sim.core_temp, sim.extraction(), sim.boron_ppm, sim.gc.peaks, sim.rod_starts, sim.rod_reversals
                );
                assert!((sim.core_temp - settings.rods.target_temp).abs() < 3.0, "{fuel:?} : {:.1} °C", sim.core_temp);
                assert!(max_temp < settings.safety.alarm_temp, "{fuel:?} : pic à {max_temp:.1} °C");
                assert!(worst < 0.03 * 950.0, "{fuel:?} : écart {worst:.1} MW");
                assert_eq!(sim.gc.peaks, 0, "{fuel:?} : pics de puissance");
                assert!(!sim.scram);
                assert_eq!(rods_alerts(&pilot, Level::Warning), Vec::<String>::new(), "{fuel:?}");
            });
        }
    });
}

/// Le joueur descend une deuxième cellule neuve en pleine puissance, ses barres déjà alignées : la chaleur
/// doublerait une minute de jeu plus tard. Le pilote enfonce les barres avant.
#[test]
fn cellule_ajoutee_en_marche() {
    let mut sim = Sim::new().with_cells(&[90.0]);
    sim.rods_speed = 3.6; // comme dans le jeu
    let mut pilot = Pilot::new();
    let settings = all_auto();
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    let (before, factor) = (sim.extraction(), sim.gc.factor);
    sim.player_adds_cell(1, 100.0, Some(sim.rods_pos));
    sim.more_rods[1].as_mut().unwrap().ordered = sim.rods_ordered;
    let (mut max_temp, mut min_temp, mut max_factor): (f64, f64, f64) = (0.0, 999.0, 0.0);
    run(&mut sim, &mut pilot, &settings, 240.0, 0.5, |sim, _| {
        max_temp = max_temp.max(sim.core_temp);
        min_temp = min_temp.min(sim.core_temp);
        max_factor = max_factor.max(sim.gc.factor);
    });
    eprintln!(
        "barres {before:.1} → {:.1} % sorties, chaleur {factor:.1} → {:.1} (max {max_factor:.1}), cœur de {min_temp:.1} à {max_temp:.1} °C",
        sim.extraction(), sim.gc.factor
    );
    assert!(sim.extraction() < before - 10.0, "barres enfoncées");
    assert!(max_temp < settings.rods.target_temp + 8.0, "{max_temp:.1} °C");
    assert!(max_factor < 1.5 * factor, "{max_factor:.1} pour {factor:.1}");
    assert!((sim.core_temp - settings.rods.target_temp).abs() < 4.0, "{:.1} °C", sim.core_temp);
    assert!(!sim.scram);
}

/// Le joueur remonte une des deux cellules en pleine puissance : il ne reste que la moitié de la chaleur. Le
/// pilote sort les barres doucement, sans pic de puissance ni dépassement de la température visée.
#[test]
fn cellule_retiree_en_marche() {
    let mut sim = Sim::new().with_cells(&[95.0, 90.0]);
    let mut pilot = Pilot::new();
    let settings = all_auto();
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    let before = sim.extraction();
    sim.bays[1] = 2;
    sim.fuel[1] = 0.0;
    let mut max_temp: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |sim, _| max_temp = max_temp.max(sim.core_temp));
    eprintln!("barres {before:.1} → {:.1} % sorties, {:.1} °C (max {max_temp:.1}), {} pics", sim.extraction(), sim.core_temp, sim.gc.peaks);
    assert!(sim.extraction() > before + 10.0, "barres sorties");
    assert!(max_temp < settings.rods.target_temp + 5.0, "{max_temp:.1} °C");
    assert!((sim.core_temp - settings.rods.target_temp).abs() < 5.0, "{:.1} °C", sim.core_temp);
    assert!(!sim.scram);
}

/// Barres de la cellule 2 bloquées en pleine puissance : les autres tiennent la température, et l'alerte le dit.
#[test]
fn barres_d_une_cellule_bloquees() {
    let mut sim = Sim::new().with_cells(&[95.0, 90.0, 100.0]);
    let mut pilot = Pilot::new();
    let settings = all_auto();
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    sim.more_rods[1].as_mut().unwrap().blocked = true;
    let mut max_temp: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 1500.0, 0.5, |sim, _| max_temp = max_temp.max(sim.core_temp));
    let alerts = rods_alerts(&pilot, Level::Warning);
    eprintln!("{:.1} °C (max {max_temp:.1}), banc 2 à {:?}, autres à {:.1} % ; {alerts:?}", sim.core_temp, sim.more_rods[1], sim.rods_pos);
    assert!(max_temp < settings.rods.target_temp + 5.0, "{max_temp:.1} °C");
    assert!((sim.core_temp - settings.rods.target_temp).abs() < 5.0, "{:.1} °C", sim.core_temp);
    assert!(alerts.iter().any(|a| a.contains("cellule 2")), "{alerts:?}");
}

/// Barres neuves posées dans un emplacement vide pendant la marche, encore sorties à fond : la moyenne que
/// donne le jeu bondit, mais les barres qui tiennent la puissance ne bougent pas.
#[test]
fn barres_neuves_posees_en_marche() {
    let mut sim = Sim::new().with_cells(&[90.0]);
    let mut pilot = Pilot::new();
    let settings = all_auto();
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    let before = sim.extraction();
    sim.more_rods[1] = Some(SimRods { pos: 0.0, ordered: 0.0, blocked: false });
    sim.bank_active[1] = false;
    let mut max_temp: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |sim, _| max_temp = max_temp.max(sim.core_temp));
    assert!((sim.extraction() - before).abs() < 5.0, "barres de {before:.1} à {:.1} % sorties", sim.extraction());
    assert!(max_temp < settings.rods.target_temp + 3.0, "{max_temp:.1} °C");
}

/// Banc de la deuxième cellule pas activé par le joueur : ses barres restent au fond, la cellule éteinte,
/// et l'alerte le dit. Le cœur démarre avec la première ; quand le joueur active le banc, la deuxième
/// s'allume sans emballement.
#[test]
fn banc_active_apres_le_demarrage() {
    let mut settings = touchy_settings();
    let mut sim = Sim::cold_touchy_core().with_cells(&[95.0, 100.0]);
    sim.bank_active[1] = false;
    let mut pilot = Pilot::new();
    let st = startup_with(&mut pilot, &mut settings, &mut sim, 1200.0);
    assert!(st.at_target.is_some() || sim.core_temp > 200.0, "le cœur chauffe avec une cellule : {st:?}");
    assert!(sim.more_rods[1].unwrap().pos > 99.0);
    let alerts = rods_alerts(&pilot, Level::Warning);
    assert!(alerts.iter().any(|a| a.contains("cellule 2") && a.contains("ne suivent pas")), "{alerts:?}");
    sim.bank_active[1] = true;
    let (peaks, mut max_temp, mut max_factor) = (sim.gc.peaks, 0.0_f64, 0.0_f64);
    let mut max_rate: f64 = 0.0;
    let mut last = sim.core_temp;
    run(&mut sim, &mut pilot, &settings, 1800.0, 0.5, |sim, _| {
        max_temp = max_temp.max(sim.core_temp);
        max_factor = max_factor.max(sim.gc.factor);
        max_rate = max_rate.max((sim.core_temp - last) / 0.5);
        last = sim.core_temp;
    });
    eprintln!("après activation : {:.1} °C (max {max_temp:.1}), chaleur max {max_factor:.2}, {max_rate:.2} °C/s, {} pics", sim.core_temp, sim.gc.peaks - peaks);
    assert!((sim.more_rods[1].unwrap().pos - sim.rods_pos).abs() < 0.5, "banc 2 à {:?}", sim.more_rods[1]);
    assert!(max_temp < settings.rods.target_temp + 6.0, "{max_temp:.1} °C");
    assert!(max_rate < settings.safety.temp_rate_act, "{max_rate:.2} °C/s");
    assert!(!sim.scram);
    assert_eq!(rods_alerts(&pilot, Level::Warning), Vec::<String>::new());
}

/// Une cellule descendue sans barres : le pilote refuse de démarrer et dit pourquoi ; en marche, il
/// enfonce les autres barres et injecte du bore.
#[test]
fn cellule_sans_barres_de_controle() {
    let mut settings = touchy_settings();
    let mut sim = Sim::cold_touchy_core().with_cells(&[95.0, 100.0]);
    sim.more_rods[1] = None;
    // Elle n'a pas encore réagi.
    sim.fuel_wait[1] = 1e9;
    let mut pilot = Pilot::new();
    let st = startup_with(&mut pilot, &mut settings, &mut sim, 300.0);
    assert_eq!(st.lit_at, None);
    assert_eq!(sim.rods_pos, 100.0, "barres sorties");
    let alerts = rods_alerts(&pilot, Level::Critical);
    assert!(alerts.iter().any(|a| a.contains("Cellule 2") && a.contains("sans barres")), "{alerts:?}");
    let why = rods_line(&pilot, "Avant de sortir les barres");
    assert!(why.contains("cellule 2 sans barres"), "{why}");

    let mut sim = Sim::new().with_cells(&[90.0]);
    let mut pilot = Pilot::new();
    let settings = all_auto();
    run(&mut sim, &mut pilot, &settings, 300.0, 0.5, |_, _| {});
    sim.player_adds_cell(1, 100.0, None);
    let mut max_temp: f64 = 0.0;
    run(&mut sim, &mut pilot, &settings, 900.0, 0.5, |sim, _| max_temp = max_temp.max(sim.core_temp));
    eprintln!("cellule sans barres en marche : {:.1} °C (max {max_temp:.1}), barres {:.1} %, bore {:.0} ppm", sim.core_temp, sim.rods_pos, sim.boron_ppm);
    // Les barres de l'autre cellule absorbent ce qu'elles peuvent de sa chaleur.
    assert!(sim.rods_pos > 85.0, "barres à {:.1} %", sim.rods_pos);
    assert!(max_temp < settings.safety.action_temp, "{max_temp:.1} °C");
    let alerts = rods_alerts(&pilot, Level::Critical);
    assert!(alerts.iter().any(|a| a.contains("Cellule 2") && a.contains("sans barres")), "{alerts:?}");
}

/// Modèle enregistré par une version d'avant les cellules, appris sur une cellule à 87 % : il vaut
/// encore, et l'allumage prévu avec une deuxième cellule neuve est le bon.
#[test]
fn modele_d_avant_les_cellules() {
    let mut sim = Sim::cold_touchy_core().with_cells(&[87.0]);
    let onset = 100.0 - 0.87 * sim.gc.onset;
    let old = CoreModel { onset_extraction: onset, slope_unit: 0.914, rod_worth: None, heat: None, onset_samples: 1, ..CoreModel::default() };
    let mut pilot = Pilot::new().with_core_model(old, None);
    let settings = touchy_settings();
    run(&mut sim, &mut pilot, &settings, 5.0, 0.5, |_, _| {});
    let worth = pilot.core_model().rod_worth.expect("déduit à la première lecture");
    assert!((worth - 100.0 / sim.gc.onset).abs() < 1e-6, "{worth}");
    // Deuxième cellule, descendue barres enfoncées.
    sim.player_adds_cell(1, 100.0, Some(100.0));
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    let mut low = sim.clone();
    let shown = rods_line(&pilot, "Le cœur s'allume à");
    let predicted: f64 = shown.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).find(|t| !t.is_empty()).unwrap().replace(',', ".").parse().unwrap();
    low.set_all_rods(predicted + 0.2);
    assert_eq!(low.game_factor(), 0.0, "{shown}");
    low.set_all_rods(predicted - 0.2);
    assert!(low.game_factor() > 0.0, "{shown}");
}
