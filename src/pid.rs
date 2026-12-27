//! Régulateur PID générique, utilisé par tous les automatismes du dossier `control/`.
//!
//! - PID à temps discret : `sortie = Kp·e + ∫Ki·e·dt + Kd·(dérivée)`, avec `e = consigne − mesure` ;
//! - dérivée calculée sur la mesure (pas sur l'erreur) et filtrée, pour éviter les à-coups
//!   quand la consigne change ;
//! - limites de sortie, et vitesse de variation maximale séparée à la hausse et à la baisse ;
//! - anti-emballement de l'intégrale (anti-windup) : l'intégrale ne grandit que jusqu'à ce que la
//!   sortie atteigne ce qu'elle peut atteindre à ce pas (butée, ou vitesse maximale), puis elle est
//!   gelée ; la sortie va donc toujours jusqu'à sa limite, sans s'arrêter juste avant ;
//! - reprise sans à-coup (bumpless) : [`Pid::reset`] fait repartir la sortie de la valeur actuelle
//!   de l'actionneur, et [`Pid::track`] recale le régulateur quand une sécurité force la sortie.
//!
//! Pour un actionneur à effet inverse (plus de sortie fait baisser la mesure, comme une pompe de
//! refroidissement), il suffit d'appeler `update(-consigne, -mesure, dt)`.

use serde::{Deserialize, Serialize};

/// `clamp` qui ne plante jamais.
///
/// `f64::clamp` panique si une borne vaut NaN ou si `min > max` : dans le thread de lecture, cela
/// arrêtait tout le pilote (une vitesse infinie × un `dt` nul, en pause, donne NaN). Ici une borne
/// NaN est ignorée, et si les bornes sont inversées la borne haute l'emporte (comme
/// `x.max(min).min(max)`). Une valeur NaN reste NaN (les commandes non finies ne partent jamais).
pub trait SafeClamp {
    fn clamp_safe(self, min: f64, max: f64) -> f64;
}

impl SafeClamp for f64 {
    fn clamp_safe(self, min: f64, max: f64) -> f64 {
        if self.is_nan() {
            return self;
        }
        // `f64::max` et `f64::min` ignorent un NaN : une borne NaN ne limite rien.
        self.max(min).min(max)
    }
}

/// Réglages d'un PID. Unités : celles de la sortie par unité d'erreur (Kp), par unité d'erreur et
/// par seconde (Ki), par unité d'erreur par seconde (Kd).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PidGains {
    pub kp: f64,
    pub ki: f64,
    pub kd: f64,
    /// Constante de temps du filtre de la dérivée (s).
    pub d_filter_s: f64,
}

impl Default for PidGains {
    fn default() -> Self {
        Self { kp: 1.0, ki: 0.0, kd: 0.0, d_filter_s: 5.0 }
    }
}

impl PidGains {
    pub const fn new(kp: f64, ki: f64, kd: f64) -> Self {
        Self { kp, ki, kd, d_filter_s: 5.0 }
    }

    /// Gains pour un actionneur `factor` fois plus fort que celui avec lequel ils ont été réglés
    /// (composant amélioré) : Kp, Ki et Kd divisés par `factor`, pour garder la même boucle.
    pub fn compensated(self, factor: f64) -> Self {
        if !(factor.is_finite() && factor > 0.0) || factor == 1.0 {
            return self;
        }
        Self { kp: self.kp / factor, ki: self.ki / factor, kd: self.kd / factor, ..self }
    }
}

#[derive(Debug, Clone)]
pub struct Pid {
    pub gains: PidGains,
    pub out_min: f64,
    pub out_max: f64,
    /// Vitesse maximale de montée de la sortie (unités par seconde). `None` : illimitée.
    pub rate_up: Option<f64>,
    /// Vitesse maximale de descente de la sortie (unités par seconde). `None` : illimitée.
    pub rate_down: Option<f64>,
    integral: f64,
    d_state: f64,
    last_pv: Option<f64>,
    output: Option<f64>,
    /// Sortie à reprendre sans à-coup au prochain calcul.
    bumpless: Option<f64>,
    last_p: f64,
    last_d: f64,
    /// Consigne et mesure du dernier calcul (pour le journal).
    last_setpoint: Option<f64>,
    last_measure: Option<f64>,
}

/// Photographie d'un PID après son dernier calcul, pour le journal complet. Pour un actionneur à
/// effet inverse, consigne et mesure sont de signe inversé (voir l'en-tête du module).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PidSnapshot {
    pub setpoint: Option<f64>,
    pub measure: Option<f64>,
    /// Termes proportionnel, intégral et dérivé : sortie = P + I + D (avant butées et vitesse maxi).
    pub p: f64,
    pub i: f64,
    pub d: f64,
    pub output: Option<f64>,
    pub gains: PidGains,
}

impl Pid {
    pub fn new(gains: PidGains, out_min: f64, out_max: f64) -> Self {
        Self {
            gains,
            out_min,
            out_max,
            rate_up: None,
            rate_down: None,
            integral: 0.0,
            d_state: 0.0,
            last_pv: None,
            output: None,
            bumpless: None,
            last_p: 0.0,
            last_d: 0.0,
            last_setpoint: None,
            last_measure: None,
        }
    }

    pub fn with_rates(mut self, rate_up: Option<f64>, rate_down: Option<f64>) -> Self {
        self.rate_up = rate_up;
        self.rate_down = rate_down;
        self
    }

    /// Met à jour réglages et limites sans perdre l'état (utile quand l'utilisateur les modifie).
    pub fn configure(&mut self, gains: PidGains, out_min: f64, out_max: f64, rate_up: Option<f64>, rate_down: Option<f64>) {
        self.gains = gains;
        // `min`/`max` ignorent une limite NaN (l'autre sert pour les deux) ; deux limites NaN
        // laissent les précédentes.
        if !(out_min.is_nan() && out_max.is_nan()) {
            self.out_min = out_min.min(out_max);
            self.out_max = out_max.max(out_min);
        }
        self.rate_up = rate_up.filter(|r| *r > 0.0);
        self.rate_down = rate_down.filter(|r| *r > 0.0);
    }

    /// Reprise sans à-coup : le prochain calcul repartira exactement de `output`
    /// (valeur actuelle de l'actionneur), quelle que soit l'erreur à cet instant.
    pub fn reset(&mut self, output: f64) {
        let output = output.clamp_safe(self.out_min, self.out_max);
        self.integral = output;
        self.d_state = 0.0;
        self.last_pv = None;
        self.output = Some(output);
        self.bumpless = Some(output);
    }

    /// La sortie a été imposée de l'extérieur (sécurité, butée de l'actionneur) : on recale
    /// l'intégrale pour que le régulateur reparte de là sans à-coup ni emballement.
    /// Repart avec une intégrale donnée, sans reprise sans à-coup : la sortie rejoint P + I depuis
    /// `output_now` à la vitesse permise. Pour un réservoir (procédé intégrateur), l'intégrale ne
    /// porte que le petit débit d'équilibre ; la reprise sans à-coup la chargerait de tout l'écart
    /// du moment, et elle resterait gelée là par l'anti-emballement.
    pub fn restart(&mut self, integral: f64, output_now: f64) {
        self.integral = integral.clamp_safe(self.out_min, self.out_max);
        self.d_state = 0.0;
        self.last_pv = None;
        self.output = Some(output_now.clamp_safe(self.out_min, self.out_max));
        self.bumpless = None;
    }

    pub fn track(&mut self, output: f64) {
        let output = output.clamp_safe(self.out_min, self.out_max);
        self.integral = (output - self.last_p - self.last_d).clamp_safe(self.out_min, self.out_max);
        self.output = Some(output);
    }

    pub fn output(&self) -> Option<f64> {
        self.output
    }

    /// État du dernier calcul, pour le journal.
    pub fn snapshot(&self) -> PidSnapshot {
        PidSnapshot {
            setpoint: self.last_setpoint,
            measure: self.last_measure,
            p: self.last_p,
            i: self.integral,
            d: self.last_d,
            output: self.output,
            gains: self.gains,
        }
    }

    /// Calcule la nouvelle sortie. `dt` en secondes ; un `dt` nul ou négatif ne change rien.
    pub fn update(&mut self, setpoint: f64, pv: f64, dt: f64) -> f64 {
        if !(dt > 0.0) || !setpoint.is_finite() || !pv.is_finite() {
            return self.output.unwrap_or(self.out_min);
        }
        let g = self.gains;
        let error = setpoint - pv;
        self.last_setpoint = Some(setpoint);
        self.last_measure = Some(pv);

        // Dérivée de la mesure (signe inversé), filtrée au premier ordre.
        let raw_d = self.last_pv.map_or(0.0, |prev| -(pv - prev) / dt);
        let alpha = if g.d_filter_s > 0.0 { dt / (g.d_filter_s + dt) } else { 1.0 };
        self.d_state += alpha * (raw_d - self.d_state);
        self.last_pv = Some(pv);

        let p = g.kp * error;
        let d = g.kd * self.d_state;

        self.last_p = p;
        self.last_d = d;

        if let Some(start) = self.bumpless.take() {
            // Première itération après une reprise : l'intégrale absorbe P et D, la sortie ne bouge pas.
            self.integral = start - p - d;
            self.output = Some(start);
            return start;
        }

        // Ce que la sortie peut atteindre à ce pas : ses butées, et sa vitesse maximale.
        let prev = self.output;
        let mut reach_up = self.out_max;
        let mut reach_down = self.out_min;
        if let Some(o) = prev {
            if let Some(r) = self.rate_up {
                reach_up = reach_up.min(o + r * dt);
            }
            if let Some(r) = self.rate_down {
                reach_down = reach_down.max(o - r * dt);
            }
        }
        // Anti-emballement : l'intégrale avance au plus jusqu'à ce que P + I + D touche cette
        // limite, et reste gelée si P + I + D y est déjà. (Avant : elle était gelée en entier dès que
        // le pas complet aurait dépassé la limite ; avec une erreur constante, P + I + D restait alors
        // juste avant la limite et la sortie ne bougeait plus du tout.)
        let candidate = self.integral + g.ki * error * dt;
        if candidate > self.integral {
            let room = reach_up - p - d;
            self.integral = if candidate > room { self.integral.max(room) } else { candidate };
        } else if candidate < self.integral {
            let room = reach_down - p - d;
            self.integral = if candidate < room { self.integral.min(room) } else { candidate };
        }

        let mut out = (p + self.integral + d).clamp_safe(self.out_min, self.out_max);
        if let Some(prev) = prev {
            if let Some(up) = self.rate_up {
                out = out.min(prev + up * dt);
            }
            if let Some(down) = self.rate_down {
                out = out.max(prev - down * dt);
            }
        }
        self.output = Some(out);
        out
    }
}

/// Rampe de consigne : fait évoluer `current` vers `target` à `rate` unités par seconde au plus.
/// Un `rate` nul ou négatif veut dire « sans rampe » ; un `dt` nul (jeu en pause) ne change rien.
pub fn ramp(current: f64, target: f64, rate: f64, dt: f64) -> f64 {
    if rate <= 0.0 {
        return target;
    }
    let step = (rate * dt).max(0.0);
    current + (target - current).clamp_safe(-step, step)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Procédé du premier ordre : y' = (K·u − y) / tau.
    fn simulate(pid: &mut Pid, setpoint: f64, steps: usize, dt: f64) -> (f64, f64) {
        let (k, tau) = (2.0, 20.0);
        let mut y = 0.0;
        let mut max_u: f64 = 0.0;
        for _ in 0..steps {
            let u = pid.update(setpoint, y, dt);
            max_u = max_u.max(u);
            y += (k * u - y) / tau * dt;
        }
        (y, max_u)
    }

    #[test]
    fn rejoint_la_consigne() {
        let mut pid = Pid::new(PidGains::new(0.5, 0.05, 0.0), 0.0, 100.0);
        let (y, _) = simulate(&mut pid, 50.0, 2000, 0.5);
        assert!((y - 50.0).abs() < 0.5, "y = {y}");
    }

    #[test]
    fn anti_emballement() {
        // Consigne impossible : la sortie reste en butée et l'intégrale ne s'envole pas.
        let mut pid = Pid::new(PidGains::new(1.0, 0.5, 0.0), 0.0, 10.0);
        let (y, max_u) = simulate(&mut pid, 1000.0, 2000, 0.5);
        assert!(max_u <= 10.0);
        assert!((y - 20.0).abs() < 0.5);
        // Dès que la consigne redevient atteignable, la sortie redescend presque tout de suite.
        let mut y2 = y;
        let mut steps_to_leave = 0;
        for i in 0..200 {
            let u = pid.update(5.0, y2, 0.5);
            y2 += (2.0 * u - y2) / 20.0 * 0.5;
            if u < 10.0 {
                steps_to_leave = i;
                break;
            }
        }
        assert!(steps_to_leave < 5, "sortie restée en butée {steps_to_leave} pas");
    }

    #[test]
    fn reprise_sans_a_coup() {
        let mut pid = Pid::new(PidGains::new(5.0, 0.1, 2.0), 0.0, 100.0);
        pid.reset(37.0);
        // Grosse erreur au moment de la reprise : la sortie ne saute pas.
        let u = pid.update(80.0, 20.0, 0.5);
        assert!((u - 37.0).abs() < 1e-9, "u = {u}");
        // Ensuite, seule l'intégrale fait évoluer la sortie : 37 + 0,1 × 60 × 0,5 = 40.
        let u2 = pid.update(80.0, 20.0, 0.5);
        assert!((u2 - 40.0).abs() < 1e-9, "u2 = {u2}");
    }

    #[test]
    fn vitesse_limitee() {
        let mut pid = Pid::new(PidGains::new(10.0, 0.0, 0.0), 0.0, 100.0).with_rates(Some(1.0), Some(4.0));
        pid.reset(50.0);
        let _ = pid.update(50.0, 50.0, 1.0);
        let up = pid.update(100.0, 50.0, 1.0);
        assert!((up - 51.0).abs() < 1e-9, "up = {up}");
        let down = pid.update(0.0, 50.0, 1.0);
        assert!((down - 47.0).abs() < 1e-9, "down = {down}");
    }

    /// Défaut corrigé : erreur constante (procédé qui ne réagit pas, comme la pression d'un GV
    /// froid) et intégrale plus rapide que la vitesse maximale. L'ancienne version gelait toute
    /// l'intégrale et la sortie ne bougeait plus du tout.
    #[test]
    fn vitesse_limitee_sans_blocage_avec_erreur_constante() {
        for (setpoint, step) in [(12.0, 0.5), (8.0, -0.5)] {
            let mut pid = Pid::new(PidGains::new(1.0, 1.0, 0.0), 0.0, 100.0).with_rates(Some(0.5), Some(0.5));
            pid.reset(10.0);
            let mut out = pid.update(setpoint, 10.0, 1.0);
            assert!((out - 10.0).abs() < 1e-9, "reprise sans à-coup : {out}");
            for _ in 0..30 {
                let next = pid.update(setpoint, 10.0, 1.0);
                let expected = (out + step).clamp(0.0, 100.0);
                assert!((next - expected).abs() < 1e-9, "consigne {setpoint} : {out} → {next}, attendu {expected}");
                out = next;
            }
            let end = if step > 0.0 { 25.0 } else { 0.0 };
            assert!((out - end).abs() < 1e-9, "consigne {setpoint} : sortie finale {out}");
        }
    }

    /// Défaut corrigé : sans limite de vitesse aussi, la sortie s'arrêtait juste avant sa butée
    /// quand le dernier pas de l'intégrale l'aurait dépassée (99,8 au lieu de 100, 0,3 au lieu de 0).
    #[test]
    fn la_sortie_va_jusqu_a_sa_butee() {
        let mut pid = Pid::new(PidGains::new(4.0, 0.5, 0.0), 0.0, 100.0);
        pid.reset(99.8);
        for _ in 0..5 {
            pid.update(60.0, 50.0, 1.0);
        }
        assert!((pid.output().unwrap() - 100.0).abs() < 1e-9, "{:?}", pid.output());
        pid.reset(0.3);
        for _ in 0..5 {
            pid.update(50.0, 55.0, 1.0);
        }
        assert!(pid.output().unwrap().abs() < 1e-9, "{:?}", pid.output());
        // En butée, l'intégrale est gelée au ras de la butée : la sortie repart dès que l'erreur
        // s'inverse (P = 4 × 1, intégrale 20 + 0,5).
        let back = pid.update(50.0, 49.0, 1.0);
        assert!((back - 24.5).abs() < 1e-9, "{back}");
    }

    #[test]
    fn suivi_force() {
        let mut pid = Pid::new(PidGains::new(1.0, 0.1, 0.0), 0.0, 100.0);
        pid.reset(60.0);
        let _ = pid.update(10.0, 10.0, 1.0);
        pid.track(40.0);
        let u = pid.update(10.0, 10.0, 1.0);
        assert!((u - 40.0).abs() < 1e-6, "u = {u}");
    }

    #[test]
    fn gains_compenses_pour_un_actionneur_plus_fort() {
        let g = PidGains { kp: 4.0, ki: 0.05, kd: 2.0, d_filter_s: 3.0 };
        let c = g.compensated(2.0);
        assert_eq!((c.kp, c.ki, c.kd, c.d_filter_s), (2.0, 0.025, 1.0, 3.0));
        assert_eq!(g.compensated(1.0), g);
        assert_eq!(g.compensated(f64::NAN), g, "facteur illisible : gains inchangés");
        // Procédé deux fois plus fort, gains compensés : même trajectoire que l'original.
        let simulate = |gain: f64, gains: PidGains| {
            let mut pid = Pid::new(gains, 0.0, 100.0);
            let mut y = 0.0;
            let mut trace = Vec::new();
            for _ in 0..200 {
                let u = pid.update(50.0, y, 0.5);
                y += (gain * u - y) / 20.0 * 0.5;
                trace.push(y);
            }
            trace
        };
        let base = PidGains::new(0.5, 0.05, 0.0);
        let a = simulate(2.0, base);
        let b = simulate(4.0, base.compensated(2.0));
        assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-9));
    }

    #[test]
    fn rampe() {
        assert_eq!(ramp(10.0, 20.0, 3.0, 1.0), 13.0);
        assert_eq!(ramp(10.0, 0.0, 1.5, 2.0), 7.0);
        assert_eq!(ramp(10.0, 11.0, 3.0, 1.0), 11.0);
        assert_eq!(ramp(10.0, 50.0, 0.0, 1.0), 50.0);
        assert_eq!(ramp(10.0, 50.0, 2.0, 0.0), 10.0);
        // Vitesse infinie en pause : pas de NaN, rien ne bouge.
        assert_eq!(ramp(10.0, 50.0, f64::INFINITY, 0.0), 10.0);
    }

    #[test]
    fn clamp_sur_ne_plante_jamais() {
        // Le plantage du 17/12 : `raw.clamp(NaN, 20.0)` (vitesse infinie × dt nul, jeu en pause).
        assert_eq!(25.0_f64.clamp_safe(f64::NAN, 20.0), 20.0);
        assert_eq!(15.0_f64.clamp_safe(f64::NAN, 20.0), 15.0);
        assert_eq!(5.0_f64.clamp_safe(10.0, f64::NAN), 10.0);
        assert_eq!(5.0_f64.clamp_safe(f64::NAN, f64::NAN), 5.0);
        // Bornes inversées : la borne haute l'emporte.
        assert_eq!(50.0_f64.clamp_safe(30.0, 20.0), 20.0);
        assert_eq!(0.0_f64.clamp_safe(30.0, 20.0), 20.0);
        // Comme `clamp` dans les cas normaux.
        assert_eq!(50.0_f64.clamp_safe(0.0, 20.0), 20.0);
        assert_eq!((-5.0_f64).clamp_safe(0.0, 20.0), 0.0);
        assert_eq!(7.5_f64.clamp_safe(0.0, 20.0), 7.5);
        assert_eq!(7.5_f64.clamp_safe(f64::NEG_INFINITY, f64::INFINITY), 7.5);
        assert!(f64::NAN.clamp_safe(0.0, 20.0).is_nan());
    }

    #[test]
    fn limites_nan_du_pid_ignorees() {
        let mut pid = Pid::new(PidGains::new(1.0, 0.1, 0.0), 0.0, 100.0);
        pid.configure(PidGains::new(1.0, 0.1, 0.0), f64::NAN, 20.0, None, None);
        assert_eq!((pid.out_min, pid.out_max), (20.0, 20.0));
        pid.configure(PidGains::new(1.0, 0.1, 0.0), f64::NAN, f64::NAN, None, None);
        assert_eq!((pid.out_min, pid.out_max), (20.0, 20.0));
        pid.configure(PidGains::new(1.0, 0.1, 0.0), 0.0, 20.0, None, None);
        pid.out_min = f64::NAN;
        pid.reset(30.0);
        pid.track(f64::NAN);
        pid.restart(f64::NAN, 50.0);
        let out = pid.update(10.0, 5.0, 0.5);
        assert!(out.is_nan() || out <= 20.0);
    }
}
