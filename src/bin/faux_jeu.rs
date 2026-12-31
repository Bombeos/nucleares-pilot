//! Faux jeu Nucleares, pour essayer le pilote sans risque.
//!
//! Utilisation : `cargo run --release --bin faux_jeu -- [--port 8786] [--vitesse 1] [--arret | --arret-complet] [--ameliore 2] [--cellules 95,88] [--silence]`
//! puis lancer le pilote avec `--url http://127.0.0.1:8786` (voir `essai_faux_jeu.bat`).

use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use nucleares_pilot::control::plant::FUEL_BAYS;
use nucleares_pilot::sim::{Sim, Upgrades, server};

/// Moment (s de jeu) où `--ameliore` améliore les composants : le pilote a eu le temps de les mesurer.
const UPGRADE_AT_S: f64 = 300.0;
/// Centrale à l'arrêt : moment (s de jeu) où la ville attend du courant. Avant, sa demande compte pour 0.
const CITY_AT_S: f64 = 900.0;

const HELP: &str = "\
Faux jeu Nucleares : un modèle simplifié de centrale qui répond comme l'API du jeu.

Utilisation : faux_jeu [options]

Options :
  --port <PORT>      Port d'écoute (défaut : 8786, pour ne pas gêner le vrai jeu sur 8785)
  --vitesse <X>      Vitesse de simulation (défaut : 1 ; 10 = dix fois plus vite)
  --arret            Part d'une centrale à l'arrêt à froid (barres enfoncées, cœur à 20 °C),
                     pour essayer « Démarrer le réacteur »
  --arret-complet    Comme --arret, mais comme ta partie : condenseur à l'air (pas de vide),
                     pompes du condenseur arrêtées, GV vides, pour essayer la mise en service
  --ameliore <X>     Au bout de 5 minutes de jeu, améliore tous les composants (pompes, turbines,
                     condenseur, bore) : X = 2 donne deux fois plus d'effet. Pour voir le pilote
                     s'adapter (carte « Composants améliorés »)
  --cellules <LISTE> Combustible restant (%) de chaque cellule du cœur, de 1 à 9 cellules :
                     --cellules 95,88,80 (défaut : une seule, neuve)
  --silence          N'affiche pas chaque commande reçue
  -h, --help         Affiche cette aide

Le jeu ne laisse pas l'API manœuvrer les disjoncteurs des alternateurs : ici, un « joueur » simulé
couple un alternateur resté 5 s à 3 060 tr/min, et le découple quand le pilote l'a déchargé.";

fn main() -> ExitCode {
    let mut port: u16 = 8786;
    let mut speed: f64 = 1.0;
    let mut log = true;
    let mut cold = false;
    let mut unprepared = false;
    let mut upgrade: Option<f64> = None;
    let mut cells: Option<Vec<f64>> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => match args.next().and_then(|p| p.parse().ok()) {
                Some(p) => port = p,
                None => return fail("--port attend un nombre"),
            },
            "--vitesse" => match args.next().and_then(|s| s.replace(',', ".").parse::<f64>().ok()) {
                Some(s) if s > 0.0 && s <= 100.0 => speed = s,
                _ => return fail("--vitesse attend un nombre entre 0 et 100"),
            },
            "--ameliore" => match args.next().and_then(|s| s.replace(',', ".").parse::<f64>().ok()) {
                Some(x) if (0.2..=5.0).contains(&x) => upgrade = Some(x),
                _ => return fail("--ameliore attend un facteur entre 0.2 et 5"),
            },
            "--cellules" => {
                let list: Option<Vec<f64>> = args.next().and_then(|l| l.split(',').map(|f| f.trim().parse().ok()).collect());
                match list {
                    Some(l) if (1..=FUEL_BAYS).contains(&l.len()) && l.iter().all(|f| (1.0..=100.0).contains(f)) => cells = Some(l),
                    _ => return fail("--cellules attend 1 à 9 nombres entre 1 et 100, séparés par des virgules"),
                }
            }
            "--silence" => log = false,
            "--arret" => cold = true,
            "--arret-complet" => unprepared = true,
            "-h" | "--help" => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            other => return fail(&format!("argument inconnu : {other} (essaie --help)")),
        }
    }

    let mut sim = if unprepared {
        Sim::cold_unprepared()
    } else if cold {
        Sim::cold_shutdown()
    } else {
        Sim::new()
    };
    if let Some(cells) = cells {
        sim = sim.with_cells(&cells);
    }
    sim.speed = speed;
    // Centrale à l'arrêt : rien demandé à la ville, elle n'attend du courant que plus tard. Comme le jeu, l'API
    // annonce quand même sa demande habituelle.
    if cold || unprepared {
        sim.city_waits = false;
        sim.demand_profile = vec![(0.0, 300.0)];
    }
    // Le « joueur » simulé s'occupe des disjoncteurs (en lecture seule dans l'API du jeu).
    sim.auto_couple = true;
    let sim = Arc::new(Mutex::new(sim));

    let v4 = format!("127.0.0.1:{port}");
    if let Err(error) = server::serve(&v4, Arc::clone(&sim), log) {
        return fail(&format!("impossible d'écouter sur {v4} : {error}"));
    }
    // Aussi en IPv6, pour que « localhost » fonctionne quel que soit l'ordre de résolution.
    let _ = server::serve(&format!("[::1]:{port}"), Arc::clone(&sim), log);

    println!("Faux jeu Nucleares en marche sur http://127.0.0.1:{port}/ (vitesse x{speed}).");
    if cold {
        println!("Centrale à l'arrêt à froid : barres enfoncées, cœur à 20 °C, presque pas de bore, turbines arrêtées.");
    } else {
        println!("Centrale chaude à ~800 MW ; la demande du réseau change toutes les 10-15 minutes de jeu.");
    }
    if cold || unprepared {
        println!("La ville n'attend du courant qu'au bout de {CITY_AT_S:.0} s de jeu : d'ici là, sa demande compte pour 0.");
    }
    if let Some(x) = upgrade {
        println!("Les composants seront améliorés (×{x}) au bout de {UPGRADE_AT_S:.0} s de jeu.");
    }
    println!("Lance le pilote avec : cargo run --release -- --url http://127.0.0.1:{port}");
    println!("Ctrl+C pour arrêter.\n");

    let mut last = Instant::now();
    let mut last_status = Instant::now();
    loop {
        thread::sleep(Duration::from_millis(100));
        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f64().min(1.0) * speed;
        last = now;
        let mut sim = sim.lock().unwrap_or_else(|e| e.into_inner());
        sim.step(dt);
        if !sim.city_waits && sim.time >= CITY_AT_S {
            sim.city_waits = true;
            println!("[t = {:>7.1} s] La ville attend du courant.", sim.time);
        }
        if let Some(x) = upgrade
            && sim.time >= UPGRADE_AT_S
        {
            upgrade = None;
            sim.upgrades = Upgrades::all(x);
            println!("[t = {:>7.1} s] Composants améliorés : tout donne ×{x} d'effet (capacité des pompes annoncée en conséquence).", sim.time);
        }
        for event in std::mem::take(&mut sim.events) {
            println!("[t = {:>7.1} s] {event}", sim.time);
        }
        if last_status.elapsed() >= Duration::from_secs(10) {
            last_status = Instant::now();
            let mw: f64 = sim.grid_mw();
            println!(
                "[t = {:>7.1} s] cœur {:.1} °C · {mw:.0} MW (demande {:.0}) · turbines {:?} tr/min · barres {:.1} % sorties · bore {:.0} ppm · pression {:.1} bar · vide {:.1} %",
                sim.time,
                sim.core_temp,
                sim.demand_mw,
                sim.rpm.map(|r| r.round()),
                sim.extraction(),
                sim.boron_ppm,
                sim.pz_pressure,
                sim.vacuum()
            );
        }
    }
}

fn fail(message: &str) -> ExitCode {
    eprintln!("Erreur : {message}");
    ExitCode::FAILURE
}
