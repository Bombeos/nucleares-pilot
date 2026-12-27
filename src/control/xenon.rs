//! Prévision du xénon : jusqu'où il va monter, dans combien de temps, et si les barres suffiront.
//!
//! Dans le jeu, l'iode et le xénon suivent des lois simples, mesurées dans les journaux de l'auteur
//! (9 parties ou reprises du 17 au 22/12/2026, de 0,1 à 4,5 de CORE_FACTOR), par minute de jeu :
//!
//! ```text
//! iode  : + 0,0350 × CORE_IODINE_GENERATION − 0,00175 × iode     (demi-vie 6,6 h, comme en vrai)
//! xénon : + 0,0056 × CORE_XENON_GENERATION  − 0,00128 × xénon    (demi-vie 9 h, comme en vrai)
//! CORE_XENON_GENERATION = iode × (0,2522 − 0,0262 × ppm / 1000) + 0,0954 × CORE_FACTOR
//! ```
//!
//! À chaleur constante, la suite se calcule donc exactement. Le 22/12, à partir des valeurs lues à
//! 17 h 45, ce calcul donne 38,7 % de xénon 18 h de jeu plus tard ; le jeu affichait 38,9 %.
//!
//! La prévision garde la chaleur (moyenne récente) et le bore du moment : elle répond à « où va-t-on
//! si rien ne change ? » et se refait toutes les 10 s. Le modèle du cœur ([`super::core_model`]) la
//! traduit en position des barres, puis en bore à filtrer si elles passaient sous le seuil de
//! dilution. Elle informe seulement : c'est la carte du bore ([`super::reactor`]) qui dilue, quand
//! les barres y sont.

use std::collections::VecDeque;

use crate::lang::{Text, text};
use super::Level;
use super::core_model::{Chemistry, CoreView};
use super::phase::{Phase, PhaseInfo};
use super::plant::Plant;
use super::reactor::pos_words;
use super::settings::Settings;

/// Iode : gain par unité de CORE_IODINE_GENERATION et perte, par minute de jeu.
const IODINE_GAIN: f64 = 0.0350;
const IODINE_DECAY: f64 = 0.00175;
/// Xénon : gain par unité de CORE_XENON_GENERATION et perte, par minute de jeu.
const XENON_GAIN: f64 = 0.0056;
const XENON_DECAY: f64 = 0.00128;
/// CORE_XENON_GENERATION par % d'iode sans bore, ce qu'en retirent 1000 ppm, et par unité de CORE_FACTOR.
const XENON_PER_IODINE: f64 = 0.2522;
const XENON_BORON_LOSS: f64 = 0.02617;
const XENON_PER_FACTOR: f64 = 0.0954;
/// CORE_IODINE_GENERATION par unité de CORE_FACTOR, si le jeu ne la donne pas.
const IODINE_PER_FACTOR: f64 = 0.92;
/// Production d'iode la plus forte des journaux : 4,4. Au-delà, ces lois mènent l'iode à plus de 100 % :
/// le jeu fait sûrement autrement, et le pilote ne prévoit rien plutôt que d'annoncer un faux danger.
const MEASURED_IODINE_GEN: f64 = 5.0;
/// Le rendement iode → xénon se lit dans le jeu à partir de cette quantité d'iode (%) : en dessous,
/// juste après un démarrage, la part directe du cœur domine et la mesure ne vaut rien.
const RATIO_MIN_IODINE: f64 = 10.0;

/// Durée prévue et pas de calcul (min de jeu) : 72 h, huit demi-vies du xénon.
const HORIZON_MIN: f64 = 72.0 * 60.0;
const STEP_MIN: f64 = 10.0;
/// Pas du bore cherché (ppm).
const PPM_STEP: f64 = 20.0;
/// La prévision est refaite à cet intervalle (s, horloge du pilote).
const REFRESH_S: f64 = 10.0;
/// Moyenne de la chaleur du cœur (s, horloge du pilote), et temps minimal avant de s'en servir.
const HEAT_TAU_S: f64 = 150.0;
const HEAT_MIN_S: f64 = 60.0;
/// Chaleur qui s'écarte de plus de cette part de sa moyenne : la demande a changé, on repart de zéro.
const HEAT_JUMP: f64 = 0.25;
/// … et d'au moins ceci (CORE_FACTOR) : à très faible puissance, il oscille avec chaque correction.
const HEAT_JUMP_MIN: f64 = 0.4;
/// Saut de l'horloge du jeu (min) qui signale une autre partie chargée.
const STAMP_JUMP: f64 = 30.0;
/// Contrôle de la prévision : à cette échéance (min de jeu), avec une prévision notée tous les
/// `CHECK_EVERY_MIN`.
const CHECK_AFTER_MIN: f64 = 60.0;
const CHECK_EVERY_MIN: f64 = 10.0;
/// Une filtration annoncée le reste tant que les barres prévues ne sont pas revenues de cette
/// distance (% d'extraction) dans les limites : l'annonce ne clignote pas.
const FILTER_HYSTERESIS: f64 = 2.0;
/// Les barres suffisent « de peu » à moins de cette distance du seuil de dilution (% d'extraction).
const TIGHT: f64 = 10.0;
/// La filtration est annoncée au plus tôt à cette échéance, et devient un avertissement à celle-ci si
/// le bore est sur OFF (min de jeu).
const ANNOUNCE_MIN: f64 = 24.0 * 60.0;
const URGENT_MIN: f64 = 6.0 * 60.0;

/// L'iode et le xénon prolongés à chaleur constante.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Projection {
    iodine: f64,
    xenon: f64,
    iodine_gen: f64,
    /// CORE_FACTOR.
    heat: f64,
    /// Rendement iode → xénon lu dans le jeu, rapporté à la loi (1 dans les parties de l'auteur).
    ratio: f64,
    advanced: bool,
}

impl Projection {
    fn xenon_per_iodine(&self, ppm: f64) -> f64 {
        self.ratio * (XENON_PER_IODINE - XENON_BORON_LOSS * ppm / 1000.0).max(0.0)
    }

    /// Iode et xénon à l'équilibre (%).
    fn limits(&self, ppm: f64) -> (f64, f64) {
        let iodine = IODINE_GAIN / IODINE_DECAY * self.iodine_gen;
        let gen_rate = self.xenon_per_iodine(ppm) * iodine + XENON_PER_FACTOR * self.heat;
        (iodine, XENON_GAIN / XENON_DECAY * gen_rate)
    }

    /// Iode et xénon (%) dans `minutes` de jeu : solution exacte des deux lois, à bore constant.
    fn at(&self, minutes: f64, ppm: f64) -> (f64, f64) {
        let (iodine_end, xenon_end) = self.limits(ppm);
        let from_iodine =
            XENON_GAIN * self.xenon_per_iodine(ppm) * (self.iodine - iodine_end) / (XENON_DECAY - IODINE_DECAY);
        let (fast, slow) = ((-IODINE_DECAY * minutes).exp(), (-XENON_DECAY * minutes).exp());
        let iodine = iodine_end + (self.iodine - iodine_end) * fast;
        let xenon = xenon_end + from_iodine * fast + (self.xenon - xenon_end - from_iodine) * slow;
        (iodine.clamp(0.0, 100.0), xenon.clamp(0.0, 100.0))
    }

    /// Position des barres (% d'extraction, 100 au plus) qui tiendrait la même chaleur dans `minutes`.
    fn rods_at(&self, minutes: f64, ppm: f64, core: &CoreView) -> f64 {
        let (iodine, xenon) = self.at(minutes, ppm);
        let chem = Chemistry { ppm, xenon, iodine, advanced: self.advanced }.factor();
        (core.onset + self.heat / (core.slope_unit * chem).max(1e-6)).min(100.0)
    }

    /// Barres les plus sorties à venir avec ce bore (% d'extraction).
    fn rods_peak(&self, ppm: f64, core: &CoreView) -> f64 {
        times().map(|t| self.rods_at(t, ppm, core)).fold(0.0, f64::max)
    }

    /// Filtration qui garderait les barres sous `target` % d'extraction jusqu'au bout : le bore le plus
    /// haut qui y arrive, sinon celui qui les laisse le moins sortir, et leur position la plus sortie.
    ///
    /// Moins de bore, c'est plus de chaleur par % de barres tout de suite, mais aussi plus de xénon
    /// ensuite (l'iode en donne davantage quand le bore baisse) : filtrer trop finit par faire ressortir
    /// les barres. À CORE_FACTOR 3,7, le meilleur est vers 1 500 ppm.
    fn best_filtration(&self, ppm: f64, target: f64, core: &CoreView) -> (f64, f64) {
        let mut best = (ppm, self.rods_peak(ppm, core));
        let mut lower = ((ppm / PPM_STEP).ceil() - 1.0) * PPM_STEP;
        while lower >= 0.0 && best.1 > target {
            let peak = self.rods_peak(lower, core);
            if peak < best.1 {
                best = (lower, peak);
            }
            lower -= PPM_STEP;
        }
        best
    }
}

fn times() -> impl Iterator<Item = f64> {
    (0..=(HORIZON_MIN / STEP_MIN) as u32).map(|i| f64::from(i) * STEP_MIN)
}

/// Où va le xénon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Trend {
    /// À son équilibre (%), ou presque.
    Steady(f64),
    /// Monte vers son équilibre (%), presque atteint dans ce temps (min de jeu).
    Rising(f64, f64),
    /// Monte jusqu'à un maximum (%) dans ce temps (min), puis redescend vers l'équilibre (%).
    Peak(f64, f64, f64),
    /// Baisse vers son équilibre (%), presque atteint dans ce temps (min).
    Falling(f64, f64),
}

/// Les barres suffiront-elles à compenser le xénon, au bore actuel ?
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// Oui : position la plus sortie à venir (% d'extraction).
    RodsEnough(f64),
    /// Non : elles passent le seuil de dilution dans ce temps (min de jeu) ; bore visé (ppm).
    Filter { in_min: f64, ppm: f64 },
    /// Non, et filtrer n'y suffirait pas : elles passent le seuil dans ce temps (min).
    LowerPower { in_min: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outlook {
    pub trend: Trend,
    /// `None` à l'arrêt : pas de chaleur à tenir.
    pub verdict: Option<Verdict>,
}

impl Outlook {
    /// Xénon le plus haut à venir, ou l'équilibre s'il baisse (%).
    pub fn level(&self) -> f64 {
        match self.trend {
            Trend::Steady(x) | Trend::Rising(x, _) | Trend::Peak(x, _, _) | Trend::Falling(x, _) => x,
        }
    }
}

/// `filtering` : une filtration est déjà annoncée (hystérésis).
fn outlook(now: &Projection, ppm: f64, core: &CoreView, settings: &Settings, filtering: bool) -> Outlook {
    let (_, end) = now.limits(ppm);
    let end = end.clamp(0.0, 100.0);
    let (peak_at, peak) =
        times().map(|t| (t, now.at(t, ppm).1)).fold((0.0, now.xenon), |best, p| if p.1 > best.1 { p } else { best });
    let close = (0.05 * end).max(1.0);
    let settled = times().find(|t| (now.at(*t, ppm).1 - end).abs() <= close).unwrap_or(HORIZON_MIN);
    let trend = if peak - end > close && peak - now.xenon > 1.0 {
        Trend::Peak(peak, peak_at, end)
    } else if settled <= 0.0 {
        Trend::Steady(end)
    } else if now.xenon < end {
        Trend::Rising(end, settled)
    } else {
        Trend::Falling(end, settled)
    };

    let b = &settings.boron;
    let limit = b.too_withdrawn - if filtering { FILTER_HYSTERESIS } else { 0.0 };
    let verdict = (now.heat > 0.0).then(|| {
        let Some(in_min) = times().find(|t| now.rods_at(*t, ppm, core) > limit) else {
            return Verdict::RodsEnough(now.rods_peak(ppm, core));
        };
        // À mi-chemin entre la plage idéale et le seuil : de la marge, sans filtrer pour rien.
        match now.best_filtration(ppm, 0.5 * (b.band_high + b.too_withdrawn), core) {
            (target, peak) if peak <= limit => Verdict::Filter { in_min, ppm: target },
            _ => Verdict::LowerPower { in_min },
        }
    });
    Outlook { trend, verdict }
}

/// Une prévision notée pour être comparée au jeu à son échéance.
#[derive(Debug, Clone, Copy)]
struct Check {
    due: f64,
    /// Xénon quand elle a été faite, et hausse prévue (%).
    from: f64,
    predicted: f64,
}

/// Ce que le pilote affiche et annonce, refait toutes les [`REFRESH_S`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Forecast {
    pub outlook: Option<Outlook>,
    /// Lignes de la carte du bore.
    pub lines: Vec<(Text, Text)>,
    /// Secondes réelles par minute de jeu, à la vitesse actuelle du jeu.
    pace: Option<f64>,
}

impl Forecast {
    /// Ce que le joueur doit savoir à l'avance. `boron_active` : la carte du bore est en service.
    pub fn alert(&self, ppm: Option<f64>, boron_active: bool, settings: &Settings) -> Option<(Level, Text)> {
        let verdict = self.outlook?.verdict?;
        let limit = pos_words(settings.boron.too_withdrawn, settings.commands.rods_100_is_inserted);
        match verdict {
            Verdict::RodsEnough(_) => None,
            Verdict::Filter { in_min, ppm: target } => {
                if in_min > ANNOUNCE_MIN || (in_min <= 0.0 && boron_active) {
                    return None;
                }
                let when = self.when(in_min);
                let from = ppm.map_or(Text::default(), |p| text!(" de {p:.0}"));
                Some(if boron_active {
                    (
                        Level::Info,
                        text!(
                            "Xénon : les barres passeront le seuil de dilution ({limit}) {when}. Le pilote filtrera alors le bore{from} \
                             à ≈ {target:.0} ppm : ouvre d'avance les vannes de la colonne à ions (salle chimie)"
                        ),
                    )
                } else {
                    (
                        if in_min <= URGENT_MIN { Level::Warning } else { Level::Info },
                        text!(
                            "Xénon : les barres passeront le seuil de dilution ({limit}) {when}. Il faudra filtrer le bore{from} à \
                             ≈ {target:.0} ppm : remets la carte Bore sur AUTO, ou filtre à la main"
                        ),
                    )
                })
            }
            Verdict::LowerPower { in_min } => (in_min <= ANNOUNCE_MIN).then(|| {
                (
                    Level::Warning,
                    text!(
                        "Xénon : les barres passeront le seuil de dilution ({limit}) {}, et d'après la prévision filtrer le bore n'y \
                         suffira pas : il faudra baisser la puissance",
                        self.when(in_min)
                    ),
                )
            }),
        }
    }

    fn when(&self, minutes: f64) -> Text {
        if minutes <= 0.0 { text!("dès maintenant") } else { text!("dans {}", span(minutes, self.pace)) }
    }

    fn describe(&mut self, ppm: Option<f64>, settings: &Settings) {
        let Some(outlook) = self.outlook else { return };
        let text = match outlook.trend {
            Trend::Steady(x) => text!("presque stable, vers {}", percent(x)),
            Trend::Rising(x, t) => text!("monte vers {}, presque atteint dans {}", percent(x), span(t, self.pace)),
            Trend::Peak(x, t, end) => {
                text!("monte jusqu'à {} dans {}, puis redescend vers {}", percent(x), span(t, self.pace), percent(end))
            }
            Trend::Falling(x, t) => text!("baisse vers {}, presque atteint dans {}", percent(x), span(t, self.pace)),
        };
        self.lines.push((text!("Xénon prévu"), text));

        let inserted_100 = settings.commands.rods_100_is_inserted;
        let limit = settings.boron.too_withdrawn;
        let from = ppm.map_or(Text::default(), |p| text!("{p:.0} → "));
        let text = match outlook.verdict {
            None => return,
            Some(Verdict::RodsEnough(ext)) => {
                let margin = if limit - ext < TIGHT { text!(", de peu") } else { Text::default() };
                text!("{} au plus loin : elles suffiront{margin} (dilution à {})", pos_words(ext, inserted_100), pos_words(limit, inserted_100))
            }
            Some(Verdict::Filter { in_min, ppm }) => text!(
                "{} {} : il faudra filtrer le bore, {from}≈ {ppm:.0} ppm",
                pos_words(limit, inserted_100),
                self.when(in_min)
            ),
            Some(Verdict::LowerPower { in_min }) => {
                text!("{} {}, et filtrer n'y suffirait pas : il faudra baisser la puissance", pos_words(limit, inserted_100), self.when(in_min))
            }
        };
        self.lines.push((text!("Barres prévues"), text));
    }
}

/// Un pourcentage de xénon : une décimale sous 10 %.
fn percent(x: f64) -> Text {
    if x < 10.0 { text!("≈ {x:.1} %") } else { text!("≈ {x:.0} %") }
}

/// Une durée de jeu, avec sa durée réelle à la vitesse actuelle : « ≈ 14 h de jeu (35 min réelles) ».
/// La durée réelle est arrondie (5 min, puis 10 min) : elle dépend d'une mesure qui varie un peu.
fn span(minutes: f64, pace: Option<f64>) -> Text {
    let game = if minutes < 90.0 { text!("≈ {:.0} min de jeu", minutes.max(1.0)) } else { text!("≈ {:.0} h de jeu", minutes / 60.0) };
    let Some(pace) = pace else { return game };
    let real = minutes * pace / 60.0;
    let step = if real < 20.0 { 1.0 } else if real < 60.0 { 5.0 } else { 10.0 };
    let real = ((real / step).round() * step).max(1.0);
    if real < 60.0 {
        text!("{game} ({real:.0} min réelles)")
    } else {
        text!("{game} ({:.0} h {:02.0} réelles)", (real / 60.0).floor(), real % 60.0)
    }
}

/// Suit la chaleur du cœur et refait la prévision.
#[derive(Debug, Default)]
pub struct XenonForecaster {
    /// Moyennes de CORE_FACTOR et de CORE_IODINE_GENERATION, et durée moyennée (s).
    heat: f64,
    iodine_gen: f64,
    averaged_s: f64,
    last_stamp: Option<f64>,
    last_refresh: Option<f64>,
    checks: VecDeque<Check>,
    /// Dernier contrôle : hausse prévue et hausse mesurée en [`CHECK_AFTER_MIN`] (%).
    checked: Option<(f64, f64)>,
    forecast: Forecast,
}

impl XenonForecaster {
    fn restart(&mut self) {
        *self = Self { last_stamp: self.last_stamp, ..Self::default() };
    }

    /// Une lecture du jeu. `dt` et `clock` : pas et horloge du pilote (s) ; `secs_per_minute` : durée
    /// d'une minute de jeu à vitesse ×1 (s).
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        plant: &Plant,
        core: &CoreView,
        settings: &Settings,
        phase: &PhaseInfo,
        dt: f64,
        clock: f64,
        secs_per_minute: Option<f64>,
    ) -> &Forecast {
        if let Some(stamp) = plant.time_stamp {
            if self.last_stamp.is_some_and(|last| stamp < last || stamp - last > STAMP_JUMP) {
                self.restart();
            }
            self.last_stamp = Some(stamp);
        }
        let stopped = phase.phase == Phase::Shutdown;
        match (phase.phase, plant.core_factor) {
            (Phase::Power, Some(factor)) => self.average(factor, plant.iodine_generation, dt),
            // Barres enfoncées à fond : plus de production, le xénon vient de l'iode qui reste.
            (Phase::Shutdown, _) if self.heat > 0.0 => self.restart(),
            (Phase::Shutdown, _) => {}
            _ => self.restart(),
        }
        let (Some(xenon), Some(iodine)) = (plant.xenon, plant.iodine) else {
            self.restart();
            return &self.forecast;
        };
        self.check(xenon);
        if dt <= 0.0 || self.last_refresh.is_some_and(|t| clock - t < REFRESH_S) {
            return &self.forecast;
        }
        self.last_refresh = Some(clock);

        let ready = stopped || self.averaged_s >= HEAT_MIN_S;
        let filtering = matches!(self.forecast.outlook, Some(Outlook { verdict: Some(Verdict::Filter { .. }), .. }));
        let pace = secs_per_minute.zip(plant.sim_speed.filter(|s| *s > 0.0)).map(|(s, speed)| s / speed);
        self.forecast = Forecast { pace, ..Forecast::default() };
        if stopped && xenon < 1.0 && iodine < 1.0 {
            return &self.forecast; // Cœur neuf ou reposé : rien à prévoir.
        }
        if !ready {
            self.forecast.lines.push((text!("Xénon prévu"), text!("calculé dès que la chaleur du cœur est stable")));
            return &self.forecast;
        }
        if self.iodine_gen > MEASURED_IODINE_GEN {
            let text = text!("pas de prévision fiable à cette puissance : plus forte que dans tous les journaux qui ont servi à la calculer");
            self.forecast.lines.push((text!("Xénon prévu"), text.into()));
            return &self.forecast;
        }
        let ppm = core.chemistry.ppm;
        let mut now =
            Projection { iodine, xenon, iodine_gen: self.iodine_gen, heat: self.heat, ratio: 1.0, advanced: core.chemistry.advanced };
        if let Some(generation) = plant.xenon_generation
            && iodine >= RATIO_MIN_IODINE
        {
            let factor = plant.core_factor.unwrap_or(0.0);
            let ratio = (generation - XENON_PER_FACTOR * factor) / (now.xenon_per_iodine(ppm) * iodine).max(1e-6);
            if ratio.is_finite() {
                now.ratio = ratio.clamp(0.5, 2.0);
            }
        }
        let outlook = outlook(&now, ppm, core, settings, filtering);
        self.note_check(&now, ppm);
        self.forecast.outlook = Some(outlook);
        self.forecast.describe(plant.boron_ppm, settings);
        if let Some((predicted, measured)) = self.checked {
            self.forecast.lines.push((
                text!("Prévision vérifiée"),
                text!("en {:.0} h de jeu : {predicted:+.1} % de xénon prévu, {measured:+.1} % mesuré", CHECK_AFTER_MIN / 60.0),
            ));
        }
        &self.forecast
    }

    pub fn forecast(&self) -> &Forecast {
        &self.forecast
    }

    /// Chaleur moyenne : CORE_FACTOR oscille un peu quand les barres corrigent la température.
    fn average(&mut self, factor: f64, iodine_gen: Option<f64>, dt: f64) {
        if dt <= 0.0 || !factor.is_finite() {
            return;
        }
        if self.averaged_s > 0.0 && (factor - self.heat).abs() > (HEAT_JUMP * self.heat).max(HEAT_JUMP_MIN) {
            self.averaged_s = 0.0;
            self.checks.clear();
            self.checked = None;
        }
        let iodine_gen = iodine_gen.filter(|g| g.is_finite()).unwrap_or(IODINE_PER_FACTOR * factor);
        let alpha = dt / (self.averaged_s.min(HEAT_TAU_S) + dt);
        self.heat += alpha * (factor - self.heat);
        self.iodine_gen += alpha * (iodine_gen - self.iodine_gen);
        self.averaged_s += dt;
    }

    /// Compare au jeu la prévision arrivée à échéance.
    fn check(&mut self, xenon: f64) {
        let Some(stamp) = self.last_stamp else { return };
        while let Some(check) = self.checks.front().copied().filter(|c| c.due <= stamp) {
            self.checks.pop_front();
            if stamp - check.due <= 2.0 {
                self.checked = Some((check.predicted, xenon - check.from));
            }
        }
    }

    fn note_check(&mut self, now: &Projection, ppm: f64) {
        let Some(stamp) = self.last_stamp else { return };
        let due = stamp + CHECK_AFTER_MIN;
        if self.checks.back().is_none_or(|last| due - last.due >= CHECK_EVERY_MIN) {
            self.checks.push_back(Check { due, from: now.xenon, predicted: now.at(CHECK_AFTER_MIN, ppm).1 - now.xenon });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Journal de l'auteur du 22/12/2026, réseau de 16 à 30 MW : minute de jeu, iode, xénon,
    /// CORE_IODINE_GENERATION, CORE_XENON_GENERATION, CORE_FACTOR, ppm, insertion des barres.
    const JOURNAL: [[f64; 8]; 9] = [
        [1190.0, 41.118, 13.012, 3.421, 8.492, 3.709, 2074.4, 82.23],
        [1370.0, 48.545, 18.711, 3.434, 9.958, 3.722, 2074.4, 79.99],
        [1610.0, 55.427, 26.174, 3.435, 11.316, 3.723, 2074.4, 76.72],
        [1790.0, 58.516, 31.020, 3.372, 11.359, 3.712, 2446.7, 67.33],
        [1860.0, 59.589, 32.666, 3.394, 11.564, 3.734, 2446.7, 65.90],
        [1980.0, 61.167, 35.327, 3.400, 11.861, 3.739, 2446.7, 63.63],
        [2040.0, 61.842, 36.579, 3.390, 11.987, 3.740, 2446.7, 62.50],
        [2100.0, 62.449, 37.777, 3.400, 12.102, 3.739, 2446.7, 61.37],
        [2157.0, 62.972, 38.867, 3.395, 12.200, 3.735, 2446.7, 60.33],
    ];

    fn projection(row: &[f64; 8]) -> Projection {
        Projection { iodine: row[1], xenon: row[2], iodine_gen: row[3], heat: row[5], ratio: 1.0, advanced: false }
    }

    /// Le modèle du cœur de l'auteur le 22/12 (data/modele_coeur.json), à la chimie de la ligne.
    fn core(row: &[f64; 8]) -> CoreView {
        let chemistry = Chemistry { ppm: row[6], xenon: row[2], iodine: row[1], advanced: false };
        let chem = chemistry.factor();
        CoreView { onset: 3.749, slope_unit: 0.9809, slope: 0.9809 * chem, chem, chemistry, learned: true, factor: Some(row[5]), last_start: None }
    }

    #[test]
    fn la_prevision_retrouve_la_partie_du_22_12() {
        // À bore constant, de chaque ligne à toutes les suivantes : le xénon prévu et les barres.
        for (i, from) in JOURNAL.iter().enumerate() {
            for to in JOURNAL[i + 1..].iter().filter(|to| to[6] == from[6]) {
                let now = projection(from);
                let minutes = to[0] - from[0];
                let (iodine, xenon) = now.at(minutes, from[6]);
                let inserted = 100.0 - now.rods_at(minutes, from[6], &core(from));
                eprintln!("{minutes:4.0} min : xénon {xenon:.1} ({:.1}), iode {iodine:.1} ({:.1}), barres {inserted:.1} ({:.1})", to[2], to[1], to[7]);
                assert!((xenon - to[2]).abs() < 0.4, "xénon {xenon:.2} pour {:.2} dans {minutes} min", to[2]);
                assert!((iodine - to[1]).abs() < 0.5, "iode {iodine:.2} pour {:.2}", to[1]);
                assert!((inserted - to[7]).abs() < 1.0, "barres {inserted:.2} pour {:.2}", to[7]);
            }
        }
        // La production de xénon affichée par le jeu suit la loi, au bore près.
        for row in &JOURNAL {
            let now = projection(row);
            let generation = now.xenon_per_iodine(row[6]) * row[1] + XENON_PER_FACTOR * row[5];
            assert!((generation - row[4]).abs() < 0.03, "{generation:.3} pour {:.3}", row[4]);
        }
    }

    #[test]
    fn ou_va_la_partie_du_22_12() {
        let settings = Settings::default();
        let last = &JOURNAL[8];
        let outlook = outlook(&projection(last), last[6], &core(last), &settings, false);
        eprintln!("{outlook:?}");
        let Trend::Rising(level, minutes) = outlook.trend else { panic!("{:?}", outlook.trend) };
        assert!((56.0..60.0).contains(&level), "xénon vers {level:.1} %");
        assert!((20.0..40.0).contains(&(minutes / 60.0)), "dans {:.0} h", minutes / 60.0);
        let Some(Verdict::RodsEnough(ext)) = outlook.verdict else { panic!("{:?}", outlook.verdict) };
        assert!((67.0..76.0).contains(&ext), "barres sorties à {ext:.1} %");
    }

    #[test]
    fn trop_de_bore_annonce_la_filtration_et_la_quantite() {
        let settings = Settings::default();
        // La même partie si le bore avait continué jusqu'à 2 700 ppm.
        let mut row = JOURNAL[8];
        row[6] = 2700.0;
        let (now, view) = (projection(&row), core(&row));
        let outlook = outlook(&now, row[6], &view, &settings, false);
        let Some(Verdict::Filter { in_min, ppm }) = outlook.verdict else { panic!("{:?}", outlook.verdict) };
        eprintln!("dans {:.1} h, jusqu'à {ppm:.0} ppm", in_min / 60.0);
        assert!(in_min > 60.0, "annoncé à l'avance : {in_min} min");
        assert!((now.rods_at(in_min, row[6], &view) - 80.0).abs() < 1.0);
        // Avec le bore proposé, les barres ne passent plus le seuil, avec de la marge.
        let peak = now.rods_peak(ppm, &view);
        assert!(peak <= 75.0 && peak > 73.0, "{peak:.1}");
        assert!((2400.0..2650.0).contains(&ppm), "{ppm:.0} ppm");

        // Pas d'annonce plus d'un jour de jeu à l'avance ; avec 2 900 ppm, c'est pour bientôt.
        let forecast = Forecast { outlook: Some(outlook), lines: Vec::new(), pace: Some(2.5) };
        assert_eq!(forecast.alert(Some(row[6]), true, &settings), None);
        row[6] = 2900.0;
        let outlook = super::outlook(&projection(&row), row[6], &core(&row), &settings, false);
        let forecast = Forecast { outlook: Some(outlook), ..forecast };
        let (level, message) = forecast.alert(Some(row[6]), true, &settings).expect("annonce");
        assert_eq!(level, Level::Info);
        assert!(message.contains("colonne à ions") && message.contains("20 % d'insertion"), "{message}");
        let (_, message) = forecast.alert(Some(row[6]), false, &settings).expect("annonce");
        assert!(message.contains("AUTO"), "bore sur OFF : {message}");
    }

    #[test]
    fn filtrer_trop_fait_remonter_le_xenon() {
        let settings = Settings::default();
        let row = JOURNAL[8];
        let (now, view) = (projection(&row), core(&row));
        // Moins de bore, plus de xénon à l'équilibre : les barres rentrent d'abord, puis ressortent.
        assert!(now.limits(1500.0).1 > now.limits(2446.7).1 + 5.0);
        assert!(now.rods_peak(1500.0, &view) < now.rods_peak(2446.7, &view) - 10.0);
        assert!(now.rods_peak(300.0, &view) > now.rods_peak(1500.0, &view) + 20.0);
        // 15 % de chaleur en plus : aucune filtration ne garde les barres dans les limites.
        let mut row = row;
        (row[3], row[5]) = (1.15 * row[3], 1.15 * row[5]);
        let outlook = outlook(&projection(&row), row[6], &core(&row), &settings, false);
        assert!(matches!(outlook.verdict, Some(Verdict::LowerPower { .. })), "{:?}", outlook.verdict);
    }

    #[test]
    fn apres_un_arret_le_xenon_passe_par_un_maximum() {
        let settings = Settings::default();
        let mut row = JOURNAL[8];
        (row[3], row[5]) = (0.0, 0.0);
        let outlook = outlook(&projection(&row), row[6], &core(&row), &settings, false);
        let Trend::Peak(peak, at, end) = outlook.trend else { panic!("{:?}", outlook.trend) };
        assert!(peak > row[2] + 1.0 && peak < row[2] + 8.0, "maximum {peak:.1} %");
        assert!((60.0..600.0).contains(&at), "dans {at} min");
        assert!(end < 0.1, "puis plus rien : {end}");
        assert_eq!(outlook.verdict, None);
    }

    #[test]
    fn durees_en_heures_de_jeu_et_en_temps_reel() {
        assert_eq!(span(840.0, Some(2.5)), "≈ 14 h de jeu (35 min réelles)");
        assert_eq!(span(45.0, None), "≈ 45 min de jeu");
        assert_eq!(span(1800.0, Some(10.0)), "≈ 30 h de jeu (5 h 00 réelles)");
        assert_eq!(span(2700.0, Some(2.52)), "≈ 45 h de jeu (1 h 50 réelles)");
        assert_eq!(span(20.0, Some(2.5)), "≈ 20 min de jeu (1 min réelles)");
    }

    #[test]
    fn la_prevision_attend_une_chaleur_stable_puis_se_verifie() {
        let settings = Settings::default();
        let phase = PhaseInfo { phase: Phase::Power, stable: true, ..PhaseInfo::default() };
        let mut forecaster = XenonForecaster::default();
        let start = JOURNAL[4];
        let truth = projection(&start);
        let plant = |minutes: f64, factor: f64| {
            let (iodine, xenon) = truth.at(minutes, start[6]);
            Plant {
                time_stamp: Some((start[0] + minutes).floor()),
                sim_speed: Some(4.0),
                xenon: Some(xenon),
                iodine: Some(iodine),
                iodine_generation: Some(start[3]),
                xenon_generation: Some(truth.xenon_per_iodine(start[6]) * iodine + XENON_PER_FACTOR * factor),
                core_factor: Some(factor),
                boron_ppm: Some(start[6]),
                ..Plant::default()
            }
        };
        let view = core(&start);
        let mut clock = 0.0;
        let mut step = |forecaster: &mut XenonForecaster, factor: f64| {
            clock += 1.0;
            forecaster.update(&plant(clock / 10.0, factor), &view, &settings, &phase, 1.0, clock, Some(10.0)).clone()
        };
        let first = step(&mut forecaster, start[5]);
        assert_eq!(first.outlook, None, "chaleur pas encore moyennée");
        assert!(first.lines[0].1.contains("stable"), "{:?}", first.lines);
        let mut last = first;
        for _ in 0..800 {
            last = step(&mut forecaster, start[5]);
        }
        eprintln!("{:#?}", last.lines);
        assert!((last.outlook.expect("prévision").level() - 58.0).abs() < 2.0);
        assert!(last.lines.iter().any(|(l, v)| l == "Barres prévues" && v.contains("suffiront")));
        let (predicted, measured) = forecaster.checked.expect("contrôle au bout d'une heure de jeu");
        assert!((predicted - measured).abs() < 0.1 && measured > 1.0, "{predicted} / {measured}");
        // La centrale demande moitié moins de chaleur : la moyenne repart, puis la prévision change.
        for _ in 0..100 {
            last = step(&mut forecaster, 0.5 * start[5]);
        }
        assert_eq!(forecaster.checked, None);
        assert!(last.outlook.is_some());
        // Puissance bien plus forte que dans les journaux : pas de prévision, donc pas de fausse alerte.
        let strong = |clock: f64| Plant { iodine_generation: Some(11.0), ..plant(clock / 10.0, 12.0) };
        for t in 902..1100 {
            last = forecaster.update(&strong(f64::from(t)), &view, &settings, &phase, 1.0, f64::from(t), Some(10.0)).clone();
        }
        assert_eq!(last.outlook, None);
        assert!(last.lines[0].1.contains("pas de prévision fiable"), "{:?}", last.lines);
        // Partie rechargée (l'horloge du jeu recule) : tout repart de zéro.
        let earlier = Plant { time_stamp: Some(10.0), ..plant(0.0, start[5]) };
        let forecast = forecaster.update(&earlier, &view, &settings, &phase, 1.0, 2000.0, Some(10.0));
        assert_eq!(forecast.outlook, None);
    }
}
