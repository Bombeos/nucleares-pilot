//! Cœur qui reste allumé barres enfoncées à fond : le bore finit l'arrêt.
//!
//! Des barres usées absorbent moins qu'une cellule neuve n'émet (partie de l'auteur du 29/12/2026 : 99
//! particules sur 100). Barres à 100 %, le cœur chauffe donc encore un peu et se pose vers 60 °C, au-dessus de
//! la limite « froid » du jeu (55 °C) : la mise à l'arrêt ne se terminait qu'une fois la cellule assez usée,
//! des heures de jeu plus tard. Une cellule sans barres, ou un banc resté sorti, donne la même chose en pire.
//!
//! La chaleur (CORE_FACTOR) est proportionnelle à 3500 − ppm. Pendant la mise à l'arrêt, le pilote ajoute
//! juste assez de bore pour que le cœur passe sous la limite et y reste. Il se règle sur la chaleur que le jeu
//! affiche, pas sur un calcul : le pH, le xénon et le nombre de cellules sont donc comptés tout seuls. Une fois
//! l'arrêt fini, il garde le cœur froid : le xénon qui disparaît le ferait remonter.
//!
//! Le pilote ne dose que pour finir un arrêt qu'il conduit. Ailleurs (cellule neuve descendue avant un
//! démarrage, SCRAM, cœur ou bore sur OFF), il prévient seulement : retirer du bore est bien plus long que d'en
//! mettre.

use super::core_model::{BORON_WORTH_PPM, LIT};
use super::phase::{Phase, PhaseInfo, SHUTDOWN_EXTRACTION};
use super::plant::Plant;
use super::settings::{Settings, Subsystem};
use super::{CoreProgram, Ctx, DriftWatch, Level};
use crate::lang::{Text, text};

/// Écart avec l'air où une unité de CORE_FACTOR mène le cœur en difficulté Normale : +0,93 °C par cycle de
/// fission, pour 1 % de l'écart perdu.
const DEGREES_PER_FACTOR: f64 = 93.0;
/// Le cœur est visé à cette part du chemin entre l'air et la limite « froid ».
const SHARE: f64 = 0.75;
/// Température de l'air si le jeu ne la donne pas (°C).
const AMBIENT_C: f64 = 20.0;
/// Le cœur doit rester allumé ce temps (s de jeu) pour être signalé et pour que le bore s'en mêle.
const SEEN_S: f64 = 15.0;
/// Le dosage reprend quand la chaleur dépasse son but de cette part.
const RESUME: f64 = 1.05;
/// La température est jugée sur ce qu'elle a changé en ce temps (s de jeu) : une lecture faussée n'y fait rien.
const WINDOW_S: f64 = 120.0;
/// La chaleur est au but, le cœur est encore chaud et a perdu moins que cela (°C) : les GV lui rendent la leur, ou
/// il perd peu (difficulté Avancée). Le but baisse d'une marche.
const STALLED: f64 = 1.2;
const STALL_STEP: f64 = 0.8;
/// Froid, et ne s'est pas réchauffé de plus que cela (°C) : il le restera.
const SETTLED: f64 = 0.25;

/// Ce qui est fait d'un cœur encore allumé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Care {
    /// Le pilote ajoute du bore.
    Dosing,
    /// Assez peu allumé pour rester froid.
    Held,
    /// Au joueur d'agir : les alertes disent quoi.
    Player,
}

/// Cœur encore allumé barres enfoncées à fond.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StillLit {
    /// CORE_FACTOR lu, et le plus haut avec lequel le cœur reste froid.
    pub factor: f64,
    pub goal: f64,
    /// Bore qui y mènerait (ppm) ; `None` si la concentration n'est pas lue.
    pub ppm_goal: Option<f64>,
    pub care: Care,
}

/// Ce que la température du cœur a changé pendant la dernière [`WINDOW_S`].
#[derive(Debug, Default)]
struct Window {
    start: Option<(f64, f64)>,
    change: Option<f64>,
}

impl Window {
    fn update(&mut self, temp: Option<f64>, clock: f64) {
        let Some(temp) = temp else { return };
        let (since, from) = *self.start.get_or_insert((clock, temp));
        if clock - since >= WINDOW_S {
            *self = Self { start: Some((clock, temp)), change: Some(temp - from) };
        }
    }
}

#[derive(Debug, Default)]
pub struct Quench {
    /// Chaleur à ne pas dépasser (CORE_FACTOR), une fois le cœur vu allumé.
    goal: Option<f64>,
    /// La chaleur la dépasse.
    over: bool,
    seen: DriftWatch,
    confirmed: bool,
    /// Repart quand la chaleur passe son but, dans un sens ou dans l'autre.
    window: Window,
    stays_cold: bool,
    /// Le pilote conduit cet arrêt, ou l'a fini et garde le cœur froid.
    led: bool,
    state: Option<StillLit>,
}

/// Chaleur avec laquelle le cœur se pose sous la limite « froid ».
fn heat_goal(p: &Plant) -> f64 {
    let ambient = p.ambient_temp.unwrap_or(AMBIENT_C);
    (SHARE * (p.cold_temp() - ambient) / DEGREES_PER_FACTOR).max(LIT)
}

/// Toutes les barres du cœur sont là et enfoncées : s'il est allumé, c'est qu'elles sont usées.
fn rods_all_in(p: &Plant) -> bool {
    p.active_cells().all(|i| !p.cell_without_rods(i) && p.rod_banks[i].position.is_none_or(|x| x <= SHUTDOWN_EXTRACTION))
}

impl Quench {
    /// Une lecture, avant que le programme du cœur ne décide.
    pub fn measure(&mut self, ctx: &Ctx, phase: &PhaseInfo) {
        let Some(factor) = ctx.core.factor.filter(|f| *f > LIT && phase.phase == Phase::Shutdown) else {
            *self = Self::default();
            return;
        };
        let p = ctx.plant;
        self.confirmed = self.seen.check(true, ctx.clock, SEEN_S);
        let mut goal = self.goal.unwrap_or_else(|| heat_goal(p));
        self.window.update(p.core_temp, ctx.clock);
        let hot = p.core_temp.is_some_and(|t| t >= p.cold_temp());
        if self.led && hot && !self.over && self.window.change.is_some_and(|change| change > -STALLED) {
            goal = (STALL_STEP * goal).max(LIT);
            self.window = Window::default();
        }
        self.goal = Some(goal);
        let over = factor > if self.over { goal } else { RESUME * goal };
        if over != self.over {
            self.over = over;
            self.window = Window::default();
        }
        self.stays_cold = p.core_cold() == Some(true) && self.window.change.is_some_and(|change| change <= SETTLED);
        self.state = Some(StillLit { factor, goal, ppm_goal: None, care: Care::Held });
    }

    /// Le cœur est trop allumé pour refroidir jusqu'au bout, ou pour rester froid.
    pub fn heats(&self) -> bool {
        self.over && !self.stays_cold
    }

    /// Il l'est depuis assez longtemps pour que ce ne soit pas une lecture en retard.
    pub fn heats_for_sure(&self) -> bool {
        self.confirmed && self.heats()
    }

    /// Le pilote garde ce cœur froid.
    pub fn led(&self) -> bool {
        self.led
    }

    /// Le joueur ne veut plus refroidir le cœur.
    pub fn release(&mut self) {
        self.led = false;
    }

    /// Cœur encore allumé, confirmé.
    pub fn state(&self) -> Option<StillLit> {
        self.state.filter(|_| self.confirmed)
    }

    /// Bore à atteindre pour finir l'arrêt (ppm) ; `None` : rien à ajouter. Un cœur en ESSAI ne fait pas doser
    /// pour de vrai un bore en AUTO.
    pub fn dose(&self, settings: &Settings, ppm: Option<f64>) -> Option<f64> {
        let modes = &settings.modes;
        let real = modes.is_auto(Subsystem::Rods) || !modes.is_auto(Subsystem::Boron);
        let max = settings.boron.max_ppm;
        let goal = self.state()?.ppm_goal?;
        (self.led && real && self.heats() && ppm.is_some_and(|ppm| ppm < max)).then_some(goal.min(max))
    }

    /// Une fois le programme du cœur choisi (`None` : cœur sur OFF) : qui agit, et ce que le joueur doit savoir.
    pub fn conclude(&mut self, ctx: &mut Ctx, program: Option<CoreProgram>) {
        self.led = match program {
            Some(CoreProgram::Cooldown) => true,
            Some(CoreProgram::Shutdown) => self.led,
            _ => false,
        };
        let Some(mut state) = self.state else { return };
        let settings = ctx.settings;
        let ppm = ctx.plant.boron_ppm;
        state.ppm_goal = ppm.map(|ppm| BORON_WORTH_PPM - (BORON_WORTH_PPM - ppm) * (state.goal / state.factor).min(1.0));
        self.state = Some(state);
        let boron = &settings.boron;
        let auto = |sub| settings.modes.is_auto(sub);
        let enough = state.ppm_goal.is_some_and(|goal| goal <= boron.max_ppm);
        let care = if !self.heats() {
            Care::Held
        } else if self.led && enough && boron.shutdown_boration && auto(Subsystem::Boron) && auto(Subsystem::Rods) {
            Care::Dosing
        } else {
            Care::Player
        };
        self.state = Some(StillLit { care, ..state });
        // Démarrage demandé : le cœur va chauffer de toute façon.
        if !self.confirmed || program == Some(CoreProgram::Run) {
            return;
        }
        let head = if rods_all_in(ctx.plant) {
            text!("Cœur encore allumé barres à fond (usées, elles n'absorbent plus toute la chaleur d'une cellule neuve)")
        } else {
            text!("Cœur encore allumé barres à fond")
        };
        // Arrondi : l'estimation bouge un peu d'une lecture à l'autre.
        let goal = state.ppm_goal.map(|goal| (goal / 50.0).ceil() * 50.0);
        let (level, what) = match (care, goal) {
            (Care::Held, _) => (
                Level::Info,
                text!(
                    "assez peu pour rester froid si tu ne retires pas de bore. Pour l'éteindre vraiment : cœur en mode SHUTDOWN, \
                     remonte la cellule et change ses barres"
                ),
            ),
            (_, None) => (Level::Warning, text!("concentration de bore illisible")),
            (Care::Dosing, Some(goal)) => {
                (Level::Warning, text!("le pilote ajoute du bore pour finir l'arrêt, jusqu'à ≈ {goal:.0} ppm"))
            }
            (Care::Player, Some(goal)) => (Level::Warning, self.advice(settings, goal)),
        };
        ctx.alert(level, Subsystem::Rods, text!("{head} : {what}"));
    }

    /// Ce que le joueur peut faire quand le pilote ne finit pas l'arrêt lui-même.
    fn advice(&self, settings: &Settings, goal: f64) -> Text {
        let boron = &settings.boron;
        if !settings.modes.is_auto(Subsystem::Rods) {
            text!(
                "il ne refroidira pas assez tout seul. Mets le cœur en AUTO et appuie sur « Refroidir le cœur », ou injecte du \
                 bore jusqu'à ≈ {goal:.0} ppm"
            )
        } else if !self.led {
            text!(
                "il ne refroidira pas assez tout seul. Appuie sur « Refroidir le cœur » (page du cœur) : le pilote ajoutera le \
                 bore qu'il faut pour finir l'arrêt"
            )
        } else if !settings.modes.is_auto(Subsystem::Boron) {
            text!(
                "il faut du bore pour finir l'arrêt, et le bore n'est pas en AUTO. Mets-le en AUTO, ou injecte-le toi-même jusqu'à \
                 ≈ {goal:.0} ppm"
            )
        } else if !boron.shutdown_boration {
            text!(
                "il faut du bore pour finir l'arrêt, et tu as décoché la dose à l'arrêt. Coche-la (page du bore), ou injecte-le \
                 toi-même jusqu'à ≈ {goal:.0} ppm"
            )
        } else {
            text!(
                "le bore ne suffira pas à finir l'arrêt : il en faudrait ≈ {goal:.0} ppm, le maximum réglé est {:.0} ppm. Monte ce \
                 maximum (réglages avancés du bore), ou, sous 60 °C et en mode SHUTDOWN, remonte la cellule",
                boron.max_ppm
            )
        }
    }
}
