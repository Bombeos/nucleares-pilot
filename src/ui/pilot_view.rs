//! Réglages de chaque élément (consignes et réglages avancés), outils du pilote (composants, journal
//! complet, format des commandes) et page « Commandes ». La mise en page est dans `overview`,
//! `element_view` et `app`.

use std::ops::RangeInclusive;
use std::path::Path;

use eframe::egui::{self, RichText};

use super::{theme, widgets};
use crate::control::settings::{Adapt, Adaptation, BoolStyle, DecimalStyle};
use crate::control::{CoreProgram, Outcome, PilotReport, Settings, Subsystem};
use crate::pid::PidGains;
use crate::telemetry::JournalStatus;

/// Titre d'un groupe de réglages dans une grille.
fn group(title: &str) -> RichText {
    RichText::new(title).family(theme::semibold()).size(13.0).color(theme::GOLD)
}

/// Une ligne de grille « libellé : valeur réglable ».
fn row(ui: &mut egui::Ui, label: &str, value: &mut f64, range: RangeInclusive<f64>, speed: f64, suffix: &str, hint: &str) {
    let response = ui.label(label);
    if !hint.is_empty() {
        response.on_hover_text(hint);
    }
    ui.add(egui::DragValue::new(value).range(range).speed(speed).suffix(suffix).max_decimals(3));
    ui.end_row();
}

/// Place gardée à la colonne des valeurs d'une grille (px) : la plus large valeur qui ne passe pas
/// à la ligne (réglage avec son unité, « 5.0 % avant l'allumage prévu ») tient dedans.
const VALUE_MIN_WIDTH: f32 = 240.0;
/// Espace entre les libellés et les valeurs (px).
const COLUMN_GAP: f32 = 14.0;

/// Grille « libellé : valeur » à deux colonnes, qui tient dans la largeur de la carte : les libellés
/// passent à la ligne avant de mordre sur la place des valeurs, et la colonne des valeurs (cases à
/// cocher comprises) passe à la ligne dans la place qui reste, au lieu d'élargir la carte.
fn grid(ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, contents: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width();
    let max_cell = (width - COLUMN_GAP - VALUE_MIN_WIDTH).max((width - COLUMN_GAP) * 0.5);
    egui::Grid::new(id).num_columns(2).spacing([COLUMN_GAP, 4.0]).max_col_width(max_cell).show(ui, contents);
}

fn gains(ui: &mut egui::Ui, title: &str, g: &mut PidGains) {
    ui.label(group(title));
    ui.end_row();
    row(ui, "  Kp (proportionnel)", &mut g.kp, 0.0..=1000.0, 0.01, "", "Réaction immédiate à l'écart");
    row(ui, "  Ki (intégral, par s)", &mut g.ki, 0.0..=100.0, 0.001, "", "Rattrape l'écart qui dure");
    row(ui, "  Kd (dérivé, × s)", &mut g.kd, 0.0..=1000.0, 0.05, "", "Freine quand la mesure bouge vite");
    row(ui, "  Filtre de la dérivée", &mut g.d_filter_s, 0.0..=60.0, 0.1, " s", "");
}

/// Une ligne de grille pour un seuil de barres stocké en % d'extraction mais affiché comme dans
/// le jeu (insertion : 100 % = enfoncées) quand c'est le sens choisi.
fn rods_row(ui: &mut egui::Ui, label: &str, extraction: &mut f64, inserted_100: bool, hint: &str) {
    let response = ui.label(label);
    if !hint.is_empty() {
        response.on_hover_text(hint);
    }
    let mut shown = if inserted_100 { 100.0 - *extraction } else { *extraction };
    if ui.add(egui::DragValue::new(&mut shown).range(0.0..=100.0).speed(0.5).suffix(" %").max_decimals(1)).changed() {
        *extraction = if inserted_100 { 100.0 - shown } else { shown };
    }
    ui.end_row();
}

pub fn setpoints(ui: &mut egui::Ui, sub: Subsystem, s: &mut Settings, report: Option<&PilotReport>) {
    grid(ui, ("consignes", sub.index()), |ui| match sub {
        Subsystem::Safety => {
            ui.label("Alarmes du jeu");
            ui.checkbox(&mut s.safety.act_on_game_alarm, "enfoncer les barres si le jeu affiche une alarme de température")
                .on_hover_text("L'alarme « température critique » du jeu précède son SCRAM : la sécurité réagit dès qu'elle apparaît.");
            ui.end_row();
            ui.label("SCRAM automatique");
            ui.checkbox(&mut s.safety.auto_scram, format!("au seuil de SCRAM ({:.0} °C)", s.safety.scram_temp))
                .on_hover_text(
                    "Appuie sur le SCRAM du jeu (CORE_SCRAM_BUTTON) si le cœur atteint le seuil de SCRAM ou si le jeu annonce une \
                     fusion imminente. Seulement quand « Sécurités » est en AUTO.",
                );
            ui.end_row();
            ui.label(RichText::new("Les seuils de température se règlent sur la page du cœur.").small().color(theme::MUTED));
            ui.end_row();
        }
        Subsystem::Grid => {
            let g = &mut s.grid;
            ui.label("Réarmement");
            ui.checkbox(&mut g.rearm, "rebrancher un banc resté débranché, interrupteur sur marche").on_hover_text(
                "Dans le jeu, l'interrupteur d'un banc ne le branche qu'au moment où on l'actionne : un banc construit ou réparé \
                 alors que son interrupteur était déjà sur marche reste débranché (0 MW). En AUTO, le pilote coupe puis remet \
                 son interrupteur.",
            );
            ui.end_row();
            row(
                ui,
                "Capacité d'un banc (secours)",
                &mut g.bank_nominal_mw,
                1.0..=10_000.0,
                1.0,
                " MW",
                "Le pilote la mesure dans le jeu dès qu'un banc est branché (capacité annoncée ÷ bancs branchés) : elle suit la \
                 classe et les améliorations de tes bancs. Ce réglage ne sert que tant qu'aucun banc n'est branché. Classe A 90, \
                 B 120, C 250 MW, +10 % par amélioration achetée",
            );
            ui.label("Transformateurs installés").on_hover_text(
                "Le jeu ne donne rien sur les transformateurs (ni nombre, ni classe) : règle-les ici à chaque achat. Sert à \
                 estimer leur charge et à plafonner la Demande totale (0 = pas d'estimation)",
            );
            ui.add(egui::DragValue::new(&mut g.transformer_count).range(0..=3));
            ui.end_row();
            row(ui, "Capacité d'un transformateur", &mut g.transformer_mw, 1.0..=10_000.0, 1.0, " MW", "Classe A 150, B 250, C 350 MW, +10 % par amélioration achetée");
            ui.label("Disjoncteurs, transformateurs");
            ui.label(RichText::new("à manœuvrer dans le jeu : l'API ne les commande pas").small().color(theme::MUTED));
            ui.end_row();
        }
        Subsystem::Rods => {
            core_program(ui, s, report);
            row(ui, "Température cœur visée", &mut s.rods.target_temp, 50.0..=700.0, 1.0, " °C", "Zone verte du cadran du jeu : 300-400 °C");
            startup_profile(ui, s);
            row(
                ui,
                "Vitesse de chauffe (profil Lent)",
                &mut s.rods.heatup_rate,
                0.01..=5.0,
                0.01,
                " °C/s",
                "Montée en température limitée, comme dans une vraie centrale. 0,25 °C/s ≈ 120 °C par heure de jeu \
                 (1 minute de jeu ≈ 8 s) : environ 22 min pour passer de 20 à 350 °C. Moyen la double, Rapide la triple \
                 (au plus 40 % du seuil de l'insertion de sécurité)",
            );
            row(
                ui,
                "Alarme au-dessus de",
                &mut s.safety.alarm_temp,
                50.0..=700.0,
                1.0,
                " °C",
                "Alerte rouge ; si le bore est en AUTO, borication d'urgence tant que le cœur ne refroidit pas",
            );
            row(
                ui,
                "Insertion de sécurité au-dessus de",
                &mut s.safety.action_temp,
                50.0..=700.0,
                1.0,
                " °C",
                "Si « Sécurités » est en AUTO, les barres sont enfoncées par paliers, jusqu'au bout s'il le faut",
            );
            row(
                ui,
                "SCRAM automatique à",
                &mut s.safety.scram_temp,
                50.0..=700.0,
                1.0,
                " °C",
                "Bouton SCRAM du jeu, si « Sécurités » est en AUTO et le SCRAM automatique coché (page Sécurités)",
            );
        }
        Subsystem::Boron => {
            let inv = s.commands.rods_100_is_inserted;
            let (word, more, less) = if inv { ("Insertion", "au-dessus de", "sous") } else { ("Extraction", "sous", "au-dessus de") };
            rods_row(ui, &format!("Bore si {} {more}", word.to_lowercase()), &mut s.boron.too_inserted, inv, "Barres trop enfoncées : petites injections de bore");
            let (low, high) = if inv { (&mut s.boron.band_high, &mut s.boron.band_low) } else { (&mut s.boron.band_low, &mut s.boron.band_high) };
            rods_row(ui, &format!("{word} idéale de"), low, inv, "On arrête les corrections dans cette plage");
            rods_row(ui, "à", high, inv, "");
            rods_row(
                ui,
                &format!("Dilution si {} {less}", word.to_lowercase()),
                &mut s.boron.too_withdrawn,
                inv,
                "En puissance : barres trop sorties, petites dilutions (filtre). Au démarrage : barres assez sorties pour diluer si le cœur ne chauffe pas",
            );
            ui.label("À l'arrêt");
            ui.checkbox(&mut s.boron.shutdown_boration, "préparer la dose de bore (barres enfoncées à fond)")
                .on_hover_text("Préborication avant un démarrage, reborication après un arrêt : injection continue jusqu'à la dose, jamais de dilution");
            ui.end_row();
            if s.boron.shutdown_boration {
                let max = s.boron.max_ppm.max(0.0);
                row(ui, "Dose à l'arrêt", &mut s.boron.shutdown_ppm, 0.0..=max, 5.0, " ppm", "Concentration visée avant le démarrage (700 ppm par défaut)");
            }
            ui.label("Au démarrage");
            ui.checkbox(&mut s.boron.startup_dilution, "diluer si les barres sont hautes et que le cœur ne chauffe pas")
                .on_hover_text("Approche de la criticité : à-coups de dilution, arrêtés dès que le cœur chauffe");
            ui.end_row();
        }
        Subsystem::Primary => {
            row(ui, "Vitesse des pompes", &mut s.primary.speed, 0.0..=100.0, 0.5, " %", "Au-delà de 50 %, peu utile d'après les joueurs");
        }
        Subsystem::Pressurizer => {
            row(ui, "Aspersion au-delà de service +", &mut s.pressurizer.spray_open_above, 0.0..=100.0, 0.5, " bar", "Vanne de refroidissement");
            row(ui, "Évent au-delà de service +", &mut s.pressurizer.vent_open_above, 0.0..=100.0, 0.5, " bar", "Vanne de purge");
        }
        Subsystem::SteamGen => {
            let x = &mut s.steam_gen;
            row(ui, "Niveau visé en puissance", &mut x.target_power, 5.0..=95.0, 0.5, " %", "Bande normale du jeu 60-70 % (le jeu vise 65 %)");
            row(
                ui,
                "au démarrage",
                &mut x.target_startup,
                5.0..=95.0,
                0.5,
                " %",
                "Un peu plus bas : quand la vapeur commence à partir vers les turbines, l'eau du GV gonfle",
            );
            row(
                ui,
                "en baisse / mise à l'arrêt",
                &mut x.target_lowering,
                5.0..=95.0,
                0.5,
                " %",
                "Un peu plus haut : quand la vapeur se coupe, l'eau se tasse, et il faut de quoi évacuer la chaleur résiduelle",
            );
            row(ui, "à l'arrêt", &mut x.target_shutdown, 5.0..=95.0, 0.5, " %", "GV des circuits en service remplis avant le démarrage");
            row(ui, "Démarrage du réacteur à partir de", &mut x.ready_level, 0.0..=100.0, 0.5, " %", "Niveau des GV en service exigé avant de sortir les barres (60 % dans la procédure du jeu)");
            row(
                ui,
                "Limite basse",
                &mut x.low_limit,
                0.0..=100.0,
                0.5,
                " %",
                "Alerte (danger du jeu sous 55 %) ; centrale chaude, la pompe est poussée jusqu'à 100 % à 10 points en dessous",
            );
            row(ui, "Limite haute", &mut x.high_limit, 0.0..=100.0, 0.5, " %", "Alerte (danger du jeu au-delà de 75 %) ; la pompe est réduite jusqu'à l'arrêt à 10 points au-dessus");
            ui.label("Évents");
            ui.checkbox(&mut x.vent_control, "fermés au démarrage et en production, ouverts en surpression")
                .on_hover_text("La pression doit monter (vers 60 bar) et la vapeur aller aux turbines. À l'arrêt, le pilote n'y touche pas.");
            ui.end_row();
            if x.vent_control {
                row(ui, "Évent ouvert au-delà de", &mut x.vent_open_above, 1.0..=300.0, 0.5, " bar", "Refermé sous le seuil des réglages avancés");
            }
            ui.label("Purge");
            ui.checkbox(&mut x.drain_enabled, "vider un GV trop plein").on_hover_text("Vanne VALVULA_DRAIN_EVA0x, refermée une fois le niveau revenu");
            ui.end_row();
        }
        Subsystem::Turbine => {
            ui.label("Consigne");
            ui.checkbox(&mut s.turbine.follow_demand, "suivre la demande du réseau");
            ui.end_row();
            if s.turbine.follow_demand {
                row(
                    ui,
                    "Marge au-dessus de la demande",
                    &mut s.turbine.demand_margin_pct,
                    0.0..=10.0,
                    0.5,
                    " %",
                    "Le réseau tolère jusqu'à +10 % ; il faut au moins 90 % de la demande sur l'heure. La vanne \
                     d'admission du jeu ne va qu'au % près (≈ 6 MW par cran) : le pilote prend le cran le plus proche \
                     de demande + marge qui reste au-dessus de la demande, le surplus part aux bancs de résistances",
                );
            } else {
                row(ui, "Puissance visée", &mut s.turbine.target_mw, 0.0..=5000.0, 1.0, " MW", "");
            }
            total_demand(ui, s);
            ui.label("En service").on_hover_text(
                "Turbines que le pilote conduit. Décochée, une turbine est laissée au joueur : le pilote n'y touche plus \
                 (ni admission, ni contournement). Utile quand la demande est faible.",
            );
            ui.horizontal_wrapped(|ui| {
                for (i, on) in s.turbine.in_service.iter_mut().enumerate() {
                    ui.checkbox(on, format!("turbine {}", i + 1));
                }
            });
            ui.end_row();
            ui.label("Couplage");
            ui.label(RichText::new("à faire par toi : synchroscope en haut, puis disjoncteur").small().color(theme::MUTED))
                .on_hover_text(
                    "Le jeu ne laisse pas l'API manœuvrer les disjoncteurs des alternateurs. Le pilote amène la turbine à \
                     3 060 tr/min et la tient, puis te demande de coupler ; à la mise à l'arrêt, il la décharge et te \
                     demande d'ouvrir le disjoncteur.",
                );
            ui.end_row();
            if report.is_some_and(|r| r.key.turbine_tripped) {
                ui.label(RichText::new("Déclenchées").color(theme::RED));
                ui.label(RichText::new("vérifie-les dans le jeu, puis « Réarmer les turbines » en haut de la page").small().color(theme::RED));
                ui.end_row();
            }
        }
        Subsystem::Condenser => {
            let x = &mut s.condenser;
            row(ui, "Température visée", &mut x.temp_target, 10.0..=90.0, 0.5, " °C", "Plus froid = meilleur vide ; la circulation ralentit si le condenseur est froid");
            row(ui, "Circulation minimale", &mut x.circ_min_speed, 0.0..=100.0, 0.5, " %", "Dès qu'un circuit est en service : 33 % dans la procédure du jeu (étape P6)");
            row(ui, "Vide établi à", &mut x.vacuum_ready_pressure, 0.01..=1.0, 0.005, " bar", "Vide opérationnel du jeu (0,1 bar) : pompe en OPERATIONAL, turbines autorisées");
            ui.label("Train de vide");
            ui.checkbox(&mut x.ejectors, "éjecteurs (SMSI / OMSI) pilotés").on_hover_text(
                "Ils remplissent le réservoir de rétention dont la pompe à vide tire son eau : SMSI à 100 % jusqu'à 45 %, \
                 pompe à vide ensuite, puis rétention tenue à 50 % (SMSI jusqu'à 50 %, OMSI 15-30 %).",
            );
            ui.end_row();
            row(ui, "Pompe à vide démarrée à", &mut x.retention_start, 1.0..=99.0, 0.5, " % de rétention", "45 % dans la procédure du jeu (étape P12_C2)");
            row(ui, "Rétention tenue à", &mut x.retention_target, 1.0..=99.0, 0.5, " %", "50 % dans le régulateur du jeu");
            ui.label("Niveau d'eau");
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut x.makeup_enabled, "appoint auto");
                ui.checkbox(&mut x.purge_enabled, "purge auto");
            });
            ui.end_row();
            row(ui, "Appoint : marche sous", &mut x.makeup_on_below, 0.0..=100.0, 0.5, " %", "Plus tôt quand les GV se remplissent depuis le condenseur");
            row(ui, "arrêt au-dessus de", &mut x.makeup_off_above, 0.0..=100.0, 0.5, " %", "");
            row(ui, "Purge : ouverte au-dessus de", &mut x.purge_open_above, 0.0..=100.0, 0.5, " %", "Vanne VALVULA_PURGA_C2_01");
            row(ui, "refermée sous", &mut x.purge_close_below, 0.0..=100.0, 0.5, " %", "");
        }
    });
}

/// Programme du cœur en cours. Les ordres (démarrer, mettre à l'arrêt) sont des boutons en haut de la page.
fn core_program(ui: &mut egui::Ui, s: &Settings, report: Option<&PilotReport>) {
    ui.label("Programme");
    let (text, color) = match report.and_then(|r| r.key.core_program) {
        Some(CoreProgram::Shutdown) => ("à l'arrêt", theme::BLUE),
        Some(CoreProgram::Run) => ("démarrage et production", theme::GREEN),
        Some(CoreProgram::Stop) => ("mise à l'arrêt en cours", theme::AMBER),
        None if s.modes.is_active(Subsystem::Rods) => ("en attente des mesures du jeu…", theme::MUTED),
        None => ("passe le cœur en ESSAI ou AUTO pour lui donner un ordre", theme::MUTED),
    };
    ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
    ui.end_row();
}

/// Événement « Demande totale » du jeu : Non, Auto ou Forcé, et la limite de production.
fn total_demand(ui: &mut egui::Ui, s: &mut Settings) {
    use crate::control::settings::TotalDemandMode;
    ui.label("Demande totale").on_hover_text(
        "Événement du jeu : pendant 1 à 3 jours, la ville prend tout ce que tu produis, chaque MW est payé, et \
         l'excédent au-delà de la puissance installée rapporte double par tranche de 10 % (×2 à 110 %, ×4 à 120 %, \
         ×16 au plus). L'API ne dit pas s'il est en cours : le pilote le repère au surplus que le jeu n'envoie plus aux \
         bancs de résistances. Sécurités du cœur, GV et condenseur inchangées.",
    );
    let options = TotalDemandMode::ALL.map(|mode| {
        let hint = match mode {
            TotalDemandMode::Off => "La production suit toujours la demande",
            TotalDemandMode::Auto => {
                "Production au maximum tant que le pilote voit l'événement en cours, retour rapide à la demande quand \
                 le surplus repart aux bancs de résistances (fin de l'événement)"
            }
            TotalDemandMode::Forced => {
                "Production au maximum tout de suite, événement repéré ou non. Sans l'événement, le surplus part aux \
                 bancs de résistances (le pilote te prévient)"
            }
        };
        (mode, mode.label(), hint)
    });
    widgets::choice(ui, &mut s.turbine.total_demand, &options);
    ui.end_row();
    if s.turbine.total_demand != TotalDemandMode::Off {
        row(
            ui,
            "Limite (% de la puissance installée)",
            &mut s.turbine.total_demand_limit_pct,
            10.0..=150.0,
            1.0,
            " %",
            "Puissance installée : POWER_MAX_THEORETICAL_PLANT_OUTPUT_MW (base des primes du jeu). Chaque alternateur va \
             au plus à ce % de couple, jamais moins de 100 % ; au-delà de 100 %, le jeu l'use plus vite. Toujours sous la \
             capacité des transformateurs réglée sur la page du poste électrique",
        );
        row(
            ui,
            "Montée pendant l'événement",
            &mut s.turbine.total_demand_rise_pct_s,
            0.01..=10.0,
            0.01,
            " %/s",
            "En % de la puissance des alternateurs couplés par seconde (0,25 %/s = 1 MW/s pour un alternateur de 400 MW, \
             3 MW/s pour trois) : la montée suit la taille de la centrale. Suspendue si le cœur passe 8 °C sous sa cible, \
             si un GV approche du seuil « admission bloquée » ou manque d'eau, ou si le vide du condenseur se dégrade",
        );
    }
}

/// Choix du profil de démarrage du cœur (Lent, Moyen, Rapide) et ce qu'il donne.
fn startup_profile(ui: &mut egui::Ui, s: &mut Settings) {
    use crate::control::settings::StartupProfile;
    ui.label("Profil de démarrage").on_hover_text(
        "Règle ensemble l'approche de la criticité, la vitesse de chauffe et la cadence de la dilution au démarrage. \
         Ne change pas la limite anti-pic de puissance (xénon), les seuils de sécurité, ni la conduite en puissance.",
    );
    let options = StartupProfile::ALL.map(|profile| {
        let hint = match profile {
            StartupProfile::Slow => "Réglages de la page tels quels (le démarrage habituel)",
            StartupProfile::Medium => {
                "Chauffe et approche fine 2 fois plus rapides, dilution au démarrage plus fréquente (45 s d'attente au lieu de 60 s)"
            }
            StartupProfile::Fast => {
                "Chauffe et approche fine 3 fois plus rapides, dilution au démarrage deux fois plus fréquente. \
                 Chauffe plafonnée à 40 % du seuil de l'insertion de sécurité"
            }
        };
        (profile, profile.label(), hint)
    });
    widgets::choice(ui, &mut s.rods.startup_profile, &options);
    ui.end_row();
    let t = s.startup();
    let minutes = (s.rods.target_temp - 20.0).max(0.0) / t.heatup_rate.max(0.01) / 60.0;
    ui.label("");
    ui.label(
        RichText::new(format!(
            "chauffe à {:.2} °C/s (≈ {minutes:.0} min de 20 à {:.0} °C), approche fine à {:.2} %/s",
            t.heatup_rate, s.rods.target_temp, t.approach_rate
        ))
        .small()
        .color(theme::MUTED),
    );
    ui.end_row();
}

pub fn advanced(ui: &mut egui::Ui, sub: Subsystem, s: &mut Settings) {
    grid(ui, ("avance_grille", sub.index()), |ui| match sub {
        Subsystem::Safety => {
            let x = &mut s.safety;
            row(ui, "Action si le cœur monte de plus de", &mut x.temp_rate_act, 0.1..=50.0, 0.05, " °C/s", "");
            row(ui, "Palier d'insertion", &mut x.insert_step, 0.5..=50.0, 0.5, " %", "");
            row(ui, "Intervalle entre paliers", &mut x.insert_interval_s, 1.0..=600.0, 1.0, " s", "");
            row(ui, "Décharge pressuriseur : service +", &mut x.relief_open_above, 1.0..=150.0, 0.5, " bar", "");
            row(ui, "relâchée sous service +", &mut x.relief_close_below, -50.0..=150.0, 0.5, " bar", "");
            row(ui, "GV forcé à 100 % sous", &mut x.sg_low_level, 0.0..=100.0, 0.5, " %", "");
            row(ui, "Alerte pression du cœur au-delà de", &mut x.core_pressure_alert, 1.0..=500.0, 1.0, " bar", "Rouge au-dessus de 256 bar sur le cadran");
        }
        Subsystem::Grid => {
            let g = &mut s.grid;
            row(ui, "Réarmer après", &mut g.rearm_after_s, 2.0..=600.0, 1.0, " s", "Banc débranché, interrupteur sur marche, depuis ce temps (s de jeu)");
            ui.label("Réarmements par banc").on_hover_text("Au-delà, le pilote te le signale (barres absentes, maintenance, levier de dérivation…)");
            ui.add(egui::DragValue::new(&mut g.rearm_attempts).range(0..=10));
            ui.end_row();
            row(ui, "Alerte bancs chargés au-delà de", &mut g.load_alert_pct, 10.0..=200.0, 1.0, " %", "De leur capacité branchée, pendant 20 s");
            row(
                ui,
                "Alerte transformateurs au-delà de",
                &mut g.transformer_alert_pct,
                10.0..=200.0,
                1.0,
                " %",
                "Charge estimée, pendant 30 s ; le jeu les abîme au-delà de 120 %",
            );
        }
        Subsystem::Rods => {
            let x = &mut s.rods;
            row(ui, "Rampe de la consigne en puissance", &mut x.temp_ramp, 0.01..=10.0, 0.01, " °C/s", "Quand tu changes la température visée");
            ui.label(group("Démarrage"));
            ui.end_row();
            let inv = s.commands.rods_100_is_inserted;
            row(
                ui,
                "  Sortie rapide jusqu'à",
                &mut x.approach_margin,
                0.0..=20.0,
                0.1,
                " % avant l'allumage prévu",
                "Les barres sortent vite jusqu'à cette marge avant la position où le modèle du cœur prévoit l'allumage \
                 (marge doublée tant que le modèle n'a pas vu ce cœur s'allumer)",
            );
            row(ui, "  Vitesse de la sortie rapide", &mut x.approach_fast_rate, 0.05..=20.0, 0.05, " %/s", "Le jeu limite de toute façon la vitesse des barres");
            row(
                ui,
                "  Approche fine (profil Lent)",
                &mut x.approach_rate,
                0.005..=5.0,
                0.005,
                " %/s",
                "Près de la position d'allumage prévue : le pilote s'arrête dès que le jeu annonce de la chaleur (CORE_FACTOR). \
                 Moyen la double, Rapide la triple",
            );
            row(
                ui,
                "  Sans CORE_FACTOR : paliers de",
                &mut x.approach_increment,
                0.2..=50.0,
                0.1,
                " %",
                "Secours si le jeu ne donne pas CORE_FACTOR : retrait par paliers, puis observation du cœur",
            );
            row(ui, "  Observation après chaque palier", &mut x.approach_wait_s, 0.0..=600.0, 1.0, " s", "Secours sans CORE_FACTOR : le temps de voir si le cœur se met à chauffer");
            row(ui, "  Vitesse de sortie entre deux paliers", &mut x.withdraw_rate, 0.01..=20.0, 0.05, " %/s", "Secours sans CORE_FACTOR");
            row(
                ui,
                "  Consigne jamais à plus de",
                &mut x.ramp_lead,
                1.0..=100.0,
                0.5,
                " °C du cœur",
                "Pendant une rampe (chauffe ou baisse), la consigne attend le cœur s'il ne suit pas",
            );
            ui.label("  Pompes primaires");
            ui.checkbox(&mut x.require_primary_pumps, "exiger une pompe en marche avant de sortir les barres");
            ui.end_row();
            ui.label("  GV et condenseur");
            ui.checkbox(&mut x.require_steam_loops, "exiger GV remplis (pompes secondaires allumées) et circulation du condenseur")
                .on_hover_text("Comme la procédure du jeu : pour chaque circuit en service, pompe secondaire en marche et GV au niveau de démarrage");
            ui.end_row();
            gains(ui, "  PID de la chauffe (CORE_FACTOR par °C/s)", &mut x.heatup_power_gains);
            ui.label(group("Mise à l'arrêt"));
            ui.end_row();
            row(ui, "  Vitesse de baisse", &mut x.cooldown_rate, 0.01..=5.0, 0.01, " °C/s", "Baisse progressive de la température avant d'enfoncer les barres");
            row(
                ui,
                "  Toutes les barres enfoncées sous",
                &mut x.shutdown_temp,
                20.0..=700.0,
                1.0,
                " °C",
                "Fin de la baisse : le pilote enfonce alors toutes les barres",
            );
            ui.label(group("Régulateur"));
            ui.end_row();
            gains(ui, "PID de la température (CORE_FACTOR par °C)", &mut x.power_gains);
            row(
                ui,
                "Hausse max de la chaleur demandée",
                &mut x.power_ramp,
                0.005..=10.0,
                0.005,
                " par s",
                "CORE_FACTOR par seconde. Le jeu compte un pic de puissance (plus d'iode, puis de xénon) au-delà de +0,5 \
                 d'un cycle de ~0,8 s à l'autre (+0,2 en difficulté avancée)",
            );
            row(ui, "Zone morte des barres", &mut x.rod_deadband, 0.0..=5.0, 0.01, " %", "Nouvel ordre seulement si la position voulue a bougé de plus (le double pour changer de sens)");
            row(ui, "Zone morte en température", &mut x.temp_deadband, 0.0..=10.0, 0.05, " °C", "En maintien, pas de correction tant que le cœur est à moins de cet écart de sa consigne");
            row(
                ui,
                "Attente entre deux mouvements",
                &mut x.rod_min_interval_s,
                0.0..=120.0,
                0.5,
                " s",
                "Contre le claquement des barres ; sauf pour enfoncer franchement",
            );
            row(ui, "Écart max ordre / position réelle", &mut x.max_lead, 0.1..=20.0, 0.1, " %", "Les barres sont lentes : on ne demande jamais beaucoup plus loin");
            row(
                ui,
                "Plancher : au-delà de l'allumage de",
                &mut x.onset_margin,
                0.1..=20.0,
                0.1,
                " % d'insertion",
                "Plus enfoncées que la position d'allumage, les barres n'ont plus d'effet : le régulateur s'arrête à cette marge",
            );
            rods_row(
                ui,
                if inv { "Insertion maximale absolue" } else { "Extraction minimale absolue" },
                &mut x.regulation_floor,
                inv,
                "Plancher absolu du régulateur : 99 % d'insertion par défaut. Au-delà, seuls la sécurité et l'ordre d'arrêt enfoncent les barres",
            );
            row(ui, "Extraction maximale", &mut x.max_extraction, 0.0..=100.0, 0.5, " %", "");
            row(ui, "Alerte de dérive au-delà de", &mut x.drift_alert, 1.0..=200.0, 0.5, " °C", "");
            ui.label(group("Modèle du cœur"));
            ui.end_row();
            ui.label("  Apprentissage");
            ui.checkbox(&mut x.learn_model, "apprendre en regardant le jeu (position d'allumage, sensibilité des barres)");
            ui.end_row();
            ui.label("");
            if ui
                .button("Oublier le modèle appris")
                .on_hover_text(
                    "Le modèle repart des valeurs mesurées dans ta partie le 2026-12-17 (allumage à 96,46 % d'insertion, \
                     0,91 de CORE_FACTOR par % sans bore). Enregistré dans data/modele_coeur.json.",
                )
                .clicked()
            {
                x.reset_model();
            }
            ui.end_row();
        }
        Subsystem::Boron => {
            let x = &mut s.boron;
            row(ui, "Injection : débit", &mut x.inject_rate, 0.0..=100.0, 0.5, " g/min", "CHEM_BORON_DOSAGE_ORDERED_RATE pendant un à-coup");
            row(ui, "Injection : durée d'un à-coup", &mut x.inject_pulse_s, 0.5..=600.0, 0.5, " s", "");
            row(ui, "Dilution : vitesse du filtre", &mut x.dilute_speed, 0.0..=100.0, 0.5, " %", "CHEM_BORON_FILTER_ORDERED_SPEED pendant un à-coup");
            row(ui, "Dilution : durée d'un à-coup", &mut x.dilute_pulse_s, 0.5..=600.0, 0.5, " s", "");
            row(ui, "Attente entre deux à-coups", &mut x.wait_s, 0.0..=3600.0, 1.0, " s", "");
            row(ui, "Filtre au repos", &mut x.filter_idle, 0.0..=100.0, 0.5, " %", "");
            row(ui, "Bore maximal", &mut x.max_ppm, 0.0..=20000.0, 10.0, " ppm", "");
            row(ui, "Cœur jugé stable sous", &mut x.max_temp_rate, 0.01..=10.0, 0.01, " °C/s", "");
            ui.label(group("À l'arrêt"));
            ui.end_row();
            row(ui, "  Débit d'injection", &mut x.shutdown_inject_rate, 0.0..=100.0, 0.5, " g/min", "Injection continue, barres enfoncées à fond");
            row(ui, "  Reprise sous la dose de", &mut x.shutdown_band, 0.0..=500.0, 1.0, " ppm", "");
            ui.label(group("Au démarrage"));
            ui.end_row();
            row(ui, "  Durée d'un à-coup de dilution", &mut x.startup_pulse_s, 0.5..=600.0, 0.5, " s", "");
            row(
                ui,
                "  Attente après un à-coup (profil Lent)",
                &mut x.startup_wait_s,
                0.0..=3600.0,
                1.0,
                " s",
                "Le temps de voir si le cœur se met à chauffer. Profil Moyen : 75 % de cette attente, Rapide : la moitié",
            );
            row(ui, "  Jamais sous", &mut x.startup_min_ppm, 0.0..=20000.0, 5.0, " ppm", "");
            let ph = &mut s.phase;
            ui.label(group("Phases (communes à tout le pilote)"));
            ui.end_row();
            row(
                ui,
                "  Puissance : cœur au-dessus de consigne −",
                &mut ph.power_margin,
                0.0..=500.0,
                1.0,
                " °C",
                "En dessous, on est au démarrage (ou en baisse si l'on vient de la puissance)",
            );
            row(ui, "  On quitte la puissance encore", &mut ph.power_hysteresis, 0.0..=200.0, 1.0, " °C plus bas", "Évite les allers-retours");
            row(ui, "  Puissance stable après", &mut ph.stable_delay_s, 0.0..=3600.0, 1.0, " s", "Le bore ne corrige les barres qu'une fois stable");
            row(ui, "  Le cœur « chauffe » au-delà de", &mut ph.heating_rate, 0.0..=10.0, 0.01, " °C/s", "");
        }
        Subsystem::Primary => {
            row(ui, "Rampe", &mut s.primary.ramp, 0.1..=50.0, 0.1, " %/s", "");
        }
        Subsystem::Pressurizer => {
            let x = &mut s.pressurizer;
            row(ui, "Aspersion refermée sous service +", &mut x.spray_close_below, -50.0..=100.0, 0.5, " bar", "");
            row(ui, "Évent refermé sous service +", &mut x.vent_close_below, -50.0..=100.0, 0.5, " bar", "");
            row(ui, "Alerte pression basse : service −", &mut x.low_alert, 0.0..=200.0, 0.5, " bar", "");
            row(ui, "Alerte pression haute : service +", &mut x.high_alert, 0.0..=200.0, 0.5, " bar", "");
            row(ui, "Pression de service par défaut", &mut x.default_operative, 1.0..=400.0, 1.0, " bar", "Utilisée si le jeu ne donne pas PRESSURIZER_PRESSURE_OPERATIVE");
        }
        Subsystem::SteamGen => {
            let x = &mut s.steam_gen;
            row(ui, "Capacité d'un GV", &mut x.capacity, 1000.0..=1_000_000.0, 100.0, "", "Secours seulement : le pilote prend le volume maximal de chaque GV donné par le jeu (VALVE_PANEL_JSON, 60 000 au départ) dès qu'il l'a lu");
            ui.label("Anticipation (trois éléments)");
            ui.checkbox(&mut x.feedforward, "la pompe suit la vapeur qui sort")
                .on_hover_text("Comme dans un vrai REP : autant d'eau que de vapeur, le PID corrige le niveau. Décoché : le niveau seul commande.");
            ui.end_row();
            row(ui, "  Coefficient", &mut x.ff_gain, 0.0..=3.0, 0.01, "", "1 = autant d'eau que de vapeur");
            row(
                ui,
                "  Pleine au-delà de",
                &mut x.ff_full_above_steam_pct,
                1.0..=100.0,
                0.5,
                " % de vapeur",
                "En % du débit de vapeur nominal d'un GV (50 dans le jeu de base) : la même quantité de vapeur quelle que soit la \
                 pompe (améliorée ou pas). En dessous (peu de vapeur, démarrage), elle entre en jeu progressivement",
            );
            gains(ui, "PID niveau → pompe secondaire (% par %)", &mut x.gains);
            row(ui, "Vitesse min des pompes", &mut x.min_speed, 0.0..=100.0, 0.5, " %", "");
            row(ui, "Vitesse max des pompes", &mut x.max_speed, 0.0..=100.0, 0.5, " %", "");
            row(ui, "Remplissage à l'arrêt : pompes limitées à", &mut x.fill_max_speed, 0.0..=100.0, 0.5, " %", "Les sauvegardes passent outre");
            row(ui, "En puissance, jamais sous", &mut x.power_min_speed, 0.0..=100.0, 0.5, " %", "Tant que de la vapeur sort, sauf GV trop plein");
            row(ui, "Variation max", &mut x.rate, 0.1..=100.0, 0.1, " %/s", "");
            row(ui, "Évent refermé sous", &mut x.vent_close_below, 0.0..=300.0, 0.5, " bar", "");
            row(ui, "Pression visée (repère)", &mut x.pressure_target, 1.0..=300.0, 0.5, " bar", "Tenue par le cœur et les turbines");
            row(ui, "Alerte pression basse sous", &mut x.pressure_low_alert, 0.0..=300.0, 0.5, " bar", "En puissance : il manque de vapeur");
            row(ui, "Alerte pression haute au-delà de", &mut x.pressure_high_alert, 0.0..=300.0, 0.5, " bar", "");
            row(ui, "Purge ouverte au-delà de", &mut x.drain_above, 0.0..=100.0, 0.5, " %", "");
            row(ui, "refermée sous", &mut x.drain_below, 0.0..=100.0, 0.5, " %", "");
            ui.label("Vannes du circuit");
            ui.checkbox(&mut x.open_loop_valves, "ouvrir celles du circuit en service si elles sont fermées")
                .on_hover_text("VALVULA_SALIDA_CONDENSADOR_0x et VALVULA_ENTRADA_CONDENSADOR_0x, comme le fait le jeu à l'étape P11");
            ui.end_row();
        }
        Subsystem::Turbine => {
            let x = &mut s.turbine;
            ui.label(group("Montée en vitesse"));
            ui.end_row();
            row(ui, "Lancement si GV au-dessus de", &mut x.roll_pressure, 0.0..=300.0, 0.5, " bar", "Pression du GV de la turbine (et condenseur prêt, réacteur en puissance)");
            row(ui, "Vitesse de synchro", &mut x.sync_rpm, 100.0..=5000.0, 1.0, " tr/min", "3 060 tr/min dans le jeu");
            row(ui, "Prête à coupler à ±", &mut x.sync_band, 1.0..=200.0, 0.5, " tr/min", "");
            row(ui, "Accélération", &mut x.roll_rate, 0.1..=200.0, 0.5, " tr/min/s", "Plus doux sur les 200 derniers tr/min");
            row(ui, "Admission max", &mut x.roll_max_opening, 1.0..=100.0, 0.5, " %", "Pendant la montée en vitesse");
            row(ui, "Variation max", &mut x.roll_valve_rate, 0.05..=50.0, 0.05, " %/s", "Pendant la montée en vitesse");
            row(ui, "Couple max", &mut x.roll_torque_max, 5.0..=100.0, 0.5, " %", "Découplée, la turbine produit déjà ≈ alternateur (400 MW de base) × couple × vitesse / 3 060, qui ne vont que dans les bancs de résistances : plus bas = moins de MW, mais montée plus lente. Jamais sous 5 % (le pilote tient 4 % au moins, le jeu fait ralentir la turbine sous 2 %)");
            row(ui, "Part des bancs de résistances", &mut x.resistor_share_pct, 10.0..=100.0, 1.0, " %", "Puissance découplée permise pendant la montée, en % de la capacité des bancs annoncée par le jeu (RES_ABSORPTION_CAPACITY_MW), partagée entre les turbines découplées. L'admission est bridée sur les MW mesurés. Bancs à 0 MW : pas de montée ; bancs trop petits pour deux : une turbine à la fois");
            gains(ui, "PID vitesse → admission (% par tr/min)", &mut x.roll_gains);
            ui.label(group("En charge"));
            ui.end_row();
            row(ui, "Rampe de la consigne", &mut x.ramp_pct_s, 0.01..=20.0, 0.05, " %/s", "Par turbine couplée, en % de son alternateur par seconde (0,5 %/s = 2 MW/s pour 400 MW, 2,8 MW/s pour 560 MW), en montée comme en baisse : la centrale suit la demande aussi vite quelle que soit sa taille. L'alternateur vient de la puissance installée annoncée par le jeu");
            row(ui, "Charge minimale", &mut x.min_load_mw, 0.0..=500.0, 0.5, " MW", "Par turbine couplée (garde-fou). Le pilote garde de toute façon 4 % de couple de l'alternateur annoncé par le jeu ou mesuré (≈ 16 MW pour 400 MW, 22 MW pour 560 MW) : sous 2 %, le jeu fait ralentir l'alternateur");
            gains(ui, "PID puissance → admission (% par MW)", &mut x.power_gains);
            row(ui, "Admission max", &mut x.max_opening, 1.0..=100.0, 0.5, " %", "");
            row(ui, "Variation max", &mut x.rate, 0.1..=100.0, 0.1, " %/s", "");
            row(ui, "Admission bloquée sous", &mut x.min_steam_pressure, 0.0..=300.0, 0.5, " bar", "Pression d'un GV trop basse : il manque de vapeur");
            row(ui, "Alerte d'écart au-delà de", &mut x.drift_alert_pct, 1.0..=100.0, 0.5, " %", "");
            ui.label("Contournement (bypass)");
            ui.checkbox(&mut x.bypass_control, "piloté : tient la pression des GV").on_hover_text(
                "Vers le condenseur, seulement s'il a son vide. Décoché, le contournement est laissé au joueur.",
            );
            ui.end_row();
            row(ui, "Pression vapeur max", &mut x.steam_pressure_max, 1.0..=300.0, 0.5, " bar", "Au-delà, le contournement s'ouvre");
            gains(ui, "PID pression → contournement", &mut x.bypass_gains);
            ui.label(group("Survitesse"));
            ui.end_row();
            row(ui, "Admission fermée au-delà de", &mut x.overspeed_rpm, 100.0..=6000.0, 1.0, " tr/min", "Turbine découplée");
            ui.label("Déclenchement");
            ui.checkbox(&mut x.trip_enabled, "STEAM_TURBINE_TRIP en dernier recours")
                .on_hover_text("Seule utilisation de cette commande : si une turbine dépasse le seuil ci-dessous malgré l'admission fermée");
            ui.end_row();
            row(ui, "au-delà de", &mut x.trip_rpm, 100.0..=6000.0, 1.0, " tr/min", "");
        }
        Subsystem::Condenser => {
            let x = &mut s.condenser;
            gains(ui, "PID température → pompe de circulation", &mut x.circ_gains);
            ui.label("Pompe à vide");
            ui.checkbox(&mut x.vacuum_pump_bool, "commande True / False au lieu de START / STOP")
                .on_hover_text("À cocher si le journal montre la commande START refusée ou sans effet");
            ui.end_row();
            row(ui, "Vide perdu au-delà de", &mut x.vacuum_lost_pressure, 0.01..=1.0, 0.005, " bar", "Pompe à vide de nouveau en STARTUP");
            row(ui, "Pompe à vide arrêtée sous", &mut x.retention_stop, 0.0..=99.0, 0.5, " % de rétention", "Elle tournerait à sec ; relancée au seuil de démarrage");
            row(ui, "SMSI : vapeur des GV min", &mut x.smsi_steam_min, 0.0..=300.0, 0.5, " bar", "Pression d'un GV en service nécessaire pour l'alimenter");
            row(ui, "ouverture pour remplir la rétention", &mut x.smsi_fill_opening, 0.0..=100.0, 1.0, " %", "Pompe à vide arrêtée (100 % dans le jeu)");
            row(ui, "ouverture max en régulation", &mut x.smsi_max, 0.0..=100.0, 1.0, " %", "50 % dans le jeu");
            row(
                ui,
                "contournement pour la SMSI",
                &mut x.smsi_bypass_opening,
                0.0..=100.0,
                1.0,
                " %",
                "La SMSI prend sa vapeur sur la ligne du contournement : les turbines en AUTO l'ouvrent au moins à cette valeur \
                 (SMSI grande ouverte, au prorata sinon), même sans vide",
            );
            row(ui, "OMSI : base", &mut x.omsi_base, 0.0..=100.0, 1.0, " %", "30 % dans le jeu (étape P12_C5)");
            row(ui, "min", &mut x.omsi_min, 0.0..=100.0, 1.0, " %", "15 % dans le jeu");
            row(ui, "max sans vide", &mut x.omsi_max, 0.0..=100.0, 1.0, " %", "60 % dans le jeu");
            gains(ui, "PID rétention → vapeur motrice", &mut x.retention_gains);
            row(ui, "Rétention : capacité", &mut x.retention_capacity, 1.0..=1_000_000.0, 10.0, "", "Secours seulement : le pilote prend le volume maximal donné par le jeu (VALVE_PANEL_JSON, 2 000 au départ) dès qu'il l'a lu");
            row(ui, "Capacité du condenseur", &mut x.capacity, 1000.0..=10_000_000.0, 1000.0, "", "Secours seulement : le pilote prend le volume maximal donné par le jeu (VALVE_PANEL_JSON, 360 000 au départ) dès qu'il l'a lu");
            row(ui, "Alerte vide faible sous", &mut x.vacuum_low_alert, 0.0..=100.0, 0.5, " %", "Quand les turbines produisent ; elles se déchargent s'il y reste");
            row(ui, "Alerte niveau sous", &mut x.level_low_alert, 0.0..=100.0, 0.5, " %", "");
            row(ui, "Alerte niveau au-dessus de", &mut x.level_high_alert, 0.0..=100.0, 0.5, " %", "");
        }
    });
}

/// Carte « Composants améliorés » : facteur de chaque composant, et réglages de secours.
pub fn components_card(ui: &mut egui::Ui, settings: &mut Settings, report: Option<&PilotReport>) {
    ui.label(
        RichText::new(
            "Facteur = effet mesuré ÷ effet de référence (celui avec lequel les réglages ont été faits) : ×2 = composant \
             deux fois plus fort, le pilote divise alors ses gains par 2 (ou raccourcit ses à-coups de bore). Pour les \
             pompes, le jeu annonce leur capacité : le pilote adapte dès qu'elle change, puis affine par la mesure.",
        )
        .small()
        .color(theme::MUTED),
    );
    ui.add_space(4.0);
    match report {
        Some(r) if !r.components.rows.is_empty() => {
            let width = ui.available_width();
            egui::Grid::new("composants").num_columns(2).spacing([14.0, 3.0]).max_col_width(width * 0.7).show(ui, |ui| {
                for row in &r.components.rows {
                    ui.label(RichText::new(&row.name).color(theme::SOFT));
                    let color = if (row.factor - 1.0).abs() < 0.05 { theme::SOFT } else { theme::BLUE };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("×{:.2}", row.factor)).monospace().strong().color(color));
                        ui.label(RichText::new(format!("({}) → {}", row.source, row.adapts)).small());
                        if !row.detail.is_empty() {
                            ui.label(RichText::new(&row.detail).small().monospace().color(theme::MUTED));
                        }
                    });
                    ui.end_row();
                }
            });
            if let Some(message) = &r.components.file_message {
                ui.label(RichText::new(message).color(theme::AMBER));
            }
        }
        _ => {
            ui.label(RichText::new("En attente des premières mesures du jeu…").color(theme::MUTED));
        }
    }
    ui.add_space(4.0);
    egui::CollapsingHeader::new("Réglages des composants (secours)").id_salt("composants_reglages").show(ui, |ui| {
        let k = &mut settings.components;
        ui.label(
            RichText::new(
                "« mesuré » : le pilote suit l'effet mesuré (conseillé). « à la main » : tu donnes le facteur toi-même \
                 (si la mesure se trompe dans ton jeu). « ignoré » : réglages d'origine.",
            )
            .small()
            .color(theme::MUTED),
        );
        grid(ui, "composants_grille", |ui| {
            adaptation_row(ui, "Pompes secondaires (GV)", &mut k.sg_pumps, "PID du niveau des GV divisé par le facteur");
            adaptation_row(ui, "Turbines", &mut k.turbines, "PID de puissance et de vitesse divisés par le facteur");
            adaptation_row(ui, "Pompes primaires", &mut k.primary_pumps, "Facteur d'après la capacité annoncée par le jeu");
            ui.label("");
            ui.checkbox(&mut k.keep_primary_flow, "garder le débit primaire d'origine (vitesse divisée par le facteur)")
                .on_hover_text(
                    "Décoché (conseillé) : une pompe primaire améliorée donne plus de débit, ce qui refroidit mieux le cœur \
                     sans gêner la régulation. Coché : le pilote baisse sa vitesse pour garder le débit d'origine.",
                );
            ui.end_row();
            adaptation_row(ui, "Dosage du bore", &mut k.dosing, "À-coups d'injection raccourcis d'autant");
            adaptation_row(ui, "Filtration du bore", &mut k.filter, "À-coups de dilution raccourcis d'autant");
            row(
                ui,
                "Circulation du condenseur",
                &mut k.condenser,
                0.2..=5.0,
                0.01,
                "",
                "Pas de mesure fiable : facteur à la main (1 = d'origine, 2 = deux fois plus de refroidissement à la même vitesse)",
            );
        });
        ui.add_space(4.0);
        if ui
            .button("Prendre l'état actuel comme référence")
            .on_hover_text(
                "Après avoir réglé les gains à la main pour tes composants actuels : l'effet mesuré maintenant devient la \
                 référence, tous les facteurs repartent de ×1. Enregistré dans data/composants.json.",
            )
            .clicked()
        {
            k.recalibrate();
        }
    });
}

/// Rythmes proposés pour le journal complet (secondes de jeu entre deux lignes, 0 = chaque lecture).
const JOURNAL_RATES: [(f64, &str); 6] = [
    (0.0, "à chaque lecture (10 par seconde à ×1)"),
    (0.2, "toutes les 0,2 s de jeu"),
    (0.5, "toutes les 0,5 s de jeu (conseillé)"),
    (1.0, "toutes les secondes de jeu"),
    (2.0, "toutes les 2 s de jeu"),
    (5.0, "toutes les 5 s de jeu"),
];

/// Carte « Journal complet » : marche / arrêt, rythme, tailles, fichier en cours et dossier.
pub fn journal_card(ui: &mut egui::Ui, settings: &mut Settings, status: &JournalStatus) {
    let j = &mut settings.journal;
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut j.enabled, RichText::new("Enregistrer le journal complet").strong());
        ui.separator();
        if let Some(error) = &status.error {
            ui.label(RichText::new(error).color(theme::RED));
        } else if status.recording {
            theme::status_dot(ui, theme::GREEN);
            ui.label(RichText::new("En cours :").color(theme::GREEN));
            ui.label(RichText::new(status.file.as_deref().unwrap_or("")).monospace());
            ui.label(RichText::new(size_text(status.file_bytes)).strong());
        } else if j.enabled {
            ui.label(RichText::new("En attente des premières mesures du jeu…").color(theme::MUTED));
        } else {
            ui.label(RichText::new("Arrêté : rien n'est enregistré (coeur.csv et commandes.csv continuent).").color(theme::AMBER));
        }
    });
    ui.label(
        RichText::new(format!(
            "{} journal(aux) complet(s) dans le dossier, {} en tout (au-delà de {}, les plus anciens sont effacés).",
            status.files,
            size_text(status.dir_bytes),
            size_text((j.max_total_mb * 1e6) as u64)
        ))
        .small()
        .color(theme::SOFT),
    );
    if status.dropped > 0 {
        ui.label(
            RichText::new(format!(
                "{} ligne(s) non écrite(s) : le disque n'a pas suivi (la lecture du jeu n'a pas été ralentie). Choisis un rythme plus lent.",
                status.dropped
            ))
            .color(theme::AMBER),
        );
    }
    ui.add_space(4.0);
    ui.add_enabled_ui(j.enabled, |ui| {
        grid(ui, "journal_grille", |ui| {
            ui.label("Une ligne")
                .on_hover_text("Toutes les variables du jeu et l'état du pilote. Les commandes, réglages, phases, pauses et coupures sont notés à part, à l'instant près.");
            let current = JOURNAL_RATES
                .iter()
                .find(|(v, _)| (v - j.interval_s).abs() < 1e-9)
                .map_or_else(|| format!("toutes les {} s de jeu", french(j.interval_s)), |(_, t)| t.to_string());
            egui::ComboBox::from_id_salt("journal_rythme").selected_text(current).width(300.0).show_ui(ui, |ui| {
                for (value, text) in JOURNAL_RATES {
                    ui.selectable_value(&mut j.interval_s, value, text);
                }
            });
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut j.every_read_on_alert, "à chaque lecture pendant une alerte critique (pour voir un incident en détail)");
            ui.end_row();
            row(ui, "Taille d'un fichier", &mut j.max_file_mb, 1.0..=2000.0, 1.0, " Mo", "Au-delà, le journal continue dans un fichier « _suite2 », « _suite3 »… (plus facile à envoyer).");
            row(ui, "Place de tous les journaux", &mut j.max_total_mb, 10.0..=100_000.0, 10.0, " Mo", "Au-delà, les journaux complets les plus anciens sont effacés.");
        });
    });
    ui.label(
        RichText::new(
            "Environ 5 à 15 Mo par heure de jeu à 0,5 s, compressé. Pour signaler un problème : ouvre le dossier, prends le fichier \
             « journal_<date>_<heure>.jsonl.gz » de la partie (et ses « _suite » s'il y en a) et joins-le à ton message.",
        )
        .small()
        .color(theme::MUTED),
    );
    ui.add_space(4.0);
    let id = egui::Id::unique("journal_dossier");
    if ui
        .button("Ouvrir le dossier des journaux")
        .on_hover_text(format!("Ouvre {} dans l'explorateur de fichiers.", status.dir.display()))
        .clicked()
    {
        let message = open_folder(&status.dir).err();
        ui.data_mut(|d| d.insert_temp(id, message));
    }
    if let Some(Some(error)) = ui.data(|d| d.get_temp::<Option<String>>(id)) {
        ui.label(RichText::new(format!("Impossible d'ouvrir le dossier : {error}")).color(theme::RED));
    }
}

/// Ouvre un dossier dans l'explorateur de fichiers (le crée s'il n'existe pas encore).
fn open_folder(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = std::path::absolute(dir).map_err(|e| e.to_string())?;
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program).arg(&path).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Taille lisible : « 850 ko », « 12,4 Mo », « 1,6 Go ».
pub(super) fn size_text(bytes: u64) -> String {
    let b = bytes as f64;
    if b < 1e6 {
        format!("{:.0} ko", b / 1e3)
    } else if b < 1e9 {
        format!("{} Mo", french((b / 1e5).round() / 10.0))
    } else {
        format!("{} Go", french((b / 1e8).round() / 10.0))
    }
}

/// Nombre avec une virgule décimale, sans zéros inutiles.
fn french(x: f64) -> String {
    let text = format!("{x:.2}");
    text.trim_end_matches('0').trim_end_matches('.').replace('.', ",")
}

/// Une ligne de réglage d'un groupe de composants : mesuré, à la main (avec son facteur) ou ignoré.
fn adaptation_row(ui: &mut egui::Ui, label: &str, a: &mut Adaptation, hint: &str) {
    ui.label(label).on_hover_text(hint);
    ui.horizontal(|ui| {
        ui.radio_value(&mut a.mode, Adapt::Measured, "mesuré");
        ui.radio_value(&mut a.mode, Adapt::Manual, "à la main");
        ui.add_enabled(a.mode == Adapt::Manual, egui::DragValue::new(&mut a.factor).range(0.2..=5.0).speed(0.01).prefix("×").max_decimals(2));
        ui.radio_value(&mut a.mode, Adapt::Off, "ignoré");
    });
    ui.end_row();
}

pub fn command_format(ui: &mut egui::Ui, settings: &mut Settings) {
    let c = &mut settings.commands;
    ui.horizontal(|ui| {
        ui.label("Séparateur décimal :");
        ui.radio_value(&mut c.decimal, DecimalStyle::Point, "point (65.5)");
        ui.radio_value(&mut c.decimal, DecimalStyle::Comma, "virgule (65,5)");
    });
    ui.horizontal(|ui| {
        ui.label("Booléens :");
        ui.radio_value(&mut c.bools, BoolStyle::Capitalized, "True / False");
        ui.radio_value(&mut c.bools, BoolStyle::Lower, "true / false");
        ui.radio_value(&mut c.bools, BoolStyle::Digit, "1 / 0");
    });
    ui.horizontal(|ui| {
        ui.label("Barres :");
        ui.radio_value(&mut c.rods_100_is_inserted, true, "100 % dans le jeu = enfoncées à fond");
        ui.radio_value(&mut c.rods_100_is_inserted, false, "100 % dans le jeu = sorties à fond");
    });
    ui.label(
        RichText::new(
            "Dans le jeu, 100 % = barres enfoncées à fond (confirmé par le manuel ; réacteur à l'arrêt, \
             RODS_POS_ACTUAL valait 100). Les seuils du bore s'affichent dans ce sens.",
        )
        .small()
        .color(theme::MUTED),
    );
}

/// Page « Commandes » : les dernières commandes calculées par le pilote.
pub fn journal(ui: &mut egui::Ui, report: Option<&PilotReport>) {
    let Some(r) = report else {
        ui.label(RichText::new("Pas encore de données du pilote.").color(theme::MUTED));
        return;
    };
    ui.label(
        RichText::new(format!(
            "{} commande(s) envoyée(s) au jeu depuis le lancement. Les 120 dernières calculées, la plus récente en haut :",
            r.commands_sent
        ))
        .color(theme::SOFT),
    );
    ui.add_space(8.0);
    if r.journal.is_empty() {
        ui.label(RichText::new("Aucune commande pour l'instant : tout est sur OFF, ou rien n'a eu besoin de bouger.").color(theme::MUTED));
        return;
    }
    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        egui::Grid::new("journal").num_columns(5).striped(true).spacing([28.0, 8.0]).show(ui, |ui| {
            for title in ["Quand", "Élément", "Variable", "Valeur", "Résultat"] {
                ui.label(theme::overline(title));
            }
            ui.end_row();
            for e in &r.journal {
                ui.label(RichText::new(format!("il y a {} s", e.at.elapsed().as_secs())).color(theme::MUTED));
                ui.label(super::overview::name(e.subsystem));
                ui.label(RichText::new(&e.variable).monospace().color(theme::SOFT));
                ui.label(RichText::new(&e.value).monospace().color(theme::IVORY));
                match &e.outcome {
                    Outcome::Sent => ui.label(RichText::new("envoyée").color(theme::GREEN)),
                    Outcome::DryRun => ui.label(RichText::new("essai, non envoyée").color(theme::AMBER)),
                    Outcome::Failed(msg) => ui.label(RichText::new(format!("échec : {msg}")).color(theme::RED)),
                };
                ui.end_row();
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::SUBSYSTEMS;
    use crate::ui::overview::ORDER;

    #[test]
    fn consignes_et_reglages_avances_tiennent_dans_leur_carte() {
        // De la colonne la plus étroite (deux colonnes, tout juste) à une très large.
        let narrowest = ((widgets::TWO_COLUMNS_MIN_WIDTH - widgets::GAP) / 2.0).floor() - 2.0 * widgets::CARD_MARGIN;
        let mut settings = Settings::default();
        let report = crate::ui::sample_report(&settings);
        for inner in [narrowest, 458.0, 540.0, 610.0, 760.0, 940.0] {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let mut widths = [0.0_f32; SUBSYSTEMS];
            for _ in 0..4 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 1000.0))),
                    ..Default::default()
                };
                let output = ctx.run_ui(input, |ui| {
                    for sub in ORDER {
                        let zone = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(inner, f32::INFINITY));
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .id_salt(("essai", sub.index()))
                                .max_rect(zone)
                                .layout(egui::Layout::top_down(egui::Align::LEFT)),
                        );
                        setpoints(&mut child, sub, &mut settings, Some(&report));
                        advanced(&mut child, sub, &mut settings);
                        widths[sub.index()] = child.min_rect().width();
                    }
                });
                output.drop_without_applying_deltas();
            }
            for sub in ORDER {
                assert!(widths[sub.index()] <= inner + 0.5, "{sub:?} : {:.1} px pour {inner:.1}", widths[sub.index()]);
            }
        }
    }
}
