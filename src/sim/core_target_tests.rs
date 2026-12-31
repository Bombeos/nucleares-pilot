//! Profils de fonctionnement : température du cœur adaptée à la vapeur que prennent les turbines, face au faux jeu réglé comme la partie
//! de l'auteur du 30/12/2026 : une turbine, 350 °C, pompe primaire à 50 %, contournement ouvert à 70 %.

use super::tests::{all_auto, relaunched, run, run_at_speed};
use super::*;
use crate::control::settings::{OperatingProfile, StartupProfile, TotalDemandMode};
use crate::control::{CoreOrder, Phase, Pilot, Settings, Subsystem, TurbineStep};

/// Le circuit 1 seul en service, à 350 °C et 65 bar. Vapeur du GV et MW par % d'admission comme dans ses
/// journaux : à 350 °C, le GV remplit 75 % d'ouverture, et 1 % d'admission donne ≈ 6 MW.
pub(super) fn one_turbine(demand: f64) -> (Sim, Settings, Pilot) {
    let mut settings = all_auto();
    settings.rods.target_temp = 350.0;
    settings.turbine.in_service = [true, false, false];
    // Pompe tenue à 50 % : la température seule ([`super::pump_speed_tests`] pour les deux).
    settings.primary.auto = false;
    let mut sim = Sim::new().with_game_poison(66.0, 64.0);
    sim.demand_profile = vec![(0.0, demand)];
    sim.upgrades.primary_pumps = [0.5; LOOPS];
    for i in 1..LOOPS {
        sim.open_breaker(i);
        sim.prim_switch[i] = false;
        sim.sec_switch[i] = false;
        sim.prim_speed[i] = 0.0;
        sim.sec_speed[i] = 0.0;
        sim.mscv[i] = 0.0;
        sim.mscv_ordered[i] = 0.0;
        sim.bypass[i] = 0.0;
        sim.bypass_ordered[i] = 0.0;
        sim.rpm[i] = 0.0;
        sim.torque[i] = 0.0;
        sim.sg_pressure[i] = 1.0;
    }
    sim.bypass_rate = 1.25;
    sim.sg_outlet_max[0] = 1160.0;
    sim.bypass_k[0] = 17.8;
    sim.mscv_k[0] = 17.8;
    sim.bypass = [70.0, 0.0, 0.0];
    sim.bypass_ordered = sim.bypass;
    sim.mscv = [5.0, 0.0, 0.0];
    sim.mscv_ordered = sim.mscv;
    sim.sg_pressure[0] = 65.0;
    sim.set_core_temp(350.0);
    sim = sim.with_game_heat().with_game_readings(4.0);
    sim.gc.onset = 100.0;
    sim.gc.slope_unit = 1.04;
    sim.fuel[0] = 88.0;
    sim.boron_ppm = 1500.0;
    let chem = sim.gc.chemistry(1500.0, 64.0);
    sim.set_all_rods(88.0 - 3.9 / 1.04 / chem);
    sim.gc.factor = 3.9;
    sim.power_th = 3.9 * sim.gc.mw_per_factor;
    (sim, settings, Pilot::new())
}

#[derive(Debug, Clone, Copy)]
struct Seen {
    temp: (f64, f64),
    bar: (f64, f64),
    bypass: f64,
    /// Temps passé sous 95 % de la demande (s).
    short_s: f64,
    moves: u32,
    travel: f64,
    left_power: bool,
}

/// `seconds` s de jeu à vitesse ×4, avec une ligne toutes les 100 s.
fn watch(name: &str, sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, seconds: f64) -> Seen {
    const DT: f64 = 0.65;
    let mut seen = Seen { temp: (1e9, 0.0), bar: (1e9, 0.0), bypass: 0.0, short_s: 0.0, moves: 0, travel: 0.0, left_power: false };
    let (mut last, mut next) = (sim.rods_ordered, 0.0);
    let steps = (seconds / DT) as usize;
    for step in 0..steps {
        run(sim, pilot, settings, DT, DT, |_, _| {});
        let k = pilot.report().key;
        let widen = |range: (f64, f64), x: f64| (range.0.min(x), range.1.max(x));
        seen.temp = widen(seen.temp, sim.core_temp);
        seen.bar = widen(seen.bar, sim.sg_pressure[0]);
        seen.bypass = sim.bypass[0];
        seen.short_s += if sim.grid_mw() < 0.95 * sim.demand_mw { DT } else { 0.0 };
        if (sim.rods_ordered - last).abs() > 1e-6 {
            seen.moves += 1;
            seen.travel += (sim.rods_ordered - last).abs();
            last = sim.rods_ordered;
        }
        if step > 10 {
            seen.left_power |= k.phase.phase != Phase::Power;
        }
        if step as f64 * DT >= next {
            next += 100.0;
            eprintln!(
                "{name} {:5.0} s : {:.1} °C (vers {:.0}, dû {:.0}), GV {:.1} bar, contournement {:.0} %, admission {:.0} %, {:.0} MW pour {:.0}, CF {:.2}, bore {:.0}, barres {:.1}, {} mouvements · {}",
                step as f64 * DT, sim.core_temp, k.core_temp_target, k.core_temp_due, sim.sg_pressure[0], sim.bypass[0], sim.mscv[0], sim.grid_mw(),
                sim.demand_mw, sim.gc.factor, sim.boron_ppm, sim.rods_pos, seen.moves, line(pilot)
            );
        }
    }
    seen
}

/// Ce que la carte du cœur dit de la température adaptée.
fn line(pilot: &Pilot) -> String {
    let report = pilot.report();
    let rods = report.subsystems.iter().find(|s| s.subsystem == Subsystem::Rods).unwrap();
    rods.lines.iter().find(|(label, _)| label.french() == "Température adaptée").map_or(String::new(), |(_, text)| text.french().to_string())
}

fn dumping_alert(pilot: &Pilot) -> bool {
    pilot.report().alerts.iter().any(|a| a.message.french().starts_with("Contournement ouvert à"))
}

/// La même partie, une fois le cœur réglé par le pilote, profil Normal.
fn settled(demand: f64) -> (Sim, Settings, Pilot) {
    let (mut sim, settings, mut pilot) = one_turbine(demand);
    run(&mut sim, &mut pilot, &settings, 400.0, 0.65, |_, _| {});
    (sim, settings, pilot)
}

/// La même, profil Éco, cœur descendu à la température de cette demande.
fn adapted(demand: f64) -> (Sim, Settings, Pilot) {
    let (mut sim, mut settings, mut pilot) = settled(demand);
    settings.profile = OperatingProfile::Eco;
    run(&mut sim, &mut pilot, &settings, 1500.0, 0.65, |_, _| {});
    (sim, settings, pilot)
}

pub(super) fn set_demand(sim: &mut Sim, mw: f64) {
    sim.demand_profile = vec![(0.0, mw)];
}

#[test]
fn profil_normal_rien_ne_change() {
    let (mut sim, settings, mut pilot) = settled(30.0);
    assert_eq!(settings.profile, OperatingProfile::Normal, "profil par défaut");
    let seen = watch("sans", &mut sim, &mut pilot, &settings, 900.0);
    eprintln!("{seen:?}");
    assert!(seen.temp.0 > 347.0 && seen.temp.1 < 352.0, "{seen:?}");
    assert!(seen.bypass > 55.0 && dumping_alert(&pilot), "comme chez l'auteur : contournement {:.0} %", seen.bypass);
    assert_eq!(line(&pilot), "");
}

#[test]
fn a_faible_demande_le_coeur_descend_et_le_contournement_se_referme() {
    let (mut sim, mut settings, mut pilot) = settled(30.0);
    settings.profile = OperatingProfile::Eco;
    let down = watch("descente", &mut sim, &mut pilot, &settings, 1100.0);
    let calm = watch("calme", &mut sim, &mut pilot, &settings, 3000.0);
    eprintln!("{down:?}\n{calm:?}, pics {}", sim.gc.peaks);
    assert!(calm.temp.0 > 318.0 && calm.temp.1 < 322.0, "{calm:?}");
    assert!(calm.bypass < 45.0 && !dumping_alert(&pilot), "contournement 70 % à 350 °C : {calm:?}");
    assert!(down.short_s < 5.0 && calm.short_s == 0.0 && calm.bar.0 > 60.0, "la turbine garde sa vapeur : {down:?} {calm:?}");
    assert!(!down.left_power && !calm.left_power && sim.gc.peaks == 0);
    assert_eq!(pilot.turbine_step(0), TurbineStep::Loaded);
}

/// La demande passe à `to` MW : le contournement cède d'abord, puis le cœur se réchauffe juste ce qu'il faut.
fn demand_rises(from: f64, to: f64, temp: (f64, f64)) {
    let (mut sim, settings, mut pilot) = adapted(from);
    set_demand(&mut sim, to);
    let up = watch(&format!("{from} → {to}"), &mut sim, &mut pilot, &settings, 700.0);
    let (mut plain, off, mut other) = settled(from);
    set_demand(&mut plain, to);
    let fixed = watch(&format!("{from} → {to}, sans"), &mut plain, &mut other, &off, 300.0);
    eprintln!("{from} → {to} : {up:?}, pics {}\n  sans : {fixed:?}", sim.gc.peaks);
    assert!(up.short_s < fixed.short_s + 5.0, "la production monte aussi vite qu'à 350 °C : {up:?} {fixed:?}");
    assert!(sim.core_temp > temp.0 && sim.core_temp < temp.1 && up.temp.1 < temp.1, "{up:?}");
    assert!(up.bar.0 > 55.0 && up.bypass < 45.0 && !dumping_alert(&pilot), "{up:?}");
    assert!(!up.left_power && sim.gc.peaks == 0);
}

#[test]
fn une_petite_hausse_ne_fait_pas_bouger_le_coeur() {
    demand_rises(30.0, 60.0, (318.0, 322.0));
}

#[test]
fn une_forte_hausse_rechauffe_le_coeur_sans_retard() {
    demand_rises(30.0, 300.0, (328.0, 342.0));
}

#[test]
fn condenseur_trop_chaud_moins_de_vapeur() {
    // Réserve de vapeur : le contournement. Condenseur trop chaud (pompe de circulation presque sans effet) :
    // il n'en reçoit plus.
    let (mut sim, mut settings, mut pilot) = settled(30.0);
    settings.profile = OperatingProfile::Eco;
    settings.rods.eco_lowest_temp = 280.0;
    let normal = watch("condenseur normal", &mut sim, &mut pilot, &settings, 1100.0);
    sim.upgrades.circulation_pump = 0.02;
    let hot = watch("condenseur chaud", &mut sim, &mut pilot, &settings, 1100.0);
    eprintln!("{normal:?}\n{hot:?}, condenseur {:.1} °C · {}", sim.cond_temp, line(&pilot));
    assert!(sim.cond_temp > settings.condenser.temp_target + 10.0, "essai sans effet : {:.1} °C", sim.cond_temp);
    assert!(hot.bypass < normal.bypass - 4.0 && hot.short_s == 0.0 && hot.bar.0 > 60.0, "{normal:?} {hot:?}");
    assert!(line(&pilot).contains("condenseur est trop chaud"), "{}", line(&pilot));
}

#[test]
fn pas_de_descente_pendant_le_sommeil() {
    let (mut sim, mut settings, mut pilot) = settled(30.0);
    settings.profile = OperatingProfile::Eco;
    // (Le jeu va à ×20 pendant le sommeil.)
    let mut coldest = f64::MAX;
    run_at_speed(&mut sim, &mut pilot, &settings, 900.0, 0.05, 20.0, |sim| coldest = coldest.min(sim.core_temp));
    assert!(coldest > 348.0, "{coldest:.1} °C pendant le sommeil");
    run_at_speed(&mut sim, &mut pilot, &settings, 900.0, 0.1, 4.0, |_| {});
    assert!((sim.core_temp - 320.0).abs() < 2.0, "{:.1} °C au réveil", sim.core_temp);
}

#[test]
fn pilote_relance_puis_retour_au_profil_normal() {
    let (mut sim, settings, _) = adapted(30.0);
    // Pilote relancé : le cœur reste où il est.
    let mut fresh = Pilot::new();
    let again = watch("relancé", &mut sim, &mut fresh, &settings, 500.0);
    assert!(again.temp.0 > 318.0 && again.temp.1 < 323.0 && !again.left_power && again.short_s == 0.0, "{again:?}");
    // Profil Normal : il remonte à la température réglée, sans se croire au démarrage.
    let mut off = settings.clone();
    off.profile = OperatingProfile::Normal;
    let back = watch("retour à Normal", &mut sim, &mut fresh, &off, 700.0);
    eprintln!("{again:?}\n{back:?}, pics {}", sim.gc.peaks);
    assert!((sim.core_temp - 350.0).abs() < 2.0 && back.temp.1 < 354.0, "{back:?}");
    assert!(!back.left_power && back.short_s == 0.0 && sim.gc.peaks == 0, "{back:?}");
}

#[test]
fn demande_totale_coeur_a_la_temperature_reglee() {
    let (mut sim, mut settings, mut pilot) = adapted(30.0);
    settings.turbine.total_demand = TotalDemandMode::Forced;
    let all = watch("demande totale", &mut sim, &mut pilot, &settings, 900.0);
    eprintln!("{all:?}, {:.0} MW, pics {}", sim.grid_mw(), sim.gc.peaks);
    assert!((sim.core_temp - 350.0).abs() < 3.0 && all.temp.1 < 356.0, "{all:?}");
    assert!(sim.grid_mw() > 300.0 && !all.left_power && sim.gc.peaks == 0, "{:.0} MW {all:?}", sim.grid_mw());
}

/// Trois turbines en charge, 253 MW, cœur à 310 °C : la partie d'un joueur (Discord, 30/12/2026, version 0.1.17). Il
/// monte la cible à 360 °C ; le pilote annonçait une baisse et déchargeait les turbines jusqu'à 37 MW.
fn target_raised() -> (Sim, Settings, Pilot) {
    let (mut sim, mut settings, mut pilot) = (Sim::new(), all_auto(), Pilot::new());
    sim.demand_profile = vec![(0.0, 253.0)];
    run(&mut sim, &mut pilot, &settings, 600.0, 0.5, |_, _| {});
    assert!(pilot.report().key.phase.stable && sim.grid_mw() > 250.0);
    settings.rods.target_temp = 360.0;
    (sim, settings, pilot)
}

/// `seconds` s de jeu, toujours en puissance ; la production la plus basse (MW) et le temps passé sous 95 % de la demande (s).
fn stays_in_power(name: &str, sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, seconds: f64) -> (f64, f64) {
    let (mut least, mut short_s) = (f64::MAX, 0.0);
    for second in 0..seconds as usize {
        run(sim, pilot, settings, 1.0, 0.5, |_, _| {});
        let phase = pilot.report().key.phase;
        assert_eq!(phase.phase, Phase::Power, "{name}, {second} s : {:.1} °C, {:.0} MW, {}", sim.core_temp, sim.grid_mw(), phase.detail.french());
        least = least.min(sim.grid_mw());
        short_s += if sim.grid_mw() < 0.95 * sim.demand_mw { 1.0 } else { 0.0 };
    }
    eprintln!("{name} : {:.1} °C, au plus bas {least:.0} MW, {short_s:.0} s sous 95 % de la demande", sim.core_temp);
    (least, short_s)
}

#[test]
fn cible_montee_en_production_ce_n_est_pas_une_baisse() {
    let (mut sim, settings, mut pilot) = target_raised();
    let before = sim.core_temp;
    let (least, short_s) = stays_in_power("cible montée", &mut sim, &mut pilot, &settings, 600.0);
    assert!(sim.core_temp > before + 30.0, "le cœur monte vers sa cible : {:.1} °C", sim.core_temp);
    // (À 340 °C, le contournement du faux jeu prend un moment la vapeur des turbines.)
    assert!(least > 150.0 && short_s < 60.0, "{least:.0} MW, {short_s:.0} s");
}

#[test]
fn cible_montee_puis_pilote_mis_a_jour() {
    let (mut sim, settings, mut pilot) = target_raised();
    stays_in_power("avant la mise à jour", &mut sim, &mut pilot, &settings, 20.0);
    let (mut pilot, settings) = relaunched(&mut pilot, &mut sim, &settings);
    let (least, short_s) = stays_in_power("après la mise à jour", &mut sim, &mut pilot, &settings, 600.0);
    assert!(least > 150.0 && short_s < 60.0, "{least:.0} MW, {short_s:.0} s");
}

#[test]
fn cible_montee_puis_pilote_rouvert() {
    // Pilote fermé puis rouvert : aucun relais, seulement les mesures.
    let (mut sim, settings, _) = target_raised();
    let (least, short_s) = stays_in_power("rouvert", &mut sim, &mut Pilot::new(), &settings, 600.0);
    assert!(least > 150.0 && short_s < 120.0, "{least:.0} MW, {short_s:.0} s");
}

#[test]
fn cible_montee_et_temperature_illisible_un_moment() {
    let (mut sim, settings, mut pilot) = target_raised();
    stays_in_power("avant la coupure", &mut sim, &mut pilot, &settings, 20.0);
    let mut values = sim.values();
    values.remove("CORE_TEMP");
    pilot.step(&values, &settings, 0.5);
    assert_eq!(pilot.report().key.phase.phase, Phase::Unknown);
    let (least, short_s) = stays_in_power("après la coupure", &mut sim, &mut pilot, &settings, 600.0);
    assert!(least > 150.0 && short_s < 60.0, "{least:.0} MW, {short_s:.0} s");
}

#[test]
fn profil_eco_qui_monte_seul_ce_n_est_pas_une_baisse() {
    // La plus forte montée que le profil Éco décide seul : cœur descendu à 290 °C, puis Demande totale à 350 °C ;
    // pilote mis à jour en route.
    let (mut sim, mut settings, mut pilot) = settled(30.0);
    settings.profile = OperatingProfile::Eco;
    settings.rods.eco_lowest_temp = 290.0;
    run(&mut sim, &mut pilot, &settings, 1500.0, 0.65, |_, _| {});
    assert!(sim.core_temp < 305.0, "{:.1} °C", sim.core_temp);
    settings.turbine.total_demand = TotalDemandMode::Forced;
    let start = watch("éco, demande totale", &mut sim, &mut pilot, &settings, 40.0);
    let key = pilot.report().key;
    assert!(key.core_temp_target - sim.core_temp > 30.0 && !start.left_power, "{:.0} °C visés, {start:?}", key.core_temp_target);
    let (mut pilot, settings) = relaunched(&mut pilot, &mut sim, &settings);
    let after = watch("éco, mis à jour", &mut sim, &mut pilot, &settings, 900.0);
    assert!(!after.left_power && (sim.core_temp - 350.0).abs() < 4.0 && sim.grid_mw() > 300.0, "{:.0} MW, {after:?}", sim.grid_mw());
}

#[test]
fn profil_eco_temperature_maximale_montee() {
    // En Éco, la température réglée est un maximum : la monter ne change rien à elle seule.
    let (mut sim, mut settings, mut pilot) = adapted(30.0);
    settings.rods.target_temp = 360.0;
    let seen = watch("éco, maximum monté", &mut sim, &mut pilot, &settings, 900.0);
    assert!(!seen.left_power && seen.short_s == 0.0 && seen.temp.1 < 330.0, "{seen:?}");
}

/// Démarrage à froid de la partie de l'auteur du 31/12/2026 : circuits 2 et 3, pompes primaires de 4 500 L/min, 1 600 ppm, profil de
/// démarrage Rapide. Le joueur couple dès la synchro.
fn cold_start(profile: OperatingProfile, demand: f64) -> (Sim, Settings, Pilot) {
    let (warm, mut settings, _) = one_turbine(demand);
    settings.primary.auto = true;
    settings.turbine.in_service = [false, true, true];
    settings.rods.startup_profile = StartupProfile::Fast;
    settings.profile = profile;
    let mut sim = Sim::cold_shutdown();
    sim.demand_profile = vec![(0.0, demand)];
    sim.upgrades.primary_pumps = [4.5; LOOPS];
    sim.upgrades.sec_pumps = [1.8; LOOPS];
    sim.bypass_rate = 1.25;
    sim.auto_couple = true;
    (sim.prim_switch[0], sim.sec_switch[0], sim.prim_speed[0]) = (false, false, 0.0);
    sim.heat_exchange = 1.0 / 3.0;
    for i in 1..LOOPS {
        (sim.sg_outlet_max[i], sim.bypass_k[i], sim.mscv_k[i]) = (warm.sg_outlet_max[0], warm.bypass_k[0], warm.mscv_k[0]);
    }
    sim = sim.with_game_poison(0.0, 0.0).with_game_heat().with_game_readings(4.0);
    (sim.gc.onset, sim.gc.slope_unit) = (warm.gc.onset, warm.gc.slope_unit);
    sim.boron_ppm = 1600.0;
    (sim, settings, Pilot::new())
}

#[derive(Debug, Default)]
struct Start {
    /// Première turbine couplée, puis demande atteinte (s après l'ordre de démarrage).
    coupled: Option<f64>,
    met: Option<f64>,
    hottest: f64,
    highest_bar: f64,
    vents: u32,
    peaks: u32,
    /// Le pilote a cru à une baisse.
    lowering: bool,
}

fn start_up(name: &str, sim: &mut Sim, pilot: &mut Pilot, settings: &mut Settings, seconds: f64) -> Start {
    run(sim, pilot, settings, 60.0, 0.5, |_, _| {});
    settings.rods.order(CoreOrder::Start);
    follow_start(name, sim, pilot, settings, seconds)
}

fn follow_start(name: &str, sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, seconds: f64) -> Start {
    const DT: f64 = 0.5;
    let (mut seen, mut vents, mut next) = (Start::default(), sim.sg_vent, 0.0);
    for step in 0..(seconds / DT) as usize {
        let t = step as f64 * DT;
        run(sim, pilot, settings, DT, DT, |_, _| {});
        seen.hottest = seen.hottest.max(sim.core_temp);
        seen.highest_bar = sim.sg_pressure.iter().copied().fold(seen.highest_bar, f64::max);
        seen.vents += (0..LOOPS).filter(|&i| sim.sg_vent[i] && !vents[i]).count() as u32;
        vents = sim.sg_vent;
        seen.lowering |= pilot.report().key.phase.phase == Phase::Lowering;
        if sim.breaker_closed.contains(&true) {
            seen.coupled.get_or_insert(t);
        }
        if sim.grid_mw() > 0.95 * sim.demand_mw {
            seen.met.get_or_insert(t);
        }
        if t >= next {
            next += 60.0;
            let k = pilot.report().key;
            eprintln!(
                "{name} {t:5.0} s : {:?} {:.1} °C (vers {:.0}, dû {:.0}), GV {:.0}/{:.0} bar, pompe {:.0} %, contournement {:.0}/{:.0} %, admission {:.0}/{:.0} %, {:.0} tr/min, {:.0} MW pour {:.0}, CF {:.2} · {}",
                k.phase.phase, sim.core_temp, k.core_temp_target, k.core_temp_due, sim.sg_pressure[1], sim.sg_pressure[2], sim.prim_speed[1], sim.bypass[1],
                sim.bypass[2], sim.mscv[1], sim.mscv[2], sim.rpm[1], sim.grid_mw(), sim.demand_mw, sim.gc.factor, line(pilot)
            );
        }
    }
    seen.peaks = sim.gc.peaks;
    eprintln!("{name} : {seen:?}");
    seen
}

#[test]
fn eco_demarre_a_320_sans_ouvrir_l_event_des_gv() {
    // Un peu plus de vapeur que chez l'auteur : à 350 °C, l'évent s'ouvre dans le faux jeu aussi.
    let start = |profile| {
        let (mut sim, mut settings, mut pilot) = cold_start(profile, 158.0);
        sim.heat_exchange *= 1.4;
        start_up(&format!("{profile:?}, 158 MW"), &mut sim, &mut pilot, &mut settings, 1500.0)
    };
    let (eco, normal) = std::thread::scope(|s| {
        let normal = s.spawn(|| start(OperatingProfile::Normal));
        (start(OperatingProfile::Eco), normal.join().unwrap())
    });
    assert!(normal.vents > 0 && normal.hottest > 348.0, "essai sans effet : {normal:?}");
    assert!(eco.vents == 0 && eco.highest_bar < 72.0 && eco.hottest < 323.0, "{eco:?}");
    assert!(eco.met.is_some() && !eco.lowering && eco.peaks == 0, "{eco:?}");
}

#[test]
fn eco_demarre_a_320_puis_monte_pour_une_forte_demande() {
    let start = |profile| {
        let (mut sim, mut settings, mut pilot) = cold_start(profile, 700.0);
        let seen = start_up(&format!("{profile:?}, 700 MW"), &mut sim, &mut pilot, &mut settings, 1300.0);
        (seen, sim.core_temp, sim.grid_mw())
    };
    let ((eco, temp, mw), (normal, ..)) = std::thread::scope(|s| {
        let normal = s.spawn(|| start(OperatingProfile::Normal));
        (start(OperatingProfile::Eco), normal.join().unwrap())
    });
    assert!(temp > 324.0 && temp < 345.0 && mw > 690.0, "{temp:.1} °C, {mw:.0} MW");
    let (met, usual) = (eco.met.expect("demande atteinte"), normal.met.expect("demande atteinte à 350 °C"));
    assert!(met < usual + 10.0, "aussi vite qu'à 350 °C : {met:.0} s pour {usual:.0} s");
    assert!(!eco.lowering && eco.vents == 0 && eco.peaks == 0, "{eco:?}");
}

#[test]
fn eco_minimum_trop_froid_pour_lancer_les_turbines() {
    // 250 °C : les GV restent sous les 50 bar qu'il faut aux turbines. Le cœur monte jusque-là, pas plus.
    let (mut sim, mut settings, mut pilot) = cold_start(OperatingProfile::Eco, 158.0);
    settings.rods.eco_lowest_temp = 250.0;
    let seen = start_up("Éco, 250 °C", &mut sim, &mut pilot, &mut settings, 1500.0);
    assert!(seen.met.is_some() && seen.hottest < 325.0 && !seen.lowering, "{seen:?}");
}

#[test]
fn changer_de_profil_pendant_le_demarrage() {
    let (mut sim, mut settings, mut pilot) = cold_start(OperatingProfile::Normal, 158.0);
    let hot = start_up("Normal", &mut sim, &mut pilot, &mut settings, 560.0);
    assert!(hot.coupled.is_none() && sim.core_temp > 345.0, "{:.1} °C, {hot:?}", sim.core_temp);
    // Éco avant le couplage : rien ne prend la vapeur, le cœur descend sans attendre. Pilote mis à jour en route.
    settings.profile = OperatingProfile::Eco;
    let down = follow_start("puis Éco", &mut sim, &mut pilot, &settings, 100.0);
    let (mut pilot, mut settings) = relaunched(&mut pilot, &mut sim, &settings);
    let after = follow_start("mis à jour", &mut sim, &mut pilot, &settings, 500.0);
    assert!((sim.core_temp - 320.0).abs() < 2.0 && after.met.is_some(), "{:.1} °C, {after:?}", sim.core_temp);
    assert!(!down.lowering && !after.lowering, "{down:?} {after:?}");
    settings.profile = OperatingProfile::Normal;
    let up = follow_start("retour à Normal", &mut sim, &mut pilot, &settings, 300.0);
    assert!((sim.core_temp - 350.0).abs() < 3.0 && !up.lowering && sim.gc.peaks == 0, "{:.1} °C, {up:?}", sim.core_temp);
}
