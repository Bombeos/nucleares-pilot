//! Courbe de la production et de la demande, sur les dernières minutes de jeu suivies par le pilote.

use std::collections::VecDeque;
use std::time::Instant;

use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Shape, Stroke, pos2, vec2};

use crate::lang::tr;
use super::theme;
use super::widgets::number;
use crate::control::PilotReport;

/// Durée affichée (s).
const SPAN_S: f64 = 600.0;
/// Écart entre deux points gardés (s).
const STEP_S: f64 = 1.0;
/// Au-delà, il y a eu une coupure : le temps passé sans mesure ne compte pas.
const MAX_GAP_S: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    t: f64,
    power: f64,
    /// Demande de la ville ; pendant la Demande totale, le maximum visé.
    demand: Option<f64>,
    total_demand: bool,
}

/// Mesures gardées pour la courbe. L'horloge s'arrête avec le jeu (pause, liaison perdue).
#[derive(Debug, Default)]
pub struct Trend {
    samples: VecDeque<Sample>,
    clock: f64,
    last: Option<Instant>,
}

impl Trend {
    pub fn push(&mut self, report: &PilotReport) {
        let now = Instant::now();
        let elapsed = self.last.map_or(0.0, |last| (now - last).as_secs_f64());
        self.last = Some(now);
        if !report.link_ok || report.game_paused {
            return;
        }
        let k = &report.key;
        let max = k.total_demand.and_then(|t| t.max_mw);
        self.add(elapsed.min(MAX_GAP_S), k.power_mw, max.or(k.shown_demand()), max.is_some());
    }

    /// Avance l'horloge de `dt` (s) et note les valeurs du moment, une fois par [`STEP_S`].
    fn add(&mut self, dt: f64, power: Option<f64>, demand: Option<f64>, total_demand: bool) {
        self.clock += dt;
        let Some(power) = power.filter(|p| p.is_finite()) else { return };
        if self.samples.back().is_some_and(|s| self.clock - s.t < STEP_S - 1e-6) {
            return;
        }
        self.samples.push_back(Sample { t: self.clock, power, demand: demand.filter(|d| d.is_finite()), total_demand });
        while self.samples.front().is_some_and(|s| self.clock - s.t > SPAN_S) {
            self.samples.pop_front();
        }
    }

    /// Repart de zéro (autre adresse du jeu).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Échelle verticale : bornes rondes autour des valeurs, jamais serrées au point de faire passer
    /// quelques MW d'écart pour une chute.
    fn scale(&self) -> (f64, f64, f64) {
        let values = self.samples.iter().flat_map(|s| [Some(s.power), s.demand]).flatten();
        let (mut low, mut high) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(v), h.max(v)));
        if !low.is_finite() || !high.is_finite() {
            return (0.0, 100.0, 50.0);
        }
        let room = ((high - low) * 0.15).max(high.abs() * 0.06).max(2.0);
        low = (low - room).max(0.0);
        high = (high + room).max(10.0);
        let raw = (high - low) / 3.0;
        let magnitude = 10_f64.powf(raw.log10().floor());
        let step = [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * magnitude).find(|s| *s >= raw).unwrap_or(raw);
        ((low / step).floor() * step, (high / step).ceil() * step, step)
    }

    pub fn show(&self, ui: &mut egui::Ui, size: egui::Vec2) {
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        let plot = Rect::from_min_max(rect.min + vec2(0.0, 6.0), rect.max - vec2(44.0, 18.0));
        let small = FontId::new(11.0, egui::FontFamily::Proportional);
        let (low, high, step) = self.scale();
        let y = |v: f64| plot.bottom() - ((v - low) / (high - low)) as f32 * plot.height();
        let x = |t: f64| plot.right() - ((self.clock - t) / SPAN_S) as f32 * plot.width();

        let lines = ((high - low) / step).round() as usize;
        for i in 0..=lines {
            let v = low + step * i as f64;
            painter.hline(plot.x_range(), y(v), Stroke::new(1.0, theme::LINE));
            painter.text(pos2(plot.right() + 8.0, y(v)), Align2::LEFT_CENTER, number(Some(v), 0), small.clone(), theme::MUTED);
        }
        for (minutes, align) in [(10.0, Align2::LEFT_BOTTOM), (5.0, Align2::CENTER_BOTTOM), (0.0, Align2::RIGHT_BOTTOM)] {
            let text = if minutes == 0.0 { tr!("maintenant").to_string() } else { tr!("−{minutes:.0} min") };
            painter.text(pos2(x(self.clock - minutes * 60.0), rect.bottom()), align, text, small.clone(), theme::MUTED);
        }
        if self.samples.len() < 2 {
            painter.text(plot.center(), Align2::CENTER_CENTER, tr!("La courbe se remplit pendant que le jeu tourne"), small, theme::MUTED);
            return;
        }

        let power: Vec<egui::Pos2> = self.samples.iter().map(|s| pos2(x(s.t), y(s.power))).collect();
        painter.add(fade_under(&power, plot.bottom(), theme::GOLD));
        // Demande d'abord, en gris : la production passe dessus.
        let mut demand: Vec<egui::Pos2> = Vec::new();
        for s in &self.samples {
            match s.demand {
                Some(d) => demand.push(pos2(x(s.t), y(d))),
                None => {
                    painter.line(std::mem::take(&mut demand), Stroke::new(1.4, theme::SOFT));
                }
            }
        }
        painter.line(demand, Stroke::new(1.4, theme::SOFT));
        painter.line(power.clone(), Stroke::new(2.0, theme::GOLD));
        if let Some(end) = power.last() {
            painter.circle(*end, 4.0, theme::GOLD, Stroke::new(2.0, theme::CARD));
        }

        // Survol : valeurs à cet instant.
        let Some(pointer) = response.hover_pos().filter(|p| plot.contains(*p)) else { return };
        let Some(s) = self.samples.iter().min_by(|a, b| (x(a.t) - pointer.x).abs().total_cmp(&(x(b.t) - pointer.x).abs())) else { return };
        painter.vline(x(s.t), plot.y_range(), Stroke::new(1.0, theme::LINE_STRONG));
        painter.circle(pos2(x(s.t), y(s.power)), 4.0, theme::GOLD, Stroke::new(2.0, theme::CARD));
        let ago = (self.clock - s.t).round() as u64;
        let when = if ago < 60 { tr!("il y a {ago} s") } else { tr!("il y a {} min {:02} s", ago / 60, ago % 60) };
        response.on_hover_ui_at_pointer(|ui| {
            ui.label(egui::RichText::new(when).small().color(theme::MUTED));
            ui.label(egui::RichText::new(tr!("Production  {} MW", number(Some(s.power), 1))).color(theme::IVORY));
            // Pendant un arrêt, la demande n'est pas suivie : rien à montrer.
            if s.demand.is_none() {
                return;
            }
            let demand = number(s.demand, 1);
            let demand = if s.total_demand { tr!("Demande MAX  {demand} MW visés") } else { tr!("Demande  {} MW", demand) };
            ui.label(egui::RichText::new(demand).color(theme::SOFT));
        });
    }
}

/// Dégradé sous une courbe, de la couleur à la transparence.
fn fade_under(points: &[egui::Pos2], bottom: f32, color: Color32) -> Shape {
    let mut mesh = egui::Mesh::default();
    let top = points.iter().map(|p| p.y).fold(bottom, f32::min);
    let height = (bottom - top).max(1.0);
    for (i, p) in points.iter().enumerate() {
        let strength = 0.20 * ((bottom - p.y) / height).clamp(0.0, 1.0);
        mesh.colored_vertex(*p, color.gamma_multiply(strength));
        mesh.colored_vertex(pos2(p.x, bottom), Color32::TRANSPARENT);
        if i > 0 {
            let k = (i as u32) * 2;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    Shape::mesh(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn garde_dix_minutes_a_un_point_par_seconde() {
        let mut trend = Trend::default();
        for i in 0..20_000 {
            trend.add(0.1, Some(800.0 + f64::from(i % 7)), Some(800.0), false);
        }
        assert!((595..=602).contains(&trend.samples.len()), "{}", trend.samples.len());
        assert!(trend.clock - trend.samples[0].t <= SPAN_S + STEP_S);
        // Valeur illisible : pas de point, et l'horloge avance.
        let (n, clock) = (trend.samples.len(), trend.clock);
        trend.add(0.5, Some(f64::NAN), None, false);
        trend.add(0.4, None, None, false);
        assert!(trend.samples.len() == n && trend.clock > clock);
    }

    #[test]
    fn echelle_ronde_autour_des_valeurs() {
        let mut trend = Trend::default();
        assert_eq!(trend.scale(), (0.0, 100.0, 50.0));
        for power in [20.0, 21.5, 19.0] {
            trend.add(2.0, Some(power), Some(20.0), false);
        }
        let (low, high, step) = trend.scale();
        assert!(low <= 17.0 && high >= 23.5 && low >= 0.0 && step > 0.0, "{low} {high} {step}");
        assert!(((high - low) / step).round() <= 6.0);
        // Production nulle : l'échelle reste valable.
        let mut stopped = Trend::default();
        for _ in 0..3 {
            stopped.add(2.0, Some(0.0), Some(0.0), false);
        }
        let (low, high, _) = stopped.scale();
        assert!(low == 0.0 && high > 0.0);
    }
}
