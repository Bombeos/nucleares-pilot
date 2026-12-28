//! Prévision du xénon : jusqu'où il va monter, dans combien de temps, et si les barres suffiront.
//!
//! Dans le jeu, l'iode et le xénon suivent des lois simples (lues dans son code le 28/12/2026, et
//! retrouvées dans les journaux de l'auteur du 17 au 28/12, de 0,1 à 4,5 de CORE_FACTOR), par minute de
//! jeu, en difficulté Normale ou plus facile :
//!
//! ```text
//! CORE_IODINE_GENERATION = CORE_FACTOR − ppm / 7200
//! iode  : + 0,0352 × CORE_IODINE_GENERATION − 0,00176 × iode     (demi-vie 6,6 h, comme en vrai)
//! CORE_XENON_GENERATION = 0,2466 × (1 − ppm / 10 000) × (iode + 0,738 × CORE_IODINE_GENERATION)
//! xénon : + 0,00556 × CORE_XENON_GENERATION − 0,00126 × xénon    (demi-vie 9,1 h, comme en vrai)
//! ```
//!
//! À chaleur constante, la suite se calcule donc exactement. Le 22/12, à partir des valeurs lues à
//! 17 h 45, ce calcul donne 38,7 % de xénon 18 h de jeu plus tard ; le jeu affichait 38,9 %.
//!
//! **Le meilleur niveau de bore.** Le bore prend de la chaleur (1 − ppm / 3500), mais il fait aussi
//! baisser l'iode et le xénon, qui en prennent bien davantage : à la chaleur qui tient un cœur à 350 °C
//! (CORE_FACTOR 3,5 à 3,8), 732 ppm mènent le xénon vers 75 % et les barres en bout de course en trois
//! jours de jeu ; 1 500 à 1 900 ppm, vers 65 %, et le cœur tient une dizaine de jours, jusqu'à ce que le
//! combustible manque. [`Endurance`] cherche ce niveau : celui avec lequel les barres mettent le plus de
//! temps à arriver en bout de course, à partir de l'iode, du xénon et du combustible du moment (cœur
//! propre ou redémarrage avec du xénon). En dessous, retirer du bore pour rentrer les barres fait remonter
//! le xénon : ce n'est utile qu'à la toute fin. En difficulté Avancée, le bore n'agit pas sur le xénon :
//! le pilote garde les barres dans leur plage idéale, comme avant.
//!
//! La prévision garde la chaleur (moyenne récente) et le bore du moment : elle répond à « où va-t-on
//! si rien ne change ? » et se refait toutes les 10 s. Le modèle du cœur ([`super::core_model`]) la
//! traduit en position des barres. Elle ne commande rien : c'est la carte du bore ([`super::reactor`])
//! qui injecte ou dilue.

use std::collections::VecDeque;

use crate::lang::{Text, text};
use super::Level;
use super::core_model::{Chemistry, CoreView};
use super::phase::{Phase, PhaseInfo};
use super::plant::Plant;
use super::reactor::pos_words;
use super::settings::Settings;

/// Iode : gain par unité de CORE_IODINE_GENERATION et perte, par minute de jeu.
const IODINE_GAIN: f64 = 0.0352;
const IODINE_DECAY: f64 = std::f64::consts::LN_2 / 394.2;
/// Xénon : gain par unité de CORE_XENON_GENERATION et perte, par minute de jeu.
const XENON_GAIN: f64 = 0.00556;
const XENON_DECAY: f64 = std::f64::consts::LN_2 / 548.4;
/// CORE_IODINE_GENERATION par unité de CORE_FACTOR, si le jeu ne la donne pas.
const IODINE_PER_FACTOR: f64 = 0.92;
/// CORE_XENON_GENERATION par % d'iode sans bore, et ce que vaut une unité de CORE_IODINE_GENERATION en
/// % d'iode (le xénon que le cœur fait directement).
const XENON_PER_IODINE: f64 = 0.2466;
const XENON_DIRECT: f64 = 0.738;
/// Bore qui retire une unité de CORE_IODINE_GENERATION, et qui retirerait tout le xénon produit (ppm) ;
/// le jeu n'en retire jamais plus de la moitié. Sans effet en difficulté Avancée.
const IODINE_BORON_PPM: f64 = 7200.0;
const XENON_BORON_PPM: f64 = 10_000.0;
const XENON_BORON_FLOOR: f64 = 0.5;
/// Combustible brûlé par une cellule en service (% par minute de jeu), quelle que soit la puissance.
const FUEL_BURN: f64 = 0.002;
/// Chaleur qui tient le cœur à sa température (CORE_FACTOR par °C au-dessus de 20 °C), avant de l'avoir
/// mesurée : le cœur perd 1 % de cet écart à chaque cycle, ce qui compte bien plus que la vapeur.
const HEAT_PER_DEGREE: f64 = 0.0108;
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
/// Recherche du meilleur bore : durée et pas de calcul (min de jeu), pas du bore (ppm), et intervalle
/// entre deux recherches (s, horloge du pilote).
const LONGEST_MIN: f64 = 40.0 * 1440.0;
const LONGEST_STEP_MIN: f64 = 120.0;
const LONGEST_PPM_STEP: f64 = 100.0;
const LONGEST_EVERY_S: f64 = 60.0;
/// Le maximum est plat : le pilote prend le bore le plus proche qui donne au moins cette part de la durée.
const LONGEST_SHARE: f64 = 0.985;
/// Pas de bore ajouté s'il amène les barres au-delà de cette position tout de suite (% d'extraction).
const ADD_LIMIT: f64 = 75.0;
/// Une correction du bore commence si elle fait gagner au moins cette part de la durée, et ce temps (min
/// de jeu) ; elle s'arrête quand il reste moins que [`SMALL_GAIN`] à gagner ou à [`AT_GOAL`] ppm du but.
const WORTH_GAIN: f64 = 0.03;
const WORTH_MIN: f64 = 120.0;
const SMALL_GAIN: f64 = 0.005;
/// … et cette part pour revenir en arrière (retirer du bore après en avoir ajouté, ou l'inverse).
const REVERSE_GAIN: f64 = 0.1;
const AT_GOAL: f64 = 15.0;
/// Le bore n'est corrigé qu'avec une chaleur moyennée sur ce temps (s, horloge du pilote) : juste après
/// une prise de charge, elle n'est pas encore celle qui va durer.
const GOAL_AFTER_S: f64 = 300.0;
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
    /// CORE_IODINE_GENERATION, et le bore (ppm) auquel elle a été lue.
    iodine_gen: f64,
    ppm: f64,
    /// CORE_FACTOR.
    heat: f64,
    /// Production de xénon lue dans le jeu, rapportée à la loi (1 dans les parties de l'auteur).
    ratio: f64,
    advanced: bool,
}

impl Projection {
    /// CORE_IODINE_GENERATION à la même chaleur, avec ce bore.
    fn iodine_gen(&self, ppm: f64) -> f64 {
        if self.advanced { self.iodine_gen } else { (self.iodine_gen + (self.ppm - ppm) / IODINE_BORON_PPM).max(0.0) }
    }

    /// CORE_XENON_GENERATION par % d'iode, avec ce bore.
    fn xenon_per_iodine(&self, ppm: f64) -> f64 {
        let boron = if self.advanced { 1.0 } else { (1.0 - ppm / XENON_BORON_PPM).max(XENON_BORON_FLOOR) };
        self.ratio * XENON_PER_IODINE * boron
    }

    /// Iode et xénon à l'équilibre (%).
    fn limits(&self, ppm: f64) -> (f64, f64) {
        let generation = self.iodine_gen(ppm);
        let iodine = IODINE_GAIN / IODINE_DECAY * generation;
        (iodine, XENON_GAIN / XENON_DECAY * self.xenon_per_iodine(ppm) * (iodine + XENON_DIRECT * generation))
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

    /// Position des barres (% d'extraction, 100 au plus) qui tiendrait la même chaleur dans `minutes`,
    /// avec le combustible qui restera.
    fn rods_at(&self, minutes: f64, ppm: f64, core: &CoreView) -> f64 {
        let (iodine, xenon) = self.at(minutes, ppm);
        let chem = Chemistry { ppm, xenon, iodine, advanced: self.advanced }.factor();
        core.curve.burnt(FUEL_BURN * minutes).extraction_for(self.heat, chem.max(1e-6)).min(100.0)
    }

    /// Temps avant que les barres passent `limit` (% d'extraction) avec ce bore (min de jeu).
    fn lasts(&self, ppm: f64, limit: f64, core: &CoreView) -> f64 {
        let mut before = self.rods_at(0.0, ppm, core);
        if before >= limit {
            return 0.0;
        }
        let steps = (LONGEST_MIN / LONGEST_STEP_MIN) as u32;
        for step in 1..=steps {
            let at = f64::from(step) * LONGEST_STEP_MIN;
            let rods = self.rods_at(at, ppm, core);
            if rods >= limit {
                return at - LONGEST_STEP_MIN * (rods - limit) / (rods - before).max(1e-9);
            }
            before = rods;
        }
        LONGEST_MIN
    }

    /// Le bore qui fait tenir le cœur le plus longtemps, à partir de `ppm` (voir [`Endurance`]).
    fn longest(&self, ppm: f64, core: &CoreView, settings: &Settings) -> Endurance {
        let limit = settings.rods.max_extraction;
        let max = settings.boron.max_ppm.max(0.0);
        let now = self.lasts(ppm, limit, core);
        let tried: Vec<(f64, f64)> = (0..=(max / LONGEST_PPM_STEP) as u32)
            .map(|i| f64::from(i) * LONGEST_PPM_STEP)
            .filter(|&p| p <= ppm || self.rods_at(0.0, p, core) <= ADD_LIMIT)
            .map(|p| (p, self.lasts(p, limit, core)))
            .collect();
        let best = tried.iter().map(|t| t.1).fold(now, f64::max);
        let (target, best) = tried
            .into_iter()
            .filter(|t| t.1 >= LONGEST_SHARE * best && t.1 > now)
            .min_by(|a, b| (a.0 - ppm).abs().total_cmp(&(b.0 - ppm).abs()))
            .unwrap_or((ppm, now));
        Endurance { ppm: target, best, now }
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

/// Combien de temps le cœur tient sa chaleur avant que les barres arrivent en bout de course.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Endurance {
    /// Le bore qui le fait tenir le plus longtemps (ppm), et ce temps (min de jeu).
    pub ppm: f64,
    pub best: f64,
    /// Avec le bore du moment (min de jeu).
    pub now: f64,
}

impl Endurance {
    /// Changer le bore fait gagner au moins cette part de la durée, et `minutes` de jeu.
    fn gains(&self, share: f64, minutes: f64) -> bool {
        self.best > (1.0 + share) * self.now + minutes
    }
}

/// Les barres suffiront-elles à compenser le xénon, au bore actuel ?
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// Oui : position la plus sortie à venir (% d'extraction).
    RodsEnough(f64),
    /// Non : elles passent le seuil de dilution dans ce temps (min de jeu) ; bore visé (ppm).
    Filter { in_min: f64, ppm: f64 },
    /// Non, et filtrer n'y suffirait pas : elles passent le seuil dans ce temps (min).
    TooMuch { in_min: f64 },
    /// Le pilote choisit le niveau de bore : le temps que le cœur tient.
    Lasts(Endurance),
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

/// `filtering` : une filtration est déjà annoncée (hystérésis). `endurance` : le pilote choisit le niveau
/// de bore, les barres vont où il faut jusqu'au bout de leur course.
fn outlook(
    now: &Projection,
    ppm: f64,
    core: &CoreView,
    settings: &Settings,
    filtering: bool,
    endurance: Option<Endurance>,
) -> Outlook {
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
        if let Some(endurance) = endurance {
            return Verdict::Lasts(endurance);
        }
        let Some(in_min) = times().find(|t| now.rods_at(*t, ppm, core) > limit) else {
            return Verdict::RodsEnough(now.rods_peak(ppm, core));
        };
        // À mi-chemin entre la plage idéale et le seuil : de la marge, sans filtrer pour rien.
        match now.best_filtration(ppm, 0.5 * (b.band_high + b.too_withdrawn), core) {
            (target, peak) if peak <= limit => Verdict::Filter { in_min, ppm: target },
            _ => Verdict::TooMuch { in_min },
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

/// Le niveau de bore choisi par le pilote.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BoronGoal {
    /// Bore à atteindre en puissance (ppm) ; `None` : le bore du moment convient, ou la chaleur du cœur
    /// n'est pas encore connue.
    pub goal: Option<f64>,
    /// Dose à préparer à l'arrêt, pour le démarrage suivant (ppm).
    pub dose: Option<f64>,
}

/// Ce que le pilote affiche et annonce, refait toutes les [`REFRESH_S`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Forecast {
    pub outlook: Option<Outlook>,
    /// Lignes de la carte du bore.
    pub lines: Vec<(Text, Text)>,
    /// Le pilote choisit le niveau de bore : ce qu'il en fait. `None` : barres gardées dans leur plage
    /// idéale (difficulté Avancée, réglage décoché, chimie du jeu absente).
    pub boron: Option<BoronGoal>,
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
                             à ≈ {target:.0} ppm : allume d'avance la pompe du filtre au bore et ouvre les vannes de la colonne à ions (salle chimie)"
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
            Verdict::TooMuch { in_min } => (in_min <= ANNOUNCE_MIN).then(|| {
                (
                    Level::Warning,
                    text!(
                        "Xénon : les barres passeront le seuil de dilution ({limit}) {}, et d'après la prévision filtrer le bore n'y \
                         suffira pas : baisse la température visée du cœur de quelques degrés, et {}",
                        self.when(in_min),
                        way_out()
                    ),
                )
            }),
            Verdict::Lasts(e) => {
                let from = ppm.map_or(Text::default(), |p| text!(" de {p:.0}"));
                let when = self.when(e.now);
                if !boron_active && e.now <= ANNOUNCE_MIN && e.gains(WORTH_GAIN, WORTH_MIN) {
                    let level = if e.now <= URGENT_MIN { Level::Warning } else { Level::Info };
                    let (ppm, longer) = (e.ppm, span(e.best, self.pace));
                    return Some((
                        level,
                        text!(
                            "Xénon : les barres seront en bout de course {when}. Amener le bore{from} à ≈ {ppm:.0} ppm ferait tenir le \
                             cœur {longer} : remets la carte Bore sur AUTO, ou fais-le à la main"
                        ),
                    ));
                }
                let left = if boron_active { e.best } else { e.now };
                (left <= ANNOUNCE_MIN).then(|| {
                    (
                        Level::Warning,
                        text!(
                            "Xénon : les barres seront en bout de course {}, même avec le meilleur niveau de bore : {}",
                            self.when(left),
                            way_out()
                        ),
                    )
                })
            }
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
            Some(Verdict::TooMuch { in_min }) => {
                text!("{} {}, et filtrer n'y suffirait pas : {}", pos_words(limit, inserted_100), self.when(in_min), way_out())
            }
            Some(Verdict::Lasts(e)) => {
                if e.gains(WORTH_GAIN, WORTH_MIN) {
                    let (ppm, longer) = (e.ppm, span(e.best, self.pace));
                    self.lines.push((text!("Meilleur niveau de bore"), text!("{from}≈ {ppm:.0} ppm : le cœur tiendrait {longer}")));
                } else {
                    self.lines.push((text!("Meilleur niveau de bore"), text!("celui du moment : aucun autre ne ferait tenir le cœur plus longtemps")));
                }
                if e.now <= 0.0 {
                    text!("en bout de course dès maintenant avec ce bore")
                } else if e.now >= LONGEST_MIN {
                    text!("elles suffiront plus de {:.0} jours de jeu", LONGEST_MIN / 1440.0)
                } else {
                    text!("en bout de course dans {} avec ce bore", span(e.now, self.pace))
                }
            }
        };
        self.lines.push((text!("Barres prévues"), text));
    }
}

/// Ce qui rend de la marge quand ni les barres ni le bore n'en ont plus. Réparer le cœur (maintenance)
/// remet l'iode et le xénon à zéro dans le code du jeu ; à l'arrêt, le xénon baisse de moitié en 9 h.
fn way_out() -> Text {
    text!(
        "prévois un arrêt. Une cellule de combustible neuve rend de la marge, et réparer le cœur (maintenance) remet l'iode et le \
         xénon à zéro"
    )
}

/// Un pourcentage de xénon : une décimale sous 10 %.
fn percent(x: f64) -> Text {
    if x < 10.0 { text!("≈ {x:.1} %") } else { text!("≈ {x:.0} %") }
}

/// Une durée de jeu, avec sa durée réelle à la vitesse actuelle : « ≈ 14 h de jeu (35 min réelles) ».
/// La durée réelle est arrondie (5 min, puis 10 min) : elle dépend d'une mesure qui varie un peu.
fn span(minutes: f64, pace: Option<f64>) -> Text {
    let game = if minutes < 90.0 {
        text!("≈ {:.0} min de jeu", minutes.max(1.0))
    } else if minutes < 96.0 * 60.0 {
        text!("≈ {:.0} h de jeu", minutes / 60.0)
    } else {
        text!("≈ {:.0} jours de jeu", minutes / 1440.0)
    };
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
    /// Meilleur niveau de bore, et quand il a été cherché (horloge du pilote).
    endurance: Option<Endurance>,
    searched: Option<f64>,
    /// Ce que le pilote fait du bore, gardé tant que la correction n'est pas finie.
    goal: BoronGoal,
    /// Sens de la dernière correction : bore ajouté, ou retiré.
    adding: Option<bool>,
    /// Dernière chaleur tenue en puissance (CORE_FACTOR) : celle du démarrage suivant.
    usual_heat: Option<f64>,
}

impl XenonForecaster {
    /// Repart de zéro. La dose du démarrage et la dernière chaleur tenue restent : elles servent encore.
    fn restart(&mut self) {
        let goal = BoronGoal { goal: None, ..self.goal };
        *self = Self { last_stamp: self.last_stamp, usual_heat: self.usual_heat, adding: self.adding, goal, ..Self::default() };
    }

    /// Cherche le meilleur niveau de bore, puis décide s'il vaut la peine d'en changer.
    fn search(&mut self, now: &Projection, ppm: f64, stopped: bool, core: &CoreView, settings: &Settings, clock: f64) {
        if self.endurance.is_some() && self.searched.is_some_and(|t| (0.0..LONGEST_EVERY_S).contains(&(clock - t))) {
            return;
        }
        self.searched = Some(clock);
        let e = now.longest(ppm, core, settings);
        self.endurance = Some(e);
        if stopped {
            // La dose ne change que pour un vrai gain : elle ne suit pas chaque % de xénon.
            let limit = settings.rods.max_extraction;
            if self.goal.dose.is_none_or(|dose| e.best > (1.0 + WORTH_GAIN) * now.lasts(dose, limit, core) + WORTH_MIN) {
                self.goal.dose = Some(e.ppm);
            }
            self.goal.goal = None;
            return;
        }
        if self.averaged_s < GOAL_AFTER_S {
            return; // La correction en cours continue vers son but.
        }
        let adding = e.ppm > ppm;
        let reversed = self.adding.is_some_and(|before| before != adding);
        self.goal.goal = match self.goal.goal {
            _ if reversed && !e.gains(REVERSE_GAIN, WORTH_MIN) => None,
            None if !e.gains(WORTH_GAIN, WORTH_MIN) => None,
            Some(_) if !e.gains(SMALL_GAIN, 0.0) => None,
            _ => Some(e.ppm),
        };
        if self.goal.goal.is_some() {
            self.adding = Some(adding);
        }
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
        // Le pilote choisit le bore quand la chimie du jeu est là et que le bore y agit sur le xénon.
        let chooses = settings.boron.auto_level && !core.chemistry.advanced && plant.iodine_generation.is_some();
        // But atteint : la correction s'arrête sans attendre la recherche suivante.
        if self.goal.goal.zip(plant.boron_ppm).is_some_and(|(goal, ppm)| (goal - ppm).abs() <= AT_GOAL) {
            self.goal.goal = None;
        }
        let stopped = phase.phase == Phase::Shutdown;
        match (phase.phase, plant.core_factor) {
            (Phase::Power, Some(factor)) => self.average(factor, plant.iodine_generation, dt),
            // Barres enfoncées à fond : plus de production, le xénon vient de l'iode qui reste.
            (Phase::Shutdown, _) if self.heat > 0.0 => self.restart(),
            (Phase::Shutdown, _) => {}
            _ => self.restart(),
        }
        // Chaleur du démarrage suivant : la dernière tenue, sinon celle qui tient la température visée.
        let next_heat = self.usual_heat.unwrap_or(HEAT_PER_DEGREE * (settings.rods.target_temp - 20.0).max(0.0));
        // Au-delà des puissances mesurées, pas de prévision, donc pas de meilleur niveau : le bore garde
        // les barres dans leur plage idéale.
        let strong = if stopped { next_heat > MEASURED_IODINE_GEN } else { self.averaged_s >= HEAT_MIN_S && self.iodine_gen > MEASURED_IODINE_GEN };
        if strong {
            self.goal = BoronGoal::default();
        }
        let chooses = chooses && !strong;
        self.forecast.boron = chooses.then_some(self.goal);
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
        self.forecast = Forecast { pace, boron: chooses.then_some(self.goal), ..Forecast::default() };
        let ppm = core.chemistry.ppm;
        if chooses && stopped {
            // Le démarrage suivant : l'iode et le xénon du moment, à la chaleur que le cœur demandera.
            let start = Projection {
                iodine,
                xenon,
                iodine_gen: (next_heat - ppm / IODINE_BORON_PPM).max(0.0),
                ppm,
                heat: next_heat,
                ratio: 1.0,
                advanced: false,
            };
            self.search(&start, ppm, true, core, settings, clock);
            self.forecast.boron = Some(self.goal);
        }
        if stopped && xenon < 1.0 && iodine < 1.0 {
            return &self.forecast; // Cœur neuf ou reposé : rien à prévoir.
        }
        if !ready {
            self.forecast.lines.push((text!("Xénon prévu"), text!("calculé dès que la chaleur du cœur est stable")));
            return &self.forecast;
        }
        if !stopped {
            self.usual_heat = Some(self.heat);
        }
        if self.iodine_gen > MEASURED_IODINE_GEN {
            let text = text!("pas de prévision fiable à cette puissance : plus forte que dans tous les journaux qui ont servi à la calculer");
            self.forecast.lines.push((text!("Xénon prévu"), text.into()));
            return &self.forecast;
        }
        let mut now = Projection {
            iodine,
            xenon,
            iodine_gen: self.iodine_gen,
            ppm,
            heat: self.heat,
            ratio: 1.0,
            advanced: core.chemistry.advanced,
        };
        if let Some(generation) = plant.xenon_generation
            && iodine >= RATIO_MIN_IODINE
        {
            let ratio = generation / (now.xenon_per_iodine(ppm) * (iodine + XENON_DIRECT * self.iodine_gen)).max(1e-6);
            if ratio.is_finite() {
                now.ratio = ratio.clamp(0.5, 2.0);
            }
        }
        if chooses && !stopped {
            self.search(&now, ppm, false, core, settings, clock);
            self.forecast.boron = Some(self.goal);
        }
        let endurance = self.endurance.filter(|_| chooses);
        let outlook = outlook(&now, ppm, core, settings, filtering, endurance);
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
        Projection { iodine: row[1], xenon: row[2], iodine_gen: row[3], ppm: row[6], heat: row[5], ratio: 1.0, advanced: false }
    }

    /// Le modèle du cœur de l'auteur le 22/12 (data/modele_coeur.json), à la chimie de la ligne.
    fn core(row: &[f64; 8]) -> CoreView {
        let chemistry = Chemistry { ppm: row[6], xenon: row[2], iodine: row[1], advanced: false };
        CoreView::single(3.749, 0.9809, chemistry, Some(row[5]))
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
            let generation = now.xenon_per_iodine(row[6]) * (row[1] + XENON_DIRECT * row[3]);
            assert!((generation - row[4]).abs() < 0.05, "{generation:.3} pour {:.3}", row[4]);
        }
    }

    #[test]
    fn ou_va_la_partie_du_22_12() {
        let settings = Settings::default();
        let last = &JOURNAL[8];
        let outlook = outlook(&projection(last), last[6], &core(last), &settings, false, None);
        eprintln!("{outlook:?}");
        let Trend::Rising(level, minutes) = outlook.trend else { panic!("{:?}", outlook.trend) };
        assert!((56.0..60.0).contains(&level), "xénon vers {level:.1} %");
        assert!((20.0..40.0).contains(&(minutes / 60.0)), "dans {:.0} h", minutes / 60.0);
        // Sans le combustible qui brûle, les barres suffiraient (77 % de sortie) ; avec lui, elles passent le
        // seuil au bout de près de trois jours de jeu : trop loin pour l'annoncer.
        let Some(Verdict::Filter { in_min, .. }) = outlook.verdict else { panic!("{:?}", outlook.verdict) };
        assert!(in_min > 48.0 * 60.0, "seuil passé dans {:.0} h", in_min / 60.0);
        assert!(in_min > ANNOUNCE_MIN);
    }

    #[test]
    fn trop_de_bore_annonce_la_filtration_et_la_quantite() {
        let settings = Settings::default();
        // La même partie si le bore avait continué jusqu'à 2 700 ppm.
        let mut row = JOURNAL[8];
        row[6] = 2700.0;
        let (now, view) = (projection(&row), core(&row));
        let outlook = outlook(&now, row[6], &view, &settings, false, None);
        let Some(Verdict::Filter { in_min, ppm }) = outlook.verdict else { panic!("{:?}", outlook.verdict) };
        eprintln!("dans {:.1} h, jusqu'à {ppm:.0} ppm", in_min / 60.0);
        assert!(in_min > 60.0, "annoncé à l'avance : {in_min} min");
        assert!((now.rods_at(in_min, row[6], &view) - 80.0).abs() < 1.0);
        // Avec le bore proposé, les barres ne passent plus le seuil, avec de la marge.
        let peak = now.rods_peak(ppm, &view);
        assert!(peak < 76.0 && peak > 73.0, "{peak:.1}");
        assert!((1800.0..2300.0).contains(&ppm), "{ppm:.0} ppm");

        // Pas d'annonce plus d'un jour de jeu à l'avance ; avec 2 900 ppm, c'est pour bientôt.
        let forecast = Forecast { outlook: Some(outlook), lines: Vec::new(), boron: None, pace: Some(2.5) };
        assert_eq!(forecast.alert(Some(row[6]), true, &settings), None);
        row[6] = 2900.0;
        let outlook = super::outlook(&projection(&row), row[6], &core(&row), &settings, false, None);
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
        assert!(now.rods_peak(1500.0, &view) < now.rods_peak(2446.7, &view) - 3.0);
        assert!(now.rods_peak(300.0, &view) > now.rods_peak(1500.0, &view) + 20.0);
        // 15 % de chaleur en plus : aucune filtration ne garde les barres dans les limites.
        let mut row = row;
        (row[3], row[5]) = (1.15 * row[3], 1.15 * row[5]);
        let outlook = outlook(&projection(&row), row[6], &core(&row), &settings, false, None);
        assert!(matches!(outlook.verdict, Some(Verdict::TooMuch { .. })), "{:?}", outlook.verdict);
    }

    /// La partie de l'auteur du 28/12/2026, dix jours de jeu après l'allumage : 1 520 ppm, combustible à
    /// 83,4 %, cœur à 350 °C.
    fn partie_28_12(ppm: f64, iodine: f64, xenon: f64, heat: f64) -> (Projection, CoreView) {
        let now = Projection { iodine, xenon, iodine_gen: heat - ppm / IODINE_BORON_PPM, ppm, heat, ratio: 1.0, advanced: false };
        let chemistry = Chemistry { ppm, xenon, iodine, advanced: false };
        (now, CoreView::single(3.54, 1.02, chemistry, Some(heat)))
    }

    #[test]
    fn le_niveau_de_bore_qui_fait_tenir_le_plus_longtemps() {
        let settings = Settings::default();
        // Cœur propre à 732 ppm, comme au dernier allumage : il manque du bore, et beaucoup de temps.
        let (now, view) = partie_28_12(732.0, 0.0, 0.0, 3.65);
        let clean = now.longest(732.0, &view, &settings);
        eprintln!("cœur propre : {clean:?}");
        assert!((1400.0..2100.0).contains(&clean.ppm), "{:.0} ppm", clean.ppm);
        assert!(clean.best > 1.5 * clean.now && clean.gains(WORTH_GAIN, WORTH_MIN));
        // Avec du xénon encore présent : pas plus que ce que les barres peuvent compenser tout de suite.
        let (now, view) = partie_28_12(732.0, 40.0, 72.0, 3.65);
        let poisoned = now.longest(732.0, &view, &settings);
        eprintln!("avec du xénon : {poisoned:?}, barres à {:.1} %", now.rods_at(0.0, poisoned.ppm, &view));
        assert!(poisoned.ppm > 732.0 && poisoned.best > poisoned.now);
        assert!(now.rods_at(0.0, poisoned.ppm, &view) <= ADD_LIMIT);
        // Trop de bore : on en retire, sans descendre jusqu'à l'ancienne dose.
        let (now, view) = partie_28_12(3000.0, 60.0, 50.0, 3.65);
        let much = now.longest(3000.0, &view, &settings);
        eprintln!("3 000 ppm : {much:?}");
        assert!((1500.0..2800.0).contains(&much.ppm), "{:.0} ppm", much.ppm);
        // Moins de chaleur : le cœur tient bien plus longtemps.
        let (cool, view) = partie_28_12(1520.0, 70.0, 66.0, 3.45);
        let (hot, _) = partie_28_12(1520.0, 70.0, 66.0, 3.82);
        let (cool, hot) = (cool.longest(1520.0, &view, &settings), hot.longest(1520.0, &view, &settings));
        eprintln!("3,45 : {cool:?} ; 3,82 : {hot:?}");
        assert!(cool.best > 1.5 * hot.best);
    }

    #[test]
    fn dose_du_demarrage_puis_correction_en_puissance() {
        let mut settings = Settings::default();
        let phase = |phase| PhaseInfo { phase, stable: true, ..PhaseInfo::default() };
        let plant = |ppm: f64, iodine: f64, xenon: f64, factor: f64| Plant {
            sim_speed: Some(1.0),
            xenon: Some(xenon),
            iodine: Some(iodine),
            iodine_generation: Some((factor - ppm / IODINE_BORON_PPM).max(0.0)),
            core_factor: Some(factor),
            boron_ppm: Some(ppm),
            ..Plant::default()
        };
        let mut forecaster = XenonForecaster::default();
        let (_, view) = partie_28_12(20.0, 0.0, 0.0, 0.0);
        let forecast = forecaster.update(&plant(20.0, 0.0, 0.0, 0.0), &view, &settings, &phase(Phase::Shutdown), 1.0, 1.0, None);
        let dose = forecast.boron.and_then(|b| b.dose).expect("dose choisie, cœur propre");
        assert!((1200.0..2200.0).contains(&dose), "{dose:.0} ppm");
        // En puissance, à 732 ppm : le but attend une chaleur bien moyennée, puis disparaît une fois atteint.
        let (_, view) = partie_28_12(732.0, 20.0, 5.0, 3.6);
        let mut at = |clock: f64, ppm: f64| {
            *forecaster.update(&plant(ppm, 20.0, 5.0, 3.6), &view, &settings, &phase(Phase::Power), 1.0, clock, None).boron.as_ref().unwrap()
        };
        for t in 2..200 {
            assert_eq!(at(f64::from(t), 732.0).goal, None);
        }
        for t in 200..400 {
            at(f64::from(t), 732.0);
        }
        let goal = at(400.0, 732.0).goal.expect("il manque du bore");
        assert!((1200.0..2200.0).contains(&goal), "{goal:.0} ppm");
        assert_eq!(at(401.0, goal - 5.0).goal, None);
        // Réglage décoché, ou difficulté Avancée : le bore suit la position des barres, comme avant.
        settings.boron.auto_level = false;
        let forecast = forecaster.update(&plant(732.0, 20.0, 5.0, 3.6), &view, &settings, &phase(Phase::Power), 1.0, 402.0, None);
        assert_eq!(forecast.boron, None);
        settings.boron.auto_level = true;
        let mut advanced = view.clone();
        advanced.chemistry.advanced = true;
        let forecast = forecaster.update(&plant(732.0, 20.0, 5.0, 3.6), &advanced, &settings, &phase(Phase::Power), 1.0, 403.0, None);
        assert_eq!(forecast.boron, None);
    }

    #[test]
    fn l_alerte_ne_demande_plus_de_baisser_la_puissance() {
        let settings = Settings::default();
        let forecast = |best: f64, now: f64| Forecast {
            outlook: Some(Outlook { trend: Trend::Steady(66.0), verdict: Some(Verdict::Lasts(Endurance { ppm: 1600.0, best, now })) }),
            ..Forecast::default()
        };
        assert_eq!(forecast(9000.0, 9000.0).alert(Some(1500.0), true, &settings), None);
        // Le pilote s'en occupe : rien à dire tant que son bore suffit.
        assert_eq!(forecast(9000.0, 600.0).alert(Some(700.0), true, &settings), None);
        let (_, message) = forecast(9000.0, 600.0).alert(Some(700.0), false, &settings).expect("bore sur OFF");
        assert!(message.contains("1600 ppm") && message.contains("AUTO"), "{message}");
        let (level, message) = forecast(600.0, 600.0).alert(Some(1600.0), true, &settings).expect("fin proche");
        assert_eq!(level, Level::Warning);
        assert!(message.contains("prévois un arrêt") && !message.contains("puissance"), "{message}");
    }

    #[test]
    fn apres_un_arret_le_xenon_passe_par_un_maximum() {
        let settings = Settings::default();
        let mut row = JOURNAL[8];
        (row[3], row[5]) = (0.0, 0.0);
        let outlook = outlook(&projection(&row), row[6], &core(&row), &settings, false, None);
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
                xenon_generation: Some(truth.xenon_per_iodine(start[6]) * (iodine + XENON_DIRECT * start[3])),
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
        assert!(last.lines.iter().any(|(l, _)| l == "Meilleur niveau de bore"));
        assert!(last.lines.iter().any(|(l, v)| l == "Barres prévues" && v.contains("avec ce bore")));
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
        assert_eq!(last.boron, None, "le bore garde alors les barres dans leur plage idéale");
        // Partie rechargée (l'horloge du jeu recule) : tout repart de zéro.
        let earlier = Plant { time_stamp: Some(10.0), ..plant(0.0, start[5]) };
        let forecast = forecaster.update(&earlier, &view, &settings, &phase, 1.0, 2000.0, Some(10.0));
        assert_eq!(forecast.outlook, None);
    }
}
