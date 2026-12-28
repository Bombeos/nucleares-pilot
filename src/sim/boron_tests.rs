//! Bore, xénon et barres sur la durée, face au faux jeu réglé comme la partie de l'auteur du 28/12/2026 :
//! température stabilisée par le jeu, lois de l'iode et du xénon, combustible qui brûle.

use super::tests::{all_auto, run, startup_with, touchy_settings};
use super::*;
use crate::control::{Pilot, Settings};

/// Une heure de jeu (s du faux jeu).
const HOUR: f64 = 60.0 * GAME_MINUTE_S;

/// La partie de l'auteur : une cellule à 88 %, un réseau qui demande une CORE_FACTOR vers 3,65.
fn partie_28_12(ppm: f64, iodine: f64, xenon: f64) -> (Sim, Settings, Pilot) {
    let mut settings = all_auto();
    settings.rods.target_temp = 303.0;
    let mut sim = Sim::new().with_game_poison(iodine, xenon).with_game_heat();
    sim.demand_profile = vec![(0.0, 150.0)];
    sim.gc.onset = 100.0;
    sim.gc.slope_unit = 1.04;
    sim.fuel[0] = 88.0;
    sim.boron_ppm = ppm;
    let chem = sim.gc.chemistry(ppm, xenon);
    sim.set_all_rods(88.0 - 3.65 / 1.04 / chem);
    sim.gc.factor = 3.65;
    sim.power_th = 3.65 * sim.gc.mw_per_factor;
    (sim, settings, Pilot::new())
}

#[derive(Debug, Default, Clone, Copy)]
struct Trace {
    min_temp: f64,
    max_temp: f64,
    injected: u32,
    diluted: u32,
    ppm_max: f64,
    max_ext: f64,
}

/// Laisse tourner `hours` heures de jeu, avec une ligne toutes les `every` heures.
fn hours(name: &str, sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, hours: f64, every: f64) -> Trace {
    let mut trace = Trace { min_temp: f64::MAX, ..Trace::default() };
    let (start, mut next) = (sim.time, sim.time);
    let (mut dosing, mut filtering) = (false, false);
    run(sim, pilot, settings, hours * HOUR, 1.0, |sim, t| {
        trace.min_temp = trace.min_temp.min(sim.core_temp);
        trace.max_temp = trace.max_temp.max(sim.core_temp);
        trace.ppm_max = trace.ppm_max.max(sim.boron_ppm);
        trace.max_ext = trace.max_ext.max(sim.extraction());
        trace.injected += u32::from(sim.dosage_rate > 0.0 && !dosing);
        trace.diluted += u32::from(sim.filter_speed > 0.0 && !filtering);
        (dosing, filtering) = (sim.dosage_rate > 0.0, sim.filter_speed > 0.0);
        if t >= next {
            next += every * HOUR;
            eprintln!(
                "{name} {:5.1} h : CF {:.2}, iode {:.1}, xénon {:.1}, bore {:.0} ppm, insertion {:.1} %, cœur {:.1} °C, {:.0} MW",
                (t - start) / HOUR, sim.gc.factor, sim.gc.iodine_pct, sim.xenon_pct(), sim.boron_ppm, sim.rods_pos, sim.core_temp, sim.grid_mw()
            );
        }
    });
    trace
}

/// L'ancien réglage : dose fixe, barres dans leur plage idéale, chaleur laissée là où le PID l'a mise.
fn before(settings: &mut Settings) {
    settings.boron.auto_level = false;
    settings.rods.lowest_heat = false;
}

#[test]
fn le_coeur_tient_plus_longtemps_au_xenon() {
    // Allumé à 732 ppm avec un cœur propre, comme le 28/12, pendant quatre jours et demi de jeu.
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let (mut sim, mut settings, mut pilot) = partie_28_12(732.0, 5.0, 0.5);
            before(&mut settings);
            let trace = hours("avant", &mut sim, &mut pilot, &settings, 108.0, 12.0);
            eprintln!("avant : {trace:?}");
            assert!(trace.min_temp < 298.0, "l'ancien réglage perd la température : {:.1} °C", trace.min_temp);
        });
        scope.spawn(|| {
            let (mut sim, settings, mut pilot) = partie_28_12(732.0, 5.0, 0.5);
            let trace = hours("après", &mut sim, &mut pilot, &settings, 108.0, 12.0);
            eprintln!("après : {trace:?}, pics {}", sim.gc.peaks);
            assert!(trace.min_temp > 299.0 && trace.max_temp < 305.0, "cœur {:.1}-{:.1} °C", trace.min_temp, trace.max_temp);
            assert!(sim.rods_pos > 28.0, "il reste {:.1} % d'insertion", sim.rods_pos);
            assert!((1400.0..2100.0).contains(&trace.ppm_max), "bore jusqu'à {:.0} ppm", trace.ppm_max);
            assert_eq!(trace.diluted, 0, "bore ajouté puis retiré");
            assert_eq!(sim.gc.peaks, 0, "pics de puissance");
        });
    });
}

#[test]
fn redemarrage_avec_du_xenon_encore_present() {
    let (mut sim, settings, mut pilot) = partie_28_12(732.0, 40.0, 70.0);
    let trace = hours("xénon", &mut sim, &mut pilot, &settings, 60.0, 6.0);
    eprintln!("{trace:?}");
    assert!(trace.min_temp > 299.0 && trace.max_temp < 305.0, "cœur {:.1}-{:.1} °C", trace.min_temp, trace.max_temp);
    assert!(sim.boron_ppm > 1300.0 && trace.ppm_max < 2100.0, "bore {:.0} ppm", sim.boron_ppm);
    assert!(sim.rods_pos > 35.0, "il reste {:.1} % d'insertion", sim.rods_pos);
    assert_eq!(sim.gc.peaks, 0, "pics de puissance");
}

#[test]
fn bore_deja_au_bon_niveau_pas_d_injection_inutile() {
    // Le défaut du 22/12 : à 20 MW, barres très enfoncées, le pilote injectait sans fin (2 447 ppm).
    let (mut sim, settings, mut pilot) = partie_28_12(1700.0, 40.0, 12.0);
    let trace = hours("calme", &mut sim, &mut pilot, &settings, 30.0, 5.0);
    eprintln!("{trace:?}");
    assert!(trace.injected <= 15 && trace.ppm_max < 2000.0, "{} injections, jusqu'à {:.0} ppm", trace.injected, trace.ppm_max);
}

#[test]
fn dose_avant_l_allumage_puis_demarrage() {
    // Cœur propre, puis arrêté avec du xénon : le pilote prépare sa dose, le cœur s'allume sans pic, et
    // le bore est ensuite ajusté en puissance.
    std::thread::scope(|scope| {
        for (iodine, xenon) in [(0.0, 0.0), (40.0, 60.0)] {
            scope.spawn(move || {
                let mut settings = touchy_settings();
                let mut sim = Sim::cold_touchy_core().with_game_poison(iodine, xenon).with_game_heat();
                sim.boron_ppm = 100.0;
                let mut pilot = Pilot::new();
                run(&mut sim, &mut pilot, &settings, 1200.0, 1.0, |_, _| {});
                let dose = sim.boron_ppm;
                let st = startup_with(&mut pilot, &mut settings, &mut sim, 2400.0);
                eprintln!("iode {iodine}, xénon {xenon} : dose {dose:.0} ppm, {st:?}, bore {:.0} ppm", sim.boron_ppm);
                assert!((900.0..2200.0).contains(&dose), "dose {dose:.0} ppm");
                assert!(st.lit_at.is_some(), "cœur pas allumé");
                assert_eq!(st.peaks, 0, "pics de puissance");
                assert!(st.at_target.is_some(), "cible pas atteinte ({:.1} °C)", st.end_temp);
                assert!(st.max_temp < settings.rods.target_temp + 5.0, "{:.1} °C", st.max_temp);
            });
        }
    });
}
