//! Pompes primaires réglées par le pilote, face au faux jeu réglé comme la partie de l'auteur
//! ([`super::core_target_tests::one_turbine`]) : une turbine, 350 °C, contournement ouvert à 70 % pompe à 50 %.

use super::core_target_tests::{one_turbine, set_demand};
use super::tests::{run, run_at_speed};
use super::*;
use crate::control::settings::{OperatingProfile, TotalDemandMode};
use crate::control::{LoopState, Mode, Phase, Pilot, Settings, Subsystem, TurbineStep};

#[derive(Debug, Clone, Copy)]
struct Seen {
    temp: (f64, f64),
    bar: (f64, f64),
    level: (f64, f64),
    speed: (f64, f64),
    bypass: f64,
    /// Temps passé sous 95 % de la demande (s).
    short_s: f64,
    /// Fois où la pompe a changé de sens.
    turns: u32,
    rod_moves: u32,
    left_power: bool,
}

/// `seconds` s de jeu à vitesse ×4, avec une ligne toutes les 100 s.
fn watch(name: &str, sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, seconds: f64) -> Seen {
    const DT: f64 = 0.65;
    let mut seen = Seen {
        temp: (1e9, 0.0),
        bar: (1e9, 0.0),
        level: (1e9, 0.0),
        speed: (1e9, 0.0),
        bypass: 0.0,
        short_s: 0.0,
        turns: 0,
        rod_moves: 0,
        left_power: false,
    };
    let widen = |range: (f64, f64), x: f64| (range.0.min(x), range.1.max(x));
    let (mut rods, mut ordered, mut way, mut next) = (sim.rods_ordered, sim.prim_ordered[0], 0.0, 0.0);
    for step in 0..(seconds / DT) as usize {
        run(sim, pilot, settings, DT, DT, |_, _| {});
        let k = pilot.report().key;
        seen.temp = widen(seen.temp, sim.core_temp);
        seen.bar = widen(seen.bar, sim.sg_pressure[0]);
        seen.level = widen(seen.level, sim.sg_liquid[0] / SG_CAPACITY * 100.0);
        seen.speed = widen(seen.speed, sim.prim_speed[0]);
        seen.bypass = sim.bypass[0];
        seen.short_s += if sim.grid_mw() < 0.95 * sim.demand_mw { DT } else { 0.0 };
        let change = sim.prim_ordered[0] - ordered;
        if change != 0.0 {
            seen.turns += u32::from(way * change < 0.0);
            way = change.signum();
            ordered = sim.prim_ordered[0];
        }
        if (sim.rods_ordered - rods).abs() > 1e-6 {
            seen.rod_moves += 1;
            rods = sim.rods_ordered;
        }
        seen.left_power |= step > 10 && k.phase.phase != Phase::Power;
        if step as f64 * DT >= next {
            next += 100.0;
            eprintln!(
                "{name} {:5.0} s : pompe {:.0} % (ordre {:.0}), {:.1} °C (vers {:.0}), GV {:.1} bar {:.0} % (pompe {:.0} %), contournement {:.0} %, admission {:.0} %, {:.0} MW pour {:.0}, CF {:.2}, barres {:.1} · {}",
                step as f64 * DT, sim.prim_speed[0], sim.prim_ordered[0], sim.core_temp, k.core_temp_target, sim.sg_pressure[0],
                sim.sg_liquid[0] / SG_CAPACITY * 100.0, sim.sec_speed[0], sim.bypass[0], sim.mscv[0], sim.grid_mw(), sim.demand_mw,
                sim.gc.factor, sim.rods_pos, line(pilot)
            );
        }
    }
    eprintln!("{name} : {seen:?}, pics {}", sim.gc.peaks);
    seen
}

/// Ce que la carte des pompes dit de la vitesse choisie.
fn line(pilot: &Pilot) -> String {
    let report = pilot.report();
    let card = report.subsystems.iter().find(|s| s.subsystem == Subsystem::Primary).unwrap();
    card.lines.iter().find(|(label, _)| label.french().starts_with("Vitesse automatique")).map_or(String::new(), |(_, text)| text.french().to_string())
}

fn dumping_alert(pilot: &Pilot) -> bool {
    pilot.report().alerts.iter().any(|a| a.message.french().starts_with("Contournement ouvert à"))
}

/// La partie une fois le cœur réglé, pompe tenue à 50 %, puis confiée au pilote dans ce profil.
fn start(demand: f64, profile: OperatingProfile) -> (Sim, Settings, Pilot) {
    let (mut sim, mut settings, mut pilot) = one_turbine(demand);
    // Chez l'auteur, la pompe secondaire du GV tourne à 54 % quand la primaire est à 50 %.
    sim.upgrades.sec_pumps = [1.8; LOOPS];
    settings.primary.auto = false;
    run(&mut sim, &mut pilot, &settings, 400.0, 0.65, |_, _| {});
    settings.primary.auto = true;
    settings.profile = profile;
    (sim, settings, pilot)
}

/// La même, pompe descendue à la vitesse de cette demande.
fn settled(demand: f64, profile: OperatingProfile) -> (Sim, Settings, Pilot) {
    let (mut sim, settings, mut pilot) = start(demand, profile);
    run(&mut sim, &mut pilot, &settings, 2000.0, 0.65, |_, _| {});
    (sim, settings, pilot)
}

#[test]
fn vitesse_fixe_si_la_case_est_decochee() {
    let (mut sim, mut settings, mut pilot) = start(30.0, OperatingProfile::Normal);
    settings.primary.auto = false;
    let seen = watch("fixe", &mut sim, &mut pilot, &settings, 900.0);
    assert_eq!((sim.prim_ordered[0], line(&pilot).as_str()), (50.0, ""));
    assert!(seen.bypass > 55.0 && dumping_alert(&pilot), "comme chez l'auteur : contournement {:.0} %", seen.bypass);
}

#[test]
fn a_faible_demande_la_pompe_ralentit_sans_bouger_le_coeur() {
    let (mut sim, settings, mut pilot) = start(30.0, OperatingProfile::Normal);
    let down = watch("baisse", &mut sim, &mut pilot, &settings, 1100.0);
    let calm = watch("calme", &mut sim, &mut pilot, &settings, 3000.0);
    assert!(calm.speed.1 < 26.0 && calm.speed.0 > 24.0 && calm.turns == 0, "{calm:?}");
    assert!(calm.bypass < 40.0 && !dumping_alert(&pilot), "{calm:?}");
    for seen in [down, calm] {
        assert!(seen.temp.0 > 347.0 && seen.temp.1 < 353.0 && seen.bar.0 > 60.0 && seen.short_s == 0.0, "{seen:?}");
        assert!(seen.level.0 > 58.0 && seen.level.1 < 72.0 && !seen.left_power, "{seen:?}");
    }
    assert!(down.rod_moves < 40 && sim.gc.peaks == 0, "{down:?}");
}

#[test]
fn une_forte_hausse_accelere_la_pompe_sans_retard() {
    let (mut sim, settings, mut pilot) = settled(30.0, OperatingProfile::Normal);
    set_demand(&mut sim, 300.0);
    let up = watch("30 → 300", &mut sim, &mut pilot, &settings, 700.0);
    let (mut plain, mut off, mut other) = start(30.0, OperatingProfile::Normal);
    off.primary.auto = false;
    set_demand(&mut plain, 300.0);
    let fixed = watch("30 → 300, vitesse fixe", &mut plain, &mut other, &off, 300.0);
    assert!(up.short_s < fixed.short_s + 5.0, "la production monte aussi vite qu'à vitesse fixe : {up:?} {fixed:?}");
    assert!(sim.prim_speed[0] > 35.0 && up.turns == 0, "{up:?}");
    assert!(up.temp.0 > 343.0 && up.temp.1 < 356.0 && up.bar.0 > 54.0 && up.level.0 > 50.0, "{up:?}");
    assert!(!up.left_power && sim.gc.peaks == 0);
    // La demande retombe : elle ralentit, une seule fois.
    set_demand(&mut sim, 30.0);
    let back = watch("300 → 30", &mut sim, &mut pilot, &settings, 1500.0);
    assert!(sim.prim_speed[0] < 26.0 && back.turns <= 1 && back.temp.1 < 356.0 && !back.left_power, "{back:?}");
}

#[test]
fn eco_temperature_et_pompe_ne_se_courent_pas_apres() {
    let (mut sim, settings, mut pilot) = settled(30.0, OperatingProfile::Eco);
    let calm = watch("éco, 30 MW", &mut sim, &mut pilot, &settings, 2000.0);
    assert!(calm.temp.0 > 317.0 && calm.temp.1 < 323.0 && calm.speed.1 < 26.0 && calm.turns == 0, "{calm:?}");
    assert!(calm.bypass < 25.0, "{calm:?}");
    set_demand(&mut sim, 200.0);
    let up = watch("éco, 30 → 200", &mut sim, &mut pilot, &settings, 3000.0);
    let after = watch("éco, 200 MW", &mut sim, &mut pilot, &settings, 2000.0);
    assert!(up.short_s < 90.0 && up.bar.0 > 54.0 && up.turns <= 2 && !up.left_power, "{up:?}");
    assert!(after.turns == 0 && after.short_s == 0.0 && after.temp.1 - after.temp.0 < 4.0, "{after:?}");
    assert_eq!(sim.gc.peaks, 0);
}

#[test]
fn puissance_jamais_sous_la_vitesse_reglee() {
    let (mut sim, settings, mut pilot) = start(30.0, OperatingProfile::Power);
    let low = watch("puissance, 30 MW", &mut sim, &mut pilot, &settings, 900.0);
    assert!(low.speed.0 > 49.0 && low.speed.1 < 51.0, "{low:?}");
    set_demand(&mut sim, 370.0);
    let high = watch("puissance, 370 MW", &mut sim, &mut pilot, &settings, 900.0);
    assert!(high.speed.1 > 54.0 && high.turns == 0 && high.temp.1 < 356.0, "{high:?}");
    assert!(high.level.0 > 55.0 && !high.left_power, "le GV garde son eau : {high:?}");
}

#[test]
fn pompe_du_gv_a_fond_la_pompe_primaire_n_accelere_plus() {
    for (sec, floor) in [(1.0, 60.0), (1.2, 40.0)] {
        // Pompe secondaire juste assez grande pour la vapeur du moment, puis pour un peu plus : accélérer viderait le GV.
        let (mut sim, settings, mut pilot) = start(30.0, OperatingProfile::Power);
        sim.upgrades.sec_pumps = [sec; LOOPS];
        set_demand(&mut sim, 390.0);
        let seen = watch(&format!("eau du GV au plus juste, ×{sec}"), &mut sim, &mut pilot, &settings, 1800.0);
        assert!(seen.level.0 > floor && seen.turns <= 1 && !seen.left_power, "{seen:?}");
        assert!(sim.sg_liquid[0] / SG_CAPACITY > 0.6, "{:.0} L à la fin", sim.sg_liquid[0]);
    }
}

#[test]
fn grosse_pompe_gv_deja_au_maximum() {
    // Chez l'auteur le 30/12 : pompe de 1 500 L/min, moitié plus de débit. À 50 %, le GV fait plus de vapeur qu'il n'en
    // sort et sa pression monte ; 140 MW n'en demandent que le quart.
    let (mut sim, mut settings, mut pilot) = start(140.0, OperatingProfile::Normal);
    sim.upgrades.primary_pumps = [0.75; LOOPS];
    settings.primary.auto = false;
    let before = watch("grosse pompe, 50 %", &mut sim, &mut pilot, &settings, 600.0);
    settings.primary.auto = true;
    watch("grosse pompe, baisse", &mut sim, &mut pilot, &settings, 1200.0);
    let after = watch("grosse pompe, réglée", &mut sim, &mut pilot, &settings, 1200.0);
    assert!(before.bar.1 > 68.0 && before.bypass > 60.0, "{before:?}");
    assert!(after.bar.1 < 66.0 && after.bypass < 35.0 && after.turns == 0 && after.short_s == 0.0, "{after:?}");
    assert!(after.temp.0 > 347.0 && after.temp.1 < 353.0 && !dumping_alert(&pilot), "{after:?}");
}

#[test]
fn vitesses_utiles() {
    use crate::control::components::Factors;
    use crate::control::plant::Plant;
    use crate::control::pump_speed::{range, resting};
    // Au plus ce que la tuyauterie laisse passer, au moins 300 L/min (ou 25 %), le minimum réglé et celui du jeu.
    let mut settings = Settings::default();
    let mut plant = Plant { difficulty: Some(1.0), ..Plant::default() };
    let mut with = |capacity: Option<f64>, difficulty: f64| {
        plant.primary[0].capacity = capacity;
        plant.difficulty = Some(difficulty);
        range(0, &plant, &settings.primary)
    };
    assert_eq!(with(Some(1000.0), 1.0), (25.0, 100.0));
    assert_eq!(with(Some(1500.0), 1.0), (20.0, 67.0));
    assert_eq!(with(Some(3000.0), 1.0), (10.0, 34.0));
    assert_eq!(with(Some(4500.0), 1.0), (10.0, 23.0));
    assert_eq!(with(Some(4500.0), 2.0), (12.0, 23.0));
    assert_eq!(with(None, 1.0), (25.0, 100.0));
    // Pompe abîmée à 50 % : elle tourne deux fois moins vite que demandé, et le jeu juge sa vitesse mesurée.
    let mut sim = Sim::new();
    sim.wear.insert(Part::PrimaryPump(0), (50.0, 60.0));
    plant.valves = std::sync::Arc::new(sim.panel());
    let mut worn = |capacity: f64| {
        (plant.primary[0].capacity, plant.difficulty) = (Some(capacity), Some(1.0));
        range(0, &plant, &settings.primary)
    };
    assert_eq!((worn(4500.0), worn(1000.0)), ((20.0, 45.0), (25.0, 100.0)));
    plant.valves = Default::default();
    // Hors production : la vitesse réglée, sauf si la tuyauterie ne passe pas son débit.
    let mut rest = |capacity: f64, set: f64, auto: bool| {
        plant.primary[0].capacity = Some(capacity);
        (settings.primary.speed, settings.primary.auto) = (set, auto);
        resting(0, &plant, &settings, &Factors::default())
    };
    assert_eq!([1000.0, 1500.0, 4500.0].map(|lpm| rest(lpm, 50.0, true)), [50.0, 50.0, 23.0]);
    assert_eq!((rest(4500.0, 15.0, true), rest(4500.0, 50.0, false)), (15.0, 50.0));
}

/// Comme [`start`], avec les pompes de l'auteur du 31/12 : 4 500 L/min, la tuyauterie en passe 1 000. Le faux jeu y donne
/// à 750 L/min la vapeur de [`one_turbine`] à 50 %.
fn start_big(demand: f64, profile: OperatingProfile) -> (Sim, Settings, Pilot) {
    let (mut sim, settings, mut pilot) = start(demand, profile);
    sim.upgrades.primary_pumps = [4.5; LOOPS];
    sim.heat_exchange = 1.0 / 3.0;
    run(&mut sim, &mut pilot, &Settings { primary: fixed_speed(), ..settings.clone() }, 300.0, 0.65, |_, _| {});
    (sim, settings, pilot)
}

fn fixed_speed() -> crate::control::settings::PrimarySettings {
    crate::control::settings::PrimarySettings { auto: false, ..Settings::default().primary }
}

#[test]
fn tres_grosse_pompe_debit_regle_sur_la_vapeur() {
    let (mut sim, settings, mut pilot) = start_big(30.0, OperatingProfile::Normal);
    let before = sim.bypass[0];
    // 50 % ne donnent pas plus que 23 % : elle y descend tout de suite, puis plus bas, en douceur.
    watch("4 500, plus de débit perdu", &mut sim, &mut pilot, &settings, 60.0);
    assert!((22.0..24.0).contains(&sim.prim_speed[0]), "{:.0} %", sim.prim_speed[0]);
    watch("4 500, baisse", &mut sim, &mut pilot, &settings, 900.0);
    let calm = watch("4 500, calme", &mut sim, &mut pilot, &settings, 1000.0);
    assert!(calm.speed.1 < 11.0 && calm.speed.0 > 9.0 && calm.turns == 0, "{calm:?}");
    assert!(before > 65.0 && calm.bypass < before - 25.0 && !dumping_alert(&pilot), "{before:.0} % puis {calm:?}");
    assert!(calm.temp.0 > 347.0 && calm.temp.1 < 353.0 && calm.short_s == 0.0 && !calm.left_power, "{calm:?}");
    set_demand(&mut sim, 300.0);
    let up = watch("4 500, 30 → 300", &mut sim, &mut pilot, &settings, 700.0);
    let (mut plain, off, mut other) = start_big(30.0, OperatingProfile::Normal);
    set_demand(&mut plain, 300.0);
    let fixed = watch("4 500, 30 → 300, vitesse fixe", &mut plain, &mut other, &Settings { primary: fixed_speed(), ..off }, 300.0);
    assert!(up.short_s < fixed.short_s + 5.0, "la production monte aussi vite qu'à 50 % : {up:?} {fixed:?}");
    assert!(up.speed.1 < 23.5 && up.turns <= 1 && !up.left_power, "{up:?}");
    assert!(up.temp.0 > 343.0 && up.temp.1 < 356.0 && up.level.0 > 50.0 && sim.gc.peaks == 0, "{up:?}");
}

#[test]
fn tres_grosse_pompe_profil_puissance_et_demande_totale() {
    // « Jamais sous la vitesse réglée » : jamais sous le débit que passe la tuyauterie.
    let (mut sim, mut settings, mut pilot) = start_big(30.0, OperatingProfile::Power);
    let low = watch("4 500, puissance", &mut sim, &mut pilot, &settings, 900.0);
    assert!((sim.prim_ordered[0] - 23.0).abs() < 0.6 && low.short_s == 0.0 && !low.left_power, "{low:?}");
    settings.turbine.total_demand = TotalDemandMode::Forced;
    let all = watch("4 500, demande totale", &mut sim, &mut pilot, &settings, 900.0);
    assert!((sim.prim_ordered[0] - 23.0).abs() < 0.6 && all.level.0 > 50.0 && !all.left_power, "{all:?}");
}

#[test]
fn tres_grosse_pompe_a_l_arret() {
    // GV du circuit 2 amélioré à fond : sa tuyauterie passe 1 200 L/min.
    let upgrades = Upgrades { primary_pumps: [4.5; LOOPS], primary_pipes: [1.0, 1.2, 1.0], ..Upgrades::default() };
    let mut settings = super::tests::all_auto();
    let mut sim = Sim::cold_shutdown();
    sim.upgrades = upgrades;
    sim.prim_switch = [true; LOOPS];
    let mut pilot = Pilot::new();
    run(&mut sim, &mut pilot, &settings, 120.0, 0.5, |_, _| {});
    assert_eq!(sim.prim_ordered.map(f64::round), [23.0, 27.0, 23.0]);
    assert!(line(&pilot).starts_with("23 % au lieu de 50"), "{}", line(&pilot));
    // Case décochée : le joueur règle lui-même, la vitesse est la sienne.
    settings.primary.auto = false;
    run(&mut sim, &mut pilot, &settings, 60.0, 0.5, |_, _| {});
    assert_eq!(sim.prim_ordered.map(f64::round), [50.0; LOOPS]);
}

#[test]
fn pas_de_baisse_pendant_le_sommeil() {
    let (mut sim, settings, mut pilot) = start(30.0, OperatingProfile::Normal);
    // (Le jeu va à ×20 pendant le sommeil.)
    let mut slowest = f64::MAX;
    run_at_speed(&mut sim, &mut pilot, &settings, 900.0, 0.05, 20.0, |sim| slowest = slowest.min(sim.prim_ordered[0]));
    assert!(slowest > 49.0, "{slowest:.0} % pendant le sommeil");
    run_at_speed(&mut sim, &mut pilot, &settings, 900.0, 0.1, 4.0, |_| {});
    assert!(sim.prim_speed[0] < 26.0, "{:.0} % au réveil", sim.prim_speed[0]);
}

#[test]
fn pilote_relance_turbine_declenchee_puis_pompes_rendues() {
    let (mut sim, settings, _) = settled(30.0, OperatingProfile::Normal);
    // Pilote relancé : la pompe reste où elle est.
    let mut fresh = Pilot::new();
    let again = watch("relancé", &mut sim, &mut fresh, &settings, 500.0);
    assert!(again.speed.1 < 26.0 && again.temp.0 > 347.0 && again.temp.1 < 353.0 && again.short_s == 0.0, "{again:?}");
    assert_eq!(fresh.turbine_step(0), TurbineStep::Loaded);
    // Turbine découplée : la pompe reprend sa vitesse réglée.
    sim.open_breaker(0);
    run(&mut sim, &mut fresh, &settings, 60.0, 0.65, |_, _| {});
    assert!((sim.prim_ordered[0] - 50.0).abs() < 0.6, "ordre {:.0} %", sim.prim_ordered[0]);
}

#[test]
fn demande_totale_pompe_a_sa_vitesse_reglee_au_moins() {
    let (mut sim, mut settings, mut pilot) = settled(30.0, OperatingProfile::Eco);
    settings.turbine.total_demand = TotalDemandMode::Forced;
    let all = watch("demande totale", &mut sim, &mut pilot, &settings, 900.0);
    assert!(sim.prim_speed[0] > 49.0 && all.level.0 > 50.0 && all.temp.1 < 356.0, "{all:?}");
    assert!(sim.grid_mw() > 300.0 && !all.left_power && sim.gc.peaks == 0, "{:.0} MW {all:?}", sim.grid_mw());
}

fn primary_report(pilot: &Pilot) -> crate::control::SubsystemReport {
    pilot.report().subsystems.into_iter().find(|r| r.subsystem == Subsystem::Primary).expect("carte des pompes primaires")
}

/// Partie du 31/12/2026 : deux circuits, dont les pompes primaires neuves sont allumées mais à 0 %. Le jeu les dit
/// arrêtées, et le pilote attendait que le joueur les allume.
fn two_new_pumps(switch: bool) -> (Sim, Pilot, Settings) {
    let mut sim = Sim::cold_shutdown();
    sim.prim_switch[0] = false;
    sim.sec_switch = [false; LOOPS];
    for i in [1, 2] {
        sim.replace_primary_pump(i, switch);
    }
    (sim, Pilot::new(), super::tests::all_auto())
}

#[test]
fn des_pompes_allumees_a_0_repartent_seules() {
    let (mut sim, mut pilot, s) = two_new_pumps(true);
    assert_eq!(crate::control::plant::num(&sim.values(), "COOLANT_CORE_CIRCULATION_PUMP_1_STATUS"), Some(0.0));
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    assert_eq!(sim.prim_ordered[1..], [50.0, 50.0]);
    assert!(sim.prim_speed[1] > 49.0 && sim.prim_speed[2] > 49.0);
    assert_eq!(primary_report(&pilot).state, LoopState::Active);
    assert_eq!(sim.prim_speed[0], 0.0, "celle que le joueur a éteinte reste arrêtée");
}

#[test]
fn une_pompe_eteinte_a_0_est_demandee_au_joueur() {
    let (mut sim, mut pilot, s) = two_new_pumps(false);
    run(&mut sim, &mut pilot, &s, 1.0, 0.5, |_, _| {});
    let LoopState::Waiting(why) = &primary_report(&pilot).state else { panic!("en attente") };
    assert!(why.french().contains("relance les pompes"), "{}", why.french());
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    let LoopState::Waiting(why) = &primary_report(&pilot).state else { panic!("en attente") };
    assert!(why.french().contains("allume celle du circuit"), "{}", why.french());
    assert_eq!(sim.prim_ordered[1..], [1.0, 1.0], "un seul ordre de 1 %, pas de rampe à vide");
    sim.prim_switch[2] = true;
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    assert!(sim.prim_speed[2] > 49.0 && sim.prim_speed[1] == 0.0);
}

/// Pompe remplacée alors que le pilote lui avait déjà donné 50 % : la neuve est à 0 %, il redonne l'ordre.
#[test]
fn une_pompe_remplacee_repart() {
    let (mut sim, mut pilot, s) = two_new_pumps(true);
    run_at_speed(&mut sim, &mut pilot, &s, 120.0, 0.5, 4.0, |_| {});
    assert!(sim.prim_speed[1] > 49.0);
    sim.replace_primary_pump(1, true);
    run_at_speed(&mut sim, &mut pilot, &s, 120.0, 0.5, 4.0, |_| {});
    assert!(sim.prim_speed[1] > 49.0, "{} % demandé", sim.prim_ordered[1]);
}

/// Sur OFF, ou cuve du cœur vidée pour des travaux : le pilote n'envoie rien.
#[test]
fn une_pompe_a_0_reste_au_joueur() {
    let (mut sim, mut pilot, mut s) = two_new_pumps(true);
    s.modes.set(Subsystem::Primary, Mode::Manual);
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    assert_eq!(sim.prim_ordered[1], 0.0);
    let report = primary_report(&pilot);
    let line = report.lines.iter().find(|(l, _)| l.french() == "Pompe primaire 2").expect("sa ligne").1.french();
    assert!(line.contains("même allumée"), "{line}");
    s.modes.set(Subsystem::Primary, Mode::Auto);
    sim.core_water = 10_000.0;
    run(&mut sim, &mut pilot, &s, 60.0, 0.5, |_, _| {});
    assert_eq!(sim.prim_ordered[1], 0.0);
}
