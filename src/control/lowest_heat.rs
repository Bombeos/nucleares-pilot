//! La chaleur la plus basse qui tient la température du cœur.
//!
//! En difficulté Normale ou plus facile, le jeu stabilise la température du cœur : à chaque cycle de
//! fission, au-dessus de 120 °C, une variation de moins de 0,2 °C est annulée (code lu le 28/12/2026).
//! La température reste donc **immobile sur toute une plage de chaleur** : à 350 °C, dans les journaux de
//! l'auteur, elle ne bouge pas de CORE_FACTOR 3,42 à 3,88. Un régulateur de température n'y voit rien : il
//! reste là où la dernière correction l'a laissé, souvent tout en haut. Le 28/12, 800 ppm de bore ajoutés
//! ont refroidi le cœur de 3 °C ; en le réchauffant, le pilote est passé de 3,63 à 3,82 et y est resté.
//!
//! Or l'iode, donc le xénon, ne dépend que de cette chaleur : 0,2 de moins, c'est 4 % de xénon de moins et
//! plusieurs jours de jeu de gagnés sur la course des barres. [`LowestHeat`] descend donc doucement jusqu'à
//! ce que la température commence à céder (quelques dixièmes de degré), remonte juste au-dessus et s'y
//! tient. Il recommence de temps en temps : la limite suit la vapeur demandée et la vitesse des pompes.
//!
//! Chaque recherche coûte de la température : quand elle cède, le jeu la laisse là où elle est tombée. Le
//! 29/12, le cœur de l'auteur est ainsi resté des heures à 347,9 °C pour 349 visés. Dès qu'elle est à plus de
//! [`NEAR`] °C sous la consigne, la chaleur passe donc franchement en haut de la plage, le temps que la
//! température remonte un peu au-dessus de la consigne, puis revient au plus juste ([`Lift`]) : quelques
//! grands mouvements des barres au lieu d'une vingtaine de petits.
//!
//! Il ne remplace pas le PID ([`super::reactor`]), qui reprend la main dès que la température sort de sa
//! plage : plus chaud que la consigne, ou [`BELOW`] °C en dessous.

use super::DriftWatch;

/// La température peut descendre de tant sous la consigne avant que le PID ne reprenne (°C).
pub const BELOW: f64 = 1.5;
/// À plus de cela sous la consigne (°C), pendant ce temps (s de jeu : l'eau froide d'une dose de bore passe
/// plus vite), la température est ramenée à la consigne. La zone morte du joueur compte si elle est plus large.
const NEAR: f64 = 0.5;
const NEAR_S: f64 = 6.0;
/// Remontée : chaleur au-dessus de la limite basse (CORE_FACTOR ; le jeu garde la température immobile sur
/// 0,4 à 0,55 ; moins si la dernière remontée a montré où elle cède), ou au-dessus de la chaleur du moment si
/// la limite n'est pas connue. Puis un pas de plus tant que la température ne bouge pas, une fois l'effet du
/// précédent vu, sans aller plus haut que la dernière valeur.
const LIFT: f64 = 0.45;
const LIFT_BLIND: f64 = 0.2;
const LIFT_STEP: f64 = 0.05;
const LIFT_MAX: f64 = 0.65;
/// Degrés lus en plus par unité de CORE_FACTOR, sans que la température ait bougé pour de bon : le jeu montre
/// la variation du cycle en cours avant de l'annuler (0,93 dans son code, 0,85 à 1,05 dans les journaux).
const SHOWN_PER_FACTOR: f64 = 0.93;
/// La température monte pour de bon si elle dépasse de cela (°C) ce que la chaleur seule explique.
const RISING: f64 = 0.1;
/// La remontée s'arrête quand la température, une fois la chaleur revenue au plus juste, serait à cela de la
/// consigne (°C). Elle prend encore 0,5 à 1 °C le temps que la mesure soit confirmée et que les barres
/// reviennent : elle finit un peu au-dessus de la consigne. Elle s'arrête aussi, sans attendre cette preuve,
/// dès que la température lue atteint la plage du PID au-dessus de la consigne.
const LIFT_TO: f64 = -0.6;
/// Chaleur gardée au-dessus de la limite en revenant au plus juste (CORE_FACTOR) : [`MARGIN`], et un peu plus
/// parce qu'un si grand mouvement tombe à quelques centièmes près.
const LIFT_END: f64 = 0.08;
/// Au moins cela sous la chaleur qui a fait monter la température (CORE_FACTOR) : la limite connue peut dater
/// d'une vapeur plus forte. Elle est alors oubliée, et cherchée à nouveau depuis là.
const LIFT_BACK: f64 = 0.25;
/// Durée maximale de la remontée, puis du retour des barres (s de jeu). Au-delà, le PID prend la suite.
const LIFT_MAX_S: f64 = 90.0;
const LOWER_MAX_S: f64 = 20.0;
/// Baisse de température qui montre que la chaleur ne suffit plus (°C), et sa durée (s de jeu) : l'eau
/// froide qui arrive avec une dose de bore fait un creux de 0,2 °C qui ne dure qu'un cycle.
const DROP: f64 = 0.15;
const DROP_S: f64 = 1.5;
/// Marge gardée au-dessus de la limite (CORE_FACTOR), et la même pendant que le bore change : une dose de
/// 20 ppm retire 0,04 de chaleur, le temps que les barres la rattrapent.
const MARGIN: f64 = 0.05;
const MARGIN_BORON: f64 = 0.12;
/// Vitesses (CORE_FACTOR par s de jeu) : recherche de la limite, retour vers une limite connue, remontée.
const SEEK_RATE: f64 = 0.002;
const DOWN_RATE: f64 = 0.02;
const UP_RATE: f64 = 0.05;
/// Chaleur ajoutée quand la température cède alors que rien n'était cherché (la vapeur demandée a monté) ;
/// doublée si elle cède encore dans ce temps (s).
const STEP_UP: f64 = 0.03;
const STEP_UP_MAX: f64 = 0.12;
const AGAIN_S: f64 = 40.0;
/// Une recherche ne descend pas plus bas que cela sous son départ (CORE_FACTOR).
const SEEK_MAX: f64 = 0.8;
/// Attente avant de chercher à nouveau (s de jeu) : doublée, jusqu'au maximum, tant que la limite est la
/// même à [`SAME_EDGE`] près.
const AGAIN_MIN_S: f64 = 1200.0;
/// … et après une remontée : la hauteur ajoutée est grossière.
const AGAIN_RAISED_S: f64 = 600.0;
const AGAIN_MAX_S: f64 = 4800.0;
const SAME_EDGE: f64 = 0.03;
/// Même attente quand la température est restée un peu trop haut : chercher la fait aussi redescendre.
const HOT_S: f64 = 300.0;
/// Le bore change s'il a bougé de plus que cela (ppm) depuis moins de [`BORON_CALM_S`] (s de jeu) : plus
/// que l'attente entre deux doses, sinon les barres rentreraient et ressortiraient à chacune.
const BORON_MOVED: f64 = 3.0;
const BORON_CALM_S: f64 = 150.0;
/// Au-dessus de sa plage, la température garde cette marge (°C) avant que le PID ne reprenne : quelques
/// dixièmes de trop se règlent en baissant doucement la chaleur, sans à-coup des barres.
const TOO_HOT: f64 = 0.7;

/// Ce que la recherche lit à chaque cycle.
#[derive(Debug, Clone, Copy)]
pub struct Reading {
    /// Température du cœur, confirmée ([`super::reactor`]) et telle que lue, et consigne (°C) ; au-dessus de la
    /// consigne, la plage du PID (°C).
    pub temp: f64,
    pub raw: f64,
    pub setpoint: f64,
    pub above: f64,
    /// CORE_FACTOR lu.
    pub factor: f64,
    /// Chaleur demandée au cycle précédent (CORE_FACTOR, modèle).
    pub asked: f64,
    /// Position des barres (% d'extraction).
    pub extraction: f64,
    /// Les barres sont arrivées où elles devaient, et la chaleur lue est bien celle de leur position.
    pub settled: bool,
    pub ppm: f64,
}

/// Température ramenée à la consigne.
#[derive(Debug, Clone, Copy)]
enum Lift {
    /// Chaleur en haut de la plage depuis `since`, partie de `from` (CORE_FACTOR). `still` : température la
    /// plus basse depuis, sans la part due à la chaleur (°C).
    Up { since: f64, from: f64, still: f64 },
    /// Température atteinte : les barres ramènent la chaleur au plus juste.
    Down { since: f64 },
}

#[derive(Debug, Default)]
pub struct LowestHeat {
    /// Chaleur sous laquelle la température a cédé, la dernière fois (CORE_FACTOR lu).
    edge: Option<f64>,
    /// Chaleur demandée ; `None` quand le PID a la main.
    held: Option<f64>,
    /// Température la plus haute depuis le dernier palier (°C).
    reference: f64,
    falling: DriftWatch,
    /// Recherche en cours : chaleur de départ.
    seeking: Option<f64>,
    /// Prochaine recherche (horloge du pilote), et attente entre deux.
    next: f64,
    wait: f64,
    /// Température trop loin sous la consigne, et remontée en cours.
    low: DriftWatch,
    lift: Option<Lift>,
    /// Chaleur où la température a monté, la dernière fois (CORE_FACTOR lu).
    top: Option<f64>,
    /// Dernière hausse de la chaleur : heure et hauteur.
    raised: Option<(f64, f64)>,
    /// Le PID réchauffe le cœur jusqu'à sa plage, ou le refroidit.
    warming: bool,
    cooling: bool,
    /// Température lue au cycle précédent (°C) : pendant une remontée, deux lectures de suite suffisent.
    last_raw: Option<f64>,
    /// Bore de référence (ppm) et dernière fois qu'il a changé (horloge du pilote).
    boron: Option<f64>,
    boron_moved: Option<f64>,
    /// Dernière chaleur lue avec des barres immobiles : position (% d'extraction) et CORE_FACTOR.
    settled: Option<(f64, f64)>,
}

impl LowestHeat {
    /// Le PID (ou une autre étape) a la main. La limite trouvée reste connue.
    pub fn pause(&mut self) {
        self.held = None;
        self.seeking = None;
        self.lift = None;
        self.low.reset();
        self.falling.reset();
    }

    /// Chaleur sous laquelle la température a cédé, si elle a été trouvée (CORE_FACTOR).
    pub fn edge(&self) -> Option<f64> {
        self.edge
    }

    pub fn seeking(&self) -> bool {
        self.held.is_some() && self.seeking.is_some()
    }

    /// La température est ramenée à la consigne : les barres font de grands mouvements, sans attendre.
    pub fn lifting(&self) -> bool {
        self.held.is_some() && self.lift.is_some()
    }

    /// Fin de cette remontée : les barres reviennent au plus juste, d'un seul mouvement.
    pub fn lowering(&self) -> bool {
        self.held.is_some() && matches!(self.lift, Some(Lift::Down { .. }))
    }

    /// Chaleur à demander au modèle (CORE_FACTOR), ou `None` si c'est au PID de ramener la température.
    /// `model` : CORE_FACTOR que le modèle donne à une position des barres (% d'extraction).
    pub fn step(&mut self, r: Reading, model: impl Fn(f64) -> f64, dt: f64, clock: f64) -> Option<f64> {
        self.watch(&r, clock);
        let seen = self.last_raw.replace(r.raw).map_or(r.raw, |last| last.min(r.raw));
        // Le modèle s'affine en marche, et peut changer d'un coup : son écart se mesure à chaque cycle, là
        // où la chaleur a été lue pour de bon.
        let (at, read) = self.settled.unwrap_or((r.extraction, r.factor));
        let bias = read - model(at);
        // Le PID réchauffe jusqu'à la plage de la consigne, pas seulement jusqu'à la limite de celle-ci.
        if r.temp < r.setpoint - BELOW {
            self.warming = true;
        } else if r.temp >= r.setpoint - r.above {
            self.warming = false;
        }
        // (Pendant la remontée, les barres redescendent déjà d'elles-mêmes.)
        if r.temp > r.setpoint + r.above + TOO_HOT && self.lift.is_none() {
            self.cooling = true;
            // Le cœur chauffe à cette chaleur : la limite est bien plus bas que celle connue.
            self.edge = self.edge.filter(|edge| *edge <= r.factor - LIFT_BACK);
        } else if r.temp <= r.setpoint + r.above {
            self.cooling = false;
        }
        if self.warming || self.cooling {
            self.pause();
            return None;
        }
        if dt <= 0.0 {
            return self.held.map(|h| h - bias);
        }
        let mut held = self.held.unwrap_or_else(|| {
            self.reference = r.temp;
            r.asked + bias
        });
        if self.lift.is_none() && self.low.check(r.temp < r.setpoint - r.above.max(NEAR), clock, NEAR_S) {
            self.lift = Some(Lift::Up { since: clock, from: held, still: f64::INFINITY });
            self.seeking = None;
            let goal = |edge: f64| held.max(self.top.map_or(edge + LIFT, |top| top.min(edge + LIFT)));
            held = self.edge.map_or(held + LIFT_BLIND, goal).min(r.factor + LIFT);
        }
        if let Some(lift) = self.lift {
            return self.bring_back(lift, &r, seen, held, bias, clock);
        }
        let stirred = self.boron_moved.is_some_and(|t| clock - t < BORON_CALM_S);
        self.reference = self.reference.max(r.temp);
        if self.falling.check(r.temp < self.reference - DROP, clock, DROP_S) {
            // La température cède : la limite est là.
            let step = match self.raised {
                Some((at, step)) if clock - at < AGAIN_S => (2.0 * step).min(STEP_UP_MAX),
                _ => STEP_UP,
            };
            let found = if self.seeking.take().is_some() {
                let same = self.edge.is_some_and(|edge| (edge - r.factor).abs() <= SAME_EDGE);
                self.wait = if same { (2.0 * self.wait).min(AGAIN_MAX_S) } else { AGAIN_MIN_S };
                r.factor
            } else {
                // Rien n'était cherché : la centrale prend plus de chaleur qu'avant.
                self.wait = AGAIN_RAISED_S;
                self.raised = Some((clock, step));
                self.edge.unwrap_or(r.factor).max(r.factor) + step
            };
            self.edge = Some(found);
            self.next = clock + self.wait;
            held = held.max(found + MARGIN);
            self.reference = r.temp;
            self.falling.reset();
        } else if let Some(from) = self.seeking {
            // (Le bore bouge : on attend, sinon on prendrait son effet pour la limite.)
            if stirred {
            } else if held <= from - SEEK_MAX {
                // Rien ne cède : la température ne dépend pas de cette chaleur, on s'arrête là.
                self.seeking = None;
                self.edge = Some(held);
                self.next = clock + AGAIN_MAX_S;
            } else {
                held -= SEEK_RATE * dt;
            }
        } else {
            match self.edge {
                Some(edge) => {
                    let goal = edge + if stirred { MARGIN_BORON } else { MARGIN };
                    held += (goal - held).clamp(-DOWN_RATE * dt, UP_RATE * dt);
                    let hot = r.temp > r.setpoint + r.above.max(NEAR);
                    let due = clock >= if hot { self.next - self.wait + HOT_S } else { self.next };
                    if !stirred && due && (held - goal).abs() < 1e-6 {
                        self.seeking = Some(held);
                    }
                }
                None if !stirred => self.seeking = Some(held),
                None => {}
            }
        }
        self.held = Some(held);
        Some(held - bias)
    }

    /// Remontée en cours : chaleur à demander au modèle, ou `None` si le PID doit prendre la suite. `seen` : la
    /// plus basse des deux dernières températures lues (°C).
    fn bring_back(&mut self, lift: Lift, r: &Reading, seen: f64, mut held: f64, bias: f64, clock: f64) -> Option<f64> {
        match lift {
            Lift::Up { since, from, still } => {
                let after = self.edge.map_or(from, |edge| edge + LIFT_END);
                let own = seen - SHOWN_PER_FACTOR * r.factor;
                let still = still.min(own);
                let rising = own > still + RISING;
                if rising {
                    self.top = Some(r.factor);
                }
                let enough = rising && own + SHOWN_PER_FACTOR * after >= r.setpoint + LIFT_TO;
                if enough || seen >= r.setpoint + r.above {
                    held = after.min(r.factor - LIFT_BACK);
                    if held < after {
                        self.edge = None;
                    }
                    self.lift = Some(Lift::Down { since: clock });
                } else if clock - since > LIFT_MAX_S {
                    self.warming = true;
                    self.pause();
                    return None;
                } else {
                    // (Elle monte déjà : plus de chaleur la ferait dépasser la consigne.)
                    if !rising && r.settled {
                        held = (held + LIFT_STEP).min(after - LIFT_END + LIFT_MAX).max(held);
                    }
                    self.lift = Some(Lift::Up { since, from, still });
                }
            }
            Lift::Down { since } => {
                if r.settled || clock - since > LOWER_MAX_S {
                    self.lift = None;
                    self.wait = self.wait.max(AGAIN_MIN_S);
                    self.next = clock + self.wait;
                }
            }
        }
        // La température suit la chaleur : elle ne se compare qu'une fois les barres revenues.
        self.reference = r.temp;
        self.falling.reset();
        self.low.reset();
        self.held = Some(held);
        Some(held - bias)
    }

    /// Suit le bore, et la chaleur lue quand les barres sont arrivées : le jeu montre la nouvelle chaleur
    /// avant la nouvelle position, et comparer les deux entre-temps fausserait l'écart du modèle.
    fn watch(&mut self, r: &Reading, clock: f64) {
        match self.boron {
            Some(ppm) if (r.ppm - ppm).abs() < BORON_MOVED => {}
            Some(_) => {
                self.boron = Some(r.ppm);
                self.boron_moved = Some(clock);
            }
            None => self.boron = Some(r.ppm),
        }
        if r.settled {
            self.settled = Some((r.extraction, r.factor));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un cœur dont la température ne bouge pas tant que la chaleur est à moins de 0,2 de l'équilibre.
    struct Core {
        temp: f64,
        steam: f64,
    }

    impl Core {
        fn balance(&self) -> f64 {
            0.0105 * (self.temp - 20.0) + self.steam
        }

        fn step(&mut self, factor: f64) {
            let change = 0.93 * (factor - self.balance());
            if change.abs() >= 0.2 {
                self.temp += change;
            }
        }
    }

    fn reading(core: &Core, factor: f64, ppm: f64) -> Reading {
        Reading { temp: core.temp, raw: core.temp, setpoint: 350.0, above: 0.3, factor, asked: factor, extraction: factor, settled: true, ppm }
    }

    /// Fait tourner la recherche `seconds` secondes ; la chaleur demandée est servie au cycle suivant.
    fn hold(core: &mut Core, saver: &mut LowestHeat, factor: &mut f64, clock: &mut f64, seconds: f64) -> (f64, f64) {
        let (mut low, mut high) = (f64::MAX, f64::MIN);
        let end = *clock + seconds;
        while *clock < end {
            *clock += 0.8;
            core.step(*factor);
            // Hors de la plage, le PID (ici : franchement plus ou moins de chaleur) ramène la température.
            let pid = core.balance() + if core.temp < 350.0 { 0.25 } else { -0.25 };
            *factor = saver.step(reading(core, *factor, 1500.0), |x| x, 0.8, *clock).unwrap_or(pid);
            (low, high) = (low.min(core.temp), high.max(core.temp));
        }
        (low, high)
    }

    #[test]
    fn descend_jusqu_a_la_limite_et_s_y_tient() {
        let mut core = Core { temp: 349.8, steam: 0.2 };
        let (mut saver, mut factor, mut clock) = (LowestHeat::default(), core.balance() + 0.17, 0.0);
        let from = factor;
        let (low, high) = hold(&mut core, &mut saver, &mut factor, &mut clock, 600.0);
        let limit = core.balance() - 0.2 / 0.93;
        eprintln!("chaleur {from:.3} → {factor:.3}, limite {limit:.3}, cœur {low:.1}-{high:.1} °C");
        assert!(factor > limit && factor < limit + 0.08, "{factor:.3} pour une limite à {limit:.3}");
        assert!(low > 349.0 && high < 350.6, "cœur {low:.2}-{high:.2} °C");
        // Deux jours de jeu : la température reste dans sa plage, la chaleur en bas.
        let (low, high) = hold(&mut core, &mut saver, &mut factor, &mut clock, 28_800.0);
        eprintln!("ensuite : {factor:.3}, cœur {low:.1}-{high:.1} °C");
        assert!(low > 347.5 && high < 350.6, "cœur {low:.2}-{high:.2} °C");
        assert!(factor < from - 0.2);
    }

    #[test]
    fn la_vapeur_monte_puis_baisse() {
        let mut core = Core { temp: 349.8, steam: 0.1 };
        let (mut saver, mut factor, mut clock) = (LowestHeat::default(), core.balance(), 0.0);
        hold(&mut core, &mut saver, &mut factor, &mut clock, 600.0);
        let calm = factor;
        core.steam = 0.4;
        let (low, _) = hold(&mut core, &mut saver, &mut factor, &mut clock, 900.0);
        eprintln!("plus de vapeur : {calm:.3} → {factor:.3}, au plus bas {low:.1} °C, {:.1} °C", core.temp);
        assert!((factor - calm - 0.3).abs() < 0.12, "{calm:.3} → {factor:.3}");
        assert!(low > 346.0 && core.temp > 348.0, "au plus bas {low:.1} °C, puis {:.1}", core.temp);
        core.steam = 0.1;
        hold(&mut core, &mut saver, &mut factor, &mut clock, 6000.0);
        eprintln!("moins de vapeur : {factor:.3}");
        assert!((factor - calm).abs() < 0.1, "{factor:.3} pour {calm:.3}");
    }

    #[test]
    fn marge_plus_grande_pendant_que_le_bore_change() {
        let mut core = Core { temp: 349.8, steam: 0.2 };
        let (mut saver, mut factor, mut clock) = (LowestHeat::default(), core.balance(), 0.0);
        hold(&mut core, &mut saver, &mut factor, &mut clock, 600.0);
        let (calm, edge) = (factor, saver.edge().unwrap());
        for i in 0..100 {
            clock += 0.8;
            factor = saver.step(reading(&core, factor, 1500.0 + f64::from(i)), |x| x, 0.8, clock).unwrap();
        }
        assert!((factor - edge - MARGIN_BORON).abs() < 1e-6, "{factor:.3} pour une limite à {edge:.3}");
        hold(&mut core, &mut saver, &mut factor, &mut clock, 210.0);
        assert!((factor - calm).abs() < 0.03, "{factor:.3} pour {calm:.3}");
    }

    #[test]
    fn ramene_la_temperature_a_la_consigne() {
        // 349 °C pour 350 visés, comme le 29/12 : sans remontée, elle y resterait.
        let mut core = Core { temp: 349.0, steam: 0.2 };
        let (mut saver, mut factor, mut clock) = (LowestHeat::default(), core.balance() - 0.1, 0.0);
        let (_, high) = hold(&mut core, &mut saver, &mut factor, &mut clock, 120.0);
        eprintln!("sans limite connue : {:.2} °C, au plus haut {high:.2}, chaleur {factor:.3}", core.temp);
        assert!(core.temp > 349.6 && high < 350.6, "{:.2} °C, au plus haut {high:.2}", core.temp);
        assert!(!saver.lifting() && factor < core.balance(), "la chaleur est revenue en bas : {factor:.3}");
    }

    #[test]
    fn une_limite_perimee_ne_fait_pas_surchauffer() {
        // La limite a été trouvée quand la centrale prenait bien plus de vapeur : revenir « au plus juste »
        // d'après elle chaufferait encore le cœur.
        let mut core = Core { temp: 349.8, steam: 1.2 };
        let (mut saver, mut factor, mut clock) = (LowestHeat::default(), core.balance(), 0.0);
        hold(&mut core, &mut saver, &mut factor, &mut clock, 600.0);
        core = Core { temp: 349.0, steam: 0.2 };
        factor = core.balance() - 0.1;
        assert!(saver.edge().unwrap() > core.balance() + 0.5);
        saver.pause();
        let (_, high) = hold(&mut core, &mut saver, &mut factor, &mut clock, 300.0);
        eprintln!("limite périmée : {:.2} °C, au plus haut {high:.2}, chaleur {factor:.3}", core.temp);
        assert!(high < 352.0 && factor < core.balance() + 0.2, "au plus haut {high:.2} °C, chaleur {factor:.3}");
    }

    #[test]
    fn hors_de_la_plage_le_pid_a_la_main() {
        let core = |temp| Core { temp, steam: 0.2 };
        let mut saver = LowestHeat::default();
        assert_eq!(saver.step(reading(&core(351.1), 3.6, 0.0), |x| x, 0.8, 0.8), None, "trop chaud");
        assert_eq!(saver.step(reading(&core(350.6), 3.6, 0.0), |x| x, 0.8, 0.8), None, "le PID finit de refroidir");
        assert!(saver.step(reading(&core(350.2), 3.6, 0.0), |x| x, 0.8, 1.6).is_some());
        assert!(saver.step(reading(&core(350.6), 3.6, 0.0), |x| x, 0.8, 1.6).is_some(), "un peu trop chaud : il baisse doucement");
        assert_eq!(saver.step(reading(&core(348.4), 3.6, 0.0), |x| x, 0.8, 2.4), None, "trop froid");
        assert_eq!(saver.step(reading(&core(349.0), 3.6, 0.0), |x| x, 0.8, 3.2), None, "le PID finit de réchauffer");
        assert!(saver.step(reading(&core(349.8), 3.6, 0.0), |x| x, 0.8, 4.0).is_some());
    }
}
