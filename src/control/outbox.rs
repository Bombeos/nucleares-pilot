//! Commandes à envoyer au jeu, avec mémoire des derniers envois pour ne pas le submerger.
//!
//! - une consigne numérique n'est renvoyée que si elle a bougé d'au moins un pas minimal, sauf
//!   quand elle arrive au bout de l'échelle (0 ou 100 %) : ce dernier petit pas est toujours envoyé,
//!   sinon une pompe ou une vanne resterait à quelques dixièmes de % au lieu d'être arrêtée ;
//! - un interrupteur ou une vanne n'est commandé que si la relecture du jeu diffère de l'état voulu,
//!   avec 3 essais au plus espacés de 15 s (au-delà : alerte « commande sans effet ») ;
//! - si deux automatismes commandent la même variable pendant le même cycle, le dernier gagne.

use std::collections::HashMap;

use super::plant::ValveState;
use super::settings::{BoolStyle, CommandSettings, DecimalStyle, Subsystem};

/// Délai avant de renvoyer une commande d'interrupteur ou de vanne restée sans effet (s).
pub const RETRY_S: f64 = 15.0;
/// Nombre d'essais avant de signaler une commande sans effet.
pub const MAX_ATTEMPTS: u32 = 3;
/// Bouts de l'échelle des consignes numériques (fermé ou arrêté, grand ouvert ou à fond) : une
/// consigne qui y arrive est envoyée même si son dernier pas est plus petit que le pas minimal.
const SCALE_ENDS: [f64; 2] = [0.0, 100.0];
/// Une consigne à moins de cet écart d'un bout de l'échelle est posée exactement dessus.
const END_SNAP: f64 = 1e-6;

#[derive(Debug, Clone, PartialEq)]
pub enum CommandValue {
    Number(f64),
    Integer(i64),
    Bool(bool),
    Text(String),
}

impl CommandValue {
    /// Texte envoyé dans `value=` selon les réglages (séparateur décimal, booléens).
    pub fn format(&self, settings: &CommandSettings) -> String {
        match self {
            CommandValue::Number(n) => {
                let text = format!("{:.3}", n);
                let text = text.trim_end_matches('0').trim_end_matches('.').to_string();
                let text = if text == "-0" { "0".to_string() } else { text };
                match settings.decimal {
                    DecimalStyle::Point => text,
                    DecimalStyle::Comma => text.replace('.', ","),
                }
            }
            CommandValue::Integer(i) => i.to_string(),
            CommandValue::Bool(b) => match (settings.bools, b) {
                (BoolStyle::Capitalized, true) => "True".into(),
                (BoolStyle::Capitalized, false) => "False".into(),
                (BoolStyle::Lower, true) => "true".into(),
                (BoolStyle::Lower, false) => "false".into(),
                (BoolStyle::Digit, true) => "1".into(),
                (BoolStyle::Digit, false) => "0".into(),
            },
            CommandValue::Text(t) => t.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Command {
    pub subsystem: Subsystem,
    pub variable: String,
    pub value: CommandValue,
    /// Clé de la mémoire des envois (la variable, ou `VALVE:<nom>` pour une vanne).
    pub key: String,
    /// Commande d'un sous-système en ESSAI : notée dans le journal, jamais envoyée.
    pub trial: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValveAction {
    Open,
    Close,
    /// Rend la vanne au jeu (actionneur au repos).
    Off,
}

impl ValveAction {
    pub fn variable(self) -> &'static str {
        match self {
            ValveAction::Open => "VALVE_OPEN",
            ValveAction::Close => "VALVE_CLOSE",
            ValveAction::Off => "VALVE_OFF",
        }
    }

    /// Valeur du champ « Actuator » de VALVE_PANEL_JSON une fois la commande prise en compte.
    pub fn actuator(self) -> &'static str {
        match self {
            ValveAction::Open => "OPEN",
            ValveAction::Close => "CLOSE",
            ValveAction::Off => "OFF",
        }
    }

    /// Action pour fermer une vanne puis remettre son commutateur sur OFF (position neutre du
    /// tableau du jeu, comme quand le joueur ne la commande pas).
    pub fn close_then_release(valve: Option<&ValveState>) -> ValveAction {
        match valve {
            Some(v) if ValveAction::Close.satisfied_by(v) => ValveAction::Off,
            _ => ValveAction::Close,
        }
    }

    /// La vanne relue est-elle déjà dans l'état voulu ? Le jeu remet parfois l'actionneur sur
    /// « OFF » une fois la vanne arrivée en butée : on regarde donc aussi sa position.
    pub fn satisfied_by(self, valve: &ValveState) -> bool {
        match self {
            ValveAction::Open => valve.actuator == "OPEN" || valve.opened == Some(true) || valve.position >= 99.5,
            ValveAction::Close => valve.actuator == "CLOSE" || valve.closed == Some(true) || valve.position <= 0.5,
            ValveAction::Off => valve.actuator == "OFF",
        }
    }
}

#[derive(Debug, Clone)]
struct Memo {
    subsystem: Subsystem,
    value: CommandValue,
    at: f64,
    attempts: u32,
}

#[derive(Debug, Default)]
pub struct Outbox {
    pending: Vec<Command>,
    memory: HashMap<String, Memo>,
    ineffective: Vec<(Subsystem, String)>,
}

impl Outbox {
    /// Consigne numérique : envoyée si elle diffère d'au moins `min_step` du dernier envoi, ou si
    /// elle arrive à 0 ou à 100 (le dernier petit pas vers l'arrêt ou le grand ouvert part toujours).
    /// Écrite au centième, ou au millième si `min_step` est plus fin que le centième.
    pub fn number(&mut self, subsystem: Subsystem, variable: &str, value: f64, min_step: f64, clock: f64) {
        if !value.is_finite() {
            return;
        }
        let end = SCALE_ENDS.into_iter().find(|e| (value - e).abs() < END_SNAP);
        let decimals = if min_step < 0.0099 { 1000.0 } else { 100.0 };
        let value = end.unwrap_or((value * decimals).round() / decimals);
        if let Some(Memo { value: CommandValue::Number(last), .. }) = self.memory.get(variable) {
            let moved = (value - last).abs();
            let reaches_end = end.is_some() && moved >= END_SNAP;
            if moved < min_step && !reaches_end {
                return;
            }
        }
        self.push(subsystem, variable.to_string(), CommandValue::Number(value), variable.to_string(), clock, 1);
    }

    /// Consigne entière : envoyée si elle a changé.
    pub fn integer(&mut self, subsystem: Subsystem, variable: &str, value: i64, clock: f64) {
        if let Some(Memo { value: CommandValue::Integer(last), .. }) = self.memory.get(variable)
            && *last == value
        {
            return;
        }
        self.push(subsystem, variable.to_string(), CommandValue::Integer(value), variable.to_string(), clock, 1);
    }

    /// Interrupteur marche / arrêt, vérifié par relecture quand le jeu la fournit.
    pub fn switch(&mut self, subsystem: Subsystem, variable: &str, desired: bool, readback: Option<bool>, clock: f64) {
        let value = CommandValue::Bool(desired);
        self.ensure(subsystem, variable.to_string(), value, variable.to_string(), readback.map(|r| r == desired), clock);
    }

    /// Commande texte d'un état (ex. `START` / `STOP`), vérifiée par relecture quand c'est possible.
    pub fn state(&mut self, subsystem: Subsystem, variable: &str, value: &str, satisfied: Option<bool>, clock: f64) {
        let value = CommandValue::Text(value.to_string());
        self.ensure(subsystem, variable.to_string(), value, variable.to_string(), satisfied, clock);
    }

    /// Vanne : `VALVE_OPEN`, `VALVE_CLOSE` ou `VALVE_OFF` avec le nom de la vanne, vérifié par
    /// relecture de VALVE_PANEL_JSON quand elle est disponible.
    pub fn valve(&mut self, subsystem: Subsystem, valve: &str, action: ValveAction, readback: Option<&ValveState>, clock: f64) {
        let key = format!("VALVE:{valve}");
        let satisfied = readback.map(|v| action.satisfied_by(v));
        // La valeur mémorisée distingue l'action (le nom de variable change d'une action à l'autre).
        let memo_value = CommandValue::Text(format!("{}:{valve}", action.variable()));
        if satisfied == Some(true) {
            if let Some(m) = self.memory.get_mut(&key) {
                m.attempts = 0;
            }
            return;
        }
        if !self.should_send(&key, &memo_value, satisfied, clock, subsystem) {
            return;
        }
        let attempts = self.next_attempt(&key, &memo_value);
        self.pending.push(Command {
            subsystem,
            variable: action.variable().to_string(),
            value: CommandValue::Text(valve.to_string()),
            key: key.clone(),
            trial: false,
        });
        self.memory.insert(key, Memo { subsystem, value: memo_value, at: clock, attempts });
    }

    /// Bouton (SCRAM…) : envoie `True` une fois ; c'est à l'appelant de ne pas répéter.
    pub fn press(&mut self, subsystem: Subsystem, variable: &str, clock: f64) {
        self.push(subsystem, variable.to_string(), CommandValue::Bool(true), variable.to_string(), clock, 1);
    }

    /// Oublie les derniers envois d'un sous-système (au passage en AUTO, tout est renvoyé une fois).
    pub fn forget(&mut self, subsystem: Subsystem) {
        self.memory.retain(|_, m| m.subsystem != subsystem);
    }

    /// Oublie un envoi (commande en échec : elle sera retentée au cycle suivant).
    pub fn forget_key(&mut self, key: &str) {
        self.memory.remove(key);
    }

    pub fn forget_all(&mut self) {
        self.memory.clear();
    }

    /// Commandes du cycle, sans doublon (pour une même clé, la dernière gagne).
    pub fn take(&mut self) -> Vec<Command> {
        let mut out: Vec<Command> = Vec::new();
        for cmd in self.pending.drain(..) {
            out.retain(|c| c.key != cmd.key);
            out.push(cmd);
        }
        out
    }

    /// Commandes restées sans effet après plusieurs essais, depuis le dernier appel.
    pub fn take_ineffective(&mut self) -> Vec<(Subsystem, String)> {
        std::mem::take(&mut self.ineffective)
    }

    fn ensure(&mut self, subsystem: Subsystem, variable: String, value: CommandValue, key: String, satisfied: Option<bool>, clock: f64) {
        if satisfied == Some(true) {
            if let Some(m) = self.memory.get_mut(&key) {
                m.attempts = 0;
                m.value = value;
            }
            return;
        }
        if !self.should_send(&key, &value, satisfied, clock, subsystem) {
            return;
        }
        let attempts = self.next_attempt(&key, &value);
        self.push(subsystem, variable, value, key, clock, attempts);
    }

    /// Décide s'il faut (re)envoyer une commande d'état non satisfaite.
    fn should_send(&mut self, key: &str, value: &CommandValue, satisfied: Option<bool>, clock: f64, subsystem: Subsystem) -> bool {
        match self.memory.get(key) {
            Some(m) if &m.value == value => {
                if satisfied.is_none() {
                    return false; // Pas de relecture possible : on se fie au dernier envoi.
                }
                if clock - m.at < RETRY_S {
                    return false;
                }
                if m.attempts >= MAX_ATTEMPTS {
                    if !self.ineffective.iter().any(|(_, k)| k == key) {
                        self.ineffective.push((subsystem, key.to_string()));
                    }
                    return false;
                }
                true
            }
            _ => true,
        }
    }

    fn next_attempt(&self, key: &str, value: &CommandValue) -> u32 {
        match self.memory.get(key) {
            Some(m) if &m.value == value => m.attempts + 1,
            _ => 1,
        }
    }

    fn push(&mut self, subsystem: Subsystem, variable: String, value: CommandValue, key: String, clock: f64, attempts: u32) {
        self.memory.insert(key.clone(), Memo { subsystem, value: value.clone(), at: clock, attempts });
        self.pending.push(Command { subsystem, variable, value, key, trial: false });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_des_valeurs() {
        let mut s = CommandSettings::default();
        assert_eq!(CommandValue::Number(65.0).format(&s), "65");
        assert_eq!(CommandValue::Number(65.256).format(&s), "65.256");
        assert_eq!(CommandValue::Number(-0.0001).format(&s), "0");
        assert_eq!(CommandValue::Bool(true).format(&s), "True");
        s.decimal = DecimalStyle::Comma;
        s.bools = BoolStyle::Digit;
        assert_eq!(CommandValue::Number(12.5).format(&s), "12,5");
        assert_eq!(CommandValue::Bool(false).format(&s), "0");
    }

    #[test]
    fn precision_selon_le_pas() {
        let mut out = Outbox::default();
        out.number(Subsystem::Primary, "POMPE", 65.2567, 0.1, 0.0);
        out.number(Subsystem::Rods, "RODS_ALL_POS_ORDERED", 65.2567, 0.001, 0.0);
        let values: Vec<CommandValue> = out.take().into_iter().map(|c| c.value).collect();
        assert!(values.contains(&CommandValue::Number(65.26)) && values.contains(&CommandValue::Number(65.257)), "{values:?}");
    }

    #[test]
    fn pas_minimal_et_doublons() {
        let mut out = Outbox::default();
        out.number(Subsystem::Rods, "RODS_ALL_POS_ORDERED", 40.0, 0.1, 0.0);
        out.number(Subsystem::Rods, "RODS_ALL_POS_ORDERED", 40.05, 0.1, 0.5);
        out.number(Subsystem::Safety, "RODS_ALL_POS_ORDERED", 50.0, 0.1, 0.5);
        let cmds = out.take();
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].value, CommandValue::Number(50.0));
        out.number(Subsystem::Rods, "RODS_ALL_POS_ORDERED", 50.05, 0.1, 1.0);
        assert!(out.take().is_empty());
    }

    #[test]
    fn le_dernier_petit_pas_vers_0_ou_100_part_toujours() {
        // Défaut corrigé : une pompe de GV qui descendait vers 0 restait à 0,32 % (pas minimal 0,5).
        let var = "COOLANT_SEC_CIRCULATION_PUMP_0_ORDERED_SPEED";
        let mut out = Outbox::default();
        out.number(Subsystem::SteamGen, var, 0.32, 0.5, 0.0);
        assert_eq!(out.take().len(), 1);
        out.number(Subsystem::SteamGen, var, 0.1, 0.5, 0.5);
        assert!(out.take().is_empty(), "petit pas ordinaire : pas envoyé");
        out.number(Subsystem::SteamGen, var, 0.0, 0.5, 1.0);
        let cmds = out.take();
        assert_eq!(cmds.len(), 1, "arrivée à 0 : envoyée");
        assert_eq!(cmds[0].value, CommandValue::Number(0.0));
        out.number(Subsystem::SteamGen, var, 0.0, 0.5, 1.5);
        out.number(Subsystem::SteamGen, var, 1e-9, 0.5, 2.0);
        assert!(out.take().is_empty(), "déjà à 0 : rien à renvoyer");

        // Même chose vers le haut : 99,7 % → 100 % (grand ouvert).
        out.number(Subsystem::SteamGen, var, 99.7, 0.5, 3.0);
        assert_eq!(out.take().len(), 1);
        out.number(Subsystem::SteamGen, var, 100.0 - 1e-9, 0.5, 3.5);
        let cmds = out.take();
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].value, CommandValue::Number(100.0), "posée exactement sur 100");
        out.number(Subsystem::SteamGen, var, 99.8, 0.5, 4.0);
        assert!(out.take().is_empty(), "en repartant du bout, le pas minimal compte de nouveau");
    }

    #[test]
    fn interrupteur_verifie_par_relecture() {
        let mut out = Outbox::default();
        let var = "CONDENSER_CIRCULATION_PUMP_SWITCH";
        out.switch(Subsystem::Condenser, var, true, Some(true), 0.0);
        assert!(out.take().is_empty(), "déjà dans le bon état");
        out.switch(Subsystem::Condenser, var, true, Some(false), 0.0);
        assert_eq!(out.take().len(), 1);
        out.switch(Subsystem::Condenser, var, true, Some(false), 5.0);
        assert!(out.take().is_empty(), "attend avant de réessayer");
        let mut clock = 5.0;
        for _ in 0..5 {
            clock += RETRY_S + 1.0;
            out.switch(Subsystem::Condenser, var, true, Some(false), clock);
            let _ = out.take();
        }
        assert_eq!(out.take_ineffective().len(), 1);
    }

    #[test]
    fn vanne() {
        let mut out = Outbox::default();
        let off = ValveState { position: 0.0, actuator: "OFF".into(), opened: Some(false), closed: Some(true) };
        out.valve(Subsystem::Pressurizer, "Valvula_Pressurizer_Spray", ValveAction::Off, Some(&off), 0.0);
        assert!(out.take().is_empty());
        out.valve(Subsystem::Pressurizer, "Valvula_Pressurizer_Spray", ValveAction::Close, Some(&off), 0.0);
        assert!(out.take().is_empty(), "vanne déjà fermée, même si l'actionneur est au repos");
        out.valve(Subsystem::Pressurizer, "Valvula_Pressurizer_Spray", ValveAction::Open, Some(&off), 0.0);
        let cmds = out.take();
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].variable, "VALVE_OPEN");
        assert_eq!(cmds[0].value, CommandValue::Text("Valvula_Pressurizer_Spray".into()));
    }
}
