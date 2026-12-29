//! Fenêtre principale : menu à gauche, barre du haut (phase, modes, « Tout sur OFF »), et la page
//! choisie : vue d'ensemble, un élément de la centrale, maintenance, commandes, variables ou réglages.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Rect, RichText, Sense, pos2, vec2};

use super::overview::{self, Notice};
use super::trend::Trend;
use super::{close_view, element_view, icons, maintenance_view, pilot_view, theme, update_view, widgets};
use crate::config::{Config, normalize_url};
use crate::control::{Handover, Level, Mode, Modes, PilotReport, Settings, Subsystem};
use crate::lang::{self, Lang, tr};
use crate::telemetry::client::ClientError;
use crate::telemetry::export::{self, ExportReport};
use crate::telemetry::poller::{PollEvent, SHUTDOWN_GRACE};
use crate::telemetry::{GameClient, LinkStatus, Poller, PollerCommand, TelemetryState, Value, group_of};
use crate::update::relaunch::starting_settings;
use crate::update::{self, Relaunch, Rescue, Resume, UpdateState, Updater, WindowPlace};

/// Durée pendant laquelle une valeur qui vient de changer reste surlignée.
const CHANGE_HIGHLIGHT: Duration = Duration::from_millis(1500);
/// Fenêtre du filtre « Seulement les valeurs qui bougent ».
const MOVING_WINDOW: Duration = Duration::from_secs(10);
/// Délai des requêtes de l'export (la liste complète peut être longue à produire).
const EXPORT_TIMEOUT: Duration = Duration::from_secs(5);
/// Au-delà, une valeur texte est tronquée à l'écran (le texte complet s'affiche au survol).
const MAX_VALUE_CHARS: usize = 120;
/// Largeur minimale de la colonne des valeurs, identique dans tous les groupes.
const VALUE_COLUMN_WIDTH: f32 = 180.0;

/// Délai sans modification avant d'enregistrer les réglages sur le disque.
const SAVE_DELAY: Duration = Duration::from_secs(1);
/// Nouvelle version prête pendant une alerte critique : elle attend la fin de l'alerte, au plus ce temps.
const RESTART_PATIENCE: Duration = Duration::from_secs(60);
/// À une mise à jour, temps laissé à l'ancien pilote pour envoyer ses dernières commandes : deux
/// pilotes ne commandent jamais la centrale en même temps.
const RELAUNCH_GRACE: Duration = Duration::from_secs(6);
/// La fenêtre demande confirmation avant de se fermer ; refermée une deuxième fois après ce délai, elle
/// se ferme sans attendre la réponse (avant, c'est la même touche encore enfoncée).
const CLOSE_AGAIN: Duration = Duration::from_secs(1);

type ExportResult = Result<ExportReport, String>;

/// Largeur du menu, déplié ou réduit à ses pictogrammes (px).
const MENU_WIDTH: f32 = 240.0;
const MENU_NARROW_WIDTH: f32 = 64.0;
/// Fenêtre plus étroite : le menu se réduit à ses pictogrammes.
const MENU_FULL_FROM: f32 = 1120.0;

/// Pastille d'une entrée du menu.
enum Mark {
    None,
    /// Mode d'un élément de la centrale.
    Mode(Mode),
    /// État des composants : sa couleur, et ce qu'elle veut dire.
    State(egui::Color32, String),
}
/// Hauteur de la barre du haut (px).
const TOP_BAR_HEIGHT: f32 = 68.0;
/// Marge autour des pages (px).
const PAGE_MARGIN: i8 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    Element(Subsystem),
    Maintenance,
    Commands,
    Variables,
    Tools,
}

pub struct PilotApp {
    config: Config,
    poller: Poller,
    telemetry: TelemetryState,
    page: Page,
    /// Réglages affichés et modifiés par l'interface.
    settings: Settings,
    /// Les mêmes, partagés avec le thread de régulation.
    shared_settings: Arc<Mutex<Settings>>,
    /// Dernière modification pas encore enregistrée sur le disque.
    unsaved_since: Option<Instant>,
    settings_message: Option<(bool, String)>,
    report: Option<PilotReport>,
    /// Production et demande des dernières minutes.
    trend: Trend,
    /// Un champ de texte a le clavier : Échap en sort, sans couper le pilote.
    typing: bool,
    filter: String,
    only_moving: bool,
    url_input: String,
    paused: bool,
    expand_all: Option<bool>,
    export_tx: Sender<ExportResult>,
    export_rx: Receiver<ExportResult>,
    export_running: bool,
    export_message: Option<(bool, String)>,
    updater: Updater,
    /// Résultat de la mise à jour qui vient de relancer le pilote (réussie ou non, texte).
    update_notice: Option<(bool, String)>,
    /// Depuis quand la nouvelle version est prête.
    ready_since: Option<Instant>,
    /// Nouveau programme et programme actuel, une fois le redémarrage décidé.
    restarting: Option<(PathBuf, PathBuf)>,
    /// Dernière place connue de la fenêtre (hors réduction dans la barre des tâches).
    window: Option<WindowPlace>,
    /// Place à finir de reprendre au premier affichage.
    window_to_restore: Option<WindowPlace>,
    relaunch: Arc<Mutex<Option<Relaunch>>>,
    /// Relance le pilote si la fenêtre plante.
    rescue: Arc<Rescue>,
    /// Fermeture demandée, en attente de confirmation : depuis quand, et d'où elle vient.
    closing: Option<(Instant, String)>,
    /// Fermeture acceptée : ce qui l'a causée, pour le journal.
    close_reason: Option<String>,
}

impl PilotApp {
    /// `relaunch` est rempli à la fermeture si elle sert à une mise à jour.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: Config,
        relaunch: Arc<Mutex<Option<Relaunch>>>,
        rescue: Arc<Rescue>,
    ) -> Result<Self, ClientError> {
        // Réglages venus d'un autre PC, dans une langue que celui-ci ne sait pas écrire : en anglais.
        if !theme::can_write(lang::current()) {
            lang::set(Lang::default());
        }
        theme::apply(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        // Consignes et réglages enregistrés ; les modes repartent toujours en MANUEL, sauf juste après
        // une mise à jour, où le nouveau pilote prend la suite de l'ancien.
        let (settings, load_warning) = starting_settings(&config);
        let resume = config.resume.clone();
        let updater = {
            let ctx = ctx.clone();
            Updater::spawn(config.data_dir.clone(), move || ctx.request_repaint())
        };
        let settings_modes = settings.modes;
        let shared_settings = Arc::new(Mutex::new(settings.clone()));
        let poller = Poller::spawn(&config, Arc::clone(&shared_settings), move || ctx.request_repaint())?;
        rescue.arm(poller.stopper(), settings_modes);
        let (export_tx, export_rx) = mpsc::channel();
        Ok(Self {
            url_input: config.base_url.clone(),
            config,
            poller,
            telemetry: TelemetryState::default(),
            page: Page::Overview,
            trend: Trend::default(),
            typing: false,
            settings,
            shared_settings,
            unsaved_since: None,
            settings_message: load_warning.map(|w| (false, w)),
            report: None,
            filter: String::new(),
            only_moving: false,
            paused: false,
            expand_all: None,
            export_tx,
            export_rx,
            export_running: false,
            export_message: None,
            updater,
            update_notice: resume.as_ref().map(|r| (!r.rolled_back && r.crashes.is_empty(), resume_text(r, &settings_modes))),
            ready_since: None,
            restarting: None,
            window: None,
            window_to_restore: resume.and_then(|r| r.window),
            relaunch,
            rescue,
            closing: None,
            close_reason: None,
        })
    }

    /// Raison d'attendre avant de redémarrer : le pilote est en train de gérer une situation critique.
    fn restart_blocker(&self) -> Option<&str> {
        let report = self.report.as_ref().filter(|r| r.link_ok && self.settings.modes.any_auto())?;
        report.alerts.iter().find(|a| a.level == Level::Critical).map(|a| a.message.shown())
    }

    /// Ferme la fenêtre pour laisser la place au nouveau programme (voir [`Self::on_exit`]).
    fn restart(&mut self, ctx: &egui::Context) {
        if let UpdateState::Ready { exe, previous } = self.updater.state()
            && self.restarting.is_none()
        {
            self.restarting = Some((exe, previous));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Vrai si le pilote conduit la centrale en ce moment : le fermer la laisse sans régulation.
    fn is_driving(&self) -> bool {
        self.link_ok() && !self.paused && self.settings.modes.any_auto()
    }

    /// Croix, Alt+F4, barre des tâches ou autre programme : demande confirmation si le pilote conduit.
    fn on_close_request(&mut self, ctx: &egui::Context) {
        if self.restarting.is_some() || self.close_reason.is_some() {
            return;
        }
        let again = self.closing.as_ref().is_some_and(|(since, _)| since.elapsed() >= CLOSE_AGAIN);
        let from = self.closing.as_ref().map_or_else(|| close_view::origin(ctx), |(_, from)| from.clone());
        if again || !self.is_driving() {
            self.close_reason = Some(from);
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        if self.closing.is_none() {
            self.closing = Some((Instant::now(), from));
            // Demandée depuis la barre des tâches : la question doit se voir.
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    /// Question posée par-dessus la page quand on ferme un pilote qui conduit.
    fn close_question(&mut self, ctx: &egui::Context) {
        let Some((_, from)) = &self.closing else { return };
        match close_view::ask(ctx, &self.settings.modes) {
            Some(close_view::Answer::Close) => {
                self.close_reason = Some(format!("{from}, confirmée"));
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(close_view::Answer::Stay) => self.closing = None,
            None => {}
        }
    }

    /// Suit la place de la fenêtre et, juste après une mise à jour, la remet où elle était.
    fn follow_window(&mut self, ctx: &egui::Context) {
        let scale = ctx.pixels_per_point();
        if let Some(place) = self.window_to_restore.take() {
            // Écrans d'échelles différentes : la place demandée à la création est comptée à l'échelle
            // de l'écran principal, on la redonne à celle de l'écran où la fenêtre est arrivée.
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(place.x / scale, place.y / scale)));
            if place.maximized {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
            return;
        }
        let info = ctx.input(|i| i.viewport().clone());
        if let (Some(outer), Some(inner)) = (info.outer_rect, info.inner_rect)
            && info.minimized != Some(true)
            && inner.width() > 0.0
        {
            self.window = Some(WindowPlace {
                x: outer.min.x * scale,
                y: outer.min.y * scale,
                width: inner.width() * scale,
                height: inner.height() * scale,
                scale,
                maximized: info.maximized == Some(true),
            });
        }
    }

    fn apply_url(&mut self) {
        let url = normalize_url(&self.url_input);
        self.url_input = url.clone();
        self.config.base_url = url.clone();
        self.telemetry = TelemetryState::default();
        self.report = None;
        self.trend.clear();
        self.poller.send(PollerCommand::SetBaseUrl(url));
    }

    /// Transmet les réglages modifiés au thread de régulation et programme leur enregistrement.
    fn publish_settings(&mut self) {
        self.settings.sanitize();
        if let Ok(mut shared) = self.shared_settings.lock() {
            *shared = self.settings.clone();
        }
        self.unsaved_since = Some(Instant::now());
    }

    fn save_settings_if_due(&mut self) {
        if self.unsaved_since.is_some_and(|t| t.elapsed() >= SAVE_DELAY) {
            self.unsaved_since = None;
            self.settings_message = match self.settings.save(&self.config.data_dir) {
                Ok(()) => None,
                Err(error) => Some((false, tr!("Réglages non enregistrés : {error}"))),
            };
        }
    }

    /// Lance l'enregistrement de la liste des variables dans un thread, pour ne pas figer la fenêtre.
    fn start_export(&mut self, ctx: &egui::Context) {
        self.export_running = true;
        self.export_message = None;
        let tx = self.export_tx.clone();
        let url = self.config.base_url.clone();
        let dir = self.config.data_dir.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = GameClient::new(&url, EXPORT_TIMEOUT)
                .map_err(|e| e.to_string())
                .and_then(|client| export::export_all(&client, &dir));
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    /// Vrai si les valeurs affichées sont fraîches : le pilote reçoit le jeu.
    fn link_ok(&self) -> bool {
        self.report.as_ref().is_some_and(|r| r.link_ok)
            && matches!(self.telemetry.status(), LinkStatus::Connected | LinkStatus::Unstable)
    }

    /// Alertes du pilote, plus ce que la fenêtre a à dire (liaison, réglages, journal, erreurs du
    /// jeu) ; les plus graves d'abord.
    fn notices(&self) -> Vec<Notice> {
        let mut notices = Notice::from_report(self.report.as_ref());
        let mut say = |level: Level, message: String| notices.push(Notice { level, subsystem: None, message });
        let error = self.telemetry.last_error.as_deref();
        match self.telemetry.status() {
            LinkStatus::NeverReached => say(
                Level::Warning,
                tr!(
                    "Aucune donnée reçue du jeu sur {}. Lance Nucleares, charge ta partie, puis démarre le serveur web sur la \
                     tablette (onglet Status, port 8785 par défaut). Le pilote réessaie tout seul chaque seconde.",
                    self.config.base_url
                ),
            ),
            LinkStatus::Lost if self.settings.modes.any_auto() => {
                say(Level::Critical, tr!("Liaison avec le jeu perdue : le pilote attend, rien n'est envoyé.").into());
            }
            LinkStatus::Lost => say(Level::Warning, tr!("Liaison avec le jeu perdue : les valeurs affichées sont figées.").into()),
            _ if self.report.is_some() && !self.link_ok() && self.settings.modes.any_auto() && !self.paused => {
                say(Level::Critical, tr!("Liaison avec le jeu perdue : le pilote attend, rien n'est envoyé.").into());
            }
            _ => {}
        }
        if let Some(error) = error {
            say(Level::Info, tr!("Dernière erreur : {error}"));
        }
        if self.paused {
            say(Level::Info, tr!("Pilote en pause : il ne lit plus le jeu et n'envoie rien.").into());
        }
        if let Some((false, message)) = &self.settings_message {
            say(Level::Warning, message.clone());
        }
        if let Some(error) = self.poller.journal_status().error {
            say(Level::Warning, tr!("Journal complet : {error}"));
        }
        let game_errors = self.telemetry.game_errors.len();
        if game_errors > 0 {
            say(Level::Info, tr!("Le jeu signale une erreur sur {game_errors} variable(s) : détail sur la page Réglages."));
        }
        notices.sort_by(|a, b| b.level.cmp(&a.level));
        notices
    }

    fn menu(&mut self, ui: &mut egui::Ui, notices: &[Notice]) {
        let full = ui.available_width() >= MENU_FULL_FROM;
        let width = if full { MENU_WIDTH } else { MENU_NARROW_WIDTH };
        egui::Panel::left("menu")
            .exact_size(width)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(theme::RAIL))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                ui.painter().vline(rect.right() - 0.5, rect.y_range(), egui::Stroke::new(1.0, theme::LINE));
                let link_height = 62.0;
                let brand = Rect::from_min_size(rect.min, vec2(rect.width(), TOP_BAR_HEIGHT));
                brand_mark(ui, brand, full);
                let link = Rect::from_min_max(pos2(rect.left(), rect.bottom() - link_height), rect.max);
                let entries = Rect::from_min_max(pos2(rect.left(), brand.bottom()), pos2(rect.right(), link.top()));
                widgets::fixed(ui, "entrees", entries, |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        self.entry(ui, full, Page::Overview, icons::SQUARES_FOUR, tr!("Vue d'ensemble"), Mark::None, None);
                        menu_section(ui, full, tr!("Centrale"));
                        for sub in overview::ORDER {
                            let mode = self.settings.modes.get(sub);
                            let alert = overview::worst(notices, sub);
                            self.entry(ui, full, Page::Element(sub), icons::of(sub), overview::name(sub), Mark::Mode(mode), alert);
                        }
                        let waiting = maintenance_view::menu_alert(self.report.as_ref());
                        let state = maintenance_view::menu_state(self.report.as_ref()).map_or(Mark::None, |(color, hint)| Mark::State(color, hint));
                        self.entry(ui, full, Page::Maintenance, icons::WRENCH, tr!("Maintenance"), state, waiting);
                        menu_section(ui, full, tr!("Pilote"));
                        self.entry(ui, full, Page::Commands, icons::LIST_DASHES, tr!("Commandes"), Mark::None, None);
                        self.entry(ui, full, Page::Variables, icons::TABLE, tr!("Variables"), Mark::None, None);
                        self.entry(ui, full, Page::Tools, icons::GEAR_SIX, tr!("Réglages"), Mark::None, None);
                    });
                });
                widgets::fixed(ui, "liaison", link.shrink2(vec2(if full { 20.0 } else { 0.0 }, 10.0)), |ui| self.link_status(ui, full));
            });
    }

    /// Une entrée du menu : pictogramme, nom, et à droite sa pastille et son alerte.
    #[allow(clippy::too_many_arguments)]
    fn entry(&mut self, ui: &mut egui::Ui, full: bool, page: Page, glyph: &str, name: &str, mark: Mark, alert: Option<Level>) {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
        let on = self.page == page;
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
        let pill = rect.shrink2(vec2(10.0, 0.0));
        if on {
            ui.painter().rect_filled(pill, theme::BUTTON_RADIUS, theme::GOLD_FILL);
            ui.painter().rect_filled(Rect::from_center_size(pos2(rect.left() + 1.5, rect.center().y), vec2(3.0, 20.0)), 1.5, theme::GOLD);
        } else if response.hovered() {
            ui.painter().rect_filled(pill, theme::BUTTON_RADIUS, theme::CARD);
        }
        if response.has_focus() {
            ui.painter().rect_stroke(pill, theme::BUTTON_RADIUS, egui::Stroke::new(1.0, theme::GOLD), egui::StrokeKind::Inside);
        }
        let ink = if on { theme::GOLD } else if response.hovered() { theme::IVORY } else { theme::SOFT };
        let icon_x = if full { pill.left() + 20.0 } else { rect.center().x };
        let icon_at = pos2(icon_x, rect.center().y);
        if glyph == icons::WRENCH {
            widgets::wrench(ui.painter(), icon_at, 19.0, ink);
        } else {
            ui.painter().text(icon_at, egui::Align2::CENTER_CENTER, glyph, egui::FontId::new(19.0, theme::icons()), ink);
        }
        if full {
            let text = if on { theme::IVORY } else { ink };
            ui.painter().text(pos2(pill.left() + 40.0, rect.center().y), egui::Align2::LEFT_CENTER, name, egui::FontId::new(13.5, theme::medium()), text);
        }
        // Mode : point plein en AUTO, cercle en ESSAI, rien sur OFF. Une alerte prend sa place à gauche.
        let dot = if full { pos2(pill.right() - 14.0, rect.center().y) } else { pos2(rect.center().x + 15.0, rect.center().y + 9.0) };
        match mark {
            Mark::Mode(Mode::Auto) => drop(ui.painter().circle_filled(dot, 3.5, theme::GREEN)),
            Mark::Mode(Mode::Trial) => drop(ui.painter().circle_stroke(dot, 3.0, egui::Stroke::new(1.5, theme::AMBER))),
            Mark::State(color, _) => drop(ui.painter().circle_filled(dot, 3.5, color)),
            Mark::Mode(Mode::Manual) | Mark::None => {}
        }
        if let Some(level) = alert.filter(|l| *l > Level::Info) {
            let (glyph, color) = overview::level_style(level);
            let at = if full { pos2(dot.x - 18.0, dot.y) } else { pos2(dot.x, rect.center().y - 9.0) };
            ui.painter().text(at, egui::Align2::CENTER_CENTER, glyph, egui::FontId::new(if full { 15.0 } else { 12.0 }, theme::icons()), color);
        }
        let plain = matches!(mark, Mark::None);
        let hint = match mark {
            Mark::Mode(mode) => format!("{name} · {}", widgets::mode_name(mode)),
            Mark::State(_, hint) => format!("{name}\n{hint}"),
            Mark::None => name.to_string(),
        };
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        let response = if full && plain { response } else { response.on_hover_text(hint) };
        if response.clicked() {
            self.page = page;
        }
    }

    /// État de la liaison, en bas du menu.
    fn link_status(&self, ui: &mut egui::Ui, full: bool) {
        let (color, text) = status_badge(self.telemetry.status(), self.paused);
        let stats = self.telemetry.stats.unwrap_or_default();
        let detail = if stats.reads_per_s > 0.0 {
            tr!("{} lectures/s · {:.0} ms", one_decimal(stats.reads_per_s as f32), stats.latency_ms)
        } else {
            "—".to_string()
        };
        let response = ui
            .scope(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 3.0);
                if full {
                    ui.horizontal(|ui| {
                        theme::status_dot(ui, color);
                        ui.label(RichText::new(text).family(theme::medium()).size(13.0).color(theme::TEXT));
                    });
                    widgets::one_line(ui, RichText::new(&detail).size(11.5).color(theme::MUTED));
                } else {
                    ui.vertical_centered(|ui| {
                        ui.add_space(12.0);
                        theme::status_dot(ui, color);
                    });
                }
            })
            .response;
        let up_to_date = match (update::RELEASE, self.updater.state()) {
            (None, UpdateState::UpToDate) => tr!("\nProgramme à jour avec le code du dossier.").to_string(),
            (None, _) => String::new(),
            (Some(version), UpdateState::UpToDate) => tr!("\nVersion {version}, la dernière publiée sur GitHub."),
            (Some(version), _) => tr!("\nVersion {version}."),
        };
        let error = self.telemetry.last_error.as_deref().map_or(String::new(), |e| format!("\n{e}"));
        response.on_hover_text(format!("{text}\n{detail}{error}{up_to_date}"));
    }

    /// Barre du haut, la même sur toutes les pages : où en est la centrale, ce que conduit le
    /// pilote, et de quoi tout arrêter. Hauteur fixe, textes trop longs coupés par « … ».
    fn top_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("barre").exact_size(TOP_BAR_HEIGHT).show_separator_line(false).frame(egui::Frame::new()).show(ui, |ui| {
            let rect = ui.max_rect();
            ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, egui::Stroke::new(1.0, theme::LINE));
            let inner = rect.shrink2(vec2(f32::from(PAGE_MARGIN), 0.0));
            let mut right = inner.right();
            // Boutons, de droite à gauche, dans des cases de largeur fixe.
            let mut slot = |width: f32| {
                let zone = Rect::from_min_max(pos2(right - width, inner.center().y - 17.0), pos2(right, inner.center().y + 17.0));
                right -= width + 10.0;
                zone
            };
            let any_active = self.settings.modes.any_active();
            // Assez larges pour leurs textes dans toutes les langues, et toujours pareilles dans une langue.
            let width = |text: &str, size: f32| widgets::text_width(ui.painter(), text, egui::FontId::new(size, theme::semibold()));
            let stop = slot((width(tr!("Tout sur OFF"), 13.0) + width(tr!("Échap"), 11.0) + 34.0).max(150.0));
            let pause = slot((width(tr!("Reprendre"), 13.0).max(width(tr!("Pause"), 13.0)) + 46.0).max(100.0));
            let fill = if any_active { theme::STOP_FILL } else { theme::CARD };
            let ink = if any_active { theme::IVORY } else { theme::MUTED };
            let clicked = ui
                .scope_builder(egui::UiBuilder::new().id_salt("tout_off").max_rect(stop), |ui| {
                    let text = RichText::new(tr!("Tout sur OFF")).family(theme::semibold()).size(13.0).color(ink);
                    let keys = RichText::new(tr!("Échap")).size(11.0).color(if any_active { theme::RED } else { theme::MUTED });
                    let button = egui::Button::new((text, keys))
                        .fill(fill)
                        .stroke(egui::Stroke::new(1.0, if any_active { theme::tint(theme::RED, 0.5) } else { theme::LINE }))
                        .min_size(stop.size());
                    ui.add_enabled(any_active, button)
                        .on_hover_text(
                            tr!("Coupe le pilote sur tous les éléments : il n'envoie plus rien (sauf, pour ce qui était en AUTO, l'arrêt \
                             d'une injection de bore en cours et la fermeture des vannes qu'il avait ouvertes)."),
                        )
                        .clicked()
                })
                .inner;
            // Échap depuis n'importe quelle page, sauf pour sortir d'un champ de texte.
            let escape = !self.typing && self.closing.is_none() && ui.input(|i| i.key_pressed(egui::Key::Escape));
            if any_active && (clicked || escape) {
                self.settings.modes.all_manual();
            }
            ui.scope_builder(egui::UiBuilder::new().id_salt("pause").max_rect(pause), |ui| {
                let (glyph, text, ink) =
                    if self.paused { (icons::PLAY, tr!("Reprendre"), theme::AMBER) } else { (icons::PAUSE, tr!("Pause"), theme::TEXT) };
                let button = egui::Button::new((theme::icon(glyph, 15.0, ink), RichText::new(text).size(13.0).color(ink))).min_size(pause.size());
                if ui.add(button).on_hover_text(tr!("Suspend la lecture du jeu : le pilote n'envoie rien tant que tu ne reprends pas")).clicked() {
                    self.paused = !self.paused;
                    self.poller.send(PollerCommand::SetPaused(self.paused));
                }
            });
            let key = self.report.as_ref().map(|r| &r.key);
            let (speed, speed_color) = match key.and_then(|k| k.sim_speed) {
                Some(0.0) => (tr!("pause").to_string(), theme::AMBER),
                Some(s) if s.fract() == 0.0 => (format!("×{s:.0}"), theme::IVORY),
                Some(s) => (format!("×{}", one_decimal(s as f32)), theme::IVORY),
                None => ("—".to_string(), theme::MUTED),
            };
            let minute = key
                .and_then(|k| k.secs_per_game_minute)
                .map_or(tr!("Vitesse du jeu").to_string(), |s| tr!("Vitesse du jeu. 1 min de jeu = {} s à ×1", one_decimal(s as f32)));
            right -= 8.0;
            let stat = |ui: &mut egui::Ui, id: &str, zone: Rect, label: &str, value: String, color: Color32, hint: &str| {
                widgets::fixed(ui, id, zone, |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(theme::overline(label));
                    let response = widgets::one_line(ui, RichText::new(value).family(theme::medium()).size(14.0).color(color));
                    if !hint.is_empty() {
                        response.on_hover_text(hint);
                    }
                });
            };
            let top = inner.center().y - 18.0;
            let band = |left: f32, right: f32| Rect::from_min_max(pos2(left, top), pos2(right.max(left + 1.0), top + 40.0));
            let speed_width = 64.0;
            stat(ui, "vitesse", band(right - speed_width, right), tr!("Jeu"), speed, speed_color, &minute);
            right -= speed_width + 18.0;

            let (phase, detail, color, detail_color) = key.map_or_else(
                || (tr!("En attente du jeu").to_string(), String::new(), theme::MUTED, theme::SOFT),
                overview::phase_line,
            );
            // Ce que conduit le pilote, s'il reste la place de l'écrire à côté de la phase.
            let modes_width = 250.0;
            if right - inner.left() > 420.0 + modes_width {
                let (text, color) = modes_text(&self.settings.modes);
                stat(ui, "modes", band(right - modes_width, right), tr!("Pilote"), text, color, &modes_detail(&self.settings.modes));
                right -= modes_width + 18.0;
            }
            let zone = band(inner.left(), right);
            widgets::fixed(ui, "phase", zone, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(theme::overline(tr!("Phase")));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.label(RichText::new(phase).family(theme::semibold()).size(17.0).color(color));
                    widgets::one_line(ui, RichText::new(detail).size(13.0).color(detail_color)).on_hover_text(
                        tr!("Déduite des mesures : Arrêt (barres enfoncées à fond), Démarrage (barres qui sortent, cœur pas encore \
                         chaud), Puissance (cœur à sa température), Baisse (on vient de la puissance et le cœur refroidit)."),
                    );
                });
            });
        });
    }

    /// Bandeau de mise à jour, sous la barre du haut : visible seulement s'il a quelque chose à dire.
    fn update_banner(&mut self, ui: &mut egui::Ui) {
        if !update_view::is_visible(&self.updater.state(), self.update_notice.as_ref()) {
            return;
        }
        let frame = egui::Frame::new().inner_margin(egui::Margin { left: PAGE_MARGIN, right: PAGE_MARGIN, top: 10, bottom: 0 });
        egui::Panel::top("mise_a_jour").show_separator_line(false).frame(frame).show(ui, |ui| {
            let action = update_view::banner(ui, &self.updater.state(), self.restart_blocker(), self.update_notice.as_ref());
            match action {
                Some(update_view::Action::Update) => {
                    self.update_notice = None;
                    self.updater.start();
                }
                Some(update_view::Action::RestartNow) => self.restart(ui.ctx()),
                Some(update_view::Action::DismissNotice) => self.update_notice = None,
                Some(update_view::Action::OpenPage(page)) => ui.ctx().open_url(egui::OpenUrl::new_tab(page)),
                None => {}
            }
        });
    }

    /// Page « Réglages » : langue, mises à jour, liaison avec le jeu, journal complet, composants, format des commandes.
    fn tools(&mut self, ui: &mut egui::Ui) {
        let journal = self.poller.journal_status();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // Les deux colonnes modifient la fenêtre : l'une après l'autre, dans leurs propres zones.
            let zones = widgets::two_columns(ui);
            let left = widgets::column(ui, "reglages_gauche", zones.left(), |ui| {
                self.language_card(ui);
                ui.add_space(widgets::GAP);
                if update_view::card(ui, &self.updater.state(), &self.updater.search()) {
                    self.updater.check();
                }
                ui.add_space(widgets::GAP);
                self.link_card(ui);
                ui.add_space(widgets::GAP);
                widgets::card(ui, |ui| {
                    element_view::section(ui, tr!("Format des commandes"));
                    pilot_view::command_format(ui, &mut self.settings);
                });
                self.game_errors(ui);
            });
            let right = widgets::column(ui, "reglages_droite", zones.right(left), |ui| {
                widgets::card(ui, |ui| {
                    element_view::section(ui, tr!("Journal complet"));
                    pilot_view::journal_card(ui, &mut self.settings, &journal);
                });
                ui.add_space(widgets::GAP);
                widgets::card(ui, |ui| {
                    element_view::section(ui, tr!("Composants améliorés"));
                    pilot_view::components_card(ui, &mut self.settings, self.report.as_ref());
                });
            });
            zones.finish(ui, left, right);
        });
    }

    /// Choix de la langue. En tête de la page et titré aussi en anglais : la première chose à trouver
    /// pour qui s'est trompé de langue.
    fn language_card(&mut self, ui: &mut egui::Ui) {
        const ISSUES: &str = "https://github.com/Bombeos/nucleares-pilot/issues";
        widgets::card(ui, |ui| {
            let title = tr!("Langue");
            element_view::section(ui, &if title == "Language" { title.to_string() } else { format!("{title} · Language") });
            let mut chosen = self.settings.language;
            let list = egui::ComboBox::from_id_salt("langue").selected_text(chosen.name()).width(240.0).height(440.0);
            let open = list
                .show_ui(ui, |ui| {
                    // Serrées, les langues tiennent toutes sans défiler (une fenêtre d'egui s'arrête à 400 px).
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for lang in Lang::offered() {
                        let name = lang.name();
                        if theme::can_write(lang) {
                            let entry = ui.selectable_value(&mut chosen, lang, name);
                            if lang.english_name() != name {
                                entry.on_hover_text(lang.english_name());
                            }
                        } else {
                            let name = lang.english_name();
                            ui.add_enabled(false, egui::Button::selectable(false, tr!("{name} (police absente de ce PC)")));
                        }
                    }
                })
                .inner
                .is_some();
            if chosen != self.settings.language {
                self.settings.language = chosen;
                lang::set(chosen);
            }
            // Liste ouverte : de quoi écrire chaque langue dans son écriture.
            theme::load_fonts(ui.ctx(), open);
            ui.add_space(4.0);
            ui.label(
                RichText::new(tr!("Les textes changent tout de suite. Les journaux restent en français, pour se comparer d'un joueur à l'autre."))
                    .small()
                    .color(theme::MUTED),
            );
            ui.hyperlink_to(RichText::new(tr!("Une traduction fausse ou bizarre ? Dis-le sur GitHub")).small(), ISSUES);
        });
    }

    fn link_card(&mut self, ui: &mut egui::Ui) {
        widgets::card(ui, |ui| {
            element_view::section(ui, tr!("Liaison avec le jeu"));
            ui.horizontal_wrapped(|ui| {
                ui.label(tr!("Adresse"));
                let edit = ui.add(egui::TextEdit::singleline(&mut self.url_input).desired_width(240.0));
                self.typing |= edit.has_focus();
                let submitted = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.button(tr!("Appliquer")).clicked() || submitted {
                    self.apply_url();
                }
            });
            ui.add_space(6.0);
            let t = &self.telemetry;
            let s = t.stats.unwrap_or_default();
            let commands = match s.last_post_ms {
                Some(post) => tr!("{} en attente · réponse {post:.0} ms", s.queued_commands),
                None => tr!("{} en attente", s.queued_commands),
            };
            let rows = [
                (tr!("Variables lues"), t.values.len().to_string()),
                (
                    tr!("Lectures"),
                    if s.reads_per_s > 0.0 {
                        tr!("{} par seconde (visé : toutes les {:.0} ms)", one_decimal(s.reads_per_s as f32), s.target_ms)
                    } else {
                        "—".into()
                    },
                ),
                (tr!("Réponse du jeu"), t.latency.map_or("—".into(), |_| format!("{:.0} ms", s.latency_ms))),
                (
                    tr!("Âge des valeurs"),
                    t.age().map_or("—".into(), |a| {
                        if a < Duration::from_secs(10) { format!("{} ms", a.as_millis()) } else { format!("{} s", a.as_secs()) }
                    }),
                ),
                (tr!("Calcul du pilote"), format!("{} ms", one_decimal(s.compute_ms as f32))),
                (tr!("Commandes"), commands),
                (tr!("Lectures réussies"), s.reads.to_string()),
            ];
            egui::Grid::new("liaison").num_columns(2).spacing([18.0, 6.0]).show(ui, |ui| {
                for (label, value) in rows {
                    ui.label(RichText::new(label).color(theme::MUTED));
                    widgets::one_line(ui, RichText::new(value).color(theme::IVORY));
                    ui.end_row();
                }
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                let clicked = ui
                    .add_enabled(!self.export_running, egui::Button::new(tr!("Enregistrer la liste des variables")))
                    .on_hover_text(
                        tr!("Lit WEBSERVER_LIST_VARIABLES et WEBSERVER_BATCH_GET, puis enregistre les réponses \
                         dans le dossier data/ (lecture seule, aucune commande envoyée au jeu)."),
                    )
                    .clicked();
                if clicked {
                    let ctx = ui.ctx().clone();
                    self.start_export(&ctx);
                }
                if self.export_running {
                    ui.spinner();
                    ui.label(tr!("Interrogation du jeu…"));
                } else if let Some((ok, message)) = &self.export_message {
                    ui.label(RichText::new(message).color(if *ok { theme::GREEN } else { theme::RED }));
                }
            });
        });
    }

    fn game_errors(&self, ui: &mut egui::Ui) {
        let errors = &self.telemetry.game_errors;
        if errors.is_empty() {
            return;
        }
        ui.add_space(widgets::GAP);
        widgets::card(ui, |ui| {
            element_view::section(ui, tr!("Erreurs signalées par le jeu"));
            for (name, message) in errors {
                ui.label(RichText::new(name).monospace().color(theme::AMBER));
                ui.label(RichText::new(message).small().color(theme::SOFT));
            }
        });
    }

    fn variables(&mut self, ui: &mut egui::Ui) {
        ui.scope(|ui| {
            ui.horizontal_wrapped(|ui| {
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text(tr!("Filtrer : CORE TEMP, CONDENSER, ROD…"))
                        .desired_width(300.0),
                );
                self.typing |= edit.has_focus();
                if !self.filter.is_empty() && ui.small_button(tr!("Effacer")).clicked() {
                    self.filter.clear();
                }
                ui.checkbox(&mut self.only_moving, tr!("Seulement les valeurs qui bougent"));
                if ui.button(tr!("Tout déplier")).clicked() {
                    self.expand_all = Some(true);
                }
                if ui.button(tr!("Tout replier")).clicked() {
                    self.expand_all = Some(false);
                }
            });
            ui.add_space(8.0);

            if self.telemetry.values.is_empty() {
                empty_state(ui, &self.telemetry, &self.config);
                return;
            }

            let groups = self.matching_groups();
            let shown: usize = groups.values().map(Vec::len).sum();
            ui.label(
                RichText::new(tr!(
                    "{shown} variable(s) affichée(s) sur {}, dans {} groupe(s)",
                    self.telemetry.values.len(),
                    groups.len()
                ))
                .color(theme::MUTED),
            );

            let expand = self.expand_all.take();
            let filtering = !self.filter.trim().is_empty() || self.only_moving;
            let stale = matches!(self.telemetry.status(), LinkStatus::Lost | LinkStatus::NeverReached);
            let telemetry = &self.telemetry;
            // Même largeur de colonne « nom » dans tous les groupes, pour que les valeurs restent alignées.
            let name_width = longest_name_width(ui, telemetry.values.keys());

            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for (group, names) in &groups {
                    let mut header = egui::CollapsingHeader::new(RichText::new(format!("{group}  ({})", names.len())).strong())
                        .id_salt(("groupe", group.as_str()))
                        .default_open(true);
                    if let Some(open) = expand {
                        header = header.open(Some(open));
                    } else if filtering {
                        header = header.open(Some(true));
                    }
                    header.show(ui, |ui| {
                        egui::Grid::new(("grille", group.as_str()))
                            .num_columns(3)
                            .striped(true)
                            .spacing([28.0, 4.0])
                            .min_col_width(80.0)
                            .show(ui, |ui| {
                                for name in names {
                                    let Some(value) = telemetry.values.get(name) else { continue };
                                    ui.horizontal(|ui| {
                                        ui.set_min_width(name_width);
                                        ui.label(RichText::new(name).monospace());
                                    });
                                    let changed = telemetry.changed_within(name, CHANGE_HIGHLIGHT);
                                    ui.horizontal(|ui| {
                                        ui.set_min_width(VALUE_COLUMN_WIDTH);
                                        value_label(ui, value, value_color(value, stale, changed));
                                    });
                                    ui.label(RichText::new(value.type_label()).small().color(theme::MUTED));
                                    ui.end_row();
                                }
                            });
                    });
                }
            });
        });
    }

    /// Variables qui passent le filtre, rangées par groupe (préfixe du nom).
    fn matching_groups(&self) -> BTreeMap<String, Vec<String>> {
        let terms: Vec<String> = self.filter.split_whitespace().map(str::to_uppercase).collect();
        let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for name in self.telemetry.values.keys() {
            if !terms.iter().all(|term| name.contains(term.as_str())) {
                continue;
            }
            if self.only_moving && !self.telemetry.changed_within(name, MOVING_WINDOW) {
                continue;
            }
            groups.entry(group_of(name).to_string()).or_default().push(name.clone());
        }
        groups
    }
}

impl eframe::App for PilotApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        for event in self.poller.drain() {
            match event {
                PollEvent::Pilot(report) => {
                    self.trend.push(&report);
                    self.report = Some(*report);
                }
                other => self.telemetry.apply(other),
            }
        }
        self.save_settings_if_due();
        self.follow_window(ctx);
        self.rescue.follow(self.config.to_args(), self.settings.modes, self.report.as_ref(), self.paused, self.window);
        if ctx.input(|i| i.viewport().close_requested()) {
            self.on_close_request(ctx);
        }
        if matches!(self.updater.state(), UpdateState::Ready { .. }) {
            let ready_since = *self.ready_since.get_or_insert_with(Instant::now);
            if self.restart_blocker().is_none() || ready_since.elapsed() >= RESTART_PATIENCE {
                self.restart(ctx);
            }
        }
        if let Ok(result) = self.export_rx.try_recv() {
            self.export_running = false;
            self.export_message = Some(match result {
                Ok(report) => (true, report.summary()),
                Err(error) => (false, tr!("Échec de l'enregistrement : {error}")),
            });
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let before = self.settings.clone();
        let notices = self.notices();
        self.menu(ui, &notices);
        self.top_bar(ui);
        // Relevé par les champs de texte de la page, pour l'affichage suivant.
        self.typing = false;
        self.update_banner(ui);
        let frame = egui::Frame::new().fill(theme::BACKGROUND).inner_margin(PAGE_MARGIN);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| match self.page {
            Page::Overview => {
                if let Some(sub) = overview::show(ui, &mut self.settings, self.report.as_ref(), &notices, &self.trend) {
                    self.page = Page::Element(sub);
                }
            }
            Page::Element(sub) => element_view::show(ui, sub, &mut self.settings, self.report.as_ref(), &notices),
            Page::Maintenance => maintenance_view::show(ui, &mut self.settings, self.report.as_ref()),
            Page::Commands => pilot_view::journal(ui, self.report.as_ref()),
            Page::Variables => self.variables(ui),
            Page::Tools => self.tools(ui),
        });
        self.close_question(ui.ctx());
        if self.settings != before {
            self.publish_settings();
        }
        // Met à jour l'âge de la dernière lecture et l'estompage des surlignages.
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }

    /// Fermeture. Pour une mise à jour, le pilote rend la main au jeu comme d'habitude, puis `main.rs`
    /// lance le nouveau programme, qui reprend les modes du moment.
    fn on_exit(&mut self) {
        self.rescue.disarm();
        if self.unsaved_since.take().is_some() {
            let _ = self.settings.save(&self.config.data_dir);
        }
        let stopper = self.poller.stopper();
        let Some((exe, previous)) = self.restarting.take() else {
            stopper.stop(SHUTDOWN_GRACE, self.close_reason.as_deref().unwrap_or("fermeture du pilote"));
            return;
        };
        let pilot = Handover::capture(self.settings.modes, self.report.as_ref(), self.paused);
        stopper.stop(RELAUNCH_GRACE, "mise à jour du pilote");
        let relaunch = Relaunch { exe, previous, args: self.config.to_args(), resume: Resume::new(pilot, self.window) };
        *self.relaunch.lock().unwrap_or_else(|e| e.into_inner()) = Some(relaunch);
    }
}

/// Ce que le pilote relancé dit de la mise à jour ou du plantage : ce qui est reparti tout seul, ce qui attend le joueur.
fn resume_text(resume: &Resume, modes: &Modes) -> String {
    let list = |mode: Mode| -> Vec<String> {
        Subsystem::ALL.into_iter().filter(|s| modes.get(*s) == mode).map(|s| s.short().shown().to_string()).collect()
    };
    let mut parts = vec![if resume.rolled_back {
        tr!("La nouvelle version n'a pas démarré : c'est l'ancienne qui tourne (détail dans data/erreurs.txt)").to_string()
    } else if !resume.crashes.is_empty() {
        tr!("Le pilote s'est relancé tout seul après un plantage de sa fenêtre (détail dans data/erreurs.txt)").to_string()
    } else {
        tr!("Pilote mis à jour").to_string()
    }];
    for mode in [Mode::Auto, Mode::Trial] {
        let (name, subsystems) = (widgets::mode_name(mode), list(mode));
        if !subsystems.is_empty() {
            parts.push(tr!("remis en {name} : {}", subsystems.join(", ")));
        }
    }
    parts.extend(resume.pilot.notes.iter().cloned());
    format!("{}.", parts.join(lang::semicolon()))
}

fn status_badge(status: LinkStatus, paused: bool) -> (Color32, &'static str) {
    if paused {
        return (theme::MUTED, tr!("En pause"));
    }
    match status {
        LinkStatus::Waiting => (theme::MUTED, tr!("Connexion…")),
        LinkStatus::NeverReached => (theme::RED, tr!("Jeu injoignable")),
        LinkStatus::Connected => (theme::GREEN, tr!("Connecté")),
        LinkStatus::Unstable => (theme::AMBER, tr!("Liaison instable")),
        LinkStatus::Lost => (theme::RED, tr!("Liaison perdue")),
    }
}

/// Nom du programme en haut du menu ; ses initiales quand il est réduit.
fn brand_mark(ui: &egui::Ui, rect: Rect, full: bool) {
    let painter = ui.painter();
    let mark = if full { pos2(rect.left() + 34.0, rect.center().y) } else { rect.center() };
    // Un noyau et son orbite, au trait.
    painter.circle_stroke(mark, 13.0, egui::Stroke::new(1.2, theme::GOLD_DIM));
    painter.circle_filled(mark, 4.0, theme::GOLD);
    painter.circle(mark + vec2(9.2, -9.2), 2.6, theme::GOLD, egui::Stroke::new(1.5, theme::RAIL));
    if full {
        let mut job = egui::text::LayoutJob::default();
        job.append(
            "NUCLEARES",
            0.0,
            egui::TextFormat { font_id: egui::FontId::new(14.0, theme::semibold()), extra_letter_spacing: 2.4, color: theme::IVORY, ..Default::default() },
        );
        let galley = painter.layout_job(job);
        painter.galley(pos2(rect.left() + 58.0, rect.center().y - 17.0), galley, theme::IVORY);
        painter.text(pos2(rect.left() + 58.0, rect.center().y + 9.0), egui::Align2::LEFT_CENTER, tr!("Pilote automatique"), egui::FontId::new(11.5, egui::FontFamily::Proportional), theme::MUTED);
    }
}

fn menu_section(ui: &mut egui::Ui, full: bool, title: &str) {
    ui.add_space(10.0);
    if full {
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            ui.label(theme::overline(title));
        });
        ui.add_space(2.0);
    } else {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
        ui.painter().hline(rect.shrink2(vec2(20.0, 0.0)).x_range(), rect.center().y, egui::Stroke::new(1.0, theme::LINE));
    }
}

/// « 6 en AUTO · 1 en ESSAI ».
fn modes_text(modes: &Modes) -> (String, Color32) {
    let count = |mode: Mode| Subsystem::ALL.into_iter().filter(|s| modes.get(*s) == mode).count();
    let (auto, trial) = (count(Mode::Auto), count(Mode::Trial));
    match (auto, trial) {
        (0, 0) => (tr!("Tout est sur OFF").to_string(), theme::SOFT),
        (a, 0) => (tr!("{a} en AUTO"), theme::GREEN),
        (0, t) => (tr!("{t} en ESSAI, rien n'est envoyé"), theme::AMBER),
        (a, t) => (tr!("{a} en AUTO · {t} en ESSAI"), theme::GREEN),
    }
}

/// Les éléments de chaque mode, au survol.
fn modes_detail(modes: &Modes) -> String {
    [(Mode::Auto, "AUTO"), (Mode::Trial, tr!("ESSAI (rien n'est envoyé)")), (Mode::Manual, "OFF")]
        .into_iter()
        .filter_map(|(mode, name)| {
            let list: Vec<&str> = overview::ORDER.into_iter().filter(|s| modes.get(*s) == mode).map(overview::name).collect();
            (!list.is_empty()).then(|| tr!("{name} : {}", list.join(", ")))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn value_color(value: &Value, stale: bool, changed: bool) -> Color32 {
    if stale {
        return theme::MUTED;
    }
    if changed {
        return theme::CHANGED;
    }
    match value {
        Value::Number(_) => theme::IVORY,
        Value::Bool(true) => theme::GREEN,
        Value::Bool(false) => theme::MUTED,
        Value::Text(_) | Value::Json(_) => theme::TEXT_VALUE,
        Value::Null => theme::MUTED,
    }
}

fn value_label(ui: &mut egui::Ui, value: &Value, color: Color32) {
    let text = value.to_string();
    if text.chars().count() > MAX_VALUE_CHARS {
        let short: String = text.chars().take(MAX_VALUE_CHARS).collect();
        ui.label(RichText::new(format!("{short}…")).monospace().color(color)).on_hover_text(text);
    } else {
        ui.label(RichText::new(text).monospace().color(color));
    }
}

fn empty_state(ui: &mut egui::Ui, telemetry: &TelemetryState, config: &Config) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| match telemetry.status() {
        LinkStatus::Waiting => {
            ui.spinner();
            ui.label(tr!("Connexion au jeu sur {}…", config.base_url));
        }
        LinkStatus::Connected | LinkStatus::Unstable => {
            ui.label(RichText::new(tr!("Le jeu répond, mais ne renvoie aucune variable")).heading().color(theme::AMBER));
            ui.label(tr!("Page Réglages, « Enregistrer la liste des variables » garde sa réponse brute dans data/."));
        }
        LinkStatus::NeverReached | LinkStatus::Lost => {
            ui.label(RichText::new(tr!("Aucune donnée reçue du jeu")).heading().color(theme::AMBER));
            ui.add_space(8.0);
            ui.label(tr!("1. Lance Nucleares et charge ta partie."));
            ui.label(tr!("2. Sur la tablette du jeu, onglet Status, démarre le serveur web (port 8785 par défaut)."));
            ui.label(tr!("3. Vérifie l'adresse du jeu sur la page Réglages : {}", config.base_url));
            ui.add_space(8.0);
            ui.label(tr!("Le pilote réessaie tout seul chaque seconde."));
        }
    });
}

/// Largeur à l'écran du nom de variable le plus long, en police à chasse fixe.
fn longest_name_width<'a>(ui: &egui::Ui, names: impl Iterator<Item = &'a String>) -> f32 {
    let Some(longest) = names.max_by_key(|name| name.chars().count()) else { return 0.0 };
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    ui.painter().layout_no_wrap(longest.clone(), font, Color32::WHITE).size().x
}

/// « 0.4 », ou « 0,4 » dans les langues qui l'écrivent ainsi.
fn one_decimal(x: f32) -> String {
    lang::decimal(&format!("{x:.1}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_des_modes() {
        let mut modes = Modes::default();
        assert_eq!(modes_text(&modes).0, "Tout est sur OFF");
        modes.set(Subsystem::Rods, Mode::Auto);
        modes.set(Subsystem::Boron, Mode::Auto);
        modes.set(Subsystem::Grid, Mode::Trial);
        assert_eq!(modes_text(&modes).0, "2 en AUTO · 1 en ESSAI");
        let detail = modes_detail(&modes);
        assert!(detail.starts_with("AUTO : Cœur, Bore et xénon\nESSAI") && detail.contains("OFF : Production"), "{detail}");
    }
}
