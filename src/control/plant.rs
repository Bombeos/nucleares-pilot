//! Vue typée de la centrale, construite à chaque lecture à partir des variables du jeu.
//!
//! Les noms des variables viennent de la liste réelle du jeu (V 2.2.26.227, `data/variables_list.txt`).
//! Une variable absente ou illisible donne `None` : les automatismes concernés se mettent alors en attente.

use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::Arc;

use serde_json::Value as Json;

use super::cells::RodBank;
use super::inventory::Inventory;
use super::savegame::SaveNote;
use super::wear::{Part, WearReport};
use crate::lang::{Joined, Text, text};
use crate::telemetry::Value;

pub type Values = BTreeMap<String, Value>;

/// Nombre de boucles (pompe primaire, GV, pompe secondaire, turbine) d'une centrale complète.
pub const LOOPS: usize = 3;

/// Statut d'une pompe renvoyé par le jeu : 4 = non installée (ou module hors service).
pub const PUMP_NOT_INSTALLED: i64 = 4;
/// Statut d'une pompe secondaire en surcharge (elle tourne quand même).
pub const PUMP_OVERLOADED: i64 = 6;
/// Pression d'un GV au-dessus de laquelle il contient de la vapeur : son circuit est en service (bar).
pub const LOOP_STEAM_BAR: f64 = 5.0;
/// Statut « à sec » ou « surcharge » renvoyé par le jeu : 1 = problème actif.
pub const PUMP_PROBLEM: i64 = 1;
/// Bancs de résistances du poste électrique (RESISTOR_BANK_01 à 04).
pub const BANKS: usize = 4;

/// Valeur numérique d'une variable (les booléens valent 1 ou 0, les textes sont relus).
pub fn num(values: &Values, name: &str) -> Option<f64> {
    match values.get(name)? {
        Value::Number(n) => Some(*n),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Text(t) => match Value::from_text(t) {
            Value::Number(n) => Some(n),
            _ => None,
        },
        Value::Null | Value::Json(_) => None,
    }
}

/// Valeur booléenne d'une variable (`true`, `1`, `"True"`…).
pub fn flag(values: &Values, name: &str) -> Option<bool> {
    match values.get(name)? {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => Some(*n != 0.0),
        Value::Text(t) => match t.trim().to_ascii_lowercase().as_str() {
            "true" | "on" | "yes" => Some(true),
            "false" | "off" | "no" => Some(false),
            _ => None,
        },
        Value::Null | Value::Json(_) => None,
    }
}

pub fn string<'a>(values: &'a Values, name: &str) -> Option<&'a str> {
    match values.get(name)? {
        Value::Text(t) => Some(t.as_str()),
        _ => None,
    }
}

fn status(values: &Values, name: &str) -> Option<i64> {
    num(values, name).map(|n| n.round() as i64)
}

/// Texte d'une variable, s'il n'est pas vide.
fn non_empty(values: &Values, name: &str) -> Option<String> {
    let t = string(values, name)?.trim();
    (!t.is_empty() && !t.eq_ignore_ascii_case("null")).then(|| t.to_string())
}

/// Découpe ALARMS_ACTIVE (texte vide quand tout va bien) en alarmes séparées.
pub fn parse_alarms(raw: &str) -> Vec<String> {
    raw.split([',', ';', '|', '\n'])
        .map(|a| a.trim().trim_matches(['[', ']', '"', '\'']).trim())
        .filter(|a| !a.is_empty() && !a.eq_ignore_ascii_case("null"))
        .map(str::to_string)
        .collect()
}

/// Statuts de pompe qui veulent dire « en marche » : 1 = en montée de vitesse, 2 = à la vitesse
/// demandée (même 0 %), 6 = en surcharge. Dans le jeu, une pompe de circulation n'est « en marche »
/// que si le joueur a mis son interrupteur sur marche, qu'elle a du courant et qu'elle n'est ni en
/// construction, ni en maintenance, ni détruite. L'API ne peut pas allumer l'interrupteur.
pub fn pump_running(status: i64) -> bool {
    status == 1 || status == 2 || status == PUMP_OVERLOADED
}

/// État d'une pompe lu dans la partie `pumps` de VALVE_PANEL_JSON (repérée par son `ID` :
/// PumpNuc_1 à 3 pour les pompes primaires, PumpCon_1 à 3 pour les pompes secondaires).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PumpPanelState {
    pub active: Option<bool>,
    /// « EnergySufficent » (orthographe du jeu) : la pompe a du courant.
    pub energy: Option<bool>,
    pub maintenance: Option<bool>,
    pub construction: Option<bool>,
    pub destroyed: Option<bool>,
    pub flooded: Option<bool>,
    /// Débit à fond (L/min), améliorations comprises : deuxième valeur de `Flow`, après la vitesse.
    pub capacity: Option<f64>,
}

impl PumpPanelState {
    /// La pompe existe pour de bon (ni en construction, ni détruite).
    pub fn built(&self) -> bool {
        self.construction != Some(true) && self.destroyed != Some(true)
    }
}

/// Plus petite vitesse qui fait tourner une pompe de circulation. Le jeu ne garde que la partie
/// entière de la vitesse demandée (journal du 17/12 : 1,53 → 1, 0,75 → 0) ; à 0 %, il affiche la
/// pompe arrêtée (statut 0, « Active » et « EnergySufficent » faux dans le tableau des pompes) même
/// si son interrupteur est sur marche, et elle repart d'elle-même dès qu'on lui redemande 1 %.
pub const PUMP_MIN_ORDER: f64 = 1.0;

/// La pompe ne tourne pas seulement parce qu'on lui demande 0 % (pas de panne, pas de travaux) :
/// le jeu l'affiche arrêtée, mais elle repartira seule dès qu'on lui redonnera de la vitesse, si son
/// interrupteur est sur marche (ce que le jeu ne laisse pas voir à 0 %).
pub fn pump_parked(status: Option<i64>, ordered: Option<f64>, panel: Option<&PumpPanelState>) -> bool {
    status == Some(0)
        && ordered.is_some_and(|o| o < PUMP_MIN_ORDER)
        && panel.is_none_or(|p| p.built() && p.flooded != Some(true) && p.maintenance != Some(true))
}

/// Pourquoi une pompe de circulation ne tourne pas, d'après le tableau des pompes et la vitesse
/// demandée (lue dans le jeu). Le jeu met « EnergySufficent » à faux dès qu'une pompe ne tourne pas
/// (interrupteur sur arrêt ou 0 % demandé) : seul « Active » vrai sans courant dit une vraie coupure.
pub fn pump_off_reason(panel: Option<&PumpPanelState>, ordered: Option<f64>) -> Text {
    match panel {
        Some(p) if p.destroyed == Some(true) => text!("détruite"),
        Some(p) if p.construction == Some(true) => text!("en construction"),
        Some(p) if p.flooded == Some(true) => text!("noyée"),
        Some(p) if p.maintenance == Some(true) => text!("en maintenance"),
        _ if ordered.is_some_and(|o| o < PUMP_MIN_ORDER) => {
            text!("à 0 % : le jeu l'affiche arrêtée tant qu'on ne lui demande pas au moins 1 %, elle repart d'elle-même dès qu'on lui redonne de la vitesse")
        }
        Some(p) if p.active == Some(true) && p.energy == Some(false) => {
            text!("sans courant (vérifie l'alimentation électrique de la salle des pompes)")
        }
        _ => {
            text!("interrupteur sur arrêt (ou pas de courant) : allume-la toi-même sur le panneau des pompes de circulation (le pilote ne peut pas, l'API ne règle que sa vitesse)")
        }
    }
}

/// Version courte de [`pump_off_reason`].
pub fn pump_off_short(panel: Option<&PumpPanelState>, ordered: Option<f64>) -> Text {
    match panel {
        Some(p) if p.destroyed == Some(true) => text!("détruite"),
        Some(p) if p.construction == Some(true) => text!("en construction"),
        Some(p) if p.flooded == Some(true) => text!("noyée"),
        Some(p) if p.maintenance == Some(true) => text!("en maintenance"),
        _ if ordered.is_some_and(|o| o < PUMP_MIN_ORDER) => text!("à 0 %"),
        Some(p) if p.active == Some(true) && p.energy == Some(false) => text!("sans courant"),
        _ => text!("interrupteur sur arrêt ou sans courant"),
    }
}

/// ID d'une pompe primaire dans le tableau des pompes.
pub fn primary_pump_id(i: usize) -> String {
    format!("PumpNuc_{}", i + 1)
}
/// ID d'une pompe secondaire (alimentation d'un GV) dans le tableau des pompes.
pub fn secondary_pump_id(i: usize) -> String {
    format!("PumpCon_{}", i + 1)
}
/// ID de la pompe de circulation du condenseur dans le tableau des pompes.
pub const CIRCULATION_PUMP_ID: &str = "PumpRef_1";

#[derive(Debug, Clone, Default)]
pub struct PrimaryPump {
    pub installed: bool,
    /// COOLANT_CORE_CIRCULATION_PUMP_x_CAPACITY (3 000 dans le jeu de l'auteur) : grandit avec les améliorations.
    pub capacity: Option<f64>,
    pub ordered: Option<f64>,
    pub speed: Option<f64>,
    pub status: Option<i64>,
    pub dry: bool,
    pub overload: bool,
    /// État lu dans le tableau des pompes (courant, construction…), s'il est connu.
    pub panel: Option<PumpPanelState>,
}

impl PrimaryPump {
    /// La pompe tourne (interrupteur sur marche, courant).
    pub fn running(&self) -> bool {
        self.status.is_some_and(pump_running)
    }

    /// Elle est à 0 % demandé : le jeu la dit arrêtée, même allumée (voir [`pump_parked`]).
    pub fn parked(&self) -> bool {
        pump_parked(self.status, self.ordered, self.panel.as_ref())
    }

    /// Pourquoi elle ne tourne pas (voir [`pump_off_reason`]).
    pub fn off_reason(&self) -> Text {
        pump_off_reason(self.panel.as_ref(), self.ordered)
    }
}

#[derive(Debug, Clone, Default)]
pub struct SteamLoop {
    /// Circuit présent : pompe secondaire et GV installés (ni en construction, ni détruits).
    pub installed: bool,
    /// Circuit en service : sa pompe primaire ou sa pompe secondaire tourne, sa turbine tourne ou son
    /// GV est sous pression. Seuls ces circuits sont conduits par le pilote (GV, condenseur, turbines).
    /// Calculé ici d'après l'instant ; le pilote le garde encore un moment quand tout s'arrête
    /// ([`LoopTracker`]).
    pub in_service: bool,
    /// Ce qui montre que le circuit est en service (pour l'affichage).
    pub service_reason: Option<Text>,
    /// COOLANT_SEC_CIRCULATION_PUMP_x_STATUS : 0 arrêtée (interrupteur, courant, ou 0 % demandé…),
    /// 1 en montée, 2 à sa vitesse, 3 maintenance, 4 absente, 6 surcharge.
    pub pump_status: Option<i64>,
    /// État de la pompe secondaire dans le tableau des pompes, s'il est connu.
    pub pump_panel: Option<PumpPanelState>,
    /// STEAM_GEN_x_STATUS : 2 normal, 3 intégrité nulle, 4 absent.
    pub sg_status: Option<i64>,
    pub sg_liquid: Option<f64>,
    pub sg_volume: Option<f64>,
    pub sg_pressure: Option<f64>,
    pub sg_temperature: Option<f64>,
    pub sg_evaporated: Option<f64>,
    /// STEAM_GEN_x_OUTLET : vapeur qui sort du GV vers les turbines et le contournement (kg/min d'après auto_nuke).
    pub sg_outlet: Option<f64>,
    /// STEAM_GEN_x_INLET : eau qui revient du condenseur dans le GV, poussée par la pompe secondaire.
    pub sg_inlet: Option<f64>,
    /// STEAM_GEN_x_BOILING_POINT : température d'ébullition à la pression du GV (°C).
    pub sg_boiling_point: Option<f64>,
    /// STEAM_GEN_x_VENT_SWITCH : évent du GV (vapeur vers l'air libre). `true` = ouvert : à l'arrêt à
    /// froid, le jeu l'affiche `True` avec « PurgeValveOpen: true » dans VALVE_PANEL_JSON.
    pub vent_open: Option<bool>,
    /// COOLANT_SEC_CIRCULATION_PUMP_x_CAPACITY (90 dans le jeu de l'auteur) : grandit avec les améliorations.
    pub pump_capacity: Option<f64>,
    pub pump_ordered: Option<f64>,
    pub pump_speed: Option<f64>,
    pub pump_dry: bool,
    pub pump_overload: bool,
    pub turbine_installed: bool,
    pub mscv_actual: Option<f64>,
    pub bypass_actual: Option<f64>,
    pub rpm: Option<f64>,
    /// STEAM_TURBINE_x_PRESSURE : vapeur dans la turbine (bar). Elle y reste après l'arrêt ; évent ouvert, elle
    /// tombe à 1 bar, la pression de l'air.
    pub turbine_pressure: Option<f64>,
    /// STEAM_TURBINE_x_TORQUE : couple de la turbine (% de son couple max). Dans le jeu, une turbine
    /// découplée n'accélère qu'au-dessus de 10 % ; en dessous, elle ralentit vite.
    pub torque: Option<f64>,
    /// GENERATOR_x_KW : puissance de l'alternateur. Le jeu la calcule d'après le couple et la vitesse,
    /// **disjoncteur ouvert ou fermé** : une turbine découplée qui accélère affiche des MW qui ne vont
    /// pas au réseau.
    pub generator_kw: Option<f64>,
    pub generator_hz: Option<f64>,
    /// GENERATOR_x_BREAKER : `true` = disjoncteur ouvert (alternateur découplé). Vérifié dans le code du
    /// jeu (IsBreakerAbierto).
    pub breaker_open: Option<bool>,
    /// Alternateur couplé au réseau : disjoncteur fermé. La production mesurée ne sert que si le jeu
    /// ne donne pas l'état du disjoncteur.
    pub coupled: bool,
    /// Mode maintenance : la turbine de ce circuit se décharge pour être découplée, les autres prennent
    /// le relais (voir [`super::maintenance`]).
    pub retiring: bool,
    /// Mode maintenance : la pompe primaire de ce circuit est conduite par lui.
    pub held: bool,
}

impl SteamLoop {
    /// Puissance envoyée au réseau par cet alternateur (kW) : 0 s'il est découplé.
    pub fn grid_kw(&self) -> f64 {
        if self.coupled { self.generator_kw.unwrap_or(0.0).max(0.0) } else { 0.0 }
    }

    /// La pompe secondaire tourne (interrupteur sur marche, courant).
    pub fn pump_running(&self) -> bool {
        self.pump_status.is_some_and(pump_running)
    }

    /// La pompe secondaire est à l'arrêt parce qu'on lui demande 0 % : elle repartira seule dès
    /// qu'on lui redonnera de la vitesse (voir [`pump_parked`]).
    pub fn pump_parked(&self) -> bool {
        pump_parked(self.pump_status, self.pump_ordered, self.pump_panel.as_ref())
    }

    /// Pourquoi la pompe secondaire ne tourne pas (voir [`pump_off_reason`]).
    pub fn pump_off_reason(&self) -> Text {
        pump_off_reason(self.pump_panel.as_ref(), self.pump_ordered)
    }

    /// Version courte de [`Self::pump_off_reason`].
    pub fn pump_off_short(&self) -> Text {
        pump_off_short(self.pump_panel.as_ref(), self.pump_ordered)
    }
}

#[derive(Debug, Clone, Default)]
pub struct CondenserState {
    pub vacuum: Option<f64>,
    pub pressure: Option<f64>,
    pub temperature: Option<f64>,
    pub volume: Option<f64>,
    pub circ_switch: Option<bool>,
    pub circ_ordered: Option<f64>,
    pub circ_speed: Option<f64>,
    pub circ_overload: bool,
    pub vacuum_pump_active: Option<bool>,
    pub vacuum_pump_mode: Option<String>,
    pub makeup_switch: Option<bool>,
    pub ejector_operational_ordered: Option<f64>,
    /// CONDENSER_CIRCULATION_PUMP_ACTIVE : la pompe de circulation tourne vraiment.
    pub circ_active: Option<bool>,
    /// FREIGHT_PUMP_CONDENSER_ACTIVE : la pompe d'appoint tourne vraiment.
    pub makeup_active: Option<bool>,
    /// CONDENSER_VACUUM_RELIEF_VALVE_OPENING : ouverture du casse-vide (%).
    pub relief_opening: Option<f64>,
    /// VACUUM_RETENTION_TANK_VOLUME / _PRESSURE : réservoir de rétention du train de vide, où se
    /// condensent la vapeur aspirée et la vapeur motrice des éjecteurs (2 000 dans VALVE_PANEL_JSON).
    pub retention_volume: Option<f64>,
    pub retention_pressure: Option<f64>,
    /// STEAM_EJECTOR_MOTIVE : vapeur motrice arrivant aux éjecteurs.
    pub ejector_motive: Option<f64>,
    /// STEAM_EJECTOR_STARTUP_MOTIVE_VALVE_ORDERED : vanne motrice de démarrage (vapeur des GV), %.
    pub ejector_startup_ordered: Option<f64>,
    /// STEAM_EJECTOR_CONDENSER_RETURN_VALVE_ORDERED : vanne de retour au condenseur (vidange de la rétention), %.
    pub return_ordered: Option<f64>,
}

/// État d'une vanne lu dans VALVE_PANEL_JSON.
#[derive(Debug, Clone, PartialEq)]
pub struct ValveState {
    /// Ouverture (%).
    pub position: f64,
    /// Commande de l'actionneur : « OPEN », « CLOSE » ou « OFF » (le jeu décide).
    pub actuator: String,
    /// `State.IsOpened` / `State.IsClosed` du jeu.
    pub opened: Option<bool>,
    pub closed: Option<bool>,
}

/// Tableau des vannes et des pompes lu dans VALVE_PANEL_JSON. Il se lit comme la table des vannes
/// (`panel.get("VALVULA_…")`) ; les pompes sont dans `pumps`, repérées par leur ID (PumpCon_1…).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ValvePanel {
    pub valves: BTreeMap<String, ValveState>,
    pub pumps: BTreeMap<String, PumpPanelState>,
    /// État de chaque banc de résistances, lu dans RESISTOR_BANKS_JSON (relu avec le tableau des
    /// vannes : le lot de variables du jeu ne contient pas les variables `_JSON`).
    pub resistor_banks: Option<[BankState; BANKS]>,
    /// Volumes maximaux des cuves (partie `vessels`), quand le jeu les donne.
    pub vessels: VesselVolumes,
    /// Débit que passe la tuyauterie primaire de chaque circuit (partie `pipes`, L/min).
    pub primary_pipes: [Option<f64>; LOOPS],
    /// Débit que passe la tuyauterie de circulation du condenseur (L/min).
    pub condenser_pipe: Option<f64>,
    /// Usure des composants (MAINTENANCE_REPORT_HTML, relu avec le tableau des vannes).
    pub wear: Option<WearReport>,
    /// Puissance des équipements électriques (INVENTORY_HTML, relu en même temps que l'usure).
    pub inventory: Option<Inventory>,
    /// Sauvegardes du jeu trouvées sur ce PC (relues avec le tableau des vannes) ; vide si le jeu
    /// tourne ailleurs.
    pub saves: Arc<[SaveNote]>,
}

/// Volume maximal des cuves que le pilote conduit, lu dans la partie `vessels` de VALVE_PANEL_JSON
/// (`"Volume": [actuel, max]`). Le pilote s'en sert à la place des capacités des réglages, qui ne
/// servent plus qu'en secours (jeu qui ne les donne pas, tableau pas encore lu).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VesselVolumes {
    /// GV de chaque circuit (`SteamGenerators_1`…, 60 000 dans le jeu du 16/12).
    pub sg: [Option<f64>; LOOPS],
    /// Condenseur (nom traduit : « Condenseur », 360 000).
    pub condenser: Option<f64>,
    /// Réservoir de rétention du condenseur (2 000).
    pub retention: Option<f64>,
    /// Eau (L) des deux cuves de [`POOL_CAPACITY`] : la piscine du cœur et la réserve du circuit primaire (CST).
    /// Leurs noms sont traduits : voir [`Plant::pool_level`].
    pub pool_or_store: Option<[f64; 2]>,
}

/// Capacité de la piscine du cœur (L). Une seule autre cuve du jeu a la même, le CST.
pub const POOL_CAPACITY: f64 = 150_000.0;

impl VesselVolumes {
    /// Lit la partie `vessels`. Les GV se repèrent par leur clé (`SteamGenerators_N`) ; le condenseur
    /// et sa rétention par leur nom traduit (« Condenseur », « Réservoir de rétention du
    /// condenseur », « Condenser »…) : des cuves dont le nom contient « ondens », la plus grande est
    /// le condenseur, la plus petite la rétention.
    pub fn parse(vessels: &serde_json::Map<String, Json>) -> Self {
        let max_volume = |v: &Json| {
            v.get("Volume").and_then(Json::as_array).and_then(|a| a.get(1)).and_then(Json::as_f64).filter(|m| m.is_finite() && *m > 0.0)
        };
        let mut out = Self::default();
        let mut condenser_side: Vec<f64> = Vec::new();
        let mut pool_sized: Vec<f64> = Vec::new();
        for (name, v) in vessels {
            let Some(max) = max_volume(v) else { continue };
            if (max - POOL_CAPACITY).abs() < 1.0 {
                pool_sized.extend(v["Volume"][0].as_f64().filter(|l| l.is_finite()));
            }
            if let Some(n) = name.strip_prefix("SteamGenerators_").and_then(|n| n.trim().parse::<usize>().ok()) {
                if (1..=LOOPS).contains(&n) {
                    out.sg[n - 1] = Some(max);
                }
            } else if name.to_lowercase().contains("ondens") {
                condenser_side.push(max);
            }
        }
        condenser_side.sort_by(f64::total_cmp);
        if let Some(&largest) = condenser_side.last() {
            out.condenser = Some(largest);
        }
        if condenser_side.len() >= 2 && condenser_side[0] < condenser_side[condenser_side.len() - 1] {
            out.retention = Some(condenser_side[0]);
        }
        out.pool_or_store = pool_sized.try_into().ok();
        out
    }
}

/// État d'un banc de résistances lu dans RESISTOR_BANKS_JSON.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BankState {
    /// « IsInstalled » du jeu (en fait sa situation, voir [`BankState::label`]).
    pub situation: Option<i64>,
    /// Température du banc (°C) : vers 20 °C au repos, elle monte avec la charge.
    pub temperature: Option<f64>,
}

impl BankState {
    /// Situations renvoyées par le jeu (TransformacionInternaDeEnergia.GetSituacionResistor).
    pub const ABSENT_OR_OFF: i64 = 0;
    pub const CONNECTED: i64 = 1;
    pub const DESTROYED: i64 = 2;
    pub const DISCONNECTED: i64 = 3;

    pub fn connected(&self) -> bool {
        self.situation == Some(Self::CONNECTED)
    }

    /// Banc construit (branché ou non), pas détruit.
    pub fn present(&self) -> bool {
        matches!(self.situation, Some(Self::CONNECTED | Self::DISCONNECTED))
    }

    pub fn label(&self) -> Text {
        match self.situation {
            Some(Self::CONNECTED) => text!("branché"),
            Some(Self::DESTROYED) => text!("détruit"),
            Some(Self::DISCONNECTED) => text!("débranché"),
            Some(Self::ABSENT_OR_OFF) => text!("absent (ou réseau interne à l'arrêt)"),
            Some(_) => text!("état inconnu"),
            None => text!("état illisible"),
        }
    }
}

/// Lit RESISTOR_BANKS_JSON : `{"resistors":{"Resistor_Bank_01":{"IsInstalled":1,"Temperature":19.6},…}}`.
pub fn parse_resistor_banks(body: &str) -> Option<[BankState; BANKS]> {
    let root: Json = serde_json::from_str(body.trim()).ok()?;
    let banks = root.get("resistors")?.as_object()?;
    Some(std::array::from_fn(|i| {
        let bank = banks.get(&format!("Resistor_Bank_0{}", i + 1));
        BankState {
            situation: bank.and_then(|b| b.get("IsInstalled")).and_then(Json::as_f64).map(|x| x.round() as i64),
            temperature: bank.and_then(|b| b.get("Temperature")).and_then(Json::as_f64).filter(|t| t.is_finite()),
        }
    }))
}

/// Bancs de résistances, lus dans le lot de variables du jeu.
#[derive(Debug, Clone, Default)]
pub struct ResistorReadings {
    /// RESISTOR_BANKS_MAIN_SWITCH : interrupteur principal des bancs.
    pub main_switch: Option<bool>,
    /// RESISTOR_BANK_0x_SWITCH : interrupteur de chaque banc.
    pub switches: [Option<bool>; BANKS],
    /// RES_EFFECTIVELY_DERIVED_ENERGY_MW : puissance absorbée en ce moment (MW).
    pub absorbed_mw: Option<f64>,
    /// RES_DIVERT_SURPLUS_FROM_MW : au-delà de cette puissance (en général la demande du réseau), le
    /// surplus part dans les bancs (MW).
    pub divert_from_mw: Option<f64>,
}

impl Deref for ValvePanel {
    type Target = BTreeMap<String, ValveState>;
    fn deref(&self) -> &Self::Target {
        &self.valves
    }
}

impl FromIterator<(String, ValveState)> for ValvePanel {
    fn from_iter<I: IntoIterator<Item = (String, ValveState)>>(iter: I) -> Self {
        Self { valves: iter.into_iter().collect(), ..Self::default() }
    }
}

/// Débit que la tuyauterie primaire d'un circuit laisse passer (L/min), GV d'origine. Améliorer le GV l'augmente de
/// 10 % par niveau, jusqu'à 1 200.
pub const PRIMARY_PIPE_LPM: f64 = 1000.0;
/// Pompe primaire dont le jeu ne dit pas la capacité : la plus petite (L/min).
const PRIMARY_PUMP_LPM: f64 = 1000.0;
/// Débit que la tuyauterie de circulation du condenseur laisse passer (L/min) : aucune amélioration ne l'augmente.
const CONDENSER_PIPE_LPM: f64 = 60_000.0;

/// Débit que passe le plus étroit des tuyaux dont le nom convient (L/min) : c'est lui qui limite une pompe. Partie `pipes` :
/// nom du tuyau, puis son volume et sa capacité.
fn narrowest_pipe(pipes: &serde_json::Map<String, Json>, wanted: impl Fn(&str) -> bool) -> Option<f64> {
    pipes
        .iter()
        .filter(|(name, _)| wanted(name))
        .filter_map(|(_, pipe)| pipe.get(1)?.as_f64().filter(|lpm| lpm.is_finite() && *lpm > 0.0))
        .reduce(f64::min)
}

/// Tuyaux de chaque circuit primaire : `SUC_BC01_…LOOP_01` avant la pompe, `PRO_BC01_…LOOP_01` après.
fn parse_primary_pipes(pipes: &serde_json::Map<String, Json>) -> [Option<f64>; LOOPS] {
    std::array::from_fn(|i| {
        let n = i + 1;
        let (before, after, end) = (format!("SUC_BC{n:02}_"), format!("PRO_BC{n:02}_"), format!("LOOP_{n:02}"));
        narrowest_pipe(pipes, |name| (name.starts_with(&before) || name.starts_with(&after)) && name.ends_with(&end))
    })
}

/// Lit les parties `valves`, `pumps`, `vessels` et `pipes` de la réponse de VALVE_PANEL_JSON.
pub fn parse_valve_panel(body: &str) -> Option<ValvePanel> {
    let root: Json = serde_json::from_str(body.trim()).ok()?;
    let valves = root.get("valves")?.as_object()?;
    let valves = valves
        .iter()
        .map(|(name, v)| {
            let position = v.get("Value").and_then(Json::as_f64).unwrap_or(f64::NAN);
            let actuator = v.get("Actuator").and_then(Json::as_str).unwrap_or("?").to_ascii_uppercase();
            let state = |key: &str| v.get("State").and_then(|s| s.get(key)).and_then(Json::as_bool);
            (name.clone(), ValveState { position, actuator, opened: state("IsOpened"), closed: state("IsClosed") })
        })
        .collect();
    // Pompes : la clé est le nom interne de l'objet, l'« ID » est celui du tableau (PumpCon_1…).
    let pumps = root
        .get("pumps")
        .and_then(Json::as_object)
        .map(|pumps| {
            pumps
                .iter()
                .map(|(name, v)| {
                    let id = v.get("ID").and_then(Json::as_str).filter(|id| !id.is_empty()).unwrap_or(name).to_string();
                    let state = |key: &str| v.get("State").and_then(|s| s.get(key)).and_then(Json::as_bool);
                    let panel = PumpPanelState {
                        active: state("Active"),
                        energy: state("EnergySufficent").or_else(|| state("EnergySufficient")),
                        maintenance: state("MaintenanceRequired"),
                        construction: state("UnderConstruction"),
                        destroyed: state("Destroyed"),
                        flooded: state("Flooded"),
                        capacity: v.get("Flow").and_then(|flow| flow.get(1)?.as_f64()).filter(|lpm| lpm.is_finite() && *lpm > 0.0),
                    };
                    (id, panel)
                })
                .collect()
        })
        .unwrap_or_default();
    let vessels = root.get("vessels").and_then(Json::as_object).map(VesselVolumes::parse).unwrap_or_default();
    let pipes = root.get("pipes").and_then(Json::as_object);
    let primary_pipes = pipes.map(parse_primary_pipes).unwrap_or_default();
    let condenser_pipe = pipes.and_then(|pipes| narrowest_pipe(pipes, |name| name.starts_with("FTR_CONDENSADOR_")));
    Some(ValvePanel { valves, pumps, vessels, primary_pipes, condenser_pipe, ..ValvePanel::default() })
}

/// Un circuit reste « en service » ce temps (s de jeu) après que plus rien ne le montre (pompe
/// arrêtée le temps d'une manœuvre…), pour ne pas faire clignoter sa conduite.
pub const LOOP_HOLD_S: f64 = 30.0;

/// Suivi des circuits en service, avec un temps de maintien (voir [`LOOP_HOLD_S`]).
#[derive(Debug, Default)]
pub struct LoopTracker {
    last_active: [Option<f64>; LOOPS],
    /// La pompe secondaire a été vue tourner, et depuis elle n'est arrêtée qu'à 0 % demandé : son
    /// interrupteur est sur marche, elle repartira dès qu'on lui redonnera de la vitesse.
    sec_parked_on: [bool; LOOPS],
}

impl LoopTracker {
    /// Complète `in_service` de chaque circuit : un circuit vu en service il y a moins de
    /// [`LOOP_HOLD_S`] le reste, comme celui dont la pompe secondaire a été mise à 0 % après avoir
    /// tourné (GV plein : elle repartira quand le niveau baissera).
    pub fn update(&mut self, plant: &mut Plant, clock: f64) {
        for ((l, last), parked_on) in plant.loops.iter_mut().zip(self.last_active.iter_mut()).zip(self.sec_parked_on.iter_mut()) {
            if l.pump_running() {
                *parked_on = true;
            } else if !l.pump_parked() {
                *parked_on = false;
            }
            if !l.installed {
                *last = None;
                *parked_on = false;
            } else if l.service_reason.is_some() {
                *last = Some(clock);
            } else if *parked_on {
                *last = Some(clock);
                l.in_service = true;
                l.service_reason = Some(text!("pompe secondaire à 0 %, prête à repartir"));
            } else if last.is_some_and(|t| clock - t < LOOP_HOLD_S) {
                l.in_service = true;
                l.service_reason = Some(text!("vient de s'arrêter"));
            }
        }
    }
}

/// Cœur froid sous cette température (°C), si le jeu ne donne pas CORE_TEMP_MIN.
pub const COLD_CORE_C: f64 = 55.0;
/// Une source qui donne moins que ça (kW) ne donne rien.
const SUPPLY_MIN_KW: f64 = 0.5;

/// Courant de la centrale (pompes, vannes, salle de commande), source par source (kW). Le jeu le prend
/// dans cet ordre : les turbines (couplées ou non), les groupes électrogènes, les batteries, puis
/// l'alimentation extérieure pour ce qui manque, seulement si le joueur l'a branchée (interrupteur à clé
/// du panneau d'alimentation interne). L'API ne donne pas cet interrupteur : à 0 kW, on ne sait pas s'il
/// est coupé, ou si la centrale n'en a simplement pas besoin.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InternalSupply {
    pub turbine_kw: Option<f64>,
    pub external_kw: Option<f64>,
    pub diesel_kw: Option<f64>,
    pub battery_kw: Option<f64>,
}

impl InternalSupply {
    fn gives(kw: Option<f64>) -> bool {
        kw.is_some_and(|kw| kw > SUPPLY_MIN_KW)
    }

    /// L'alimentation extérieure donne du courant : elle est donc branchée.
    pub fn on_external(&self) -> bool {
        Self::gives(self.external_kw)
    }

    /// Ni turbine, ni alimentation extérieure : la centrale vit sur ses secours, ou n'a plus rien.
    /// `None` si le jeu ne donne pas ces deux sources.
    pub fn on_backup(&self) -> Option<bool> {
        (self.turbine_kw.is_some() && self.external_kw.is_some())
            .then(|| !Self::gives(self.turbine_kw) && !Self::gives(self.external_kw))
    }

    /// Les groupes électrogènes donnent du courant.
    pub fn on_diesel(&self) -> bool {
        Self::gives(self.diesel_kw)
    }

    /// Les batteries donnent du courant.
    pub fn on_battery(&self) -> bool {
        Self::gives(self.battery_kw)
    }
}

/// Pompe de la piscine du cœur (CORE_POOL_PUMP) : ses codes ne sont pas ceux des autres pompes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolPump {
    Off,
    /// Demandée de la réserve vers la piscine. Une trappe ou une porte ouverte l'empêche de tourner.
    Filling { running: bool },
    /// Demandée de la piscine vers la réserve, bloquée de la même façon.
    Emptying { running: bool },
}

impl PoolPump {
    fn read(code: i64) -> Option<Self> {
        match code {
            1 => Some(Self::Emptying { running: true }),
            2 => Some(Self::Off),
            3 => Some(Self::Filling { running: true }),
            4 => Some(Self::Emptying { running: false }),
            5 => Some(Self::Filling { running: false }),
            _ => None,
        }
    }
}

/// Emplacements de combustible du cœur.
pub const FUEL_BAYS: usize = 9;

/// Un emplacement de combustible du cœur (CORE_BAY_1 à 9), voir [`super::cells`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FuelBay {
    pub state: Option<i64>,
    pub hatch_open: Option<bool>,
    /// CORE_FUEL_x_FISSIONABLE : combustible restant (%), nul tant que la cellule n'est pas dans le cœur.
    pub fuel: Option<f64>,
    pub temperature: Option<f64>,
}

impl FuelBay {
    /// Valeurs de CORE_BAY_x_STATE. Un bloc en route entre le haut et le bas est aussi lu « vide », pendant environ 3 s.
    const EMPTY: i64 = 0;
    const LOWERED: i64 = 1;
    const RAISED: i64 = 2;

    pub fn empty(&self) -> bool {
        self.state == Some(Self::EMPTY)
    }
    pub fn lowered(&self) -> bool {
        self.state == Some(Self::LOWERED)
    }
    pub fn raised(&self) -> bool {
        self.state == Some(Self::RAISED)
    }
}

/// Ce que le jeu regarde avant de laisser réparer un composant (voir [`super::maintenance`]).
#[derive(Debug, Clone, Default)]
pub struct ServiceReadings {
    /// CORE_OPERATION_MODE sur SHUTDOWN (le jeu l'envoie en texte, ou 0 dans la lecture groupée).
    pub mode_shutdown: Option<bool>,
    /// CORE_STATE : le combustible réagit.
    pub core_lit: Option<bool>,
    pub bays: [FuelBay; FUEL_BAYS],
    /// PRESSURIZER_HEATERS_ON : en lecture seule, le joueur les coupe lui-même.
    pub heaters_on: Option<bool>,
    /// Groupes diesel en marche.
    pub diesels_running: [Option<bool>; 2],
    /// COOLANT_CORE_QUANTITY_IN_VESSEL : eau dans la cuve du cœur (L).
    pub core_water: Option<f64>,
    /// CORE_PRIMARY_CIRCUIT_COOLING_TANK_VOLUME : réservoir de stockage du circuit primaire (CST, L), où
    /// la pompe de charge prend l'eau du cœur.
    pub primary_store: Option<f64>,
    /// FREIGHT_PUMP_FEEDWATER_SWITCH : pompe de charge du circuit primaire (le jeu la nomme « feedwater »).
    pub core_fill_switch: Option<bool>,
    /// FREIGHT_PUMP_FEEDWATER_ACTIVE : cette pompe tourne vraiment.
    pub core_fill_active: Option<bool>,
    /// CORE_EXTERNAL_COOLANT_RESERVOIR_VOLUME : réservoir extérieur (L), où se remplit le CST.
    pub reservoir: Option<f64>,
    /// FREIGHT_PUMP_INTERNAL_SWITCH : du réservoir extérieur au CST. FREIGHT_PUMP_EXTERNAL_SWITCH : remplit ce
    /// réservoir.
    pub store_pump_switch: Option<bool>,
    pub reservoir_pump_switch: Option<bool>,
    /// CORE_POOL_COOLANT_TANK_VOLUME : réserve de la piscine du cœur (L). Le lot de variables ne donne pas le
    /// niveau de la piscine elle-même : voir [`Plant::pool_level`].
    pub pool_store: Option<f64>,
    pub pool_pump: Option<PoolPump>,
}

impl ServiceReadings {
    fn read(values: &Values) -> Self {
        let mode_shutdown = match string(values, "CORE_OPERATION_MODE") {
            Some(mode) if mode.trim().parse::<f64>().is_err() => Some(mode.trim().eq_ignore_ascii_case("SHUTDOWN")),
            _ => num(values, "CORE_OPERATION_MODE").map(|mode| mode == 0.0),
        };
        Self {
            mode_shutdown,
            core_lit: num(values, "CORE_STATE").map(|state| state != 0.0),
            bays: std::array::from_fn(|i| FuelBay {
                state: status(values, &format!("CORE_BAY_{}_STATE", i + 1)),
                hatch_open: flag(values, &format!("CORE_BAY_{}_HATCH_OPEN", i + 1)),
                fuel: num(values, &format!("CORE_FUEL_{}_FISSIONABLE", i + 1)),
                temperature: num(values, &format!("CORE_FUEL_{}_TEMPERATURE", i + 1)),
            }),
            heaters_on: flag(values, "PRESSURIZER_HEATERS_ON"),
            diesels_running: std::array::from_fn(|i| {
                string(values, &format!("EMERGENCY_GENERATOR_{}_STATUS", i + 1)).map(|s| !s.trim().eq_ignore_ascii_case("INACTIVO"))
            }),
            core_water: num(values, "COOLANT_CORE_QUANTITY_IN_VESSEL"),
            primary_store: num(values, "CORE_PRIMARY_CIRCUIT_COOLING_TANK_VOLUME"),
            core_fill_switch: flag(values, "FREIGHT_PUMP_FEEDWATER_SWITCH"),
            core_fill_active: flag(values, "FREIGHT_PUMP_FEEDWATER_ACTIVE"),
            reservoir: num(values, "CORE_EXTERNAL_COOLANT_RESERVOIR_VOLUME"),
            store_pump_switch: flag(values, "FREIGHT_PUMP_INTERNAL_SWITCH"),
            reservoir_pump_switch: flag(values, "FREIGHT_PUMP_EXTERNAL_SWITCH"),
            pool_store: num(values, "CORE_POOL_COOLANT_TANK_VOLUME"),
            pool_pump: status(values, "CORE_POOL_PUMP").and_then(PoolPump::read),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Plant {
    /// Vitesse du jeu (GAME_SIM_SPEED) : 1 en vitesse normale, 0 en pause, 3 à ×3 ; `None` si absente.
    pub sim_speed: Option<f64>,
    pub core_temp: Option<f64>,
    pub core_temp_max: Option<f64>,
    /// CORE_TEMP_MIN : sous cette température (55 °C chez l'auteur), le jeu dit le cœur froid.
    pub core_temp_min: Option<f64>,
    /// CORE_TEMP_RESIDUAL : le jeu dit le cœur froid (combustible à sa température résiduelle).
    pub core_temp_residual: Option<bool>,
    /// AMBIENT_TEMPERATURE : l'air autour de la centrale (°C).
    pub ambient_temp: Option<f64>,
    pub core_pressure: Option<f64>,
    pub core_pressure_max: Option<f64>,
    pub core_imminent_fusion: bool,
    pub core_steam: bool,
    pub core_high_steam: bool,
    pub core_integrity: Option<f64>,
    /// CORE_READY_FOR_START : affiché avant un démarrage pour apprendre son sens (faux à l'arrêt).
    pub core_ready_for_start: Option<bool>,
    /// Alarmes affichées par le jeu (ALARMS_ACTIVE), une par élément.
    pub game_alarms: Vec<String>,
    /// RODS_STATUS / RODS_DEFORMED quand ils ne sont pas vides.
    pub rods_status: Option<String>,
    pub rods_deformed: Option<String>,
    /// Barres ralenties par la chaleur.
    pub rods_slowed_hot: bool,
    /// RODS_QUANTITY : barres posées dans le cœur, huit par banc.
    pub rods_installed: Option<f64>,
    /// Horloge du jeu en minutes (TIME_STAMP).
    pub time_stamp: Option<f64>,
    /// RODS_POS_ACTUAL tel que renvoyé par le jeu.
    pub rods_game: Option<f64>,
    /// Position des barres que le pilote conduit, en % d'extraction (0 = enfoncées à fond, 100 =
    /// sorties) : la même, sauf si un banc ne suit pas les autres (voir [`super::cells::BankTracker`]).
    pub rods_extraction: Option<f64>,
    /// Banc de barres de chaque cellule.
    pub rod_banks: [RodBank; FUEL_BAYS],
    pub boron_ppm: Option<f64>,
    pub boron_dosage_ordered: Option<f64>,
    pub boron_filter_ordered: Option<f64>,
    pub dosing_pump_dry: bool,
    /// Statut de la pompe de dosage (injection de bore) : 0 arrêtée, 1-2 en marche, 5 sans courant…
    pub dosing_pump_status: Option<i64>,
    /// Statut de la pompe de filtration (0 arrêtée, 1-2 en marche, 5 sans courant…).
    pub filter_pump_status: Option<i64>,
    /// Xénon et iode dans le cœur, en % (CORE_XENON_CUMULATIVE, CORE_IODINE_CUMULATIVE).
    pub xenon: Option<f64>,
    pub iodine: Option<f64>,
    /// Leur production du moment (CORE_XENON_GENERATION, CORE_IODINE_GENERATION), voir `control/xenon.rs`.
    pub xenon_generation: Option<f64>,
    pub iodine_generation: Option<f64>,
    /// CORE_STATE_CRITICALITY : variation lissée de la température, −5 avec le combustible froid.
    pub criticality: Option<f64>,
    /// CORE_FACTOR : chaleur produite au dernier cycle de fission (~0,8 s), nulle cœur éteint. Elle
    /// suit la position des barres sans retard (voir `control/core_model.rs`).
    pub core_factor: Option<f64>,
    /// Difficulté de la partie (GAME_DIFFICULTY) : 2 et plus = avancée (xénon plus lourd, pas d'iode
    /// dans le calcul, pics de puissance comptés dès +0,2).
    pub difficulty: Option<f64>,
    pub pressurizer_pressure: Option<f64>,
    pub pressurizer_operative: Option<f64>,
    pub pressurizer_level: Option<f64>,
    pub primary: [PrimaryPump; LOOPS],
    pub loops: [SteamLoop; LOOPS],
    /// Demande habituelle de la ville, même quand elle n'attend rien ; à suivre : [`Plant::awaited_mw`].
    pub demand_mw: Option<f64>,
    /// La ville n'attend pas de courant en ce moment (voir [`super::city`]).
    pub city_idle: bool,
    /// POWER_MAX_THEORETICAL_PLANT_OUTPUT_MW : puissance installée (somme des alternateurs des turbines installées).
    pub max_output_mw: Option<f64>,
    /// POWER_MAX_THEORETICAL_FINAL_PLANT_OUTPUT_MW : puissance de la centrale complète.
    pub final_output_mw: Option<f64>,
    /// RES_ABSORPTION_CAPACITY_MW : ce que les bancs de résistances branchés peuvent absorber (MW).
    /// Dans le jeu, le courant d'un alternateur découplé (disjoncteur ouvert) n'a pas d'autre sortie :
    /// au-delà de 1 MW par turbine, ce qu'ils n'absorbent pas use l'alternateur (« énergie sans
    /// sortie »), et un banc qui absorbe plus que sa capacité chauffe et s'abîme.
    pub resistor_capacity_mw: Option<f64>,
    /// Bancs de résistances : interrupteurs, puissance absorbée, seuil de dérivation.
    pub resistors: ResistorReadings,
    /// Consommation de la centrale (MW) : POWER_FROM_TURBINE_KW (prise sur les alternateurs) plus
    /// POWER_FROM_EXTERNAL_KW (prise au réseau extérieur), dans les mêmes unités que GENERATOR_x_KW
    /// (≈ 320 kW le 17/12). Le jeu la prend sur la production avant la ville.
    pub plant_consumption_mw: Option<f64>,
    /// D'où vient ce courant, source par source.
    pub supply: InternalSupply,
    pub condenser: CondenserState,
    pub service: ServiceReadings,
    /// Dernier tableau des vannes lu (partagé, pas recopié à chaque lecture).
    pub valves: Arc<ValvePanel>,
    /// Nombre de tableaux des vannes reçus depuis le lancement (celui-ci compris) : l'état des bancs
    /// de résistances y est relu à part, toutes les secondes, et ce compteur dit s'il l'a été
    /// depuis une manœuvre.
    pub valves_reads: u64,
}

impl Plant {
    pub fn from_values(values: &Values, valves: &Arc<ValvePanel>, rods_100_is_inserted: bool) -> Self {
        let rods_game = num(values, "RODS_POS_ACTUAL").or_else(|| num(values, "ROD_BANK_POS_0_ACTUAL"));
        let to_extraction = |p: f64| if rods_100_is_inserted { 100.0 - p } else { p };

        let primary = std::array::from_fn(|i| {
            let st = status(values, &format!("COOLANT_CORE_CIRCULATION_PUMP_{i}_STATUS"));
            let panel = valves.pumps.get(&primary_pump_id(i)).copied();
            PrimaryPump {
                installed: st.is_some_and(|s| s != PUMP_NOT_INSTALLED) && panel.is_none_or(|p| p.built()),
                capacity: num(values, &format!("COOLANT_CORE_CIRCULATION_PUMP_{i}_CAPACITY")),
                ordered: num(values, &format!("COOLANT_CORE_CIRCULATION_PUMP_{i}_ORDERED_SPEED")),
                speed: num(values, &format!("COOLANT_CORE_CIRCULATION_PUMP_{i}_SPEED")),
                status: st,
                dry: status(values, &format!("COOLANT_CORE_CIRCULATION_PUMP_{i}_DRY_STATUS")) == Some(PUMP_PROBLEM),
                overload: status(values, &format!("COOLANT_CORE_CIRCULATION_PUMP_{i}_OVERLOAD_STATUS"))
                    == Some(PUMP_PROBLEM),
                panel,
            }
        });

        let loops = std::array::from_fn(|i| {
            let pump_status = status(values, &format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_STATUS"));
            let pump_panel = valves.pumps.get(&secondary_pump_id(i)).copied();
            let sg_status = status(values, &format!("STEAM_GEN_{i}_STATUS"));
            let breaker_open = flag(values, &format!("GENERATOR_{i}_BREAKER"));
            let generator_kw = num(values, &format!("GENERATOR_{i}_KW"));
            SteamLoop {
                installed: pump_status.is_some_and(|s| s != PUMP_NOT_INSTALLED)
                    && sg_status != Some(PUMP_NOT_INSTALLED)
                    && pump_panel.is_none_or(|p| p.built()),
                in_service: false,
                service_reason: None,
                pump_status,
                pump_panel,
                sg_status,
                sg_liquid: num(values, &format!("COOLANT_SEC_{i}_LIQUID_VOLUME")),
                sg_volume: num(values, &format!("COOLANT_SEC_{i}_VOLUME")),
                sg_pressure: num(values, &format!("COOLANT_SEC_{i}_PRESSURE")),
                sg_temperature: num(values, &format!("COOLANT_SEC_{i}_TEMPERATURE")),
                sg_evaporated: num(values, &format!("STEAM_GEN_{i}_EVAPORATED")),
                sg_outlet: num(values, &format!("STEAM_GEN_{i}_OUTLET")),
                sg_inlet: num(values, &format!("STEAM_GEN_{i}_INLET")),
                sg_boiling_point: num(values, &format!("STEAM_GEN_{i}_BOILING_POINT")),
                vent_open: flag(values, &format!("STEAM_GEN_{i}_VENT_SWITCH")),
                pump_capacity: num(values, &format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_CAPACITY")),
                pump_ordered: num(values, &format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_ORDERED_SPEED")),
                pump_speed: num(values, &format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_SPEED")),
                pump_dry: status(values, &format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_DRY_STATUS")) == Some(PUMP_PROBLEM),
                pump_overload: status(values, &format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_OVERLOAD_STATUS"))
                    == Some(PUMP_PROBLEM),
                turbine_installed: flag(values, &format!("STEAM_TURBINE_{i}_INSTALLED")).unwrap_or(false),
                mscv_actual: num(values, &format!("MSCV_{i}_OPENING_ACTUAL")),
                bypass_actual: num(values, &format!("STEAM_TURBINE_{i}_BYPASS_ACTUAL")),
                rpm: num(values, &format!("STEAM_TURBINE_{i}_RPM")),
                turbine_pressure: num(values, &format!("STEAM_TURBINE_{i}_PRESSURE")),
                torque: num(values, &format!("STEAM_TURBINE_{i}_TORQUE")),
                generator_kw,
                generator_hz: num(values, &format!("GENERATOR_{i}_HERTZ")),
                breaker_open,
                coupled: match breaker_open {
                    Some(open) => !open,
                    None => generator_kw.is_some_and(|kw| kw > 1.0),
                },
                retiring: false,
                held: false,
            }
        });

        let mut plant = Plant {
            sim_speed: num(values, "GAME_SIM_SPEED").filter(|s| *s >= 0.0),
            core_temp: num(values, "CORE_TEMP"),
            core_temp_max: num(values, "CORE_TEMP_MAX"),
            core_temp_min: num(values, "CORE_TEMP_MIN").filter(|t| *t > 0.0),
            core_temp_residual: flag(values, "CORE_TEMP_RESIDUAL"),
            ambient_temp: num(values, "AMBIENT_TEMPERATURE"),
            core_pressure: num(values, "CORE_PRESSURE"),
            core_pressure_max: num(values, "CORE_PRESSURE_MAX"),
            core_imminent_fusion: flag(values, "CORE_IMMINENT_FUSION").unwrap_or(false),
            core_steam: flag(values, "CORE_STEAM_PRESENT").unwrap_or(false),
            core_high_steam: flag(values, "CORE_HIGH_STEAM_PRESENT").unwrap_or(false),
            core_integrity: num(values, "CORE_INTEGRITY"),
            core_ready_for_start: flag(values, "CORE_READY_FOR_START"),
            game_alarms: string(values, "ALARMS_ACTIVE").map(parse_alarms).unwrap_or_default(),
            rods_status: non_empty(values, "RODS_STATUS"),
            rods_deformed: non_empty(values, "RODS_DEFORMED"),
            rods_slowed_hot: flag(values, "RODS_MOVEMENT_SPEED_DECREASED_HIGH_TEMPERATURE").unwrap_or(false),
            rods_installed: num(values, "RODS_QUANTITY"),
            time_stamp: num(values, "TIME_STAMP"),
            rods_game,
            rods_extraction: rods_game.map(to_extraction),
            rod_banks: std::array::from_fn(|i| {
                let actual = format!("ROD_BANK_POS_{i}_ACTUAL");
                let position = num(values, &actual).map(to_extraction);
                RodBank {
                    known: values.contains_key(&actual),
                    position,
                    // Sans barres, le jeu donne quand même une position demandée.
                    ordered: position.and(num(values, &format!("ROD_BANK_POS_{i}_ORDERED"))).map(to_extraction),
                    follows: false,
                }
            }),
            boron_ppm: num(values, "CHEM_BORON_PPM"),
            boron_dosage_ordered: num(values, "CHEM_BORON_DOSAGE_ORDERED"),
            boron_filter_ordered: num(values, "CHEM_BORON_FILTER_ORDERED"),
            dosing_pump_dry: status(values, "CHEMICAL_DOSING_PUMP_DRY_STATUS") == Some(PUMP_PROBLEM),
            dosing_pump_status: status(values, "CHEMICAL_DOSING_PUMP_STATUS"),
            filter_pump_status: status(values, "CHEMICAL_FILTER_PUMP_STATUS"),
            xenon: num(values, "CORE_XENON_CUMULATIVE"),
            iodine: num(values, "CORE_IODINE_CUMULATIVE"),
            xenon_generation: num(values, "CORE_XENON_GENERATION"),
            iodine_generation: num(values, "CORE_IODINE_GENERATION"),
            criticality: num(values, "CORE_STATE_CRITICALITY"),
            core_factor: num(values, "CORE_FACTOR"),
            difficulty: num(values, "GAME_DIFFICULTY"),
            pressurizer_pressure: num(values, "PRESSURIZER_PRESSURE"),
            pressurizer_operative: num(values, "PRESSURIZER_PRESSURE_OPERATIVE").filter(|p| *p > 0.0),
            pressurizer_level: num(values, "PRESSURIZER_FILL_LEVEL"),
            primary,
            loops,
            demand_mw: num(values, "POWER_DEMAND_MW"),
            city_idle: false,
            max_output_mw: num(values, "POWER_MAX_THEORETICAL_PLANT_OUTPUT_MW").filter(|m| *m > 0.0),
            final_output_mw: num(values, "POWER_MAX_THEORETICAL_FINAL_PLANT_OUTPUT_MW").filter(|m| *m > 0.0),
            resistor_capacity_mw: num(values, "RES_ABSORPTION_CAPACITY_MW"),
            resistors: ResistorReadings {
                main_switch: flag(values, "RESISTOR_BANKS_MAIN_SWITCH"),
                switches: std::array::from_fn(|i| flag(values, &format!("RESISTOR_BANK_0{}_SWITCH", i + 1))),
                absorbed_mw: num(values, "RES_EFFECTIVELY_DERIVED_ENERGY_MW"),
                divert_from_mw: num(values, "RES_DIVERT_SURPLUS_FROM_MW"),
            },
            plant_consumption_mw: match (num(values, "POWER_FROM_TURBINE_KW"), num(values, "POWER_FROM_EXTERNAL_KW")) {
                (None, None) => None,
                (a, b) => Some((a.unwrap_or(0.0).max(0.0) + b.unwrap_or(0.0).max(0.0)) / 1000.0),
            },
            supply: InternalSupply {
                turbine_kw: num(values, "POWER_FROM_TURBINE_KW"),
                external_kw: num(values, "POWER_FROM_EXTERNAL_KW"),
                diesel_kw: num(values, "EMERGENCY_GENERATOR_POWER_OUTPUT_KW"),
                battery_kw: num(values, "EMERGENCY_BATTERIES_POWER_OUTPUT_KW"),
            },
            condenser: CondenserState {
                // Le jeu donne un rapport 0-1 (0,998 = 99,8 %) : converti en %.
                vacuum: num(values, "CONDENSER_VACUUM").map(|v| (v * 100.0).clamp(0.0, 100.0)),
                pressure: num(values, "CONDENSER_PRESSURE"),
                temperature: num(values, "CONDENSER_TEMPERATURE"),
                volume: num(values, "CONDENSER_VOLUME"),
                circ_switch: flag(values, "CONDENSER_CIRCULATION_PUMP_SWITCH"),
                circ_ordered: num(values, "CONDENSER_CIRCULATION_PUMP_ORDERED_SPEED"),
                circ_speed: num(values, "CONDENSER_CIRCULATION_PUMP_SPEED"),
                circ_overload: flag(values, "CONDENSER_CIRCULATION_PUMP_OVERLOAD_STATUS").unwrap_or(false),
                vacuum_pump_active: flag(values, "CONDENSER_VACUUM_PUMP_ACTIVE"),
                vacuum_pump_mode: string(values, "CONDENSER_VACUUM_PUMP_MODE").map(str::to_string),
                makeup_switch: flag(values, "FREIGHT_PUMP_CONDENSER_SWITCH"),
                ejector_operational_ordered: num(values, "STEAM_EJECTOR_OPERATIONAL_MOTIVE_VALVE_ORDERED"),
                circ_active: flag(values, "CONDENSER_CIRCULATION_PUMP_ACTIVE"),
                makeup_active: flag(values, "FREIGHT_PUMP_CONDENSER_ACTIVE"),
                relief_opening: num(values, "CONDENSER_VACUUM_RELIEF_VALVE_OPENING"),
                retention_volume: num(values, "VACUUM_RETENTION_TANK_VOLUME"),
                retention_pressure: num(values, "VACUUM_RETENTION_TANK_PRESSURE"),
                ejector_motive: num(values, "STEAM_EJECTOR_MOTIVE"),
                ejector_startup_ordered: num(values, "STEAM_EJECTOR_STARTUP_MOTIVE_VALVE_ORDERED"),
                return_ordered: num(values, "STEAM_EJECTOR_CONDENSER_RETURN_VALVE_ORDERED"),
            },
            service: ServiceReadings::read(values),
            valves: Arc::clone(valves),
            valves_reads: 0,
        };
        for i in 0..LOOPS {
            let reason = plant.loop_activity(i);
            let l = &mut plant.loops[i];
            l.service_reason = reason.clone();
            l.in_service = l.installed && reason.is_some();
        }
        plant
    }

    /// Le cœur est-il froid ? Le jeu le dit (CORE_TEMP_RESIDUAL) ; à défaut, sa température sous
    /// CORE_TEMP_MIN ([`COLD_CORE_C`] si le jeu ne la donne pas). `None` si rien n'est lisible.
    pub fn core_cold(&self) -> Option<bool> {
        self.core_temp_residual.or_else(|| self.core_temp.map(|t| t < self.cold_temp()))
    }

    /// Température sous laquelle le cœur est froid (°C).
    pub fn cold_temp(&self) -> f64 {
        self.core_temp_min.unwrap_or(COLD_CORE_C)
    }

    /// Une turbine est couplée au réseau.
    pub fn any_coupled(&self) -> bool {
        self.loops.iter().any(|l| l.turbine_installed && l.coupled)
    }

    /// Ce qui montre, à cet instant, qu'un circuit est en service ; `None` s'il est à l'arrêt.
    pub fn loop_activity(&self, i: usize) -> Option<Text> {
        let l = &self.loops[i];
        if self.primary[i].installed && self.primary[i].running() {
            Some(text!("pompe primaire en marche"))
        } else if l.pump_running() {
            Some(text!("pompe secondaire en marche"))
        } else if l.generator_kw.is_some_and(|kw| kw > 1000.0) || l.rpm.is_some_and(|r| r > 100.0) {
            Some(text!("turbine en marche"))
        } else if l.sg_pressure.is_some_and(|p| p > LOOP_STEAM_BAR) {
            Some(text!("GV sous pression"))
        } else {
            None
        }
    }

    /// Numéros (1 à 3) des circuits en service, pour l'affichage.
    pub fn loops_in_service_text(&self) -> Text {
        let list: Vec<Text> = (0..LOOPS).filter(|&i| self.loops[i].in_service).map(|i| Text::raw((i + 1).to_string())).collect();
        if list.is_empty() { text!("aucun") } else { list.joined(", ") }
    }

    /// Convertit une extraction (%) en position à envoyer au jeu.
    pub fn extraction_to_game(extraction: f64, rods_100_is_inserted: bool) -> f64 {
        if rods_100_is_inserted { 100.0 - extraction } else { extraction }
    }

    /// Demande de la ville à suivre (MW) : nulle tant qu'elle n'attend rien.
    pub fn awaited_mw(&self) -> Option<f64> {
        if self.city_idle { Some(0.0) } else { self.demand_mw }
    }

    /// Puissance électrique envoyée au réseau (MW) : alternateurs couplés seulement (un alternateur
    /// découplé affiche aussi des kW dans le jeu, qui ne vont nulle part).
    pub fn power_mw(&self) -> Option<f64> {
        let kws: Vec<f64> = self.loops.iter().filter(|l| l.generator_kw.is_some()).map(|l| l.grid_kw()).collect();
        (!kws.is_empty()).then(|| kws.iter().sum::<f64>() / 1000.0)
    }

    /// Débit que passe la tuyauterie primaire du circuit `i` (L/min).
    pub fn primary_pipe(&self, i: usize) -> f64 {
        self.valves.primary_pipes[i].unwrap_or(PRIMARY_PIPE_LPM)
    }

    /// Débit de la pompe primaire `i` à fond, si aucun tuyau ne la limitait (L/min), améliorations comprises.
    pub fn primary_capacity(&self, i: usize) -> f64 {
        self.primary[i].capacity.filter(|lpm| *lpm > 0.0).unwrap_or(PRIMARY_PUMP_LPM)
    }

    /// Part de la vitesse demandée que tient une pompe : le jeu la multiplie par son intégrité. Rapport d'entretien
    /// illisible : toute.
    fn pump_health(&self, pump: Part) -> f64 {
        let integrity = self.valves.wear.as_ref().and_then(|report| report.get(pump)?.integrity);
        integrity.map_or(1.0, |pct| pct.clamp(10.0, 100.0) / 100.0)
    }

    /// Celle de la pompe primaire `i`.
    pub fn primary_health(&self, i: usize) -> f64 {
        self.pump_health(Part::PrimaryPump(i))
    }

    /// Débit dans le circuit primaire `i`, sa pompe tournant à `speed` % (L/min).
    pub fn primary_flow(&self, i: usize, speed: f64) -> f64 {
        (speed / 100.0 * self.primary_capacity(i)).min(self.primary_pipe(i))
    }

    /// Débit de la pompe de circulation du condenseur à fond, si aucun tuyau ne la limitait (L/min), améliorations
    /// comprises.
    pub fn circulation_capacity(&self) -> Option<f64> {
        self.valves.pumps.get(CIRCULATION_PUMP_ID)?.capacity
    }

    /// Débit que passe la tuyauterie de circulation du condenseur (L/min).
    pub fn circulation_pipe(&self) -> f64 {
        self.valves.condenser_pipe.unwrap_or(CONDENSER_PIPE_LPM)
    }

    /// Part de la vitesse demandée que tient la pompe de circulation du condenseur.
    pub fn circulation_health(&self) -> f64 {
        self.pump_health(Part::CirculationPump)
    }

    /// Débit de circulation du condenseur, sa pompe tournant à `speed` % (L/min).
    pub fn circulation_flow(&self, speed: f64) -> Option<f64> {
        Some((speed / 100.0 * self.circulation_capacity()?).min(self.circulation_pipe()))
    }

    /// Difficulté avancée, ou inconnue : les limites les plus strictes du jeu.
    pub fn strict_limits(&self) -> bool {
        self.difficulty.is_none_or(|d| d >= 2.0)
    }

    /// Capacité du GV du circuit `i` : volume max donné par le jeu, sinon `fallback` (réglage).
    pub fn sg_capacity(&self, i: usize, fallback: f64) -> f64 {
        self.valves.vessels.sg.get(i).copied().flatten().unwrap_or(fallback)
    }

    /// Capacité du condenseur : volume max donné par le jeu, sinon `fallback` (réglage).
    pub fn condenser_capacity(&self, fallback: f64) -> f64 {
        self.valves.vessels.condenser.unwrap_or(fallback)
    }

    /// Capacité du réservoir de rétention : volume max donné par le jeu, sinon `fallback` (réglage).
    pub fn retention_capacity(&self, fallback: f64) -> f64 {
        self.valves.vessels.retention.unwrap_or(fallback)
    }

    /// Niveau d'eau d'un GV en % de sa capacité (celle du jeu, sinon `fallback`).
    pub fn sg_level(&self, i: usize, fallback: f64) -> Option<f64> {
        let liquid = self.loops[i].sg_liquid?;
        let capacity = self.sg_capacity(i, fallback);
        (capacity > 0.0).then(|| liquid / capacity * 100.0)
    }

    /// Niveau du condenseur en % de sa capacité (celle du jeu, sinon `fallback`).
    pub fn condenser_level(&self, fallback: f64) -> Option<f64> {
        let volume = self.condenser.volume?;
        let capacity = self.condenser_capacity(fallback);
        (capacity > 0.0).then(|| volume / capacity * 100.0)
    }

    /// Niveau de la piscine du cœur (%), relu avec le tableau des vannes : quelques secondes de retard. Le jeu
    /// traduit le nom de ses cuves ; des deux qui ont cette capacité, celle qui n'a pas le volume du CST est la
    /// piscine. S'ils sont presque égaux, l'une vaut l'autre.
    pub fn pool_level(&self) -> Option<f64> {
        let store = self.service.primary_store?;
        let [a, b] = self.valves.vessels.pool_or_store?;
        let pool = if (a - store).abs() <= (b - store).abs() { b } else { a };
        Some(pool / POOL_CAPACITY * 100.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::values::parse_batch;

    #[test]
    fn lit_le_vrai_instantane_du_jeu() {
        // Extrait de data/batch_snapshot.json (centrale à l'arrêt, 2026-12-17).
        let body = r#"{"values":{"CORE_TEMP":11.73,"RODS_POS_ACTUAL":100.0,"RODS_POS_ORDERED":"",
            "COOLANT_CORE_CIRCULATION_PUMP_0_STATUS":0,"COOLANT_CORE_CIRCULATION_PUMP_0_DRY_STATUS":4,
            "COOLANT_CORE_CIRCULATION_PUMP_0_ORDERED_SPEED":50.0,"COOLANT_SEC_CIRCULATION_PUMP_1_STATUS":4,
            "GENERATOR_0_BREAKER":true,"GENERATOR_0_KW":0.0,"STEAM_TURBINE_0_INSTALLED":true,
            "CONDENSER_VACUUM_PUMP_MODE":"STARTUP","PRESSURIZER_PRESSURE_OPERATIVE":160.0,
            "STEAM_GEN_0_VENT_SWITCH":true,"STEAM_GEN_0_OUTLET":0.0,"COOLANT_SEC_CIRCULATION_PUMP_0_CAPACITY":90.0,
            "CONDENSER_VACUUM":0.0,"CONDENSER_PRESSURE":1.0,"CONDENSER_CIRCULATION_PUMP_ACTIVE":false,
            "VACUUM_RETENTION_TANK_VOLUME":472.263184,"STEAM_EJECTOR_STARTUP_MOTIVE_VALVE_ORDERED":0.0,
            "FREIGHT_PUMP_CONDENSER_ACTIVE":false,"CONDENSER_VACUUM_RELIEF_VALVE_OPENING":0.0}}"#;
        let data = parse_batch(body).unwrap();
        let plant = Plant::from_values(&data.values, &Arc::default(), true);
        assert_eq!(plant.rods_game, Some(100.0));
        assert_eq!(plant.rods_extraction, Some(0.0));
        assert!(plant.primary[0].installed && !plant.primary[0].dry);
        assert_eq!(plant.primary[0].ordered, Some(50.0));
        assert!(!plant.loops[1].installed);
        assert!(!plant.loops[0].coupled);
        assert_eq!(plant.condenser.vacuum_pump_mode.as_deref(), Some("STARTUP"));
        assert_eq!(plant.pressurizer_operative, Some(160.0));
        assert_eq!(plant.loops[0].vent_open, Some(true), "évents ouverts à l'arrêt à froid");
        assert_eq!(plant.loops[0].sg_outlet, Some(0.0));
        assert_eq!(plant.loops[0].pump_capacity, Some(90.0));
        let c = &plant.condenser;
        assert_eq!(c.vacuum, Some(0.0), "condenseur à l'air à l'arrêt à froid");
        assert_eq!(c.circ_active, Some(false));
        assert_eq!(c.makeup_active, Some(false));
        assert_eq!(c.retention_volume, Some(472.263184));
        assert_eq!(c.ejector_startup_ordered, Some(0.0));
        assert_eq!(c.relief_opening, Some(0.0));
    }

    #[test]
    fn lit_le_panneau_des_vannes() {
        let body = r#"{"pipes":{},"valves":{"Valvula_Pressurizer_Spray":{"Actuator":"OFF","Value":0.0},
            "VALVULA_ENTRADA_NUCLEO_01":{"Actuator":"OPEN","Value":100.0}}}"#;
        let panel = parse_valve_panel(body).unwrap();
        assert_eq!(panel["Valvula_Pressurizer_Spray"].actuator, "OFF");
        assert_eq!(panel["VALVULA_ENTRADA_NUCLEO_01"].position, 100.0);
    }

    #[test]
    fn le_tuyau_le_plus_etroit_limite_la_pompe_primaire() {
        // Noms de la réponse du jeu du 16/12 ; circuit 2 au GV amélioré, circuit 3 sans tuyau lisible.
        let body = r#"{"valves":{},"pipes":{
            "SUC_BC01_01_LOOP_01":[252.8,1000.0],"PRO_BC01_08_NUC_LOOP_01":[0.0,1000.0],
            "SUC_BC02_03_EVA_02_LOOP_02":[0.0,1200.0],"PRO_BC02_06_LOOP_02":[540.0,1200.0],
            "FTR_CON02_STE02_01_CS02_SalidaCondensador":[0.0,10.0],"PRO_BC03_06_LOOP_03":[0.0,0.0]}}"#;
        let panel = Arc::new(parse_valve_panel(body).unwrap());
        assert_eq!(panel.primary_pipes, [Some(1000.0), Some(1200.0), None]);
        let mut plant = Plant::from_values(&Values::default(), &panel, true);
        for pump in &mut plant.primary {
            pump.capacity = Some(4500.0);
        }
        assert_eq!([0, 1, 2].map(|i| plant.primary_flow(i, 50.0)), [1000.0, 1200.0, 1000.0]);
        assert_eq!(plant.primary_flow(0, 20.0), 900.0);
        plant.primary[0].capacity = None;
        assert_eq!(plant.primary_flow(0, 50.0), 500.0);
    }

    #[test]
    fn lit_le_volume_des_cuves() {
        // Extrait de la réponse du jeu du 16/12 (data/extra/VALVE_PANEL_JSON.json).
        let body = r#"{"valves":{},"vessels":{
            "Condenseur":{"Pressure":1.0,"Volume":[225021.0,360000.0]},
            "PRÉSSURISEUR":{"Pressure":1.0,"Volume":[720.0,1200.0]},
            "Réservoir de rétention du condenseur":{"Pressure":1.0,"Volume":[472.263184,2000.0]},
            "SteamGenerators_1":{"Pressure":1.0,"Volume":[0.0,60000.0]},
            "SteamGenerators_3":{"Pressure":1.0,"Volume":[0.0,75000.0]},
            "SteamGenerators_9":{"Pressure":1.0,"Volume":[0.0,1.0]},
            " RÉSERVOIR DU CIRCUIT PRIMAIRE":{"Pressure":1.0,"Volume":[144889.578,150000.0]},
            "PISCINE":{"Pressure":1.0,"Volume":[60000.0,150000.0]},
            "RÉSERVOIR DE LA PISCINE":{"Pressure":1.0,"Volume":[80000.0,80000.0]}}}"#;
        let panel = Arc::new(parse_valve_panel(body).unwrap());
        assert_eq!(panel.vessels.sg, [Some(60000.0), None, Some(75000.0)]);
        assert_eq!(panel.vessels.condenser, Some(360000.0));
        assert_eq!(panel.vessels.retention, Some(2000.0));
        let mut plant = Plant::from_values(&Values::default(), &panel, true);
        plant.loops[2].sg_liquid = Some(30000.0);
        plant.loops[1].sg_liquid = Some(30000.0);
        // GV 3 : capacité du jeu ; GV 2 : le jeu ne la donne pas, réglage.
        assert_eq!(plant.sg_level(2, 60000.0), Some(40.0));
        assert_eq!(plant.sg_level(1, 60000.0), Some(50.0));
        assert_eq!(plant.retention_capacity(5.0), 2000.0);
        // La piscine, quel que soit son nom : l'autre cuve de 150 000 L est le CST. Sans lui, rien ne le dit.
        assert_eq!(plant.pool_level(), None);
        plant.service.primary_store = Some(144_000.0);
        assert_eq!(plant.pool_level(), Some(40.0));
        // Sans partie `vessels` (ancienne version, faux jeu) : les réglages.
        let bare = Arc::new(parse_valve_panel(r#"{"valves":{}}"#).unwrap());
        assert_eq!(bare.vessels, VesselVolumes::default());
        let plant = Plant::from_values(&Values::default(), &bare, true);
        assert_eq!(plant.condenser_capacity(360000.0), 360000.0);
    }

    #[test]
    fn lit_l_etat_des_bancs_de_resistances() {
        // Réponse du jeu du 16/12 (data/extra/RESISTOR_BANKS_JSON.json) : bancs construits mais débranchés.
        let body = r#"{"resistors":{"Resistor_Bank_01":{"IsInstalled":3,"Temperature":19.6502914},
            "Resistor_Bank_02":{"IsInstalled":1,"Temperature":85.5},"Resistor_Bank_03":{"IsInstalled":2,"Temperature":19.65},
            "Resistor_Bank_04":{"IsInstalled":0,"Temperature":0.0}}}"#;
        let banks = parse_resistor_banks(body).unwrap();
        assert_eq!(banks[0].situation, Some(BankState::DISCONNECTED));
        assert!(banks[0].present() && !banks[0].connected());
        assert!(banks[1].connected());
        assert_eq!(banks[1].temperature, Some(85.5));
        assert_eq!(banks[2].label(), "détruit");
        assert!(!banks[3].present());
        assert!(parse_resistor_banks("pas du json").is_none());
    }

    #[test]
    fn une_turbine_decouplee_qui_affiche_des_kw_n_est_pas_couplee() {
        // Relevé du jeu (17/12, 20 h 54) : turbine 1 en montée en vitesse, disjoncteur ouvert, et
        // pourtant 42 MW affichés par GENERATOR_0_KW (le jeu les calcule d'après le couple).
        let body = r#"{"values":{"GENERATOR_0_BREAKER":true,"GENERATOR_0_KW":42941.3,"STEAM_TURBINE_0_RPM":876.1,
            "STEAM_TURBINE_0_TORQUE":38.26,"GENERATOR_1_BREAKER":false,"GENERATOR_1_KW":120000.0,
            "GENERATOR_2_KW":5000.0}}"#;
        let data = parse_batch(body).unwrap();
        let plant = Plant::from_values(&data.values, &Arc::default(), true);
        assert!(!plant.loops[0].coupled, "disjoncteur ouvert : pas couplée, quels que soient les kW");
        assert_eq!(plant.loops[0].torque, Some(38.26));
        assert!(plant.loops[1].coupled);
        assert!(plant.loops[2].coupled, "sans état du disjoncteur, la production fait foi");
        assert_eq!(plant.power_mw(), Some(125.0), "seuls les alternateurs couplés vont au réseau");
    }
}
