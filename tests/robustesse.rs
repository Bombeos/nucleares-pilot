//! Robustesse du pilote face à des lectures bizarres du jeu : rien ne doit le faire planter.
//!
//! Plantage du 17/12 (thread « telemetrie ») : turbine en montée en vitesse, admission en butée
//! (20 %), jeu mis en pause : `clamp(NaN, 20.0)` a arrêté la lecture et la régulation.

use nucleares_pilot::control::plant::parse_valve_panel;
use nucleares_pilot::control::{CommandValue, Mode, Outcome, Pilot, Settings, Subsystem, TurbineStep, Values};
use nucleares_pilot::sim::Sim;
use nucleares_pilot::telemetry::Value;

fn all_auto() -> Settings {
    let mut settings = Settings::default();
    // Le faux jeu est calé autour de 300-310 °C.
    settings.rods.target_temp = 310.0;
    for s in Subsystem::ALL {
        settings.modes.set(s, Mode::Auto);
    }
    settings
}

/// Un cycle du pilote sur `values` ; ses commandes sont appliquées au faux jeu (refusées : ignorées).
/// Vérifie qu'aucune commande n'envoie une valeur non finie.
fn cycle(sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, values: &Values, dt_wall: f64) {
    for command in pilot.step(values, settings, dt_wall) {
        if let CommandValue::Number(x) = command.value {
            assert!(x.is_finite(), "commande non finie : {} = {x}", command.variable);
        }
        let text = command.value.format(&settings.commands);
        if command.trial {
            pilot.record(&command, text, Outcome::DryRun);
            continue;
        }
        let _ = sim.post(&command.variable, &text);
        pilot.record(&command, text, Outcome::Sent);
    }
}

/// Générateur pseudo-aléatoire minimal (reproductible).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// Abîme quelques valeurs de la lecture : absentes, vides, texte, zéro, négatives, énormes, minuscules.
fn spoil(values: &mut Values, rng: &mut Rng, share_per_mille: u64) {
    let keys: Vec<String> = values.keys().cloned().collect();
    for key in keys {
        if rng.below(1000) >= share_per_mille {
            continue;
        }
        let bad = match rng.below(9) {
            0 => {
                values.remove(&key);
                continue;
            }
            1 => Value::Null,
            2 => Value::Text("n/a".into()),
            3 => Value::Number(0.0),
            4 => Value::Number(-1.0),
            5 => Value::Number(1e12),
            6 => Value::Number(-1e12),
            7 => Value::Number(1e-300),
            _ => Value::Bool(rng.below(2) == 0),
        };
        values.insert(key, bad);
    }
}

#[test]
fn pause_pendant_la_montee_en_vitesse_des_turbines() {
    // Comme la partie du 17/12 : demande 20 MW, turbines à lancer, pauses fréquentes.
    let mut sim = Sim::new();
    sim.demand_profile = vec![(0.0, 20.0)];
    sim.turbines_stopped();
    let settings = all_auto();
    let mut pilot = Pilot::new();
    let mut paused_rolling = 0;
    let mut max_rolling: f64 = 0.0;
    for _ in 0..1200 {
        // 1 s de jeu…
        for _ in 0..2 {
            let values = sim.values();
            pilot.set_valves(parse_valve_panel(&sim.valve_panel_json()).unwrap());
            cycle(&mut sim, &mut pilot, &settings, &values, 0.5);
            sim.step(0.5);
        }
        // … puis une lecture en pause (dt nul pour le pilote).
        let speed = sim.speed;
        sim.speed = 0.0;
        if pilot.turbine_step(0) == TurbineStep::Rolling {
            paused_rolling += 1;
            max_rolling = max_rolling.max(sim.mscv_ordered[0]);
        }
        let values = sim.values();
        cycle(&mut sim, &mut pilot, &settings, &values, 0.1);
        sim.speed = speed;
    }
    eprintln!("{paused_rolling} pauses en montée en vitesse, admission jusqu'à {max_rolling:.1} %");
    assert!(paused_rolling > 10, "le cas du plantage (pause en montée en vitesse) n'a pas été rencontré");
}

/// Point de départ du faux jeu : nom et constructeur.
type Start = (&'static str, fn() -> Sim);

#[test]
fn valeurs_bizarres_du_jeu_sans_plantage() {
    let starts: [Start; 4] = [
        ("production", Sim::new),
        ("arrêt à froid", Sim::cold_shutdown),
        ("arrêt à froid, circuits à préparer", Sim::cold_unprepared),
        ("turbines arrêtées", || {
            let mut sim = Sim::new();
            sim.demand_profile = vec![(0.0, 20.0)];
            sim.turbines_stopped();
            sim
        }),
    ];
    for (n, (label, start)) in starts.iter().enumerate() {
        for seed in 0..3u64 {
            let mut rng = Rng(seed * 7919 + n as u64 * 104_729 + 1);
            let mut sim = start();
            let settings = all_auto();
            let mut pilot = Pilot::new();
            for i in 0..1500 {
                let mut values = sim.values();
                // Une lecture sur cinq abîmée ; parfois presque tout.
                match rng.below(20) {
                    0..=2 => spoil(&mut values, &mut rng, 30),
                    3 => spoil(&mut values, &mut rng, 600),
                    _ => {}
                }
                // Pas de temps : normal, nul (pause, première lecture), minuscule, coupure.
                let dt_wall = match rng.below(20) {
                    0 => 0.0,
                    1 => 1e-9,
                    2 => 6.0,
                    _ => 0.5,
                };
                if i % 50 == 0 {
                    pilot.set_valves(parse_valve_panel(&sim.valve_panel_json()).unwrap());
                }
                cycle(&mut sim, &mut pilot, &settings, &values, dt_wall);
                let _ = pilot.report();
                sim.step(0.5);
            }
            eprintln!("{label}, graine {seed} : 1 500 cycles sans plantage");
        }
    }
}
