//! Page « Vue d'ensemble » : production, instruments du cœur, alertes, et une petite carte par
//! élément de la centrale avec son interrupteur OFF / ESSAI / AUTO.
//!
//! Toutes les zones ont une taille fixe, qui ne dépend que de la fenêtre : une valeur qui
//! s'allonge ou une alerte qui apparaît ne fait rien bouger. Le détail d'un élément (toutes ses
//! mesures, ses réglages) est sur sa propre page, un clic sur sa carte l'ouvre.

use eframe::egui::{self, Align, Color32, Layout, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};

use crate::lang::tr;
use super::trend::Trend;
use super::widgets::{self, Bar, CARD_MARGIN, Dial, GAP, METRIC_HEIGHT, Metric, number};
use super::{cells_view, icons, theme};
use crate::control::{
    Care, CoreOrder, CoreProgram, KeyValues, Level, LoopState, Mode, Phase, PilotReport, SUBSYSTEMS, Settings, Subsystem, SubsystemReport,
    TotalDemandCheck, TotalDemandGauge,
};

/// Ordre des éléments, du plus important au moins important : le cœur et la production en tête,
/// le pressuriseur et les sécurités (SCRAM) en dernier.
pub const ORDER: [Subsystem; SUBSYSTEMS] = [
    Subsystem::Rods,
    Subsystem::Turbine,
    Subsystem::SteamGen,
    Subsystem::Condenser,
    Subsystem::Grid,
    Subsystem::Boron,
    Subsystem::Primary,
    Subsystem::Pressurizer,
    Subsystem::Safety,
];

/// Largeur minimale d'une carte d'élément : trois colonnes dès 1 240 px, donc aussi sur un écran de
/// 1920 px agrandi à 125 % par Windows (1536 px, moins le menu et les marges).
const CARD_MIN_WIDTH: f32 = 404.0;
const MAX_COLUMNS: usize = 3;
/// Hauteur d'une carte d'élément (px), la même pour toutes.
const CARD_HEIGHT: f32 = 2.0 * CARD_MARGIN + HEADER_HEIGHT + 8.0 + METRIC_HEIGHT;
const HEADER_HEIGHT: f32 = 54.0;
/// Hauteur de la rangée du haut (px) : elle prend la place que laissent les cartes, dans ces limites.
const HERO_MIN_HEIGHT: f32 = 244.0;
const HERO_MAX_HEIGHT: f32 = 340.0;
/// Hauteur des alertes quand elles prennent toute la largeur (px).
const ALERTS_HEIGHT: f32 = 128.0;

/// Nom d'un élément, à l'écran.
pub fn name(sub: Subsystem) -> &'static str {
    match sub {
        Subsystem::Rods => tr!("Cœur"),
        Subsystem::Turbine => tr!("Production"),
        Subsystem::SteamGen => tr!("Générateurs de vapeur"),
        Subsystem::Condenser => tr!("Condenseur"),
        Subsystem::Grid => tr!("Poste électrique"),
        Subsystem::Boron => tr!("Bore et xénon"),
        Subsystem::Primary => tr!("Pompes primaires"),
        Subsystem::Pressurizer => tr!("Pressuriseur"),
        Subsystem::Safety => tr!("Sécurités"),
    }
}

/// Alerte affichée : celles du pilote, plus celles de la fenêtre (liaison, réglages non enregistrés).
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub level: Level,
    /// Élément concerné ; `None` : le pilote lui-même.
    pub subsystem: Option<Subsystem>,
    pub message: String,
}

impl Notice {
    pub fn from_report(report: Option<&PilotReport>) -> Vec<Self> {
        report.map_or(Vec::new(), |r| {
            r.alerts.iter().map(|a| Self { level: a.level, subsystem: Some(a.subsystem), message: a.message.shown().to_string() }).collect()
        })
    }
}

/// Niveau de l'alerte la plus grave d'un élément.
pub fn worst(notices: &[Notice], sub: Subsystem) -> Option<Level> {
    notices.iter().filter(|n| n.subsystem == Some(sub)).map(|n| n.level).max()
}

pub fn level_style(level: Level) -> (&'static str, Color32) {
    match level {
        Level::Critical => (icons::X_CIRCLE, theme::RED),
        Level::Warning => (icons::WARNING, theme::AMBER),
        Level::Info => (icons::INFO, theme::BLUE),
    }
}

/// Les cadres de la page, d'après la largeur seule. Lu aussi par les tests.
#[derive(Debug, Clone)]
struct Frames {
    /// Fonds de la rangée du haut : un seul pour la production et les instruments s'ils sont côte à côte.
    hero: Vec<Rect>,
    /// Contenus, marges ôtées.
    production: Rect,
    instruments: Rect,
    alerts: Rect,
    /// Dans l'ordre de [`ORDER`].
    cards: Vec<Rect>,
    bottom: f32,
}

fn column_count(width: f32) -> usize {
    (((width + GAP) / (CARD_MIN_WIDTH + GAP)).floor() as usize).clamp(1, MAX_COLUMNS)
}

/// Largeur d'une colonne de cartes, parmi `columns`.
fn card_width(width: f32, columns: usize) -> f32 {
    ((width - GAP * (columns as f32 - 1.0)) / columns as f32).floor()
}

/// `height` : hauteur visible de la page, à remplir si possible sans défiler.
fn frames(origin: egui::Pos2, width: f32, height: f32) -> Frames {
    let columns = column_count(width);
    let column = card_width(width, columns);
    let span = |n: usize| column * n as f32 + GAP * (n as f32 - 1.0);
    let at = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(origin.x + x, origin.y + y), vec2(w.max(1.0), h));
    let rows = ORDER.len().div_ceil(columns) as f32;
    let cards_height = rows * CARD_HEIGHT + (rows - 1.0) * GAP;
    let (hero, production, instruments, alerts, top);
    if columns >= 2 {
        // Production et instruments dans une même carte, sur deux colonnes ; alertes à côté si une
        // troisième colonne existe, dessous sinon.
        let beside = columns >= 3;
        let below = if beside { 0.0 } else { ALERTS_HEIGHT + GAP };
        let hero_height = (height - cards_height - GAP - below).clamp(HERO_MIN_HEIGHT, HERO_MAX_HEIGHT);
        let card = at(0.0, 0.0, span(2), hero_height);
        let inner = card.shrink(CARD_MARGIN);
        let split = inner.left() + (inner.width() * 0.40).floor();
        production = Rect::from_min_max(inner.min, pos2(split - 20.0, inner.bottom()));
        instruments = Rect::from_min_max(pos2(split + 12.0, inner.top()), inner.max);
        hero = vec![card];
        alerts = if beside { at(span(2) + GAP, 0.0, column, hero_height) } else { at(0.0, hero_height + GAP, span(2), ALERTS_HEIGHT) };
        top = hero_height + GAP + below;
    } else {
        let (first, second) = (at(0.0, 0.0, width, HERO_MIN_HEIGHT), at(0.0, HERO_MIN_HEIGHT + GAP, width, HERO_MIN_HEIGHT));
        production = first.shrink(CARD_MARGIN);
        instruments = second.shrink(CARD_MARGIN);
        hero = vec![first, second];
        alerts = at(0.0, 2.0 * (HERO_MIN_HEIGHT + GAP), width, ALERTS_HEIGHT);
        top = 2.0 * (HERO_MIN_HEIGHT + GAP) + ALERTS_HEIGHT + GAP;
    }
    let cards = (0..ORDER.len())
        .map(|k| {
            let (row, i) = (k / columns, k % columns);
            at(i as f32 * (column + GAP), top + row as f32 * (CARD_HEIGHT + GAP), column, CARD_HEIGHT)
        })
        .collect();
    Frames { hero, production, instruments, alerts, cards, bottom: origin.y + top + cards_height }
}

/// La page. Modifie les modes et ordres dans `settings` ; rend l'élément dont la page est demandée.
pub fn show(ui: &mut egui::Ui, settings: &mut Settings, report: Option<&PilotReport>, notices: &[Notice], trend: &Trend) -> Option<Subsystem> {
    let mut open = None;
    let page_height = ui.available_height();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let origin = ui.cursor().min;
        let f = frames(origin, ui.available_width(), page_height);
        ui.allocate_rect(Rect::from_min_max(origin, pos2(origin.x + ui.available_width(), f.bottom)), Sense::hover());
        for rect in &f.hero {
            widgets::card_background(ui.painter(), *rect, theme::LINE);
        }
        if f.hero.len() == 1 {
            let x = f.instruments.left() - 16.0;
            ui.painter().vline(x, f.production.y_range(), Stroke::new(1.0, theme::LINE));
        }
        production(ui, f.production, report, trend);
        instruments(ui, f.instruments, settings, report);
        if let Some(sub) = alerts(ui, f.alerts, report.is_some(), notices) {
            open = Some(sub);
        }
        for (sub, rect) in ORDER.into_iter().zip(&f.cards) {
            if card(ui, *rect, sub, settings, report, worst(notices, sub)) {
                open = Some(sub);
            }
        }
    });
    open
}

fn production(ui: &mut egui::Ui, rect: Rect, report: Option<&PilotReport>, trend: &Trend) {
    let k = report.map(|r| &r.key);
    let (power, demand) = (k.and_then(|k| k.power_mw), k.and_then(|k| k.shown_demand()));
    let stop = k.and_then(stop_status);
    let idle = k.is_some_and(|k| k.city_idle);
    widgets::fixed(ui, "production", rect, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(theme::overline(tr!("Production")));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(number(power, 0)).family(theme::display()).size(46.0).color(theme::IVORY));
            ui.vertical(|ui| {
                ui.add_space(26.0);
                ui.label(RichText::new("MW").family(theme::medium()).size(14.0).color(theme::MUTED));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.vertical(|ui| {
                    ui.add_space(8.0);
                    let event = k.and_then(|k| k.total_demand);
                    let check = k.and_then(|k| k.total_demand_check);
                    let (text, color) = match (power, demand) {
                        _ if stop.is_some() => stop.map_or((String::new(), theme::MUTED), |(text, color)| (text.to_string(), color)),
                        _ if idle => (tr!("la ville n'attend rien").to_string(), theme::SOFT),
                        (Some(p), _) if event.is_some() => total_demand(p, event),
                        (Some(_), _) if check.is_some() => (total_demand_check(check), theme::GOLD),
                        (Some(p), Some(d)) => gap(p, d, k.and_then(|k| k.grid.absorbed_mw)),
                        _ => ("—".to_string(), theme::MUTED),
                    };
                    ui.with_layout(Layout::top_down(Align::Max), |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if stop.is_some() && !idle {
                                ui.label(RichText::new(tr!("Demande non suivie")).size(13.0).color(theme::SOFT)).on_hover_text(tr!(
                                    "Pendant un arrêt, le pilote ne suit plus la demande de la ville. Elle passera à 0 à l'heure où la \
                                     ville n'attendra plus de courant."
                                ));
                                return;
                            }
                            // Le trait gris de la courbe, en guise de légende.
                            let (mark, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            ui.painter().hline(mark.x_range(), mark.center().y, Stroke::new(1.4, theme::SOFT));
                            let demand = if event.is_some() { tr!("Demande MAX").to_string() } else { tr!("Demande {} MW", number(demand, 0)) };
                            let label = ui.label(RichText::new(demand).size(13.0).color(theme::SOFT));
                            if idle {
                                label.on_hover_text(tr!(
                                    "La ville n'attend pas de courant en ce moment : démarrage pas encore demandé, arrêt accordé ou \
                                     coupure de son réseau. Le jeu annonce quand même sa demande habituelle ({} MW). Elle s'affichera \
                                     ici à l'heure où la ville attendra du courant.",
                                    number(k.and_then(|k| k.demand_mw), 0)
                                ));
                            }
                        });
                        let line = ui.label(RichText::new(text).size(13.0).family(theme::medium()).color(color));
                        if stop.is_some() {
                            return;
                        }
                        if let Some(event) = event {
                            line.on_hover_text(tr!(
                                "Demande totale : la ville achète tout ce que tu produis. Les turbines couplées peuvent donner {} MW, \
                                 les transformateurs en porter {} : le pilote s'arrête à la plus basse des deux limites.",
                                number(Some(event.turbines_mw), 0),
                                number(event.transformers_mw, 0)
                            ));
                        } else if check.is_some() {
                            line.on_hover_text(tr!(
                                "La centrale produit plus que la demande et le surplus ne part pas aux bancs de résistances : une Demande \
                                 totale est peut-être déjà en cours. Le jeu ne l'annonce pas, le pilote le vérifie et garde la production \
                                 en attendant."
                            ));
                        }
                    });
                });
            });
        });
        ui.add_space(4.0);
        let size = ui.available_size();
        trend.show(ui, size);
    });
}

/// Où en est l'arrêt du cœur, à la place de l'écart à la demande ; `None` hors arrêt.
fn stop_status(k: &KeyValues) -> Option<(&'static str, Color32)> {
    k.stopping().then(|| match k.core_program {
        _ if k.phase.upkeep.is_some() => (tr!("en maintenance"), theme::BLUE),
        Some(CoreProgram::Stop) => (tr!("mise à l'arrêt en cours"), theme::AMBER),
        Some(CoreProgram::Cooldown) => (tr!("refroidissement du cœur en cours"), theme::BLUE),
        _ => (tr!("à l'arrêt"), theme::BLUE),
    })
}

/// Phase écrite en haut de la fenêtre, sur toutes les pages : nom, précision, couleurs des deux. Pendant une
/// mise à l'arrêt, ce qu'elle attend, et d'abord ce qu'elle attend du joueur : le cœur est encore chaud et la
/// phase mesurée dirait « Puissance, stable » (partie du 28/12/2026 : disjoncteur attendu 95 s sans être vu).
///
/// Pendant la maintenance de toute la centrale, où elle en est : les barres que le joueur sort pour les changer ne sont
/// pas un démarrage.
pub fn phase_line(k: &KeyValues) -> (String, String, Color32, Color32) {
    if let Some(upkeep) = &k.phase.upkeep {
        let name = if upkeep.restoring { tr!("Remise en service") } else { tr!("Maintenance") };
        let color = if upkeep.asks { theme::AMBER } else { theme::SOFT };
        return (name.to_string(), upkeep.detail.shown().to_string(), theme::BLUE, color);
    }
    if k.core_program == Some(CoreProgram::Stop) {
        let open: Vec<String> = (1..).zip(k.breakers_to_open).filter(|(_, open)| *open).map(|(n, _)| n.to_string()).collect();
        let (detail, color) = if !open.is_empty() {
            (tr!("à toi : ouvre le disjoncteur, turbine {}", open.join(", ")), theme::AMBER)
        } else if k.core_waits_for_breaker {
            (tr!("les turbines baissent leur charge avant le découplage").to_string(), theme::SOFT)
        } else {
            (tr!("les barres s'enfoncent").to_string(), theme::SOFT)
        };
        return (tr!("Mise à l'arrêt").to_string(), detail, theme::AMBER, color);
    }
    if let Some(lit) = k.still_lit
        && k.phase.phase == Phase::Shutdown
    {
        let detail = match (lit.care, k.boron_ppm, lit.ppm_goal) {
            (Care::Dosing, Some(ppm), Some(goal)) => {
                Some((tr!("cœur encore allumé barres à fond, bore {ppm:.0} → {goal:.0} ppm"), theme::SOFT))
            }
            (Care::Player, ..) if k.core_program != Some(CoreProgram::Run) => {
                Some((tr!("à toi : cœur encore allumé barres à fond").to_string(), theme::AMBER))
            }
            _ => None,
        };
        if let Some((detail, color)) = detail {
            return (k.phase.phase.label().shown().to_string(), detail, theme::BLUE, color);
        }
    }
    let color = match k.phase.phase {
        Phase::Unknown => theme::MUTED,
        Phase::Shutdown => theme::BLUE,
        Phase::Startup | Phase::Lowering => theme::AMBER,
        Phase::Power => theme::GREEN,
    };
    (k.phase.phase.label().shown().to_string(), k.phase.detail.shown().to_string(), color, theme::SOFT)
}

/// Écart entre production et demande : texte et couleur. Un surplus que les bancs de résistances
/// absorbent est normal (la vanne d'une turbine avance par crans entiers) : pas de couleur.
fn gap(power: f64, demand: f64, absorbed: Option<f64>) -> (String, Color32) {
    let surplus = power - demand;
    if surplus >= 0.5 && absorbed.is_some_and(|a| a >= surplus * 0.8 - 0.5) {
        return (tr!("surplus {surplus:.0} MW, aux bancs"), theme::SOFT);
    }
    (gap_text(power, demand), gap_color(power, demand))
}

/// Pendant la Demande totale : le maximum visé et ce qui le fixe, à la place de l'écart à la demande
/// habituelle. Vert une fois ce maximum presque atteint (la vanne avance par crans entiers).
fn total_demand(power: f64, event: Option<TotalDemandGauge>) -> (String, Color32) {
    let Some((event, max)) = event.and_then(|e| Some((e, e.max_mw?))) else {
        return (tr!("le pilote ne pousse pas la production").to_string(), theme::AMBER);
    };
    let text = if event.limited_by_transformers() {
        tr!("max {max:.0} MW (transformateurs)")
    } else {
        tr!("max {max:.0} MW (turbines)")
    };
    (text, if power >= 0.9 * max { theme::GREEN } else { theme::GOLD })
}

/// Demande totale peut-être déjà en cours : l'avancement de la vérification, à la place de l'écart.
fn total_demand_check(check: Option<TotalDemandCheck>) -> String {
    let (elapsed, total) = check.map_or((0.0, 0.0), |c| (c.elapsed_s, c.total_s));
    tr!("Demande MAX ? vérification {elapsed:.0} s sur {total:.0} s")
}

fn signed(x: f64) -> String {
    let text = number(Some(x), 2);
    if x > 0.0 && text != "0.00" { format!("+{text}") } else { text }
}

/// Écart en MW et en pour cent de la demande.
fn gap_text(power: f64, demand: f64) -> String {
    let gap = power - demand;
    if gap.abs() < 0.5 {
        tr!("à la demande").to_string()
    } else if demand.abs() >= 1.0 {
        tr!("écart {gap:+.0} MW ({:+.1} %)", gap / demand * 100.0)
    } else {
        tr!("écart {gap:+.0} MW")
    }
}

/// Même barème qu'avant : vert à 3 % de la demande près, orange à 10 %, rouge au-delà.
fn gap_color(power: f64, demand: f64) -> Color32 {
    let base = demand.abs().max(50.0);
    let gap = (power - demand).abs();
    if gap <= base * 0.03 {
        theme::GREEN
    } else if gap <= base * 0.10 {
        theme::AMBER
    } else {
        theme::RED
    }
}

/// Température affichée au bout du cadran : assez loin du SCRAM pour le voir venir.
fn temperature_range(settings: &Settings) -> (f64, f64) {
    (0.0, ((settings.safety.scram_temp * 1.15) / 100.0).ceil().max(1.0) * 100.0)
}

fn instruments(ui: &mut egui::Ui, rect: Rect, settings: &Settings, report: Option<&PilotReport>) {
    let empty = KeyValues::default();
    let k = report.map_or(&empty, |r| &r.key);
    let s = &settings.safety;
    let range = temperature_range(settings);
    let temp_color = match k.core_temp {
        Some(t) if t >= s.alarm_temp => theme::RED,
        Some(t) if t >= k.core_temp_due + settings.rods.drift_alert => theme::AMBER,
        _ => theme::GOLD,
    };
    let temperature = Dial {
        label: tr!("Température du cœur"),
        short: tr!("Cœur"),
        value: k.core_temp,
        decimals: 2,
        unit: "°C",
        note: match k.core_program {
            _ if k.holds_temp() => tr!("visée {:.0} °C", k.core_temp_target),
            Some(CoreProgram::Stop | CoreProgram::Cooldown) => tr!("vers {:.0} °C", k.core_cold_temp),
            _ if k.phase.upkeep.is_some() => tr!("en maintenance").to_string(),
            _ => tr!("à l'arrêt").to_string(),
        },
        range,
        target: k.holds_temp().then_some(k.core_temp_target),
        zones: vec![(s.scram_temp, range.1, theme::RED), (s.alarm_temp, s.scram_temp, theme::AMBER)],
        color: temp_color,
        hint: tr!("Repère champagne : température visée. Graduations orange : alarme ; rouges : SCRAM. Ces seuils se règlent sur la page du cœur."),
    };
    // Barres dans le sens du jeu (100 % = enfoncées à fond, sauf réglage contraire).
    let inserted = settings.commands.rods_100_is_inserted;
    let as_game = |extraction: f64| if inserted { 100.0 - extraction } else { extraction };
    let b = &settings.boron;
    let mut zones: Vec<(f64, f64, Color32)> = Vec::new();
    // Le pilote choisit le niveau de bore : les barres vont où il faut, seule la fin de leur course compte.
    let ends = if k.boron_chosen { vec![(b.too_withdrawn, 100.0)] } else { vec![(0.0, b.too_inserted), (b.too_withdrawn, 100.0)] };
    for (from, to) in ends {
        let (x, y) = (as_game(from), as_game(to));
        zones.push((x.min(y), x.max(y), theme::tint(theme::AMBER, 0.6)));
    }
    if !k.boron_chosen {
        zones.push((as_game(b.band_low).min(as_game(b.band_high)), as_game(b.band_low).max(as_game(b.band_high)), theme::GOLD));
    }
    // Centrale à l'arrêt : barres enfoncées et condenseur à l'air sont normaux, rien à signaler.
    let stopped = k.phase.phase == Phase::Shutdown;
    let rods = Dial {
        label: if inserted { tr!("Insertion des barres") } else { tr!("Sortie des barres") },
        short: tr!("Barres"),
        value: if inserted { k.rods_game } else { k.rods_extraction },
        decimals: 1,
        unit: "%",
        note: if inserted { tr!("sorties à {} %", number(k.rods_extraction, 1)) } else { tr!("valeur du jeu {} %", number(k.rods_game, 1)) },
        range: (0.0, 100.0),
        target: None,
        zones,
        color: rods_color(k, settings),
        hint: if k.boron_chosen {
            tr!("Graduations orange : fin de course des barres, il ne reste presque plus de marge. Le pilote choisit le niveau de bore (réglage sur la page du bore).")
        } else {
            tr!("Graduations champagne : plage idéale en puissance ; orange : le bore corrige (réglages sur la page du bore).")
        },
    };
    let service = k.pressurizer_operative.unwrap_or(settings.pressurizer.default_operative);
    let pressure_alert = settings.pressurizer.low_alert.max(settings.pressurizer.high_alert);
    // Sans chaleur, le circuit n'a pas de pression à tenir : basse, elle ne se signale plus.
    let slack = stopped && k.core_temp.is_some_and(|t| t <= 150.0) && k.pressurizer_pressure.is_some_and(|p| p < service);
    let pressure_color = match k.pressurizer_pressure.map(|p| (p - service).abs()) {
        _ if slack => theme::GOLD,
        Some(gap) if gap > pressure_alert => theme::RED,
        Some(gap) if gap > 5.0 => theme::AMBER,
        _ => theme::GOLD,
    };
    let pressure = Dial {
        label: tr!("Pression pressuriseur"),
        short: tr!("Pressuriseur"),
        value: k.pressurizer_pressure,
        decimals: 1,
        unit: "bar",
        note: tr!("service {service:.0} bar"),
        range: (0.0, (service * 1.25 / 20.0).ceil().max(1.0) * 20.0),
        target: Some(service),
        zones: vec![(service + settings.pressurizer.high_alert, f64::INFINITY, theme::AMBER)],
        color: pressure_color,
        hint: tr!("Repère champagne : pression de service du jeu."),
    };
    let vacuum_ready = k.condenser_ready == Some(true) || k.vacuum.is_some_and(|v| v >= 99.0);
    let vacuum_color = match k.vacuum {
        Some(_) if vacuum_ready || stopped => theme::GOLD,
        Some(v) if v >= settings.condenser.vacuum_low_alert => theme::AMBER,
        Some(_) => theme::RED,
        None => theme::GOLD,
    };
    let vacuum = Dial {
        label: tr!("Vide du condenseur"),
        short: tr!("Vide"),
        value: k.vacuum,
        decimals: 1,
        unit: "%",
        note: match k.condenser_ready {
            Some(true) => tr!("prêt pour la vapeur").to_string(),
            Some(false) => tr!("pas prêt pour la vapeur").to_string(),
            None => String::new(),
        },
        range: (0.0, 100.0),
        target: None,
        zones: vec![(0.0, settings.condenser.vacuum_low_alert, theme::tint(theme::AMBER, 0.6))],
        color: vacuum_color,
        hint: tr!("Graduations orange : vide trop faible pour envoyer la vapeur."),
    };
    widgets::fixed(ui, "instruments", rect, |ui| {
        let dials = [temperature, rods, pressure, vacuum];
        let size = ui.available_size();
        let width = (size.x / dials.len() as f32).floor();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for d in &dials {
                widgets::dial(ui, vec2(width, size.y), d);
            }
        });
    });
}

/// Barres trop sorties en puissance : orange, il ne reste presque plus de marge. Trop enfoncées,
/// c'est l'état normal à faible puissance : rien à signaler.
fn rods_color(k: &KeyValues, settings: &Settings) -> Color32 {
    let out = k.rods_extraction.is_some_and(|e| e > settings.boron.too_withdrawn);
    if out && k.phase.phase == Phase::Power { theme::AMBER } else { theme::GOLD }
}

/// Alertes, dans un cadre fixe qui défile. Rend l'élément de l'alerte cliquée.
fn alerts(ui: &mut egui::Ui, rect: Rect, has_report: bool, notices: &[Notice]) -> Option<Subsystem> {
    let worst = notices.iter().map(|n| n.level).max();
    let line = match worst {
        Some(Level::Critical) => theme::tint(theme::RED, 0.55),
        Some(Level::Warning) => theme::tint(theme::AMBER, 0.40),
        _ => theme::LINE,
    };
    widgets::card_background(ui.painter(), rect, line);
    let mut open = None;
    widgets::fixed(ui, "alertes", rect.shrink(CARD_MARGIN), |ui| {
        let title = ui.label(theme::overline(tr!("Alertes"))).rect;
        if !notices.is_empty() {
            let color = worst.map_or(theme::MUTED, |l| level_style(l).1);
            let font = egui::FontId::new(12.0, theme::semibold());
            ui.painter().text(pos2(title.right() + 8.0, title.center().y), egui::Align2::LEFT_CENTER, notices.len(), font, color);
            ui.add_space(4.0);
        }
        if notices.is_empty() {
            let height = ui.available_height();
            ui.allocate_ui_with_layout(vec2(ui.available_width(), height), Layout::top_down(Align::Center), |ui| {
                ui.add_space((height / 2.0 - 34.0).max(0.0));
                let (glyph, color, text) = if has_report {
                    (icons::CHECK_CIRCLE, theme::GREEN, tr!("Aucune alerte"))
                } else {
                    (icons::INFO, theme::MUTED, tr!("En attente des premières mesures du jeu…"))
                };
                ui.label(theme::icon(glyph, 26.0, color));
                ui.label(RichText::new(text).color(theme::SOFT));
            });
            return;
        }
        egui::ScrollArea::vertical().id_salt("liste_alertes").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            for notice in notices {
                if alert_row(ui, notice, true) {
                    open = notice.subsystem;
                }
            }
        });
    });
    open
}

/// Une alerte : pictogramme, élément, message. Rend vrai si elle est cliquée.
pub fn alert_row(ui: &mut egui::Ui, notice: &Notice, with_name: bool) -> bool {
    let (glyph, color) = level_style(notice.level);
    let row = ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
        ui.horizontal_top(|ui| {
            ui.label(theme::icon(glyph, 16.0, color));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                if with_name {
                    let title = notice.subsystem.map_or(tr!("Pilote"), name);
                    ui.label(RichText::new(title).family(theme::semibold()).size(12.5).color(color));
                }
                ui.add(egui::Label::new(RichText::new(&notice.message).size(13.0).color(theme::TEXT)).wrap());
            });
        });
    });
    let response = row.response;
    if with_name && notice.subsystem.is_some() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

/// Carte d'un élément. Rend vrai si sa page est demandée.
fn card(ui: &mut egui::Ui, rect: Rect, sub: Subsystem, settings: &mut Settings, report: Option<&PilotReport>, alert: Option<Level>) -> bool {
    // La carte entière s'ouvre d'un clic ; ce qui est dessiné ensuite (interrupteur, boutons) passe devant.
    let response = ui.interact(rect, egui::Id::unique(("carte", sub.index())), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr!("Ouvrir la page {}", name(sub))));
    let line = match alert {
        Some(Level::Critical) => theme::tint(theme::RED, 0.55),
        Some(Level::Warning) => theme::tint(theme::AMBER, 0.40),
        _ if response.hovered() || response.has_focus() => theme::GOLD_DIM,
        _ => theme::LINE,
    };
    widgets::card_background(ui.painter(), rect, line);
    let rep = subsystem_report(report, sub);
    widgets::fixed(ui, ("carte", sub.index()), rect.shrink(CARD_MARGIN), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let inner = ui.max_rect();
        let switch_width = widgets::switch_width(ui);
        let switch = Rect::from_min_size(pos2(inner.right() - switch_width, inner.top()), vec2(switch_width, 26.0));
        widgets::fixed(ui, "interrupteur", switch, |ui| {
            if let Some(mode) = widgets::mode_switch(ui, settings.modes.get(sub)) {
                settings.modes.set(sub, mode);
            }
        });
        emblem(ui, Rect::from_min_size(inner.min + vec2(0.0, 1.0), vec2(38.0, 38.0)), sub, settings.modes.get(sub));
        let left = inner.left() + 48.0;
        let title = Rect::from_min_max(pos2(left, inner.top() + 1.0), pos2(switch.left() - 4.0, inner.top() + 22.0));
        widgets::fixed(ui, "titre", title, |ui| {
            widgets::one_line(ui, theme::title(name(sub), 15.5));
        });
        // Sous le titre : l'état, et à droite l'ordre utile du moment (démarrer, arrêter, réarmer).
        let state = Rect::from_min_max(pos2(left, inner.top() + 22.0), pos2(inner.right(), inner.top() + 44.0));
        let order = widgets::fixed(ui, "ordre", Rect::from_min_max(pos2(left, inner.top() + 31.0), pos2(inner.right(), inner.top() + 56.0)), |ui| {
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| quick_order(ui, sub, settings, report)).inner
        });
        let right = order.map_or(if state.width() > switch_width + 160.0 { switch.left() - 10.0 } else { state.right() }, |r| r.left() - 10.0);
        widgets::fixed(ui, "etat", Rect::from_min_max(state.min, pos2(right.max(left + 40.0), state.bottom())), |ui| {
            state_line(ui, settings.modes.get(sub), rep);
        });
        let body = Rect::from_min_max(pos2(inner.left(), inner.bottom() - METRIC_HEIGHT), inner.max);
        widgets::fixed(ui, "mesures", body, |ui| widgets::metrics(ui, &metrics(sub, settings, report)));
    });
    response.clicked()
}

pub fn subsystem_report(report: Option<&PilotReport>, sub: Subsystem) -> Option<&SubsystemReport> {
    report.and_then(|r| r.subsystems.iter().find(|s| s.subsystem == sub))
}

/// Pictogramme de l'élément dans un petit cadre, teinté par son mode.
pub fn emblem(ui: &egui::Ui, rect: Rect, sub: Subsystem, mode: Mode) {
    let (ink, line) = match mode {
        Mode::Auto => (theme::GOLD, theme::GOLD_DIM),
        Mode::Trial => (theme::GOLD, theme::LINE_STRONG),
        Mode::Manual => (theme::MUTED, theme::LINE),
    };
    ui.painter().rect(rect, 10.0, theme::BACKGROUND, Stroke::new(1.0, line), StrokeKind::Inside);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icons::of(sub), egui::FontId::new(rect.height() * 0.53, theme::icons()), ink);
}

/// État de l'automatisme en une ligne.
pub fn state_text(mode: Mode, rep: Option<&SubsystemReport>) -> (String, Color32) {
    match (mode, rep.map(|r| &r.state)) {
        (_, Some(LoopState::Forced(reason))) => (tr!("Forcé par les sécurités : {reason}"), theme::RED),
        (Mode::Trial | Mode::Auto, Some(LoopState::Held(reason))) => (tr!("Suspendu : {reason}"), theme::BLUE),
        (Mode::Manual, _) => (tr!("Tu gardes la main").to_string(), theme::MUTED),
        (Mode::Trial, Some(LoopState::Active)) => (tr!("Calcule sans rien envoyer").to_string(), theme::AMBER),
        (Mode::Trial, Some(LoopState::Waiting(reason))) => (tr!("Essai, en attente : {reason}"), theme::AMBER),
        (Mode::Auto, Some(LoopState::Active)) => (tr!("En régulation").to_string(), theme::GREEN),
        (Mode::Auto, Some(LoopState::Waiting(reason))) => (tr!("En attente : {reason}"), theme::SOFT),
        (Mode::Trial | Mode::Auto, _) => (tr!("Se met en route…").to_string(), theme::AMBER),
    }
}

fn state_line(ui: &mut egui::Ui, mode: Mode, rep: Option<&SubsystemReport>) {
    let (text, color) = state_text(mode, rep);
    widgets::one_line(ui, RichText::new(text).size(12.5).color(color));
}

/// Bouton de l'ordre utile du moment sur la carte du cœur (démarrer, arrêter, reprendre) et des
/// turbines (réarmer). Rend sa place, s'il y en a un.
pub fn quick_order(ui: &mut egui::Ui, sub: Subsystem, s: &mut Settings, report: Option<&PilotReport>) -> Option<Rect> {
    let key = report.map(|r| &r.key)?;
    let in_maintenance = report?.maintenance.job.as_ref().is_some_and(|j| j.stops_plant());
    match sub {
        // La page « Maintenance » conduit l'arrêt : le cœur ne redémarre pas d'ici.
        Subsystem::Rods if in_maintenance => None,
        Subsystem::Rods => {
            let (text, fill, ink, order, hint) = match key.core_program? {
                CoreProgram::Shutdown => (
                    tr!("Démarrer le réacteur"),
                    theme::AUTO_FILL,
                    theme::GREEN,
                    CoreOrder::Start,
                    tr!("Vérifie les pompes primaires (et la dose de bore si le bore est en AUTO), sort les barres par paliers \
                     jusqu'à ce que le cœur chauffe, puis monte en température à la vitesse de chauffe réglée."),
                ),
                CoreProgram::Run => (
                    tr!("Mettre à l'arrêt"),
                    theme::STOP_FILL,
                    theme::IVORY,
                    CoreOrder::Stop,
                    tr!("Les turbines baissent leur charge et tu les découples, puis toutes les barres s'enfoncent et le cœur \
                     refroidit, pompes et condenseur à fond. Ce n'est pas un SCRAM : en cas d'urgence, utilise le bouton du jeu."),
                ),
                CoreProgram::Cooldown => (
                    tr!("Démarrer le réacteur"),
                    theme::FIELD,
                    theme::IVORY,
                    CoreOrder::Start,
                    tr!("Annule le refroidissement : pompes et condenseur reviennent à leur vitesse normale et le démarrage \
                     commence, cœur encore chaud"),
                ),
                CoreProgram::Stop => (
                    tr!("Reprendre la production"),
                    theme::FIELD,
                    theme::IVORY,
                    CoreOrder::Start,
                    tr!("Annule la mise à l'arrêt : le pilote remonte à la température visée"),
                ),
            };
            let response = ui.add(widgets::tinted_button(text, fill, ink)).on_hover_text(hint);
            if response.clicked() {
                s.rods.order(order);
            }
            Some(response.rect)
        }
        Subsystem::Turbine if key.turbine_tripped => {
            let response = ui.add(widgets::tinted_button(tr!("Réarmer les turbines"), theme::STOP_FILL, theme::IVORY)).on_hover_text(
                tr!("Après une survitesse : vérifie les turbines dans le jeu, puis réarme. Le pilote relancera la montée en \
                 vitesse si les conditions sont bonnes."),
            );
            if response.clicked() {
                s.turbine.rearm();
            }
            Some(response.rect)
        }
        _ => None,
    }
}

/// Insertion des barres, et nombre de cellules dans le cœur quand le jeu le donne.
fn rods_note(k: &KeyValues) -> String {
    let inserted = number(k.rods_extraction.map(|e| 100.0 - e), 1);
    match cells_view::in_core(k) {
        0 => tr!("insertion {} %", inserted),
        cells => tr!("insertion {} % · cellules : {}", inserted, cells),
    }
}

/// Les trois mesures à voir d'un coup d'œil pour chaque élément.
pub fn metrics(sub: Subsystem, settings: &Settings, report: Option<&PilotReport>) -> [Metric; 3] {
    let empty = KeyValues::default();
    let k = report.map_or(&empty, |r| &r.key);
    let g = &k.gauges;
    match sub {
        Subsystem::Rods => {
            let margin = k.core_temp.map(|t| settings.safety.alarm_temp - t);
            [
                Metric::new(tr!("Variation"), k.temp_rate.map_or("—".into(), signed), "°C/s", tr!("de la température"))
                    .hint(tr!("Vitesse de variation de la température du cœur")),
                Metric::new(tr!("Avant l'alarme"), number(margin, 0), "°C", tr!("alarme à {:.0} °C", settings.safety.alarm_temp))
                    .bar(Bar { fill: margin.map(|m| m / settings.safety.alarm_temp.max(1.0)), ..Bar::default() })
                    .color(match margin {
                        Some(m) if m <= 0.0 => theme::RED,
                        Some(m) if m <= 15.0 => theme::AMBER,
                        _ => theme::GOLD,
                    }),
                Metric::new(tr!("Barres sorties"), number(k.rods_extraction, 1), "%", rods_note(k))
                    .bar(Bar::percent(k.rods_extraction)),
            ]
        }
        Subsystem::Turbine => std::array::from_fn(|i| {
            let l = &g.loops[i];
            let label = tr!("Turbine {}", i + 1);
            if !l.turbine_installed {
                return Metric::new(label, "—".into(), "MW", if report.is_some() { tr!("absente") } else { "" });
            }
            let note = if l.coupled {
                tr!("couplée · couple {} %", number(l.torque, 0))
            } else if l.rpm.is_some_and(|r| r >= 1.0) {
                tr!("découplée · {} tr/min", number(l.rpm, 0))
            } else {
                tr!("arrêtée").to_string()
            };
            Metric::new(label, number(l.grid_mw, 0), "MW", note)
                .bar(Bar::percent(l.torque))
                .color(if l.torque.is_some_and(|t| t > 100.5) { theme::AMBER } else { theme::GOLD })
                .hint(tr!("Puissance envoyée au réseau. Jauge : couple de la turbine, en % de son maximum."))
        }),
        Subsystem::SteamGen => std::array::from_fn(|i| {
            let (l, s) = (&g.loops[i], &settings.steam_gen);
            let label = tr!("GV {}", i + 1);
            if !l.installed {
                return Metric::new(label, "—".into(), "%", if report.is_some() { tr!("absent") } else { "" });
            }
            let outside = l.in_service && l.sg_level.is_some_and(|v| v < s.low_limit || v > s.high_limit);
            let note = tr!("{} bar · pompe {} %", number(l.sg_pressure, 0), number(l.pump_speed, 0));
            Metric::new(label, number(l.sg_level, 1), "%", note)
                .bar(Bar::percent(l.sg_level).band_percent(s.low_limit, s.high_limit))
                .color(if outside { theme::AMBER } else { theme::GOLD })
                .hint(tr!("Niveau d'eau. Plage claire : entre la limite basse et la limite haute réglées."))
        }),
        Subsystem::Condenser => {
            let s = &settings.condenser;
            let level_out = g.condenser_level.is_some_and(|v| v < s.level_low_alert || v > s.level_high_alert);
            [
                Metric::new(tr!("Température"), number(g.condenser_temp, 1), "°C", tr!("visée {:.0} °C · circ. {} %", s.temp_target, number(g.circulation, 0)))
                    .hint(tr!("Précision : température visée et vitesse de la pompe de circulation")),
                Metric::new(tr!("Niveau d'eau"), number(g.condenser_level, 1), "%", tr!("alerte sous {:.0} %", s.level_low_alert))
                    .bar(Bar::percent(g.condenser_level).band_percent(s.level_low_alert, s.level_high_alert))
                    .color(if level_out { theme::AMBER } else { theme::GOLD }),
                Metric::new(tr!("Rétention"), number(g.retention, 1), "%", tr!("tenue à {:.0} %", s.retention_target))
                    .bar(Bar::percent(g.retention).target_percent(s.retention_target))
                    .hint(tr!("Réservoir dont la pompe à vide tire son eau")),
            ]
        }
        Subsystem::Grid => {
            let grid = &k.grid;
            let load = match (grid.absorbed_mw, grid.available_mw) {
                (Some(a), Some(c)) if c > 0.0 => Some(a / c * 100.0),
                _ => None,
            };
            let alarm = |value: Option<f64>, limit: f64, warn: f64| match value {
                Some(v) if v > limit => theme::RED,
                Some(v) if v > warn => theme::AMBER,
                _ => theme::GOLD,
            };
            let share = match (grid.available_mw, grid.nominal_mw) {
                (Some(a), Some(n)) if n > 0.0 => Some(a / n),
                _ => None,
            };
            [
                Metric::new(tr!("Bancs branchés"), number(grid.available_mw, 0), "MW", tr!("{} sur {} · max {} MW", grid.banks_connected, grid.banks_built, number(grid.nominal_mw, 0)))
                    .bar(Bar { fill: share, ..Bar::default() })
                    .color(match (grid.available_mw, share) {
                        (Some(a), _) if a <= 0.5 => theme::RED,
                        (_, Some(s)) if s < 0.5 => theme::AMBER,
                        _ => theme::GOLD,
                    })
                    .hint(tr!("Ce que les bancs de résistances branchés peuvent absorber")),
                Metric::new(tr!("Absorbé"), number(grid.absorbed_mw, 0), "MW", tr!("{} % des bancs", number(load, 0)))
                    .bar(Bar::percent(load))
                    .color(alarm(load, settings.grid.load_alert_pct, 70.0))
                    .hint(tr!("Surplus parti dans les bancs. Vers 90-100 % de leur capacité, ils chauffent, s'usent et grillent leurs barres.")),
                Metric::new(tr!("Transformateurs"), number(grid.transformer_load_pct, 0), "%", tr!("≈ {} / {} MW", number(grid.to_grid_mw, 0), number(grid.transformer_capacity_mw, 0)))
                    .bar(Bar::percent(grid.transformer_load_pct))
                    .color(alarm(grid.transformer_load_pct, settings.grid.transformer_alert_pct, 80.0))
                    .hint(tr!("Charge estimée d'après la capacité des transformateurs lue dans le jeu : ce qu'ils peuvent porter, pas ce que les turbines peuvent produire")),
            ]
        }
        Subsystem::Boron => {
            let b = &settings.boron;
            let inserted = settings.commands.rods_100_is_inserted;
            let shown = |e: f64| if inserted { 100.0 - e } else { e };
            let (x, y) = (shown(b.band_low), shown(b.band_high));
            [
                Metric::new(tr!("Bore"), number(k.boron_ppm, 0), "ppm", tr!("max {:.0} ppm", b.max_ppm))
                    .bar(Bar { fill: k.boron_ppm.filter(|_| b.max_ppm > 0.0).map(|p| p / b.max_ppm), ..Bar::default() }),
                Metric::new(tr!("Xénon"), number(k.xenon, 1), "%", k.xenon_forecast.map_or(tr!("pas de prévision").to_string(), |f| tr!("prévu {f:.0} %")))
                    .bar(Bar { target: k.xenon_forecast.map(|f| f / 100.0), ..Bar::percent(k.xenon) })
                    .hint(tr!("Repère champagne : niveau vers lequel le xénon va, à la chaleur et au bore du moment")),
                Metric::new(if inserted { tr!("Barres, insertion") } else { tr!("Barres, sortie") }, number(k.rods_extraction.map(shown), 1), "%", tr!("idéal {:.0} à {:.0} %", x.min(y), x.max(y)))
                    .bar(Bar::percent(k.rods_extraction.map(shown)).band_percent(x.min(y), x.max(y)))
                    .color(rods_color(k, settings))
                    .hint(tr!("Plage claire : là où le bore cherche à garder les barres en puissance")),
            ]
        }
        Subsystem::Primary => std::array::from_fn(|i| {
            let p = &g.primary[i];
            let label = tr!("Pompe {}", i + 1);
            if !p.installed {
                return Metric::new(label, "—".into(), "%", if report.is_some() { tr!("absente") } else { "" });
            }
            // À 0 %, le jeu ne dit pas si elle est allumée.
            let state = if p.running { tr!("en marche") } else if p.parked { tr!("à 0 %") } else { tr!("arrêtée") };
            Metric::new(label, number(p.speed, 0), "%", state)
                .bar(Bar::percent(p.speed).target_percent(k.pump_speeds[i].unwrap_or(settings.primary.speed)))
                .hint(tr!("Vitesse de la pompe. Repère champagne : vitesse visée."))
        }),
        Subsystem::Pressurizer => {
            let gap = match (k.pressurizer_pressure, k.pressurizer_operative) {
                (Some(p), Some(s)) => Some(p - s),
                _ => None,
            };
            let s = &settings.pressurizer;
            let color = match gap {
                Some(d) if d > s.high_alert || d < -s.low_alert => theme::RED,
                Some(d) if d.abs() > 5.0 => theme::AMBER,
                _ => theme::GOLD,
            };
            [
                Metric::new(tr!("Pression"), number(k.pressurizer_pressure, 1), "bar", tr!("service {} bar", number(k.pressurizer_operative, 0))),
                Metric::new(tr!("Écart au service"), gap.map_or("—".into(), |d| format!("{}{}", if d >= 0.05 { "+" } else { "" }, number(Some(d), 1))), "bar", tr!("alerte à −{:.0} / +{:.0}", s.low_alert, s.high_alert)).color(color),
                Metric::new(tr!("Niveau"), number(g.pressurizer_level, 1), "%", "").bar(Bar::percent(g.pressurizer_level)),
            ]
        }
        Subsystem::Safety => {
            let s = &settings.safety;
            let margin = k.core_temp.map(|t| s.scram_temp - t);
            [
                Metric::new(tr!("Avant le SCRAM"), number(margin, 0), "°C", if s.auto_scram { tr!("automatique à {:.0} °C", s.scram_temp) } else { tr!("seuil à {:.0} °C", s.scram_temp) })
                    .bar(Bar { fill: margin.map(|m| m / s.scram_temp.max(1.0)), ..Bar::default() })
                    .color(match margin {
                        Some(m) if m <= 0.0 => theme::RED,
                        Some(m) if m <= s.scram_temp - s.alarm_temp => theme::AMBER,
                        _ => theme::GOLD,
                    }),
                Metric::new(tr!("Pression du cœur"), number(g.core_pressure, 0), "bar", tr!("alerte à {:.0} bar", s.core_pressure_alert))
                    .bar(Bar { fill: g.core_pressure.map(|p| p / s.core_pressure_alert.max(1.0)), ..Bar::default() })
                    .color(if g.core_pressure.is_some_and(|p| p > s.core_pressure_alert) { theme::RED } else { theme::GOLD }),
                Metric::new(tr!("Intégrité du cœur"), number(g.core_integrity, 0), "%", "")
                    .bar(Bar::percent(g.core_integrity))
                    .color(if g.core_integrity.is_some_and(|i| i < 99.5) { theme::AMBER } else { theme::GOLD }),
            ]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{StillLit, Upkeep};
    use crate::lang::text;

    fn all_frames(f: &Frames) -> Vec<Rect> {
        f.hero.iter().copied().chain([f.alerts]).chain(f.cards.iter().copied()).collect()
    }

    #[test]
    fn cadres_sans_chevauchement_ni_debordement() {
        for width in (520..2600).step_by(7).map(|w| w as f32) {
            for height in [300.0, 700.0, 940.0, 1400.0] {
                let origin = pos2(260.0, 88.0);
                let f = frames(origin, width, height);
                let rects = all_frames(&f);
                assert_eq!(f.cards.len(), SUBSYSTEMS);
                for (i, a) in rects.iter().enumerate() {
                    assert!(a.left() >= origin.x && a.right() <= origin.x + width + 0.5, "{width} : {a:?}");
                    assert!(a.bottom() <= f.bottom + 0.5 && a.width() > 200.0, "{width} : {a:?}");
                    for b in &rects[i + 1..] {
                        assert!(!a.shrink(0.5).intersects(*b), "{width} × {height} : {a:?} et {b:?}");
                    }
                }
                assert!(f.production.right() <= f.instruments.left() || f.hero.len() == 2);
            }
        }
    }

    #[test]
    fn tout_tient_sans_defiler_sur_un_ecran_large() {
        // Fenêtre de 1920 × 1000 : menu 240, en-tête 68, marges 20.
        let height = 1000.0 - 68.0 - 40.0;
        let f = frames(pos2(0.0, 0.0), 1920.0 - 280.0, height);
        assert!(f.bottom <= height, "{} px pour {height}", f.bottom);
        assert_eq!(f.cards.iter().filter(|c| c.top() == f.cards[0].top()).count(), 3);
    }

    #[test]
    fn surplus_absorbe_par_les_bancs_sans_alarme() {
        assert_eq!(gap(31.0, 25.0, Some(5.8)), ("surplus 6 MW, aux bancs".to_string(), theme::SOFT));
        // Personne ne l'absorbe, ou il manque de la puissance : le barème s'applique.
        assert_eq!(gap(31.0, 25.0, None).1, theme::RED);
        assert_eq!(gap(400.0, 300.0, Some(20.0)).1, theme::RED);
        assert_eq!(gap(280.0, 300.0, Some(0.0)), ("écart -20 MW (-6.7 %)".to_string(), theme::AMBER));
        assert_eq!(gap(300.2, 300.0, Some(0.2)), ("à la demande".to_string(), theme::GREEN));
    }

    #[test]
    fn demande_totale_montre_le_maximum_pas_l_ecart_a_la_demande() {
        // Partie de l'auteur du 28/12 : 148 MW pour 37 MW de demande habituelle, « écart +299 % » en rouge.
        let mut event = TotalDemandGauge { max_mw: Some(150.3), turbines_mw: 400.0, transformers_mw: Some(150.3) };
        assert_eq!(total_demand(148.0, Some(event)), ("max 150 MW (transformateurs)".to_string(), theme::GREEN));
        assert_eq!(total_demand(90.0, Some(event)).1, theme::GOLD);
        event.transformers_mw = Some(1050.0);
        event.max_mw = Some(400.0);
        assert_eq!(total_demand(395.0, Some(event)), ("max 400 MW (turbines)".to_string(), theme::GREEN));
        event.max_mw = None;
        assert_eq!(total_demand(38.0, Some(event)).0, "le pilote ne pousse pas la production");
        // Partie rechargée en plein événement : pas d'écart rouge pendant la vérification.
        let check = TotalDemandCheck { elapsed_s: 36.2, total_s: 45.0 };
        assert_eq!(total_demand_check(Some(check)), "Demande MAX ? vérification 36 s sur 45 s");
    }

    #[test]
    fn pressuriseur_et_securites_en_dernier() {
        assert_eq!(&ORDER[SUBSYSTEMS - 2..], &[Subsystem::Pressurizer, Subsystem::Safety]);
        for sub in Subsystem::ALL {
            assert_eq!(ORDER.iter().filter(|s| **s == sub).count(), 1, "{sub:?}");
        }
    }

    #[test]
    fn un_arret_montre_ce_qu_il_attend_et_pas_la_demande() {
        crate::lang::set(crate::lang::Lang::French);
        // Partie du 28/12 : « Puissance, stable » et « écart -34 MW » en rouge pendant que l'arrêt attendait.
        let mut k = KeyValues { demand_mw: Some(50.8), power_mw: Some(17.0), core_program: Some(CoreProgram::Run), ..KeyValues::default() };
        k.phase.phase = Phase::Power;
        assert_eq!((phase_line(&k).0.as_str(), stop_status(&k)), ("Puissance", None));
        k.core_program = Some(CoreProgram::Stop);
        k.core_waits_for_breaker = true;
        assert_eq!(phase_line(&k).1, "les turbines baissent leur charge avant le découplage");
        k.breakers_to_open = [false, false, true];
        let (phase, detail, _, color) = phase_line(&k);
        assert_eq!((phase.as_str(), detail.as_str(), color), ("Mise à l'arrêt", "à toi : ouvre le disjoncteur, turbine 3", theme::AMBER));
        k.breakers_to_open = [true, false, true];
        assert_eq!(phase_line(&k).1, "à toi : ouvre le disjoncteur, turbine 1, 3");
        k.breakers_to_open = [false; 3];
        k.core_waits_for_breaker = false;
        assert_eq!(phase_line(&k).1, "les barres s'enfoncent");
        k.core_program = Some(CoreProgram::Cooldown);
        k.phase.phase = Phase::Shutdown;
        assert_eq!((phase_line(&k).0.as_str(), stop_status(&k).map(|s| s.0)), ("Arrêt", Some("refroidissement du cœur en cours")));
        // Barres usées : le bore finit l'arrêt, ou c'est au joueur d'agir.
        k.boron_ppm = Some(1530.4);
        let mut lit = StillLit { factor: 0.55, goal: 0.28, ppm_goal: Some(2490.0), care: Care::Dosing };
        k.still_lit = Some(lit);
        assert_eq!(phase_line(&k).1, "cœur encore allumé barres à fond, bore 1530 → 2490 ppm");
        lit.care = Care::Player;
        k.still_lit = Some(lit);
        assert_eq!((phase_line(&k).1.as_str(), phase_line(&k).3), ("à toi : cœur encore allumé barres à fond", theme::AMBER));
        k.still_lit = None;
        // Cœur sur OFF : la phase mesurée fait foi.
        k.core_program = None;
        assert_eq!((k.shown_demand(), stop_status(&k).map(|s| s.0)), (None, Some("à l'arrêt")));
        k.phase.phase = Phase::Power;
        assert_eq!((k.shown_demand(), stop_status(&k)), (Some(50.8), None));
    }

    #[test]
    fn la_maintenance_ne_s_affiche_pas_comme_un_demarrage() {
        crate::lang::set(crate::lang::Lang::French);
        let mut k = KeyValues { demand_mw: Some(107.0), power_mw: Some(0.0), rods_extraction: Some(100.0), ..KeyValues::default() };
        k.phase.phase = Phase::Shutdown;
        let upkeep = Upkeep { detail: text!("prêt, tu peux réparer et remplacer"), ..Upkeep::default() };
        k.phase.upkeep = Some(upkeep.clone());
        assert_eq!(phase_line(&k), ("Maintenance".into(), "prêt, tu peux réparer et remplacer".into(), theme::BLUE, theme::SOFT));
        assert_eq!((k.shown_demand(), stop_status(&k)), (None, Some(("en maintenance", theme::BLUE))));
        k.phase.upkeep = Some(Upkeep { restoring: true, asks: true, ..upkeep });
        assert_eq!((phase_line(&k).0.as_str(), phase_line(&k).3), ("Remise en service", theme::AMBER));
    }

    #[test]
    fn valeurs_absentes_ou_folles_affichees_sans_planter() {
        let mut settings = Settings::default();
        let normal = crate::ui::sample_report(&settings);
        let mut empty = normal.clone();
        empty.key = KeyValues::default();
        let mut wild = normal.clone();
        for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1e300, 1e300] {
            let k = &mut wild.key;
            for v in [
                &mut k.core_temp, &mut k.temp_rate, &mut k.power_mw, &mut k.demand_mw, &mut k.vacuum,
                &mut k.rods_extraction, &mut k.rods_game, &mut k.pressurizer_pressure, &mut k.pressurizer_operative,
            ] {
                *v = Some(x);
            }
            settings.safety.scram_temp = x;
            settings.safety.alarm_temp = -x;
            let mut trend = Trend::default();
            let notices = vec![Notice { level: Level::Critical, subsystem: None, message: "x".repeat(400) }; 30];
            for report in [None, Some(&normal), Some(&empty), Some(&wild)] {
                if let Some(r) = report {
                    trend.push(r);
                }
                for width in [560.0, 1000.0, 1900.0] {
                    let ctx = egui::Context::default();
                    theme::apply(&ctx);
                    let input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 900.0))),
                        ..Default::default()
                    };
                    for _ in 0..2 {
                        ctx.run_ui(input.clone(), |ui| {
                            show(ui, &mut settings, report, &notices, &trend);
                        })
                        .drop_without_applying_deltas();
                    }
                }
            }
        }
    }
}
