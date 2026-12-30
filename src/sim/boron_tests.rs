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
    // Pompes primaires à 50 %, comme ce jour-là ([`barres_calmes_pompes_automatiques`] : vitesse automatique).
    settings.primary.auto = false;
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

/// Mouvements des barres en vitesse accélérée.
#[derive(Debug, Clone, Copy)]
struct Clicks {
    /// Ordres par minute réelle à ×4 (240 s de jeu), et course totale (%).
    per_min: f64,
    travel: f64,
    low: f64,
    high: f64,
    factor: f64,
    peaks: u32,
}

/// La partie du 28/12 au soir pendant deux heures et demie de jeu (≈ 5 min réelles à ×4), lue tous les
/// `dt` s de jeu.
fn clicks(name: &str, dt: f64, tune: impl Fn(&mut Sim, &mut Settings)) -> Clicks {
    let (mut sim, mut settings, mut pilot) = partie_28_12(1554.0, 66.0, 64.0);
    tune(&mut sim, &mut settings);
    run(&mut sim, &mut pilot, &settings, 300.0, dt, |_, _| {});
    let (mut orders, mut last, start) = (0u32, sim.rods_ordered, sim.time);
    let mut c = Clicks { per_min: 0.0, travel: 0.0, low: f64::MAX, high: f64::MIN, factor: 0.0, peaks: 0 };
    run(&mut sim, &mut pilot, &settings, 2.5 * HOUR, dt, |sim, _| {
        if (sim.rods_ordered - last).abs() > 1e-6 {
            orders += 1;
            c.travel += (sim.rods_ordered - last).abs();
            last = sim.rods_ordered;
        }
        (c.low, c.high) = (c.low.min(sim.core_temp), c.high.max(sim.core_temp));
    });
    c.per_min = f64::from(orders) / ((sim.time - start) / 240.0);
    (c.factor, c.peaks) = (sim.gc.factor, sim.gc.peaks);
    eprintln!("{name} : {c:.2?}, bore {:.0} ppm, insertion {:.1} %", sim.boron_ppm, sim.rods_pos);
    c
}

#[test]
fn barres_calmes_avec_les_lectures_du_jeu() {
    // Le défaut signalé le 28/12 au soir : 38 mouvements par minute ici, 33 dans la vraie partie. Le jeu
    // montre la chaleur avant la position des barres, et parfois une température 0,3 °C trop haute.
    std::thread::scope(|scope| {
        // Pas de lecture (s de jeu) et retard de la position : ×1, ×4, et plus vite encore.
        for (speed, dt, refresh) in [("×1", 0.4, 2.0), ("×4", 0.65, 4.0), ("plus vite", 1.3, 11.0)] {
            for lowest in [true, false] {
                for above in [0.0, 0.36] {
                    scope.spawn(move || {
                        let c = clicks(&format!("{speed}, chaleur au plus juste {lowest}, départ +{above} °C"), dt, |sim, s| {
                            sim.set_core_temp(s.rods.target_temp + above);
                            *sim = std::mem::take(sim).with_game_heat().with_game_readings(refresh);
                            s.rods.lowest_heat = lowest;
                        });
                        // (Un retour à la consigne compris : ≈ 9 % de course en 3 à 5 mouvements.)
                        assert!(c.per_min <= 2.1 && c.travel < 16.0, "{speed} : les barres claquent, {c:?}");
                        assert!(c.low > 301.0 && c.high < 304.5, "{speed} : {c:?}");
                        assert!(c.peaks == 0 && (!lowest || c.factor < 3.6), "{speed} : {c:?}");
                    });
                }
            }
        }
    });
}

#[test]
fn la_temperature_reste_pres_de_sa_cible() {
    // Signalé le 29/12 : cible 349 °C, cœur à 347,9 °C pendant des heures. Chaque recherche de la chaleur la
    // plus basse coûte un peu de température ; le pilote la ramène à la cible, en peu de mouvements.
    std::thread::scope(|scope| {
        for (speed, dt, refresh) in [("×1", 0.4, 2.0), ("×4", 0.65, 4.0), ("plus vite", 1.3, 11.0)] {
            for start in [-1.1, 0.0] {
                scope.spawn(move || {
                    let (mut sim, settings, mut pilot) = partie_28_12(1554.0, 66.0, 64.0);
                    let target = settings.rods.target_temp;
                    sim.set_core_temp(target + start);
                    sim = sim.with_game_heat().with_game_readings(refresh);
                    run(&mut sim, &mut pilot, &settings, 600.0, dt, |_, _| {});
                    let (mut orders, mut last, begin, mut next) = (0u32, sim.rods_ordered, sim.time, sim.time);
                    let (mut low, mut high, mut sum, mut near, mut n) = (f64::MAX, f64::MIN, 0.0, 0u32, 0u32);
                    run(&mut sim, &mut pilot, &settings, 24.0 * HOUR, dt, |sim, t| {
                        if (sim.rods_ordered - last).abs() > 1e-6 {
                            orders += 1;
                            last = sim.rods_ordered;
                        }
                        let temp = sim.core_temp;
                        (low, high, sum, n) = (low.min(temp), high.max(temp), sum + temp, n + 1);
                        near += u32::from((temp - target).abs() <= 0.5);
                        if start == 0.0 && refresh == 4.0 && t >= next {
                            next += HOUR;
                            eprintln!("  {:4.1} h : {temp:.2} °C, CF {:.2}, insertion {:.1} %", (t - begin) / HOUR, sim.gc.factor, sim.rods_pos);
                        }
                    });
                    let (mean, near) = (sum / f64::from(n), f64::from(near) / f64::from(n));
                    let per_min = f64::from(orders) / ((sim.time - begin) / 240.0);
                    eprintln!(
                        "{speed}, départ {start:+.1} °C : {low:.2}-{high:.2} °C, moyenne {mean:.2}, {:.0} % du temps à 0,5 °C près, \
                         {per_min:.2} mouvements par minute, CF {:.2}, pics {}",
                        near * 100.0, sim.gc.factor, sim.gc.peaks
                    );
                    assert!((mean - target).abs() < 0.3 && near > 0.85, "{speed} : moyenne {mean:.2} °C, {near:.2} du temps près de la cible");
                    assert!(low > target - 1.5 && high < target + 1.2, "{speed} : {low:.2}-{high:.2} °C");
                    assert!(per_min <= 2.0 && sim.gc.peaks == 0, "{speed} : {per_min:.2} mouvements par minute, {} pics", sim.gc.peaks);
                });
            }
        }
    });
}

#[test]
fn barres_calmes_quand_le_bore_et_la_demande_changent() {
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let c = clicks("bore qui monte", 0.65, |sim, _| {
                *sim = std::mem::take(sim).with_game_readings(4.0);
                sim.boron_ppm = 1300.0;
                let chem = sim.gc.chemistry(1300.0, 64.0);
                sim.set_all_rods(88.0 - 3.65 / 1.04 / chem);
            });
            // Un mouvement par dose de bore, pas d'aller-retour.
            assert!(c.per_min <= 4.0 && c.low > 301.0 && c.high < 304.5 && c.peaks == 0, "{c:?}");
        });
        scope.spawn(|| {
            let c = clicks("demande qui change", 0.65, |sim, _| {
                *sim = std::mem::take(sim).with_game_readings(4.0);
                sim.demand_profile = vec![(0.0, 150.0), (500.0, 350.0), (900.0, 60.0), (1300.0, 150.0)];
            });
            assert!(c.per_min <= 6.0 && c.low > 299.0 && c.high < 306.0 && c.peaks == 0, "{c:?}");
        });
    });
}

#[test]
fn barres_calmes_pompes_automatiques() {
    // Vitesse automatique des pompes primaires : la baisse se paie de quelques mouvements, étalés, puis elles sont aussi calmes qu'à vitesse fixe.
    std::thread::scope(|scope| {
        for (speed, dt, refresh) in [("×1", 0.4, 2.0), ("×4", 0.65, 4.0), ("plus vite", 1.3, 11.0)] {
            for settled in [false, true] {
                scope.spawn(move || {
                    let c = clicks(&format!("{speed}, pompes automatiques, déjà ralenties {settled}"), dt, |sim, s| {
                        *sim = std::mem::take(sim).with_game_heat().with_game_readings(refresh);
                        s.primary.auto = true;
                        if settled {
                            run(sim, &mut Pilot::new(), s, 1500.0, dt, |_, _| {});
                        }
                    });
                    assert!(c.per_min <= if settled { 2.3 } else { 4.0 } && c.travel < 16.0, "{speed} : les barres claquent, {c:?}");
                    assert!(c.low > 301.0 && c.high < 304.5 && c.peaks == 0, "{speed} : {c:?}");
                });
            }
        }
    });
}

/// Pilote face à la partie du 28/12, à la vitesse `speed` du jeu. Les pompes de bore y mettent `lag` s
/// réelles à démarrer.
struct BoronPumps {
    sim: Sim,
    settings: Settings,
    pilot: Pilot,
    /// Début des alertes suivies.
    watched: &'static str,
}

impl BoronPumps {
    /// Trop de bore, barres trop sorties : il faut filtrer.
    fn filtering(speed: f64, lag: f64) -> Self {
        let mut game = Self::with(partie_28_12(2600.0, 66.0, 64.0), speed, lag, "La filtration n");
        game.settings.boron.auto_level = false;
        game
    }

    /// Trop peu de bore pour que le cœur dure : le pilote injecte par à-coups.
    fn dosing(speed: f64, lag: f64) -> Self {
        Self::with(partie_28_12(732.0, 5.0, 0.5), speed, lag, "L'injection de bore ne démarre pas")
    }

    fn with((mut sim, settings, pilot): (Sim, Settings, Pilot), speed: f64, lag: f64, watched: &'static str) -> Self {
        sim.speed = speed;
        sim.boron_pump_lag_s = lag;
        Self { sim, settings, pilot, watched }
    }

    /// `seconds` s de jeu, lues toutes les 0,16 s réelles comme dans son journal ; renvoie les alertes
    /// suivies qui sont apparues (une fois chacune).
    fn run(&mut self, seconds: f64) -> Vec<(crate::control::Level, String)> {
        const READ_S: f64 = 0.16;
        let mut seen = Vec::new();
        let end = self.sim.time + seconds;
        while self.sim.time < end {
            self.pilot.set_valves(self.sim.panel());
            for command in self.pilot.step(&self.sim.values(), &self.settings, READ_S) {
                self.sim.post(&command.variable, &command.value.format(&self.settings.commands)).expect("commande acceptée");
            }
            self.sim.step(READ_S * self.sim.speed);
            for alert in self.alerts() {
                if !seen.contains(&alert) {
                    seen.push(alert);
                }
            }
        }
        seen
    }

    /// Laisse tourner jusqu'à ce que `reached` soit vrai ; renvoie les alertes suivies qui sont apparues.
    fn run_until(&mut self, reached: impl Fn(&Sim) -> bool) -> Vec<(crate::control::Level, String)> {
        let (mut seen, end) = (Vec::new(), self.sim.time + 900.0);
        while !reached(&self.sim) {
            assert!(self.sim.time < end, "toujours rien après 900 s de jeu");
            seen.extend(self.run(0.5));
        }
        seen
    }

    fn alerts(&self) -> Vec<(crate::control::Level, String)> {
        let alerts = &self.pilot.report().alerts;
        alerts.iter().filter(|a| a.message.contains(self.watched)).map(|a| (a.level, a.message.to_string())).collect()
    }
}

#[test]
fn filtration_sans_alerte_quand_tout_est_pret() {
    // La pompe met jusqu'à 2 s réelles à se montrer en marche : 8 s de jeu en ×4, plus que les 6 s de jeu
    // qu'attendait l'ancienne alerte.
    for (speed, lag) in [(1.0, 2.0), (4.0, 0.9), (4.0, 2.0)] {
        let mut game = BoronPumps::filtering(speed, lag);
        let ppm = game.sim.boron_ppm;
        let alerts = game.run(900.0);
        assert!(game.sim.boron_ppm < ppm - 20.0, "×{speed} : bore {ppm:.0} → {:.0} ppm", game.sim.boron_ppm);
        assert!(alerts.is_empty(), "×{speed}, {lag} s : {alerts:?}");
    }
}

#[test]
fn filtration_pompe_eteinte_vannes_ouvertes() {
    // La partie de l'auteur, le 28/12 au soir : vannes ouvertes, interrupteur de la pompe coupé. L'alerte
    // accusait les vannes, et restait affichée après la mise en marche.
    use crate::control::Level;
    for speed in [1.0, 4.0] {
        let mut game = BoronPumps::filtering(speed, 0.5);
        game.sim.filter_switch = false;
        let ppm = game.sim.boron_ppm;
        let alerts = game.run(900.0);
        assert!(!alerts.is_empty(), "×{speed} : aucune alerte");
        for (level, message) in &alerts {
            assert_eq!(*level, Level::Warning, "{message}");
            assert!(message.contains("interrupteur de la pompe du filtre au bore") && !message.contains("vanne"), "{message}");
        }
        assert!((game.sim.boron_ppm - ppm).abs() < 1.0);

        // Le joueur l'allume : l'alerte disparaît en quelques secondes réelles, sans attendre l'à-coup suivant.
        game.sim.filter_switch = true;
        game.run(3.0 * speed);
        assert!(game.alerts().is_empty(), "×{speed} : {:?}", game.alerts());
        let alerts = game.run(900.0);
        assert!(alerts.is_empty(), "×{speed} : {alerts:?}");
        assert!(game.sim.boron_ppm < ppm - 20.0, "×{speed} : bore à {:.0} ppm", game.sim.boron_ppm);
    }
}

#[test]
fn filtration_pompe_eteinte_carte_sur_off() {
    // Le pilote demandait 1 % pour voir l'interrupteur : sur OFF, il ne laisse pas cet ordre derrière lui.
    let mut game = BoronPumps::filtering(4.0, 0.5);
    game.sim.filter_switch = false;
    game.run(900.0);
    assert!(game.sim.filter_speed >= 1.0);
    game.settings.modes.set(crate::control::Subsystem::Boron, crate::control::Mode::Manual);
    game.run(20.0);
    assert_eq!(game.sim.filter_speed, 0.0);
    assert!(game.alerts().is_empty());
}

#[test]
fn filtration_vannes_fermees() {
    // Vannes fermées, le jeu montre quand même la pompe en marche : le pilote ne le voyait pas.
    for closed in [[true, false], [false, true], [true, true]] {
        let mut game = BoronPumps::filtering(4.0, 0.5);
        let ppm = game.sim.boron_ppm;
        for (valve, closed) in game.sim.column_valves.iter_mut().zip(closed) {
            valve.position = if closed { 0.0 } else { 100.0 };
        }
        let alerts = game.run(900.0);
        assert!(alerts.len() == 1 && alerts[0].1.contains("une vanne de la colonne à ions est fermée"), "{alerts:?}");
        assert!((game.sim.boron_ppm - ppm).abs() < 1.0);
        game.sim.column_valves.iter_mut().for_each(|v| v.position = 100.0);
        game.run(5.0);
        assert!(game.alerts().is_empty(), "{:?}", game.alerts());
    }
}

#[test]
fn injection_sans_fausse_alerte() {
    injects(1.0, &[0.0, 2.3]);
}

#[test]
fn injection_sans_fausse_alerte_en_vitesse_x4() {
    // La partie de l'auteur du 29/12 : le jeu met jusqu'à 2,3 s réelles à donner du courant à la pompe, et
    // l'à-coup finissait avant (≈ 1,2 s). Rien n'était injecté et le pilote accusait la pompe.
    injects(4.0, &[0.0, 1.0, 1.5, 2.3]);
}

/// Le bore monte par à-coups, sans alerte, quel que soit le temps `lags` que la pompe met à démarrer.
fn injects(speed: f64, lags: &[f64]) {
    for &lag in lags {
        let mut game = BoronPumps::dosing(speed, lag);
        let ppm = game.sim.boron_ppm;
        let alerts = game.run(1500.0);
        assert!(alerts.is_empty(), "×{speed}, {lag} s : {alerts:?}");
        // ≈ 14 à-coups, qui versent 4 ppm au moins et 44 au plus.
        let gained = game.sim.boron_ppm - ppm;
        eprintln!("×{speed}, {lag} s : bore +{gained:.0} ppm en 1500 s de jeu");
        assert!((50.0..450.0).contains(&gained), "×{speed}, {lag} s : bore +{gained:.0} ppm");
    }
}

#[test]
fn injection_pompe_sans_courant() {
    // Une vraie panne se voit toujours, à toute vitesse, et l'alerte part quand la pompe redémarre.
    use crate::control::Level;
    for speed in [1.0, 4.0] {
        let mut game = BoronPumps::dosing(speed, 1.0);
        game.sim.dosing_power = false;
        let ppm = game.sim.boron_ppm;
        assert!(game.run_until(|sim| sim.dosage_rate > 0.0).is_empty(), "×{speed} : alerte avant l'injection");
        let alerts = game.run(100.0);
        assert!(alerts.len() == 1 && alerts[0].0 == Level::Warning && alerts[0].1.contains("courant"), "×{speed} : {alerts:?}");
        assert_eq!(game.sim.boron_ppm, ppm);
        // Entre deux à-coups, l'injection est toujours voulue : l'alerte reste.
        assert!(!game.alerts().is_empty(), "×{speed} : alerte disparue");

        game.sim.dosing_power = true;
        game.run_until(|sim| sim.boron_ppm > ppm);
        game.run(5.0);
        assert!(game.alerts().is_empty(), "×{speed} : {:?}", game.alerts());
    }
}

#[test]
fn injection_coupure_passagere() {
    // Le 29/12 à 00:36, la salle chimie a perdu le courant 3,8 s pendant l'injection d'un arrêt en ×4.
    let mut sim = Sim::cold_touchy_core().with_game_poison(0.0, 0.0).with_game_heat();
    sim.boron_ppm = 100.0;
    let mut game = BoronPumps::with((sim, touchy_settings(), Pilot::new()), 4.0, 1.0, "L'injection de bore ne démarre pas");
    game.run_until(|sim| sim.dosage_rate > 0.0 && sim.boron_pumps_on_s[0] > 4.0);
    game.sim.dosing_power = false;
    let mut alerts = game.run(3.8 * 4.0);
    game.sim.dosing_power = true;
    alerts.extend(game.run(100.0));
    assert!(alerts.is_empty(), "{alerts:?}");
    // La même coupure, mais qui dure.
    game.sim.dosing_power = false;
    assert_eq!(game.run(100.0).len(), 1);
}
