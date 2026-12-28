//! Nucleares Pilot : tableau de bord et pilote automatique pour le jeu Nucleares.
//!
//! Le code est dans la bibliothèque (`src/lib.rs`) ; ce fichier ne fait que lancer la fenêtre
//! ou le mode console `--dump`.
//!
//! En version optimisée (`--release`, celle de `lancer.bat`), le programme est une application
//! fenêtrée Windows : aucune fenêtre console ne s'ouvre avec le tableau de bord. Les erreurs de
//! démarrage et les plantages sont écrits dans `data/erreurs.txt` et signalés par une boîte de
//! message. Les modes `--dump`, `--mesure` et `--help` écrivent dans la console qui les a lancés.

// Pas de fenêtre console en version optimisée ; la version de développement garde la sienne.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;

use nucleares_pilot::config::{self, Config, RunMode};
use nucleares_pilot::control::Settings;
use nucleares_pilot::lang::{self, Lang, tr};
use nucleares_pilot::telemetry::journal::local_now;
use nucleares_pilot::telemetry::{self, GameClient, Value, group_of};
use nucleares_pilot::ui;
use nucleares_pilot::update::rescue::{MAX_CRASHES, Outcome, Rescue};
use nucleares_pilot::update::{self, WindowPlace};

const PROGRAM: &str = "Nucleares Pilot";
/// Icône de la fenêtre et de la barre des tâches (celle du fichier .exe vient de `build.rs`).
const ICON: &[u8] = include_bytes!("../installer/icon.png");
/// Fichier (dans le dossier de données) où sont notées les erreurs qui n'ont plus de console où s'afficher.
const ERROR_FILE: &str = "erreurs.txt";
/// Un même plantage rattrapé n'est réécrit dans `erreurs.txt` qu'à cet intervalle.
const CAUGHT_LOG_INTERVAL: Duration = Duration::from_secs(60);

fn main() -> ExitCode {
    lang::set(Lang::default());
    let (config, mode) = match Config::from_env_and_args() {
        Ok(parsed) => parsed,
        Err(error) => {
            let console = attach_parent_console();
            report_fatal(&Config::default().data_dir, &tr!("Erreur : {error}"), !console);
            return ExitCode::FAILURE;
        }
    };
    // Dès maintenant : une erreur au lancement s'affiche déjà dans la langue du joueur.
    lang::set(Settings::load(&config.data_dir).0.language);
    let rescue = (mode == RunMode::Gui).then(|| Arc::new(Rescue::new(&config)));
    install_panic_log(config.data_dir.clone(), rescue.clone());
    if mode != RunMode::Gui {
        // Modes console : leurs messages vont dans la console qui a lancé le programme.
        attach_parent_console();
    }
    match mode {
        RunMode::Help => {
            println!("{}", config::help());
            ExitCode::SUCCESS
        }
        RunMode::Fingerprint => {
            println!("{}", update::BUILT_FROM);
            ExitCode::SUCCESS
        }
        RunMode::Version => {
            println!("{}", update::RELEASE.unwrap_or(update::LOCAL_BUILD));
            ExitCode::SUCCESS
        }
        RunMode::Dump => dump(&config),
        RunMode::Measure => measure(&config),
        RunMode::Gui => gui(config, rescue.expect("créé avec la fenêtre")),
    }
}

fn gui(config: Config, rescue: Arc<Rescue>) -> ExitCode {
    let data_dir = config.data_dir.clone();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(update::RELEASE.map_or(PROGRAM.to_string(), |v| format!("{PROGRAM} {v}")))
        .with_inner_size([1280.0, 900.0])
        .with_min_inner_size([700.0, 400.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(ICON) {
        viewport = viewport.with_icon(icon);
    }
    if let Some(WindowPlace { x, y, width, height, scale, .. }) = config.resume.as_ref().and_then(|r| r.window) {
        // Relancé tout seul : au même endroit (la fenêtre finit de se placer elle-même).
        viewport = viewport.with_position([x / scale, y / scale]).with_inner_size([width / scale, height / scale]);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let fallback = config.clone();
    // Rempli par la fenêtre quand elle se ferme pour une mise à jour.
    let relaunch = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&relaunch);
    let rescuer = Arc::clone(&rescue);
    let result = eframe::run_native(
        PROGRAM,
        options,
        Box::new(move |cc| Ok(Box::new(ui::PilotApp::new(cc, config, slot, rescuer)?))),
    );
    let relaunch = relaunch.lock().unwrap_or_else(|e| e.into_inner()).take();
    match result {
        Ok(()) => match relaunch.map(|r| r.run(|message| drop(log_error(&data_dir, message)))) {
            None | Some(Ok(())) => ExitCode::SUCCESS,
            Some(Err(error)) => {
                report_fatal(&data_dir, &tr!("Le pilote ne s'est pas relancé après la mise à jour : {error}"), true);
                ExitCode::FAILURE
            }
        },
        Err(error) => {
            // Après un plantage, l'affichage n'est peut-être pas encore revenu : la régulation reprend sans
            // fenêtre pendant qu'on réessaie.
            let _driver = rescue.take_over(&fallback);
            let error = error.to_string();
            if recover_window(&rescue, &data_dir, &tr!("Impossible d'ouvrir la fenêtre : {error}")) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

/// Erreur qui arrête le programme : console (s'il y en a une), `data/erreurs.txt` et, si
/// `show_box`, boîte de message pour qu'elle ne passe pas inaperçue sans console.
fn report_fatal(data_dir: &Path, message: &str, show_box: bool) {
    eprintln!("{message}");
    let saved = log_error(data_dir, message);
    if show_box {
        show_error_box(&with_file_hint(message, saved.as_deref()));
    }
}

/// La fenêtre a planté ou ne s'ouvre pas : note l'erreur, puis relance le pilote ou le laisse conduire sans
/// fenêtre (voir `update/rescue.rs`). Rend `true` si ce programme n'a plus qu'à disparaître.
fn recover_window(rescue: &Rescue, data_dir: &Path, message: &str) -> bool {
    eprintln!("{message}");
    // Noté avant tout : la suite peut échouer.
    let saved = log_error(data_dir, message);
    let mut outcome = rescue.relaunch();
    if outcome == Outcome::Windowless {
        let text = tr!(
            "La fenêtre du pilote plante à répétition. Il conduit toujours la centrale, sans fenêtre et avec les mêmes modes.\n\nRéessayer : rouvrir la fenêtre.\nAnnuler : arrêter le pilote ; la centrale garde ses derniers ordres."
        );
        let _ = log_error(data_dir, text);
        if !ask_retry(text) {
            rescue.stop();
            return true;
        }
        outcome = rescue.retry();
    }
    let what = match &outcome {
        Outcome::Relaunched => tr!("Le pilote se relance tout seul, avec les mêmes modes.").to_string(),
        Outcome::TooMany => {
            tr!("Le pilote s'est déjà relancé {MAX_CRASHES} fois en 10 minutes : il reste fermé. Relance-le à la main.")
        }
        Outcome::Failed(error) => tr!("Le pilote n'a pas pu se relancer : {error}"),
        Outcome::NotMine | Outcome::Windowless => String::new(),
    };
    if !what.is_empty() {
        let _ = log_error(data_dir, &what);
    }
    if outcome == Outcome::Relaunched {
        return true;
    }
    show_error_box(&with_file_hint(format!("{message}\n{what}").trim_end(), saved.as_deref()));
    false
}

/// Plantage (panic) : en plus du message habituel dans la console, il est noté dans
/// `data/erreurs.txt`. Avec la fenêtre (`rescue`), le pilote se relance tout seul (voir
/// `update/rescue.rs`) ; s'il ne le peut pas, une boîte de message le signale.
///
/// Un plantage rattrapé par le thread de lecture (voir `telemetry/poller.rs`) est seulement noté,
/// au plus une fois par minute pour le même message : le programme continue et la fenêtre affiche
/// une alerte.
fn install_panic_log(data_dir: PathBuf, rescue: Option<Arc<Rescue>>) {
    let default_hook = std::panic::take_hook();
    let last_caught: Mutex<Option<(String, Instant)>> = Mutex::new(None);
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        let info = info.to_string();
        let thread = std::thread::current();
        let name = thread.name().unwrap_or(tr!("sans nom"));
        if telemetry::poller::panic_is_caught() {
            let mut last = last_caught.lock().unwrap_or_else(|e| e.into_inner());
            let repeated = last.as_ref().is_some_and(|(k, at)| *k == info && at.elapsed() < CAUGHT_LOG_INTERVAL);
            if !repeated {
                let message = tr!(
                    "Erreur rattrapée (thread « {name} ») : {info}\nLe pilote continue : automatismes relancés depuis les valeurs du jeu."
                );
                log_error(&data_dir, &message);
                *last = Some((info, Instant::now()));
            }
            return;
        }
        let message = tr!("Plantage du programme (thread « {name} ») : {info}");
        if let Some(rescue) = rescue.as_ref().filter(|_| name == "main") {
            // Sinon, le programme s'arrête une fois le message lu.
            if recover_window(rescue, &data_dir, &message) {
                quit_now();
            }
            return;
        }
        let saved = log_error(&data_dir, &message);
        if rescue.is_some() {
            let text = with_file_hint(&message, saved.as_deref());
            // Ne pas bloquer le thread qui plante (il peut tenir un verrou dont la fenêtre a besoin).
            std::thread::spawn(move || show_error_box(&text));
        }
    }));
}

/// Ajoute le message, daté (heure du PC), à la fin de `data/erreurs.txt`. Rend le chemin du
/// fichier s'il a pu être écrit.
fn log_error(data_dir: &Path, message: &str) -> Option<PathBuf> {
    let path = data_dir.join(ERROR_FILE);
    let line = format!("[{}] {message}\n", local_now().display());
    std::fs::create_dir_all(data_dir).ok()?;
    let mut file = OpenOptions::new().create(true).append(true).open(&path).ok()?;
    file.write_all(line.as_bytes()).ok()?;
    Some(std::path::absolute(&path).unwrap_or(path))
}

fn with_file_hint(message: &str, saved: Option<&Path>) -> String {
    match saved {
        Some(path) => tr!("{message}\n\nMessage noté dans {}", path.display()),
        None => message.to_string(),
    }
}

/// Arrête le programme sans rien refermer : après un plantage de l'affichage, le code de la carte
/// graphique peut se bloquer à la sortie normale. Tout est déjà écrit sur le disque.
#[cfg(windows)]
fn quit_now() -> ! {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn TerminateProcess(process: *mut c_void, exit_code: u32) -> i32;
    }
    // SAFETY : appels Windows sans pointeur vers notre mémoire, sur notre propre programme.
    unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    std::process::exit(0)
}

#[cfg(not(windows))]
fn quit_now() -> ! {
    std::process::exit(0)
}

/// Boîte de message d'erreur Windows (seul moyen de prévenir quand il n'y a pas de console).
#[cfg(windows)]
fn show_error_box(text: &str) {
    use std::ffi::c_void;
    const MB_ICONERROR: u32 = 0x0000_0010;
    const MB_SETFOREGROUND: u32 = 0x0001_0000;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(owner: *mut c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
    }
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, caption) = (wide(text), wide(PROGRAM));
    // SAFETY : deux chaînes UTF-16 terminées par 0, vivantes pendant l'appel ; pas de fenêtre parente.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), MB_ICONERROR | MB_SETFOREGROUND) };
}

#[cfg(not(windows))]
fn show_error_box(_text: &str) {}

/// Cache la fenêtre plantée, figée sur de vieilles valeurs, et demande au joueur ce qu'il veut faire :
/// `true` pour rouvrir la fenêtre, `false` pour arrêter le pilote. La régulation continue en attendant.
#[cfg(windows)]
fn ask_retry(text: &str) -> bool {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    const MB_RETRYCANCEL: u32 = 0x0000_0005;
    const MB_ICONWARNING: u32 = 0x0000_0030;
    const MB_TOPMOST: u32 = 0x0004_0000;
    const IDRETRY: i32 = 4;
    const SW_HIDE: i32 = 0;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(owner: Handle, text: *const u16, caption: *const u16, kind: u32) -> i32;
        fn EnumThreadWindows(thread: u32, each: unsafe extern "system" fn(Handle, isize) -> i32, param: isize) -> i32;
        fn IsWindowVisible(window: Handle) -> i32;
        fn ShowWindowAsync(window: Handle, command: i32) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    unsafe extern "system" fn hide(window: Handle, _: isize) -> i32 {
        // SAFETY : `window` vient de Windows, valable pendant l'appel.
        unsafe {
            if IsWindowVisible(window) != 0 {
                ShowWindowAsync(window, SW_HIDE);
            }
        }
        1
    }
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, caption) = (wide(text), wide(PROGRAM));
    // SAFETY : `hide` a la signature attendue ; seules les fenêtres de ce thread sont parcourues.
    unsafe { EnumThreadWindows(GetCurrentThreadId(), hide, 0) };
    loop {
        let kind = MB_RETRYCANCEL | MB_ICONWARNING | MB_TOPMOST;
        // SAFETY : deux chaînes UTF-16 terminées par 0, vivantes pendant l'appel ; pas de fenêtre parente.
        match unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), kind) } {
            // La boîte n'a pas pu s'ouvrir (affichage pas encore revenu) : la régulation continue, on redemande.
            0 => std::thread::sleep(Duration::from_secs(10)),
            answer => return answer == IDRETRY,
        }
    }
}

#[cfg(not(windows))]
fn ask_retry(_text: &str) -> bool {
    false
}

/// Version fenêtrée : le programme n'a pas de console à lui. Pour les modes console, il écrit dans
/// celle qui l'a lancé (invite de commandes, PowerShell, `cargo run`, fichier .bat) ; une sortie
/// redirigée vers un fichier (`> rapport.txt`) est gardée telle quelle. Rend `true` s'il y a une
/// console où écrire.
#[cfg(all(windows, not(debug_assertions)))]
fn attach_parent_console() -> bool {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    const STD_OUTPUT_HANDLE: u32 = -11_i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12_i32 as u32;
    const FILE_TYPE_DISK: u32 = 1;
    const FILE_TYPE_PIPE: u32 = 3;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
        fn GetStdHandle(id: u32) -> Handle;
        fn SetStdHandle(id: u32, handle: Handle) -> i32;
        fn GetFileType(handle: Handle) -> u32;
    }
    // SAFETY : appels Windows sans pointeur vers notre mémoire ; les poignées viennent de GetStdHandle.
    unsafe {
        let redirected: Vec<(u32, Handle)> = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
            .into_iter()
            .map(|id| (id, GetStdHandle(id)))
            .filter(|&(_, handle)| {
                !handle.is_null()
                    && handle as isize != -1
                    && matches!(GetFileType(handle), FILE_TYPE_DISK | FILE_TYPE_PIPE)
            })
            .collect();
        let attached = AttachConsole(ATTACH_PARENT_PROCESS) != 0;
        for (id, handle) in &redirected {
            SetStdHandle(*id, *handle);
        }
        attached || redirected.len() == 2
    }
}

/// Version de développement (ou hors Windows) : la console est déjà là.
#[cfg(not(all(windows, not(debug_assertions))))]
fn attach_parent_console() -> bool {
    true
}

/// Mode `--dump` : une seule interrogation du jeu, résultats dans la console et dans `data/`.
fn dump(config: &Config) -> ExitCode {
    println!("{}", tr!("Interrogation du jeu sur {} …", config.base_url));
    let client = match GameClient::new(&config.base_url, Duration::from_secs(5)) {
        Ok(client) => client,
        Err(error) => {
            eprintln!("{}", tr!("Erreur : {error}"));
            return ExitCode::FAILURE;
        }
    };
    match telemetry::export::export_all(&client, &config.data_dir) {
        Ok(report) => {
            print_grouped(&report.batch.values);
            println!();
            println!("{}", report.summary());
            for (section, count) in &report.sections {
                println!("{}", tr!("  Liste {section} : {count} variable(s)"));
            }
            if !report.extras_saved.is_empty() {
                println!("{}", tr!("  Fichiers annexes : {}", report.extras_saved.join(", ")));
            }
            if !report.extras_missing.is_empty() {
                println!("{}", tr!("  Non disponibles : {}", report.extras_missing.join(", ")));
            }
            if !report.batch.errors.is_empty() {
                println!("{}", tr!("  Erreurs signalées par le jeu : {}", report.batch.errors.len()));
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}", tr!("Échec : {error}"));
            ExitCode::FAILURE
        }
    }
}

/// Mode `--mesure` : temps de réponse du jeu et rythme de ses valeurs, en lecture seule.
fn measure(config: &Config) -> ExitCode {
    println!("{}", tr!("Mesure de la liaison avec le jeu sur {} (lectures seulement)…", config.base_url));
    let result = telemetry::bench::measure(&config.base_url, Duration::from_secs(10), &mut |step| println!("  {step}"));
    match result {
        Ok((report, _)) => {
            println!("\n{report}");
            let path = config.data_dir.join("mesure_liaison.txt");
            match std::fs::create_dir_all(&config.data_dir).and_then(|()| std::fs::write(&path, &report)) {
                Ok(()) => println!("{}", tr!("Rapport enregistré dans {}", path.display())),
                Err(error) => eprintln!("{}", tr!("Rapport non enregistré ({}) : {error}", path.display())),
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}", tr!("Échec : {error}"));
            ExitCode::FAILURE
        }
    }
}

fn print_grouped(values: &BTreeMap<String, Value>) {
    let mut groups: BTreeMap<&str, Vec<(&String, &Value)>> = BTreeMap::new();
    for (name, value) in values {
        groups.entry(group_of(name)).or_default().push((name, value));
    }
    let width = values.keys().map(String::len).max().unwrap_or(0);
    for (group, items) in groups {
        println!("\n[{group}] {}", items.len());
        for (name, value) in items {
            println!("  {name:<width$} = {value}");
        }
    }
}
