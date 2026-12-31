//! Page « Maintenance » : l'état de chaque composant et ce qu'il demande, mettre la centrale ou un seul circuit
//! en maintenance, suivre les étapes, puis tout remettre en service.

use eframe::egui::{self, Align, Color32, Layout, Rect, RichText, Sense, Stroke, pos2, vec2};

use super::element_view::section;
use super::steady::steady;
use super::widgets::{self, GAP, number};
use super::{icons, overview, theme};
use crate::control::condition::{Grade, Group, ServiceRow};
use crate::control::maintenance::Step;
use crate::control::plant::LOOPS;
use crate::control::wear::SERVICEABLE_WEAR;
use crate::control::{Level, MaintenanceReport, MaintenanceTarget, Mode, PilotReport, Settings, Stage, StepState};
use crate::lang::{self, Joined, Text, tr};

/// Colonnes du tableau des composants (px) ; la dernière, les conseils, prend le reste.
const DOT_WIDTH: f32 = 8.0;
const NAME_WIDTH: f32 = 200.0;
const WEAR_WIDTH: f32 = 84.0;
const INTEGRITY_WIDTH: f32 = 70.0;
const COLUMN_GAP: f32 = 14.0;

/// Repère du menu : un composant n'attend plus, ou la maintenance demande un geste au joueur.
pub fn menu_alert(report: Option<&PilotReport>) -> Option<Level> {
    let m = &report?.maintenance;
    let waits = m.steps.iter().any(|s| matches!(s.state, StepState::Player(_)));
    match worst(&m.rows) {
        Grade::Stop => Some(Level::Critical),
        _ => waits.then_some(Level::Warning),
    }
}

/// Pastille du menu : la couleur du composant le plus mal en point, et ce qu'elle veut dire. Rien tant que
/// l'usure n'est pas lue.
pub fn menu_state(report: Option<&PilotReport>) -> Option<(Color32, String)> {
    let m = &report?.maintenance;
    let grade = worst(&m.rows);
    // Pas de vert tant que le pilote n'a pas reconnu tout le rapport.
    let color = if grade < Grade::Plan && !m.unread.is_empty() { theme::MUTED } else { grade_color(grade) };
    (grade > Grade::Unknown).then(|| (color, verdict(m).into_iter().map(|(text, _)| text).collect::<Vec<_>>().join("\n")))
}

fn worst(rows: &[ServiceRow]) -> Grade {
    rows.iter().map(ServiceRow::grade).max().unwrap_or_default()
}

/// Vert : rien à faire. Orange : à prévoir. Rouge : sans attendre.
fn grade_color(grade: Grade) -> Color32 {
    match grade {
        Grade::Unknown => theme::MUTED,
        Grade::Good | Grade::Serviceable => theme::GREEN,
        Grade::Plan => theme::AMBER,
        Grade::Stop => theme::RED,
    }
}

/// L'état de tous les composants en une ou deux phrases : ceux qui demandent quelque chose, par leur nom.
fn verdict(m: &MaintenanceReport) -> Vec<(String, Color32)> {
    let rows = &m.rows;
    let named = |grade: Grade| {
        let names: Vec<Text> = rows.iter().filter(|r| r.grade() == grade).map(|r| r.name.clone()).collect();
        (!names.is_empty()).then(|| names.joined(", ").shown().to_string())
    };
    let mut lines = Vec::new();
    lines.extend(named(Grade::Stop).map(|names| (tr!("À traiter sans attendre : {names}"), theme::RED)));
    lines.extend(named(Grade::Plan).map(|names| (tr!("Entretien à prévoir : {names}"), theme::AMBER)));
    if lines.is_empty() {
        lines.push(match worst(rows) {
            Grade::Unknown => (tr!("L'usure des composants n'est pas encore lue").into(), theme::MUTED),
            _ if !m.unread.is_empty() => {
                (tr!("Les composants lus sont en bon état, mais le pilote n'a pas reconnu tout le rapport du jeu").into(), theme::SOFT)
            }
            _ => (tr!("Tous les composants sont en bon état").into(), theme::GREEN),
        });
    }
    lines
}

pub fn show(ui: &mut egui::Ui, settings: &mut Settings, report: Option<&PilotReport>) {
    egui::ScrollArea::vertical().id_salt("page_maintenance").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        widgets::card(ui, |ui| state_card(ui, settings, report));
        ui.add_space(GAP);
        let steps = report.map_or(&[][..], |r| &r.maintenance.steps);
        if !steps.is_empty() {
            widgets::card(ui, |ui| steady(ui, "etapes_maintenance", |ui| steps_card(ui, steps)));
            ui.add_space(GAP);
        }
        widgets::card(ui, |ui| components_card(ui, report.map(|r| &r.maintenance)));
        ui.add_space(GAP);
        let zones = widgets::two_columns(ui);
        let left = widgets::column(ui, "maintenance_gauche", zones.left(), |ui| {
            widgets::card(ui, |ui| options_card(ui, settings, report));
        });
        let right = widgets::column(ui, "maintenance_droite", zones.right(left), |ui| {
            widgets::card(ui, by_hand_card);
        });
        zones.finish(ui, left, right);
        ui.add_space(GAP);
    });
}

fn paragraph(ui: &mut egui::Ui, text: impl Into<String>, size: f32, color: Color32) {
    ui.add(egui::Label::new(RichText::new(text).size(size).color(color)).wrap());
}

fn target_name(target: MaintenanceTarget) -> String {
    match target {
        MaintenanceTarget::Plant => tr!("Toute la centrale").into(),
        MaintenanceTarget::Loop(i) => tr!("Circuit {}", i + 1),
    }
}

/// Où en est la maintenance, en une phrase.
fn headline(m: &MaintenanceReport) -> (String, Color32) {
    let Some(job) = &m.job else {
        return if m.leftover {
            (tr!("La centrale est restée arrêtée comme après une maintenance").into(), theme::AMBER)
        } else {
            (tr!("Aucune maintenance en cours").into(), theme::SOFT)
        };
    };
    let name = target_name(job.target);
    match (job.stage, job.target) {
        (Stage::Restoring, _) if job.released => {
            (tr!("{name} : tu peux redémarrer le cœur, les derniers remplissages se terminent"), theme::GREEN)
        }
        (Stage::Restoring, _) => (tr!("{name} : remise en service en cours"), theme::BLUE),
        _ if m.ready && m.rods_awaited => (tr!("{name} : prêt, mais attends que les barres soient en haut avant de les changer"), theme::GREEN),
        _ if m.ready && m.steps.iter().any(|s| s.state != StepState::Done) => {
            (tr!("{name} : prêt, tu peux réparer et remplacer pendant que les circuits finissent de se vider"), theme::GREEN)
        }
        _ if m.ready => (tr!("{name} : prêt, tu peux réparer et remplacer"), theme::GREEN),
        (Stage::Securing, _) => (tr!("{name} : arrêt des équipements, dans l'ordre"), theme::BLUE),
        (Stage::Stopping, MaintenanceTarget::Plant) => (tr!("{name} : arrêt et refroidissement du cœur"), theme::BLUE),
        (Stage::Stopping, MaintenanceTarget::Loop(_)) => (tr!("{name} : la turbine se décharge"), theme::BLUE),
    }
}

/// État, et les boutons utiles du moment.
fn state_card(ui: &mut egui::Ui, settings: &mut Settings, report: Option<&PilotReport>) {
    let Some(report) = report else {
        ui.label(theme::title(tr!("Maintenance"), 20.0));
        paragraph(ui, tr!("En attente des premières mesures du jeu…"), 13.0, theme::MUTED);
        return;
    };
    let m = &report.maintenance;
    ui.label(theme::title(tr!("Maintenance"), 20.0));
    for (text, color) in verdict(m) {
        paragraph(ui, text, 14.0, color);
    }
    ui.add_space(6.0);
    let (text, color) = headline(m);
    paragraph(ui, text, 14.0, color);
    if let Some(why) = &m.notice {
        paragraph(ui, tr!("Demande refusée : {}", why.shown()), 13.0, theme::AMBER);
    }
    if let Some(job) = &m.job {
        if job.target == MaintenanceTarget::Plant
            && let Some(idle) = m.idle_minutes.filter(|x| *x >= 60.0)
        {
            paragraph(
                ui,
                tr!("{:.0} h de jeu sans fournir d'énergie. À 12 h, le jeu retire une licence, sauf arrêt de maintenance demandé à la ville.", (idle / 60.0).floor()),
                13.0,
                theme::SOFT,
            );
        }
        ui.add_space(4.0);
        running_buttons(ui, settings, job.stage, job.target);
        return;
    }
    if m.leftover {
        ui.add_space(4.0);
        let button = widgets::tinted_button(tr!("Remettre en service"), theme::AUTO_FILL, theme::GREEN);
        let hint = tr!(
            "Referme les évents et les vidanges, remet l'eau qui manque, rouvre les vannes des GV, remet le cœur en mode NOMINAL et relance \
             les pompes primaires. Passe en AUTO le cœur, les pompes primaires, les générateurs de vapeur, les turbines et le condenseur"
        );
        if ui.add(button).on_hover_text(hint).clicked() {
            settings.recover_from_maintenance();
        }
        return;
    }
    let asked = egui::Id::unique("maintenance_cible");
    match ui.data(|d| d.get_temp::<Option<MaintenanceTarget>>(asked)).flatten() {
        Some(target) => {
            if let Some(confirmed) = confirmation(ui, settings, target) {
                if confirmed {
                    settings.enter_maintenance(target);
                }
                ui.data_mut(|d| d.insert_temp(asked, None::<MaintenanceTarget>));
            }
        }
        None => {
            if let Some(target) = choice(ui, report) {
                ui.data_mut(|d| d.insert_temp(asked, Some(target)));
            }
        }
    }
}

fn running_buttons(ui: &mut egui::Ui, settings: &mut Settings, stage: Stage, target: MaintenanceTarget) {
    let back = match stage {
        Stage::Stopping => {
            let hint = match target {
                MaintenanceTarget::Plant => {
                    tr!("Rien n'est encore coupé. Le cœur finit de s'arrêter : relance la production depuis sa page si tu le veux")
                }
                MaintenanceTarget::Loop(_) => tr!("La turbine reprend sa charge"),
            };
            Some((tr!("Annuler la maintenance"), theme::FIELD, theme::IVORY, hint))
        }
        Stage::Securing => {
            let hint = match target {
                MaintenanceTarget::Plant => {
                    tr!("Quand tes réparations sont finies : referme les vannes de vidange, remplit les circuits, relance les pompes et remet le \
                         bore. Le cœur reste à l'arrêt, tu le démarres ensuite depuis sa page")
                }
                MaintenanceTarget::Loop(_) => {
                    tr!("Quand tes réparations sont finies : le GV se remplit, sa pompe primaire repart doucement, puis la turbine remonte et tu la couples")
                }
            };
            Some((tr!("Remettre en service"), theme::AUTO_FILL, theme::GREEN, hint))
        }
        Stage::Restoring => None,
    };
    match back {
        Some((text, fill, ink, hint)) => {
            if ui.add(widgets::tinted_button(text, fill, ink)).on_hover_text(hint).clicked() {
                settings.maintenance.leave();
            }
        }
        None => {
            let button = widgets::tinted_button(tr!("Revenir en maintenance"), theme::FIELD, theme::IVORY);
            if ui.add(button).on_hover_text(tr!("Arrête de nouveau ce qui vient d'être relancé")).clicked() {
                settings.enter_maintenance(target);
            }
        }
    }
}

/// Que mettre en maintenance ? Rend le choix cliqué.
fn choice(ui: &mut egui::Ui, report: &PilotReport) -> Option<MaintenanceTarget> {
    let m = &report.maintenance;
    let mut chosen = None;
    paragraph(
        ui,
        tr!("Le pilote amène les équipements dans l'état que le jeu exige pour les réparer, et les y tient jusqu'à ce que tu les remettes \
             en service."),
        13.0,
        theme::TEXT,
    );
    ui.add_space(4.0);
    let built: Vec<usize> = (0..LOOPS).filter(|&i| report.key.gauges.loops[i].installed).collect();
    ui.horizontal_wrapped(|ui| {
        if ui.add(widgets::tinted_button(tr!("Toute la centrale"), theme::GOLD_FILL, theme::GOLD)).clicked() {
            chosen = Some(MaintenanceTarget::Plant);
        }
        for &i in &built {
            let name = target_name(MaintenanceTarget::Loop(i));
            let button = widgets::tinted_button(&name, theme::FIELD, theme::IVORY);
            if ui.add_enabled(m.loops[i].is_none(), button).clicked() {
                chosen = Some(MaintenanceTarget::Loop(i));
            }
        }
    });
    for &i in &built {
        if let Some(why) = &m.loops[i] {
            paragraph(ui, tr!("Circuit {} seul : pas possible, {}", i + 1, why.shown()), 12.5, theme::MUTED);
        }
    }
    chosen
}

/// Ce qui va se passer. `Some(true)` : confirmé, `Some(false)` : annulé.
fn confirmation(ui: &mut egui::Ui, settings: &Settings, target: MaintenanceTarget) -> Option<bool> {
    let mut answer = None;
    ui.add_space(4.0);
    match target {
        MaintenanceTarget::Plant => {
            ui.label(RichText::new(tr!("Mettre toute la centrale en maintenance ?")).family(theme::semibold()).size(14.0).color(theme::IVORY));
            paragraph(
                ui,
                tr!("La production s'arrête : tu découples les turbines une fois déchargées, les barres s'enfoncent et le cœur refroidit (environ \
                     un quart d'heure depuis la pleine puissance). Le pilote arrête ensuite tout le reste, les pompes primaires en dernier."),
                13.0,
                theme::TEXT,
            );
            if settings.maintenance.empty_circuits {
                paragraph(
                    ui,
                    tr!("Il vide enfin les circuits par leurs évents et leurs vidanges, et referme chaque vanne une fois son circuit à 0. Au \
                         retour, il remet l'eau avant de relancer les pompes, puis le bore, parti avec l'eau du cœur."),
                    13.0,
                    theme::TEXT,
                );
            }
            paragraph(
                ui,
                tr!("Avant de confirmer : branche l'alimentation externe et demande un arrêt de maintenance à la ville."),
                13.0,
                theme::AMBER,
            );
        }
        MaintenanceTarget::Loop(i) => {
            let n = i + 1;
            ui.label(RichText::new(tr!("Mettre le circuit {n} en maintenance ?")).family(theme::semibold()).size(14.0).color(theme::IVORY));
            paragraph(
                ui,
                tr!("La turbine {n} se décharge pendant que les autres prennent le relais, puis tu ouvres son disjoncteur. Le pilote arrête \
                     ensuite les pompes de ce circuit et isole son GV. Les autres circuits continuent de produire, moins si la demande dépasse \
                     ce qu'ils peuvent donner."),
                13.0,
                theme::TEXT,
            );
        }
    }
    let switched: Vec<&str> = target.elements().iter().filter(|s| settings.modes.get(**s) != Mode::Auto).map(|s| overview::name(*s)).collect();
    if !switched.is_empty() {
        paragraph(ui, tr!("Passent en AUTO : {}", switched.join(", ")), 13.0, theme::SOFT);
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if ui.add(widgets::tinted_button(tr!("Confirmer"), theme::STOP_FILL, theme::IVORY)).clicked() {
            answer = Some(true);
        }
        if ui.add(widgets::tinted_button(tr!("Ne rien changer"), theme::FIELD, theme::IVORY)).clicked() {
            answer = Some(false);
        }
    });
    answer
}

/// Étapes : ce qui est fait, ce qui est en cours, ce que le joueur doit faire.
fn steps_card(ui: &mut egui::Ui, steps: &[Step]) {
    let done = steps.iter().filter(|s| s.state == StepState::Done).count();
    section(ui, &tr!("Étapes ({done} sur {})", steps.len()));
    for step in steps {
        let (glyph, color, detail) = match &step.state {
            StepState::Done => (icons::CHECK_CIRCLE, theme::GREEN, None),
            StepState::Doing(text) => (icons::ARROWS_CLOCKWISE, theme::BLUE, Some(text.shown().to_string())),
            StepState::Player(gesture) => (icons::WARNING, theme::AMBER, Some(tr!("À toi : {}", gesture.shown()))),
            StepState::Waiting => (icons::PAUSE, theme::MUTED, None),
        };
        let ink = if step.state == StepState::Waiting { theme::MUTED } else { theme::IVORY };
        ui.horizontal_top(|ui| {
            ui.label(theme::icon(glyph, 16.0, color));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                paragraph(ui, step.label.shown(), 13.5, ink);
                if let Some(detail) = detail {
                    paragraph(ui, detail, 12.5, color);
                }
            });
        });
    }
}

/// Ce que le jeu n'exige pas pour réparer : au choix du joueur, avant que l'arrêt ne commence.
fn options_card(ui: &mut egui::Ui, settings: &mut Settings, report: Option<&PilotReport>) {
    section(ui, tr!("Options"));
    paragraph(
        ui,
        tr!("Le jeu n'en exige aucune pour réparer. À choisir avant l'arrêt des équipements, sauf les trois dernières, possibles jusqu'à la \
             remise en service."),
        12.5,
        theme::MUTED,
    );
    let stage = report.and_then(|r| r.maintenance.job.as_ref()).map(|j| j.stage);
    let open = stage.is_none_or(|stage| stage == Stage::Stopping);
    // Changer une cellule se décide aussi une fois la centrale à l'arrêt.
    let refuel = stage != Some(Stage::Restoring);
    let m = &mut settings.maintenance;
    // Les GV sont déjà vidés par la première option.
    let emptied = m.empty_circuits;
    // Et le combustible est toujours remonté avant les barres.
    let rods = m.lift_rods;
    let options = [
        (
            &mut m.empty_circuits,
            open,
            tr!("Vider les circuits"),
            tr!("Par les évents et les vidanges : turbines, GV et, pour toute la centrale, condenseur et cœur. Chaque vanne se referme une \
                 fois son circuit à 0, et tu peux réparer sans attendre. Au retour, le pilote remet l'eau, ce qui prend plus de temps"),
        ),
        (
            &mut m.empty_store,
            open && emptied,
            tr!("Vider aussi la réserve d'eau du cœur (CST)"),
            tr!("Toute la centrale seulement. C'est elle qui remplit le cœur au retour : le pilote doit d'abord la remplir depuis le \
                 réservoir extérieur. Décoche pour redémarrer plus tôt"),
        ),
        (
            &mut m.depressurize,
            open,
            tr!("Faire tomber la pression du circuit primaire"),
            tr!("Toute la centrale seulement. Tu coupes le chauffage du pressuriseur, le pilote ouvre l'aspersion et l'évent"),
        ),
        (
            &mut m.drain,
            open && !emptied,
            tr!("Vider les générateurs de vapeur"),
            tr!("Par leurs purges. Ils se remplissent à la remise en service, ce qui la rend plus longue"),
        ),
        (
            &mut m.lift_fuel,
            refuel && !rods,
            tr!("Remonter le combustible"),
            tr!("Toute la centrale seulement. Le pilote ne touche pas aux trappes : tu sors le combustible toi-même avec la grue"),
        ),
        (
            &mut m.lift_rods,
            refuel,
            tr!("Remonter les barres pour les changer"),
            tr!("Toute la centrale seulement. Le pilote remonte d'abord le combustible, puis les barres à fond : tu les changes toi-même avec la \
                 grue. La remise en service les enfonce avant de redescendre le combustible"),
        ),
        (
            &mut m.half_pool,
            refuel,
            tr!("Vider la piscine du cœur à 50 %"),
            tr!("Toute la centrale seulement. Pour changer une cellule, en plus de « Remonter le combustible » : le jeu n'ouvre les trappes que \
                 piscine à moitié vide. Sans cette case, elle reste pleine. La remise en service la remplit"),
        ),
    ];
    for (value, enabled, name, detail) in options {
        ui.add_space(2.0);
        ui.add_enabled_ui(enabled, |ui| ui.horizontal_top(|ui| {
            ui.add(egui::Checkbox::without_text(value));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                if ui.add(egui::Label::new(RichText::new(name).size(13.5).color(theme::IVORY)).wrap().sense(egui::Sense::click())).clicked() {
                    *value = !*value;
                }
                paragraph(ui, detail, 12.5, theme::SOFT);
            });
        }));
    }
}

/// Ce que l'API du jeu ne permet pas de commander.
fn by_hand_card(ui: &mut egui::Ui) {
    section(ui, tr!("À faire toi-même"));
    paragraph(ui, tr!("Le jeu ne laisse pas le pilote commander ces gestes."), 12.5, theme::MUTED);
    let gestures = [
        tr!("Brancher l'alimentation externe avant l'arrêt : sans turbine, elle seule fait tourner les pompes."),
        tr!("Demander un arrêt de maintenance à la ville (centre de communications) : au bout de 12 h de jeu sans fournir d'énergie, le \
             jeu retire une licence."),
        tr!("Ouvrir les disjoncteurs des turbines, puis les refermer au retour."),
        tr!("Couper le chauffage et le thermostat du pressuriseur, si tu répares le chauffage ou fais tomber la pression."),
        tr!("Débrancher un transformateur ou arrêter un groupe diesel avant de le réparer."),
        tr!("Lancer et payer chaque réparation ou remplacement sur la tablette du jeu."),
        tr!("Au retour : rallumer le chauffage du pressuriseur et les pompes que tu as éteintes à leur interrupteur, et faire livrer de \
             l'acide borique s'il en manque."),
    ];
    for gesture in gestures {
        ui.horizontal_top(|ui| {
            ui.label(RichText::new("•").size(13.0).color(theme::GOLD));
            paragraph(ui, gesture, 13.0, theme::TEXT);
        });
    }
}

fn group_name(group: Group) -> String {
    match group {
        Group::Core => tr!("Cœur et pressuriseur").into(),
        Group::Loop(i) => tr!("Circuit {}", i + 1),
        Group::Condenser => tr!("Condenseur").into(),
        Group::Boron => tr!("Bore et chimie").into(),
        Group::Power => tr!("Électricité").into(),
        Group::Water => tr!("Eau et réservoirs").into(),
    }
}

fn dot(ui: &mut egui::Ui, grade: Grade) {
    let (rect, _) = ui.allocate_exact_size(vec2(DOT_WIDTH, 17.0), Sense::hover());
    let color = grade_color(grade);
    if grade == Grade::Unknown {
        ui.painter().circle_stroke(rect.center(), 3.0, Stroke::new(1.5, color));
    } else {
        ui.painter().circle_filled(rect.center(), 3.5, color);
    }
}

/// Largeurs des colonnes : nom, usure, intégrité, conseils.
fn columns(width: f32) -> [f32; 4] {
    let name = NAME_WIDTH.min(width * 0.26);
    let rest = width - DOT_WIDTH - name - WEAR_WIDTH - INTEGRITY_WIDTH - 4.0 * COLUMN_GAP;
    [name, WEAR_WIDTH, INTEGRITY_WIDTH, rest.max(80.0)]
}

/// Chaque composant : son usure, son intégrité, et à droite ce qu'il faut en faire.
fn components_card(ui: &mut egui::Ui, m: Option<&MaintenanceReport>) {
    section(ui, tr!("Composants"));
    let Some(m) = m.filter(|m| !m.rows.is_empty()) else {
        paragraph(ui, tr!("En attente des premières mesures du jeu…"), 13.0, theme::MUTED);
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 2.0);
        for (grade, meaning) in
            [(Grade::Good, tr!("bon état")), (Grade::Plan, tr!("entretien à prévoir")), (Grade::Stop, tr!("sans attendre"))]
        {
            dot(ui, grade);
            ui.label(RichText::new(lang::sentence(meaning)).size(12.5).color(theme::SOFT));
            ui.add_space(12.0);
        }
    });
    paragraph(
        ui,
        tr!("Les deux repères de chaque barre sont ces seuils. Ils viennent des règles du jeu et changent d'un composant à l'autre. Le jeu \
             accepte l'entretien au-dessus de {SERVICEABLE_WEAR:.0} % d'usure."),
        12.5,
        theme::MUTED,
    );
    if let Some((reading, old)) = &m.reading {
        paragraph(ui, reading.shown(), 12.5, if *old { theme::AMBER } else { theme::SOFT });
        paragraph(
            ui,
            tr!("Elle ne change pas entre deux analyses. Pour la mettre à jour, demande à l'AO une analyse de maintenance préventive."),
            12.5,
            theme::MUTED,
        );
    }
    if m.filtered {
        paragraph(
            ui,
            tr!("Sur la tablette du jeu, le rapport d'entretien est filtré : il ne montre que ce qui se répare. Décoche ce filtre pour voir \
                 l'usure de tous les composants."),
            12.5,
            theme::AMBER,
        );
    }
    if !m.unread.is_empty() {
        let titles = m.unread.join(", ");
        paragraph(
            ui,
            tr!("Le pilote ne reconnaît pas ces parties du rapport d'entretien du jeu : {titles}. Regarde l'état de leurs composants sur la \
                 tablette du jeu."),
            12.5,
            theme::AMBER,
        );
    }
    ui.add_space(4.0);
    let width = ui.available_width();
    let widths = columns(width);
    ui.spacing_mut().item_spacing = vec2(COLUMN_GAP, 0.0);
    ui.horizontal_top(|ui| {
        ui.allocate_exact_size(vec2(DOT_WIDTH, 1.0), Sense::hover());
        for (title, width) in ["", tr!("Usure"), tr!("Intégrité"), tr!("Ce qu'il faut faire")].into_iter().zip(widths) {
            cell(ui, width, |ui| paragraph(ui, title, 12.0, theme::MUTED));
        }
    });
    let mut group = None;
    for row in &m.rows {
        if group.replace(row.part.group()) != Some(row.part.group()) {
            ui.add_space(12.0);
            ui.label(theme::overline(&group_name(row.part.group())));
            ui.add_space(3.0);
        }
        let left = ui.cursor().left();
        ui.painter().hline(left..=(left + width), ui.cursor().top(), Stroke::new(1.0, theme::LINE));
        ui.add_space(5.0);
        component(ui, row, widths, m.job.is_some());
        ui.add_space(5.0);
    }
}

fn cell(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui);
    });
}

/// Une ligne du tableau.
fn component(ui: &mut egui::Ui, row: &ServiceRow, [name, wear, integrity, rest]: [f32; 4], in_maintenance: bool) {
    let grade = row.grade();
    // Un chiffre ne prend une couleur que s'il demande quelque chose.
    let ink = |grade: Grade| match grade {
        Grade::Plan | Grade::Stop => grade_color(grade),
        Grade::Serviceable => theme::IVORY,
        _ => theme::SOFT,
    };
    let read = row.wear.unwrap_or_default();
    ui.horizontal_top(|ui| {
        dot(ui, grade);
        cell(ui, name, |ui| paragraph(ui, row.name.shown(), 13.0, theme::TEXT));
        cell(ui, wear, |ui| {
            let Some(x) = read.wear else {
                paragraph(ui, "—", 13.0, theme::MUTED);
                return;
            };
            let about = if row.estimated { "≈ " } else { "" };
            ui.label(RichText::new(format!("{about}{} %", number(Some(x), 0))).family(theme::medium()).size(13.5).color(ink(row.wear_grade)));
            wear_bar(ui, x, row.part.wear_limits(), row.wear_grade);
        });
        cell(ui, integrity, |ui| match read.integrity {
            Some(x) => paragraph(ui, format!("{} %", number(Some(x), 0)), 13.0, ink(row.integrity_grade)),
            None => paragraph(ui, "—", 13.0, theme::MUTED),
        });
        cell(ui, rest, |ui| {
            steady(ui, ("composant", row.part), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let color = if grade >= Grade::Plan { grade_color(grade) } else { theme::TEXT };
                paragraph(ui, lang::sentence(row.advice.shown()), 13.0, color);
                if !row.details.is_empty() {
                    paragraph(ui, lang::sentence(row.details.joined(" · ").shown()), 12.5, theme::SOFT);
                }
                if let Some(note) = &row.note {
                    paragraph(ui, tr!("Le jeu signale : {note}"), 12.5, theme::SOFT);
                }
                if row.to_service || in_maintenance {
                    match &row.missing {
                        Some(why) => paragraph(ui, tr!("Pour réparer : {}", why.shown()), 12.5, theme::MUTED),
                        None => paragraph(ui, tr!("Prêt : le jeu accepte la réparation"), 12.5, theme::GREEN),
                    }
                }
            });
        });
    });
}

/// L'usure sur une barre, avec les deux seuils du composant.
fn wear_bar(ui: &mut egui::Ui, wear: f64, limits: [f64; 2], grade: Grade) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 4.0));
    // Les barres de contrôle se changent bien avant 10 % d'usure : une échelle à leur mesure.
    let full = if limits[1] < 10.0 { 1.25 * limits[1] } else { 100.0 };
    let at = |x: f64| track.left() + track.width() * (x / full).clamp(0.0, 1.0) as f32;
    let fill = if grade >= Grade::Plan { grade_color(grade) } else { theme::SOFT };
    ui.painter().rect_filled(track, 2.0, theme::TRACK);
    ui.painter().rect_filled(Rect::from_min_max(track.min, pos2(at(wear), track.bottom())), 2.0, fill);
    for (limit, color) in limits.into_iter().zip([theme::AMBER, theme::RED]) {
        ui.painter().vline(at(limit), rect.y_range(), Stroke::new(1.5, color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::Pilot;
    use crate::lang::{self, Lang};
    use crate::sim::Sim;

    fn drive(sim: &mut Sim, pilot: &mut Pilot, settings: &Settings, cycles: usize) -> PilotReport {
        for _ in 0..cycles {
            let values = sim.values();
            pilot.set_valves(sim.panel());
            for command in pilot.step(&values, settings, 0.5) {
                let text = command.value.format(&settings.commands);
                sim.post(&command.variable, &text).unwrap();
            }
            sim.step(0.5);
        }
        pilot.report()
    }

    /// Un rapport du jeu dont une mise à jour a renommé deux parties.
    fn half_read() -> PilotReport {
        let mut sim = Sim::cold_shutdown();
        let renamed = sim.maintenance_report().replace(">CONDENSEUR<", ">ЭЛЕКТРОНАГРЕВАТЕЛИ КОМПЕНСАТОРА ДАВЛЕНИЯ<");
        sim.old_report = Some(renamed.replace(">POMPES DE CIRCULATION<", ">POMPES HYDRAULIQUES DES CIRCUITS<"));
        drive(&mut sim, &mut Pilot::new(), &Settings::default(), 4)
    }

    /// Rapports du faux jeu à chaque moment : avant, à l'arrêt, prêt, remise en service, demande refusée.
    fn reports(settings: &mut Settings) -> Vec<PilotReport> {
        let (mut sim, mut pilot) = (Sim::cold_shutdown(), Pilot::new());
        let mut run = |settings: &Settings, cycles: usize| drive(&mut sim, &mut pilot, settings, cycles);
        (settings.maintenance.depressurize, settings.maintenance.half_pool, settings.maintenance.lift_rods) = (true, true, true);
        let mut all = vec![run(settings, 4)];
        settings.enter_maintenance(MaintenanceTarget::Plant);
        all.push(run(settings, 4));
        all.push(run(settings, 1200));
        settings.maintenance.leave();
        all.push(run(settings, 4));
        assert_eq!(all[0].maintenance.job, None);
        assert!(all[1].maintenance.job.is_some() && !all[2].maintenance.rows.is_empty());
        assert_eq!(all[3].maintenance.job.as_ref().map(|j| j.stage), Some(Stage::Restoring));
        all.push(half_read());
        all
    }

    /// Tant que le pilote n'a pas reconnu tout le rapport du jeu, il ne dit pas que tout va bien.
    #[test]
    fn pas_de_vert_sur_un_rapport_mal_reconnu() {
        let shown = |report: &PilotReport| (verdict(&report.maintenance), menu_state(Some(report)).unwrap().0);
        let whole = shown(&drive(&mut Sim::cold_shutdown(), &mut Pilot::new(), &Settings::default(), 4));
        let renamed = shown(&half_read());
        assert_eq!((whole.0[0].0.as_str(), whole.1), ("Tous les composants sont en bon état", theme::GREEN));
        assert!(renamed.0[0].0.contains("n'a pas reconnu"), "{:?}", renamed.0);
        assert_eq!(renamed.1, theme::MUTED);
    }

    #[test]
    fn la_page_tient_dans_ses_colonnes() {
        let narrowest = ((widgets::TWO_COLUMNS_MIN_WIDTH - GAP) / 2.0).floor() - 2.0 * widgets::CARD_MARGIN;
        let mut settings = Settings::default();
        let reports = reports(&mut settings);
        for lang in Lang::offered() {
            lang::set(lang);
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            for _ in 0..3 {
                ctx.run_ui(egui::RawInput::default(), |ui| {
                    let mut width = |name: String, add: &mut dyn FnMut(&mut egui::Ui)| {
                        let zone = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), vec2(narrowest, f32::INFINITY));
                        let layout = Layout::top_down(Align::LEFT);
                        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(&name).max_rect(zone).layout(layout));
                        add(&mut child);
                        let width = child.min_rect().width();
                        assert!(width <= narrowest + 0.5, "{name} ({lang:?}) : {width:.1} px pour {narrowest:.1}");
                    };
                    for (n, report) in reports.iter().enumerate() {
                        width(format!("état {n}"), &mut |ui| state_card(ui, &mut settings, Some(report)));
                        width(format!("étapes {n}"), &mut |ui| steps_card(ui, &report.maintenance.steps));
                        width(format!("options {n}"), &mut |ui| options_card(ui, &mut settings, Some(report)));
                        width(format!("composants {n}"), &mut |ui| components_card(ui, Some(&report.maintenance)));
                    }
                    for target in [MaintenanceTarget::Plant, MaintenanceTarget::Loop(2)] {
                        width(format!("confirmation {target:?}"), &mut |ui| {
                            let _ = confirmation(ui, &Settings::default(), target);
                        });
                    }
                    width("gestes".into(), &mut by_hand_card);
                })
                .drop_without_applying_deltas();
            }
        }
    }
}
