//! État courant de la télémétrie côté interface : dernières valeurs, santé de la liaison avec le jeu.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use super::poller::{LinkStats, PollEvent};
use super::values::Value;

/// Nombre d'échecs consécutifs à partir duquel la liaison est considérée comme perdue.
const LOST_AFTER_FAILURES: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkStatus {
    /// Aucune réponse reçue pour l'instant.
    Waiting,
    /// Le jeu n'a encore jamais répondu et les tentatives échouent.
    NeverReached,
    /// Dernière lecture réussie.
    Connected,
    /// Quelques échecs récents après des lectures réussies.
    Unstable,
    /// Le jeu ne répond plus : les valeurs affichées sont figées.
    Lost,
}

#[derive(Debug, Default)]
pub struct TelemetryState {
    pub values: BTreeMap<String, Value>,
    /// Erreurs signalées par le jeu dans la dernière réponse groupée.
    pub game_errors: BTreeMap<String, String>,
    pub last_success: Option<Instant>,
    pub last_error: Option<String>,
    pub consecutive_failures: u32,
    pub latency: Option<Duration>,
    pub successful_reads: u64,
    /// Santé de la boucle de lecture (cadence, temps de réponse, commandes en attente).
    pub stats: Option<LinkStats>,
    /// Instant du dernier changement de chaque variable.
    last_changed: HashMap<String, Instant>,
}

impl TelemetryState {
    pub fn apply(&mut self, event: PollEvent) {
        match event {
            PollEvent::Batch { data, latency, at, stats } => {
                if self.successful_reads > 0 {
                    for (name, value) in &data.values {
                        if self.values.get(name) != Some(value) {
                            self.last_changed.insert(name.clone(), at);
                        }
                    }
                }
                self.values = data.values;
                self.game_errors = data.errors;
                self.last_success = Some(at);
                self.last_error = None;
                self.consecutive_failures = 0;
                self.latency = Some(latency);
                self.successful_reads += 1;
                self.stats = Some(stats);
            }
            PollEvent::Failure { error } => {
                self.consecutive_failures = self.consecutive_failures.saturating_add(1);
                self.last_error = Some(error);
            }
            // L'état du pilote est suivi par l'interface elle-même.
            PollEvent::Pilot(_) => {}
        }
    }

    pub fn status(&self) -> LinkStatus {
        match (self.last_success, self.consecutive_failures) {
            (None, 0) => LinkStatus::Waiting,
            (None, _) => LinkStatus::NeverReached,
            (Some(_), 0) => LinkStatus::Connected,
            (Some(_), n) if n < LOST_AFTER_FAILURES => LinkStatus::Unstable,
            (Some(_), _) => LinkStatus::Lost,
        }
    }

    /// Vrai si la variable a changé de valeur pendant la durée indiquée.
    pub fn changed_within(&self, name: &str, window: Duration) -> bool {
        self.last_changed.get(name).is_some_and(|t| t.elapsed() <= window)
    }

    /// Temps écoulé depuis la dernière lecture réussie.
    pub fn age(&self) -> Option<Duration> {
        self.last_success.map(|t| t.elapsed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::values::BatchData;

    fn batch(temp: f64) -> PollEvent {
        let mut data = BatchData::default();
        data.values.insert("CORE_TEMP".into(), Value::Number(temp));
        data.values.insert("FIXE".into(), Value::Number(1.0));
        PollEvent::Batch { data, latency: Duration::from_millis(5), at: Instant::now(), stats: LinkStats::default() }
    }

    #[test]
    fn suit_les_changements_et_la_liaison() {
        let mut state = TelemetryState::default();
        assert_eq!(state.status(), LinkStatus::Waiting);
        state.apply(PollEvent::Failure { error: "x".into() });
        assert_eq!(state.status(), LinkStatus::NeverReached);
        state.apply(batch(300.0));
        assert_eq!(state.status(), LinkStatus::Connected);
        state.apply(batch(301.0));
        assert!(state.changed_within("CORE_TEMP", Duration::from_secs(5)));
        assert!(!state.changed_within("FIXE", Duration::from_secs(5)));
        for _ in 0..LOST_AFTER_FAILURES {
            state.apply(PollEvent::Failure { error: "x".into() });
        }
        assert_eq!(state.status(), LinkStatus::Lost);
    }
}
