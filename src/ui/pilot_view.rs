//! Réglages de chaque élément (consignes et réglages avancés), outils du pilote (composants, journal
//! complet, format des commandes) et page « Commandes ». La mise en page est dans `overview`,
//! `element_view` et `app`.

use std::ops::RangeInclusive;
use std::path::Path;

use eframe::egui::{self, RichText};

use crate::lang::{self, tr};
use super::{theme, widgets};
use crate::control::gauges::PumpGauge;
use crate::control::settings::{Adapt, Adaptation, BoolStyle, DecimalStyle, OperatingProfile, SafetySettings};
use crate::control::{CoreOrder, CoreProgram, Outcome, PilotReport, Settings, Subsystem};
use crate::pid::PidGains;
use crate::telemetry::JournalStatus;

/// Explication d'un réglage au survol, y compris quand il est grisé.
trait Hint {
    fn hint(self, text: &str) -> Self;
}

impl Hint for egui::Response {
    fn hint(self, text: &str) -> Self {
        if text.is_empty() { self } else { self.on_hover_text(text).on_disabled_hover_text(text) }
    }
}

/// Titre d'un groupe de réglages dans une grille.
fn group(title: &str) -> RichText {
    RichText::new(title).family(theme::semibold()).size(13.0).color(theme::GOLD)
}

/// Une ligne de grille « libellé : valeur réglable ».
fn row(ui: &mut egui::Ui, label: &str, value: &mut f64, range: RangeInclusive<f64>, speed: f64, suffix: &str, hint: &str) {
    ui.label(label).hint(hint);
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

/// Force d'un régulateur PID. `unit` : ce que vaut Kp, dit en survolant le titre.
fn gains(ui: &mut egui::Ui, title: &str, unit: &str, g: &mut PidGains) {
    ui.label(group(title)).hint(&tr!("Régulateur PID. Unité de la force de correction : {unit}"));
    ui.end_row();
    row(ui, tr!("  Force de la correction (Kp)"), &mut g.kp, 0.0..=1000.0, 0.01, "", tr!("Plus haut : le pilote corrige plus fort dès qu'il y a un écart. Trop haut : la mesure oscille"));
    row(ui, tr!("  Rattrapage d'un écart qui dure (Ki)"), &mut g.ki, 0.0..=100.0, 0.001, "", tr!("Plus haut : un petit écart qui reste disparaît plus vite. Trop haut : la mesure dépasse la cible, puis oscille"));
    row(ui, tr!("  Freinage quand la mesure bouge vite (Kd)"), &mut g.kd, 0.0..=1000.0, 0.05, "", tr!("Évite de dépasser la cible. 0 = pas de freinage"));
    row(ui, tr!("  Lissage du freinage"), &mut g.d_filter_s, 0.0..=60.0, 0.1, " s", tr!("Plus haut : le freinage réagit moins aux petites secousses de la mesure. Sans effet si le freinage est à 0"));
}

/// Une ligne de grille pour un seuil de barres stocké en % d'extraction mais affiché comme dans
/// le jeu (insertion : 100 % = enfoncées) quand c'est le sens choisi.
fn rods_row(ui: &mut egui::Ui, label: &str, extraction: &mut f64, inserted_100: bool, hint: &str) {
    ui.label(label).hint(hint);
    let mut shown = if inserted_100 { 100.0 - *extraction } else { *extraction };
    if ui.add(egui::DragValue::new(&mut shown).range(0.0..=100.0).speed(0.5).suffix(tr!(" %")).max_decimals(1)).changed() {
        *extraction = if inserted_100 { 100.0 - shown } else { shown };
    }
    ui.end_row();
}

pub fn setpoints(ui: &mut egui::Ui, sub: Subsystem, s: &mut Settings, report: Option<&PilotReport>) {
    grid(ui, ("consignes", sub.index()), |ui| match sub {
        Subsystem::Safety => {
            ui.label(tr!("Alarmes du jeu"));
            ui.checkbox(&mut s.safety.act_on_game_alarm, tr!("enfoncer les barres si le jeu affiche une alarme de température"))
                .on_hover_text(tr!("L'alarme « température critique » du jeu précède son SCRAM : la sécurité réagit dès qu'elle apparaît."));
            ui.end_row();
            ui.label(tr!("SCRAM automatique"));
            ui.checkbox(&mut s.safety.auto_scram, tr!("au seuil de SCRAM ({:.0} °C)", s.safety.scram_temp))
                .on_hover_text(
                    tr!("Appuie sur le SCRAM du jeu (CORE_SCRAM_BUTTON) si le cœur atteint le seuil de SCRAM ou si le jeu annonce une \
                     fusion imminente. Seulement quand « Sécurités » est en AUTO."),
                );
            ui.end_row();
            ui.label(RichText::new(tr!("Les seuils de température sont dans les réglages avancés de la page du cœur.")).small().color(theme::MUTED));
            ui.end_row();
        }
        Subsystem::Grid => {
            let g = &mut s.grid;
            ui.label(tr!("Réarmement"));
            ui.checkbox(&mut g.rearm, tr!("rebrancher un banc resté débranché, interrupteur sur marche")).on_hover_text(
                tr!("Dans le jeu, l'interrupteur d'un banc ne le branche qu'au moment où on l'actionne : un banc construit ou réparé \
                 alors que son interrupteur était déjà sur marche reste débranché (0 MW). En AUTO, le pilote coupe puis remet \
                 son interrupteur."),
            );
            ui.end_row();
            row(
                ui,
                tr!("Capacité d'un banc (secours)"),
                &mut g.bank_nominal_mw,
                1.0..=10_000.0,
                1.0,
                " MW",
                tr!("Le pilote la mesure dans le jeu dès qu'un banc est branché (capacité annoncée ÷ bancs branchés) : elle suit la \
                 classe et les améliorations de tes bancs. Ce réglage ne sert que tant qu'aucun banc n'est branché. Classe A 90, \
                 B 120, C 250 MW, +10 % par amélioration achetée"),
            );
            ui.label(tr!("Transformateurs (secours)")).on_hover_text(
                tr!("Le pilote lit dans l'inventaire du jeu le nombre de transformateurs et la capacité de chacun, améliorations \
                 comprises. Ce réglage ne sert que si le jeu ne les donne pas (0 = pas d'estimation de leur charge, ni de limite \
                 pour la Demande totale)"),
            );
            ui.add(egui::DragValue::new(&mut g.transformer_fallback_count).range(0..=3));
            ui.end_row();
            row(
                ui,
                tr!("Capacité d'un transformateur (secours)"),
                &mut g.transformer_fallback_mw,
                1.0..=10_000.0,
                1.0,
                " MW",
                tr!("Classe A 150, B 250, C 350 MW, +10 % par amélioration achetée"),
            );
            ui.label(tr!("Disjoncteurs, transformateurs"));
            ui.label(RichText::new(tr!("à manœuvrer dans le jeu : l'API ne les commande pas")).small().color(theme::MUTED));
            ui.end_row();
        }
        Subsystem::Rods => {
            core_program(ui, s, report);
            operating_profile(ui, s, report);
            let label = if s.profile == OperatingProfile::Eco { tr!("Température cœur la plus haute") } else { tr!("Température cœur visée") };
            row(ui, label, &mut s.rods.target_temp, 50.0..=700.0, 1.0, " °C", tr!("Zone verte du cadran du jeu : 300-400 °C"));
            ui.label(tr!("Chaleur au plus juste"));
            ui.checkbox(&mut s.rods.lowest_heat, tr!("chercher la chaleur la plus basse qui tient la température"))
                .on_hover_text(tr!(
                    "Le jeu garde la température immobile sur toute une plage de chaleur : le pilote se tient en bas de cette plage, à moins \
                     de 1,5 °C sous la température visée. Moins de chaleur, c'est moins d'iode et de xénon. Sans effet en difficulté Avancée"
                ));
            ui.end_row();
            startup_profile(ui, s);
        }
        Subsystem::Boron => {
            ui.label(tr!("Niveau de bore"));
            ui.checkbox(&mut s.boron.auto_level, tr!("choisi par le pilote, pour que le cœur tienne le plus longtemps"))
                .on_hover_text(tr!(
                    "Le bore freine aussi la production de xénon. Le pilote calcule le niveau avec lequel les barres mettent le plus de temps \
                     à arriver en bout de course : il prépare la dose à l'arrêt, puis ajuste par petites doses en puissance. Décoché, ou en \
                     difficulté Avancée : dose fixe à l'arrêt, puis barres gardées dans leur plage idéale"
                ));
            ui.end_row();
            let inv = s.commands.rods_100_is_inserted;
            // Une phrase entière par sens : elle se traduit mieux que des morceaux.
            let (inject, from, to, dilute) = if inv {
                (tr!("Ajouter du bore si l'insertion dépasse"), tr!("Insertion idéale : de"), tr!("Insertion idéale : à"), tr!("Retirer du bore si l'insertion passe sous"))
            } else {
                (tr!("Ajouter du bore si l'extraction passe sous"), tr!("Extraction idéale : de"), tr!("Extraction idéale : à"), tr!("Retirer du bore si l'extraction dépasse"))
            };
            // Ces réglages ne servent pas quand le pilote choisit le niveau de bore.
            let chosen = s.boron.auto_level && report.is_some_and(|r| r.key.boron_chosen);
            if !chosen {
                rods_row(ui, inject, &mut s.boron.too_inserted, inv, tr!("Barres trop enfoncées : petites injections de bore"));
                let (low, high) = if inv { (&mut s.boron.band_high, &mut s.boron.band_low) } else { (&mut s.boron.band_low, &mut s.boron.band_high) };
                rods_row(ui, from, low, inv, tr!("On arrête les corrections dans cette plage"));
                rods_row(ui, to, high, inv, "");
            }
            rods_row(
                ui,
                dilute,
                &mut s.boron.too_withdrawn,
                inv,
                tr!("En puissance : barres trop sorties, petites dilutions (filtre). Au démarrage : barres assez sorties pour diluer si le cœur ne chauffe pas"),
            );
            ui.label(tr!("À l'arrêt"));
            ui.checkbox(&mut s.boron.shutdown_boration, tr!("préparer la dose de bore (barres enfoncées à fond)"))
                .on_hover_text(tr!("Préborication avant un démarrage, reborication après un arrêt : injection continue jusqu'à la dose, jamais de dilution"));
            ui.end_row();
            if s.boron.shutdown_boration && !chosen {
                let max = s.boron.max_ppm.max(0.0);
                row(ui, tr!("Dose à l'arrêt"), &mut s.boron.shutdown_ppm, 0.0..=max, 5.0, " ppm", tr!("Concentration visée avant le démarrage (700 ppm par défaut)"));
            }
            ui.label(tr!("Au démarrage"));
            ui.checkbox(&mut s.boron.startup_dilution, tr!("diluer si les barres sont hautes et que le cœur ne chauffe pas"))
                .on_hover_text(tr!("Approche de la criticité : à-coups de dilution, arrêtés dès que le cœur chauffe"));
            ui.end_row();
        }
        Subsystem::Primary => {
            let hint = if s.primary.auto {
                tr!("Vitesse des pompes en dehors de la production. Le pilote donne moins à une grosse pompe si la tuyauterie ne passe pas plus de débit : elle s'use moins. Profil Puissance et Demande totale : il ne descend pas en dessous")
            } else {
                tr!("La vapeur des GV suit cette vitesse, l'usure des pompes aussi. La tuyauterie du jeu passe 1 000 L/min par circuit, 1 200 si le GV est amélioré à fond : une grosse pompe ne donne plus rien au-delà")
            };
            row(ui, tr!("Vitesse des pompes"), &mut s.primary.speed, 0.0..=100.0, 0.5, tr!(" %"), hint);
            ui.label(tr!("Vitesse automatique"));
            ui.checkbox(&mut s.primary.auto, tr!("en production, suivre la vapeur que prennent les turbines"))
                .on_hover_text(tr!(
                    "Le pilote ralentit une pompe quand son GV fait bien plus de vapeur que la turbine n'en prend, et l'accélère quand la \
                     demande monte. Moins de vapeur part au condenseur, et la pompe s'use moins. La vitesse minimale est dans les réglages avancés"
                ));
            ui.end_row();
        }
        Subsystem::Pressurizer => {
            row(ui, tr!("Aspersion ouverte à"), &mut s.pressurizer.spray_open_above, 0.0..=100.0, 0.5, tr!(" bar au-delà du service"), tr!("Vanne de refroidissement, qui fait baisser la pression. « Service » : la pression normale, donnée par le jeu"));
            row(ui, tr!("Évent ouvert à"), &mut s.pressurizer.vent_open_above, 0.0..=100.0, 0.5, tr!(" bar au-delà du service"), tr!("Vanne de purge, quand l'aspersion ne suffit pas"));
        }
        Subsystem::SteamGen => {
            let x = &mut s.steam_gen;
            row(ui, tr!("Niveau visé en puissance"), &mut x.target_power, 5.0..=95.0, 0.5, tr!(" %"), tr!("Bande normale du jeu 60-70 % (le jeu vise 65 %)"));
            row(
                ui,
                tr!("Niveau visé au démarrage"),
                &mut x.target_startup,
                5.0..=95.0,
                0.5,
                tr!(" %"),
                tr!("Un peu plus bas : quand la vapeur commence à partir vers les turbines, l'eau du GV gonfle"),
            );
            row(
                ui,
                tr!("Niveau visé en baisse et à la mise à l'arrêt"),
                &mut x.target_lowering,
                5.0..=95.0,
                0.5,
                tr!(" %"),
                tr!("Un peu plus haut : quand la vapeur se coupe, l'eau se tasse, et il faut de quoi évacuer la chaleur résiduelle"),
            );
            row(ui, tr!("Niveau visé à l'arrêt"), &mut x.target_shutdown, 5.0..=95.0, 0.5, tr!(" %"), tr!("GV des circuits en service remplis avant le démarrage"));
            row(ui, tr!("Niveau exigé pour démarrer le réacteur"), &mut x.ready_level, 0.0..=100.0, 0.5, tr!(" %"), tr!("Niveau des GV en service exigé avant de sortir les barres (60 % dans la procédure du jeu)"));
            row(
                ui,
                tr!("Limite basse"),
                &mut x.low_limit,
                0.0..=100.0,
                0.5,
                tr!(" %"),
                tr!("Alerte (danger du jeu sous 55 %) ; centrale chaude, la pompe est poussée jusqu'à 100 % à 10 points en dessous"),
            );
            row(ui, tr!("Limite haute"), &mut x.high_limit, 0.0..=100.0, 0.5, tr!(" %"), tr!("Alerte (danger du jeu au-delà de 75 %) ; la pompe est réduite jusqu'à l'arrêt à 10 points au-dessus"));
            ui.label(tr!("Évents"));
            ui.checkbox(&mut x.vent_control, tr!("fermés au démarrage et en production, ouverts en surpression"))
                .on_hover_text(tr!("La pression doit monter (vers 60 bar) et la vapeur aller aux turbines. À l'arrêt, le pilote n'y touche pas."));
            ui.end_row();
            if x.vent_control {
                row(ui, tr!("Évent ouvert au-delà de"), &mut x.vent_open_above, 1.0..=300.0, 0.5, " bar", tr!("Refermé sous le seuil des réglages avancés"));
            }
            ui.label(tr!("Purge"));
            ui.checkbox(&mut x.drain_enabled, tr!("vider un GV trop plein")).on_hover_text(tr!("Vanne VALVULA_DRAIN_EVA0x, refermée une fois le niveau revenu"));
            ui.end_row();
        }
        Subsystem::Turbine => {
            ui.label(tr!("Puissance à produire"));
            ui.checkbox(&mut s.turbine.follow_demand, tr!("suivre la demande du réseau"));
            ui.end_row();
            if s.turbine.follow_demand {
                row(
                    ui,
                    tr!("Marge au-dessus de la demande"),
                    &mut s.turbine.demand_margin_pct,
                    0.0..=10.0,
                    0.5,
                    tr!(" %"),
                    tr!("Le réseau tolère jusqu'à +10 % ; il faut au moins 90 % de la demande sur l'heure. La vanne \
                     d'admission du jeu ne va qu'au % près (≈ 6 MW par cran) : le pilote prend le cran le plus proche \
                     de demande + marge qui reste au-dessus de la demande, le surplus part aux bancs de résistances"),
                );
            } else {
                row(ui, tr!("Puissance visée"), &mut s.turbine.target_mw, 0.0..=5000.0, 1.0, " MW", "");
            }
            total_demand(ui, s);
            ui.label(tr!("Turbines en service")).on_hover_text(
                tr!("Turbines que le pilote conduit. Décochée, une turbine est laissée au joueur : le pilote n'y touche plus \
                 (ni admission, ni contournement). Utile quand la demande est faible."),
            );
            ui.horizontal_wrapped(|ui| {
                for (i, on) in s.turbine.in_service.iter_mut().enumerate() {
                    ui.checkbox(on, (i + 1).to_string());
                }
            });
            ui.end_row();
            ui.label(tr!("Couplage"));
            ui.label(RichText::new(tr!("à faire par toi : synchroscope en haut, puis disjoncteur")).small().color(theme::MUTED))
                .on_hover_text(
                    tr!("Le jeu ne laisse pas l'API manœuvrer les disjoncteurs des alternateurs. Le pilote amène la turbine à \
                     3 060 tr/min et la tient, puis te demande de coupler ; à la mise à l'arrêt, il la décharge et te \
                     demande d'ouvrir le disjoncteur."),
                );
            ui.end_row();
            if report.is_some_and(|r| r.key.turbine_tripped) {
                ui.label(RichText::new(tr!("Déclenchées")).color(theme::RED));
                ui.label(RichText::new(tr!("vérifie-les dans le jeu, puis « Réarmer les turbines » en haut de la page")).small().color(theme::RED));
                ui.end_row();
            }
        }
        Subsystem::Condenser => {
            let x = &mut s.condenser;
            row(ui, tr!("Température visée"), &mut x.temp_target, 10.0..=90.0, 0.5, " °C", tr!("Plus froid = meilleur vide ; la circulation ralentit si le condenseur est froid"));
            row(ui, tr!("Vitesse min de la pompe de circulation"), &mut x.circ_min_speed, 0.0..=100.0, 0.5, tr!(" %"), tr!("33 % dans la procédure de démarrage du jeu (étape P6). En production, une pompe plus forte ou améliorée tourne moins vite, pour le même débit : elle s'use moins"));
            row(ui, tr!("Vide établi à"), &mut x.vacuum_ready_pressure, 0.01..=1.0, 0.005, " bar", tr!("Vide opérationnel du jeu (0,1 bar) : pompe en OPERATIONAL, turbines autorisées"));
            ui.label(tr!("Éjecteurs de vapeur"));
            ui.checkbox(&mut x.ejectors, tr!("conduits par le pilote (SMSI et OMSI)")).on_hover_text(
                tr!("Ils remplissent le réservoir de rétention dont la pompe à vide tire son eau : SMSI à 100 % jusqu'à 45 %, \
                 pompe à vide ensuite, puis rétention tenue à 50 % (SMSI jusqu'à 50 %, OMSI 15-30 %)."),
            );
            ui.end_row();
            row(ui, tr!("Pompe à vide démarrée à"), &mut x.retention_start, 1.0..=99.0, 0.5, tr!(" % de rétention"), tr!("45 % dans la procédure du jeu (étape P12_C2)"));
            row(ui, tr!("Réservoir de rétention tenu à"), &mut x.retention_target, 1.0..=99.0, 0.5, tr!(" %"), tr!("50 % dans le régulateur du jeu"));
            ui.label(tr!("Niveau d'eau"));
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut x.makeup_enabled, tr!("appoint auto"));
                ui.checkbox(&mut x.purge_enabled, tr!("purge auto"));
            });
            ui.end_row();
            row(ui, tr!("Appoint d'eau en marche sous"), &mut x.makeup_on_below, 0.0..=100.0, 0.5, tr!(" %"), tr!("Plus tôt quand les GV se remplissent depuis le condenseur"));
            row(ui, tr!("Appoint d'eau arrêté au-dessus de"), &mut x.makeup_off_above, 0.0..=100.0, 0.5, tr!(" %"), "");
            row(ui, tr!("Purge ouverte au-delà de"), &mut x.purge_open_above, 0.0..=100.0, 0.5, tr!(" %"), tr!("Vanne VALVULA_PURGA_C2_01"));
            row(ui, tr!("Purge refermée sous"), &mut x.purge_close_below, 0.0..=100.0, 0.5, tr!(" %"), "");
        }
    });
}

fn cooling_hint() -> &'static str {
    tr!("Pompes primaires, circulation du condenseur et contournement à fond jusqu'à ce que le jeu dise le cœur froid \
         (55 °C). Sans cela, il refroidit de lui-même, plus lentement ; encore chaud, il redémarre plus vite.")
}

/// Programme du cœur en cours. L'ordre principal du moment (démarrer, mettre à l'arrêt) est un bouton en
/// haut de la page ; l'ordre d'à côté, quand il y en a un, est ici.
fn core_program(ui: &mut egui::Ui, s: &mut Settings, report: Option<&PilotReport>) {
    ui.label(tr!("Programme"));
    let key = report.map(|r| &r.key);
    let (text, color) = match key.and_then(|k| k.core_program) {
        Some(CoreProgram::Shutdown) => (tr!("à l'arrêt"), theme::BLUE),
        Some(CoreProgram::Run) => (tr!("démarrage et production"), theme::GREEN),
        Some(CoreProgram::Stop) => (tr!("mise à l'arrêt en cours"), theme::AMBER),
        Some(CoreProgram::Cooldown) => (tr!("refroidissement du cœur en cours"), theme::BLUE),
        None if s.modes.is_active(Subsystem::Rods) => (tr!("en attente des mesures du jeu…"), theme::MUTED),
        None => (tr!("passe le cœur en ESSAI ou AUTO pour lui donner un ordre"), theme::MUTED),
    };
    ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
    ui.end_row();
    let order = key.and_then(|k| match k.core_program? {
        CoreProgram::Stop if k.core_waits_for_breaker => Some((
            tr!("Enfoncer les barres sans attendre"),
            CoreOrder::Insert,
            tr!("N'attend plus que les turbines soient découplées. À éviter si une turbine donne seule du courant aux \
                 pompes : branche d'abord l'alimentation externe"),
        )),
        CoreProgram::Shutdown if k.core_cold == Some(false) => Some((
            tr!("Refroidir le cœur"),
            CoreOrder::Stop,
            cooling_hint(),
        )),
        CoreProgram::Cooldown => Some((
            tr!("Arrêter de refroidir"),
            CoreOrder::KeepHot,
            tr!("Pompes et condenseur reviennent à leur vitesse normale, barres enfoncées. Le cœur refroidit encore de \
                 lui-même, plus lentement"),
        )),
        _ => None,
    });
    if let Some((text, order, hint)) = order {
        ui.label("");
        if ui.add(widgets::tinted_button(text, theme::FIELD, theme::IVORY)).on_hover_text(hint).clicked() {
            s.rods.order(order);
        }
        ui.end_row();
    }
}

/// Événement « Demande totale » du jeu : Non, Auto ou Forcé, et la limite de production.
fn total_demand(ui: &mut egui::Ui, s: &mut Settings) {
    use crate::control::settings::TotalDemandMode;
    ui.label(tr!("Demande totale")).on_hover_text(
        tr!("Événement du jeu : pendant 1 à 3 jours, la ville prend tout ce que tu produis, chaque MW est payé, et \
         l'excédent au-delà de la puissance installée rapporte double par tranche de 10 % (×2 à 110 %, ×4 à 120 %, \
         ×16 au plus). L'API ne dit pas s'il est en cours : le pilote le repère au surplus que le jeu n'envoie plus aux \
         bancs de résistances. Sécurités du cœur, GV et condenseur inchangées."),
    );
    let options = TotalDemandMode::ALL.map(|mode| {
        let hint = match mode {
            TotalDemandMode::Off => tr!("La production suit toujours la demande"),
            TotalDemandMode::Auto => {
                tr!("Production au maximum tant que le pilote voit l'événement en cours, retour rapide à la demande quand \
                 le surplus repart aux bancs de résistances (fin de l'événement)")
            }
            TotalDemandMode::Forced => {
                tr!("Production au maximum tout de suite, événement repéré ou non. Sans l'événement, le surplus part aux \
                 bancs de résistances (le pilote te prévient)")
            }
        };
        (mode, mode.label(), hint)
    });
    widgets::choice(ui, &mut s.turbine.total_demand, &options);
    ui.end_row();
    if s.turbine.total_demand != TotalDemandMode::Off {
        row(
            ui,
            tr!("Demande totale : production max"),
            &mut s.turbine.total_demand_limit_pct,
            10.0..=150.0,
            1.0,
            tr!(" % de l'installé"),
            tr!("Puissance installée : POWER_MAX_THEORETICAL_PLANT_OUTPUT_MW (base des primes du jeu). Chaque alternateur va \
             au plus à ce % de couple, jamais moins de 100 % ; au-delà de 100 %, le jeu l'use plus vite. C'est la limite des \
             turbines ; celle des transformateurs, lue dans le jeu, est à part : le pilote s'arrête à la plus basse des deux"),
        );
        row(
            ui,
            tr!("Demande totale : vitesse de montée"),
            &mut s.turbine.total_demand_rise_pct_s,
            0.01..=10.0,
            0.01,
            " %/s",
            tr!("En % de la puissance des alternateurs couplés par seconde (0,25 %/s = 1 MW/s pour un alternateur de 400 MW, \
             3 MW/s pour trois) : la montée suit la taille de la centrale. Suspendue si le cœur passe 8 °C sous sa cible, \
             si un GV approche du seuil « admission bloquée » ou manque d'eau, ou si le vide du condenseur se dégrade"),
        );
    }
}

/// Choix du profil de fonctionnement (Éco, Normal, Puissance) et ce qu'il donne : pour le profil choisi, sous les
/// boutons ; pour les autres, en les survolant.
fn operating_profile(ui: &mut egui::Ui, s: &mut Settings, report: Option<&PilotReport>) {
    ui.label(tr!("Profil de fonctionnement")).on_hover_text(tr!(
        "Ce que le pilote cherche en production : économiser le cœur, ou garder de la vapeur pour les grosses demandes"
    ));
    let details = |s: &Settings, profile| profile_details(s, profile, report);
    let hints = OperatingProfile::ALL.map(|profile| {
        let mut lines = details(s, profile);
        if profile == OperatingProfile::Power {
            lines.push(tr!("Le cœur ne chauffe pas plus qu'en Normal : vers 360 °C, le jeu demande un arrêt d'urgence").to_string());
        }
        lines.join("\n")
    });
    let options = std::array::from_fn::<_, 3, _>(|i| (OperatingProfile::ALL[i], OperatingProfile::ALL[i].label(), hints[i].as_str()));
    widgets::choice(ui, &mut s.profile, &options);
    ui.end_row();
    ui.label("");
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (i, line) in details(s, s.profile).into_iter().enumerate() {
            let color = if i == 0 { theme::SOFT } else { theme::MUTED };
            ui.add(egui::Label::new(RichText::new(line).small().color(color)).wrap());
        }
    });
    ui.end_row();
}

/// Un profil en quelques lignes : à quoi il sert, puis le cœur, les pompes primaires et la vapeur en réserve. Les mêmes
/// lignes pour chaque profil : ce qui les distingue se voit en passant de l'un à l'autre.
fn profile_details(s: &Settings, profile: OperatingProfile, report: Option<&PilotReport>) -> Vec<String> {
    let plan = s.plan_with(profile);
    let auto = s.primary.auto;
    let purpose = match profile {
        OperatingProfile::Eco => tr!(
            "Pour les faibles demandes : le cœur chauffe moins, fait moins de xénon, et moins de vapeur part au condenseur"
        ),
        OperatingProfile::Normal if auto => tr!("Pour tous les jours : juste la vapeur qu'il faut, les pompes primaires s'usent moins"),
        OperatingProfile::Normal => tr!("Le cœur reste à la température visée"),
        OperatingProfile::Power if auto => {
            tr!("Pour les grosses demandes : plus de vapeur d'avance qu'en Normal, mais les pompes primaires s'usent plus vite")
        }
        OperatingProfile::Power => {
            tr!("Pareil que Normal tant que « Vitesse automatique » est décochée, sur la page des pompes primaires")
        }
    };
    let core = if plan.adapts_core() {
        tr!("Cœur : {:.0} à {:.0} °C selon la demande, la vapeur des GV et le condenseur", plan.core_min, plan.core_max)
    } else {
        tr!("Cœur : {:.0} °C, sans changer", plan.core_max)
    };
    let pumps = if auto {
        let installed = report.into_iter().flat_map(|r| &r.key.gauges.primary).filter(|pump| pump.installed);
        let (floor, unknown): (fn(&PumpGauge) -> f64, f64) =
            if plan.pumps_never_slower { (|pump| pump.usual, s.primary.speed) } else { (|pump| pump.slowest, s.primary.lowest_speed) };
        tr!("Pompes primaires : {:.0} % au moins, selon la demande", installed.map(floor).reduce(f64::min).unwrap_or(unknown))
    } else {
        tr!("Pompes primaires : {:.0} %, sans changer", s.primary.speed)
    };
    let mut lines = vec![purpose.to_string(), core, pumps];
    // Rien ne tient cette réserve avec un cœur et des pompes qui ne changent pas.
    if auto || plan.adapts_core() {
        lines.push(tr!("Vapeur en réserve : {:.0} % de contournement", plan.reserve_pct));
    }
    lines
}

/// Choix du profil de démarrage du cœur (Lent, Moyen, Rapide) et ce qu'il donne.
fn startup_profile(ui: &mut egui::Ui, s: &mut Settings) {
    use crate::control::settings::StartupProfile;
    ui.label(tr!("Profil de démarrage")).on_hover_text(
        tr!("Règle ensemble l'approche de la criticité, la vitesse de chauffe et la cadence de la dilution au démarrage. \
         Ne change pas la limite anti-pic de puissance (xénon), les seuils de sécurité, ni la conduite en puissance."),
    );
    let hints = StartupProfile::ALL.map(|profile| {
        let t = s.startup_with(profile);
        tr!(
            "Chauffe à {:.2} °C/s, approche fine à {:.2} %/s, {:.0} s d'attente après un à-coup de dilution. Se modifie dans les réglages avancés",
            t.heatup_rate, t.approach_rate, t.dilution_wait_s
        )
    });
    let options = std::array::from_fn::<_, 3, _>(|i| (StartupProfile::ALL[i], StartupProfile::ALL[i].label(), hints[i].as_str()));
    widgets::choice(ui, &mut s.rods.startup_profile, &options);
    ui.end_row();
    let t = s.startup();
    // En Éco, le cœur démarre au minimum du profil.
    let target = s.plan().core_min;
    let minutes = (target - 20.0).max(0.0) / t.heatup_rate.max(0.01) / 60.0;
    ui.label("");
    ui.label(
        RichText::new(tr!(
            "chauffe à {:.2} °C/s (≈ {minutes:.0} min de 20 à {:.0} °C), approche fine à {:.2} %/s",
            t.heatup_rate, target, t.approach_rate
        ))
        .small()
        .color(theme::MUTED),
    );
    ui.end_row();
}

/// Réglages avancés d'un élément, grisés tant que le joueur n'a pas coché la case pour les modifier. La
/// case n'est pas enregistrée : ils sont de nouveau grisés au lancement suivant.
pub fn advanced(ui: &mut egui::Ui, sub: Subsystem, s: &mut Settings) {
    let id = unlocked_id(sub);
    let mut unlocked = ui.data(|d| d.get_temp(id)).unwrap_or(false);
    if ui.checkbox(&mut unlocked, tr!("Modifier ces réglages")).changed() {
        ui.data_mut(|d| d.insert_temp(id, unlocked));
    }
    let warning = tr!("Déconseillé : ces valeurs sont déjà réglées pour le jeu. Une mauvaise valeur peut arrêter le cœur ou abîmer la centrale.");
    ui.add(egui::Label::new(RichText::new(warning).small().color(if unlocked { theme::AMBER } else { theme::MUTED })).wrap());
    ui.add_space(4.0);
    ui.add_enabled_ui(unlocked, |ui| advanced_rows(ui, sub, s));
}

/// Où l'écran retient que les réglages avancés d'un élément sont modifiables.
fn unlocked_id(sub: Subsystem) -> egui::Id {
    egui::Id::unique(("avance_modifiable", sub.index()))
}

/// Températures d'alarme du cœur.
fn alarm_temps(ui: &mut egui::Ui, s: &mut SafetySettings) {
    let game = SafetySettings::default();
    ui.label(group(tr!("Températures d'alarme")));
    let note = tr!("crans d'alarme du jeu : {:.0}, {:.0} et {:.0} °C, à garder", game.alarm_temp, game.action_temp, game.scram_temp);
    ui.label(RichText::new(note).small().color(theme::MUTED));
    ui.end_row();
    row(
        ui,
        tr!("  Alarme au-dessus de"),
        &mut s.alarm_temp,
        50.0..=700.0,
        1.0,
        " °C",
        tr!("Alerte rouge ; si le bore est en AUTO, borication d'urgence tant que le cœur ne refroidit pas"),
    );
    row(
        ui,
        tr!("  Barres enfoncées par sécurité au-dessus de"),
        &mut s.action_temp,
        50.0..=700.0,
        1.0,
        " °C",
        tr!("Si « Sécurités » est en AUTO, les barres sont enfoncées par paliers, jusqu'au bout s'il le faut"),
    );
    row(
        ui,
        tr!("  SCRAM automatique à"),
        &mut s.scram_temp,
        50.0..=700.0,
        1.0,
        " °C",
        tr!("Bouton SCRAM du jeu, si « Sécurités » est en AUTO et le SCRAM automatique coché (page Sécurités)"),
    );
}

/// Vitesses des trois profils de démarrage, en tableau : un profil par colonne.
fn startup_speeds(ui: &mut egui::Ui, s: &mut Settings) {
    use crate::control::settings::StartupProfile;
    /// Largeur d'une colonne (px) : les trois tiennent dans la moitié de la carte la plus étroite.
    const COLUMN: f32 = 68.0;
    let columns = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui, usize)| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            (0..3).for_each(|i| add(ui, i));
        });
        ui.end_row();
    };
    ui.label(group(tr!("Profils de chauffe")));
    columns(ui, &mut |ui, i| {
        let profile = StartupProfile::ALL[i];
        let color = if profile == s.rods.startup_profile { theme::GOLD } else { theme::MUTED };
        let name = RichText::new(profile.label().shown()).small().color(color);
        ui.add_sized([COLUMN, 16.0], egui::Label::new(name).truncate());
    });
    let limit = s.heatup_limit();
    let r = &mut s.rods;
    let mut line = |label: &str, values: [&mut f64; 3], ranges: [RangeInclusive<f64>; 3], speed: f64, decimals: usize, hint: &str| {
        ui.label(label).hint(hint);
        let mut cells: Vec<_> = values.into_iter().zip(ranges).collect();
        columns(ui, &mut |ui, i| {
            let (value, range) = &mut cells[i];
            // Une valeur enregistrée hors de la plage ne change pas parce qu'on l'affiche.
            let field = egui::DragValue::new(*value).range(range.clone()).clamp_existing_to_range(false).speed(speed).max_decimals(decimals);
            ui.add_sized([COLUMN, ui.spacing().interact_size.y], field);
        });
    };
    line(
        tr!("  Vitesse de chauffe (°C/s)"),
        [&mut r.heatup_rate, &mut r.medium_speeds.heatup_rate, &mut r.fast_speeds.heatup_rate],
        [0.01..=5.0, 0.01..=limit, 0.01..=limit],
        0.01,
        3,
        tr!("Montée en température limitée, comme dans une vraie centrale. 0,25 °C/s : environ 22 min pour passer de 20 à 350 °C. \
             Moyen et Rapide vont au plus à 40 % du seuil de l'insertion de sécurité"),
    );
    line(
        tr!("  Approche fine de l'allumage (%/s)"),
        [&mut r.approach_rate, &mut r.medium_speeds.approach_rate, &mut r.fast_speeds.approach_rate],
        [0.005..=5.0, 0.005..=5.0, 0.005..=5.0],
        0.005,
        3,
        tr!("Près de la position d'allumage prévue : le pilote s'arrête dès que le jeu annonce de la chaleur (CORE_FACTOR)"),
    );
    line(
        tr!("  Attente après une dilution (s)"),
        [&mut s.boron.startup_wait_s, &mut r.medium_speeds.dilution_wait_s, &mut r.fast_speeds.dilution_wait_s],
        [0.0..=3600.0, 0.0..=3600.0, 0.0..=3600.0],
        1.0,
        0,
        tr!("Bore, au démarrage : après chaque à-coup de dilution, le temps de voir si le cœur se met à chauffer"),
    );
}

fn advanced_rows(ui: &mut egui::Ui, sub: Subsystem, s: &mut Settings) {
    grid(ui, ("avance_grille", sub.index()), |ui| match sub {
        Subsystem::Safety => {
            let x = &mut s.safety;
            row(ui, tr!("Enfoncer les barres si le cœur chauffe de plus de"), &mut x.temp_rate_act, 0.1..=50.0, 0.05, " °C/s", "");
            row(ui, tr!("Barres enfoncées à chaque pas de"), &mut x.insert_step, 0.5..=50.0, 0.5, tr!(" %"), "");
            row(ui, tr!("Attente entre deux pas"), &mut x.insert_interval_s, 1.0..=600.0, 1.0, " s", "");
            row(ui, tr!("Décharge du pressuriseur ouverte à"), &mut x.relief_open_above, 1.0..=150.0, 0.5, tr!(" bar au-delà du service"), "");
            row(ui, tr!("Décharge du pressuriseur refermée à"), &mut x.relief_close_below, -50.0..=150.0, 0.5, tr!(" bar au-delà du service"), "");
            row(ui, tr!("Pompe d'un GV à fond si son niveau passe sous"), &mut x.sg_low_level, 0.0..=100.0, 0.5, tr!(" %"), "");
            row(ui, tr!("Alerte pression du cœur au-delà de"), &mut x.core_pressure_alert, 1.0..=500.0, 1.0, " bar", tr!("Rouge au-dessus de 256 bar sur le cadran"));
        }
        Subsystem::Grid => {
            let g = &mut s.grid;
            row(ui, tr!("Réarmer après"), &mut g.rearm_after_s, 2.0..=600.0, 1.0, " s", tr!("Banc débranché, interrupteur sur marche, depuis ce temps (s de jeu)"));
            ui.label(tr!("Réarmements par banc")).hint(tr!("Au-delà, le pilote te le signale (barres absentes, maintenance, levier de dérivation…)"));
            ui.add(egui::DragValue::new(&mut g.rearm_attempts).range(0..=10));
            ui.end_row();
            row(ui, tr!("Alerte bancs chargés au-delà de"), &mut g.load_alert_pct, 10.0..=200.0, 1.0, tr!(" %"), tr!("De leur capacité branchée, pendant 20 s"));
            row(
                ui,
                tr!("Alerte transformateurs au-delà de"),
                &mut g.transformer_alert_pct,
                10.0..=200.0,
                1.0,
                tr!(" %"),
                tr!("Charge estimée, pendant 30 s ; le jeu les abîme au-delà de 120 %"),
            );
        }
        Subsystem::Rods => {
            row(ui, tr!("Vitesse de changement de la température visée"), &mut s.rods.temp_ramp, 0.01..=10.0, 0.01, " °C/s", tr!("En puissance, quand tu changes la température visée, le pilote y va à cette vitesse"));
            row(ui, tr!("Profil Éco : température la plus basse"), &mut s.rods.eco_lowest_temp, 200.0..=700.0, 1.0, " °C", tr!("Sous 324 °C, le voyant « Niveau opérationnel » du jeu passe de Normal à Faible, sans autre effet. Plus froid, les GV perdent vite leur pression"));
            alarm_temps(ui, &mut s.safety);
            startup_speeds(ui, s);
            let x = &mut s.rods;
            ui.label(group(tr!("Démarrage")));
            ui.end_row();
            let inv = s.commands.rods_100_is_inserted;
            row(
                ui,
                tr!("  Sortie rapide des barres jusqu'à"),
                &mut x.approach_margin,
                0.0..=20.0,
                0.1,
                tr!(" % avant l'allumage prévu"),
                tr!("Les barres sortent vite jusqu'à cette marge avant la position où le modèle du cœur prévoit l'allumage \
                 (marge doublée tant que le modèle n'a pas vu ce cœur s'allumer)"),
            );
            row(ui, tr!("  Vitesse de la sortie rapide"), &mut x.approach_fast_rate, 0.05..=20.0, 0.05, " %/s", tr!("Le jeu limite de toute façon la vitesse des barres"));
            row(
                ui,
                tr!("  Secours : barres sorties par pas de"),
                &mut x.approach_increment,
                0.2..=50.0,
                0.1,
                tr!(" %"),
                tr!("Sert seulement si le jeu ne donne pas la chaleur du cœur (CORE_FACTOR) : les barres sortent pas à pas, et le pilote regarde après chaque pas si le cœur chauffe"),
            );
            row(ui, tr!("  Secours : attente après chaque pas"), &mut x.approach_wait_s, 0.0..=600.0, 1.0, " s", tr!("Secours sans CORE_FACTOR : le temps de voir si le cœur se met à chauffer"));
            row(ui, tr!("  Secours : vitesse des barres pendant un pas"), &mut x.withdraw_rate, 0.01..=20.0, 0.05, " %/s", tr!("Secours sans CORE_FACTOR"));
            row(
                ui,
                tr!("  Température demandée : jamais à plus de"),
                &mut x.ramp_lead,
                1.0..=100.0,
                0.5,
                tr!(" °C du cœur"),
                tr!("Pendant une montée ou une baisse, le pilote demande une température qui avance peu à peu. Si le cœur ne suit pas, elle l'attend"),
            );
            ui.label(tr!("  Pompes primaires"));
            ui.checkbox(&mut x.require_primary_pumps, tr!("exiger une pompe en marche avant de sortir les barres"));
            ui.end_row();
            ui.label(tr!("  GV et condenseur"));
            ui.checkbox(&mut x.require_steam_loops, tr!("exiger GV remplis (pompes secondaires allumées) et circulation du condenseur"))
                .hint(tr!("Comme la procédure du jeu : pour chaque circuit en service, pompe secondaire en marche et GV au niveau de démarrage"));
            ui.end_row();
            gains(ui, tr!("  Correction de la vitesse de chauffe (PID)"), "CORE_FACTOR / (°C/s)", &mut x.heatup_power_gains);
            ui.label(group(tr!("Mise à l'arrêt")));
            ui.end_row();
            ui.label(tr!("  Une fois les barres enfoncées"));
            ui.checkbox(&mut x.cool_down, tr!("refroidir le cœur jusqu'à froid")).hint(cooling_hint());
            ui.end_row();
            ui.label(group(tr!("Conduite des barres")));
            ui.end_row();
            gains(ui, tr!("Correction de la température (PID)"), "CORE_FACTOR / °C", &mut x.power_gains);
            row(
                ui,
                tr!("Vitesse max de hausse de la chaleur"),
                &mut x.power_ramp,
                0.005..=10.0,
                0.005,
                tr!(" par s"),
                tr!("CORE_FACTOR par seconde. Le jeu compte un pic de puissance (plus d'iode, puis de xénon) au-delà de +0,5 \
                 d'un cycle de ~0,8 s à l'autre (+0,2 en difficulté avancée)"),
            );
            row(ui, tr!("Plus petit mouvement des barres"), &mut x.rod_deadband, 0.0..=5.0, 0.01, tr!(" %"), tr!("Le pilote ne bouge pas les barres pour moins que cela (le double pour changer de sens). Plus haut : barres plus calmes, température un peu moins juste"));
            row(ui, tr!("Écart de température toléré"), &mut x.temp_deadband, 0.0..=10.0, 0.05, " °C", tr!("Quand la température est tenue, le pilote ne touche pas aux barres tant que le cœur est à moins de cet écart de la température demandée"));
            row(
                ui,
                tr!("Attente entre deux mouvements"),
                &mut x.rod_min_interval_s,
                0.0..=120.0,
                0.5,
                " s",
                tr!("Contre le claquement des barres ; sauf pour enfoncer franchement"),
            );
            row(ui, tr!("Avance max de l'ordre sur les barres"), &mut x.max_lead, 0.1..=20.0, 0.1, tr!(" %"), tr!("Les barres sont lentes : le pilote ne demande jamais une position plus loin que cela de leur position réelle"));
            row(
                ui,
                tr!("En marche, barres enfoncées au plus à"),
                &mut x.onset_margin,
                0.1..=20.0,
                0.1,
                tr!(" % au-delà de l'allumage"),
                tr!("Plus enfoncées que la position d'allumage, les barres n'ont plus d'effet : le pilote s'arrête un peu après cette position"),
            );
            rods_row(
                ui,
                if inv { tr!("En marche, insertion jamais au-dessus de") } else { tr!("En marche, extraction jamais sous") },
                &mut x.regulation_floor,
                inv,
                tr!("Limite fixe, même si l'allumage est plus loin (99 % d'insertion par défaut). Au-delà, seuls la sécurité et l'ordre d'arrêt enfoncent les barres"),
            );
            row(ui, tr!("Barres sorties au plus à"), &mut x.max_extraction, 0.0..=100.0, 0.5, tr!(" %"), tr!("100 % = sorties à fond. 95 % de sortie, c'est 5 % d'insertion dans le jeu"));
            row(ui, tr!("Alerte si l'écart de température dépasse"), &mut x.drift_alert, 1.0..=200.0, 0.5, " °C", tr!("Écart entre le cœur et la température demandée, pendant 30 s"));
            ui.label(group(tr!("Modèle du cœur")));
            ui.end_row();
            ui.label(tr!("  Apprentissage"));
            ui.checkbox(&mut x.learn_model, tr!("apprendre en regardant le jeu (position d'allumage, sensibilité des barres)"));
            ui.end_row();
            ui.label("");
            if ui
                .button(tr!("Oublier le modèle appris"))
                .hint(
                    tr!("Le modèle repart des valeurs mesurées dans ta partie le 2026-12-17 (allumage à 96,46 % d'insertion, \
                     0,91 de CORE_FACTOR par % sans bore). Enregistré dans data/modele_coeur.json."),
                )
                .clicked()
            {
                x.reset_model();
            }
            ui.end_row();
        }
        Subsystem::Boron => {
            let x = &mut s.boron;
            row(ui, tr!("Injection : débit"), &mut x.inject_rate, 0.0..=100.0, 0.5, " g/min", tr!("CHEM_BORON_DOSAGE_ORDERED_RATE pendant un à-coup"));
            row(ui, tr!("Injection : durée d'un à-coup"), &mut x.inject_pulse_s, 0.5..=600.0, 0.5, " s", "");
            row(ui, tr!("Dilution : vitesse du filtre"), &mut x.dilute_speed, 0.0..=100.0, 0.5, tr!(" %"), tr!("CHEM_BORON_FILTER_ORDERED_SPEED pendant un à-coup"));
            row(ui, tr!("Dilution : durée d'un à-coup"), &mut x.dilute_pulse_s, 0.5..=600.0, 0.5, " s", "");
            row(ui, tr!("Attente entre deux à-coups"), &mut x.wait_s, 0.0..=3600.0, 1.0, " s", "");
            row(ui, tr!("Vitesse du filtre hors dilution"), &mut x.filter_idle, 0.0..=100.0, 0.5, tr!(" %"), "");
            row(ui, tr!("Bore maximal"), &mut x.max_ppm, 0.0..=20000.0, 10.0, " ppm", "");
            row(ui, tr!("Température jugée stable sous"), &mut x.max_temp_rate, 0.01..=10.0, 0.01, " °C/s", tr!("Le bore attend que la température du cœur varie moins vite que cela"));
            ui.label(group(tr!("À l'arrêt")));
            ui.end_row();
            row(ui, tr!("  Débit d'injection"), &mut x.shutdown_inject_rate, 0.0..=100.0, 0.5, " g/min", tr!("Injection continue, barres enfoncées à fond"));
            row(ui, tr!("  Reprendre l'injection s'il manque"), &mut x.shutdown_band, 0.0..=500.0, 1.0, " ppm", "");
            ui.label(group(tr!("Au démarrage")));
            ui.end_row();
            row(ui, tr!("  Durée d'un à-coup de dilution"), &mut x.startup_pulse_s, 0.5..=600.0, 0.5, " s", "");
            row(ui, tr!("  Ne jamais diluer sous"), &mut x.startup_min_ppm, 0.0..=20000.0, 5.0, " ppm", "");
            let ph = &mut s.phase;
            ui.label(group(tr!("Phases (communes à tout le pilote)")));
            ui.end_row();
            row(
                ui,
                tr!("  En puissance à partir de"),
                &mut ph.power_margin,
                0.0..=500.0,
                1.0,
                tr!(" °C sous la cible"),
                tr!("En dessous, on est au démarrage (ou en baisse si l'on vient de la puissance)"),
            );
            row(ui, tr!("  Fin de la phase puissance"), &mut ph.power_hysteresis, 0.0..=200.0, 1.0, tr!(" °C plus bas"), tr!("Évite les allers-retours"));
            row(ui, tr!("  Puissance stable après"), &mut ph.stable_delay_s, 0.0..=3600.0, 1.0, " s", tr!("Le bore ne corrige les barres qu'une fois stable"));
            row(ui, tr!("  Le cœur « chauffe » au-delà de"), &mut ph.heating_rate, 0.0..=10.0, 0.01, " °C/s", "");
        }
        Subsystem::Primary => {
            row(ui, tr!("Changement max de la vitesse des pompes"), &mut s.primary.ramp, 0.1..=50.0, 0.1, " %/s", "");
            row(ui, tr!("Vitesse automatique : minimum"), &mut s.primary.lowest_speed, 10.0..=100.0, 0.5, tr!(" %"), tr!("Si aucune pompe primaire n'atteint 7,5 % (10 % en difficulté avancée), le jeu demande un arrêt d'urgence. Le pilote garde aussi au moins 300 L/min, ou 25 % pour une petite pompe : le débit le plus bas essayé en production"));
        }
        Subsystem::Pressurizer => {
            let x = &mut s.pressurizer;
            row(ui, tr!("Aspersion refermée à"), &mut x.spray_close_below, -50.0..=100.0, 0.5, tr!(" bar au-delà du service"), "");
            row(ui, tr!("Évent refermé à"), &mut x.vent_close_below, -50.0..=100.0, 0.5, tr!(" bar au-delà du service"), "");
            row(ui, tr!("Alerte de pression basse à"), &mut x.low_alert, 0.0..=200.0, 0.5, tr!(" bar sous le service"), "");
            row(ui, tr!("Alerte de pression haute à"), &mut x.high_alert, 0.0..=200.0, 0.5, tr!(" bar au-delà du service"), "");
            row(ui, tr!("Pression de service (secours)"), &mut x.default_operative, 1.0..=400.0, 1.0, " bar", tr!("Utilisée si le jeu ne donne pas PRESSURIZER_PRESSURE_OPERATIVE"));
        }
        Subsystem::SteamGen => {
            let x = &mut s.steam_gen;
            row(ui, tr!("Capacité d'un GV (secours)"), &mut x.capacity, 1000.0..=1_000_000.0, 100.0, "", tr!("Secours seulement : le pilote prend le volume maximal de chaque GV donné par le jeu (VALVE_PANEL_JSON, 60 000 au départ) dès qu'il l'a lu"));
            ui.label(tr!("Suivi de la vapeur"));
            ui.checkbox(&mut x.feedforward, tr!("la pompe envoie autant d'eau qu'il sort de vapeur"))
                .hint(tr!("Comme dans un vrai REP : autant d'eau que de vapeur, le PID corrige le niveau. Décoché : le niveau seul commande."));
            ui.end_row();
            row(ui, tr!("  Eau envoyée pour la vapeur qui sort"), &mut x.ff_gain, 0.0..=3.0, 0.01, "", tr!("1 = autant d'eau que de vapeur"));
            row(
                ui,
                tr!("  Suivi complet au-delà de"),
                &mut x.ff_full_above_steam_pct,
                1.0..=100.0,
                0.5,
                tr!(" % de vapeur"),
                tr!("En % du débit de vapeur nominal d'un GV (50 dans le jeu de base) : la même quantité de vapeur quelle que soit la \
                 pompe (améliorée ou pas). En dessous (peu de vapeur, démarrage), le suivi entre en jeu progressivement"),
            );
            gains(ui, tr!("Correction du niveau d'eau (PID)"), "% / %", &mut x.gains);
            row(ui, tr!("Vitesse min des pompes"), &mut x.min_speed, 0.0..=100.0, 0.5, tr!(" %"), "");
            row(ui, tr!("Vitesse max des pompes"), &mut x.max_speed, 0.0..=100.0, 0.5, tr!(" %"), "");
            row(ui, tr!("Remplissage à l'arrêt : pompes limitées à"), &mut x.fill_max_speed, 0.0..=100.0, 0.5, tr!(" %"), tr!("Sauf si un GV manque d'eau : sa pompe peut alors aller jusqu'à 100 %"));
            row(ui, tr!("Vitesse min des pompes en puissance"), &mut x.power_min_speed, 0.0..=100.0, 0.5, tr!(" %"), tr!("Tant que de la vapeur sort, sauf GV trop plein"));
            row(ui, tr!("Changement max de la vitesse des pompes"), &mut x.rate, 0.1..=100.0, 0.1, " %/s", "");
            row(ui, tr!("Évent refermé sous"), &mut x.vent_close_below, 0.0..=300.0, 0.5, " bar", "");
            row(ui, tr!("Pression visée (affichage seulement)"), &mut x.pressure_target, 1.0..=300.0, 0.5, " bar", tr!("Tenue par le cœur et les turbines"));
            row(ui, tr!("Alerte pression basse sous"), &mut x.pressure_low_alert, 0.0..=300.0, 0.5, " bar", tr!("En puissance : il manque de vapeur"));
            row(ui, tr!("Alerte pression haute au-delà de"), &mut x.high_pressure_alert, 0.0..=300.0, 0.5, " bar", "");
            row(ui, tr!("Purge ouverte au-delà de"), &mut x.drain_above, 0.0..=100.0, 0.5, tr!(" %"), "");
            row(ui, tr!("Purge refermée sous"), &mut x.drain_below, 0.0..=100.0, 0.5, tr!(" %"), "");
            ui.label(tr!("Vannes du circuit"));
            ui.checkbox(&mut x.open_loop_valves, tr!("ouvrir celles du circuit en service si elles sont fermées"))
                .hint(tr!("VALVULA_SALIDA_CONDENSADOR_0x et VALVULA_ENTRADA_CONDENSADOR_0x, comme le fait le jeu à l'étape P11"));
            ui.end_row();
        }
        Subsystem::Turbine => {
            let x = &mut s.turbine;
            ui.label(group(tr!("Montée en vitesse")));
            ui.end_row();
            row(ui, tr!("Lancement si GV au-dessus de"), &mut x.roll_pressure, 0.0..=300.0, 0.5, " bar", tr!("Pression du GV de la turbine (et condenseur prêt, réacteur en puissance)"));
            row(ui, tr!("Vitesse de synchro"), &mut x.sync_rpm, 100.0..=5000.0, 1.0, tr!(" tr/min"), tr!("3 060 tr/min dans le jeu"));
            row(ui, tr!("Écart de vitesse permis pour coupler"), &mut x.sync_band, 1.0..=200.0, 0.5, tr!(" tr/min"), "");
            row(ui, tr!("Accélération"), &mut x.roll_rate, 0.1..=200.0, 0.5, tr!(" tr/min/s"), tr!("Plus doux sur les 200 derniers tr/min"));
            row(ui, tr!("Ouverture max de l'admission (MSCV)"), &mut x.roll_max_opening, 1.0..=100.0, 0.5, tr!(" %"), tr!("Pendant la montée en vitesse"));
            row(ui, tr!("Vitesse max de la vanne d'admission"), &mut x.roll_valve_rate, 0.05..=50.0, 0.05, " %/s", tr!("Pendant la montée en vitesse"));
            row(ui, tr!("Couple max"), &mut x.roll_torque_max, 5.0..=100.0, 0.5, tr!(" %"), tr!("Découplée, la turbine produit déjà ≈ alternateur (400 MW de base) × couple × vitesse / 3 060, qui ne vont que dans les bancs de résistances : plus bas = moins de MW, mais montée plus lente. Jamais sous 5 % (le pilote tient 4 % au moins, le jeu fait ralentir la turbine sous 2 %)"));
            row(ui, tr!("Part des bancs de résistances"), &mut x.resistor_share_pct, 10.0..=100.0, 1.0, tr!(" %"), tr!("Puissance découplée permise pendant la montée, en % de la capacité des bancs annoncée par le jeu (RES_ABSORPTION_CAPACITY_MW), partagée entre les turbines découplées. L'admission est bridée sur les MW mesurés. Bancs à 0 MW : pas de montée ; bancs trop petits pour deux : une turbine à la fois"));
            gains(ui, tr!("Correction de la vitesse de la turbine (PID)"), &format!("% /{}", tr!(" tr/min")), &mut x.roll_gains);
            ui.label(group(tr!("Une fois couplée")));
            ui.end_row();
            row(ui, tr!("Vitesse de changement de la puissance"), &mut x.ramp_pct_s, 0.01..=20.0, 0.05, " %/s", tr!("Par turbine couplée, en % de son alternateur par seconde (0,5 %/s = 2 MW/s pour 400 MW, 2,8 MW/s pour 560 MW), en montée comme en baisse : la centrale suit la demande aussi vite quelle que soit sa taille. L'alternateur vient de la puissance installée annoncée par le jeu"));
            row(ui, tr!("Charge minimale"), &mut x.min_load_mw, 0.0..=500.0, 0.5, " MW", tr!("Par turbine couplée (garde-fou). Le pilote garde de toute façon 4 % de couple de l'alternateur annoncé par le jeu ou mesuré (≈ 16 MW pour 400 MW, 22 MW pour 560 MW) : sous 2 %, le jeu fait ralentir l'alternateur"));
            gains(ui, tr!("Correction de la puissance (PID)"), "% / MW", &mut x.power_gains);
            row(ui, tr!("Ouverture max de l'admission (MSCV)"), &mut x.max_opening, 1.0..=100.0, 0.5, tr!(" %"), "");
            row(ui, tr!("Vitesse max de la vanne d'admission"), &mut x.rate, 0.1..=100.0, 0.1, " %/s", "");
            row(ui, tr!("Admission bloquée sous"), &mut x.min_steam_pressure, 0.0..=300.0, 0.5, " bar", tr!("Pression d'un GV trop basse : il manque de vapeur"));
            row(ui, tr!("Alerte si l'écart de puissance dépasse"), &mut x.drift_alert_pct, 1.0..=100.0, 0.5, tr!(" %"), "");
            ui.label(tr!("Contournement (bypass)"));
            ui.checkbox(&mut x.bypass_control, tr!("piloté : tient la pression des GV")).hint(
                tr!("Vers le condenseur, seulement s'il a son vide. Décoché, le contournement est laissé au joueur."),
            );
            ui.end_row();
            row(ui, tr!("Contournement ouvert au-delà de"), &mut x.steam_pressure_max, 1.0..=300.0, 0.5, " bar", tr!("Pression d'un GV : au-delà, la vapeur en trop part au condenseur"));
            gains(ui, tr!("Correction de la pression par le contournement (PID)"), "% / bar", &mut x.bypass_gains);
            ui.label(group(tr!("Survitesse")));
            ui.end_row();
            row(ui, tr!("Admission fermée au-delà de"), &mut x.overspeed_rpm, 100.0..=6000.0, 1.0, tr!(" tr/min"), tr!("Turbine découplée"));
            ui.label(tr!("Arrêt d'urgence des turbines"));
            ui.checkbox(&mut x.trip_enabled, tr!("STEAM_TURBINE_TRIP en dernier recours"))
                .hint(tr!("Seule utilisation de cette commande : si une turbine dépasse le seuil ci-dessous malgré l'admission fermée"));
            ui.end_row();
            row(ui, tr!("Arrêt d'urgence au-delà de"), &mut x.trip_rpm, 100.0..=6000.0, 1.0, tr!(" tr/min"), "");
        }
        Subsystem::Condenser => {
            let x = &mut s.condenser;
            gains(ui, tr!("Correction de la température (PID)"), "% / °C", &mut x.circ_gains);
            ui.label(tr!("Pompe à vide"));
            ui.checkbox(&mut x.vacuum_pump_bool, tr!("commande True / False au lieu de START / STOP"))
                .hint(tr!("À cocher si le journal montre la commande START refusée ou sans effet"));
            ui.end_row();
            row(ui, tr!("Vide perdu au-delà de"), &mut x.vacuum_lost_pressure, 0.01..=1.0, 0.005, " bar", tr!("Pompe à vide de nouveau en STARTUP"));
            row(ui, tr!("Pompe à vide arrêtée sous"), &mut x.retention_stop, 0.0..=99.0, 0.5, tr!(" % de rétention"), tr!("Elle tournerait à sec ; relancée au seuil de démarrage"));
            row(ui, tr!("Éjecteur SMSI : pression min des GV"), &mut x.smsi_steam_min, 0.0..=300.0, 0.5, " bar", tr!("Pression d'un GV en service nécessaire pour l'alimenter"));
            row(ui, tr!("Éjecteur SMSI : ouverture pour remplir la rétention"), &mut x.smsi_fill_opening, 0.0..=100.0, 1.0, tr!(" %"), tr!("Pompe à vide arrêtée (100 % dans le jeu)"));
            row(ui, tr!("Éjecteur SMSI : ouverture max ensuite"), &mut x.smsi_max, 0.0..=100.0, 1.0, tr!(" %"), tr!("50 % dans le jeu"));
            row(
                ui,
                tr!("Éjecteur SMSI : ouverture min du contournement"),
                &mut x.smsi_bypass_opening,
                0.0..=100.0,
                1.0,
                tr!(" %"),
                tr!("La SMSI prend sa vapeur sur la ligne du contournement : les turbines en AUTO l'ouvrent au moins à cette valeur \
                 (SMSI grande ouverte, au prorata sinon), même sans vide"),
            );
            row(ui, tr!("Éjecteur OMSI : ouverture normale"), &mut x.omsi_base, 0.0..=100.0, 1.0, tr!(" %"), tr!("30 % dans le jeu (étape P12_C5)"));
            row(ui, tr!("Éjecteur OMSI : ouverture min"), &mut x.omsi_min, 0.0..=100.0, 1.0, tr!(" %"), tr!("15 % dans le jeu"));
            row(ui, tr!("Éjecteur OMSI : ouverture max sans vide"), &mut x.omsi_max, 0.0..=100.0, 1.0, tr!(" %"), tr!("60 % dans le jeu"));
            gains(ui, tr!("Correction du niveau de rétention (PID)"), "% / %", &mut x.retention_gains);
            row(ui, tr!("Capacité du réservoir de rétention (secours)"), &mut x.retention_capacity, 1.0..=1_000_000.0, 10.0, "", tr!("Secours seulement : le pilote prend le volume maximal donné par le jeu (VALVE_PANEL_JSON, 2 000 au départ) dès qu'il l'a lu"));
            row(ui, tr!("Capacité du condenseur (secours)"), &mut x.capacity, 1000.0..=10_000_000.0, 1000.0, "", tr!("Secours seulement : le pilote prend le volume maximal donné par le jeu (VALVE_PANEL_JSON, 360 000 au départ) dès qu'il l'a lu"));
            row(ui, tr!("Alerte vide faible sous"), &mut x.vacuum_low_alert, 0.0..=100.0, 0.5, tr!(" %"), tr!("Quand les turbines produisent ; elles se déchargent s'il y reste"));
            row(ui, tr!("Alerte niveau sous"), &mut x.level_low_alert, 0.0..=100.0, 0.5, tr!(" %"), "");
            row(ui, tr!("Alerte niveau au-dessus de"), &mut x.level_high_alert, 0.0..=100.0, 0.5, tr!(" %"), "");
        }
    });
}

/// Carte « Composants améliorés » : facteur de chaque composant, et réglages de secours.
pub fn components_card(ui: &mut egui::Ui, settings: &mut Settings, report: Option<&PilotReport>) {
    ui.label(
        RichText::new(
            tr!("Facteur = effet mesuré ÷ effet de référence (celui avec lequel les réglages ont été faits) : ×2 = composant \
             deux fois plus fort, le pilote divise alors ses gains par 2 (ou raccourcit ses à-coups de bore). Pour les \
             pompes, le jeu annonce leur capacité : le pilote adapte dès qu'elle change, puis affine par la mesure."),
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
                    ui.label(RichText::new(row.name.shown()).color(theme::SOFT));
                    let color = if (row.factor - 1.0).abs() < 0.05 { theme::SOFT } else { theme::BLUE };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("×{:.2}", row.factor)).monospace().strong().color(color));
                        ui.label(RichText::new(format!("({}) → {}", row.source.shown(), row.adapts.shown())).small());
                        if !row.detail.is_empty() {
                            ui.label(RichText::new(row.detail.shown()).small().monospace().color(theme::MUTED));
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
            ui.label(RichText::new(tr!("En attente des premières mesures du jeu…")).color(theme::MUTED));
        }
    }
    ui.add_space(4.0);
    egui::CollapsingHeader::new(tr!("Réglages des composants (secours)")).id_salt("composants_reglages").show(ui, |ui| {
        let k = &mut settings.components;
        ui.label(
            RichText::new(
                tr!("« mesuré » : le pilote suit l'effet mesuré (conseillé). « à la main » : tu donnes le facteur toi-même \
                 (si la mesure se trompe dans ton jeu). « ignoré » : réglages d'origine."),
            )
            .small()
            .color(theme::MUTED),
        );
        grid(ui, "composants_grille", |ui| {
            adaptation_row(ui, tr!("Pompes secondaires (GV)"), &mut k.sg_pumps, tr!("PID du niveau des GV divisé par le facteur"));
            adaptation_row(ui, tr!("Turbines"), &mut k.turbines, tr!("PID de puissance et de vitesse divisés par le facteur"));
            adaptation_row(ui, tr!("Pompes primaires"), &mut k.primary_pumps, tr!("Facteur d'après la capacité annoncée par le jeu"));
            ui.label("");
            ui.checkbox(&mut k.keep_primary_flow, tr!("garder le débit primaire d'origine (vitesse divisée par le facteur)"))
                .on_hover_text(
                    tr!("Décoché (conseillé) : une pompe primaire améliorée donne plus de débit, ce qui refroidit mieux le cœur \
                     sans gêner la régulation. Coché : le pilote baisse sa vitesse pour garder le débit d'origine."),
                );
            ui.end_row();
            adaptation_row(ui, tr!("Dosage du bore"), &mut k.dosing, tr!("À-coups d'injection raccourcis d'autant"));
            adaptation_row(ui, tr!("Filtration du bore"), &mut k.filter, tr!("À-coups de dilution raccourcis d'autant"));
            adaptation_row(
                ui,
                tr!("Circulation du condenseur"),
                &mut k.circulation,
                tr!("Facteur d'après la capacité annoncée par le jeu : vitesse de la pompe et PID de la température"),
            );
        });
        ui.add_space(4.0);
        if ui
            .button(tr!("Prendre l'état actuel comme référence"))
            .on_hover_text(
                tr!("Après avoir réglé les gains à la main pour tes composants actuels : l'effet mesuré maintenant devient la \
                 référence, tous les facteurs repartent de ×1. Enregistré dans data/composants.json."),
            )
            .clicked()
        {
            k.recalibrate();
        }
    });
}

/// Rythmes proposés pour le journal complet (secondes de jeu entre deux lignes, 0 = chaque lecture).
fn journal_rates() -> [(f64, &'static str); 6] {
    [
        (0.0, tr!("à chaque lecture (10 par seconde à ×1)")),
        (0.2, tr!("toutes les 0,2 s de jeu")),
        (0.5, tr!("toutes les 0,5 s de jeu (conseillé)")),
        (1.0, tr!("toutes les secondes de jeu")),
        (2.0, tr!("toutes les 2 s de jeu")),
        (5.0, tr!("toutes les 5 s de jeu")),
    ]
}

/// Carte « Journal complet » : marche / arrêt, rythme, tailles, fichier en cours et dossier.
pub fn journal_card(ui: &mut egui::Ui, settings: &mut Settings, status: &JournalStatus) {
    let j = &mut settings.journal;
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut j.enabled, RichText::new(tr!("Enregistrer le journal complet")).strong());
        ui.separator();
        if let Some(error) = &status.error {
            ui.label(RichText::new(error).color(theme::RED));
        } else if status.recording {
            theme::status_dot(ui, theme::GREEN);
            ui.label(RichText::new(tr!("En cours :")).color(theme::GREEN));
            ui.label(RichText::new(status.file.as_deref().unwrap_or("")).monospace());
            ui.label(RichText::new(size_text(status.file_bytes)).strong());
        } else if j.enabled {
            ui.label(RichText::new(tr!("En attente des premières mesures du jeu…")).color(theme::MUTED));
        } else {
            ui.label(RichText::new(tr!("Arrêté : rien n'est enregistré (coeur.csv et commandes.csv continuent).")).color(theme::AMBER));
        }
    });
    ui.label(
        RichText::new(tr!(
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
            RichText::new(tr!(
                "{} ligne(s) non écrite(s) : le disque n'a pas suivi (la lecture du jeu n'a pas été ralentie). Choisis un rythme plus lent.",
                status.dropped
            ))
            .color(theme::AMBER),
        );
    }
    ui.add_space(4.0);
    ui.add_enabled_ui(j.enabled, |ui| {
        grid(ui, "journal_grille", |ui| {
            ui.label(tr!("Une ligne"))
                .on_hover_text(tr!("Toutes les variables du jeu et l'état du pilote. Les commandes, réglages, phases, pauses et coupures sont notés à part, à l'instant près."));
            let current = journal_rates()
                .iter()
                .find(|(v, _)| (v - j.interval_s).abs() < 1e-9)
                .map_or_else(|| tr!("toutes les {} s de jeu", plain_number(j.interval_s)), |(_, t)| t.to_string());
            egui::ComboBox::from_id_salt("journal_rythme").selected_text(current).width(ui.available_width().min(300.0)).show_ui(ui, |ui| {
                for (value, text) in journal_rates() {
                    ui.selectable_value(&mut j.interval_s, value, text);
                }
            });
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut j.every_read_on_alert, tr!("à chaque lecture pendant une alerte critique (pour voir un incident en détail)"));
            ui.end_row();
            row(ui, tr!("Taille d'un fichier"), &mut j.max_file_mb, 1.0..=2000.0, 1.0, tr!(" Mo"), tr!("Au-delà, le journal continue dans un fichier « _suite2 », « _suite3 »… (plus facile à envoyer)."));
            row(ui, tr!("Place de tous les journaux"), &mut j.max_total_mb, 10.0..=100_000.0, 10.0, tr!(" Mo"), tr!("Au-delà, les journaux complets les plus anciens sont effacés."));
        });
    });
    ui.label(
        RichText::new(
            tr!("Environ 5 à 15 Mo par heure de jeu à 0,5 s, compressé. Pour signaler un problème : ouvre le dossier, prends le fichier \
             « journal_<date>_<heure>.jsonl.gz » de la partie (et ses « _suite » s'il y en a) et joins-le à ton message."),
        )
        .small()
        .color(theme::MUTED),
    );
    ui.add_space(4.0);
    let id = egui::Id::unique("journal_dossier");
    if ui
        .button(tr!("Ouvrir le dossier des journaux"))
        .on_hover_text(tr!("Ouvre {} dans l'explorateur de fichiers.", status.dir.display()))
        .clicked()
    {
        let message = open_folder(&status.dir).err();
        ui.data_mut(|d| d.insert_temp(id, message));
    }
    if let Some(Some(error)) = ui.data(|d| d.get_temp::<Option<String>>(id)) {
        ui.label(RichText::new(tr!("Impossible d'ouvrir le dossier : {error}")).color(theme::RED));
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
        tr!("{:.0} ko", b / 1e3)
    } else if b < 1e9 {
        tr!("{} Mo", plain_number((b / 1e5).round() / 10.0))
    } else {
        tr!("{} Go", plain_number((b / 1e8).round() / 10.0))
    }
}

/// Nombre sans zéros inutiles, avec le séparateur décimal de la langue.
fn plain_number(x: f64) -> String {
    let text = format!("{x:.2}");
    lang::decimal(text.trim_end_matches('0').trim_end_matches('.'))
}

/// Une ligne de réglage d'un groupe de composants : mesuré, à la main (avec son facteur) ou ignoré.
fn adaptation_row(ui: &mut egui::Ui, label: &str, a: &mut Adaptation, hint: &str) {
    ui.label(label).on_hover_text(hint);
    ui.horizontal(|ui| {
        ui.radio_value(&mut a.mode, Adapt::Measured, tr!("mesuré"));
        ui.radio_value(&mut a.mode, Adapt::Manual, tr!("à la main"));
        ui.add_enabled(a.mode == Adapt::Manual, egui::DragValue::new(&mut a.factor).range(0.2..=5.0).speed(0.01).prefix("×").max_decimals(2));
        ui.radio_value(&mut a.mode, Adapt::Off, tr!("ignoré"));
    });
    ui.end_row();
}

pub fn command_format(ui: &mut egui::Ui, settings: &mut Settings) {
    let c = &mut settings.commands;
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!("Séparateur décimal :"));
        ui.radio_value(&mut c.decimal, DecimalStyle::Point, tr!("point (65.5)"));
        ui.radio_value(&mut c.decimal, DecimalStyle::Comma, tr!("virgule (65,5)"));
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!("Booléens :"));
        ui.radio_value(&mut c.bools, BoolStyle::Capitalized, "True / False");
        ui.radio_value(&mut c.bools, BoolStyle::Lower, "true / false");
        ui.radio_value(&mut c.bools, BoolStyle::Digit, "1 / 0");
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!("Barres :"));
        ui.radio_value(&mut c.rods_100_is_inserted, true, tr!("100 % dans le jeu = enfoncées à fond"));
        ui.radio_value(&mut c.rods_100_is_inserted, false, tr!("100 % dans le jeu = sorties à fond"));
    });
    ui.label(
        RichText::new(
            tr!("Dans le jeu, 100 % = barres enfoncées à fond (confirmé par le manuel ; réacteur à l'arrêt, \
             RODS_POS_ACTUAL valait 100). Les seuils du bore s'affichent dans ce sens."),
        )
        .small()
        .color(theme::MUTED),
    );
}

/// Page « Commandes » : les dernières commandes calculées par le pilote.
pub fn journal(ui: &mut egui::Ui, report: Option<&PilotReport>) {
    let Some(r) = report else {
        ui.label(RichText::new(tr!("Pas encore de données du pilote.")).color(theme::MUTED));
        return;
    };
    ui.label(
        RichText::new(tr!(
            "{} commande(s) envoyée(s) au jeu depuis le lancement. Les 120 dernières calculées, la plus récente en haut :",
            r.commands_sent
        ))
        .color(theme::SOFT),
    );
    ui.add_space(8.0);
    if r.journal.is_empty() {
        ui.label(RichText::new(tr!("Aucune commande pour l'instant : tout est sur OFF, ou rien n'a eu besoin de bouger.")).color(theme::MUTED));
        return;
    }
    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        egui::Grid::new("journal").num_columns(5).striped(true).spacing([28.0, 8.0]).show(ui, |ui| {
            for title in [tr!("Quand"), tr!("Élément"), tr!("Variable"), tr!("Valeur"), tr!("Résultat")] {
                ui.label(theme::overline(title));
            }
            ui.end_row();
            for e in &r.journal {
                ui.label(RichText::new(tr!("il y a {} s", e.at.elapsed().as_secs())).color(theme::MUTED));
                ui.label(super::overview::name(e.subsystem));
                ui.label(RichText::new(&e.variable).monospace().color(theme::SOFT));
                ui.label(RichText::new(&e.value).monospace().color(theme::IVORY));
                match &e.outcome {
                    Outcome::Sent => ui.label(RichText::new(tr!("envoyée")).color(theme::GREEN)),
                    Outcome::DryRun => ui.label(RichText::new(tr!("essai, non envoyée")).color(theme::AMBER)),
                    Outcome::Failed(msg) => ui.label(RichText::new(tr!("échec : {msg}")).color(theme::RED)),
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
    use crate::lang::{self, Lang};
    use crate::ui::overview::ORDER;

    #[test]
    fn cartes_de_la_page_reglages_tiennent_dans_leur_colonne() {
        let inner = ((widgets::TWO_COLUMNS_MIN_WIDTH - widgets::GAP) / 2.0).floor() - 2.0 * widgets::CARD_MARGIN;
        let mut settings = Settings::default();
        let report = crate::ui::sample_report(&settings);
        let status = JournalStatus { file: Some("journal_2026-12-27_12h45m07.jsonl.gz".into()), recording: true, ..Default::default() };
        for lang in Lang::offered() {
            lang::set(lang);
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            for _ in 0..3 {
                ctx.run_ui(egui::RawInput::default(), |ui| {
                    let mut width = |name: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                        let zone = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(inner, f32::INFINITY));
                        let layout = egui::Layout::top_down(egui::Align::LEFT);
                        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(name).max_rect(zone).layout(layout));
                        add(&mut child);
                        let width = child.min_rect().width();
                        assert!(width <= inner + 0.5, "{name} ({lang:?}) : {width:.1} px pour {inner:.1}");
                    };
                    width("journal", &mut |ui| journal_card(ui, &mut settings, &status));
                    width("composants", &mut |ui| components_card(ui, &mut settings, Some(&report)));
                    width("format", &mut |ui| command_format(ui, &mut settings));
                })
                .drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn consignes_et_reglages_avances_tiennent_dans_leur_carte() {
        // De la colonne la plus étroite (deux colonnes, tout juste) à une très large.
        let narrowest = ((widgets::TWO_COLUMNS_MIN_WIDTH - widgets::GAP) / 2.0).floor() - 2.0 * widgets::CARD_MARGIN;
        let mut settings = Settings::default();
        let report = crate::ui::sample_report(&settings);
        // Le cœur a un deuxième bouton pendant un arrêt : un état pour chacun.
        let core_states = [(CoreProgram::Stop, true), (CoreProgram::Cooldown, false), (CoreProgram::Shutdown, false)].map(|(program, waits)| {
            let mut report = report.clone();
            report.key.core_program = Some(program);
            report.key.core_waits_for_breaker = waits;
            report.key.core_cold = Some(false);
            report
        });
        // Toutes les largeurs en français, la plus étroite dans les autres langues.
        let in_french = [458.0, 540.0, 610.0, 760.0, 940.0].map(|inner| (Lang::French, inner));
        for (lang, inner) in Lang::offered().map(|lang| (lang, narrowest)).chain(in_french) {
            lang::set(lang);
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
                    for (n, report) in core_states.iter().enumerate() {
                        let zone = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(inner, f32::INFINITY));
                        let layout = egui::Layout::top_down(egui::Align::LEFT);
                        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("arrêt", n)).max_rect(zone).layout(layout));
                        setpoints(&mut child, Subsystem::Rods, &mut settings, Some(report));
                        let width = &mut widths[Subsystem::Rods.index()];
                        *width = width.max(child.min_rect().width());
                    }
                });
                output.drop_without_applying_deltas();
            }
            for sub in ORDER {
                assert!(widths[sub.index()] <= inner + 0.5, "{sub:?} ({lang:?}) : {:.1} px pour {inner:.1}", widths[sub.index()]);
            }
        }
    }

    #[test]
    fn chaque_profil_dit_ce_qui_le_distingue() {
        lang::set(Lang::French);
        let mut settings = Settings::default();
        let report = crate::ui::sample_report(&settings);
        let texts = |s: &Settings| OperatingProfile::ALL.map(|profile| profile_details(s, profile, Some(&report)));
        let [eco, normal, power] = texts(&settings);
        assert!(eco[1].contains("320 à 350 °C"), "{eco:?}");
        // Même cœur en Normal et en Puissance : l'usage, les pompes et la vapeur en réserve les séparent.
        assert_eq!(normal[1], power[1]);
        assert!([0, 2, 3].iter().all(|&i| normal[i] != power[i]), "{normal:?} {power:?}");
        assert!(normal[3].contains("10 %") && power[2].contains("50 %") && power[3].contains("25 %"), "{normal:?} {power:?}");
        // Sans la vitesse automatique, rien ne les sépare : c'est dit, et aucune réserve n'est promise.
        settings.primary.auto = false;
        let [eco, normal, power] = texts(&settings);
        assert!(power[0].starts_with("Pareil que Normal") && normal[1..] == power[1..], "{normal:?} {power:?}");
        assert_eq!((eco.len(), normal.len()), (4, 3));
    }

    /// Fait glisser la souris sur chaque ligne des réglages avancés, case cochée ou pas : seuls les
    /// réglages d'un élément débloqué changent.
    #[test]
    fn reglages_avances_grises_tant_que_la_case_n_est_pas_cochee() {
        lang::set(Lang::French);
        let drag_everywhere = |sub: Subsystem, unlocked: Option<Subsystem>| {
            let mut settings = Settings::default();
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            if let Some(sub) = unlocked {
                ctx.data_mut(|d| d.insert_temp(unlocked_id(sub), true));
            }
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 1600.0));
            let mut frame = |events: Vec<egui::Event>| {
                let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
                ctx.run_ui(input, |ui| advanced(ui, sub, &mut settings)).drop_without_applying_deltas();
            };
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            };
            frame(vec![]);
            // Sous la case et son avertissement, dans la colonne des valeurs.
            for y in (60..1600).step_by(12) {
                for x in (300..700).step_by(40) {
                    let (from, to) = (egui::pos2(x as f32, y as f32), egui::pos2(x as f32 + 30.0, y as f32));
                    frame(vec![egui::Event::PointerMoved(from)]);
                    frame(vec![button(from, true)]);
                    frame(vec![egui::Event::PointerMoved(to)]);
                    frame(vec![button(to, false)]);
                }
            }
            settings
        };
        for sub in ORDER {
            assert_eq!(drag_everywhere(sub, None), Settings::default(), "{sub:?} : grisé par défaut");
        }
        assert_eq!(drag_everywhere(Subsystem::Boron, Some(Subsystem::Rods)), Settings::default(), "une case par élément");
        let changed = drag_everywhere(Subsystem::Rods, Some(Subsystem::Rods));
        let d = Settings::default();
        assert_ne!(changed.safety.alarm_temp, d.safety.alarm_temp);
        assert_ne!(changed.rods.heatup_rate, d.rods.heatup_rate);
        assert_ne!(changed.rods.medium_speeds, d.rods.medium_speeds);
        assert_ne!(changed.rods.fast_speeds, d.rods.fast_speeds);
    }
}
