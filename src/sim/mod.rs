//! Faux jeu : un modèle très simplifié de centrale, qui parle comme l'API de Nucleares.
//!
//! Il sert à tester le pilote sans risque (tests automatiques et programme `faux_jeu`).
//! Les ordres de grandeur sont plausibles mais ce n'est PAS la physique du jeu : les réglages
//! trouvés ici sont un point de départ, à affiner sur le vrai jeu.
//!
//! Modèle :
//! - cœur **comme le jeu** ([`GameCore`], par défaut) : relevé dans le code du jeu (lecture seule,
//!   2026-12-17) et calé sur l'essai de l'auteur du même jour. Le combustible émet des particules,
//!   les barres en absorbent une part proportionnelle à leur insertion, le reste est multiplié par
//!   le bore (1 − ppm/3500) et le xénon, et chauffe le cœur (CORE_FACTOR). Pas de divergence : à
//!   position fixe, la puissance est fixe. Le cœur « s'allume » vers 96,5 % d'insertion quel que
//!   soit le bore ; le bore réduit seulement la puissance obtenue par % de barres sorties. L'ancien
//!   modèle « cinétique » (réactivité, contre-réaction de température) reste disponible
//!   ([`CoreKind::Kinetic`]) ;
//! - le cœur chauffe l'eau primaire, qui cède sa chaleur aux 3 GV selon le débit des pompes primaires ;
//! - chaque GV vaporise, la vapeur part vers la turbine (MSCV) ou le contournement, puis au condenseur ;
//!   l'évent du GV la rejette à l'air libre (eau perdue), la purge vide le GV ;
//! - turbines **comme le jeu** (code lu le 17/12/2026, réglé sur l'essai de l'auteur du même soir) :
//!   la sortie de vapeur d'un GV est plafonnée et le **contournement se sert en premier**, la turbine
//!   prend le reste (contournement grand ouvert : plus rien pour la turbine). Le couple
//!   (STEAM_TURBINE_x_TORQUE, %) suit la vapeur admise, sans à-coups, et vaut 0 sous 30 bar. Une
//!   turbine accélère à partir de 2 % de couple (TorqueMinimo de la scène du jeu, relu le 18/12 dans
//!   les journaux ; 2 % de sa vitesse max par seconde à 100 %) ; en dessous elle ralentit vite
//!   (≈ 60 tr/min par seconde). Découplée, sa vitesse plafonne
//!   à 3 060 tr/min (+ le réglage de vitesse du joueur, [`Sim::rpm_offset`]) : elle ne s'emballe
//!   qu'avec plus de 100 % de couple. Couplée (disjoncteur fermé), le réseau tient sa vitesse tant que
//!   le couple dépasse 2 % ; sinon l'alternateur décroche. GENERATOR_x_KW = 400 MW × couple ×
//!   vitesse / 3 060, **disjoncteur ouvert ou fermé**, comme le jeu, mais au plus ce que la vapeur
//!   admise peut donner (admission fermée : 0 MW tout de suite). Les vannes d'admission ne prennent
//!   que des % entiers (l'API du jeu arrondit MSCV_x_OPENING_ORDERED). La centrale consomme
//!   [`Sim::consumption_kw`] (POWER_FROM_TURBINE_KW couplée, POWER_FROM_EXTERNAL_KW sinon). Le disjoncteur est en lecture
//!   seule, comme dans le jeu : c'est le « joueur » simulé ([`Sim::auto_couple`]) ou le test qui le
//!   manœuvre. Survitesse à 110 % (3 366 tr/min) ou STEAM_TURBINE_TRIP : déclenchement (admission
//!   fermée d'un coup, disjoncteurs ouverts) ;
//! - les pompes de circulation (primaires et secondaires) ont un interrupteur que seul le joueur peut
//!   manœuvrer, comme dans le jeu (statut 0 quand il est sur arrêt) : l'API ne règle que leur vitesse ;
//! - le condenseur est refroidi par la pompe de circulation ; la pompe à vide et les éjecteurs (SMSI :
//!   vapeur des GV, OMSI : vapeur des turbines) retirent l'air qui entre par les fuites. Comme dans le
//!   jeu, la pompe à vide tire son eau du réservoir de rétention et ne fait le vide qu'en le vidant
//!   (2,5 L/s en STARTUP, 1,25 L/s en OPERATIONAL) ; seuls les éjecteurs le remplissent (jusqu'à
//!   8 L/s par vanne grande ouverte, selon la vapeur) ; la vanne de retour le vide vers le condenseur ;
//!   l'appoint remplit le condenseur ;
//! - le pressuriseur réagit à la dilatation de l'eau ; le chauffage est automatique, l'aspersion,
//!   l'évent et la décharge font baisser la pression ;
//! - avec [`Sim::with_game_cooling`], le cœur refroidit **comme dans le jeu** (code lu le 27/12/2026,
//!   calé sur l'arrêt de l'auteur du même jour) : il perd surtout sa chaleur tout seul, les GV gardent
//!   la leur et la lui rendent tant que leur vapeur n'est pas évacuée, et il reste un peu de chaleur
//!   résiduelle ;
//! - sans turbine qui produise ni alimentation externe ([`Sim::external_supply`]), les pompes
//!   ralentissent de moitié chaque seconde, puis repartent lentement quand le courant revient ;
//! - des composants peuvent être « améliorés » ([`Upgrades`]) : pompes plus puissantes, turbines plus
//!   efficaces, dosage du bore plus rapide… comme les améliorations achetées dans le jeu. Les pompes
//!   annoncent alors une capacité plus grande (COOLANT_*_CIRCULATION_PUMP_x_CAPACITY), comme le jeu.

pub mod server;

use std::collections::{BTreeMap, VecDeque};

use serde_json::{Map, Value as Json, json};

use crate::control::inventory::TRANSFORMERS;
use crate::control::wear::Part;
use crate::telemetry::Value;

pub const LOOPS: usize = 3;
/// Emplacements de combustible, et durée d'un déplacement (s).
pub const FUEL_BAYS: usize = 9;
const BAY_MOVE_S: f64 = 12.0;
/// Bancs de résistances du poste électrique.
pub const BANKS: usize = 4;
/// Capacité d'un GV (L), comme dans le jeu.
pub const SG_CAPACITY: f64 = 60_000.0;
/// Capacité du condenseur (L), comme dans le jeu.
pub const CONDENSER_CAPACITY: f64 = 360_000.0;
pub const PRESSURIZER_OPERATIVE: f64 = 160.0;
/// Capacité du réservoir de rétention du vide (L), comme dans le jeu.
pub const RETENTION_CAPACITY: f64 = 2000.0;
/// Eau tirée de la rétention par la pompe à vide (L/s) : STARTUP, OPERATIONAL (le jeu : 2,5 et 1,25 L par cycle).
const VACUUM_PUMP_DRAW: [f64; 2] = [2.5, 1.25];
/// Vapeur (kg/s) que prend une SMSI grande ouverte sur la ligne du contournement.
const SMSI_STEAM: f64 = 10.0;
/// Eau apportée à la rétention par une vanne motrice grande ouverte, vapeur à plein (L/s ; 8 dans le jeu).
const EJECTOR_FILL: f64 = 8.0;

// MW/°C par boucle à plein débit primaire (calé pour un équilibre avec les pompes à 50 %).
const UA: f64 = 42.0 * 1.741_101_126_592_248;
const CORE_HEAT_CAPACITY: f64 = 200.0; // MW·s/°C
const AIR_MAX: f64 = 1.0; // bar d'air dans le condenseur pour un vide nul (pression atmosphérique)
/// Débit de la pompe d'appoint (L/s), relevé dans le vrai jeu ; les GV du faux jeu puisent plus vite que les vrais.
const MAKEUP_FLOW: f64 = 300.0;
/// Purge du condenseur grande ouverte (L/s).
const PURGE_FLOW: f64 = 300.0;
/// L'appoint coupé verse encore ce temps (s de jeu) ; quand le joueur dort, à plein débit lui aussi (journaux du 28
/// au 30/12/2026).
const MAKEUP_RUN_ON_S: f64 = 5.0;
const H_FG: f64 = 1.6; // MJ/kg
const K_OUT: f64 = 15.0; // kg/s par bar à vanne ouverte
const SG_STEAM_CAPACITY: f64 = 20.0; // kg/s par (bar/s)
const FEED_MAX: f64 = 900.0; // kg/s par pompe secondaire à 100 %
const K_VENT: f64 = 0.5 * K_OUT; // évent d'un GV grand ouvert, kg/s par bar
const DRAIN_MAX: f64 = 150.0; // kg/s par purge de GV grande ouverte
/// Eau du cœur et de sa réserve, le CST (L) : volumes et débits relevés dans le vrai jeu (vidanges à 100 L/s,
/// pompe de charge à 400 L/s).
const CORE_WATER: f64 = 112_000.0;
const CORE_WATER_MAX: f64 = 118_568.0;
const STORE_WATER: f64 = 149_134.0;
const STORE_MAX: f64 = 150_000.0;
const CORE_DRAIN_FLOW: f64 = 100.0;
const CORE_FILL_FLOW: f64 = 400.0;
/// Elle verse par doses, une par seconde, et encore 6 doses une fois coupée en vitesse ×1, 4 en ×4. Quand le joueur
/// dort (×20), l'heure avance bien plus vite que cette vitesse ne le dit : elle verse cent fois plus.
const CORE_RUN_ON_S: f64 = 6.0;
const CORE_RUN_ON_FAST_S: f64 = 4.0;
const ASLEEP_SPEED: f64 = 20.0;
const ASLEEP_FILL: f64 = 100.0;
/// Pompes de charge interne (réservoir extérieur vers CST) et externe (vers ce réservoir), L/s.
const STORE_FILL_FLOW: f64 = 100.0;
const RESERVOIR_WATER: f64 = 480_000.0;
/// Piscine du cœur, sa réserve au début d'une partie (L), et sa pompe (L/s), mesurés dans le vrai jeu.
const POOL_MAX: f64 = 150_000.0;
const POOL_STORE_WATER: f64 = 80_000.0;
const POOL_FLOW: f64 = 400.0;
/// À sec, une pompe ne s'use dans le jeu qu'à la troisième minute de son horloge.
const DRY_GRACE_S: f64 = 2.0 * GAME_MINUTE_S;
/// Freinage (%/s) d'une turbine découplée dont l'évent est ouvert : 3 060 tr/min perdus en 75 s dans le jeu.
const VENT_BRAKE: f64 = 1.33;
const MW_PER_KGS: f64 = 0.53;
/// Vitesse de synchronisation des turbines (tr/min), comme dans le jeu (51 Hz).
pub const SYNC_RPM: f64 = 3060.0;
/// Survitesse : déclenchement mécanique à 110 % (tr/min).
pub const OVERSPEED_TRIP_RPM: f64 = 3366.0;
/// Puissance max d'un alternateur (MW), classe A du jeu : GENERATOR_x_KW = 400 MW × couple × vitesse / 3 060.
pub const ALTERNATOR_MW: f64 = 400.0;
/// Couple minimal (%) pour qu'une turbine accélère ou tienne sa vitesse (TorqueMinimo de la scène du jeu :
/// la turbine accélère encore à 2,1 % et chute de 60 tr/min par seconde à 1,9 %, journaux du 17/12).
pub const TORQUE_MIN: f64 = 2.0;
/// Couple (%) d'une turbine découplée dont le GV n'a plus assez de pression ([`Sim::feeble_under_bar`]).
const FEEBLE_TORQUE: f64 = 2.4;
/// Le « joueur » simulé découple un alternateur que le pilote a déchargé sous ce couple (%), alors que
/// la ville demande plus : le pilote tient 4 % au moins, et l'admission va par crans de 1 % (≈ 1,4 % de
/// couple à 70 bar).
const PLAYER_DECOUPLE_TORQUE: f64 = 6.0;
/// GENERATOR_x_KW au plus ce multiple de la puissance de la vapeur admise (MW) : comme le jeu (travail
/// de la vapeur qui traverse la turbine), admission fermée = 0 MW même si le couple tarde à retomber.
const STEAM_KW_CAP: f64 = 1.5;
/// Compensateur de couple du jeu : couple figé tant que sa cible n'en est pas à ça (%).
const COMPENSATOR_BAND: f64 = 4.0;
/// … et MW par MW de vapeur admise (journal du 30/12/2026 : 3,52 MW par % de couple pour un alternateur de
/// 400 MW, les MW suivent la vanne même couple figé).
const COMPENSATED_KW: f64 = 0.88;
/// Montée en vitesse : % de la vitesse max par seconde, à 100 % de couple (jeu : 0,4 % par cycle,
/// 5 cycles par seconde ; mesuré le 17/12 : 24 tr/min par seconde à 38 % de couple).
const SPIN_UP: f64 = 2.0;
/// Sous le couple minimal : la vitesse baisse de (SPIN_DOWN − couple/100) % par seconde, au moins
/// SPIN_DOWN_MIN (code du jeu ; mesuré le 17/12 : 60 tr/min par seconde).
const SPIN_DOWN: f64 = 2.0;
const SPIN_DOWN_MIN: f64 = 0.1;
/// Alternateur couplé qui perd plus que ça (tr/min) sous le réseau : il décroche (disjoncteur ouvert).
const STALL_RPM: f64 = 30.0;
/// Le « joueur » simulé recouple un alternateur qu'il a découplé une fois sa turbine redescendue sous
/// cette vitesse (tr/min), ou au bout de ce temps (s).
const RECOUPLE_RPM: f64 = 2000.0;
const RECOUPLE_S: f64 = 900.0;
/// Sortie de vapeur max d'un GV (kg/s) : comme le jeu, le contournement se sert en premier.
const SG_OUTLET_MAX: f64 = 750.0;
/// Contournement grand ouvert (kg/s par bar) : vers 62 bar, il prend toute la sortie du GV, comme dans le jeu.
const K_BYPASS: f64 = 12.0;
/// Refroidissement comme le jeu ([`Sim::with_game_cooling`]), calé sur l'arrêt de l'auteur du 27/12/2026
/// (un circuit, pompe primaire à fond, contournement presque fermé : 196 → 54 °C en 485 s) : perte du
/// cœur (MW/°C), chaleur résiduelle (MW), chaleur rendue par un GV plus chaud que le cœur (MW/°C à plein
/// débit primaire), chaleur gardée par l'eau d'un GV (MW·s/°C par litre).
const COOLING_LOSS: f64 = 1.4;
const DECAY_HEAT_MW: f64 = 14.0;
const UA_BACK: f64 = 2.8;
const SG_HEAT_PER_L: f64 = 0.0042;
/// Centrale sans courant : les pompes ralentissent de moitié chaque seconde, puis regagnent ce
/// nombre de % par seconde quand il revient (27/12 : 53 → 3 % en 5 s, puis 70 s pour remonter).
const BLACKOUT_RECOVERY: f64 = 0.7;
/// Batteries de secours : ce qu'elles donnent quand il n'y a rien d'autre (kW).
const BATTERIES_KW: f64 = 120.0;
const XENON_TAU: f64 = 1800.0;
/// Iode et xénon du vrai jeu, par minute de jeu (code lu le 28/12/2026, vérifié sur les journaux de
/// l'auteur du 17 au 28/12) : voir [`GameCore::iodine_generation`] et [`GameCore::xenon_generation`] ;
/// chacun gagne une part de sa production et perd une part de lui-même. À CORE_FACTOR 3,73 et 2 447 ppm,
/// l'iode va vers 67 % et le xénon vers 57 %.
const IODINE_GAIN: f64 = 0.0352;
const IODINE_DECAY: f64 = std::f64::consts::LN_2 / 394.2;
const XENON_GAIN: f64 = 0.00556;
const XENON_DECAY: f64 = std::f64::consts::LN_2 / 548.4;
/// Combustible brûlé par une cellule descendue, à toute puissance (% par minute de jeu).
const FUEL_BURN: f64 = 0.002;
/// Chaleur du cœur comme dans le jeu ([`Sim::with_game_heat`]). À chaque cycle de fission, une unité de
/// CORE_FACTOR réchauffe le cœur de 0,93 °C, et il perd 1 % de son écart avec l'air (code lu le
/// 28/12/2026) : la vapeur ne prend que le reste, quelques dixièmes de CORE_FACTOR. Au-dessus de 120 °C,
/// une variation de moins de 0,2 °C par cycle est annulée : la température ne bouge pas.
const DEGREES_PER_FACTOR: f64 = 0.93;
const PASSIVE_LOSS: f64 = 0.01;
const STEADY_ABOVE: f64 = 120.0;
const STEADY_DEGREES: f64 = 0.2;
/// MW thermiques par unité de CORE_FACTOR dans ce cas.
const GAME_MW_PER_FACTOR: f64 = 4200.0;
/// Durée d'une minute de jeu du faux jeu (s).
const GAME_MINUTE_S: f64 = 8.0;
const NOMINAL_THERMAL: f64 = 3000.0;
/// Capacités annoncées par le jeu pour les pompes d'origine (partie de l'auteur, 2026-12-17).
pub const SEC_PUMP_CAPACITY: f64 = 90.0;
/// Pompe primaire de classe A, celle d'une partie qui commence : 50 % donnent 500 L/min, et la tuyauterie ne la
/// bride pas.
pub const PRIMARY_PUMP_CAPACITY: f64 = 1000.0;
/// Débit au plus dans un circuit primaire (L/min) : une pompe plus forte n'y passe pas davantage.
pub const PRIMARY_PIPE: f64 = 1000.0;
/// Pompe de circulation du condenseur de classe A, et débit au plus dans sa tuyauterie (L/min).
pub const CIRC_PUMP_CAPACITY: f64 = 60_000.0;
const CIRC_PIPE: f64 = 60_000.0;

/// Composants améliorés : chaque facteur multiplie l'effet du composant (1 = d'origine).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Upgrades {
    /// Pompes secondaires (eau des GV) : débit à vitesse égale, et capacité annoncée.
    pub sec_pumps: [f64; LOOPS],
    /// Pompes primaires : débit à vitesse égale, et capacité annoncée.
    pub primary_pumps: [f64; LOOPS],
    /// GV : débit que passe la tuyauterie du circuit primaire (jusqu'à ×1,2 dans le jeu).
    pub primary_pipes: [f64; LOOPS],
    /// Turbines : MW produits pour la même vapeur admise.
    pub turbines: [f64; LOOPS],
    /// Pompe de circulation du condenseur : débit à vitesse égale, et capacité annoncée.
    pub circulation_pump: f64,
    /// Pompe de dosage du bore : bore injecté pour le même débit commandé.
    pub dosing_pump: f64,
    /// Pompe de filtration (colonne à ions) : bore retiré pour la même vitesse commandée.
    pub filter_pump: f64,
}

impl Default for Upgrades {
    fn default() -> Self {
        Self {
            sec_pumps: [1.0; LOOPS],
            primary_pumps: [1.0; LOOPS],
            primary_pipes: [1.0; LOOPS],
            turbines: [1.0; LOOPS],
            circulation_pump: 1.0,
            dosing_pump: 1.0,
            filter_pump: 1.0,
        }
    }
}

impl Upgrades {
    /// Tout amélioré du même facteur.
    pub fn all(factor: f64) -> Self {
        Self {
            sec_pumps: [factor; LOOPS],
            primary_pumps: [factor; LOOPS],
            primary_pipes: [factor; LOOPS],
            turbines: [factor; LOOPS],
            circulation_pump: factor,
            dosing_pump: factor,
            filter_pump: factor,
        }
    }
}

/// Modèle du cœur du faux jeu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreKind {
    /// Comme le jeu : puissance fixée par la position des barres, le bore et le xénon.
    Game,
    /// Ancien modèle : réactivité, puissance qui diverge ou s'éteint, contre-réaction de température.
    Kinetic,
}

/// Part des particules que le modérateur laisse passer avant le second passage dans les barres.
const MODERATION: f64 = 0.971;

/// Barres d'un emplacement du faux jeu (les emplacements 2 à 9 ; celles du premier sont `rods_pos`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimRods {
    /// Insertion (%), et insertion demandée.
    pub pos: f64,
    pub ordered: f64,
    /// Barres bloquées : elles reçoivent les ordres mais ne bougent plus.
    pub blocked: bool,
}

/// Usure (%) d'un composant du faux jeu, sauf avis contraire de [`Sim::wear`].
fn usual_wear(part: Part) -> f64 {
    match part {
        Part::Core => 9.0,
        Part::PrimaryPump(_) | Part::SgPump(_) => 12.0,
        Part::Turbine(_) => 26.0,
        Part::VacuumPump => 21.0,
        Part::Heaters => 7.0,
        Part::Alternator(_) => 5.0,
        Part::Ejectors => 4.0,
        Part::CirculationPump => 3.5,
        Part::Transformer(_) => 2.0,
        Part::DosingPump | Part::FilterPump => 1.0,
        _ => 0.0,
    }
}

/// Xénon du faux jeu à l'équilibre à la puissance nominale, en % comme CORE_XENON_CUMULATIVE.
const XENON_PCT_NOMINAL: f64 = 20.0;

/// Cœur « comme le jeu », d'après son code (lu le 2026-12-17, lecture seule) et l'essai de l'auteur
/// du même jour (705 ppm, cœur froid) : CORE_FACTOR = pente × (1 − ppm/3500) × facteur xénon ×
/// (seuil − insertion), nul au-dessus du seuil. Le jeu recalcule CORE_FACTOR à chaque cycle de
/// fission (environ 0,8 s de jeu) ; une hausse de plus de 0,5 (0,2 en mode avancé) d'un cycle à
/// l'autre est un « pic de puissance » qui fait produire plus d'iode, donc de xénon, pendant 5 min.
#[derive(Debug, Clone, PartialEq)]
pub struct GameCore {
    /// Insertion (%) sous laquelle le cœur chauffe : 96,46 % mesuré chez l'auteur (le code donne
    /// 100 particules par bloc de combustible contre 8 barres × 13 à 100 % d'insertion, soit ~96 %).
    pub onset: f64,
    /// CORE_FACTOR par % d'insertion sous le seuil, sans bore ni xénon : 0,914 (0,73 mesuré à
    /// 705 ppm, divisé par 1 − 705/3500).
    pub slope_unit: f64,
    /// Concentration qui absorberait tout (_BORO_ABSORCION_POR_UNIDAD du jeu), ppm.
    pub boron_worth: f64,
    /// Facteur xénon = 1 − poids × xénon % / 100 (1,25 en mode simplifié du jeu, 1,6 sinon).
    pub xenon_weight: f64,
    /// Iode (%, CORE_IODINE_CUMULATIVE), 0 sauf avec [`Sim::game_poison`] ; facteur 1 − 0,5 × iode / 100.
    pub iodine_pct: f64,
    /// MW thermiques par unité de CORE_FACTOR : calé sur l'essai (CORE_FACTOR 0,35 → 0,27 °C/s à froid).
    pub mw_per_factor: f64,
    /// Passage de la chaleur du combustible à l'eau (s).
    pub fuel_lag_s: f64,
    /// Durée d'un cycle de fission (s de jeu).
    pub cycle_s: f64,
    /// Hausse de CORE_FACTOR d'un cycle à l'autre comptée comme pic de puissance : 0,5 en
    /// difficulté Normale (celle de l'auteur, GAME_DIFFICULTY 1), 0,2 au-delà.
    pub peak_threshold: f64,
    /// CORE_FACTOR du dernier cycle.
    pub factor: f64,
    cycle_left: f64,
    /// Pics de puissance comptés.
    pub peaks: u32,
    /// Allumages et extinctions du cœur (CORE_STATE qui passe de 0 à 1 ou l'inverse).
    pub flips: u32,
}

impl Default for GameCore {
    fn default() -> Self {
        Self {
            onset: 96.46,
            slope_unit: 0.914,
            boron_worth: 3500.0,
            xenon_weight: 1.25,
            iodine_pct: 0.0,
            mw_per_factor: 154.0,
            fuel_lag_s: 3.0,
            cycle_s: 0.8,
            peak_threshold: 0.5,
            factor: 0.0,
            cycle_left: 0.0,
            peaks: 0,
            flips: 0,
        }
    }
}

impl GameCore {
    /// Part des particules laissée par le bore, le xénon et l'iode (1 = rien n'absorbe).
    pub fn chemistry(&self, ppm: f64, xenon_pct: f64) -> f64 {
        (1.0 - ppm / self.boron_worth).clamp(0.0, 1.0)
            * (1.0 - self.xenon_weight * xenon_pct / 100.0).clamp(0.0, 1.0)
            * (1.0 - 0.5 * self.iodine_pct / 100.0).clamp(0.0, 1.0)
    }

    /// CORE_IODINE_GENERATION : la chaleur, moins ce que le bore en retire.
    pub fn iodine_generation(&self, ppm: f64) -> f64 {
        (self.factor - ppm / 7200.0).max(0.0)
    }

    /// CORE_XENON_GENERATION : l'iode qui se désintègre (un peu moins quand le bore monte), et une part
    /// directe du cœur.
    pub fn xenon_generation(&self, ppm: f64) -> f64 {
        0.2466 * (1.0 - ppm / 10_000.0).max(0.5) * (self.iodine_pct + 0.738 * self.iodine_generation(ppm))
    }

    /// CORE_FACTOR d'un cœur à une cellule pleine, pour une insertion, un bore et un xénon donnés.
    pub fn factor_at(&self, insertion: f64, ppm: f64, xenon_pct: f64) -> f64 {
        self.slope_unit * self.chemistry(ppm, xenon_pct) * (self.onset - insertion).max(0.0)
    }

    /// CORE_FACTOR de plusieurs cellules, comme dans le code du jeu : combustible (%, 0 : rien qui
    /// réagisse) et insertion des barres (`None` : pas de barres) de chaque emplacement. Une cellule
    /// pleine s'éteint à `onset` d'insertion, une cellule à moitié usée à la moitié. Ce que les barres
    /// n'ont pas absorbé de leur cellule, elles l'absorbent ensuite des autres.
    pub fn factor_of(&self, cells: &[(f64, Option<f64>); FUEL_BAYS], ppm: f64, xenon_pct: f64) -> f64 {
        let chem = self.chemistry(ppm, xenon_pct);
        // En % d'insertion équivalents : une cellule pleine demande `onset` % de barres.
        let mut left = 0.0;
        for &(fuel, insertion) in cells {
            let balance = self.onset * fuel / 100.0 - insertion.unwrap_or(0.0);
            left += if balance > 0.0 { chem * balance } else { balance / MODERATION };
        }
        self.slope_unit * left.max(0.0)
    }

    /// Bore qui donne `factor` à cette insertion (calage d'un état d'équilibre).
    pub fn ppm_for(&self, factor: f64, insertion: f64, xenon_pct: f64) -> f64 {
        let xe = self.chemistry(0.0, xenon_pct).max(0.01);
        let k = factor / (self.slope_unit * xe * (self.onset - insertion).max(0.01));
        (self.boron_worth * (1.0 - k)).clamp(0.0, self.boron_worth)
    }
}

/// Vanne motorisée : l'actionneur la pousse vers l'ouverture ou la fermeture ; au repos (OFF),
/// le « jeu » la referme doucement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimValve {
    pub position: f64,
    pub actuator: &'static str,
}

impl SimValve {
    fn closed() -> Self {
        Self { position: 0.0, actuator: "OFF" }
    }
    fn opened() -> Self {
        Self { position: 100.0, actuator: "OFF" }
    }
    /// OPEN ouvre, CLOSE ferme, OFF arrête le moteur : la vanne reste où elle est.
    fn step(&mut self, dt: f64) {
        let target = match self.actuator {
            "OPEN" => 100.0,
            "CLOSE" => 0.0,
            _ => return,
        };
        self.position += (target - self.position).clamp(-20.0 * dt, 20.0 * dt);
    }
}

/// Le jeu annonce la puissance absorbée par les bancs (RES_EFFECTIVELY_DERIVED_ENERGY_MW) toutes les
/// ≈ 8,5 s de jeu, avec la demande du moment mais une production vieille de 20 à 34 s (journaux du 18 au
/// 27/12).
const BANKS_REFRESH_S: f64 = 8.5;
const BANKS_LAG_S: f64 = 26.0;

/// Bancs de résistances du faux jeu, comme le jeu : l'interrupteur d'un banc ne le branche (ou ne
/// le débranche) qu'au moment où on l'actionne, et seulement si le réseau interne est actif. Un banc
/// construit alors que son interrupteur était déjà sur marche reste donc débranché.
#[derive(Debug, Clone)]
pub struct SimBanks {
    /// RESISTOR_BANKS_MAIN_SWITCH.
    pub main: bool,
    /// RESISTOR_BANK_0x_SWITCH (position de l'interrupteur).
    pub switch: [bool; BANKS],
    /// Banc branché par son interrupteur (état interne du jeu, distinct de la position de l'interrupteur).
    pub linked: [bool; BANKS],
    pub built: [bool; BANKS],
    pub destroyed: [bool; BANKS],
    /// Banc en maintenance (ou porte ouverte, levier de dérivation…) : jamais branché.
    pub blocked: [bool; BANKS],
    /// Capacité de chaque banc (barres en place, MW).
    pub capacity_mw: [f64; BANKS],
    pub temperature: [f64; BANKS],
    /// Réseau interne actif (sinon le jeu annonce 0 pour chaque banc).
    pub network_active: bool,
    /// Puissance absorbée au dernier pas (MW).
    pub absorbed_mw: f64,
    /// Puissance absorbée annoncée par l'API (MW) : en retard, voir [`BANKS_LAG_S`].
    pub shown_mw: f64,
    /// Manœuvres des interrupteurs des bancs reçues.
    pub toggles: u32,
}

impl SimBanks {
    /// Quatre bancs de classe C (250 MW) construits et branchés.
    pub fn healthy() -> Self {
        Self {
            main: true,
            switch: [true; BANKS],
            linked: [true; BANKS],
            built: [true; BANKS],
            destroyed: [false; BANKS],
            blocked: [false; BANKS],
            capacity_mw: [250.0; BANKS],
            temperature: [20.0; BANKS],
            network_active: true,
            absorbed_mw: 0.0,
            shown_mw: 0.0,
            toggles: 0,
        }
    }

    pub fn connected(&self, i: usize) -> bool {
        self.main && self.built[i] && !self.destroyed[i] && !self.blocked[i] && self.linked[i]
    }

    /// Situation renvoyée par le jeu dans RESISTOR_BANKS_JSON (« IsInstalled »).
    pub fn situation(&self, i: usize) -> i64 {
        if !self.built[i] {
            0
        } else if self.destroyed[i] {
            2
        } else if !self.network_active {
            0
        } else if self.connected(i) {
            1
        } else {
            3
        }
    }

    pub fn capacity(&self) -> f64 {
        (0..BANKS).filter(|&i| self.connected(i)).map(|i| self.capacity_mw[i]).sum()
    }

    /// Le joueur (ou le pilote) actionne l'interrupteur d'un banc.
    pub fn set_switch(&mut self, i: usize, on: bool) {
        if self.switch[i] != on {
            self.switch[i] = on;
            self.toggles += 1;
            if self.network_active {
                self.linked[i] = on;
            }
        }
    }

    /// Réponse de RESISTOR_BANKS_JSON.
    pub fn json(&self) -> String {
        let mut banks = Map::new();
        for i in 0..BANKS {
            banks.insert(
                format!("Resistor_Bank_0{}", i + 1),
                json!({ "IsInstalled": self.situation(i), "Temperature": self.temperature[i] }),
            );
        }
        json!({ "resistors": banks }).to_string()
    }

    /// Un pas de temps : le surplus se répartit sur les bancs branchés, qui chauffent avec leur charge.
    fn step(&mut self, to_absorb_mw: f64, dt: f64) {
        let capacity = self.capacity();
        self.absorbed_mw = to_absorb_mw.clamp(0.0, capacity);
        let load = if capacity > 0.0 { to_absorb_mw.max(0.0) / capacity } else { 0.0 };
        for i in 0..BANKS {
            let target = if self.connected(i) { 20.0 + 300.0 * load.min(2.0) } else { 20.0 };
            self.temperature[i] += (target - self.temperature[i]) * (dt / 40.0).min(1.0);
        }
    }
}

/// Transformateurs du faux jeu, comme le jeu : la puissance vers le réseau se partage entre ceux qui sont
/// branchés, en proportion de leur capacité, réduite par leur usure.
#[derive(Debug, Clone)]
pub struct SimTransformers {
    /// Puissance nominale de chaque emplacement (MW), améliorations comprises ; `None` : rien de posé.
    pub mw: [Option<f64>; TRANSFORMERS],
    /// Intégrité (%).
    pub integrity: [f64; TRANSFORMERS],
    /// Levier du joueur : baissé (faux), le transformateur ne porte rien, et l'API ne le montre pas.
    pub lever: [bool; TRANSFORMERS],
    /// Charge annoncée par le jeu (% de la capacité branchée), en retard comme les bancs.
    pub shown_load_pct: f64,
}

impl SimTransformers {
    /// Trois transformateurs de classe C (350 MW) branchés.
    pub fn healthy() -> Self {
        Self::new([Some(350.0); TRANSFORMERS])
    }

    pub fn new(mw: [Option<f64>; TRANSFORMERS]) -> Self {
        Self { mw, integrity: [100.0; TRANSFORMERS], lever: [true; TRANSFORMERS], shown_load_pct: 0.0 }
    }

    /// Ce que les transformateurs branchés peuvent porter (MW).
    pub fn capacity(&self) -> f64 {
        (0..TRANSFORMERS).filter(|&i| self.lever[i]).filter_map(|i| Some(self.mw[i]? * self.integrity[i] / 100.0)).sum()
    }

    fn load_pct(&self, to_grid_mw: f64) -> f64 {
        let capacity = self.capacity();
        if capacity > 0.0 { to_grid_mw.max(0.0) / capacity * 100.0 } else { 0.0 }
    }

    /// L'alarme du jeu s'allume dès qu'un transformateur s'abîme.
    pub fn overloaded(&self) -> bool {
        self.shown_load_pct > crate::control::grid::TRANSFORMER_DAMAGE_PCT
    }
}

#[derive(Debug, Clone)]
pub struct Sim {
    pub time: f64,
    pub speed: f64,
    pub rods_pos: f64,
    pub rods_ordered: f64,
    pub power_th: f64,
    pub core_temp: f64,
    pub boron_ppm: f64,
    pub dosage_rate: f64,
    pub filter_speed: f64,
    /// Interrupteur de la pompe du filtre au bore et vannes d'entrée et de sortie de la colonne à ions,
    /// manœuvrés par le joueur seulement. Comme le jeu : la pompe tourne même vannes fermées.
    pub filter_switch: bool,
    pub column_valves: [SimValve; 2],
    /// Temps réel (s) que le jeu met à donner du courant à une pompe de bore, donc à la mettre en marche,
    /// et temps de marche demandé (s de jeu) au dosage et au filtre.
    pub boron_pump_lag_s: f64,
    pub boron_pumps_on_s: [f64; 2],
    /// La pompe de dosage peut avoir du courant (elle n'a pas d'interrupteur).
    pub dosing_power: bool,
    /// Le réservoir d'acide borique est vide : la pompe de dosage tourne à sec.
    pub acid_empty: bool,
    pub xenon: f64,
    /// Iode et xénon qui évoluent comme dans le vrai jeu (voir [`IODINE_GAIN`]) au lieu du xénon
    /// simplifié du faux jeu. Se règle avec [`Sim::with_game_poison`].
    pub game_poison: bool,
    pub prim_ordered: [f64; LOOPS],
    pub prim_speed: [f64; LOOPS],
    /// Interrupteurs des pompes de circulation, manœuvrés par le joueur seulement (comme le jeu).
    pub prim_switch: [bool; LOOPS],
    pub sec_switch: [bool; LOOPS],
    pub pz_pressure: f64,
    pub spray: SimValve,
    pub vent: SimValve,
    pub relief: SimValve,
    pub sg_liquid: [f64; LOOPS],
    pub sg_pressure: [f64; LOOPS],
    pub sg_steam: [f64; LOOPS],
    pub sec_ordered: [f64; LOOPS],
    pub sec_speed: [f64; LOOPS],
    /// Évents des GV (STEAM_GEN_x_VENT_SWITCH) : `true` = ouvert.
    pub sg_vent: [bool; LOOPS],
    /// Purges des GV (VALVULA_DRAIN_EVA01..03).
    pub sg_drain: [SimValve; LOOPS],
    /// Vapeur qui sort de chaque GV (turbine + contournement + évent) et eau qui y entre (kg/s).
    pub sg_outlet: [f64; LOOPS],
    pub sg_inlet: [f64; LOOPS],
    pub mscv_ordered: [f64; LOOPS],
    pub mscv: [f64; LOOPS],
    pub bypass_ordered: [f64; LOOPS],
    pub bypass: [f64; LOOPS],
    pub gen_kw: [f64; LOOPS],
    /// Vitesse des turbines (tr/min).
    pub rpm: [f64; LOOPS],
    /// Couple des turbines (% du couple max), STEAM_TURBINE_x_TORQUE.
    pub torque: [f64; LOOPS],
    /// Couple imposé (essais : turbine qui s'emballe avec plus de 100 % de couple).
    pub torque_forced: [Option<f64>; LOOPS],
    /// Compensateur de couple du jeu (journal de l'auteur du 30/12/2026, Demande totale), turbines couplées : le
    /// couple reste figé tant que sa cible bouge de moins de [`COMPENSATOR_BAND`], puis rejoint en ≈ 20 s celle
    /// du moment où il est parti, alors que les MW suivent tout de suite la vapeur admise.
    pub torque_compensator: bool,
    /// Compensateur : cible que le couple est en train de rejoindre (%).
    torque_moving: [Option<f64>; LOOPS],
    /// Réglage de vitesse du joueur (tr/min) : une turbine découplée plafonne à 3 060 + ce réglage.
    pub rpm_offset: [f64; LOOPS],
    /// Alternateurs couplés qui ont décroché (couple sous 2 %) : à éviter.
    pub stalls: u32,
    /// Sortie de vapeur max de chaque GV (kg/s). Plus basse que ce que le cœur lui fait produire : sa
    /// pression monte et le contournement, servi en premier, peut prendre toute la vapeur de la turbine.
    pub sg_outlet_max: [f64; LOOPS],
    /// Chaleur passée du cœur aux GV pour un même débit primaire (1 = le réglage du faux jeu).
    pub heat_exchange: f64,
    /// Débit d'un contournement grand ouvert (kg/s par bar). Le jeu : autant que la vanne d'admission
    /// (sortie du GV = 0,5 × (contournement + admission), 50 au plus, journal du 18/12 à 12h13) ;
    /// le faux jeu en donne moins par défaut ([`K_BYPASS`]).
    pub bypass_k: [f64; LOOPS],
    /// Débit d'une vanne d'admission grande ouverte (kg/s par bar) : [`K_OUT`] par défaut.
    pub mscv_k: [f64; LOOPS],
    /// Vitesse des vannes de contournement (% par seconde). Le jeu : ≈ 1,25 %/s.
    pub bypass_rate: f64,
    /// Capacité des bancs de résistances annoncée (RES_ABSORPTION_CAPACITY_MW, MW) ; `None` : variable
    /// absente. Le jeu annonce 0 quand les barres de résistance ne sont pas activées.
    pub resistor_capacity_mw: Option<f64>,
    /// Bancs de résistances (interrupteurs, état de chaque banc). Si `resistor_capacity_mw` est donné,
    /// il remplace la capacité calculée.
    pub banks: Option<SimBanks>,
    pub transformers: SimTransformers,
    /// INVENTORY_HTML : `false` imite un jeu qui ne le connaît pas.
    pub has_inventory: bool,
    /// Sauvegardes du jeu, comme le pilote les lit sur le PC.
    pub saves: Vec<crate::control::savegame::SaveNote>,
    /// Consommation de la centrale (kW, unités de GENERATOR_x_KW) : ≈ 320 dans la partie du 17/12.
    pub consumption_kw: f64,
    /// Disjoncteurs des alternateurs : `true` = fermé (couplé). Le jeu renvoie l'inverse dans
    /// GENERATOR_x_BREAKER (`true` = ouvert), et ne permet pas de le commander par l'API.
    pub breaker_closed: [bool; LOOPS],
    /// « Joueur » simulé : couple un alternateur resté 5 s à 3 060 ± 3 tr/min, et le découple quand le
    /// pilote l'a déchargé (couplé depuis plus d'une minute, et sous 6 % de couple pendant 20 s alors que
    /// la ville demande plus : le pilote tient 4 % au moins). Faux par défaut : les tests manœuvrent eux-mêmes.
    pub auto_couple: bool,
    sync_for: [f64; LOOPS],
    low_load_for: [f64; LOOPS],
    coupled_for: [f64; LOOPS],
    /// Alternateurs que le « joueur » vient de découpler (instant) : il ne les recouple pas tant qu'ils
    /// tournent encore (pendant une mise à l'arrêt, le pilote en garde un lancé pour les pompes).
    let_go: [Option<f64>; LOOPS],
    /// Couplages faits loin de la vitesse de synchro (plus de 10 tr/min d'écart) : à éviter.
    pub bad_syncs: u32,
    /// Déclenchements des turbines (survitesse ou STEAM_TURBINE_TRIP).
    pub trips: u32,
    /// Événements à afficher par le programme du faux jeu (couplage, déclenchement…).
    pub events: Vec<String>,
    pub cond_temp: f64,
    pub cond_air: f64,
    pub cond_volume: f64,
    pub circ_switch: bool,
    pub circ_ordered: f64,
    pub circ_speed: f64,
    pub vacuum_pump: bool,
    /// Pompe à vide en mode STARTUP (à fond) ; sinon OPERATIONAL (économe).
    pub vacuum_startup: bool,
    pub makeup: bool,
    /// Temps (s) pendant lequel cette pompe, coupée, verse encore.
    makeup_run_on_s: f64,
    pub purge: SimValve,
    /// Évents des turbines (VALVULA_VENT_TURBINA_01..03).
    pub turbine_vent: [SimValve; LOOPS],
    /// Vapeur dans les turbines (bar) : elle y reste après l'arrêt tant que l'évent est fermé.
    pub turbine_bar: [f64; LOOPS],
    /// Évent du cœur, vidange du cœur dans le CST (RCV) et vidange du CST.
    pub core_vent: SimValve,
    pub core_drain: SimValve,
    pub store_drain: SimValve,
    /// Eau du cœur et du CST (L), et pompe de charge qui remplit le cœur depuis le CST.
    pub core_water: f64,
    pub store_water: f64,
    pub core_fill: bool,
    /// Temps (s) pendant lequel cette pompe, coupée, verse encore, et temps depuis sa dernière dose.
    core_run_on_s: f64,
    core_dose_s: f64,
    /// Réservoir extérieur (L), ses deux pompes, et la vanne qui mène au CST.
    pub reservoir: f64,
    pub store_pump: bool,
    pub reservoir_pump: bool,
    pub store_feed: SimValve,
    /// Vannes M01 et M02 : ouvertes, elles mènent une part de l'eau de la pompe interne à d'autres cuves.
    pub store_branches: [SimValve; 2],
    /// Panne simulée : la pompe interne tourne sans rien envoyer.
    pub reservoir_blocked: bool,
    /// Pompes de charge, dans l'ordre : cœur, CST, réservoir extérieur, condenseur. Allumées sans tourner (panne
    /// simulée), nombre de démarrages, et temps (s) passé à sec ou vers une cuve pleine, qui les use dans le jeu.
    pub fill_broken: [bool; 4],
    pub fill_starts: [u32; 4],
    pub fill_worn_s: f64,
    /// Piscine du cœur et sa réserve (L), pompe qui la remplit (`Some(true)`) ou la vide, et ses démarrages. Une
    /// trappe du combustible ou une porte de la piscine ouverte l'empêche de tourner ; seules les trappes se lisent.
    pub pool: f64,
    pub pool_store: f64,
    pub pool_pump: Option<bool>,
    pub pool_starts: u32,
    pub pool_gate_open: bool,
    /// Le tableau des vannes ne donne pas la piscine (autre version du jeu).
    pub pool_hidden: bool,
    pub hatch_open: [bool; FUEL_BAYS],
    pool_dry_s: f64,
    /// Temps (s) passé avec une pompe de circulation qui tourne à sec, cœur ou condenseur vide.
    pub dry_running_s: f64,
    /// Entrées d'air par les fuites (bar/s).
    pub air_leak: f64,
    /// Vannes motrices des éjecteurs (STEAM_EJECTOR_*_MOTIVE_VALVE, %) : démarrage (vapeur des GV)
    /// et fonctionnement (vapeur des turbines).
    pub ejector_startup: f64,
    pub ejector_operational: f64,
    /// Vapeur motrice arrivant aux éjecteurs (0-1 par vanne grande ouverte), STEAM_EJECTOR_MOTIVE en %.
    pub ejector_motive: f64,
    /// Vanne de retour de la rétention vers le condenseur (%), et volume de la rétention (L).
    pub return_valve: f64,
    pub retention: f64,
    /// Vannes manuelles du train de vide : aspiration du condenseur, aspiration de la pompe, casse-vide.
    pub cond_suction: SimValve,
    pub pump_suction: SimValve,
    pub vacuum_breaker: SimValve,
    pub demand_mw: f64,
    /// La ville attend du courant. Sinon l'API donne quand même la demande habituelle, et tout part aux bancs.
    pub city_waits: bool,
    /// Dérivation vers les bancs réglée à la main (% de la production).
    pub manual_divert: Option<f64>,
    /// Événement « Demande totale » en cours : comme le jeu (dérivation automatique), le surplus au-delà
    /// de la demande ne part plus aux bancs de résistances, seul le courant des alternateurs découplés y va.
    pub total_demand_event: bool,
    /// Instants récents (temps, production couplée, courant à vide, en MW), pour [`Sim::show_banks`].
    banks_past: VecDeque<(f64, f64, f64)>,
    banks_refresh_at: f64,
    /// Demande du réseau au fil du temps : (instant en s, MW), répétée toutes les heures.
    pub demand_profile: Vec<(f64, f64)>,
    pub scram: bool,
    /// Poids des derniers 10 % d'insertion (réactivité par % d'extraction en dessous de 10 %).
    pub bottom_worth: f64,
    /// Facteur appliqué à la contre-réaction de température (1 = modèle de base).
    pub temp_feedback: f64,
    /// Réactivité ajoutée (combustible neuf, etc.).
    pub reactivity_bias: f64,
    /// Température du cœur où le faux jeu affiche son alarme de température (vapeur dans le cœur
    /// 8 °C plus bas, beaucoup de vapeur 15 °C plus haut). Calée pour un cœur vers 300 °C.
    pub game_alarm_temp: f64,
    /// Composants améliorés (tout à 1 = centrale d'origine).
    pub upgrades: Upgrades,
    prev_core_temp: f64,
    /// Modèle du cœur (comme le jeu par défaut).
    pub core: CoreKind,
    /// Cœur comme le jeu : réglages et état.
    pub gc: GameCore,
    /// Vitesse de déplacement des barres (%/s).
    pub rods_speed: f64,
    /// Mouvements des barres : départs, et changements de sens (le « claquement » entendu en jeu).
    pub rod_starts: u32,
    pub rod_reversals: u32,
    rod_dir: i8,
    rod_moving: bool,
    /// Vitesse de chauffe filtrée (pour CORE_STATE_CRITICALITY).
    rate_filtered: f64,
    /// Température de l'eau de chaque GV, avec le refroidissement du jeu ([`Sim::with_game_cooling`]).
    game_cooling: Option<[f64; LOOPS]>,
    /// Chaleur et température comme dans le jeu ([`Sim::with_game_heat`]) : température au début du cycle en
    /// cours, et ce qu'il en reste (s).
    steady: Option<(f64, f64)>,
    /// Part de l'écart avec l'air que le cœur perd par cycle dans ce cas : 100 fois moins en difficulté Avancée, où
    /// le jeu ne stabilise pas non plus la température.
    pub passive_loss: f64,
    /// Lectures en retard, comme dans le jeu ([`Sim::with_game_readings`]).
    readings: Option<Readings>,
    /// Minute de jeu de la dernière dose de bore, pendant une injection.
    dose_minute: Option<f64>,
    /// Interrupteur de l'alimentation externe, manœuvré par le joueur seulement (comme le jeu).
    pub external_supply: bool,
    /// Pression du GV (bar) sous laquelle une turbine découplée garde sa vitesse sans plus rien produire :
    /// 45 bar dans la partie du 28/12/2026 (couple ≈ 2,4 %), jamais par défaut.
    pub feeble_under_bar: f64,
    /// Secondes passées sans turbine ni alimentation externe, et les mêmes avec le cœur allumé.
    pub blackout_s: f64,
    pub blackout_lit_s: f64,
    /// Les pompes repartent lentement après une coupure.
    pumps_recovering: bool,
    /// CORE_OPERATION_MODE sur SHUTDOWN : le jeu n'y touche pas aux barres, et le combustible peut réagir.
    pub mode_shutdown: bool,
    /// Combustible de chaque emplacement (CORE_BAY_x_STATE : 1 descendu, 2 remonté), et déplacement en
    /// cours (état visé, secondes restantes).
    pub bays: [i64; FUEL_BAYS],
    /// Combustible restant de chaque cellule (%), et temps avant qu'elle réagisse (s) : une cellule
    /// descendue dans un cœur qui en a déjà une attend une minute de jeu.
    pub fuel: [f64; FUEL_BAYS],
    fuel_wait: [f64; FUEL_BAYS],
    /// Barres des emplacements 2 à 9 (`None` : pas de barres ; le premier n'est jamais lu ici).
    pub more_rods: [Option<SimRods>; FUEL_BAYS],
    /// Le joueur a sorti les barres du premier emplacement.
    pub rods_out: bool,
    /// Bancs activés par le joueur sur le panneau des barres : les autres ignorent les ordres.
    pub bank_active: [bool; FUEL_BAYS],
    bay_moves: [Option<(i64, f64)>; FUEL_BAYS],
    /// Vannes d'isolement des GV : eau du condenseur, et eau chaude du cœur.
    pub sg_feed: [SimValve; LOOPS],
    pub core_outlet: [SimValve; LOOPS],
    /// Interrupteur du chauffage du pressuriseur, manœuvré par le joueur seulement.
    pub heaters_switch: bool,
    /// Usure et intégrité (%) d'un composant dans le rapport d'entretien ; les autres ont celles de
    /// [`usual_wear`], et une intégrité de 100 %.
    pub wear: BTreeMap<Part, (f64, f64)>,
    /// Ce que le jeu signale sur un alternateur ou une turbine.
    pub wear_notes: BTreeMap<Part, String>,
    /// Le rapport commence par une autre de ses parties : leur ordre change d'une partie du jeu à l'autre.
    pub report_shift: usize,
    /// Rapport que le jeu garde depuis sa dernière analyse ; `None` : il vient toujours d'être refait.
    pub old_report: Option<String>,
    /// Vannes bloquées, dans le rapport.
    pub bad_valves: u32,
}

/// Ce que l'API montre avec retard (journaux de l'auteur du 28/12/2026, vitesse ×4) : la chaleur suit un
/// ordre des barres en 1 à 1,6 s de jeu, mais leur position se lit jusqu'à 5 s après. Et une lecture de temps en temps tombe au milieu du calcul de la température,
/// [`BLIP`] °C trop haut.
#[derive(Debug, Clone)]
struct Readings {
    banks: [Option<f64>; FUEL_BAYS],
    refresh_s: f64,
    refresh_at: f64,
    blip: bool,
}
const BLIP: f64 = 0.28;
const BLIP_EVERY_S: f64 = 18.0;

impl Default for Sim {
    fn default() -> Self {
        Self::new()
    }
}

impl Sim {
    /// Centrale chaude, en production à environ 800 MW, à peu près à l'équilibre.
    pub fn new() -> Self {
        let mut sim = Self {
            time: 0.0,
            speed: 1.0,
            rods_pos: 46.6,
            rods_ordered: 46.6,
            power_th: 2415.0,
            core_temp: 303.1,
            boron_ppm: 500.0,
            dosage_rate: 0.0,
            filter_speed: 0.0,
            filter_switch: true,
            column_valves: [SimValve::opened(), SimValve::opened()],
            boron_pump_lag_s: 0.0,
            boron_pumps_on_s: [0.0; 2],
            dosing_power: true,
            acid_empty: false,
            xenon: 0.805,
            game_poison: false,
            prim_ordered: [50.0; LOOPS],
            prim_speed: [50.0; LOOPS],
            prim_switch: [true; LOOPS],
            sec_switch: [true; LOOPS],
            pz_pressure: PRESSURIZER_OPERATIVE,
            spray: SimValve::closed(),
            vent: SimValve::closed(),
            relief: SimValve::closed(),
            // 65 % : niveau visé par le jeu (bande normale 60-70 %).
            sg_liquid: [39_000.0; LOOPS],
            sg_pressure: [65.0; LOOPS],
            sg_steam: [503.0; LOOPS],
            sec_ordered: [55.9; LOOPS],
            sec_speed: [55.9; LOOPS],
            sg_vent: [false; LOOPS],
            sg_drain: [SimValve::closed(); LOOPS],
            sg_outlet: [503.0; LOOPS],
            sg_inlet: [503.0; LOOPS],
            mscv_ordered: [51.6; LOOPS],
            mscv: [51.6; LOOPS],
            bypass_ordered: [0.0; LOOPS],
            bypass: [0.0; LOOPS],
            gen_kw: [266_700.0; LOOPS],
            rpm: [SYNC_RPM; LOOPS],
            torque: [266.7 / ALTERNATOR_MW * 100.0; LOOPS],
            torque_forced: [None; LOOPS],
            torque_compensator: false,
            torque_moving: [None; LOOPS],
            rpm_offset: [0.0; LOOPS],
            stalls: 0,
            sg_outlet_max: [SG_OUTLET_MAX; LOOPS],
            heat_exchange: 1.0,
            bypass_k: [K_BYPASS; LOOPS],
            mscv_k: [K_OUT; LOOPS],
            bypass_rate: 5.0,
            resistor_capacity_mw: None,
            banks: Some(SimBanks::healthy()),
            transformers: SimTransformers::healthy(),
            has_inventory: true,
            saves: Vec::new(),
            consumption_kw: 320.0,
            breaker_closed: [true; LOOPS],
            auto_couple: false,
            sync_for: [0.0; LOOPS],
            low_load_for: [0.0; LOOPS],
            coupled_for: [0.0; LOOPS],
            let_go: [None; LOOPS],
            bad_syncs: 0,
            trips: 0,
            events: Vec::new(),
            cond_temp: 38.0,
            cond_air: 0.0014,
            cond_volume: 225_000.0,
            circ_switch: true,
            circ_ordered: 70.0,
            circ_speed: 70.0,
            vacuum_pump: true,
            vacuum_startup: false,
            makeup: false,
            makeup_run_on_s: 0.0,
            purge: SimValve::closed(),
            turbine_vent: [SimValve::closed(); LOOPS],
            turbine_bar: [20.0; LOOPS],
            core_vent: SimValve::closed(),
            core_drain: SimValve::closed(),
            store_drain: SimValve::closed(),
            core_water: CORE_WATER,
            store_water: STORE_WATER,
            core_fill: false,
            core_run_on_s: 0.0,
            core_dose_s: 0.0,
            reservoir: RESERVOIR_WATER,
            store_pump: false,
            reservoir_pump: false,
            store_feed: SimValve::closed(),
            store_branches: [SimValve::closed(); 2],
            reservoir_blocked: false,
            fill_broken: [false; 4],
            fill_starts: [0; 4],
            fill_worn_s: 0.0,
            pool: POOL_MAX,
            pool_store: POOL_STORE_WATER,
            pool_pump: None,
            pool_starts: 0,
            pool_gate_open: false,
            pool_hidden: false,
            hatch_open: [false; FUEL_BAYS],
            pool_dry_s: 0.0,
            dry_running_s: 0.0,
            air_leak: 0.0005,
            ejector_startup: 0.0,
            // Vapeur des turbines qui équilibre ce que tire la pompe économe.
            ejector_operational: 16.0,
            ejector_motive: 0.0,
            return_valve: 0.0,
            retention: 1000.0,
            cond_suction: SimValve::opened(),
            pump_suction: SimValve::opened(),
            vacuum_breaker: SimValve::closed(),
            demand_mw: 800.0,
            city_waits: true,
            manual_divert: None,
            total_demand_event: false,
            banks_past: VecDeque::new(),
            banks_refresh_at: 0.0,
            demand_profile: vec![(0.0, 800.0), (600.0, 950.0), (1500.0, 700.0), (2400.0, 850.0)],
            scram: false,
            bottom_worth: 0.012,
            temp_feedback: 1.0,
            reactivity_bias: 0.0,
            game_alarm_temp: 355.0,
            upgrades: Upgrades::default(),
            prev_core_temp: 303.1,
            core: CoreKind::Game,
            gc: GameCore::default(),
            rods_speed: 1.0,
            rod_starts: 0,
            rod_reversals: 0,
            rod_dir: 0,
            rod_moving: false,
            rate_filtered: 0.0,
            game_cooling: None,
            steady: None,
            passive_loss: PASSIVE_LOSS,
            readings: None,
            dose_minute: None,
            external_supply: true,
            feeble_under_bar: 0.0,
            blackout_s: 0.0,
            blackout_lit_s: 0.0,
            pumps_recovering: false,
            mode_shutdown: false,
            bays: std::array::from_fn(|i| i64::from(i == 0)),
            fuel: std::array::from_fn(|i| if i == 0 { 100.0 } else { 0.0 }),
            fuel_wait: [0.0; FUEL_BAYS],
            more_rods: [None; FUEL_BAYS],
            rods_out: false,
            bank_active: [true; FUEL_BAYS],
            bay_moves: [None; FUEL_BAYS],
            sg_feed: [SimValve::opened(); LOOPS],
            core_outlet: [SimValve::opened(); LOOPS],
            heaters_switch: true,
            wear: BTreeMap::new(),
            wear_notes: BTreeMap::new(),
            report_shift: 0,
            old_report: None,
            bad_valves: 0,
        };
        sim.update_demand();
        // Cœur comme le jeu : le bore est calé pour que la puissance d'équilibre sorte des barres à 46,6 %.
        let factor = sim.power_th / sim.gc.mw_per_factor;
        sim.boron_ppm = sim.gc.ppm_for(factor, sim.rods_pos, sim.xenon_pct());
        sim.gc.factor = factor;
        sim
    }

    /// Le même état, avec l'ancien modèle de cœur « cinétique » (500 ppm de bore).
    pub fn kinetic(mut self) -> Self {
        self.core = CoreKind::Kinetic;
        if self.rods_pos < 99.0 {
            self.boron_ppm = 500.0;
        }
        self
    }

    /// Le même cœur avec ces cellules (combustible restant, en %), chacune avec ses barres à la position de
    /// celles de la première. En puissance, les barres sont replacées pour garder la même chaleur.
    pub fn with_cells(mut self, fuel: &[f64]) -> Self {
        for i in 0..FUEL_BAYS {
            let fuel = fuel.get(i).copied().unwrap_or(0.0);
            self.fuel[i] = fuel;
            self.bays[i] = i64::from(fuel > 0.0);
            self.more_rods[i] = (i > 0 && fuel > 0.0).then_some(SimRods { pos: 0.0, ordered: 0.0, blocked: false });
        }
        let factor = self.gc.factor;
        if factor > 0.0 {
            // Recherche par moitiés : moins les barres sont enfoncées, plus il y a de chaleur.
            let (mut low, mut high) = (0.0, 100.0);
            for _ in 0..50 {
                self.set_all_rods((low + high) / 2.0);
                if self.game_factor() > factor { low = self.rods_pos } else { high = self.rods_pos }
            }
        } else {
            self.set_all_rods(self.rods_pos);
        }
        self
    }

    /// Place tout de suite toutes les barres à cette insertion (%).
    pub fn set_all_rods(&mut self, insertion: f64) {
        (self.rods_pos, self.rods_ordered) = (insertion, insertion);
        for rods in self.more_rods.iter_mut().flatten() {
            (rods.pos, rods.ordered) = (insertion, insertion);
        }
    }

    /// Position de chaque banc (insertion, %) ; `None` sans barres.
    pub fn banks_pos(&self) -> [Option<f64>; FUEL_BAYS] {
        std::array::from_fn(|i| if i == 0 { (!self.rods_out).then_some(self.rods_pos) } else { self.more_rods[i].map(|r| r.pos) })
    }

    fn no_rods(&self) -> bool {
        self.banks_pos().iter().all(Option::is_none)
    }

    /// CORE_FACTOR que donnent en ce moment les cellules et les barres.
    pub fn game_factor(&self) -> f64 {
        let banks = self.banks_pos();
        let cells = std::array::from_fn(|i| {
            let reacts = self.bays[i] == 1 && self.fuel_wait[i] <= 0.0;
            (if reacts { self.fuel[i] } else { 0.0 }, banks[i])
        });
        self.gc.factor_of(&cells, self.boron_ppm, self.xenon_pct())
    }

    /// Iode et xénon comme dans le vrai jeu, à partir de ces valeurs (en %).
    pub fn with_game_poison(mut self, iodine_pct: f64, xenon_pct: f64) -> Self {
        self.game_poison = true;
        self.gc.iodine_pct = iodine_pct;
        self.xenon = xenon_pct / XENON_PCT_NOMINAL;
        self
    }

    /// Cœur et GV qui refroidissent comme dans le vrai jeu (voir [`COOLING_LOSS`]).
    pub fn with_game_cooling(mut self) -> Self {
        self.game_cooling = Some(self.sg_pressure.map(saturation_temp));
        self
    }

    /// Chaleur du cœur comme dans le jeu en difficulté Normale (voir [`DEGREES_PER_FACTOR`]) : l'essentiel
    /// se perd, et la température ne bouge pas tant que la chaleur est à ≈ 0,2 de l'équilibre.
    pub fn with_game_heat(mut self) -> Self {
        self.gc.mw_per_factor = GAME_MW_PER_FACTOR;
        self.steady = Some((self.core_temp, self.gc.cycle_s));
        self
    }

    /// Position des barres et température lues comme dans le jeu (voir [`Readings`]) : la position est relue
    /// toutes les `refresh_s` secondes de jeu, 4 au plus à vitesse ×4.
    pub fn with_game_readings(mut self, refresh_s: f64) -> Self {
        self.readings = Some(Readings { banks: self.banks_pos(), refresh_s, refresh_at: self.time, blip: false });
        self
    }

    /// Bore versé à ce pas (ppm), comme par le jeu : une dose d'un coup par minute de jeu, et une petite dès
    /// que la pompe démarre (journaux de l'auteur : 4 ppm puis 20 par minute, pour 20 g/min commandés).
    fn game_dose(&mut self) -> f64 {
        if !self.dosing_runs() {
            self.dose_minute = None;
            return 0.0;
        }
        let minute = (self.time / GAME_MINUTE_S).floor();
        let share = match self.dose_minute.replace(minute) {
            None => 0.2,
            Some(last) if last != minute => 1.0,
            Some(_) => 0.0,
        };
        share * self.dosage_rate * self.upgrades.dosing_pump
    }

    /// Une turbine donne son courant à la centrale : couplée, ou découplée mais lancée et chargée par
    /// les bancs de résistances (comme le jeu, qui prend l'alternateur dès qu'il produit).
    pub fn supplied_by_turbine(&self) -> bool {
        (0..LOOPS).any(|i| self.breaker_closed[i] || self.gen_kw[i] >= self.consumption_kw)
    }

    /// Ni turbine ni alimentation externe.
    pub fn blackout(&self) -> bool {
        !self.external_supply && !self.supplied_by_turbine()
    }

    /// Xénon en %, comme CORE_XENON_CUMULATIVE (cœur comme le jeu) ; fraction de l'équilibre nominal
    /// pour l'ancien modèle.
    pub fn xenon_pct(&self) -> f64 {
        match self.core {
            CoreKind::Game => self.xenon * XENON_PCT_NOMINAL,
            CoreKind::Kinetic => self.xenon,
        }
    }

    /// CORE_FACTOR tel que le jeu l'affiche.
    pub fn core_factor(&self) -> f64 {
        match self.core {
            CoreKind::Game => self.gc.factor,
            CoreKind::Kinetic => self.power_th / NOMINAL_THERMAL,
        }
    }

    /// Centrale à l'arrêt à froid : barres enfoncées à fond, cœur à 20 °C, presque pas de bore,
    /// pas de xénon, turbines arrêtées.
    pub fn cold_shutdown() -> Self {
        let mut sim = Self::new();
        sim.rods_pos = 100.0;
        sim.rods_ordered = 100.0;
        sim.power_th = 0.001;
        sim.core_temp = 20.0;
        sim.prev_core_temp = 20.0;
        sim.boron_ppm = 7.0;
        sim.xenon = 0.0;
        sim.gc.factor = 0.0;
        sim.sg_pressure = [1.0; LOOPS];
        sim.sg_steam = [0.0; LOOPS];
        sim.sec_ordered = [0.0; LOOPS];
        sim.sec_speed = [0.0; LOOPS];
        sim.sg_outlet = [0.0; LOOPS];
        sim.sg_inlet = [0.0; LOOPS];
        sim.turbines_stopped();
        sim.cond_temp = 20.0;
        sim.demand_profile = vec![(0.0, 0.0)];
        sim.update_demand();
        sim
    }

    /// Arrêt à froid comme dans la partie de l'auteur (instantané du 2026-12-17) : condenseur à l'air
    /// (vide nul, 1 bar), pompes de circulation, à vide et d'appoint arrêtées, GV vides avec leurs
    /// évents ouverts, 472 L dans le réservoir de rétention, et toutes les pompes primaires et
    /// secondaires éteintes (interrupteurs du joueur sur arrêt).
    pub fn cold_unprepared() -> Self {
        let mut sim = Self::cold_shutdown();
        sim.prim_switch = [false; LOOPS];
        sim.sec_switch = [false; LOOPS];
        sim.prim_speed = [0.0; LOOPS];
        sim.ejector_operational = 0.0;
        sim.sg_liquid = [0.0; LOOPS];
        sim.sg_vent = [true; LOOPS];
        sim.cond_air = AIR_MAX;
        sim.cond_temp = 16.5;
        sim.circ_switch = false;
        sim.circ_ordered = 0.0;
        sim.circ_speed = 0.0;
        sim.vacuum_pump = false;
        sim.vacuum_startup = true;
        sim.makeup = false;
        sim.retention = 472.0;
        sim
    }

    /// Cœur comme dans la partie de l'auteur le 2026-12-17 : arrêt à froid, dose de 700 ppm prête,
    /// pompes primaires à fond ; le cœur s'allume à 96,46 % d'insertion. (Avec l'ancien modèle
    /// « cinétique », réglé pour diverger à froid vers 96 % d'insertion et rester sur-critique à
    /// chaud à 94 %, voir [`Sim::kinetic`].)
    pub fn cold_touchy_core() -> Self {
        let mut sim = Self::cold_shutdown();
        sim.boron_ppm = 700.0;
        sim.bottom_worth = 0.004;
        sim.temp_feedback = 0.1;
        sim.reactivity_bias = 0.0488;
        // Dans le jeu, rien d'affiché à 350 °C : alarme du faux jeu au-delà des seuils du pilote.
        sim.game_alarm_temp = 440.0;
        sim.prim_ordered = [100.0; LOOPS];
        sim.prim_speed = [100.0; LOOPS];
        sim
    }

    /// Le joueur allume les pompes primaire et secondaire d'un circuit (interrupteurs).
    pub fn player_starts_loop(&mut self, i: usize) {
        self.prim_switch[i] = true;
        self.sec_switch[i] = true;
    }

    /// Statut d'une pompe de circulation, comme le jeu : 0 interrupteur sur arrêt, 1 en montée de
    /// vitesse, 2 à la vitesse demandée.
    fn pump_status(switch: bool, speed: f64, ordered: f64) -> f64 {
        if !switch {
            0.0
        } else if (speed - ordered).abs() > 0.5 {
            1.0
        } else {
            2.0
        }
    }

    /// Une pompe secondaire tourne, comme dans le jeu (journal du 17/12) : interrupteur sur marche et
    /// au moins 1 % demandé. À 0 %, le jeu l'affiche arrêtée (statut 0, « Active » et
    /// « EnergySufficent » faux), et elle repart d'elle-même dès qu'on lui redemande 1 %.
    pub fn sec_pump_on(&self, i: usize) -> bool {
        self.sec_switch[i] && self.sec_ordered[i] >= 1.0
    }

    /// Une pompe primaire suit la même règle (journal du 31/12) : neuve et allumée, mais à 0 %, le jeu la dit arrêtée.
    pub fn prim_pump_on(&self, i: usize) -> bool {
        self.prim_switch[i] && self.prim_ordered[i] >= 1.0
    }

    /// Le joueur remplace une pompe primaire : la neuve est arrêtée, à 0 % demandé.
    pub fn replace_primary_pump(&mut self, i: usize, switch: bool) {
        (self.prim_switch[i], self.prim_ordered[i], self.prim_speed[i]) = (switch, 0.0, 0.0);
    }

    /// Change la température du cœur (essais).
    pub fn set_core_temp(&mut self, temp: f64) {
        self.core_temp = temp;
        self.prev_core_temp = temp;
    }

    pub fn extraction(&self) -> f64 {
        100.0 - self.rods_pos
    }

    /// Turbines à l'arrêt : admission fermée, alternateurs découplés, vitesse nulle.
    pub fn turbines_stopped(&mut self) {
        self.mscv_ordered = [0.0; LOOPS];
        self.mscv = [0.0; LOOPS];
        self.gen_kw = [0.0; LOOPS];
        self.rpm = [0.0; LOOPS];
        self.torque = [0.0; LOOPS];
        self.breaker_closed = [false; LOOPS];
    }

    /// Puissance envoyée au réseau (MW) : alternateurs couplés seulement (comme le jeu, un alternateur
    /// découplé qui tourne affiche aussi des kW).
    pub fn grid_mw(&self) -> f64 {
        (0..LOOPS).filter(|&i| self.breaker_closed[i]).map(|i| self.gen_kw[i]).sum::<f64>() / 1000.0
    }

    /// RES_DIVERT_SURPLUS_FROM_MW : ce que la ville prend au plus d'une production (MW), le reste part aux bancs.
    fn divert_from(&self, grid_mw: f64) -> f64 {
        match self.manual_divert {
            Some(pct) => grid_mw * (1.0 - pct / 100.0),
            None if self.city_waits => self.demand_mw.max(0.0),
            None => 0.0,
        }
    }

    /// Part d'une production (MW) qui passe par les transformateurs : la centrale se sert avant, et le
    /// surplus au-delà de la demande part aux bancs, sauf pendant la Demande totale.
    fn through_transformers(&self, grid_mw: f64) -> f64 {
        let sent = (grid_mw - self.consumption_kw / 1000.0).max(0.0);
        match (self.city_waits, self.total_demand_event) {
            (false, _) => 0.0,
            (true, true) => sent,
            (true, false) => sent.min(self.divert_from(grid_mw)),
        }
    }

    /// Charge des transformateurs en ce moment (% de la capacité branchée).
    pub fn transformer_load_pct(&self) -> f64 {
        self.transformers.load_pct(self.through_transformers(self.grid_mw()))
    }

    /// Le joueur ferme le disjoncteur d'un alternateur (couplage au réseau).
    pub fn close_breaker(&mut self, i: usize) {
        if self.breaker_closed[i] {
            return;
        }
        if (self.rpm[i] - SYNC_RPM).abs() > 10.0 {
            self.bad_syncs += 1;
            self.events.push(format!("Alternateur {} couplé HORS SYNCHRO à {:.0} tr/min !", i + 1, self.rpm[i]));
        } else {
            self.events.push(format!("Alternateur {} couplé au réseau à {:.0} tr/min", i + 1, self.rpm[i]));
        }
        self.breaker_closed[i] = true;
        self.rpm[i] = SYNC_RPM;
    }

    /// Le joueur ouvre le disjoncteur d'un alternateur (découplage, ou perte de charge s'il produit).
    pub fn open_breaker(&mut self, i: usize) {
        if self.breaker_closed[i] {
            self.events.push(format!("Alternateur {} découplé ({:.0} MW)", i + 1, self.gen_kw[i] / 1000.0));
        }
        self.breaker_closed[i] = false;
    }

    /// Déclenchement des turbines : admission fermée d'un coup, alternateurs découplés.
    pub fn trip(&mut self) {
        self.trips += 1;
        self.events.push(format!("DÉCLENCHEMENT des turbines (vitesses {:?} tr/min)", self.rpm.map(|r| r.round())));
        for i in 0..LOOPS {
            self.mscv_ordered[i] = 0.0;
            self.mscv[i] = 0.0;
            self.breaker_closed[i] = false;
            self.gen_kw[i] = 0.0;
            self.torque_forced[i] = None;
        }
    }

    fn update_demand(&mut self) {
        let t = self.time % 3600.0;
        if let Some((_, mw)) = self.demand_profile.iter().rev().find(|(at, _)| *at <= t) {
            self.demand_mw = *mw;
        }
    }

    pub fn reactivity(&self) -> f64 {
        // Les derniers 10 % d'insertion (barres d'arrêt) pèsent lourd ; la contre-réaction de
        // température est plus faible à froid qu'en fonctionnement.
        let shutdown_banks = -self.bottom_worth * (10.0 - self.extraction()).max(0.0);
        let temperature = self.temp_feedback
            * if self.core_temp >= 250.0 { -0.0003 * (self.core_temp - 300.0) } else { 0.015 + 0.0001 * (250.0 - self.core_temp) };
        0.0006 * (self.extraction() - 50.0) + shutdown_banks - 1e-4 * self.boron_ppm - 0.025 * self.xenon
            + temperature
            + 0.069
            + self.reactivity_bias
    }

    /// Avance le modèle de `dt` secondes (découpé en petits pas pour rester stable).
    pub fn step(&mut self, dt: f64) {
        let mut left = dt;
        while left > 1e-9 {
            let h = left.min(0.1);
            self.substep(h);
            left -= h;
        }
        // Bancs de résistances : courant des alternateurs découplés et surplus au-delà de la demande.
        let decoupled: f64 = (0..LOOPS).filter(|&i| !self.breaker_closed[i]).map(|i| self.gen_kw[i].max(0.0)).sum::<f64>() / 1000.0;
        let surplus = if self.total_demand_event { 0.0 } else { (self.grid_mw() - self.divert_from(self.grid_mw())).max(0.0) };
        if let Some(banks) = &mut self.banks {
            banks.step(decoupled + surplus, dt);
        }
        self.show_banks(decoupled);
        let (now, banks) = (self.time, self.banks_pos());
        if let Some(r) = &mut self.readings {
            if now >= r.refresh_at {
                r.banks = banks;
                r.refresh_at += r.refresh_s;
            }
            r.blip = now % BLIP_EVERY_S < dt;
        }
    }

    /// Puissance absorbée annoncée par l'API, comme dans le jeu : relue toutes les [`BANKS_REFRESH_S`],
    /// avec la demande du moment mais la production d'il y a [`BANKS_LAG_S`].
    fn show_banks(&mut self, decoupled: f64) {
        self.banks_past.push_back((self.time, self.grid_mw(), decoupled));
        while self.banks_past.get(1).is_some_and(|(at, ..)| self.time - at >= BANKS_LAG_S) {
            self.banks_past.pop_front();
        }
        if self.time < self.banks_refresh_at {
            return;
        }
        self.banks_refresh_at = self.time + BANKS_REFRESH_S;
        let Some(&(_, grid, decoupled)) = self.banks_past.front() else { return };
        self.transformers.shown_load_pct = self.transformers.load_pct(self.through_transformers(grid));
        let surplus = if self.total_demand_event { 0.0 } else { (grid - self.divert_from(grid)).max(0.0) };
        if let Some(banks) = &mut self.banks {
            banks.shown_mw = (decoupled + surplus).clamp(0.0, banks.capacity());
        }
    }

    fn substep(&mut self, dt: f64) {
        self.time += dt;
        self.update_demand();
        let approach = |value: &mut f64, target: f64, rate: f64| {
            *value += (target - *value).clamp(-rate * dt, rate * dt);
        };

        // Actionneurs.
        if self.scram {
            self.rods_ordered = 100.0;
            self.more_rods.iter_mut().flatten().for_each(|rods| rods.ordered = 100.0);
        }
        let before = self.rods_pos;
        let rods_rate = if self.scram { 10.0 } else { self.rods_speed };
        approach(&mut self.rods_pos, self.rods_ordered, rods_rate);
        for rods in self.more_rods.iter_mut().flatten().filter(|rods| !rods.blocked) {
            approach(&mut rods.pos, rods.ordered, rods_rate);
        }
        // Mouvements des barres : chaque départ, et chaque changement de sens, s'entend dans le jeu.
        let dir = if self.rods_pos > before + 1e-9 {
            1
        } else if self.rods_pos < before - 1e-9 {
            -1
        } else {
            0
        };
        if dir != 0 {
            if !self.rod_moving {
                self.rod_starts += 1;
            }
            if self.rod_dir == -dir {
                self.rod_reversals += 1;
            }
            self.rod_dir = dir;
        }
        self.rod_moving = dir != 0;
        // Sans courant, les pompes ralentissent ; elles repartent lentement quand il revient.
        let blackout = self.blackout();
        if blackout {
            self.blackout_s += dt;
            if self.core_factor() > 0.0 {
                self.blackout_lit_s += dt;
            }
            self.pumps_recovering = true;
            let kept = 0.5_f64.powf(dt);
            for speed in self.prim_speed.iter_mut().chain(&mut self.sec_speed).chain([&mut self.circ_speed]) {
                *speed *= kept;
            }
        }
        let pump_rate = |normal: f64| match (blackout, self.pumps_recovering) {
            (true, _) => 0.0,
            (false, true) => BLACKOUT_RECOVERY,
            (false, false) => normal,
        };
        let (prim_rate, sec_rate, circ_rate) = (pump_rate(5.0), pump_rate(10.0), pump_rate(5.0));
        for i in 0..LOOPS {
            // Interrupteur du joueur sur arrêt : la pompe s'arrête, quelle que soit sa consigne.
            // Le jeu multiplie la vitesse d'une pompe par son intégrité.
            let integrity = self.wear.get(&Part::PrimaryPump(i)).map_or(1.0, |(integrity, _)| integrity / 100.0);
            let prim_target = if self.prim_pump_on(i) { self.prim_ordered[i] * integrity } else { 0.0 };
            let sec_target = if self.sec_pump_on(i) { self.sec_ordered[i] } else { 0.0 };
            approach(&mut self.prim_speed[i], prim_target, prim_rate);
            approach(&mut self.sec_speed[i], sec_target, sec_rate);
            // Les vannes d'admission se ferment vite (comme les servomoteurs des vraies turbines).
            let mscv_rate = if self.mscv_ordered[i] < self.mscv[i] { 25.0 } else { 5.0 };
            approach(&mut self.mscv[i], self.mscv_ordered[i], mscv_rate);
            approach(&mut self.bypass[i], self.bypass_ordered[i], self.bypass_rate);
        }
        let integrity = self.wear.get(&Part::CirculationPump).map_or(1.0, |(integrity, _)| integrity / 100.0);
        let circ_target = if self.circ_switch { self.circ_ordered * integrity } else { 0.0 };
        approach(&mut self.circ_speed, circ_target, circ_rate);
        if !blackout && (0..LOOPS).all(|i| !self.prim_switch[i] || (self.prim_speed[i] - self.prim_ordered[i]).abs() < 0.5) {
            self.pumps_recovering = false;
        }
        self.spray.step(dt);
        self.vent.step(dt);
        self.relief.step(dt);
        for valve in self.sg_drain.iter_mut().chain(&mut self.sg_feed).chain(&mut self.core_outlet).chain(&mut self.turbine_vent) {
            valve.step(dt);
        }
        self.step_core_water(dt);
        for (bay, step) in self.bays.iter_mut().zip(&mut self.bay_moves) {
            if let Some((target, left)) = step {
                *left -= dt;
                if *left <= 0.0 {
                    *bay = *target;
                    *step = None;
                }
            }
        }
        self.fuel_wait.iter_mut().for_each(|left| *left = (*left - dt).max(0.0));

        // Chimie et xénon.
        let up = self.upgrades;
        let dosed = if self.acid_empty {
            0.0
        } else if self.steady.is_some() {
            self.game_dose()
        } else if self.dosing_runs() {
            self.dosage_rate / 100.0 * 4.0 * up.dosing_pump * dt
        } else {
            0.0
        };
        let [dosing, filtering] = [self.dosage_rate > 0.0, self.filter_on()];
        for (on_s, on) in self.boron_pumps_on_s.iter_mut().zip([dosing, filtering]) {
            *on_s = if on { *on_s + dt } else { 0.0 };
        }
        let through = self.column_valves.iter().map(|v| v.position / 100.0).fold(1.0, f64::min);
        let filter = if filtering { self.filter_speed / 100.0 * through } else { 0.0 };
        self.boron_ppm += dosed - filter * 0.01 * up.filter_pump * self.boron_ppm * dt;
        self.boron_ppm = self.boron_ppm.max(0.0);
        if self.game_poison {
            let minutes = dt / GAME_MINUTE_S;
            let iodine = self.gc.iodine_pct;
            let xenon = self.xenon_pct();
            let xenon_generation = self.gc.xenon_generation(self.boron_ppm);
            self.gc.iodine_pct += (IODINE_GAIN * self.gc.iodine_generation(self.boron_ppm) - IODINE_DECAY * iodine) * minutes;
            self.xenon += (XENON_GAIN * xenon_generation - XENON_DECAY * xenon) * minutes / XENON_PCT_NOMINAL;
            for (fuel, _) in self.fuel.iter_mut().zip(&self.bays).filter(|(_, bay)| **bay == 1) {
                *fuel = (*fuel - FUEL_BURN * minutes).max(0.0);
            }
        } else {
            let xe_eq = self.power_th / NOMINAL_THERMAL;
            self.xenon += (xe_eq - self.xenon) / XENON_TAU * dt;
        }

        // Neutronique.
        match self.core {
            CoreKind::Game => {
                // CORE_FACTOR recalculé à chaque cycle de fission ; la chaleur gagne l'eau avec un petit retard.
                self.gc.cycle_left -= dt;
                if self.gc.cycle_left <= 0.0 {
                    self.gc.cycle_left += self.gc.cycle_s;
                    let new = self.game_factor();
                    if new > self.gc.factor + self.gc.peak_threshold {
                        self.gc.peaks += 1;
                    }
                    if (new > 0.0) != (self.gc.factor > 0.0) {
                        self.gc.flips += 1;
                    }
                    self.gc.factor = new;
                }
                let heat = self.gc.factor * self.gc.mw_per_factor;
                self.power_th = (self.power_th + (heat - self.power_th) * dt / (self.gc.fuel_lag_s + dt)).max(0.0);
            }
            CoreKind::Kinetic => {
                let rho = self.reactivity();
                self.power_th = (self.power_th * (rho * dt / 0.1).exp() + 0.01 * dt).clamp(0.001, 6000.0);
            }
        }

        // Échange cœur → GV.
        let mut q_total = 0.0;
        let mut q = [0.0; LOOPS];
        for i in 0..LOOPS {
            let flow = (self.prim_speed[i] / 100.0 * up.primary_pumps[i]).clamp(0.0, PRIMARY_PIPE * up.primary_pipes[i] / PRIMARY_PUMP_CAPACITY);
            // Chaleur comme dans le jeu : proportionnelle au débit. Sinon elle suit moins bien ; les deux lois
            // donnent la même à 50 %.
            let carried = if self.steady.is_some() && self.game_cooling.is_none() {
                flow * 0.5_f64.powf(0.8) / 0.5
            } else {
                flow.powf(0.8)
            };
            let wet = (self.sg_liquid[i] / 5000.0).min(1.0);
            q[i] = match &self.game_cooling {
                None => UA * self.heat_exchange * carried * (self.core_temp - saturation_temp(self.sg_pressure[i])).max(0.0) * wet,
                Some(water) => {
                    let gap = self.core_temp - water[i];
                    (if gap > 0.0 { UA } else { UA_BACK }) * self.heat_exchange * carried * gap * wet
                }
            } * self.core_outlet[i].position
                / 100.0;
            q_total += q[i];
        }
        let loss = match self.game_cooling {
            None => 0.01 * (self.core_temp - 20.0),
            Some(_) => COOLING_LOSS * (self.core_temp - 20.0) - DECAY_HEAT_MW,
        };
        self.prev_core_temp = self.core_temp;
        if self.steady.is_none() {
            self.core_temp += (self.power_th - q_total - loss) / CORE_HEAT_CAPACITY * dt;
        }
        if let Some((start, left)) = &mut self.steady {
            let heat = DEGREES_PER_FACTOR * (self.power_th - q_total) / self.gc.mw_per_factor;
            self.core_temp += (heat - self.passive_loss * (self.core_temp - 20.0)) / self.gc.cycle_s * dt;
            *left -= dt;
            if *left <= 0.0 {
                if self.passive_loss >= PASSIVE_LOSS && self.core_temp > STEADY_ABOVE && (self.core_temp - *start).abs() < STEADY_DEGREES {
                    self.core_temp = *start;
                }
                *start = self.core_temp;
                *left += self.gc.cycle_s;
            }
        }
        let core_rate = (self.core_temp - self.prev_core_temp) / dt;
        self.rate_filtered += (core_rate - self.rate_filtered) * dt / (6.0 + dt);

        // GV, turbines, condenseur.
        let mut steam_in = 0.0;
        let mut turbine_steam = 0.0;
        let mut bypass_steam = 0.0;
        let mut feed_total = 0.0;
        for i in 0..LOOPS {
            let p = self.sg_pressure[i];
            // Comme le jeu : sortie du GV plafonnée, le contournement se sert en premier, la turbine
            // prend le reste.
            let outlet_max = self.sg_outlet_max[i];
            let out_bypass = (self.bypass_k[i] * self.bypass[i] / 100.0 * p).min(outlet_max);
            let out_turbine = (self.mscv_k[i] * self.mscv[i] / 100.0 * p).min(outlet_max - out_bypass);
            let out_vent = if self.sg_vent[i] { K_VENT * (p - 1.0).max(0.0) } else { 0.0 };
            let steam = match &mut self.game_cooling {
                None => {
                    let steam = q[i] / H_FG;
                    self.sg_pressure[i] = (p + (steam - out_turbine - out_bypass - out_vent) / SG_STEAM_CAPACITY * dt).max(1.0);
                    steam
                }
                // L'eau du GV garde sa chaleur : il s'en évapore ce qui sort, et sa pression suit sa température.
                Some(water) => {
                    let steam = if water[i] > 100.0 { out_turbine + out_bypass + out_vent } else { 0.0 };
                    let stored = (self.sg_liquid[i] * SG_HEAT_PER_L).max(5.0);
                    water[i] = (water[i] + (q[i] - steam * H_FG) / stored * dt).max(20.0);
                    self.sg_pressure[i] = (water[i] / 100.0).powi(4).max(1.0);
                    steam
                }
            };
            self.sg_steam[i] = steam;
            let feed_path = self.sg_feed[i].position / 100.0;
            let feed = if self.cond_volume > 1000.0 { self.sec_speed[i] / 100.0 * FEED_MAX * up.sec_pumps[i] * feed_path } else { 0.0 };
            let drain = self.sg_drain[i].position / 100.0 * DRAIN_MAX;
            self.sg_liquid[i] = (self.sg_liquid[i] + (feed - steam - drain) * dt).clamp(0.0, SG_CAPACITY);
            self.sg_outlet[i] = out_turbine + out_bypass + out_vent;
            self.sg_inlet[i] = feed;
            let mechanical = out_turbine * MW_PER_KGS * up.turbines[i];
            let pmax = ALTERNATOR_MW * up.turbines[i];
            // Couple : suit la vapeur admise (rien sous 30 bar), sans à-coups (jeu : 0,2 à 5 % par cycle).
            let feeble = !self.breaker_closed[i] && p < self.feeble_under_bar && out_turbine > 0.0;
            let normal = if p > 30.0 { mechanical / pmax * 100.0 } else { 0.0 };
            let target = self.torque_forced[i].unwrap_or(if feeble { FEEBLE_TORQUE } else { normal });
            let compensated = self.torque_compensator && self.breaker_closed[i];
            let (gap, step) = if compensated {
                if (target - self.torque[i]).abs() >= COMPENSATOR_BAND {
                    self.torque_moving[i].get_or_insert(target);
                }
                let gap = self.torque_moving[i].map_or(0.0, |goal| goal - self.torque[i]);
                if gap.abs() < 0.01 {
                    self.torque_moving[i] = None;
                }
                (gap, (gap.abs() * 0.08).max(0.16) * dt)
            } else {
                let gap = target - self.torque[i];
                (gap, (gap.abs() * 0.5).clamp(1.0, 25.0) * dt)
            };
            self.torque[i] = (self.torque[i] + gap.clamp(-step, step)).max(0.0);
            let t = self.torque[i];
            // Vitesse en % de la vitesse max : monte à partir de 2 % de couple, baisse vite en dessous.
            let accel = if t >= TORQUE_MIN { SPIN_UP * t / 100.0 } else { -(SPIN_DOWN - t / 100.0).max(SPIN_DOWN_MIN) };
            let accel = accel - self.turbine_vent[i].position / 100.0 * VENT_BRAKE;
            if self.turbine_vent[i].position > 0.0 {
                self.turbine_bar[i] = (self.turbine_bar[i] - 10.0 * dt).max(1.0);
            } else if self.mscv[i] + self.bypass[i] > 0.5 {
                self.turbine_bar[i] = self.sg_pressure[i].max(1.0);
            }
            if self.breaker_closed[i] {
                // Couplée : le réseau tient la vitesse tant que le couple suffit, sinon elle décroche.
                let spin = (self.rpm[i] / SYNC_RPM * 100.0 + accel * dt).clamp(0.0, 100.0);
                self.rpm[i] = SYNC_RPM * spin / 100.0;
                if self.rpm[i] < SYNC_RPM - STALL_RPM {
                    self.stalls += 1;
                    self.events.push(format!("Alternateur {} DÉCROCHÉ du réseau (couple {t:.1} %)", i + 1));
                    self.open_breaker(i);
                }
            } else {
                // Découplée : plafonne à sa vitesse max (3 060 + réglage du joueur), sauf au-delà de 100 % de couple.
                let cap = SYNC_RPM + self.rpm_offset[i];
                let top = t.max(100.0);
                let spin = (self.rpm[i] / cap * 100.0 + accel * dt).clamp(0.0, top);
                self.rpm[i] = cap * spin / 100.0;
            }
            // Comme le jeu : des kW dès que la turbine tourne avec du couple, disjoncteur ouvert ou fermé,
            // au plus ce que donne la vapeur admise.
            let steam_cap = if compensated { COMPENSATED_KW } else { STEAM_KW_CAP };
            let kw = (pmax * t / 100.0 * self.rpm[i] / SYNC_RPM).min(steam_cap * mechanical) * 1000.0;
            self.gen_kw[i] = if feeble { 0.0 } else { kw };
            steam_in += out_turbine + out_bypass;
            turbine_steam += out_turbine;
            bypass_steam += out_bypass;
            feed_total += feed;
        }
        if self.rpm.iter().any(|&r| r > OVERSPEED_TRIP_RPM) {
            self.trip();
        }
        if self.auto_couple {
            self.simulated_player(dt);
        }
        let water = (self.circ_speed / 100.0 * CIRC_PUMP_CAPACITY * up.circulation_pump).min(CIRC_PIPE);
        let cooling = 2.0 * water / CIRC_PUMP_CAPACITY * (self.cond_temp - 15.0);
        self.cond_temp += (0.0184 * steam_in - cooling - 0.02 * (self.cond_temp - 20.0)) / 50.0 * dt;
        // Air dans le condenseur : entrées par les fuites (et le casse-vide), sorties par la pompe à
        // vide et les éjecteurs, à travers l'aspiration du condenseur.
        for valve in [&mut self.cond_suction, &mut self.pump_suction, &mut self.vacuum_breaker] {
            valve.step(dt);
        }
        let suction = self.cond_suction.position / 100.0;
        let pump_path = suction * self.pump_suction.position / 100.0;
        // Pompe à vide : comme le jeu, elle tire l'eau du réservoir de rétention et ne fait le vide
        // qu'à proportion de ce qu'elle en retire (rétention vide : elle tourne à sec, sans effet).
        let (pump_k, draw_max) = match (self.vacuum_pump, self.vacuum_startup) {
            (false, _) => (0.0, 0.0),
            (true, true) => (0.004, VACUUM_PUMP_DRAW[0]),
            (true, false) => (0.0012, VACUUM_PUMP_DRAW[1]),
        };
        let wanted = draw_max * pump_path;
        let extracted = wanted.min(self.retention / dt.max(1e-9));
        let water_frac = if wanted > 0.0 { extracted / wanted } else { 0.0 };
        let draw = self.cond_air / (self.cond_air + 0.002);
        let pump = pump_k * pump_path * draw * water_frac;
        // Comme le jeu : la SMSI prend sa vapeur sur la ligne du contournement (Tubo.Propulsar,
        // dérivation SMSI). Contournement fermé : pas de vapeur motrice, même GV sous pression.
        let motive_startup = (self.ejector_startup / 100.0 * SMSI_STEAM).min(bypass_steam) / SMSI_STEAM;
        let motive_operational = self.ejector_operational / 100.0 * (turbine_steam / 1500.0).clamp(0.0, 1.0);
        self.ejector_motive = motive_startup + motive_operational;
        // Rétention pleine : le refoulement des éjecteurs est bloqué.
        let free = if self.retention >= RETENTION_CAPACITY - 1.0 { 0.0 } else { 1.0 };
        let ejector = (0.004 * motive_startup + 0.003 * motive_operational) * suction * free * draw;
        let leak = self.air_leak + self.vacuum_breaker.position / 100.0 * 0.05;
        self.cond_air = (self.cond_air + (leak - pump - ejector) * dt).clamp(0.0, AIR_MAX);
        // Rétention : remplie par la vapeur motrice des éjecteurs, vidée par la pompe à vide et la
        // vanne de retour (toutes deux vers le condenseur).
        let fill = EJECTOR_FILL * (motive_startup + motive_operational) * free;
        let returned = (self.return_valve / 100.0 * 20.0).min((self.retention / dt.max(1e-9) - extracted).max(0.0) + fill);
        self.retention = (self.retention + (fill - extracted - returned) * dt).clamp(0.0, RETENTION_CAPACITY);
        let returned = returned + extracted;
        self.makeup_run_on_s = if self.fill_runs()[3] { MAKEUP_RUN_ON_S } else { self.makeup_run_on_s - dt };
        let faster = if self.speed >= ASLEEP_SPEED { ASLEEP_FILL } else { 1.0 };
        let makeup = if self.makeup_run_on_s > 0.0 { MAKEUP_FLOW * faster } else { 0.0 };
        self.purge.step(dt);
        let purge = self.purge.position / 100.0 * PURGE_FLOW;
        self.cond_volume = (self.cond_volume + (steam_in - feed_total + makeup + returned - purge - 10.0) * dt)
            .clamp(0.0, CONDENSER_CAPACITY);

        // Pressuriseur : dilatation, chauffage automatique, aspersion, évent, décharge.
        let heaters = if self.heaters_on() { 0.2 } else { 0.0 };
        let dp = 0.8 * core_rate + heaters
            - self.spray.position / 100.0 * 0.8
            - self.vent.position / 100.0 * 1.5
            - self.relief.position / 100.0 * 4.0
            + 0.02 * (0.3 * self.time).cos();
        self.pz_pressure = (self.pz_pressure + dp * dt).max(1.0);
    }

    /// Eau du cœur : vidange vers le CST tant qu'il a de la place, vidange du CST, remplissage.
    fn step_core_water(&mut self, dt: f64) {
        let ours = [&mut self.core_vent, &mut self.core_drain, &mut self.store_drain, &mut self.store_feed];
        // Ces vannes bougent en temps réel, quelle que soit la vitesse du jeu (journal du 31/12/2026 : ≈ 6 s).
        let wall = dt / self.speed.max(1.0);
        ours.into_iter().chain(&mut self.store_branches).for_each(|valve| valve.step(wall));
        let flow = |valve: SimValve| valve.position / 100.0 * CORE_DRAIN_FLOW * dt;
        self.store_water = (self.store_water - flow(self.store_drain)).max(0.0);
        let out = flow(self.core_drain).min(self.core_water).min(STORE_MAX - self.store_water);
        self.core_water -= out;
        self.store_water += out;
        let [core_on, store_runs, reservoir_runs, _] = self.fill_runs();
        if core_on {
            self.core_run_on_s = if self.speed >= 4.0 { CORE_RUN_ON_FAST_S } else { CORE_RUN_ON_S };
        } else {
            self.core_run_on_s -= dt;
        }
        let core_runs = self.core_run_on_s > 0.0;
        let worn = [
            core_runs && (self.store_water <= 0.0 || self.core_water >= CORE_WATER_MAX),
            store_runs && (self.reservoir <= 0.0 || self.store_water >= STORE_MAX),
        ];
        self.fill_worn_s += worn.into_iter().filter(|worn| *worn).count() as f64 * dt;
        if core_runs {
            self.core_dose_s += dt;
            let doses = self.core_dose_s.floor();
            self.core_dose_s -= doses;
            let faster = if self.speed >= ASLEEP_SPEED { ASLEEP_FILL } else { 1.0 };
            let filled = (CORE_FILL_FLOW * doses * faster).min(self.store_water).min(CORE_WATER_MAX - self.core_water);
            // L'eau ajoutée n'a pas de bore.
            self.boron_ppm *= self.core_water / (self.core_water + filled).max(1.0);
            self.core_water += filled;
            self.store_water -= filled;
        }
        if reservoir_runs {
            self.reservoir += STORE_FILL_FLOW * dt;
        }
        if store_runs && !self.reservoir_blocked {
            let open = |valve: SimValve| valve.position / 100.0;
            let feed = open(self.store_feed);
            let lost = self.store_branches.into_iter().map(open).sum::<f64>();
            let share = feed / (feed + lost).max(1e-9);
            let pumped = ((feed + lost).min(1.0) * STORE_FILL_FLOW * dt).min(self.reservoir);
            self.reservoir -= pumped;
            self.store_water = (self.store_water + pumped * share).min(STORE_MAX);
        }
        if let Some(fill) = self.pool_pump.filter(|_| self.pool_pump_runs()) {
            let room = if fill { self.pool_store.min(POOL_MAX - self.pool) } else { self.pool };
            let asleep = self.speed >= ASLEEP_SPEED;
            let moved = (POOL_FLOW * dt * if asleep { ASLEEP_FILL } else { 1.0 }).min(room);
            let signed = if fill { moved } else { -moved };
            self.pool += signed;
            self.pool_store -= signed;
            self.pool_dry_s = if moved > 0.0 { 0.0 } else { self.pool_dry_s + dt * if asleep { ASLEEP_FILL } else { 1.0 } };
            if self.pool_dry_s > DRY_GRACE_S {
                self.fill_worn_s += dt;
            }
        } else {
            self.pool_dry_s = 0.0;
        }
        let dry = |water: f64, speeds: &[f64]| water < 1000.0 && speeds.iter().any(|x| *x > 0.5);
        if dry(self.core_water, &self.prim_speed) || dry(self.cond_volume, &self.sec_speed) {
            self.dry_running_s += dt;
        }
    }

    /// Le « joueur » du faux jeu : couple un alternateur tenu à la vitesse de synchro, et découple
    /// celui que le pilote a déchargé.
    fn simulated_player(&mut self, dt: f64) {
        let short_of_demand = self.city_waits && self.grid_mw() < self.demand_mw - 2.0;
        for i in 0..LOOPS {
            if self.rpm[i] < RECOUPLE_RPM || self.let_go[i].is_some_and(|at| self.time - at > RECOUPLE_S) {
                self.let_go[i] = None;
            }
            if !self.breaker_closed[i] && self.let_go[i].is_none() && (self.rpm[i] - SYNC_RPM).abs() <= 3.0 {
                self.sync_for[i] += dt;
                if self.sync_for[i] >= 5.0 {
                    self.close_breaker(i);
                }
            } else {
                self.sync_for[i] = 0.0;
            }
            self.coupled_for[i] = if self.breaker_closed[i] { self.coupled_for[i] + dt } else { 0.0 };
            let unloaded = self.torque[i] < PLAYER_DECOUPLE_TORQUE && short_of_demand;
            if self.breaker_closed[i] && self.coupled_for[i] > 60.0 && unloaded {
                self.low_load_for[i] += dt;
                if self.low_load_for[i] >= 20.0 {
                    self.open_breaker(i);
                    self.let_go[i] = Some(self.time);
                }
            } else {
                self.low_load_for[i] = 0.0;
            }
        }
    }

    /// Chauffage du pressuriseur en marche (PRESSURIZER_HEATERS_ON).
    pub fn heaters_on(&self) -> bool {
        self.heaters_switch && self.pz_pressure < PRESSURIZER_OPERATIVE - 1.0
    }

    /// Vide du condenseur en % (le jeu l'envoie en rapport 0-1).
    pub fn vacuum(&self) -> f64 {
        ((1.0 - self.cond_air / AIR_MAX) * 100.0).clamp(0.0, 100.0)
    }

    /// Toutes les variables, avec les noms et le format du vrai jeu.
    pub fn values(&self) -> BTreeMap<String, Value> {
        let mut v: BTreeMap<String, Value> = BTreeMap::new();
        let mut n = |name: &str, x: f64| {
            v.insert(name.to_string(), Value::Number(x));
        };
        let blip = self.readings.as_ref().is_some_and(|r| r.blip);
        n("CORE_TEMP", self.core_temp + if blip { BLIP } else { 0.0 });
        if let Some(banks) = &self.banks {
            n("RES_ABSORPTION_CAPACITY_MW", self.resistor_capacity_mw.unwrap_or_else(|| banks.capacity()));
            n("RES_EFFECTIVELY_DERIVED_ENERGY_MW", banks.shown_mw);
            n("RES_DIVERT_SURPLUS_FROM_MW", self.divert_from(self.grid_mw()));
        } else if let Some(c) = self.resistor_capacity_mw {
            n("RES_ABSORPTION_CAPACITY_MW", c);
        }
        let turbine = self.supplied_by_turbine();
        n("POWER_FROM_TURBINE_KW", if turbine { self.consumption_kw } else { 0.0 });
        n("POWER_FROM_EXTERNAL_KW", if turbine || !self.external_supply { 0.0 } else { self.consumption_kw });
        n("EMERGENCY_BATTERIES_POWER_OUTPUT_KW", if self.blackout() { BATTERIES_KW } else { 0.0 });
        n("EMERGENCY_GENERATOR_POWER_OUTPUT_KW", 0.0);
        n("CORE_TEMP_MAX", 550.0);
        n("CORE_TEMP_MIN", 55.0);
        n("AMBIENT_TEMPERATURE", 20.0);
        n("CORE_PRESSURE", self.pz_pressure);
        n("CORE_PRESSURE_MAX", 320.0);
        n("COOLANT_CORE_VESSEL_TEMPERATURE", self.core_temp);
        // Comme le jeu : la moyenne de toutes les barres, puis chaque banc.
        let banks = self.readings.as_ref().map_or_else(|| self.banks_pos(), |r| r.banks);
        let installed = banks.iter().flatten().count();
        // (Sans aucune barre, il donne 0 : comme si elles étaient sorties.)
        n("RODS_POS_ACTUAL", banks.iter().flatten().sum::<f64>() / installed.max(1) as f64);
        n("RODS_QUANTITY", 8.0 * installed as f64);
        for (i, pos) in banks.iter().enumerate() {
            if let Some(pos) = pos {
                n(&format!("ROD_BANK_POS_{i}_ACTUAL"), *pos);
            }
            let ordered = if i == 0 { self.rods_ordered } else { self.more_rods[i].map_or(100.0, |rods| rods.ordered) };
            n(&format!("ROD_BANK_POS_{i}_ORDERED"), ordered);
            let reacts = self.bays[i] == 1;
            n(&format!("CORE_FUEL_{}_FISSIONABLE", i + 1), if reacts { self.fuel[i] } else { 0.0 });
            n(&format!("CORE_FUEL_{}_TEMPERATURE", i + 1), if reacts { self.core_temp } else { 0.0 });
        }
        n("CHEM_BORON_PPM", self.boron_ppm);
        n("CHEM_BORON_DOSAGE_ORDERED", self.dosage_rate);
        n("CHEM_BORON_FILTER_ORDERED", self.filter_speed);
        n("CHEMICAL_DOSING_PUMP_DRY_STATUS", if self.acid_empty { 1.0 } else { 4.0 });
        let status = |runs: bool| if runs { 2.0 } else { 0.0 };
        n("CHEMICAL_FILTER_PUMP_STATUS", status(self.filter_on() && self.boron_pumps_on_s[1] >= self.boron_pump_lag()));
        n("CHEMICAL_DOSING_PUMP_STATUS", status(self.dosing_runs()));
        n("CORE_FACTOR", self.core_factor());
        n("CORE_XENON_CUMULATIVE", self.xenon_pct());
        n("CORE_IODINE_CUMULATIVE", self.gc.iodine_pct);
        if self.game_poison {
            n("CORE_IODINE_GENERATION", self.gc.iodine_generation(self.boron_ppm));
            n("CORE_XENON_GENERATION", self.gc.xenon_generation(self.boron_ppm));
        }
        n("GAME_DIFFICULTY", 1.0);
        n("CORE_OPERATION_MODE", if self.mode_shutdown { 0.0 } else { 1.0 });
        for (i, state) in self.bays.iter().enumerate() {
            // En route, le bloc n'est ni en haut ni en bas : le jeu donne l'emplacement vide.
            n(&format!("CORE_BAY_{}_STATE", i + 1), if self.bay_moves[i].is_some() { 0.0 } else { *state as f64 });
        }
        match self.core {
            CoreKind::Game => {
                // Comme le jeu : variation moyenne de la température, −5 tant que le combustible est sous 55 °C.
                n("CORE_STATE", if self.gc.factor > 0.0 { 1.0 } else { 0.0 });
                let below = if self.core_temp < 55.0 { 5.0 } else { 0.0 };
                n("CORE_STATE_CRITICALITY", (0.3 * self.rate_filtered - below).clamp(-5.0, 5.0));
            }
            CoreKind::Kinetic => {
                n("CORE_STATE", if self.power_th > 1.0 { 1.0 } else { 0.0 });
                n("CORE_STATE_CRITICALITY", self.reactivity() * 1000.0);
            }
        }
        n("PRESSURIZER_PRESSURE", self.pz_pressure);
        n("PRESSURIZER_PRESSURE_OPERATIVE", PRESSURIZER_OPERATIVE);
        n("PRESSURIZER_FILL_LEVEL", 60.0);
        n("PRESSURIZER_TEMPERATURE", 345.0 + (self.pz_pressure - PRESSURIZER_OPERATIVE) * 0.5);
        n("POWER_DEMAND_MW", self.demand_mw);
        n("POWER_MAX_THEORETICAL_PLANT_OUTPUT_MW", 1200.0);
        n("GAME_SIM_SPEED", self.speed);
        // Comme dans le jeu : environ 8 s réelles par minute de jeu.
        n("TIME_STAMP", (self.time / GAME_MINUTE_S).floor());
        n("CONDENSER_VACUUM", self.vacuum() / 100.0);
        n("CONDENSER_PRESSURE", psat_bar(self.cond_temp) + self.cond_air);
        n("CONDENSER_TEMPERATURE", self.cond_temp);
        n("CONDENSER_VOLUME", self.cond_volume);
        n("COOLANT_CORE_QUANTITY_IN_VESSEL", self.core_water);
        n("CORE_PRIMARY_CIRCUIT_COOLING_TANK_VOLUME", self.store_water);
        n("CORE_EXTERNAL_COOLANT_RESERVOIR_VOLUME", self.reservoir);
        n("CORE_POOL_COOLANT_TANK_VOLUME", self.pool_store);
        let pool_pump = match (self.pool_pump, self.pool_pump_runs()) {
            (None, _) => 2.0,
            (Some(false), true) => 1.0,
            (Some(true), true) => 3.0,
            (Some(false), false) => 4.0,
            (Some(true), false) => 5.0,
        };
        n("CORE_POOL_PUMP", pool_pump);
        n("CONDENSER_CIRCULATION_PUMP_ORDERED_SPEED", self.circ_ordered);
        n("CONDENSER_CIRCULATION_PUMP_SPEED", self.circ_speed);
        n("STEAM_EJECTOR_OPERATIONAL_MOTIVE_VALVE_ORDERED", self.ejector_operational);
        n("STEAM_EJECTOR_OPERATIONAL_MOTIVE_VALVE_ACTUAL", self.ejector_operational);
        n("STEAM_EJECTOR_STARTUP_MOTIVE_VALVE_ORDERED", self.ejector_startup);
        n("STEAM_EJECTOR_STARTUP_MOTIVE_VALVE_ACTUAL", self.ejector_startup);
        n("STEAM_EJECTOR_CONDENSER_RETURN_VALVE_ORDERED", self.return_valve);
        n("STEAM_EJECTOR_CONDENSER_RETURN_VALVE_ACTUAL", self.return_valve);
        // Le jeu l'affiche en % du débit optimal de l'éjecteur.
        n("STEAM_EJECTOR_MOTIVE", self.ejector_motive * 100.0);
        n("VACUUM_RETENTION_TANK_VOLUME", self.retention);
        n("VACUUM_RETENTION_TANK_PRESSURE", 1.0);
        n("CONDENSER_VACUUM_RELIEF_VALVE_OPENING", self.vacuum_breaker.position);
        n("CONDENSER_VACUUM_PUMP_POWER", if self.vacuum_startup { 100.0 } else { 30.0 });
        for i in 0..LOOPS {
            n(
                &format!("COOLANT_CORE_CIRCULATION_PUMP_{i}_STATUS"),
                Self::pump_status(self.prim_pump_on(i), self.prim_speed[i], self.prim_ordered[i]),
            );
            n(&format!("COOLANT_CORE_CIRCULATION_PUMP_{i}_DRY_STATUS"), 4.0);
            n(&format!("COOLANT_CORE_CIRCULATION_PUMP_{i}_OVERLOAD_STATUS"), 4.0);
            n(&format!("COOLANT_CORE_CIRCULATION_PUMP_{i}_ORDERED_SPEED"), self.prim_ordered[i]);
            n(&format!("COOLANT_CORE_CIRCULATION_PUMP_{i}_SPEED"), self.prim_speed[i]);
            n(
                &format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_STATUS"),
                Self::pump_status(self.sec_pump_on(i), self.sec_speed[i], self.sec_ordered[i]),
            );
            n(&format!("STEAM_GEN_{i}_STATUS"), 2.0);
            n(&format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_DRY_STATUS"), 4.0);
            n(&format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_OVERLOAD_STATUS"), 4.0);
            n(&format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_ORDERED_SPEED"), self.sec_ordered[i]);
            n(&format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_SPEED"), self.sec_speed[i]);
            n(&format!("COOLANT_SEC_CIRCULATION_PUMP_{i}_CAPACITY"), SEC_PUMP_CAPACITY * self.upgrades.sec_pumps[i]);
            n(&format!("COOLANT_CORE_CIRCULATION_PUMP_{i}_CAPACITY"), PRIMARY_PUMP_CAPACITY * self.upgrades.primary_pumps[i]);
            n(&format!("COOLANT_SEC_{i}_LIQUID_VOLUME"), self.sg_liquid[i]);
            n(&format!("COOLANT_SEC_{i}_VOLUME"), self.sg_liquid[i] + 2000.0);
            n(&format!("COOLANT_SEC_{i}_PRESSURE"), self.sg_pressure[i]);
            let water = self.game_cooling.map_or_else(|| saturation_temp(self.sg_pressure[i]), |water| water[i]);
            n(&format!("COOLANT_SEC_{i}_TEMPERATURE"), water);
            n(&format!("STEAM_GEN_{i}_EVAPORATED"), self.sg_steam[i]);
            n(&format!("STEAM_GEN_{i}_OUTLET"), self.sg_outlet[i]);
            n(&format!("STEAM_GEN_{i}_INLET"), self.sg_inlet[i]);
            n(&format!("STEAM_GEN_{i}_BOILING_POINT"), 100.0 * self.sg_pressure[i].max(1.0).powf(0.25));
            n(&format!("MSCV_{i}_OPENING_ACTUAL"), self.mscv[i]);
            n(&format!("STEAM_TURBINE_{i}_BYPASS_ACTUAL"), self.bypass[i]);
            n(&format!("STEAM_TURBINE_{i}_RPM"), self.rpm[i]);
            n(&format!("STEAM_TURBINE_{i}_TORQUE"), self.torque[i]);
            n(&format!("STEAM_TURBINE_{i}_PRESSURE"), self.turbine_bar[i]);
            n(&format!("GENERATOR_{i}_KW"), self.gen_kw[i]);
            n(&format!("GENERATOR_{i}_HERTZ"), self.rpm[i] / 60.0);
        }
        let mut b = |name: &str, x: bool| {
            v.insert(name.to_string(), Value::Bool(x));
        };
        b("PRESSURIZER_HEATERS_ON", self.heaters_on());
        for i in 0..FUEL_BAYS {
            b(&format!("CORE_BAY_{}_HATCH_OPEN", i + 1), self.hatch_open[i]);
        }
        for i in (0..FUEL_BAYS).filter(|&i| banks[i].is_none()) {
            v.insert(format!("ROD_BANK_POS_{i}_ACTUAL"), Value::Null);
        }
        let mut b = |name: &str, x: bool| {
            v.insert(name.to_string(), Value::Bool(x));
        };
        b("CORE_IMMINENT_FUSION", self.core_temp > 540.0);
        // Comme le jeu : vrai quand le combustible est froid (54,2 °C au dernier relevé du 27/12).
        b("CORE_TEMP_RESIDUAL", self.core_temp < 55.0);
        b("CORE_STEAM_PRESENT", self.core_temp > self.game_alarm_temp - 8.0);
        b("CORE_HIGH_STEAM_PRESENT", self.core_temp > self.game_alarm_temp + 15.0);
        b("CONDENSER_CIRCULATION_PUMP_SWITCH", self.circ_switch);
        b("CONDENSER_CIRCULATION_PUMP_OVERLOAD_STATUS", false);
        b("CONDENSER_VACUUM_PUMP_ACTIVE", self.vacuum_pump);
        b("CONDENSER_CIRCULATION_PUMP_ACTIVE", self.circ_switch);
        b("FREIGHT_PUMP_FEEDWATER_SWITCH", self.core_fill);
        b("FREIGHT_PUMP_INTERNAL_SWITCH", self.store_pump);
        b("FREIGHT_PUMP_EXTERNAL_SWITCH", self.reservoir_pump);
        b("FREIGHT_PUMP_CONDENSER_SWITCH", self.makeup);
        for (pump, runs) in ["FEEDWATER", "INTERNAL", "EXTERNAL", "CONDENSER"].into_iter().zip(self.fill_runs()) {
            b(&format!("FREIGHT_PUMP_{pump}_ACTIVE"), runs);
        }
        for i in 0..LOOPS {
            b(&format!("STEAM_TURBINE_{i}_INSTALLED"), true);
            b(&format!("GENERATOR_{i}_BREAKER"), !self.breaker_closed[i]);
            b(&format!("STEAM_GEN_{i}_VENT_SWITCH"), self.sg_vent[i]);
        }
        if let Some(banks) = &self.banks {
            b("RESISTOR_BANKS_MAIN_SWITCH", banks.main);
            for i in 0..BANKS {
                b(&format!("RESISTOR_BANK_0{}_SWITCH", i + 1), banks.switch[i]);
            }
        }
        let mode = if self.vacuum_startup { "STARTUP" } else { "OPERACIONAL" };
        v.insert("CONDENSER_VACUUM_PUMP_MODE".into(), Value::Text(mode.into()));
        let mut alarms = Vec::new();
        if self.core_temp > self.game_alarm_temp {
            alarms.push("CORE_TEMPERATURE_CRITICAL");
        }
        if self.transformers.overloaded() {
            alarms.push("SALLE DES TRANSFORMATEURS - TRANSFOS SURCHARGÉS");
        }
        v.insert("ALARMS_ACTIVE".into(), Value::Text(alarms.join(", ")));
        v.insert("RODS_STATUS".into(), Value::Text(String::new()));
        v.insert("RODS_DEFORMED".into(), Value::Text(String::new()));
        v.insert("GAME_VERSION".into(), Value::Text("FAUX JEU (simulateur du pilote)".into()));
        v.insert("RODS_POS_ORDERED".into(), Value::Null);
        v
    }

    /// Réponse JSON de WEBSERVER_BATCH_GET.
    pub fn batch_json(&self) -> String {
        let mut values = Map::new();
        for (name, value) in self.values() {
            let json = match value {
                Value::Number(x) => json!(x),
                Value::Bool(b) => json!(b),
                Value::Text(t) | Value::Json(t) => json!(t),
                Value::Null => Json::Null,
            };
            values.insert(name, json);
        }
        json!({ "values": values, "errors": {} }).to_string()
    }

    /// La pompe du filtre au bore tourne : interrupteur sur marche et au moins 1 % demandé.
    fn filter_on(&self) -> bool {
        self.filter_switch && self.filter_speed >= 1.0
    }

    /// Temps (s de jeu) avant qu'une pompe de bore ait du courant.
    fn boron_pump_lag(&self) -> f64 {
        self.boron_pump_lag_s * self.speed
    }

    /// La pompe de dosage tourne : une dose demandée, et du courant.
    fn dosing_runs(&self) -> bool {
        self.dosage_rate > 0.0 && self.dosing_power && self.boron_pumps_on_s[0] >= self.boron_pump_lag()
    }

    /// Pompes de charge qui tournent vraiment, dans l'ordre de [`Sim::fill_broken`].
    fn fill_runs(&self) -> [bool; 4] {
        let on = [self.core_fill, self.store_pump, self.reservoir_pump, self.makeup];
        std::array::from_fn(|i| on[i] && !self.fill_broken[i])
    }

    fn pool_pump_runs(&self) -> bool {
        self.pool_pump.is_some() && !self.pool_gate_open && !self.hatch_open.contains(&true)
    }

    /// Actionne l'interrupteur d'une pompe de charge.
    fn switch_fill(&mut self, i: usize, on: bool) {
        let switch = [&mut self.core_fill, &mut self.store_pump, &mut self.reservoir_pump, &mut self.makeup];
        self.fill_starts[i] += u32::from(on && !*switch[i]);
        *switch.into_iter().nth(i).unwrap() = on;
    }

    fn valves(&self) -> [(&'static str, SimValve); 30] {
        // Vannes d'entrée des éjecteurs et de retour : le faux jeu suppose que ce sont les mêmes que
        // les vannes STEAM_EJECTOR_* (le tableau montre leur position).
        let shown = |position: f64| SimValve { position, actuator: "OFF" };
        [
            ("Valvula_Pressurizer_Spray", self.spray),
            ("Valvula_Pressurizer_Vent", self.vent),
            ("Valvula_Pressurizer_Relief_Vent", self.relief),
            ("VALVULA_PURGA_C2_01", self.purge),
            ("VALVULA_DRAIN_EVA01", self.sg_drain[0]),
            ("VALVULA_DRAIN_EVA02", self.sg_drain[1]),
            ("VALVULA_DRAIN_EVA03", self.sg_drain[2]),
            ("VALVULA_ENTRE_BC_Y_EVA_01", self.sg_feed[0]),
            ("VALVULA_ENTRE_BC_Y_EVA_02", self.sg_feed[1]),
            ("VALVULA_ENTRE_BC_Y_EVA_03", self.sg_feed[2]),
            ("VALVULA_SALIDA_NUCLEO_01", self.core_outlet[0]),
            ("VALVULA_SALIDA_NUCLEO_02", self.core_outlet[1]),
            ("VALVULA_SALIDA_NUCLEO_03", self.core_outlet[2]),
            ("VALVULA_VACIO_CONDENSADOR", self.cond_suction),
            ("VALVULA_ENTRADA_BOMBA_VACIO", self.pump_suction),
            ("VALVULA_CON_VACIO_RELIEF", self.vacuum_breaker),
            ("VALVULA_ENTRADA_EJECTOR_EVA", shown(self.ejector_startup)),
            ("VALVULA_ENTRADA_EJECTOR_TUR", shown(self.ejector_operational)),
            ("VALVULA_RETORNO_CONDENSADOR", shown(self.return_valve)),
            ("Core_Valve_01", self.column_valves[0]),
            ("Core_Valve_02", self.column_valves[1]),
            ("VALVULA_VENT_TURBINA_01", self.turbine_vent[0]),
            ("VALVULA_VENT_TURBINA_02", self.turbine_vent[1]),
            ("VALVULA_VENT_TURBINA_03", self.turbine_vent[2]),
            ("Valvula_Core_Vent", self.core_vent),
            ("Valvula_Descargar_REF", self.core_drain),
            ("Valvula_Purgar_Coolant", self.store_drain),
            ("Valve_Q_TANQUE_AGUA_MAIN", self.store_feed),
            ("Valve_Q_TANQUE_AGUA", self.store_branches[0]),
            ("Valve_Q_TANQUE_AGUA_CORE_EXTERNO", self.store_branches[1]),
        ]
    }

    /// Réponse JSON de VALVE_PANEL_JSON (seulement les vannes, pompes et cuves que le pilote suit).
    pub fn valve_panel_json(&self) -> String {
        let mut valves = Map::new();
        for (name, valve) in self.valves() {
            let state = json!({ "IsOpened": valve.position >= 99.5, "IsClosed": valve.position <= 0.5, "Stuck": false });
            valves.insert(name.to_string(), json!({ "Actuator": valve.actuator, "Value": valve.position, "State": state }));
        }
        // Pompes de circulation, comme le jeu : clé = nom interne, « ID » = nom du tableau.
        let loops = (0..LOOPS).flat_map(|i| {
            [
                (format!("BC_{i}_REFRIGERANTE_CIRCULACION"), format!("PumpNuc_{}", i + 1), self.prim_pump_on(i)),
                (format!("BC_{i}_GENERADOR_CIRCULACION"), format!("PumpCon_{}", i + 1), self.sec_pump_on(i)),
            ]
        });
        let filter = ("BC_0_QUIMICA_CIRCULACION_QUIMICA".to_string(), "BOMBA_Q2_FILTRADO".to_string(), self.filter_on());
        let mut pumps = Map::new();
        let dosing = ("BC_0_QUIMICA_DOSIFICADORA".to_string(), "BOMBA_Q1_DOSIFICADORA".to_string(), self.dosing_runs());
        let circulation = ("BC_0_CONDENSADOR_CIRCULACION".to_string(), "PumpRef_1".to_string(), self.circ_switch);
        for (key, id, on) in loops.chain([filter, dosing, circulation]) {
            // Comme le jeu : « EnergySufficent » est faux dès que la pompe ne tourne pas.
            let state = json!({ "Active": on, "Dry": false, "Overload": false, "SetSpeedReached": true,
                "EnergySufficent": on, "MaintenanceRequired": false, "UnderConstruction": false,
                "Destroyed": false, "Flooded": false });
            // Le débit des autres pompes est dans les variables du jeu.
            let flow = if id == "PumpRef_1" { [self.circ_speed, CIRC_PUMP_CAPACITY * self.upgrades.circulation_pump] } else { [0.0; 2] };
            pumps.insert(key, json!({ "Type": "Bomba", "ID": id, "Sector": "", "Flow": flow, "State": state }));
        }
        // Cuves, avec les noms du jeu en français : le pilote y lit leur volume maximal.
        let mut vessels = Map::new();
        let vessel = |now: f64, max: f64| json!({ "Internal": { "PressureReliefValveOpen": false, "PurgeValveOpen": false },
            "Pressure": 1.0, "Temperature": 20.0, "Volume": [now, max] });
        for i in 0..LOOPS {
            vessels.insert(format!("SteamGenerators_{}", i + 1), vessel(self.sg_liquid[i], SG_CAPACITY));
        }
        vessels.insert("Condenseur".into(), vessel(self.cond_volume, CONDENSER_CAPACITY));
        vessels.insert("Réservoir de rétention du condenseur".into(), vessel(self.retention, RETENTION_CAPACITY));
        vessels.insert("PRÉSSURISEUR".into(), vessel(720.0, 1200.0));
        vessels.insert(" RÉSERVOIR DU CIRCUIT PRIMAIRE".into(), vessel(self.store_water, STORE_MAX));
        if !self.pool_hidden {
            vessels.insert("PISCINE".into(), vessel(self.pool, POOL_MAX));
        }
        vessels.insert("RÉSERVOIR DE LA PISCINE".into(), vessel(self.pool_store, POOL_STORE_WATER));
        let mut pipes = Map::new();
        for (n, factor) in (1..).zip(self.upgrades.primary_pipes) {
            for name in [format!("SUC_BC{n:02}_01_LOOP_{n:02}"), format!("PRO_BC{n:02}_06_LOOP_{n:02}")] {
                pipes.insert(name, json!([540.0, PRIMARY_PIPE * factor]));
            }
        }
        for name in ["FTR_CONDENSADOR_EXTRAE_01", "FTR_CONDENSADOR_INTERCAMBIO", "FTR_CONDENSADOR_PROPULSA_01"] {
            pipes.insert(name.into(), json!([0.0, CIRC_PIPE]));
        }
        json!({ "pipes": pipes, "pumps": pumps, "valves": valves, "vessels": vessels }).to_string()
    }

    /// Tableau lu par le thread « vannes » du pilote : VALVE_PANEL_JSON et RESISTOR_BANKS_JSON.
    pub fn panel(&self) -> crate::control::ValvePanel {
        let mut panel = crate::control::plant::parse_valve_panel(&self.valve_panel_json()).unwrap_or_default();
        panel.resistor_banks = crate::control::plant::parse_resistor_banks(&self.resistor_banks_json());
        panel.wear = crate::control::wear::WearReport::parse(self.old_report.as_ref().unwrap_or(&self.maintenance_report()));
        panel.inventory = crate::control::inventory::Inventory::parse(&self.inventory());
        panel.saves = self.saves.as_slice().into();
        panel
    }

    /// Réponse de INVENTORY_HTML : les fiches des équipements électriques, comme le jeu en français.
    pub fn inventory(&self) -> String {
        if !self.has_inventory {
            return "NOT FOUND".into();
        }
        let upkeep = "<b>tous les 5 jours d'utilisation</b>.<br>";
        let mut sheets = String::new();
        if let Some(banks) = &self.banks {
            let built: Vec<usize> = (0..BANKS).filter(|&i| banks.built[i]).collect();
            for (n, &i) in built.iter().enumerate() {
                let state = if banks.destroyed[i] { " | <b>État : Détruit</b>" } else { "" };
                sheets += &format!(
                    "BANC DE RÉSISTANCES | {}/{} | Classe: Classe C | Emplacement: {} | Capacité: {:.0} kW | Maintenance: {}{state}<br>\n",
                    n + 1, built.len(), i + 1, banks.capacity_mw[i] * 1000.0, upkeep.trim_end_matches("<br>")
                );
            }
        }
        for i in 0..LOOPS {
            sheets += &format!(
                "GÉNÉRATEUR | {0}/{LOOPS} | GÉNÉRATEUR {0} [C] | Puissance nominale : {ALTERNATOR_MW:.0} MW | Vitesse nominale : 3060 tr/min<br>\n",
                i + 1
            );
        }
        let count = self.transformers.mw.iter().flatten().count();
        for (n, (i, mw)) in self.transformers.mw.iter().enumerate().filter_map(|(i, mw)| Some((i, (*mw)?))).enumerate() {
            sheets += &format!(
                "TRANSFORMATEUR | {}/{count} | Transformateur de classe Classe C | Emplacement : {} | Puissance nominale : {:.0} kW | Maintenance : {upkeep}\n",
                n + 1, i + 1, mw * 1000.0
            );
        }
        format!("<p style=\"font-family:consolas\">{sheets}</p>")
    }

    /// Le jeu enregistre la partie. Le rapport de maintenance de la sauvegarde a été fait à `report_at`.
    pub fn save_game(&mut self, report_at: f64) {
        use crate::control::savegame::{SaveNote, SavedReport, SavedRods};
        let pumps = (0..LOOPS).flat_map(|i| [Part::PrimaryPump(i), Part::SgPump(i)]);
        let wears = pumps.map(|pump| self.wear_of(pump)).collect();
        self.saves.push(SaveNote {
            saved_at: (self.time / GAME_MINUTE_S).floor(),
            modified: std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(self.saves.len() as u64),
            event: None,
            rods: (!self.no_rods()).then(|| SavedRods {
                state: self.rods_state(),
                integrity: self.wear.get(&Part::Rods).map_or(100.0, |(integrity, _)| *integrity),
            }),
            report: Some(SavedReport { at: report_at, wears }),
            manual_divert: self.manual_divert.is_some(),
        });
    }

    /// Usure d'un composant dans le rapport d'entretien (%).
    pub fn wear_of(&self, part: Part) -> f64 {
        self.wear.get(&part).map_or_else(|| usual_wear(part), |(_, wear)| *wear)
    }

    /// État des barres (%) : à fond, 8 barres neuves absorbent 104 particules des 100 d'une cellule neuve.
    pub fn rods_state(&self) -> f64 {
        100.0 * 100.0 / (1.04 * self.gc.onset)
    }

    /// Réponse de MAINTENANCE_REPORT_HTML : les parties du rapport du jeu, comme dans la partie de l'auteur, aux
    /// titres de la version 2.2.26.230.
    pub fn maintenance_report(&self) -> String {
        let integrity = |part: Part| match part {
            Part::Transformer(i) => self.transformers.integrity[i],
            // Le jeu écrit 0 % quand il n'y a pas de barres.
            Part::Rods if self.no_rods() => 0.0,
            part => self.wear.get(&part).map_or(100.0, |(integrity, _)| *integrity),
        };
        // Les pompes donnent des centièmes, le reste des % entiers sur trois chiffres.
        let fine = |name: &str, part: Part| {
            let note = self.wear_notes.get(&part).map_or(String::new(), |note| format!("Événements : {note}"));
            format!("{name}Intégrité : {:.0}% | Usure : {}%  | {note}<br>", integrity(part), format!("{:.2}", self.wear_of(part)).replace('.', ","))
        };
        let whole = |name: &str, part: Part, built: bool| {
            if built {
                format!("{name} : Intégrité : {:03.0}% | Usure : {:03}%<br>", integrity(part), self.wear_of(part) as u32)
            } else {
                format!("{name} : Intégrité : ---% | Usure : ---%<br>")
            }
        };
        let vessel = |name: &str, part: Part| format!("{name}Intégrité: {:.0}%<br>", integrity(part));
        let loops = |part: fn(usize) -> Part| -> String { (0..LOOPS).map(|i| fine(&format!("Boucle {} : ", i + 1), part(i))).collect() };
        let turbines = |part: fn(usize) -> Part| -> String {
            (0..LOOPS)
                .map(|i| {
                    let note = self.wear_notes.get(&part(i)).map_or("", String::as_str);
                    format!("{}Événements : {note} <br><br>", whole(&format!("Boucle {}", i + 1), part(i), true))
                })
                .collect()
        };
        let built = |i: usize| self.banks.as_ref().is_some_and(|banks| banks.built[i]);
        let rods: String = self
            .banks_pos()
            .iter()
            .enumerate()
            .map(|(i, pos)| {
                let cell = pos.map_or(" | ---%".into(), |pos| format!(" | {:02}%", (self.rods_state() * pos / 100.0 + 1e-9).floor()));
                format!("Groupe {}{}<br>", i + 1, cell.repeat(8))
            })
            .collect();
        let mut sections = vec![
            ("CŒUR DU RÉACTEUR", format!("Intégrité: {:.0}%<br>Usure: {:03}% <br>", integrity(Part::Core), self.wear_of(Part::Core) as u32)),
            (
                "BARRES DE CONTRÔLE",
                format!("{}<br>Capacité d'absorption :<br>Barres | 01 | 02 | 03 | 04 | 05 | 06 | 07 | 08<br>{rods}", vessel("", Part::Rods)),
            ),
            ("CARTE DES BARRES DE CONTRÔLE", "Statut : ACTIVE<br>Endommagée : ---<br>".into()),
            (
                "POMPES DE CIRCULATION",
                format!(
                    "CIRCUIT PRIMAIRE<br>{}<br>CIRCUIT SECONDAIRE<br>{}<br>CIRCUIT DE REFROIDISSEMENT<br>{}",
                    loops(Part::PrimaryPump),
                    loops(Part::SgPump),
                    fine("", Part::CirculationPump)
                ),
            ),
            (
                "POMPES DE REMPLISSAGE",
                [
                    ("Circuit primaire | ", Part::FillPump(0)),
                    ("Circuit secondaire | ", Part::MakeupPump),
                    ("Piscine du cœur | ", Part::FillPump(1)),
                    ("Réservoir externe | ", Part::FillPump(2)),
                    ("Réservoir interne | ", Part::FillPump(3)),
                    ("Chimique | ", Part::FillPump(4)),
                ]
                .map(|(name, part)| fine(name, part))
                .concat(),
            ),
            ("PRESSURISEUR", vessel("", Part::Pressurizer)),
            ("GÉNÉRATEURS DE VAPEUR", (0..LOOPS).map(|i| vessel(&format!("Boucle {}: ", i + 1), Part::SteamGen(i))).collect()),
            ("CONDENSEUR", vessel("", Part::Condenser)),
            ("TURBINES", turbines(Part::Turbine)),
            ("GROUPES TURBOALTERNATEURS", turbines(Part::Alternator)),
            ("VANNES", format!("Vannes bloquées ou endommagées: {} sur 56 <br>Vannes touchées par la corrosion: 0<br>", self.bad_valves)),
            ("RÉCHAUFFEURS DU PRESSURISEUR", whole("Unité", Part::Heaters, true)),
            ("BANCS DE RÉSISTANCES", (0..BANKS).map(|i| whole(&format!("Banc {}", i + 1), Part::Bank(i), built(i))).collect()),
            (
                "TRANSFORMATEURS DE PUISSANCE",
                (0..TRANSFORMERS)
                    .map(|i| whole(&format!("Unité {}", i + 1), Part::Transformer(i), self.transformers.mw[i].is_some()))
                    .collect(),
            ),
            (
                "COLONNE D'IONS",
                format!("{}Capacité d'absorption : {:03.0}%<br>", vessel("", Part::IonColumn), 100.0 - self.wear_of(Part::IonColumn)),
            ),
            (
                "POMPES DE CIRCULATION CHIMIQUES",
                fine("POMPE DU FILTRE AU BORE - ", Part::FilterPump) + &fine("POMPE DE NETTOYAGE - ", Part::CleaningPump),
            ),
            ("INTÉGRITÉ DES RÉSERVOIRS", format!("RÉSERVOIR EXTERNE {:.0}%<br><br>", integrity(Part::Tanks)).repeat(10)),
            (
                "POMPES HYDRAULIQUES DES BARRES DE CONTRÔLE",
                (0..FUEL_BAYS).map(|i| whole(&format!("Banque {}", i + 1), Part::RodPump(i), true)).collect(),
            ),
            ("ÉTAT DES BARRES DE COMBUSTIBLE", "Baie | Intégrité : 100% | Fissile : 091%<br>".repeat(FUEL_BAYS)),
            ("GRUE D'EXPLOITATION", "État : LA GRUE EST DISPONIBLE<br>".into()),
            ("ÉJECTEUR À JET DE VAPEUR", fine("", Part::Ejectors)),
            ("CÂBLES ÉLECTRIQUES", format!("{}Réparation nécessaire : 0 câbles<br>", vessel("", Part::Cables))),
            ("POMPE D'INJECTION DE BORE", fine("", Part::DosingPump)),
            ("GÉNÉRATEURS DIESEL", "Unité 1 : intégrité : 100 %<br>Unité 2 : intégrité : ---%<br>".into()),
            ("POMPE À VIDE", fine("", Part::VacuumPump)),
        ];
        let first = self.report_shift % sections.len();
        sections.rotate_left(first);
        let body: String =
            sections.iter().map(|(title, text)| format!("<b><span style=\"color: yellow;\">{title}</span></b><br><br>{text}<br>")).collect();
        format!("<p style=\"font-family:consolas\">{body}</p>")
    }

    /// Réponse de RESISTOR_BANKS_JSON (bancs absents si le faux jeu n'en a pas).
    pub fn resistor_banks_json(&self) -> String {
        match &self.banks {
            Some(banks) => banks.json(),
            None => SimBanks { built: [false; BANKS], ..SimBanks::healthy() }.json(),
        }
    }

    /// Réponse de WEBSERVER_LIST_VARIABLES.
    pub fn list_variables(&self) -> String {
        let get: Vec<String> = self.values().into_keys().collect();
        format!("GET:WEBSERVER_BATCH_GET,{}\nPOST:{}", get.join(","), POSTABLE.join(","))
    }

    /// Ordre à un banc de barres ; ignoré s'il n'est pas activé, comme dans le jeu.
    fn order_rods(&mut self, i: usize, to: f64) {
        if !self.bank_active[i] {
        } else if i == 0 {
            self.rods_ordered = to;
        } else if let Some(rods) = &mut self.more_rods[i] {
            rods.ordered = to;
        }
    }

    /// Le joueur descend une cellule neuve dans un emplacement, avec ou sans barres (posées à cette
    /// insertion) ; elle réagit au bout d'une minute de jeu.
    pub fn player_adds_cell(&mut self, i: usize, fuel: f64, rods: Option<f64>) {
        self.fuel[i] = fuel;
        self.bays[i] = 1;
        self.fuel_wait[i] = GAME_MINUTE_S;
        self.more_rods[i] = rods.map(|pos| SimRods { pos, ordered: pos, blocked: false });
    }

    /// Applique une commande POST, comme le jeu. Accepte le point ou la virgule décimale.
    pub fn post(&mut self, variable: &str, value: &str) -> Result<(), String> {
        let number = || -> Result<f64, String> {
            value.trim().replace(',', ".").parse::<f64>().map_err(|_| format!("nombre attendu pour {variable}, reçu « {value} »"))
        };
        let boolean = || -> Result<bool, String> {
            match value.trim().to_ascii_lowercase().as_str() {
                "true" | "1" => Ok(true),
                "false" | "0" => Ok(false),
                _ => Err(format!("booléen attendu pour {variable}, reçu « {value} »")),
            }
        };
        let pct = || number().map(|x| x.clamp(0.0, 100.0));
        let indexed = |prefix: &str, suffix: &str| -> Option<usize> {
            variable.strip_prefix(prefix)?.strip_suffix(suffix)?.parse::<usize>().ok().filter(|i| *i < LOOPS)
        };

        if variable.starts_with("FUN_") {
            return Err(format!("{variable} : commande gag refusée par le faux jeu"));
        }
        match variable {
            "RODS_ALL_POS_ORDERED" => {
                let to = pct()?;
                (0..FUEL_BAYS).for_each(|i| self.order_rods(i, to));
            }
            v if v.starts_with("ROD_BANK_POS_") && v.ends_with("_ORDERED") => {
                let i = v["ROD_BANK_POS_".len()..v.len() - "_ORDERED".len()]
                    .parse::<usize>()
                    .ok()
                    .filter(|i| *i < FUEL_BAYS)
                    .ok_or_else(|| format!("banc de barres inconnu : {v}"))?;
                self.order_rods(i, pct()?);
            }
            "CHEM_BORON_DOSAGE_ORDERED_RATE" => self.dosage_rate = pct()?,
            "CHEM_BORON_FILTER_ORDERED_SPEED" => self.filter_speed = pct()?,
            "CONDENSER_CIRCULATION_PUMP_ORDERED_SPEED" => self.circ_ordered = pct()?,
            "CONDENSER_CIRCULATION_PUMP_SWITCH" => self.circ_switch = boolean()?,
            "CONDENSER_VACUUM_PUMP_START_STOP" => {
                self.vacuum_pump = match value.trim().to_ascii_uppercase().as_str() {
                    "START" | "TRUE" | "1" => true,
                    "STOP" | "FALSE" | "0" => false,
                    _ => return Err(format!("START ou STOP attendu pour {variable}, reçu « {value} »")),
                }
            }
            "CONDENSER_VACUUM_PUMP_MODE" => {
                self.vacuum_startup = match value.trim().to_ascii_uppercase().as_str() {
                    "STARTUP" => true,
                    "OPERATIONAL" => false,
                    _ => return Err(format!("STARTUP ou OPERATIONAL attendu pour {variable}, reçu « {value} »")),
                }
            }
            "FREIGHT_PUMP_CONDENSER_SWITCH" => self.switch_fill(3, boolean()?),
            "FREIGHT_PUMP_FEEDWATER_SWITCH" => self.switch_fill(0, boolean()?),
            "FREIGHT_PUMP_INTERNAL_SWITCH" => self.switch_fill(1, boolean()?),
            "FREIGHT_PUMP_EXTERNAL_SWITCH" => self.switch_fill(2, boolean()?),
            "CORE_POOL_PUMP" => {
                let asked = match value.trim() {
                    "LOAD" => Some(true),
                    "OFF" => None,
                    "REMOVE" => Some(false),
                    _ => return Err(format!("LOAD, OFF ou REMOVE attendu pour {variable}, reçu « {value} »")),
                };
                self.pool_starts += u32::from(asked.is_some() && self.pool_pump != asked);
                self.pool_pump = asked;
            }
            "STEAM_EJECTOR_OPERATIONAL_MOTIVE_VALVE" => self.ejector_operational = pct()?,
            "STEAM_EJECTOR_STARTUP_MOTIVE_VALVE" => self.ejector_startup = pct()?,
            "STEAM_EJECTOR_CONDENSER_RETURN_VALVE" => self.return_valve = pct()?,
            "CORE_SCRAM_BUTTON" => self.scram = boolean()?,
            "CORE_OPERATION_MODE" => match value.trim() {
                "SHUTDOWN" => self.mode_shutdown = true,
                "NOMINAL" | "MAXIMUM" => self.mode_shutdown = false,
                _ => return Err(format!("SHUTDOWN, NOMINAL ou MAXIMUM attendu pour {variable}, reçu « {value} »")),
            },
            v if v.starts_with("CORE_BAY_") && v.ends_with("_FUEL_LOADING") => {
                let i = v["CORE_BAY_".len()..v.len() - "_FUEL_LOADING".len()]
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=FUEL_BAYS).contains(n))
                    .ok_or_else(|| format!("emplacement inconnu : {v}"))?
                    - 1;
                // Comme le jeu : rien ne bouge dans le mauvais mode, ni un bloc déjà en route.
                let target = match (value.trim(), self.mode_shutdown, self.bays[i]) {
                    ("UNLOAD", true, 1) => Some(2),
                    ("LOAD", false, 2) => Some(1),
                    _ => None,
                };
                if let (Some(target), None) = (target, self.bay_moves[i]) {
                    self.bay_moves[i] = Some((target, BAY_MOVE_S));
                }
            }
            "RESISTOR_BANKS_MAIN_SWITCH" => {
                let on = boolean()?;
                if let Some(banks) = &mut self.banks {
                    banks.main = on;
                }
            }
            v if v.starts_with("RESISTOR_BANK_0") && v.ends_with("_SWITCH") => {
                let on = boolean()?;
                let i = v["RESISTOR_BANK_0".len()..v.len() - "_SWITCH".len()]
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=BANKS).contains(n))
                    .ok_or_else(|| format!("banc inconnu : {v}"))?;
                if let Some(banks) = &mut self.banks {
                    banks.set_switch(i - 1, on);
                }
            }
            "STEAM_TURBINE_TRIP" => {
                if boolean()? {
                    self.trip();
                }
            }
            "VALVE_OPEN" | "VALVE_CLOSE" | "VALVE_OFF" => {
                let actuator = match variable {
                    "VALVE_OPEN" => "OPEN",
                    "VALVE_CLOSE" => "CLOSE",
                    _ => "OFF",
                };
                let valve = match value.trim() {
                    "Valvula_Pressurizer_Spray" => &mut self.spray,
                    "Valvula_Pressurizer_Vent" => &mut self.vent,
                    "Valvula_Pressurizer_Relief_Vent" => &mut self.relief,
                    "VALVULA_PURGA_C2_01" => &mut self.purge,
                    "VALVULA_DRAIN_EVA01" => &mut self.sg_drain[0],
                    "VALVULA_DRAIN_EVA02" => &mut self.sg_drain[1],
                    "VALVULA_DRAIN_EVA03" => &mut self.sg_drain[2],
                    "VALVULA_VENT_TURBINA_01" => &mut self.turbine_vent[0],
                    "VALVULA_VENT_TURBINA_02" => &mut self.turbine_vent[1],
                    "VALVULA_VENT_TURBINA_03" => &mut self.turbine_vent[2],
                    "Valvula_Core_Vent" => &mut self.core_vent,
                    "Valvula_Descargar_REF" => &mut self.core_drain,
                    "Valvula_Purgar_Coolant" => &mut self.store_drain,
                    "Valve_Q_TANQUE_AGUA_MAIN" => &mut self.store_feed,
                    "Valve_Q_TANQUE_AGUA" => &mut self.store_branches[0],
                    "Valve_Q_TANQUE_AGUA_CORE_EXTERNO" => &mut self.store_branches[1],
                    "VALVULA_ENTRE_BC_Y_EVA_01" => &mut self.sg_feed[0],
                    "VALVULA_ENTRE_BC_Y_EVA_02" => &mut self.sg_feed[1],
                    "VALVULA_ENTRE_BC_Y_EVA_03" => &mut self.sg_feed[2],
                    "VALVULA_SALIDA_NUCLEO_01" => &mut self.core_outlet[0],
                    "VALVULA_SALIDA_NUCLEO_02" => &mut self.core_outlet[1],
                    "VALVULA_SALIDA_NUCLEO_03" => &mut self.core_outlet[2],
                    "VALVULA_VACIO_CONDENSADOR" => &mut self.cond_suction,
                    "VALVULA_ENTRADA_BOMBA_VACIO" => &mut self.pump_suction,
                    "VALVULA_CON_VACIO_RELIEF" => &mut self.vacuum_breaker,
                    other => return Err(format!("vanne inconnue du faux jeu : {other}")),
                };
                valve.actuator = actuator;
            }
            _ => {
                if let Some(i) = indexed("COOLANT_CORE_CIRCULATION_PUMP_", "_ORDERED_SPEED") {
                    // Pas imité : le jeu arrondit au % (journal du 31/12 : 1,64 → 2, 5,3 → 5). Avec ces pas de 1 %, les barres
                    // bougent 3 fois par minute dans le faux jeu, pompes déjà ralenties, au lieu de 2,3 au plus.
                    self.prim_ordered[i] = pct()?;
                } else if let Some(i) = indexed("COOLANT_SEC_CIRCULATION_PUMP_", "_ORDERED_SPEED") {
                    // Le jeu ne garde que la partie entière (1,53 → 1 ; 0,75 → 0).
                    self.sec_ordered[i] = pct()?.trunc();
                } else if let Some(i) = indexed("STEAM_GEN_", "_VENT_SWITCH") {
                    self.sg_vent[i] = boolean()?;
                } else if let Some(i) = indexed("MSCV_", "_OPENING_ORDERED") {
                    // Le jeu arrondit au % entier (Math.Round : 2,5 → 2, 3,5 → 4).
                    self.mscv_ordered[i] = pct()?.round_ties_even();
                } else if let Some(i) = indexed("STEAM_TURBINE_", "_BYPASS_ORDERED") {
                    self.bypass_ordered[i] = pct()?;
                } else if POSTABLE.contains(&variable) {
                    // Commande connue du jeu mais pas modélisée ici : acceptée sans effet.
                } else {
                    return Err(format!("variable inconnue : {variable}"));
                }
            }
        }
        Ok(())
    }
}

/// Température d'ébullition de l'eau d'un GV à cette pression (°C).
fn saturation_temp(bar: f64) -> f64 {
    100.0 * bar.max(1.0).powf(0.25)
}

/// Pression de vapeur saturante de l'eau (bar), formule de Tetens.
pub fn psat_bar(t: f64) -> f64 {
    0.61078 * (17.27 * t / (t + 237.3)).exp() / 100.0
}

/// Commandes acceptées par le vrai jeu (V 2.2.26.227), hors commandes gags.
pub const POSTABLE: &[&str] = &[
    "CONDENSER_VACUUM_PUMP_START_STOP",
    "CONDENSER_VACUUM_PUMP_MODE",
    "STEAM_EJECTOR_STARTUP_MOTIVE_VALVE",
    "STEAM_EJECTOR_OPERATIONAL_MOTIVE_VALVE",
    "STEAM_EJECTOR_CONDENSER_RETURN_VALVE",
    "VALVE_CLOSE",
    "VALVE_OFF",
    "VALVE_OPEN",
    "RESISTOR_BANK_01_SWITCH",
    "RESISTOR_BANK_02_SWITCH",
    "RESISTOR_BANK_03_SWITCH",
    "RESISTOR_BANK_04_SWITCH",
    "RESISTOR_BANKS_MAIN_SWITCH",
    "EMERGENCY_GENERATOR_1_MODE",
    "EMERGENCY_GENERATOR_1_START_STOP",
    "EMERGENCY_GENERATOR_2_MODE",
    "EMERGENCY_GENERATOR_2_START_STOP",
    "EMERGENCY_BATTERIES_MODE",
    "CHEM_BORON_DOSAGE_ORDERED_RATE",
    "CHEM_BORON_FILTER_ORDERED_SPEED",
    "MSCV_0_OPENING_ORDERED",
    "MSCV_1_OPENING_ORDERED",
    "MSCV_2_OPENING_ORDERED",
    "STEAM_TURBINE_0_BYPASS_ORDERED",
    "STEAM_TURBINE_1_BYPASS_ORDERED",
    "STEAM_TURBINE_2_BYPASS_ORDERED",
    "RODS_ALL_POS_ORDERED",
    "CORE_SCRAM_BUTTON",
    "CORE_EMERGENCY_STOP",
    "CORE_END_EMERGENCY_STOP",
    "STEAM_TURBINE_TRIP",
    "RESET_AO",
    "COOLANT_SEC_CIRCULATION_PUMP_0_ORDERED_SPEED",
    "COOLANT_SEC_CIRCULATION_PUMP_1_ORDERED_SPEED",
    "COOLANT_SEC_CIRCULATION_PUMP_2_ORDERED_SPEED",
    "CONDENSER_CIRCULATION_PUMP_ORDERED_SPEED",
    "FREIGHT_PUMP_CONDENSER_SWITCH",
    "FREIGHT_PUMP_INTERNAL_SWITCH",
    "FREIGHT_PUMP_EXTERNAL_SWITCH",
    "CONDENSER_CIRCULATION_PUMP_SWITCH",
    "FREIGHT_PUMP_FEEDWATER_SWITCH",
    "STEAM_GEN_0_VENT_SWITCH",
    "STEAM_GEN_1_VENT_SWITCH",
    "STEAM_GEN_2_VENT_SWITCH",
    "CORE_POOL_PUMP",
    "CORE_OPERATION_MODE",
    "COOLANT_CORE_CIRCULATION_PUMP_0_ORDERED_SPEED",
    "COOLANT_CORE_CIRCULATION_PUMP_1_ORDERED_SPEED",
    "COOLANT_CORE_CIRCULATION_PUMP_2_ORDERED_SPEED",
    "ROD_BANK_POS_0_ORDERED",
    "ROD_BANK_POS_1_ORDERED",
    "ROD_BANK_POS_2_ORDERED",
    "ROD_BANK_POS_3_ORDERED",
    "ROD_BANK_POS_4_ORDERED",
    "ROD_BANK_POS_5_ORDERED",
    "ROD_BANK_POS_6_ORDERED",
    "ROD_BANK_POS_7_ORDERED",
    "ROD_BANK_POS_8_ORDERED",
];

#[cfg(test)]
mod tests;
#[cfg(test)]
mod maintenance_tests;
#[cfg(test)]
mod condition_tests;
#[cfg(test)]
mod cells_tests;
#[cfg(test)]
mod quench_tests;

#[cfg(test)]
mod boron_tests;
#[cfg(test)]
mod core_target_tests;
#[cfg(test)]
mod pump_speed_tests;
#[cfg(test)]
mod city_tests;
#[cfg(test)]
mod circulation_tests;
