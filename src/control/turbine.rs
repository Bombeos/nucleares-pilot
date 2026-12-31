//! Turbines et production, conduites comme dans une vraie centrale (REP), adaptées au jeu.
//!
//! Chaque turbine suit sa propre procédure ([`TurbineStep`]) :
//! 1. **Arrêtée** : admission (MSCV_x_OPENING_ORDERED) fermée. Dans le jeu, les vannes d'admission
//!    sont ouvertes à 100 % à l'arrêt à froid : le pilote les ferme avant que la vapeur arrive, pour
//!    qu'aucune turbine ne parte toute seule pendant la chauffe. La vapeur des GV passe alors par le
//!    contournement (STEAM_TURBINE_x_BYPASS_ORDERED) vers le condenseur.
//! 2. **Montée en vitesse** : seulement en puissance (cœur à sa température), condenseur prêt (vide
//!    établi, circulation en marche) et GV sous pression. Un PID sur la vitesse ouvre l'admission
//!    (20 % au plus) pour suivre une rampe (10 tr/min par seconde, jamais à plus de
//!    [`ROLL_LEAD_RPM`] devant la turbine) jusqu'à 3 060 tr/min, qui ralentit en douceur sur la fin pour
//!    ne pas dépasser. Ce PID est encadré par le **couple** de la turbine (voir plus bas) : jamais sous
//!    le couple qui la fait tourner, jamais au-dessus du couple max de montée (15 % par défaut),
//!    car l'alternateur découplé produit déjà du courant qui ne va que dans les bancs de résistances.
//!    Ce courant est **bridé par la capacité réelle des bancs** (RES_ABSORPTION_CAPACITY_MW) : le pilote
//!    vise au plus 80 % de cette capacité (réglage), partagés entre les turbines découplées, sur la
//!    puissance mesurée de l'alternateur. Bancs annoncés à 0 MW : la turbine ne se lance pas (le jeu
//!    userait l'alternateur), le pilote demande de les brancher ; bancs trop petits pour deux turbines
//!    à la fois : elles se lancent l'une après l'autre.
//! 3. **Synchro** : la turbine est tenue à 3 060 tr/min. Le disjoncteur (GENERATOR_x_BREAKER) est en
//!    lecture seule dans l'API : c'est au joueur d'amener le synchroscope en haut et de fermer le
//!    disjoncteur. Le pilote le lui demande.
//! 4. **En charge** : dès le couplage, la turbine prend une charge minimale (l'alternateur ne doit pas
//!    tirer sur le réseau), puis suit sa part de la demande (POWER_DEMAND_MW + marge, plus la
//!    consommation de la centrale, que le jeu prend sur la production avant la ville) par un PID
//!    MW → admission, consigne en rampe. Pas d'ouverture supplémentaire si la pression de son GV est trop basse.
//!    Les vannes d'admission du jeu ne vont qu'au % près (≈ 6,4 MW par cran à 73 bar) : près de la
//!    consigne, le pilote choisit lui-même le **cran** ([`NOTCH_RANGE`]), le plus proche de la visée
//!    parmi ceux qui gardent la production au-dessus de la demande plus la consommation de la
//!    centrale ; il n'en change qu'une fois la production stabilisée, et ne reprend pas un cran qui
//!    est passé sous la demande. Le contournement laisse d'avance à une turbine couplée la place de
//!    son admission ([`BYPASS_HEADROOM`]).
//! 5. **Baisse de charge** : à la mise à l'arrêt du cœur (ou en baisse), ou si le condenseur perd son
//!    vide, la charge descend en rampe jusqu'au minimum, puis le pilote demande au joueur d'ouvrir le
//!    disjoncteur ; l'admission se ferme ensuite et la turbine ralentit. Exception, pendant une mise à
//!    l'arrêt : la **dernière** turbine découplée garde sa vitesse et alimente la centrale jusqu'à ce que
//!    son GV n'ait plus assez de pression ([`HOUSE_MIN_BAR`]). Le jeu prend le courant des pompes sur les
//!    turbines, couplées ou non ; le 27/12, l'admission refermée au découplage a coupé les pompes
//!    primaires quelques secondes, cœur encore allumé (alimentation externe pas branchée). Dès que
//!    l'alimentation externe donne du courant, elle est branchée : la turbine n'a plus à tourner et sa
//!    vapeur est rendue au contournement (28/12 : il s'était refermé de 90 à 0 % pour elle, pour rien).
//!
//! - **Perte de charge** (disjoncteur ouvert en charge) : admission refermée d'un coup, contournement
//!   ouvert d'autant pour garder la vapeur, turbine retenue à la vitesse de synchro pour un nouveau couplage.
//! - **Survitesse** d'une turbine découplée : admission fermée ; au-delà du seuil de déclenchement,
//!   STEAM_TURBINE_TRIP (seule utilisation de cette commande), puis le pilote attend que le joueur réarme.
//! - **Contournement** : un PID par GV tient la pression sous la consigne (65 bar) dans toutes les
//!   phases, seulement si le condenseur peut recevoir la vapeur (vide suffisant, circulation) ; sinon
//!   il reste fermé et les évents des GV prennent le relais en surpression. Tant que la turbine de son
//!   GV tourne, il ne prend que la vapeur qu'elle laisse : [`TURNING_BYPASS_MAX`] au plus, moins si
//!   elle en manque (voir plus bas). Exception : **le vide se
//!   fait avec la vapeur du contournement**. Dans le jeu, la SMSI (éjecteur de démarrage) prend sa
//!   vapeur sur la ligne du contournement ; tant que la SMSI est ouverte, le contournement reste
//!   ouvert au moins au prorata de la SMSI ([`super::condenser::smsi_bypass_floor`]) et tient la
//!   pression, vide établi ou non, comme l'autopilote du jeu (GV à 35-40 bar au contournement pendant
//!   le remplissage de la rétention). Sans cela, turbines et condenseur s'attendaient : partie du
//!   17/12 à 22h44, GV à 80 bar, SMSI à 100 %, vapeur motrice 0, vide jamais fait. Cœur à refroidir
//!   après un arrêt ([`super::reactor::RodsLoop::cooling`]) : il s'ouvre à fond et le reste, vide ou
//!   non, tant que la circulation du condenseur tourne.
//! - Si le cœur repasse un moment sous sa température de puissance, une turbine lancée ou couplée
//!   continue (charge tenue) : seule une vraie baisse ou un arrêt la fait décharger.
//! - Une turbine décochée « en service » est laissée au joueur : le pilote n'y touche plus.
//! - **Turbine améliorée** : les PID de vitesse et de puissance sont divisés par le facteur mesuré
//!   de la turbine (MW par % d'admission, voir [`super::components`]) ; sinon une turbine deux fois
//!   plus efficace fait battre les vannes d'admission.
//!
//! **Ce que fait le jeu** (code lu le 17/12/2026, après l'essai où la turbine 1 s'est arrêtée, puis
//! relu le 18/12 avec les journaux : TurbinaElectrica.CalcularVelocidad, GetPotencia_kWm,
//! TransformacionInternaDeEnergia.ProcesoAutomatico, autopilote CAutocontrolReguladores.Carga) :
//! - le couple (STEAM_TURBINE_x_TORQUE, %) suit la vapeur admise, avec ≈ 10 s de retard (il fait 10 %
//!   du chemin à chaque cycle). Sous le **couple minimal de l'alternateur, ≈ 2 %** (TorqueMinimo, réglé
//!   dans la scène du jeu : 10 dans le code, mais les journaux du 17/12 montrent une turbine qui
//!   accélère encore à 2,1 % et chute de 60 tr/min par seconde à 1,9 % ; l'autopilote du jeu tient
//!   ses turbines couplées à 2,3 % au moins), une turbine ralentit vite (≈ 60 tr/min par seconde),
//!   couplée ou non ; au-dessus, elle accélère (≈ 0,6 tr/min par seconde et par % de couple) jusqu'à
//!   sa vitesse max, 3 060 tr/min plus le réglage de vitesse du synchroscope. L'ancienne règle « jamais
//!   sous 10-12 % » du pilote venait du code sans la scène : elle faisait produire 44-52 MW à une
//!   turbine à la synchro, découplée comme couplée (18/12 : 44 MW pour 20 MW demandés). Le pilote tient
//!   maintenant [`TORQUE_FLOOR`] (4 %, deux fois le minimum du jeu) à une turbine qui tourne, en montée
//!   comme en charge : son admission ne se referme plus en dessous, et se rouvre sous [`REOPEN_TORQUE`] ;
//! - GENERATOR_x_KW vaut 400 MW × couple × vitesse / 3 060, **disjoncteur ouvert ou fermé**, mais au plus
//!   le travail de la vapeur qui traverse la turbine : admission fermée, 0 MW tout de suite, même si
//!   le couple met quelques secondes à retomber. Seul GENERATOR_x_BREAKER dit si l'alternateur est
//!   couplé (voir [`super::plant`]). Le pilote prenait une turbine en montée pour couplée dès ses
//!   premiers kW, visait alors la demande (20 MW) et refermait l'admission : c'est la panne du 17/12 ;
//! - les vannes d'admission ne prennent que des % entiers (l'API arrondit MSCV_x_OPENING_ORDERED) : à
//!   la synchro, un cran d'admission vaut ≈ 10 MW ;
//! - la sortie de vapeur d'un GV est plafonnée et le **contournement se sert avant la turbine** : grand
//!   ouvert, il lui prend toute la vapeur (turbine à 0 tr/min avec 20 % d'admission, le 17/12). Une
//!   turbine qui tourne passe donc d'abord, toujours : contournement à [`TURNING_BYPASS_MAX`] au plus,
//!   et si son couple passe sous le plancher alors que le contournement est ouvert, le pilote baisse
//!   le plafond du contournement jusqu'à ce qu'elle reprenne. Ouvrir davantage le contournement ne
//!   ferait pas baisser le GV : sa sortie est déjà au plafond, et c'est la température du cœur qui
//!   fixe sa pression (cœur à 350 °C : GV vers 75 bar, partie du 17/12 à 23h53). L'ancienne règle
//!   « GV prioritaire à +10 bar » rouvrait le contournement en grand à 75 bar : il a pris toute la
//!   vapeur de la turbine 1 à 1 250 tr/min, qui est retombée à 0 avant de repartir. Le GV trop haut
//!   n'est plus qu'une alerte (c'est au cœur de baisser ; l'évent du GV reste la soupape) ;
//! - le courant d'un alternateur **découplé** va d'abord à la consommation de la centrale, puis aux
//!   bancs de résistances (code du jeu : énergie « sans sortie ») ; ce qu'ils n'absorbent pas, au-delà
//!   de 1 MW par turbine, use l'alternateur. Pendant la montée en vitesse, le couple est donc plafonné
//!   ([`TurbineSettings::roll_torque_max`]), et la puissance mesurée tenue sous une part de leur
//!   capacité (RES_ABSORPTION_CAPACITY_MW, 80 % par défaut comme l'autopilote du jeu,
//!   [`TurbineSettings::resistor_share_pct`]) : l'admission n'ouvre plus si un cran de plus la ferait
//!   dépasser, se referme au-delà. Le jeu ne lance ses turbines que si les bancs ont de la capacité :
//!   le pilote aussi ;
//! - couplée, la production au-dessus de la demande part aussi aux bancs (« détournement du
//!   surplus ») : une turbine couplée descend jusqu'à [`TORQUE_FLOOR`] de couple (≈ 16 MW pour un
//!   alternateur de 400 MW) ; si la demande est plus basse, elle reste à cette charge minimale et
//!   l'excédent part aux bancs de résistances.

use std::collections::VecDeque;

use crate::lang::{Joined, Text, text};
use super::city::follows_demand;
use super::grid::{TRANSFORMER_DAMAGE_PCT, is_transformer_overload_alarm};
use super::phase::{Phase, PhaseInfo};
use super::plant::{LOOPS, Plant};
use super::reactor::CoreProgram;
use super::savegame::{EventWindow, SaveLink, SaveNote, day_and_time};
use super::settings::{Settings, TotalDemandMode, TurbineSettings};
use super::{Ctx, DriftWatch, Level, LoopState, Subsystem, SubsystemReport, show, show_rpm};
use crate::pid::{Pid, PidGains, PidSnapshot, SafeClamp, ramp};

/// Bouton de déclenchement des turbines : utilisé seulement en survitesse.
pub const TRIP_VAR: &str = "STEAM_TURBINE_TRIP";

pub fn mscv_var(i: usize) -> String {
    format!("MSCV_{i}_OPENING_ORDERED")
}
pub fn bypass_var(i: usize) -> String {
    format!("STEAM_TURBINE_{i}_BYPASS_ORDERED")
}

/// En dessous de cette vitesse (tr/min), une turbine est considérée arrêtée.
const TURNING_RPM: f64 = 50.0;
/// Fin de la montée en vitesse : la consigne approche la vitesse de synchro en douceur, avec cette
/// constante de temps (s), au lieu de s'arrêter net (sinon la turbine dépasse : 3 080 tr/min fatiguent
/// la turbine d'après le blog du jeu). Vitesse d'approche minimale (tr/min par s) pour finir.
const APPROACH_TAU_S: f64 = 20.0;
const APPROACH_MIN_RATE: f64 = 0.2;
/// Condenseur dégradé (vide sous l'alerte, ou circulation arrêtée) depuis ce temps (s) : on décharge.
const CONDENSER_LOST_S: f64 = 20.0;
/// Baisse de charge quand le condenseur est perdu : rampe multipliée par ce facteur.
const FAST_UNLOAD: f64 = 5.0;
/// Une turbine est « déchargée » à moins de cette marge au-dessus de sa charge minimale (MW, pour un
/// alternateur de 400 MW, au prorata sinon), ou dès que sa consigne est à la charge minimale avec moins
/// de [`UNLOADED_TORQUE`] % de couple : la fin de la baisse se fait à petits pas (admission par
/// [`STEP_LOAD`]), elle peut rester un moment juste au-dessus de la marge.
pub const UNLOADED_MARGIN: f64 = 2.0;
pub const UNLOADED_TORQUE: f64 = TORQUE_FLOOR + 1.0;
/// Admission (%) sous laquelle l'arrêt automatique du jeu découple une turbine.
const UNLOADED_OPENING: f64 = 5.0;
/// Découplage avec plus que cette charge au-dessus du minimum (% de couple, soit 20 MW pour un
/// alternateur de 400 MW) : c'est une perte de charge.
const LOAD_REJECTION_TORQUE: f64 = 5.0;
/// Pas minimal des commandes (%) : admission en charge, admission pendant la mise en vitesse, contournement.
const STEP_LOAD: f64 = 0.2;
const STEP_SPEED: f64 = 0.05;
const STEP_BYPASS: f64 = 0.5;
/// Vitesse du contournement (%/s) en régulation (il s'ouvre d'un coup sur une perte de charge).
const BYPASS_RATE: f64 = 5.0;
/// Mise à l'arrêt : la dernière turbine découplée alimente la centrale tant que son GV est au-dessus de
/// cette pression (bar). Dans le jeu, une turbine n'a plus de couple sous 30 bar.
const HOUSE_MIN_BAR: f64 = 33.0;
/// Alerte si le contournement reste ouvert à plus de ce pourcentage, turbines en charge, depuis ce temps (s).
const DUMPING_PCT: f64 = 20.0;
const DUMPING_S: f64 = 120.0;
/// Durée d'affichage d'un événement (perte de charge, réarmement…), en s de jeu.
const NOTE_S: f64 = 120.0;
/// Couple minimal du jeu (%) : en dessous, une turbine ralentit d'un coup (TorqueMinimo de la scène du
/// jeu : la turbine accélère encore à 2,1 % et chute de 60 tr/min par seconde à 1,9 %, journaux du
/// 17/12 ; l'autopilote du jeu tient ses turbines couplées à 2,3 % au moins).
pub const GAME_TORQUE_MIN: f64 = 2.0;
/// Couple plancher (%) d'une turbine qui tourne (montée, synchro, charge) : l'admission ne se referme
/// plus en dessous. Deux fois le seuil du jeu, pour le retard du couple sur la vanne (≈ 10 s) et les
/// crans d'admission (1 % de vanne ≈ 2,5 % de couple). À la synchro : ≈ 16 MW pour 400 MW.
pub const TORQUE_FLOOR: f64 = 4.0;
/// Sous ce couple (%), l'admission se rouvre (au moins à la vitesse des vannes) : à 2 %, la turbine
/// chuterait de 60 tr/min par seconde.
pub const REOPEN_TORQUE: f64 = 3.0;
/// Au-dessus du plancher, sur cette bande (%), l'admission se referme lentement ([`SLOW_CLOSE_RATE`],
/// %/s) : le couple suit la vanne avec quelques secondes de retard.
const SLOW_CLOSE_BAND: f64 = 6.0;
const SLOW_CLOSE_RATE: f64 = 0.25;
/// Couple maximal (%) près de la synchro (le réglage de montée s'applique aussi, s'il est plus bas) :
/// au couplage, l'alternateur prend d'un coup ≈ 4 MW par % de couple.
const SYNC_TORQUE_MAX: f64 = 10.0;
/// Au-dessus du couple max de plus de ça (%), l'admission se referme (à la vitesse de la vanne en
/// montée) : le couple suit aussi la pression du GV, pas seulement la vanne.
const CEILING_BAND: f64 = 3.0;
/// Montée en vitesse : la consigne de vitesse ne court jamais plus loin que ça (tr/min) devant la
/// turbine. Avec le couple plafonné, elle accélère moins vite que la rampe : sans cette limite, la
/// consigne finirait la rampe bien avant la turbine.
const ROLL_LEAD_RPM: f64 = 100.0;
/// Montée en vitesse : au-delà de la moitié de la puissance permise par les bancs de résistances,
/// l'admission n'ouvre plus que d'1 % en ce temps (s), le temps que le couple suive (≈ 10 s de retard).
const POWER_SETTLE_S: f64 = 10.0;
/// Puissance découplée au-dessus de la part permise : l'admission se referme à cette vitesse (%/s), et
/// à la vitesse des vannes de montée au-delà d'un cran d'admission de plus.
const POWER_CLOSE_RATE: f64 = 0.2;
/// En charge, près de la consigne, le pilote choisit lui-même le **cran** d'admission (la vanne du jeu
/// ne va qu'au % près : journal du 18/12 à 12h13, GV à 73 bar, 3 % → 19,2 MW, 4 % → 25,6 MW, 5 % →
/// 31,9 MW, soit ≈ 6,4 MW par cran). Le cran retenu est le plus proche de la visée (demande + marge +
/// consommation de la centrale) parmi ceux qui gardent la production **au-dessus de la demande** plus
/// la consommation de la centrale : la ville reçoit au moins sa demande, le surplus part aux bancs de
/// résistances. Avant, la production était tenue jusqu'à un tiers de cran sous la visée : 19,2 MW pour
/// 20 MW demandés (la vanne commandée à 3,49 %, arrondie à 3 par le jeu).
///
/// Sélecteur de cran actif à moins de [`NOTCH_RANGE`] crans de la visée (le PID fait les grands
/// mouvements), quitté au-delà de [`NOTCH_EXIT`] crans.
const NOTCH_RANGE: f64 = 1.5;
const NOTCH_EXIT: f64 = 2.5;
/// Après un changement de cran, attente (s de jeu) avant d'en décider un autre : la production suit la
/// vanne en ≈ 6 s quand elle s'ouvre (tout de suite quand elle se ferme), le couple en ≈ 10 s.
const NOTCH_SETTLE_S: f64 = 8.0;
/// Production sous la demande depuis ce temps (s) : un cran de plus (après une baisse de cran, sans
/// attendre [`NOTCH_SETTLE_S`]).
const NOTCH_SHORT_S: f64 = 2.0;
/// Production stable pour décider : elle bouge de moins de ça (MW/s), ou de moins de
/// [`NOTCH_STEADY_SHARE`] cran par seconde pour les gros crans (turbine améliorée, forte charge).
const NOTCH_STEADY_MW_S: f64 = 0.3;
const NOTCH_STEADY_SHARE: f64 = 0.05;
/// Le cran du dessous n'est pris que s'il laisse au moins ça (MW, ou [`NOTCH_RESERVE_SHARE`] cran pour
/// les gros crans) au-dessus de la demande plus la consommation de la centrale (la production bouge
/// d'≈ 0,1 MW avec la pression du GV à 25 MW, plus à forte charge).
const NOTCH_RESERVE_MW: f64 = 0.2;
const NOTCH_RESERVE_SHARE: f64 = 0.03;
/// Un changement de cran pour s'approcher de la visée doit l'en rapprocher d'au moins cette part de
/// cran (sinon, visée à mi-chemin entre deux crans : ça battrait).
const NOTCH_GAIN: f64 = 0.1;
/// Un cran qui a laissé passer la production sous la demande n'est plus repris pour une demande au
/// moins aussi forte pendant ce temps (s de jeu) : pas d'aller-retour.
const NOTCH_LOCK_S: f64 = 600.0;
/// Contournement + admission d'une turbine couplée ≤ 100 % moins cette marge (%) : dans le jeu, la
/// sortie d'un GV vaut 0,5 × (contournement + admission), 50 au plus, et le contournement se sert en
/// premier (journal du 18/12 à 12h13). Le contournement laisse donc sa place à l'admission d'avance,
/// sans attendre que la turbine manque de vapeur quand la demande monte.
const BYPASS_HEADROOM: f64 = 2.0;
/// MW par % d'admission appris seulement si le couple bouge de moins de ça (% par seconde).
const TORQUE_STEADY_RATE: f64 = 0.2;
/// Compensateur de couple du jeu : couple figé tant que sa cible en est à moins de ça (%).
const TORQUE_FROZEN_BAND: f64 = 4.0;
/// Couple immobile : moins de [`TORQUE_MOVED`] % de changement depuis [`TORQUE_STILL_S`] (s de jeu ; il est
/// relu toutes les ≈ 1,3 s à ×4). La mesure ne vaut que jusqu'à [`TORQUE_EXACT_S`] : ensuite, la pression du
/// GV a pu faire bouger les MW, couple figé.
const TORQUE_MOVED: f64 = 0.15;
const TORQUE_STILL_S: f64 = 4.0;
const TORQUE_EXACT_S: f64 = 12.0;
/// Courant d'un alternateur découplé que le jeu tolère sans sortie (MW par turbine).
const UNABSORBED_FREE_MW: f64 = 1.0;
/// Alerte si un alternateur découplé envoie plus que ça (MW) sans que les bancs ne puissent rien
/// absorber, depuis ce temps (s).
const UNABSORBED_ALERT_MW: f64 = 5.0;
const UNABSORBED_ALERT_S: f64 = 10.0;
/// Consommation de la centrale retenue au plus (MW, ou [`CONSUMPTION_MAX_SHARE`] de la puissance
/// installée pour une grande centrale) : au-delà, valeur douteuse.
const CONSUMPTION_MAX_MW: f64 = 50.0;
const CONSUMPTION_MAX_SHARE: f64 = 0.05;
/// Écarts de production en MW réglés pour un alternateur de 400 MW (admission au maximum mais
/// production sous la consigne, alerte de dérive) : au prorata de l'alternateur sinon.
const SHORT_AT_MAX_MW: f64 = 5.0;
const DRIFT_MIN_MW: f64 = 10.0;
/// Demande (plus la consommation de la centrale) au-delà de cette part de ce que peuvent donner les
/// turbines couplées (% de leur couple nominal) : il faudra bientôt une turbine de plus. Au-delà de
/// 100 %, elles ne suffisent plus. Signalé après [`CAPACITY_ALERT_S`].
const CAPACITY_NEAR_PCT: f64 = 90.0;
const CAPACITY_ALERT_S: f64 = 30.0;
/// Zone (tr/min sous la vitesse de synchro) où le couple est limité à [`SYNC_TORQUE_MAX`].
const SYNC_ZONE_RPM: f64 = 150.0;
/// Couple visé (%) pour l'admission de départ après une perte de charge (moins si les bancs de
/// résistances sont petits : découplée, la turbine leur envoie son courant).
const HOLD_TORQUE: f64 = 8.0;
/// Contournement au plus à ce pourcentage tant que la turbine de son GV tourne (montée, synchro,
/// charge). Dans le jeu, il prend ≈ 0,5 de vapeur par % d'ouverture, avant la turbine, et la sortie du
/// GV plafonne vers 50 : le 17/12 à 23h53, la turbine 1 (≈ 15-20 % de couple) gardait sa vapeur avec
/// le contournement à 87 %, et n'en avait plus à 95-100 %.
const TURNING_BYPASS_MAX: f64 = 90.0;
/// Turbine qui manque de vapeur depuis ce temps (s) alors que le contournement est ouvert : le plafond
/// du contournement passe sous son ouverture de [`BYPASS_YIELD_STEP`] (%) puis baisse de
/// [`BYPASS_YIELD_RATE`] (%/s). « Manque de vapeur » : couple sous le plancher avec au moins
/// [`STARVED_OPENING`] % d'admission (dans le jeu, 10 % d'admission donnent ≈ 25-30 % de couple), ou
/// avec l'admission au maximum. Un couple tenu au plancher avec peu d'admission (turbine à la synchro,
/// charge minimale) n'est pas un manque de vapeur. Turbine qui tourne : réaction en
/// [`STARVED_TURNING_S`], car sous 2 % de couple elle perd ≈ 60 tr/min par seconde (et la vanne du
/// contournement ne se referme que de ≈ 1,25 % par seconde dans le jeu). Turbine pas encore lancée
/// (moins de [`TURNING_RPM`]) : seulement sous le seuil du jeu, pendant [`STARVED_S`], le temps que le
/// couple suive l'admission qui s'ouvre.
const STARVED_S: f64 = 6.0;
const STARVED_TURNING_S: f64 = 2.0;
const STARVED_OPENING: f64 = 10.0;
/// En charge : production sous la consigne de plus de [`SHORT_MW`] MW et [`SHORT_PCT`] % avec au moins
/// [`STARVED_OPENING`] % d'admission, contournement ouvert : elle manque de vapeur.
const SHORT_MW: f64 = 1.0;
const SHORT_PCT: f64 = 3.0;
/// … et sa production ne monte plus de plus de ça (MW/s) : en rampe, le PID a juste du retard.
const SHORT_RISING_MW_S: f64 = 0.5;
const BYPASS_YIELD_STEP: f64 = 5.0;
/// Couple entre le seuil du jeu et le plancher (la turbine accélère encore) : le contournement cède
/// sans à-coup, à cette vitesse (%/s).
const BYPASS_YIELD_SOFT_RATE: f64 = 1.0;
const BYPASS_YIELD_RATE: f64 = 5.0;
/// Le plafond remonte de [`BYPASS_RETURN_RATE`] (%/s) quand la turbine n'a plus manqué de vapeur
/// depuis [`BYPASS_RETURN_DELAY_S`] s et qu'elle a de la marge : couple au-dessus du plancher de
/// [`BYPASS_RETURN_MARGIN`], ou, découplée, au plancher avec de l'admission en réserve.
const BYPASS_RETURN_RATE: f64 = 0.5;
const BYPASS_RETURN_DELAY_S: f64 = 20.0;
const BYPASS_RETURN_MARGIN: f64 = 6.0;
/// GV au-dessus de la pression tenue par le contournement de plus de ça (bar) alors que sa turbine
/// tourne : alerte (le cœur fait plus de vapeur que le GV ne peut en sortir). Le contournement ne
/// reprend pas la vapeur de la turbine pour autant (voir [`TURNING_BYPASS_MAX`]).
const GV_HIGH_BAR: f64 = 10.0;
/// Vitesse stable (moins de [`STEADY_RPM`] d'écart pendant [`STEADY_S`] s) loin de la synchro, rampe
/// finie : la turbine plafonne, c'est au joueur de régler sa vitesse au synchroscope.
const STEADY_RPM: f64 = 3.0;
const STEADY_S: f64 = 20.0;

/// **Demande totale** (événement du jeu, EventoDemandaTotal ; code lu le 18/12/2026) : la ville prend
/// tout, chaque MW livré est payé, l'excédent au-delà de la puissance installée rapporte
/// 2^((livré/installé − 1) / 0,1) fois plus (×2 à 110 %, ×16 au plus). L'API ne dit pas si l'événement
/// est en cours, mais le jeu, en dérivation automatique, **cesse alors d'envoyer aux bancs de
/// résistances le surplus au-delà de la demande** (TransformacionInternaDeEnergia.ProcesoAutomatico :
/// dérivé = 0 si EventoDemandaTotal.Activo) ; seul le courant des alternateurs découplés y va encore.
/// Le pilote compare donc RES_EFFECTIVELY_DERIVED_ENERGY_MW à ce que le jeu y enverrait sans
/// l'événement : surplus couplé au-delà de la demande et de la consommation de la centrale. Surplus
/// d'au moins [`TD_PROBE_MW`] presque pas dérivé pendant [`TD_SEEN_S`] : événement en cours ;
/// dérivé de nouveau pendant [`TD_GONE_S`] : fini.
///
/// Le jeu donne cette puissance dérivée **en retard** : relue toutes les ≈ 8,5 s de jeu, elle suit la
/// demande aussitôt mais la production jusqu'à 34 s plus tard (journaux du 18 au 27/12). Juste après une
/// hausse de la demande, la production repasse au-dessus alors que la puissance dérivée dit encore 0 :
/// le pilote y voyait l'événement et poussait la production (97 MW pour 30 demandés, le 27/12). La
/// puissance dérivée est donc comparée à tout ce que le jeu a pu y mettre depuis [`TD_LAG_S`]
/// ([`EventHistory`]), pas seulement à la production du moment.
///
/// Quand la sauvegarde de la partie est lisible, elle donne le début et la fin exacts de l'événement
/// ([`super::savegame`]) : le pilote les suit sans attendre, et ce repérage ne sert plus que de contrôle.
const TD_PROBE_MW: f64 = 0.3;
const TD_SEEN_S: f64 = 5.0;
/// Retard possible de la puissance dérivée (s de jeu) : 34 s au plus dans les journaux. Rejoués (≈ 230 000
/// lectures, du 18 au 28/12), ils donnent deux faux événements avec 25 s + 5 s, aucun à partir de 30 + 5.
const TD_LAG_S: f64 = 40.0;
/// Temps laissé à l'alarme des transformateurs pour s'éteindre après une baisse (s de jeu).
const TD_ALARM_LAG_S: f64 = 60.0;
/// Plus long écart entre deux lectures (s de jeu) sans repartir de zéro.
const TD_HOLE_S: f64 = 10.0;
const TD_GONE_S: f64 = 8.0;
/// Repérage impossible (bancs débranchés, dérivation manuelle…) pendant ce temps (s) alors que
/// l'événement était vu : en Auto, le pilote revient au suivi de la demande (il ne verrait pas la fin).
const TD_BLIND_S: f64 = 60.0;
/// Vérification au démarrage du pilote ou après une partie rechargée : le temps de couvrir le retard du
/// jeu, puis de confirmer (s de jeu).
const TD_CHECK_S: f64 = TD_LAG_S + TD_SEEN_S;
/// Un événement est peut-être déjà en cours si la production dépasse la visée habituelle d'au moins ça
/// (% de la puissance des alternateurs couplés, soit 10 MW pour un alternateur de 400 MW).
const TD_CHECK_PCT: f64 = 2.5;
/// Saut de l'horloge du jeu (minutes) entre deux lectures, en plus du temps passé : partie rechargée, ou
/// liaison coupée longtemps. Le pilote ne sait plus si un événement est en cours.
const TD_STAMP_JUMP_MIN: f64 = 5.0;
/// La consigne de la centrale ne court jamais plus loin que ça (% de la puissance des alternateurs
/// couplés, soit 20 MW pour un alternateur de 400 MW) devant la production : si la vapeur ou un GV
/// retient les turbines, elle attend au lieu de filer vers la limite.
const TD_LEAD_PCT: f64 = 5.0;
/// Pendant l'événement, une turbine est à son couple max à moins de ça (%) : un cran d'admission vaut
/// ≈ 1,85 % de couple, et celui que garde le pilote reste sous le plafond.
const TD_AT_CAP_BAND: f64 = 2.5;
/// Pendant l'événement, après une baisse de cran, attente (s de jeu) avant de remonter : la pression du GV
/// ondule, et avec elle la production, sans que la vanne ait à suivre chaque vague.
const TD_NOTCH_UP_S: f64 = 60.0;
/// Montée suspendue si le cœur est à plus de ça (°C) sous sa température cible (les turbines lui prennent
/// plus de chaleur qu'il n'en fait), production réduite au double.
const TD_CORE_LAG_C: f64 = 8.0;
/// Montée suspendue à moins de ça (°C) de l'alarme de température du cœur, production réduite au-delà.
const TD_ALARM_MARGIN_C: f64 = 10.0;
/// Montée suspendue si la pression d'un GV en charge passe à moins de ça (bar) au-dessus du seuil
/// « admission bloquée », production réduite en dessous.
const TD_GV_MARGIN_BAR: f64 = 5.0;
/// Marge (% de la puissance des alternateurs couplés) au-dessus du plafond appris de l'alarme des
/// transformateurs : au-delà, la production est encore en train de baisser, l'alarme ne dit rien de neuf.
const TD_CEILING_MARGIN_PCT: f64 = 2.0;
/// Fin de l'événement : la production redescend à cette vitesse (% de la puissance des alternateurs
/// couplés par seconde, soit 8 MW/s pour un alternateur de 400 MW), car le jeu renvoie aussitôt le
/// surplus aux bancs de résistances (et à la ville ce qu'ils ne prennent pas).
const TD_EXIT_PCT_S: f64 = 2.0;
/// Fin de la baisse rapide : production revenue à moins de ça (% de la puissance des alternateurs
/// couplés, soit 10 MW pour un alternateur de 400 MW) de la visée habituelle.
const TD_EXIT_DONE_PCT: f64 = 2.5;

/// Ce que dit la puissance dérivée vers les bancs de résistances sur l'événement « Demande totale ».
#[derive(Debug, Clone, PartialEq)]
enum EventSign {
    /// Impossible de juger.
    Blind(Text),
    /// Surplus trop petit, ou trop récent pour le retard du jeu : on ne peut pas encore juger.
    /// `suspect` : lectures trop récentes, mais le surplus du moment ne part pas aux bancs.
    Unsure { suspect: bool },
    /// Le surplus au-delà de la demande ne part plus aux bancs : l'événement est en cours.
    Event { surplus: f64 },
    /// Le surplus part aux bancs comme d'habitude : pas d'événement.
    Normal { surplus: f64 },
}

/// Ce qui décide de la puissance dérivée vers les bancs, à un instant donné (MW). Dérivation automatique
/// (le jeu cale RES_DIVERT_SURPLUS_FROM_MW sur la demande) : le courant des alternateurs découplés paie
/// d'abord la consommation de la centrale, le reste va aux bancs ; les alternateurs couplés paient le
/// reste de la consommation, puis la demande, et le surplus va aux bancs, sauf pendant l'événement. Les
/// bancs n'absorbent jamais plus que leur capacité.
#[derive(Debug, Clone, Copy, PartialEq)]
struct EventSample {
    /// Horloge du pilote (s de jeu).
    at: f64,
    /// Courant des alternateurs découplés qui part aux bancs, événement ou non.
    free: f64,
    /// Production couplée, moins ce qu'elle paie de la consommation de la centrale.
    net: f64,
    demand: f64,
    capacity: f64,
}

impl EventSample {
    /// Lit l'instant présent, ou dit pourquoi l'événement ne peut pas être repéré. Renvoie aussi la
    /// puissance dérivée annoncée par le jeu.
    fn read(p: &Plant, consumption: f64, clock: f64) -> Result<(Self, f64), Text> {
        let r = &p.resistors;
        if p.city_idle {
            return Err(text!("la ville n'attend pas de courant"));
        }
        let Some(demand) = p.demand_mw.filter(|d| d.is_finite()) else { return Err(text!("demande du réseau illisible")) };
        let Some(derived) = r.absorbed_mw.filter(|d| d.is_finite()) else {
            return Err(text!("puissance absorbée par les bancs illisible"));
        };
        if r.main_switch == Some(false) {
            return Err(text!("interrupteur principal des bancs de résistances coupé"));
        }
        let capacity = p.resistor_capacity_mw.filter(|c| c.is_finite()).unwrap_or(0.0);
        if capacity < 1.0 {
            return Err(text!("bancs de résistances à 0 MW"));
        }
        let coupled = p.power_mw().unwrap_or(0.0);
        if coupled <= 0.0 {
            return Err(text!("aucun alternateur couplé ne produit"));
        }
        // Dérivation automatique : le jeu cale le seuil sur la demande. Seuil réglé à la main : le jeu ne coupe
        // pas la dérivation pendant l'événement.
        match r.divert_from_mw.filter(|f| f.is_finite()) {
            Some(from) if follows_demand(from, demand) => {}
            Some(_) => return Err(text!("seuil de dérivation des bancs différent de la demande (dérivation réglée à la main ?)")),
            None => return Err(text!("seuil de dérivation illisible")),
        }
        let uncoupled: f64 = p
            .loops
            .iter()
            .filter(|l| l.turbine_installed && !l.coupled)
            .map(|l| l.generator_kw.map_or(0.0, |kw| kw.max(0.0) / 1000.0))
            .sum();
        let consumption = consumption.max(0.0);
        let sample = Self {
            at: clock,
            free: (uncoupled - consumption).max(0.0),
            net: coupled - (consumption - uncoupled).max(0.0),
            demand,
            capacity,
        };
        Ok((sample, derived))
    }
}

/// Les instants des dernières [`TD_LAG_S`] secondes, sans trou : la puissance dérivée affichée par le
/// jeu date de l'un d'eux.
#[derive(Debug, Clone, Default)]
struct EventHistory {
    samples: VecDeque<EventSample>,
}

/// Vérification d'un événement peut-être déjà en cours, pour l'écran (s de jeu).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TotalDemandCheck {
    pub elapsed_s: f64,
    pub total_s: f64,
}

/// Le pilote démarre (ou la partie est rechargée) et la centrale produit bien plus que la demande sans
/// que le surplus parte aux bancs : un événement est peut-être déjà en cours, mais il faut [`TD_CHECK_S`]
/// pour en être sûr. En attendant la production est gardée, au lieu de redescendre vers la demande.
#[derive(Debug, Clone, Copy, PartialEq)]
struct EventCheck {
    /// Première lecture (horloge du pilote).
    since: f64,
    /// Production à garder (MW).
    hold: f64,
}

impl EventHistory {
    /// Note cet instant et dit ce que la puissance dérivée montre. Jeu en pause, `clock` s'arrête :
    /// l'instant remplace le précédent.
    fn judge(&mut self, p: &Plant, consumption: f64, clock: f64) -> EventSign {
        let (now, derived) = match EventSample::read(p, consumption, clock) {
            Ok(read) => read,
            Err(reason) => {
                // Bancs coupés, seuil déplacé… : ce que le jeu affichera ensuite peut dater de ce moment.
                self.samples.clear();
                return EventSign::Blind(reason);
            }
        };
        while self.samples.back().is_some_and(|last| clock <= last.at) {
            self.samples.pop_back();
        }
        // Trou dans les lectures (liaison coupée) : on ne sait pas ce qui s'y est passé.
        if self.samples.back().is_some_and(|last| clock - last.at > TD_HOLE_S) {
            self.samples.clear();
        }
        self.samples.push_back(now);
        // On garde un instant plus vieux que la fenêtre : il prouve qu'elle est couverte en entier.
        while self.samples.get(1).is_some_and(|second| clock - second.at >= TD_LAG_S) {
            self.samples.pop_front();
        }
        let covered = self.samples.front().is_some_and(|first| clock - first.at >= TD_LAG_S);

        // Production et demande ne sont pas en retard d'autant : le plus petit surplus possible prend la
        // plus basse production et la plus forte demande de la fenêtre.
        let fold = |f: fn(&EventSample) -> f64, pick: fn(f64, f64) -> f64, from: f64| self.samples.iter().map(f).fold(from, pick);
        let demand_max = fold(|s| s.demand, f64::max, f64::NEG_INFINITY);
        let surplus_min = (fold(|s| s.net, f64::min, f64::INFINITY) - demand_max).max(0.0);
        // Pendant l'événement, seul le courant des alternateurs découplés va aux bancs.
        let event_min = fold(|s| s.free.min(s.capacity), f64::min, f64::INFINITY);
        let event_max = fold(|s| s.free.min(s.capacity), f64::max, 0.0);
        // Ce que le surplus y ajouterait au moins, sans l'événement.
        let gap_min = self
            .samples
            .iter()
            .map(|s| (s.free + surplus_min).min(s.capacity) - s.free.min(s.capacity))
            .fold(f64::INFINITY, f64::min);

        if derived >= event_max + TD_PROBE_MW.max(0.6 * gap_min) {
            // Plus que les alternateurs découplés n'ont pu y envoyer : le surplus y part.
            EventSign::Normal { surplus: derived.max(0.0) }
        } else if covered && gap_min >= TD_PROBE_MW && derived <= event_min + 0.2 * gap_min {
            EventSign::Event { surplus: gap_min }
        } else {
            // Trop tôt pour conclure : ce que dirait la seule lecture du moment.
            let gap_now = (now.free + (now.net - now.demand).max(0.0)).min(now.capacity) - now.free.min(now.capacity);
            let suspect = !covered && gap_now >= TD_PROBE_MW && derived <= event_min + 0.2 * gap_now;
            EventSign::Unsure { suspect }
        }
    }

    /// Première lecture de la fenêtre.
    fn since(&self) -> Option<f64> {
        self.samples.front().map(|first| first.at)
    }
}

/// Prime du jeu sur l'excédent au-delà de la puissance installée (EventoDemandaTotal.GetMultiplicador).
fn total_demand_bonus(delivered: f64, installed: f64) -> f64 {
    if installed <= 0.0 || delivered <= installed {
        1.0
    } else {
        2f64.powf((delivered / installed - 1.0) / 0.1).min(16.0)
    }
}

/// Événement « Demande totale » : repérage et consigne de la centrale.
#[derive(Debug, Default)]
struct TotalDemand {
    /// Production, demande et courant à vide des dernières secondes, face au retard du jeu.
    history: EventHistory,
    /// Événement vu en cours.
    seen: bool,
    /// Le pilote a eu le temps de savoir si un événement est en cours (faux au démarrage et après une
    /// partie rechargée).
    known: bool,
    /// Vérification en cours tant que ce n'est pas le cas.
    check: Option<EventCheck>,
    /// Horloge du jeu (minutes) et du pilote (s) à la dernière lecture.
    stamp: Option<(f64, f64)>,
    /// Sauvegarde de la partie en cours, et l'événement qu'elle annonce (jusqu'à sa fin).
    link: SaveLink,
    planned: Option<EventWindow>,
    /// L'événement annoncé est en cours.
    from_save: bool,
    /// Le jeu envoie pourtant le surplus aux bancs : ce n'était pas la bonne sauvegarde.
    denied_watch: DriftWatch,
    seen_watch: DriftWatch,
    gone_watch: DriftWatch,
    blind_watch: DriftWatch,
    /// Mode forcé alors que le jeu dérive le surplus comme d'habitude.
    forced_normal: DriftWatch,
    /// Consigne de production de la centrale pendant l'événement (MW), en rampe.
    sp: Option<f64>,
    /// Plafond appris de l'alarme « transformateurs surchargés » du jeu, jusqu'à la fin de l'événement.
    ceiling: Option<TransformerCeiling>,
    gauge: Option<TotalDemandGauge>,
    check_shown: Option<TotalDemandCheck>,
    /// Fin de l'événement (ou du mode forcé) : baisse rapide jusqu'à la visée habituelle.
    unwinding: bool,
    unwinding_since: f64,
    /// Dernier changement à afficher, jusqu'à cette heure de l'horloge du pilote (et s'il alerte).
    note: Option<(Text, f64, Level)>,
}

/// Le jeu a allumé son alarme : les transformateurs portaient plus de 120 % de leur capacité, qui est
/// donc plus basse que ce que le pilote croyait (levier baissé, construction, réglage de secours faux…).
#[derive(Debug, Clone, Copy)]
struct TransformerCeiling {
    /// Puissance vers le réseau à ne pas dépasser (MW).
    mw: f64,
    /// Dernier instant où la production dépassait encore ce plafond.
    since: f64,
    /// Capacité des transformateurs à ce moment (MW) : si elle augmente, le plafond ne vaut plus.
    capacity: Option<f64>,
}

/// Événement « Demande totale » repéré en cours, pour l'écran : la ville prend tout ce que la centrale
/// produit, sa demande habituelle ne veut plus rien dire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TotalDemandGauge {
    /// Production la plus haute que le pilote vise (MW) ; `None` s'il ne la pousse pas (mode Non,
    /// turbines sur OFF, cœur pas en puissance).
    pub max_mw: Option<f64>,
    /// Ce que donnent les turbines couplées (MW), dans la limite réglée.
    pub turbines_mw: f64,
    /// Production que les transformateurs peuvent porter (MW).
    pub transformers_mw: Option<f64>,
}

impl TotalDemandGauge {
    /// Le maximum vient des transformateurs, et pas des turbines.
    pub fn limited_by_transformers(&self) -> bool {
        self.transformers_mw.is_some_and(|mw| mw < self.turbines_mw)
    }
}

impl TotalDemand {
    /// Suit l'alarme de surcharge des transformateurs. `to_grid` : puissance vers le réseau (MW) ;
    /// `margin` : écart toléré au-dessus du plafond (MW).
    fn watch_transformers(&mut self, overloaded: bool, to_grid: f64, margin: f64, capacity: Option<f64>, clock: f64) {
        if self.ceiling.is_some_and(|c| capacity.unwrap_or(0.0) > c.capacity.unwrap_or(0.0) + 1.0) {
            self.ceiling = None;
        }
        if let Some(c) = &mut self.ceiling
            && to_grid > c.mw + margin
        {
            c.since = clock;
        }
        // Le jeu mesure la charge avec du retard : tant que la baisse n'a pas pu se voir, l'alarme encore
        // allumée ne prouve pas que le plafond est trop haut.
        if overloaded && self.ceiling.is_none_or(|c| clock - c.since >= TD_ALARM_LAG_S) {
            let mw = to_grid.max(0.0) / (TRANSFORMER_DAMAGE_PCT / 100.0);
            self.ceiling = Some(TransformerCeiling { mw, since: clock, capacity });
        }
    }

    /// Partie rechargée (l'horloge du jeu recule ou saute) : ce que le pilote savait ne vaut plus.
    fn watch_reload(&mut self, stamp: Option<f64>, clock: f64) {
        let Some(stamp) = stamp.filter(|s| s.is_finite()) else { return };
        match self.stamp {
            None => self.link.restart(stamp),
            // Une minute de jeu dure ≈ 8 s ; large, pour une partie plus rapide.
            Some((last, at)) if stamp < last || stamp - last > TD_STAMP_JUMP_MIN + (clock - at).max(0.0) / 2.0 => {
                self.link.restart(stamp);
                // Saut en avant : peut-être la même partie après une coupure, l'événement annoncé vaut encore.
                if stamp < last {
                    self.planned = None;
                }
                self.history = EventHistory::default();
                self.seen = false;
                self.from_save = false;
                self.known = false;
                self.check = None;
                self.ceiling = None;
                self.seen_watch.reset();
                self.gone_watch.reset();
                self.blind_watch.reset();
            }
            _ => {}
        }
        self.stamp = Some((stamp, clock));
    }

    /// Suit l'événement annoncé par la sauvegarde de la partie en cours.
    fn follow_save(&mut self, saves: &[SaveNote], sign: &EventSign, clock: f64) {
        let Some((now, _)) = self.stamp else { return };
        if let Some(save) = self.link.find(saves, now) {
            self.planned = save.event;
        }
        let Some(window) = self.planned else {
            // Une sauvegarde plus récente ne l'annonce plus : le repérage reprend la main.
            self.from_save = false;
            return;
        };
        if window.contains(now) {
            if !self.from_save {
                self.from_save = true;
                self.seen = true;
                self.known = true;
                self.denied_watch.reset();
                let (day, time) = day_and_time(window.end);
                self.note = Some((
                    text!("événement lu dans ta sauvegarde, en cours jusqu'au jour {day} à {time}"),
                    clock + NOTE_S,
                    Level::Info,
                ));
            }
            // Au début de l'événement, la puissance dérivée date encore d'avant.
            if self.denied_watch.check(matches!(sign, EventSign::Normal { .. }), clock, TD_LAG_S + TD_GONE_S) {
                self.planned = None;
                self.from_save = false;
                self.seen = false;
                self.note = Some((
                    text!("la sauvegarde annonce l'événement, mais le jeu envoie le surplus aux bancs de résistances : retour au suivi de la demande"),
                    clock + NOTE_S,
                    Level::Warning,
                ));
            }
        } else if now >= window.end {
            self.planned = None;
            if self.from_save {
                self.from_save = false;
                self.seen = false;
                // La puissance dérivée date encore de l'événement : le repérage repart de zéro.
                self.history = EventHistory::default();
                self.seen_watch.reset();
                self.note = Some((
                    text!("fin de l'événement, à l'heure annoncée par ta sauvegarde : retour au suivi de la demande"),
                    clock + NOTE_S,
                    Level::Info,
                ));
            }
        }
    }

    /// Prise en main par le pilote : ce qui vient du jeu reste, les consignes repartent de zéro.
    fn engage(&mut self) {
        let old = std::mem::take(self);
        *self = Self {
            history: old.history,
            seen: old.seen,
            known: old.known,
            check: old.check,
            stamp: old.stamp,
            link: old.link,
            planned: old.planned,
            from_save: old.from_save,
            ..Self::default()
        };
    }

    /// Suit la vérification du démarrage, après [`Self::observe`]. `power` : production couplée ;
    /// `least` : production à partir de laquelle un événement est plausible (MW).
    fn verify(&mut self, sign: &EventSign, power: Option<f64>, least: f64) {
        let pending = match sign {
            EventSign::Unsure { suspect } => *suspect,
            // Fenêtre couverte : reste à confirmer.
            EventSign::Event { .. } => !self.seen,
            EventSign::Normal { .. } | EventSign::Blind(_) => false,
        };
        match sign {
            EventSign::Normal { .. } => self.known = true,
            EventSign::Event { .. } if self.seen => self.known = true,
            EventSign::Unsure { suspect: false } if self.check.is_some() => self.known = true,
            _ => {}
        }
        if self.known || !pending {
            self.check = None;
        } else if self.check.is_none()
            && let (Some(since), Some(power)) = (self.history.since(), power)
            && power >= least
        {
            self.check = Some(EventCheck { since, hold: power });
        }
    }

    /// Met à jour le repérage avec ce que dit la dérivation à ce cycle.
    fn observe(&mut self, sign: &EventSign, clock: f64) {
        if self.from_save {
            // Début et fin connus : la dérivation n'a rien à décider.
            self.seen_watch.reset();
            self.gone_watch.reset();
            self.blind_watch.reset();
            return;
        }
        match sign {
            EventSign::Event { .. } => {
                self.gone_watch.reset();
                self.blind_watch.reset();
                if self.seen_watch.check(true, clock, TD_SEEN_S) && !self.seen {
                    self.seen = true;
                    self.note = Some((
                        text!("événement repéré : le jeu n'envoie plus le surplus aux bancs de résistances"),
                        clock + NOTE_S,
                        Level::Info,
                    ));
                }
            }
            EventSign::Normal { .. } => {
                self.seen_watch.reset();
                self.blind_watch.reset();
                if self.gone_watch.check(true, clock, TD_GONE_S) && self.seen {
                    self.seen = false;
                    self.note = Some((
                        text!("fin de l'événement repérée : le surplus repart aux bancs de résistances, retour au suivi de la demande"),
                        clock + NOTE_S,
                        Level::Info,
                    ));
                }
            }
            EventSign::Unsure { .. } => {
                self.seen_watch.reset();
                self.gone_watch.reset();
                self.blind_watch.reset();
            }
            EventSign::Blind(reason) => {
                self.seen_watch.reset();
                self.gone_watch.reset();
                if self.blind_watch.check(self.seen, clock, TD_BLIND_S) {
                    self.seen = false;
                    self.note = Some((
                        text!(
                            "plus vérifiable depuis {TD_BLIND_S:.0} s ({reason}) : retour au suivi de la demande, la fin de \
                             l'événement ne se verrait pas ; passe sur « Forcé » s'il est toujours en cours"
                        ),
                        clock + NOTE_S,
                        Level::Warning,
                    ));
                }
            }
        }
    }
}

/// Limite de couple qui a retenu l'admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TorqueLimit {
    /// Couple trop bas : admission tenue ou rouverte.
    Floor,
    /// Couple assez haut : l'admission n'ouvre plus.
    Ceiling,
    /// Alternateur découplé à sa part des bancs de résistances : l'admission n'ouvre plus (ou se referme).
    Power,
}

/// Garde de couple sur l'admission d'une turbine qui tourne. `raw` : admission voulue par le PID ;
/// `prev` : admission du cycle précédent. Près du seuil du jeu ([`REOPEN_TORQUE`]), l'admission se rouvre (au moins à
/// `open_rate` %/s) ; sous le plancher, elle ne se referme plus ; juste au-dessus, elle se referme
/// lentement ; au-dessus de `ceiling`, elle n'ouvre plus, et bien au-dessus ([`CEILING_BAND`]) elle
/// se referme (à `open_rate` %/s).
fn torque_guard(
    raw: f64,
    prev: Option<f64>,
    torque: Option<f64>,
    ceiling: f64,
    open_rate: f64,
    max_opening: f64,
    dt: f64,
) -> (f64, Option<TorqueLimit>) {
    let (Some(prev), Some(torque)) = (prev, torque) else { return (raw, None) };
    if torque < REOPEN_TORQUE {
        let out = raw.max((prev + open_rate.max(0.0) * dt).min(max_opening));
        return (out, Some(TorqueLimit::Floor));
    }
    if torque < TORQUE_FLOOR {
        return (raw.max(prev), Some(TorqueLimit::Floor));
    }
    if torque < TORQUE_FLOOR + SLOW_CLOSE_BAND && raw < prev - SLOW_CLOSE_RATE * dt {
        return (prev - SLOW_CLOSE_RATE * dt, Some(TorqueLimit::Floor));
    }
    let close_rate = open_rate.max(SLOW_CLOSE_RATE);
    if torque > ceiling + CEILING_BAND && raw > prev - close_rate * dt {
        return ((prev - close_rate * dt).max(0.0), Some(TorqueLimit::Ceiling));
    }
    if torque > ceiling && raw > prev {
        return (prev, Some(TorqueLimit::Ceiling));
    }
    (raw, None)
}

/// Étape de la procédure d'une turbine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TurbineStep {
    /// Admission fermée.
    #[default]
    Stopped,
    /// Montée en vitesse (rampe sur la vitesse).
    Rolling,
    /// Tenue à la vitesse de synchro : au joueur de coupler.
    Synchronizing,
    /// Couplée : suit sa part de la demande.
    Loaded,
    /// Baisse de charge avant découplage.
    Unloading,
    /// Déclenchée (survitesse) : admission fermée jusqu'au réarmement par le joueur.
    Tripped,
    /// Case « en service » décochée : laissée au joueur.
    Player,
}

impl TurbineStep {
    pub fn label(self) -> Text {
        match self {
            TurbineStep::Stopped => text!("arrêtée, admission fermée"),
            TurbineStep::Rolling => text!("montée en vitesse"),
            TurbineStep::Synchronizing => text!("à la vitesse de synchro, à coupler"),
            TurbineStep::Loaded => text!("couplée, suit la demande"),
            TurbineStep::Unloading => text!("baisse de charge avant découplage"),
            TurbineStep::Tripped => text!("déclenchée, en attente de réarmement"),
            TurbineStep::Player => text!("laissée au joueur"),
        }
    }
}

/// Ce que vaut la lecture du couple d'une turbine couplée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TorqueReading {
    /// Il bouge encore, ou va bouger.
    Moving,
    /// Immobile, mais peut-être figé loin de sa cible par le compensateur du jeu.
    Frozen,
    /// Il vient de rejoindre la cible du cran d'admission en place.
    Exact,
}

/// Suit les mouvements du couple, pour savoir quand il correspond à l'admission.
#[derive(Debug, Default)]
struct TorqueWatch {
    /// Couple (%) au dernier mouvement, et heure de ce mouvement.
    moved: Option<(f64, f64)>,
    /// Admission en place (%), et depuis quand.
    opening: Option<f64>,
    opened_at: f64,
    /// Le couple est parti d'un couple immobile, cette admission déjà en place.
    genuine: bool,
    /// L'admission a changé pendant que le couple bougeait : il rejoint peut-être encore la cible d'avant.
    stale: bool,
}

impl TorqueWatch {
    fn read(&mut self, opening: Option<f64>, torque: f64, clock: f64) -> TorqueReading {
        let Some((reference, at)) = self.moved else {
            self.moved = Some((torque, clock));
            self.opening = opening;
            self.opened_at = clock;
            self.stale = true;
            return TorqueReading::Moving;
        };
        let still = clock - at >= TORQUE_STILL_S;
        if still {
            self.stale = false;
        }
        if let Some(opening) = opening
            && self.opening.is_none_or(|old| (opening - old).abs() >= 0.5)
        {
            self.opening = Some(opening);
            self.opened_at = clock;
            self.genuine = false;
            self.stale |= !still;
        }
        if (torque - reference).abs() >= TORQUE_MOVED {
            self.moved = Some((torque, clock));
            self.genuine = !self.stale;
            return TorqueReading::Moving;
        }
        // Le couple part un peu après la vanne : juste après un cran, l'écart peut dépasser ce qui le fige.
        if !still || clock - self.opened_at < TORQUE_STILL_S {
            TorqueReading::Moving
        } else if self.genuine && clock - at <= TORQUE_EXACT_S {
            TorqueReading::Exact
        } else {
            TorqueReading::Frozen
        }
    }
}

#[derive(Debug)]
struct Unit {
    step: TurbineStep,
    speed_pid: Pid,
    power_pid: Pid,
    bypass_pid: Pid,
    bypass_ready: bool,
    /// Ouverture à donner d'emblée au contournement (perte de charge).
    bypass_kick: Option<f64>,
    /// Consignes en rampe : vitesse (tr/min) et charge (MW).
    speed_sp: f64,
    load_sp: f64,
    /// Dernière admission demandée (%).
    last_out: Option<f64>,
    /// Production au cycle précédent (MW).
    last_mw: f64,
    /// Baisse de charge finie : il ne manque que l'ouverture du disjoncteur.
    unloaded: bool,
    /// Dernier événement à afficher, jusqu'à cette heure de l'horloge du pilote.
    note: Option<(Text, f64)>,
    no_output: DriftWatch,
    /// MW par % de couple, mesuré couplée (≈ 4 pour un alternateur de 400 MW) : donne la charge minimale.
    mw_per_torque: Option<f64>,
    /// MW par % de couple tant qu'il n'est pas mesuré : l'alternateur annoncé par le jeu (puissance
    /// installée par turbine, améliorations comprises) ÷ 100. Mis à jour à chaque lecture.
    nominal_k: f64,
    /// MW par % d'admission, ramenés à la vitesse de synchro (≈ 10 dans le jeu vers 70 bar), appris
    /// couple stable : la taille d'un cran d'admission, pour ne pas dépasser la part des bancs de
    /// résistances en montée, et ne pas battre entre deux crans en charge.
    mw_per_valve: Option<f64>,
    /// Couple au cycle précédent (%), pour savoir s'il est stable.
    last_torque: Option<f64>,
    /// Couplée : mouvements du couple.
    torque_watch: TorqueWatch,
    /// Plafond du contournement de ce GV (%) : baissé quand la turbine manque de vapeur.
    bypass_ceiling: f64,
    starved: DriftWatch,
    /// Dernière fois (horloge du pilote) que la turbine a manqué de vapeur.
    starved_at: f64,
    /// Vitesse repère et depuis quand elle ne bouge plus (turbine qui plafonne).
    steady: (f64, f64),
    /// Cran d'admission choisi par le pilote (%, entier), tant que le sélecteur de cran est actif.
    notch: Option<f64>,
    /// Dernier changement de cran (horloge du pilote) et son sens (+1 ou −1).
    notch_at: f64,
    notch_dir: f64,
    /// Production sous la demande (plus la consommation de la centrale), avec le cran choisi.
    notch_short: DriftWatch,
    /// Cran trop bas pour une demande (cran, plancher en MW, jusqu'à cette heure) : pas repris.
    notch_lock: Option<(f64, f64, f64)>,
    /// Demande totale : couple au plafond réglé, elle ne manque pas de vapeur pour autant.
    at_cap: bool,
}

/// Calcule un PID puis limite la variation de sa sortie (montée `up`, baisse `down`, en %/s).
/// La limite est appliquée ici, en recalant le PID sur la sortie retenue (`track`), plutôt que par
/// la limite interne du PID : les gains des turbines ont été réglés sur le faux jeu avec ce
/// comportement, on le garde. (Le blocage de la limite interne avec une erreur constante, qui avait
/// motivé ce choix, est corrigé dans `pid.rs`.)
/// Une vitesse infinie (`f64::INFINITY`) veut dire « sans limite » dans ce sens.
fn rate_limited(pid: &mut Pid, setpoint: f64, pv: f64, dt: f64, up: f64, down: f64) -> f64 {
    let previous = pid.output();
    let raw = pid.update(setpoint, pv, dt);
    // Jeu en pause (`dt` nul) : le PID n'a pas bougé, il n'y a rien à limiter. Avant, la vitesse
    // infinie × 0 donnait NaN, et `clamp(NaN, …)` faisait planter le thread de lecture.
    let Some(previous) = previous.filter(|_| dt > 0.0) else { return raw };
    let low = if down.is_finite() { previous - down.max(0.0) * dt } else { f64::NEG_INFINITY };
    let high = if up.is_finite() { previous + up.max(0.0) * dt } else { f64::INFINITY };
    let out = raw.clamp_safe(low, high);
    if out != raw {
        pid.track(out);
    }
    out
}

/// Couple affiché sur la carte, avec la limite qui a retenu l'admission.
fn torque_text(torque: Option<f64>, limit: Option<TorqueLimit>) -> Text {
    match (torque, limit) {
        (Some(t), Some(TorqueLimit::Floor)) => text!(", couple {t:.0} % : admission tenue, plancher {TORQUE_FLOOR:.0} %"),
        (Some(t), Some(TorqueLimit::Ceiling)) => text!(", couple {t:.0} % : assez pour accélérer"),
        (Some(t), Some(TorqueLimit::Power)) => text!(", couple {t:.0} % : bridée par les bancs de résistances"),
        (None, Some(TorqueLimit::Power)) => text!(", bridée par les bancs de résistances"),
        (Some(t), None) => text!(", couple {t:.0} %"),
        (None, _) => Text::default(),
    }
}

impl Default for Unit {
    fn default() -> Self {
        Self {
            step: TurbineStep::Stopped,
            speed_pid: Pid::new(PidGains::default(), 0.0, 100.0),
            power_pid: Pid::new(PidGains::default(), 0.0, 100.0),
            bypass_pid: Pid::new(PidGains::default(), 0.0, 100.0),
            bypass_ready: false,
            unloaded: false,
            bypass_kick: None,
            speed_sp: 0.0,
            load_sp: 0.0,
            last_out: None,
            last_mw: 0.0,
            note: None,
            no_output: DriftWatch::default(),
            mw_per_torque: None,
            nominal_k: super::capacity::BASE_ALTERNATOR_MW / 100.0,
            mw_per_valve: None,
            last_torque: None,
            torque_watch: TorqueWatch::default(),
            bypass_ceiling: 100.0,
            starved: DriftWatch::default(),
            starved_at: f64::NEG_INFINITY,
            steady: (0.0, 0.0),
            notch: None,
            notch_at: f64::NEG_INFINITY,
            notch_dir: 0.0,
            notch_short: DriftWatch::default(),
            notch_lock: None,
            at_cap: false,
        }
    }
}

impl Unit {
    fn enter_rolling(&mut self, rpm: f64, opening: f64, s: &TurbineSettings) {
        self.step = TurbineStep::Rolling;
        self.speed_sp = rpm.clamp_safe(0.0, s.sync_rpm);
        self.speed_pid.configure(s.roll_gains, 0.0, s.roll_max_opening, None, None);
        self.speed_pid.reset(opening);
        self.steady = (rpm, f64::NAN);
    }

    /// MW par % de couple à la vitesse de synchro : mesuré, sinon d'après l'alternateur annoncé par le jeu.
    fn k(&self) -> f64 {
        self.mw_per_torque.unwrap_or(self.nominal_k)
    }

    /// Charge minimale d'une turbine couplée (MW) : le réglage, et au moins le couple plancher (sous
    /// 2 % de couple, le jeu fait ralentir l'alternateur, couplé ou non).
    fn min_load(&self, s: &TurbineSettings) -> f64 {
        s.min_load_mw.max(self.k() * TORQUE_FLOOR)
    }

    /// Apprend les MW par % d'admission (ramenés à la vitesse de synchro), couple stable seulement :
    /// le couple suit la vanne avec ≈ 10 s de retard.
    fn learn_valve_step(&mut self, opening: Option<f64>, torque: Option<f64>, rpm: f64, mw: f64, dt: f64, sync_rpm: f64) {
        if let (Some(o), Some(t)) = (opening, torque)
            && o >= 1.0
            && rpm >= 500.0
            && mw > 0.5
            && dt > 0.0
            && self.last_torque.is_some_and(|last| (t - last).abs() <= TORQUE_STEADY_RATE * dt)
        {
            let k = mw / (o * rpm / sync_rpm);
            self.mw_per_valve = Some(self.mw_per_valve.map_or(k, |old| old + (k - old) * dt / (20.0 + dt)));
        }
        if dt > 0.0 {
            self.last_torque = torque;
        }
    }

    /// Taille d'un cran d'admission (MW) à cette vitesse : appris, sinon la production par % d'admission.
    fn valve_step_mw(&self, opening: Option<f64>, rpm: f64, mw: f64, sync_rpm: f64) -> Option<f64> {
        let ratio = (rpm / sync_rpm).clamp_safe(0.0, 1.2);
        self.mw_per_valve
            .map(|k| k * ratio)
            .or_else(|| opening.filter(|o| *o >= 1.0).map(|o| mw.max(0.0) / o))
    }

    /// Demande totale : ce que cette turbine couplée peut donner au couple max `torque_cap` (%), en MW.
    fn total_demand_cap(&self, rpm: f64, sync_rpm: f64, torque_cap: f64) -> f64 {
        self.k() * torque_cap.max(TORQUE_FLOOR) * (rpm / sync_rpm).clamp_safe(0.0, 1.2)
    }

    /// Apprend les MW par % de couple d'une turbine couplée. Le compensateur de couple du jeu garde le
    /// couple figé tant que sa cible en est à moins de [`TORQUE_FROZEN_BAND`], alors que les MW suivent
    /// tout de suite la vanne : la mesure n'est exacte que quand le couple vient de rejoindre la cible du
    /// cran en place ([`TorqueWatch`]). Le reste du temps, elle ne fait que borner la valeur gardée. Avant,
    /// la moyenne suivait le couple figé : maximum de la turbine faux de 341 à 358 MW, que la Demande
    /// totale poursuivait sans fin (partie de l'auteur du 30/12/2026).
    fn learn_torque(&mut self, opening: Option<f64>, torque: f64, mw: f64, clock: f64) {
        let reading = self.torque_watch.read(opening, torque, clock);
        if reading == TorqueReading::Moving || torque < TORQUE_FLOOR || mw <= 0.0 {
            return;
        }
        let low = mw / (torque + TORQUE_FROZEN_BAND);
        let high = if torque > TORQUE_FROZEN_BAND { mw / (torque - TORQUE_FROZEN_BAND) } else { f64::INFINITY };
        let k = if reading == TorqueReading::Exact { mw / torque } else { self.k().clamp_safe(low, high) };
        self.mw_per_torque = Some(k);
    }

    fn enter_loaded(&mut self, mw: f64, opening: f64, s: &TurbineSettings) {
        self.step = TurbineStep::Loaded;
        self.load_sp = mw.max(0.0);
        self.power_pid.configure(s.power_gains, 0.0, s.max_opening, None, None);
        self.power_pid.reset(opening);
        self.notch = None;
        self.notch_short.reset();
        self.notch_lock = None;
        self.torque_watch = TorqueWatch::default();
    }

    /// Sélecteur de cran d'une turbine couplée près de sa visée (voir [`NOTCH_RANGE`]) : renvoie le
    /// cran d'admission à commander (%, entier) et s'il vient de changer. `current` : cran actuel ;
    /// `k` : MW par cran ; `goal` : visée de cette turbine (MW) ; `floor` : production sous laquelle
    /// la ville ne reçoit plus sa demande (MW, et jamais sous la charge minimale) ; `may_move` : aucune
    /// autre turbine n'est en train de changer de cran ; `up_after` : attente (s de jeu) avant de remonter
    /// vers la visée après une baisse de cran.
    #[allow(clippy::too_many_arguments)]
    fn choose_notch(
        &mut self,
        current: f64,
        mw: f64,
        k: f64,
        goal: f64,
        floor: f64,
        max_opening: f64,
        may_move: bool,
        up_after: f64,
        clock: f64,
        dt: f64,
    ) -> (f64, bool) {
        let n = current;
        if self.notch_lock.is_some_and(|(_, _, until)| clock > until) {
            self.notch_lock = None;
        }
        // Décision seulement sur une production stable (la vanne vient peut-être de bouger).
        let steady = dt > 0.0 && (mw - self.last_mw).abs() <= NOTCH_STEADY_MW_S.max(NOTCH_STEADY_SHARE * k) * dt;
        let below = mw < floor;
        let short = self.notch_short.check(below, clock, NOTCH_SHORT_S);
        let since = clock - self.notch_at;
        let mut want = n;
        if may_move && steady {
            if short {
                // Sous la demande : un cran de plus. Juste après une baisse de cran, sans attendre ;
                // après une hausse, le temps que la production suive la vanne.
                let wait = if self.notch_dir > 0.0 { NOTCH_SETTLE_S } else { NOTCH_SHORT_S };
                if since >= wait && n + 1.0 <= max_opening {
                    want = n + 1.0;
                    // Ce cran ne suffit pas pour cette demande : pas d'aller-retour.
                    self.notch_lock = Some((n, floor, clock + NOTCH_LOCK_S));
                }
            } else if !below && since >= NOTCH_SETTLE_S {
                let err = (mw - goal).abs();
                let gain = NOTCH_GAIN * k;
                // Production du cran du dessous, estimée au plus bas (elle est proportionnelle à l'admission).
                let down = (mw - k).min(if n >= 1.0 { mw * (n - 1.0) / n } else { 0.0 });
                let locked = self.notch_lock.is_some_and(|(low, f, _)| n - 1.0 <= low && floor >= f - 0.05);
                let up = mw + k;
                let reserve = NOTCH_RESERVE_MW.max(NOTCH_RESERVE_SHARE * k);
                if n >= 1.0 && !locked && down >= floor + reserve && (down - goal).abs() < err - gain {
                    want = n - 1.0;
                } else if n + 1.0 <= max_opening && (up - goal).abs() < err - gain && (self.notch_dir > 0.0 || since >= up_after) {
                    want = n + 1.0;
                }
            }
        }
        if want != n {
            self.notch_at = clock;
            self.notch_dir = (want - n).signum();
            self.notch_short.reset();
        }
        self.notch = Some(want);
        (want, want != n)
    }

    /// Reprend une turbine dans l'état où on la trouve (prise en main, remise en service).
    fn adopt(&mut self, coupled: bool, rpm: f64, mw: f64, opening: f64, s: &TurbineSettings) {
        if coupled {
            self.enter_loaded(mw, opening, s);
        } else if rpm > TURNING_RPM {
            self.enter_rolling(rpm, opening, s);
        } else {
            self.step = TurbineStep::Stopped;
        }
        self.last_mw = mw;
    }
}

#[derive(Debug, Default)]
pub struct TurbineLoop {
    units: [Unit; LOOPS],
    /// Vide établi (hystérésis sur les seuils du condenseur).
    vacuum_ok: Option<bool>,
    condenser_lost: DriftWatch,
    last_phase: Phase,
    rearm_seq: u64,
    trip_sent: bool,
    drift: DriftWatch,
    /// Mise à l'arrêt : turbine découplée gardée à sa vitesse pour alimenter la centrale.
    house: Option<usize>,
    /// L'alimentation extérieure a donné du courant pendant cet arrêt : aucune turbine n'a plus à le faire.
    external_ready: bool,
    /// Turbines déchargées et encore couplées pendant la mise à l'arrêt : au joueur d'ouvrir leur disjoncteur.
    to_open: [bool; LOOPS],
    /// Contournement grand ouvert alors que les turbines sont en charge.
    dumping: DriftWatch,
    /// Alternateur découplé qui produit alors que les bancs de résistances n'absorbent rien (ou moins).
    unabsorbed: DriftWatch,
    /// Dernière turbine qui a changé de cran, et jusqu'à quand les autres attendent (une à la fois).
    notch_until: (usize, f64),
    /// Événement « Demande totale » du jeu.
    total: TotalDemand,
    /// Demande proche de ce que peuvent donner les turbines couplées (il faudra une turbine de plus).
    capacity_watch: DriftWatch,
    /// Production visée pour toute la centrale (MW).
    wanted_mw: Option<f64>,
}

impl TurbineLoop {
    /// Prise en main (ESSAI ou AUTO) : chaque turbine est reprise dans l'état où elle est (couplée →
    /// en charge, qui tourne → montée en vitesse, sinon arrêtée). Un réarmement demandé avant n'est pas rejoué.
    pub fn engage(&mut self, plant: &Plant, settings: &Settings) {
        let phase = self.last_phase;
        let vacuum_ok = self.vacuum_ok;
        // L'événement « Demande totale » vu en cours le reste (c'est l'état du jeu, pas du pilote).
        let mut total = std::mem::take(&mut self.total);
        total.engage();
        *self = Self::default();
        self.last_phase = phase;
        self.vacuum_ok = vacuum_ok;
        self.total = total;
        let s = &settings.turbine;
        self.rearm_seq = s.rearm_seq;
        for (i, u) in self.units.iter_mut().enumerate() {
            let l = &plant.loops[i];
            let mw = l.generator_kw.map_or(0.0, |kw| kw / 1000.0);
            u.adopt(l.coupled, l.rpm.unwrap_or(0.0), mw, l.mscv_actual.unwrap_or(0.0), s);
        }
    }

    /// PID de chaque turbine (vitesse, charge, contournement), pour le journal.
    pub fn pids(&self, out: &mut Vec<(String, PidSnapshot)>) {
        for (i, u) in self.units.iter().enumerate() {
            out.push((format!("turbine{}.vitesse", i + 1), u.speed_pid.snapshot()));
            out.push((format!("turbine{}.charge", i + 1), u.power_pid.snapshot()));
            out.push((format!("turbine{}.contournement", i + 1), u.bypass_pid.snapshot()));
        }
    }

    /// Une turbine au moins a été déclenchée et attend le réarmement.
    pub fn tripped(&self) -> bool {
        self.units.iter().any(|u| u.step == TurbineStep::Tripped)
    }

    /// Étape d'une turbine (pour les tests et l'affichage).
    pub fn unit_step(&self, i: usize) -> TurbineStep {
        self.units[i].step
    }

    /// Mise à l'arrêt : turbines déchargées dont le joueur doit ouvrir le disjoncteur.
    pub fn breakers_to_open(&self) -> [bool; LOOPS] {
        self.to_open
    }

    /// Mise à l'arrêt : la turbine `i` est déchargée, il ne manque que l'ouverture de son disjoncteur.
    /// Couper la ligne vers la ville ne le remplace pas : le jeu affiche « déconnecté du réseau », mais la
    /// turbine reste couplée et les barres attendent (partie du 28/12/2026).
    fn ask_to_open(&mut self, i: usize, ctx: &mut Ctx) {
        self.to_open[i] = true;
        let n = i + 1;
        ctx.alert(
            Level::Warning,
            Subsystem::Turbine,
            text!(
                "L'arrêt du cœur attend le disjoncteur de la turbine {n} : ouvre-le. Couper la ligne vers la ville ou un \
                 transformateur ne suffit pas"
            ),
        );
    }

    /// Production visée pour toute la centrale au dernier cycle (MW).
    pub fn wanted_mw(&self) -> Option<f64> {
        self.wanted_mw
    }

    /// Événement « Demande totale » du jeu repéré en cours (le jeu ne dérive plus le surplus).
    pub fn total_demand_seen(&self) -> bool {
        self.total.seen
    }

    /// Consigne de production de la centrale pendant la Demande totale (MW), `None` hors événement.
    pub fn total_demand_setpoint(&self) -> Option<f64> {
        self.total.sp
    }

    /// Événement en cours et maximum visé, pour l'écran ; `None` hors événement.
    pub fn total_demand_gauge(&self) -> Option<TotalDemandGauge> {
        self.total.gauge
    }

    /// Vérification d'un événement peut-être déjà en cours, pour l'écran ; `None` s'il n'y a rien à vérifier.
    pub fn total_demand_check(&self) -> Option<TotalDemandCheck> {
        self.total.check_shown
    }

    pub fn step(&mut self, ctx: &mut Ctx, active: bool, phase: &PhaseInfo, core: Option<CoreProgram>) -> SubsystemReport {
        let settings = ctx.settings;
        let s = &settings.turbine;
        let cs = &settings.condenser;
        let p = ctx.plant;
        let dt = ctx.dt;
        let clock = ctx.clock;
        if phase.phase != Phase::Unknown {
            self.last_phase = phase.phase;
        }
        let ph = self.last_phase;
        let mut rep = SubsystemReport::new(Subsystem::Turbine);
        // Capacité de la centrale lue dans le jeu : les réglages en MW (rampe, perte de charge, Demande
        // totale…) y sont rapportés, la charge minimale part de l'alternateur annoncé.
        let cap = ctx.capacity;
        for (i, u) in self.units.iter_mut().enumerate() {
            u.nominal_k = cap.alternator(i) / 100.0;
        }
        // Puissance des alternateurs couplés (MW), ou d'un alternateur typique : base des vitesses de la
        // centrale entière (Demande totale).
        let fleet_mw = cap.coupled_or_typical_mw();

        // --- Le condenseur, vu des turbines : prêt pour lancer (vide établi, avec l'hystérésis du
        // condenseur), utilisable pour le contournement (vide au-dessus de l'alerte), perdu s'il ne
        // l'est plus depuis un moment.
        let c = &p.condenser;
        let circ = c.circ_active.or(c.circ_switch);
        // Vide établi comme dans le jeu (pression ≤ 0,1 bar), avec la même hystérésis que le condenseur.
        self.vacuum_ok = super::condenser::vacuum_established(c, cs, self.vacuum_ok);
        let cond_ready = self.vacuum_ok == Some(true) && circ != Some(false);
        let cond_bad = c.vacuum.is_none_or(|v| v < cs.vacuum_low_alert)
            || c.pressure.is_some_and(|pr| pr > cs.vacuum_lost_pressure)
            || circ == Some(false);
        let cond_lost = self.condenser_lost.check(cond_bad, clock, CONDENSER_LOST_S);
        // Cœur à refroidir : la vapeur se condense aussi sans vide, sur l'eau de circulation.
        let cooling = ctx.cooling;
        let dump_ok = !cond_bad || (cooling && circ != Some(false));
        // Contournement à fond : une fois les barres enfoncées si une turbine alimente encore les pompes
        // (il lui prendrait sa vapeur, cœur encore allumé).
        let flush = cooling && (core == Some(CoreProgram::Cooldown) || self.house.is_none());
        // La SMSI fait (ou tient) le vide avec la vapeur des GV, qu'elle prend sur la ligne du
        // contournement : il reste ouvert au moins à ce plancher, et tient la pression même sans vide.
        let smsi_floor = super::condenser::smsi_bypass_floor(c, cs);
        let raising = smsi_floor > 0.0 && !dump_ok;

        // --- Ce que la phase demande.
        let stopping = core == Some(CoreProgram::Stop) || matches!(ph, Phase::Lowering | Phase::Shutdown);
        let wants_power = ph == Phase::Power && !stopping;
        // Une turbine déjà lancée ou couplée continue si le cœur repasse un moment sous sa température
        // de puissance (la vapeur prise par les turbines le refroidit) : on ne l'arrête que sur une
        // vraie baisse ou un arrêt. En attendant, la charge est tenue, sans en prendre davantage.
        let keep_running = !stopping && matches!(ph, Phase::Power | Phase::Startup);
        // Pression tenue par le contournement (cœur à refroidir : aucune, il s'ouvre à fond).
        let dump_pressure = s.steam_pressure_max;
        let max_mw = p.max_output_mw.unwrap_or(10_000.0);
        // Consommation de la centrale : le jeu la prend sur la production avant la ville.
        let consumption_max = CONSUMPTION_MAX_MW.max(CONSUMPTION_MAX_SHARE * cap.installed_mw.unwrap_or(0.0));
        let consumption = p.plant_consumption_mw.filter(|c| c.is_finite()).unwrap_or(0.0).clamp_safe(0.0, consumption_max);
        let target_total = if s.follow_demand {
            p.awaited_mw().map(|d| d * (1.0 + s.demand_margin_pct / 100.0) + consumption)
        } else {
            Some(s.target_mw)
        }
        .map(|t| t.clamp_safe(0.0, max_mw));
        let power = p.power_mw();

        // --- Demande totale : repérage de l'événement (même turbines sur OFF, pour l'affichage), puis
        // consigne de la centrale poussée vers la limite, en rampe, tant que cœur, GV et condenseur suivent.
        let base_total = target_total;
        self.total.watch_reload(p.time_stamp, clock);
        let sign = self.total.history.judge(p, consumption, clock);
        self.total.follow_save(&p.valves.saves, &sign, clock);
        self.total.observe(&sign, clock);
        self.total.verify(&sign, power, base_total.unwrap_or(0.0) + TD_CHECK_PCT / 100.0 * fleet_mw);
        self.total.check_shown = self
            .total
            .check
            .filter(|_| s.total_demand != TotalDemandMode::Off)
            .map(|c| TotalDemandCheck { elapsed_s: (clock - c.since).clamp_safe(0.0, TD_CHECK_S), total_s: TD_CHECK_S });
        let td_wanted = match s.total_demand {
            TotalDemandMode::Off => false,
            TotalDemandMode::Auto => self.total.seen,
            TotalDemandMode::Forced => true,
        };
        // Ville qui ne prend rien : même pendant l'événement, tout ce courant userait les alternateurs.
        let td_on = td_wanted && active && wants_power && !p.city_idle;
        let installed = p.max_output_mw.filter(|m| m.is_finite() && *m > 0.0);
        // Chaque alternateur au plus à ce couple (%) : jamais moins que sa puissance nominale.
        let td_torque_cap = s.total_demand_limit_pct.max(100.0);
        // Montée de la Demande totale (MW/s) : en % des alternateurs couplés (1 MW/s pour 400 MW au réglage d'origine).
        let td_rise_mw_s = s.total_demand_rise_pct_s / 100.0 * fleet_mw;
        // Transformateurs (lus dans le jeu) : il les abîme au-delà de 120 % ; la consommation de la centrale
        // ne passe pas par eux. Si son alarme s'allume quand même, elle a raison contre le calcul.
        if td_on {
            let overloaded = p.game_alarms.iter().any(|alarm| is_transformer_overload_alarm(alarm));
            let margin = TD_CEILING_MARGIN_PCT / 100.0 * fleet_mw;
            self.total.watch_transformers(overloaded, power.unwrap_or(0.0) - consumption, margin, cap.transformers_mw(), clock);
        } else {
            self.total.ceiling = None;
        }
        let transfo_cap = cap
            .transformers_mw()
            .map(|mw| mw * settings.grid.transformer_alert_pct.clamp_safe(10.0, 100.0) / 100.0)
            .into_iter()
            .chain(self.total.ceiling.map(|c| c.mw))
            .reduce(f64::min)
            .map(|mw| mw + consumption);
        let installed_limit = installed.map(|m| m * s.total_demand_limit_pct / 100.0);
        let td_limit = installed_limit.unwrap_or(f64::INFINITY).min(transfo_cap.unwrap_or(f64::INFINITY));
        let loaded_now: Vec<usize> =
            (0..LOOPS).filter(|&i| p.loops[i].turbine_installed && self.units[i].step == TurbineStep::Loaded).collect();
        // Ce que les turbines en charge peuvent donner au couple max (plus ce que produisent les autres).
        let others_now: f64 = (0..LOOPS)
            .filter(|&i| p.loops[i].turbine_installed && self.units[i].step != TurbineStep::Loaded)
            .map(|i| p.loops[i].grid_kw() / 1000.0)
            .sum();
        let achievable = others_now
            + loaded_now
                .iter()
                .map(|&i| self.units[i].total_demand_cap(p.loops[i].rpm.unwrap_or(0.0), s.sync_rpm, td_torque_cap))
                .sum::<f64>();
        // Les deux limites, à part : les turbines couplées (au réglage près) et les transformateurs.
        let turbines_mw = achievable.min(installed_limit.unwrap_or(f64::INFINITY));
        let by_transformers = transfo_cap.is_some_and(|mw| mw < turbines_mw);
        self.total.gauge = (self.total.seen && !p.city_idle).then(|| {
            let max = turbines_mw.min(transfo_cap.unwrap_or(f64::INFINITY)).max(base_total.unwrap_or(0.0));
            let max_mw = (td_on && !loaded_now.is_empty()).then_some(max);
            TotalDemandGauge { max_mw, turbines_mw, transformers_mw: transfo_cap }
        });
        // Peut-être un événement déjà en cours : la production est gardée le temps de le vérifier.
        let td_kept = self
            .total
            .check
            .filter(|_| s.total_demand == TotalDemandMode::Auto && active && wants_power && !td_on && !loaded_now.is_empty())
            .map(|c| c.hold.min(td_limit).max(base_total.unwrap_or(0.0)));
        // Ce qui suspend la montée (hold) ou fait baisser la production (back).
        let mut td_hold: Vec<Text> = Vec::new();
        let mut td_back: Vec<Text> = Vec::new();
        if td_on || td_kept.is_some() {
            if let Some(t) = p.core_temp {
                let alarm = settings.safety.alarm_temp;
                let target = ctx.core_target.now;
                if t >= alarm {
                    td_back.push(text!("cœur à {t:.0} °C, au-delà de l'alarme ({alarm:.0} °C)"));
                } else if t >= alarm - TD_ALARM_MARGIN_C {
                    td_hold.push(text!("cœur à {t:.0} °C, près de l'alarme ({alarm:.0} °C)"));
                } else if core.is_some() && t < target - 2.0 * TD_CORE_LAG_C {
                    td_back.push(text!("cœur à {t:.0} °C, {:.0} °C sous sa cible : il ne suit plus", target - t));
                } else if core.is_some() && t < target - TD_CORE_LAG_C {
                    td_hold.push(text!("cœur à {t:.0} °C, {:.0} °C sous sa cible", target - t));
                }
            }
            for &i in &loaded_now {
                let l = &p.loops[i];
                let n = i + 1;
                if let Some(pressure) = l.sg_pressure {
                    if pressure < s.min_steam_pressure {
                        td_back.push(text!("GV {n} à {pressure:.0} bar"));
                    } else if pressure < s.min_steam_pressure + TD_GV_MARGIN_BAR {
                        td_hold.push(text!("GV {n} à {pressure:.0} bar"));
                    }
                }
                if let Some(level) = p.sg_level(i, settings.steam_gen.capacity)
                    && level < settings.steam_gen.low_limit
                {
                    td_hold.push(text!("GV {n} à {level:.0} % d'eau"));
                }
            }
            if cond_bad {
                td_back.push(text!("condenseur sans vide ou sans circulation"));
            } else if let Some(pressure) = c.pressure
                && pressure > 0.5 * (cs.vacuum_ready_pressure + cs.vacuum_lost_pressure)
            {
                td_hold.push(text!("condenseur à {pressure:.2} bar"));
            }
        }
        let mut td_capped = false;
        if td_on && !loaded_now.is_empty() {
            let base = base_total.unwrap_or(0.0);
            let start = power.unwrap_or(0.0).max(base);
            let top = td_limit.max(base);
            let mut sp = self.total.sp.unwrap_or(start);
            if !td_back.is_empty() {
                sp -= 2.0 * td_rise_mw_s * dt;
            } else if td_hold.is_empty() {
                sp = ramp(sp, top, td_rise_mw_s, dt);
            }
            // Jamais loin devant la production (vapeur, GV), ni au-delà de ce que les alternateurs donnent.
            let reach = achievable.max(base);
            td_capped = reach < top - 0.5 && sp >= reach - 0.5;
            sp = sp.min(start + TD_LEAD_PCT / 100.0 * fleet_mw).min(reach).clamp_safe(base, top);
            self.total.sp = Some(sp);
            self.total.unwinding = false;
        } else if self.total.sp.take().is_some() && td_kept.is_none() {
            // Fin de l'événement (ou mode quitté) : la production redescend vite à la visée habituelle.
            self.total.unwinding = true;
            self.total.unwinding_since = clock;
        }
        if self.total.unwinding
            && (power.is_none_or(|pw| pw <= base_total.unwrap_or(0.0) + TD_EXIT_DONE_PCT / 100.0 * fleet_mw)
                || clock - self.total.unwinding_since > 600.0)
        {
            self.total.unwinding = false;
        }
        // Production gardée, sauf si le cœur, un GV ou le condenseur ne suivent plus : elle redescend, et le
        // pilote garde ensuite ce qui en reste.
        let td_kept = if td_back.is_empty() { td_kept } else { None };
        if !td_back.is_empty()
            && let (Some(check), Some(power)) = (&mut self.total.check, power)
        {
            check.hold = check.hold.min(power);
        }
        let target_total = match self.total.sp {
            Some(sp) if td_on => Some(sp),
            _ => td_kept.or(base_total),
        };
        self.wanted_mw = target_total;

        let program = if core == Some(CoreProgram::Stop) && matches!(ph, Phase::Power | Phase::Startup) {
            text!("Mise à l'arrêt du cœur : baisse de charge, puis découplage par toi")
        } else if cooling {
            text!("Refroidissement du cœur : contournement à fond, la vapeur des GV emporte la chaleur au condenseur")
        } else {
            match ph {
                Phase::Shutdown | Phase::Unknown => {
                    text!("Arrêt : admission fermée, le contournement tient la pression des GV si de la vapeur se forme")
                }
                Phase::Startup => {
                    text!("Démarrage : admission fermée, la vapeur part au condenseur par le contournement ; turbines lancées en puissance")
                }
                Phase::Power => text!("Puissance : montée en vitesse, couplage par toi, puis suivi de la demande en rampe"),
                Phase::Lowering => text!("Baisse : charge réduite au minimum, puis découplage par toi"),
            }
        };
        rep.line(text!("Programme"), program);
        let stop_program = matches!(core, Some(CoreProgram::Stop | CoreProgram::Cooldown | CoreProgram::Shutdown));
        let production = if stop_program {
            text!("{} (arrêt : la demande de la ville n'est plus suivie)", show(power, 1, "MW"))
        } else {
            text!(
                "{} (demande du réseau {}{})",
                show(power, 1, "MW"),
                show(p.awaited_mw(), 1, "MW"),
                match target_total {
                    Some(t) if td_on => text!(", visée {t:.0} MW : Demande totale"),
                    Some(t) if td_kept.is_some() => text!(", gardée à {t:.0} MW : Demande totale peut-être en cours"),
                    Some(t) if s.follow_demand && consumption >= 0.05 => text!(
                        ", visée {t:.1} MW = demande + {:.0} % + {consumption:.1} MW pour la centrale",
                        s.demand_margin_pct
                    ),
                    Some(t) if s.follow_demand => text!(", visée {t:.1} MW = demande + {:.0} %", s.demand_margin_pct),
                    Some(t) => text!(", visée {t:.0} MW"),
                    None => Text::default(),
                }
            )
        };
        rep.line(text!("Production"), production);
        if s.total_demand != TotalDemandMode::Off || self.total.seen {
            let installed_text = installed.map_or(text!("puissance installée inconnue"), |m| text!("{m:.0} MW installés"));
            let delivered = (power.unwrap_or(0.0) - consumption).max(0.0);
            let delivered_text = match installed {
                Some(m) if td_on => {
                    let bonus = total_demand_bonus(delivered, m);
                    if bonus > 1.0 {
                        text!(" ; livrés {:.0} % de la puissance installée, prime ×{bonus:.1} sur l'excédent", delivered / m * 100.0)
                    } else {
                        text!(" ; livrés {:.0} % de la puissance installée", delivered / m * 100.0)
                    }
                }
                _ => Text::default(),
            };
            let mut text = if td_on {
                let why = if self.total.from_save && let Some(window) = self.total.planned {
                    let (day, time) = day_and_time(window.end);
                    text!("événement en cours jusqu'au jour {day} à {time} (lu dans ta sauvegarde)")
                } else if self.total.seen && s.total_demand == TotalDemandMode::Auto {
                    text!("événement en cours (repéré : le jeu n'envoie plus le surplus aux bancs de résistances)")
                } else if self.total.seen {
                    text!("forcée, événement en cours")
                } else {
                    text!("forcée")
                };
                let limit_text = match (installed_limit, transfo_cap) {
                    (Some(il), Some(tc)) if tc < il => text!(
                        "{td_limit:.0} MW (transformateurs ; {:.0} % de {installed_text} donneraient {il:.0} MW)",
                        s.total_demand_limit_pct
                    ),
                    (Some(_), _) => text!("{td_limit:.0} MW ({:.0} % de {installed_text})", s.total_demand_limit_pct),
                    (None, Some(_)) => text!("{td_limit:.0} MW (transformateurs ; {installed_text})"),
                    (None, None) => text!("{installed_text}, alternateurs à {td_torque_cap:.0} % de couple au plus"),
                };
                let mut t = match self.total.sp {
                    Some(sp) => text!(
                        "{why} · visée {sp:.0} MW, montée de {td_rise_mw_s:.1} MW/s ({:.2} %/s des alternateurs couplés) jusqu'à \
                         {limit_text}{delivered_text}",
                        s.total_demand_rise_pct_s
                    ),
                    None => text!("{why} · en attente d'une turbine couplée ; limite {limit_text}"),
                };
                if !td_back.is_empty() {
                    t.push(text!(" · production réduite : {}", td_back.joined(", ")));
                } else if !td_hold.is_empty() {
                    t.push(text!(" · montée suspendue : {}", td_hold.joined(", ")));
                } else if td_capped {
                    t.push(text!(" · alternateurs couplés au maximum ({td_torque_cap:.0} % de couple)"));
                } else if self.total.sp.is_some_and(|sp| sp >= td_limit - 0.5) {
                    t.push(text!(" · limite atteinte"));
                }
                t
            } else {
                match (s.total_demand, self.total.seen) {
                    (TotalDemandMode::Off, _) => text!("événement repéré, mais réglé sur Non : la production suit la demande"),
                    (_, true) if !active => text!("événement repéré ; turbines sur OFF : le pilote ne pousse pas la production"),
                    (TotalDemandMode::Forced, _) if !active => text!("forcée ; turbines sur OFF : le pilote ne pousse pas la production"),
                    (_, true) | (TotalDemandMode::Forced, _) => {
                        text!("en attente de la puissance (cœur à sa température, ni arrêt ni baisse en cours)")
                    }
                    (TotalDemandMode::Auto, false) if self.total.check_shown.is_some() => {
                        let elapsed = self.total.check_shown.map_or(0.0, |c| c.elapsed_s);
                        text!(
                            "événement peut-être déjà en cours : vérification ({elapsed:.0} s sur {TD_CHECK_S:.0} s de jeu), le surplus \
                             ne part pas aux bancs de résistances"
                        )
                    }
                    (TotalDemandMode::Auto, false) if self.total.planned.is_some() => {
                        let window = self.total.planned.unwrap_or(EventWindow { start: 0.0, end: 0.0 });
                        let ((day, time), (last_day, last_time)) = (day_and_time(window.start), day_and_time(window.end));
                        text!("prévue du jour {day} à {time} au jour {last_day} à {last_time} (lu dans ta sauvegarde)")
                    }
                    (TotalDemandMode::Auto, false) => match &sign {
                        EventSign::Blind(reason) => text!("en veille, repérage impossible pour l'instant : {reason}"),
                        _ => text!("en veille : le pilote guette l'événement (surplus au-delà de la demande que le jeu n'enverrait plus \
                              aux bancs de résistances), puis produit au maximum"),
                    },
                }
            };
            if self.total.unwinding {
                text.push(text!(" · baisse rapide ({:.0} MW/s) vers la visée habituelle", TD_EXIT_PCT_S / 100.0 * fleet_mw));
            }
            if let Some((note, until, level)) = &self.total.note {
                if clock <= *until {
                    // Lu dans la sauvegarde : la ligne le dit déjà.
                    if !self.total.from_save {
                        text.push(text!(" · {note}"));
                    }
                    ctx.alerts.push(super::Alert {
                        level: *level,
                        subsystem: Subsystem::Turbine,
                        message: text!("Demande totale : {note}"),
                    });
                } else {
                    self.total.note = None;
                }
            }
            rep.line(text!("Demande totale"), text);
        }
        if td_on && let Some(sp) = self.total.sp {
            ctx.alerts.push(super::Alert {
                level: Level::Info,
                subsystem: Subsystem::Turbine,
                message: if by_transformers {
                    text!(
                        "Demande totale en cours : production poussée vers {td_limit:.0} MW, le maximum des transformateurs (les \
                         turbines couplées pourraient donner {turbines_mw:.0} MW)"
                    )
                } else {
                    text!(
                        "Demande totale en cours : production poussée vers {td_limit:.0} MW (visée {sp:.0} MW), réglable sur la carte des turbines"
                    )
                },
            });
        }
        // Pas si la ville demande déjà plus : la production suit alors la demande (voir l'alerte du poste).
        if let Some(ceiling) = self.total.ceiling
            && ceiling.mw + consumption > base_total.unwrap_or(0.0)
        {
            ctx.alerts.push(super::Alert {
                level: Level::Warning,
                subsystem: Subsystem::Turbine,
                message: text!(
                    "Alarme de surcharge des transformateurs pendant la Demande totale : production limitée à {:.0} MW vers le \
                     réseau. Un transformateur est peut-être débranché, en construction ou abîmé",
                    ceiling.mw
                ),
            });
        }
        // Forcée alors que le jeu dérive le surplus comme d'habitude : pas d'événement en cours.
        let forced_normal = matches!(sign, EventSign::Normal { .. }) && td_on && !self.total.seen;
        if self.total.forced_normal.check(forced_normal, clock, 10.0)
            && let EventSign::Normal { surplus } = &sign
        {
            ctx.alerts.push(super::Alert {
                level: Level::Warning,
                subsystem: Subsystem::Turbine,
                message: text!(
                    "Demande totale forcée, mais le jeu envoie {surplus:.0} MW de surplus aux bancs de résistances : l'événement \
                     n'est pas en cours (ils chauffent, et la ville reçoit ce qu'ils ne prennent pas). Repasse sur Auto ou Non"
                ),
            });
        }
        let condenser_text = if cond_ready {
            text!("prêt pour la vapeur (vide établi, circulation en marche)")
        } else if circ == Some(false) {
            text!("pas prêt : pompe de circulation arrêtée")
        } else if raising {
            text!(
                "pas prêt : {}, vide en cours avec la vapeur des GV (SMSI, prise sur le contournement) ; turbines lancées une \
                 fois le vide établi ({:.2} bar)",
                show(c.pressure, 3, "bar"),
                cs.vacuum_ready_pressure
            )
        } else {
            text!(
                "pas prêt : {} (turbines lancées une fois le vide établi, {:.2} bar)",
                show(c.pressure, 3, "bar"),
                cs.vacuum_ready_pressure
            )
        };
        rep.line(text!("Condenseur"), condenser_text);

        let breaker_text = |open: Option<bool>| match open {
            Some(true) => text!("disjoncteur ouvert"),
            Some(false) => text!("disjoncteur fermé"),
            None => text!("disjoncteur ?"),
        };
        let any_installed = p.loops.iter().any(|l| l.turbine_installed);

        self.to_open = [false; LOOPS];
        if !active {
            for (i, l) in p.loops.iter().enumerate() {
                if !l.turbine_installed {
                    continue;
                }
                // Turbines sur OFF : le joueur les décharge lui-même, le cœur attend quand même leur disjoncteur.
                // Le jeu, dans son arrêt automatique, les découple sous 5 % d'admission.
                let light = l.mscv_actual.is_some_and(|x| x <= UNLOADED_OPENING)
                    || l.generator_kw.is_some_and(|kw| kw / 1000.0 <= self.units[i].min_load(s) + UNLOADED_MARGIN);
                if core == Some(CoreProgram::Stop) && l.coupled && light {
                    self.ask_to_open(i, ctx);
                }
                rep.line(
                    text!("Turbine {}", i + 1),
                    text!(
                        "{} · {} · admission {} · contournement {} · {}",
                        show_rpm(l.rpm),
                        show(l.generator_kw.map(|kw| kw / 1000.0), 1, "MW"),
                        show(l.mscv_actual, 1, "%"),
                        show(l.bypass_actual, 0, "%"),
                        breaker_text(l.breaker_open)
                    ),
                );
            }
            rep.state = LoopState::Manual;
            return rep;
        }

        // --- Réarmement demandé par le joueur après un déclenchement.
        if s.rearm_seq != self.rearm_seq {
            self.rearm_seq = s.rearm_seq;
            if self.tripped() {
                for u in &mut self.units {
                    if u.step == TurbineStep::Tripped {
                        u.step = TurbineStep::Stopped;
                        u.note = Some((text!("réarmée"), clock + NOTE_S));
                    }
                }
            }
            self.trip_sent = false;
        }

        // --- Bancs de résistances : ce qu'un alternateur découplé peut leur envoyer (MW, partagé entre les
        // turbines découplées qui tournent). Le jeu ne lance pas une turbine sans capacité ; ici non plus.
        let resistor_cap = p.resistor_capacity_mw.map(|c| c.max(0.0));
        let res_share = s.resistor_share_pct / 100.0;
        let spinning_before = (0..LOOPS)
            .filter(|&i| {
                p.loops[i].turbine_installed
                    && matches!(self.units[i].step, TurbineStep::Rolling | TurbineStep::Synchronizing)
                    && p.loops[i].rpm.is_some_and(|r| r > TURNING_RPM)
            })
            .count();
        // Turbines déjà en montée ou à la synchro (même pas encore lancées) : celles qui se lancent ce
        // cycle-ci comptent aussi.
        let mut rolling_now = (0..LOOPS)
            .filter(|&i| p.loops[i].turbine_installed && matches!(self.units[i].step, TurbineStep::Rolling | TurbineStep::Synchronizing))
            .count();
        // Turbines prêtes à se lancer qui attendent les bancs de résistances.
        let mut no_banks: Vec<usize> = Vec::new();
        let mut one_at_a_time: Vec<usize> = Vec::new();

        // Mise à l'arrêt, plus aucune turbine couplée : une turbine découplée peut garder sa vitesse pour
        // alimenter la centrale. Une fois le cœur arrêté, celle qui le fait continue tant qu'elle a de
        // la vapeur. Son surplus part aux bancs de résistances : il en faut. Inutile dès que l'alimentation
        // extérieure donne du courant : le jeu ne la sollicite que branchée, et elle suffit seule.
        if !stop_program || p.supply.on_backup() == Some(true) {
            self.external_ready = false;
        } else if p.supply.on_external() {
            self.external_ready = true;
        }
        let house_ok = (matches!(core, Some(CoreProgram::Stop | CoreProgram::Cooldown))
            || (core == Some(CoreProgram::Shutdown) && self.house.is_some()))
            && !p.any_coupled()
            && !self.external_ready
            && !cond_lost
            && resistor_cap.is_none_or(|cap| cap >= 1.0);
        if !house_ok {
            self.house = None;
        }

        // --- Transitions de chaque turbine.
        for i in 0..LOOPS {
            let l = &p.loops[i];
            if !l.turbine_installed {
                continue;
            }
            let u = &mut self.units[i];
            let rpm = l.rpm.unwrap_or(0.0);
            let mw = l.generator_kw.map_or(0.0, |kw| kw / 1000.0);
            let opening = l.mscv_actual.or(u.last_out).unwrap_or(0.0);
            // Case cochée par le joueur, et circuit en service (pompes allumées, GV sous pression…).
            let in_service = s.in_service.get(i).copied().unwrap_or(true) && l.in_service;
            let pressure_roll = l.sg_pressure.is_some_and(|x| x >= s.roll_pressure);
            let pressure_hold = l.sg_pressure.is_some_and(|x| x >= s.min_steam_pressure);
            // Alimente la centrale pendant l'arrêt : une seule, lancée, avec assez de vapeur.
            let house_rpm = if self.house == Some(i) { 0.5 * s.sync_rpm } else { s.sync_rpm - SYNC_ZONE_RPM };
            let feeds = house_ok
                && in_service
                && self.house.is_none_or(|h| h == i)
                && rpm >= house_rpm
                && l.sg_pressure.is_some_and(|x| x >= HOUSE_MIN_BAR);
            if self.house == Some(i) && !feeds {
                self.house = None;
            }
            if !in_service {
                u.step = TurbineStep::Player;
                u.last_mw = mw;
                continue;
            }
            if u.step == TurbineStep::Player {
                u.adopt(l.coupled, rpm, mw, opening, s);
            }
            match u.step {
                TurbineStep::Tripped | TurbineStep::Player => {}
                TurbineStep::Stopped => {
                    if l.coupled {
                        u.enter_loaded(mw, opening, s);
                    } else if wants_power && !l.retiring && cond_ready && pressure_roll {
                        // Courant de l'alternateur découplé : il faut des bancs de résistances pour le
                        // prendre. Assez pour cette turbine en plus des autres déjà lancées, sinon une
                        // à la fois (au moins le couple plancher près de la synchro).
                        let floor_mw = u.k() * TORQUE_FLOOR;
                        match resistor_cap {
                            Some(cap) if cap < 1.0 => no_banks.push(i + 1),
                            Some(cap) if rolling_now > 0 && cap * res_share / ((rolling_now + 1) as f64) < floor_mw => {
                                one_at_a_time.push(i + 1)
                            }
                            _ => {
                                u.enter_rolling(rpm, 0.0, s);
                                rolling_now += 1;
                            }
                        }
                    }
                }
                TurbineStep::Rolling | TurbineStep::Synchronizing => {
                    if l.coupled {
                        u.enter_loaded(mw, opening, s);
                        u.note = Some((text!("couplée par toi : prise de charge"), clock + NOTE_S));
                    } else if (!keep_running || l.retiring || cond_lost || !pressure_hold) && !feeds {
                        u.step = TurbineStep::Stopped;
                    } else if (rpm - s.sync_rpm).abs() <= s.sync_band {
                        // Dans le jeu, une turbine découplée plafonne à sa vitesse max : elle peut
                        // arriver à la synchro avant la rampe, qui s'arrête alors là.
                        u.step = TurbineStep::Synchronizing;
                        u.speed_sp = s.sync_rpm;
                    } else if u.step == TurbineStep::Synchronizing && (rpm - s.sync_rpm).abs() > 3.0 * s.sync_band {
                        u.step = TurbineStep::Rolling;
                    }
                }
                TurbineStep::Loaded | TurbineStep::Unloading => {
                    if !l.coupled {
                        let retained =
                            feeds || (u.step == TurbineStep::Loaded && keep_running && !l.retiring && !cond_lost && pressure_hold);
                        // Admission de tenue : celle qui donne ≈ HOLD_TORQUE de couple (le couple suit
                        // à peu près l'admission), pour rester à la vitesse de synchro sans s'emballer.
                        // Découplée, son courant part aux bancs de résistances : moins s'ils sont petits.
                        let hold_torque = match resistor_cap {
                            Some(cap) => {
                                let k = u.k().max(0.1);
                                (cap * res_share / (spinning_before + 1) as f64 / k).clamp_safe(TORQUE_FLOOR, HOLD_TORQUE)
                            }
                            None => HOLD_TORQUE,
                        };
                        let hold = match l.torque {
                            Some(t) if retained && t > 1.0 => (opening * hold_torque / t).min(s.roll_max_opening),
                            _ => 0.0,
                        };
                        let was_loaded = u.last_mw > u.min_load(s) + LOAD_REJECTION_TORQUE * u.k();
                        if was_loaded {
                            // Perte de charge : la vapeur que prenait la turbine part au contournement.
                            u.bypass_kick = u.last_out.map(|o| (o - hold).max(0.0));
                            u.note = Some((text!("découplée en charge ({:.0} MW) : admission refermée", u.last_mw), clock + NOTE_S));
                        }
                        if retained {
                            // Retenue à la vitesse de synchro, prête pour un nouveau couplage.
                            u.enter_rolling(rpm, hold, s);
                        } else {
                            u.step = TurbineStep::Stopped;
                        }
                    } else if u.step == TurbineStep::Loaded && (!keep_running || l.retiring || cond_lost) {
                        u.step = TurbineStep::Unloading;
                    } else if u.step == TurbineStep::Unloading && wants_power && !l.retiring && !cond_lost {
                        u.step = TurbineStep::Loaded;
                    }
                }
            }
            if feeds && matches!(u.step, TurbineStep::Rolling | TurbineStep::Synchronizing) {
                self.house = Some(i);
            }
        }
        let house = self.house;

        let turbines_list = |list: &[usize]| {
            let names: Vec<Text> = list.iter().map(|n| Text::raw(n.to_string())).collect();
            let names = names.joined(", ");
            if list.len() > 1 { text!("turbines {names}") } else { text!("turbine {names}") }
        };
        let mut roll_waits: Vec<Text> = Vec::new();
        if !no_banks.is_empty() {
            roll_waits.push(text!(
                "{} : bancs de résistances à {:.0} MW, branche-les (interrupteur principal et bancs, barres en place) : \
                 découplée, une turbine y envoie son courant, il n'a pas d'autre sortie",
                turbines_list(&no_banks),
                resistor_cap.unwrap_or(0.0)
            ));
        }
        if !one_at_a_time.is_empty() {
            roll_waits.push(text!(
                "{} : attend le couplage de celle déjà lancée (bancs de résistances à {:.0} MW, pas assez pour deux \
                 montées à la fois)",
                turbines_list(&one_at_a_time),
                resistor_cap.unwrap_or(0.0)
            ));
        }

        // --- Commandes.
        let td_unwinding = self.total.unwinding;
        let n_loaded = self.units.iter().filter(|u| u.step == TurbineStep::Loaded).count();
        let n_coupled = self.units.iter().filter(|u| matches!(u.step, TurbineStep::Loaded | TurbineStep::Unloading)).count();
        // Ce que produisent déjà les turbines qui ne suivent pas la demande (laissées au joueur, ou en
        // baisse avant découplage) : les turbines en charge se partagent le reste.
        let others_mw: f64 = (0..LOOPS)
            .filter(|&i| p.loops[i].turbine_installed && self.units[i].step != TurbineStep::Loaded)
            .map(|i| p.loops[i].grid_kw() / 1000.0)
            .sum();
        let share = target_total.map(|t| (t - others_mw).max(0.0) / n_loaded.max(1) as f64);
        // Plancher de la production : la demande plus la consommation de la centrale (la ville reçoit
        // au moins sa demande). Sélecteur de cran : chaque turbine en charge vise ce qui reste à
        // produire une fois comptées les autres.
        let floor_total = if s.follow_demand { p.awaited_mw().map(|d| (d + consumption).clamp_safe(0.0, max_mw)) } else { None };
        let loaded_mw: f64 = (0..LOOPS)
            .filter(|&i| p.loops[i].turbine_installed && self.units[i].step == TurbineStep::Loaded)
            .map(|i| p.loops[i].grid_kw() / 1000.0)
            .sum();
        // Marge de l'alerte de dérive : un cran de chaque turbine au cran près.
        let mut notch_slack = 0.0;
        let mut notch_lines: Vec<Text> = Vec::new();
        let mut actions: Vec<Text> = Vec::new();
        let mut blocked = Vec::new();
        let mut at_max = false;
        let mut held = false;
        let mut trip_now: Option<(usize, f64)> = None;
        let mut bypass_text = Vec::new();
        let mut yielding = Vec::new();
        let mut below_min: Option<f64> = None;
        // Turbines découplées qui tournent : leur courant se partage les bancs de résistances.
        let n_spinning = (0..LOOPS)
            .filter(|&i| {
                p.loops[i].turbine_installed
                    && matches!(self.units[i].step, TurbineStep::Rolling | TurbineStep::Synchronizing)
                    && p.loops[i].rpm.is_some_and(|r| r > TURNING_RPM)
            })
            .count();
        let mut unabsorbed: Vec<(usize, f64)> = Vec::new();
        let mut unloaded: Vec<usize> = Vec::new();
        for i in 0..LOOPS {
            let l = &p.loops[i];
            if !l.turbine_installed {
                continue;
            }
            let n = i + 1;
            let u = &mut self.units[i];
            let rpm = l.rpm.unwrap_or(0.0);
            let mw = l.generator_kw.map_or(0.0, |kw| kw / 1000.0);
            let step = u.step;
            if step != TurbineStep::Unloading {
                u.unloaded = false;
            }
            let mut detail = Text::default();
            // Découplé, son courant ne va que dans les bancs de résistances.
            if !l.coupled && mw > UNABSORBED_FREE_MW {
                unabsorbed.push((n, mw));
            }

            if step != TurbineStep::Player {
                let mut out = match step {
                    TurbineStep::Stopped | TurbineStep::Tripped | TurbineStep::Player => 0.0,
                    TurbineStep::Rolling | TurbineStep::Synchronizing => {
                        let remaining = (s.sync_rpm - u.speed_sp).abs();
                        let rate = (remaining / APPROACH_TAU_S).clamp_safe(APPROACH_MIN_RATE, s.roll_rate);
                        // Jamais loin devant la turbine : son couple est plafonné, elle peut accélérer
                        // moins vite que la rampe.
                        let sp = ramp(u.speed_sp, s.sync_rpm, rate, dt);
                        u.speed_sp = if sp > u.speed_sp { sp.min((rpm + ROLL_LEAD_RPM).max(u.speed_sp)) } else { sp };
                        u.speed_pid.configure(s.roll_gains.compensated(ctx.factors.turbines[i]), 0.0, s.roll_max_opening, None, None);
                        let previous = u.speed_pid.output();
                        let raw = rate_limited(&mut u.speed_pid, u.speed_sp, rpm, dt, s.roll_valve_rate, f64::INFINITY);
                        // MW par % de couple à la vitesse de synchro, mesuré aussi découplée (le jeu
                        // calcule ses kW disjoncteur ouvert), couple stable (sinon la vapeur qui passe
                        // limite les kW) : sert à tenir la puissance sous la capacité des bancs de résistances.
                        let steady = l.torque.is_some_and(|t| u.last_torque.is_some_and(|last| (t - last).abs() <= TORQUE_STEADY_RATE * dt));
                        if let Some(t) = l.torque
                            && steady
                            && t >= TORQUE_FLOOR
                            && rpm >= 500.0
                            && mw > 0.0
                        {
                            let k = mw / (t * rpm / s.sync_rpm);
                            u.mw_per_torque = Some(u.mw_per_torque.map_or(k, |old| old + (k - old) * dt / (30.0 + dt)));
                        }
                        u.learn_valve_step(l.mscv_actual, l.torque, rpm, mw, dt, s.sync_rpm);
                        // Encadrée par le couple : jamais sous le seuil du jeu (elle ralentirait d'un
                        // coup), jamais au-dessus du couple max de montée (découplée, son courant ne va
                        // que dans les bancs de résistances), plus bas encore près de la synchro (le
                        // couplage prendrait trop de charge).
                        let roll_max = s.roll_torque_max.max(TORQUE_FLOOR + 1.0);
                        let mut ceiling = if rpm >= s.sync_rpm - SYNC_ZONE_RPM { SYNC_TORQUE_MAX.min(roll_max) } else { roll_max };
                        // Bancs de résistances de capacité connue : une part de leur capacité (80 % par
                        // défaut, comme l'autopilote du jeu) pour les turbines découplées, sans
                        // descendre sous le plancher.
                        let allowed = resistor_cap
                            .filter(|_| !l.coupled && rpm > TURNING_RPM)
                            .map(|cap| cap * res_share / n_spinning.max(1) as f64);
                        if let Some(allowed) = allowed {
                            let per_torque = u.k() * (rpm / s.sync_rpm).max(0.05);
                            ceiling = ceiling.min(allowed / per_torque).max(TORQUE_FLOOR);
                        }
                        let (mut out, mut limit) = if rpm <= s.overspeed_rpm {
                            torque_guard(raw, previous, l.torque, ceiling, s.roll_valve_rate, s.roll_max_opening, dt)
                        } else {
                            (raw, None)
                        };
                        // Puissance mesurée de l'alternateur découplé, tenue sous sa part des bancs :
                        // pas d'ouverture si un cran d'admission de plus la ferait dépasser, ouverture
                        // lente au-delà de la moitié (le couple suit la vanne avec ≈ 10 s de retard),
                        // fermeture au-delà. Jamais sous le plancher de couple (elle ralentirait).
                        if let (Some(allowed), Some(prev)) = (allowed, previous)
                            && rpm <= s.overspeed_rpm
                            && l.torque.is_none_or(|t| t >= TORQUE_FLOOR)
                        {
                            let step_mw = u.valve_step_mw(l.mscv_actual, rpm, mw, s.sync_rpm).unwrap_or(0.0);
                            if mw > allowed {
                                let rate = if mw > allowed + step_mw.max(1.0) { s.roll_valve_rate.max(POWER_CLOSE_RATE) } else { POWER_CLOSE_RATE };
                                if out > prev - rate * dt {
                                    out = (prev - rate * dt).max(0.0);
                                    limit = Some(TorqueLimit::Power);
                                }
                            } else if mw + step_mw > allowed {
                                if out > prev {
                                    out = prev;
                                    limit = Some(TorqueLimit::Power);
                                }
                            } else if mw > 0.5 * allowed && out > prev + dt / POWER_SETTLE_S {
                                out = prev + dt / POWER_SETTLE_S;
                            }
                        }
                        if out != raw {
                            u.speed_pid.track(out);
                        }
                        detail = text!(" (vitesse visée {:.0} tr/min{})", u.speed_sp, torque_text(l.torque, limit));
                        // Vitesse qui ne bouge plus loin de la synchro, rampe finie : la turbine est à sa
                        // vitesse max (3 060 + le réglage du synchroscope), le pilote n'y peut rien.
                        if u.steady.1.is_nan() || (rpm - u.steady.0).abs() > STEADY_RPM {
                            u.steady = (rpm, clock);
                        }
                        if u.speed_sp >= s.sync_rpm - s.sync_band
                            && clock - u.steady.1 >= STEADY_S
                            && (rpm - s.sync_rpm).abs() > s.sync_band
                            && house != Some(i)
                            && l.torque.is_some_and(|t| t >= GAME_TORQUE_MIN)
                        {
                            actions.push(text!("régler la vitesse de la turbine {n} au synchroscope ({rpm:.0} tr/min)"));
                            ctx.alerts.push(super::Alert {
                                level: Level::Info,
                                subsystem: Subsystem::Turbine,
                                message: text!(
                                    "Turbine {n} plafonnée à {rpm:.0} tr/min : amène-la à {:.0} avec le réglage de vitesse du \
                                     synchroscope, puis couple-la",
                                    s.sync_rpm
                                ),
                            });
                        }
                        out
                    }
                    TurbineStep::Loaded | TurbineStep::Unloading => {
                        let fast = step == TurbineStep::Unloading && cond_lost;
                        // Fin de la Demande totale : le surplus repart aux bancs, la production redescend vite.
                        let factor = if fast {
                            FAST_UNLOAD
                        } else if td_unwinding && step == TurbineStep::Loaded {
                            (TD_EXIT_PCT_S / s.ramp_pct_s.max(0.01)).max(1.0)
                        } else {
                            1.0
                        };
                        // MW par % de couple (alternateur couplé) : donne la charge minimale et le maximum.
                        if let Some(t) = l.torque
                            && l.coupled
                            && dt > 0.0
                        {
                            u.learn_torque(l.mscv_actual, t, mw, clock);
                        }
                        u.learn_valve_step(l.mscv_actual, l.torque, rpm, mw, dt, s.sync_rpm);
                        let min_load = u.min_load(s);
                        if step == TurbineStep::Loaded && share.is_some_and(|sh| sh < min_load - 1.0) {
                            below_min = Some(below_min.map_or(min_load, |m: f64| m.max(min_load)));
                        }
                        // Demande totale : jamais plus que l'alternateur ne donne au couple max réglé.
                        let td_cap = (td_on && step == TurbineStep::Loaded)
                            .then(|| u.total_demand_cap(rpm, s.sync_rpm, td_torque_cap).max(min_load));
                        let target = if step == TurbineStep::Loaded && !wants_power {
                            // Cœur repassé sous sa température de puissance : charge tenue.
                            held = true;
                            share.unwrap_or(u.load_sp).min(u.load_sp).max(min_load)
                        } else if step == TurbineStep::Loaded {
                            share.unwrap_or(u.load_sp).max(min_load).min(td_cap.unwrap_or(f64::INFINITY))
                        } else {
                            min_load
                        };
                        // Rampe de charge en % de l'alternateur de cette turbine par seconde (2 MW/s pour
                        // 400 MW au réglage d'origine) : une centrale plus grosse suit la demande aussi vite.
                        let rate = s.ramp_pct_s / 100.0 * cap.alternator(i) * factor;
                        u.load_sp = ramp(u.load_sp, target, rate, dt);
                        u.power_pid.configure(s.power_gains.compensated(ctx.factors.turbines[i]), 0.0, s.max_opening, None, None);
                        let previous = u.power_pid.output();
                        let mut out = rate_limited(&mut u.power_pid, u.load_sp, mw, dt, s.rate, s.rate * factor);
                        // Près de la visée : vannes du jeu au % près, la production ne prend que des
                        // crans. Le pilote choisit le cran (le plus proche de la visée qui reste au-dessus
                        // de la demande), le PID le suit sans battre entre deux.
                        let mut notch_text: Option<Text> = None;
                        let rest = loaded_mw - mw;
                        let goal = target_total.map_or(target, |t| (t - others_mw - rest).max(min_load)).min(td_cap.unwrap_or(f64::INFINITY));
                        let floor = floor_total.map_or(min_load, |f| (f - others_mw - rest).max(min_load));
                        let step_mw = u.valve_step_mw(l.mscv_actual, rpm, mw, s.sync_rpm).filter(|k| *k >= 0.5);
                        // Demande totale : la visée est un plafond (limite réglée, transformateurs, couple
                        // max) ; un demi-cran plus bas, le cran le plus proche reste dessous.
                        let goal = match (td_cap, step_mw) {
                            (Some(_), Some(k)) => (goal - 0.5 * k).max(min_load),
                            _ => goal,
                        };
                        let selecting = match (previous, step_mw) {
                            (Some(_), Some(k)) if step == TurbineStep::Loaded && wants_power && l.torque.is_none_or(|t| t >= TORQUE_FLOOR) => {
                                let gap = (goal - mw).abs();
                                if u.notch.is_some() { gap <= NOTCH_EXIT * k } else { gap <= NOTCH_RANGE * k && (u.load_sp - target).abs() < 0.5 }
                            }
                            _ => false,
                        };
                        if selecting && let (Some(prev), Some(k)) = (previous, step_mw) {
                            // Cran du jeu : la vanne commandée arrondie à l'entier (au pair en cas d'égalité).
                            let current = u.notch.unwrap_or_else(|| prev.round_ties_even()).clamp_safe(0.0, s.max_opening);
                            let may_move = self.notch_until.0 == i || clock >= self.notch_until.1;
                            let up_after = if td_cap.is_some() { TD_NOTCH_UP_S } else { 0.0 };
                            let (notch, moved) = u.choose_notch(current, mw, k, goal, floor, s.max_opening, may_move, up_after, clock, dt);
                            if moved {
                                self.notch_until = (i, clock + NOTCH_SETTLE_S);
                            }
                            out = notch;
                            u.power_pid.track(notch);
                            notch_slack += k;
                            let ok = mw >= floor;
                            notch_text = Some(if !ok {
                                text!(", cran de {notch:.0} % : sous la demande, un cran de plus dans un instant")
                            } else if td_cap.is_some() {
                                text!(", cran de {notch:.0} % (≈ {k:.1} MW par cran) : le plus haut sous la visée de la Demande totale")
                            } else if floor_total.is_some() {
                                text!(", cran de {notch:.0} % (≈ {k:.1} MW par cran) : le plus juste au-dessus de la demande")
                            } else {
                                text!(", cran de {notch:.0} % (≈ {k:.1} MW par cran) : le plus proche de la consigne")
                            });
                            if ok && floor_total.is_some() && mw > goal + 0.5 {
                                notch_lines.push(text!(
                                    "turbine {n} : {mw:.1} MW au cran de {notch:.0} % ; le cran du dessous (≈ {:.1} MW) passerait \
                                     sous la demande, le surplus part aux bancs de résistances",
                                    (mw - k).max(0.0)
                                ));
                            }
                        } else {
                            u.notch = None;
                        }
                        // Jamais sous le couple qui tient l'alternateur au réseau ; pendant la Demande totale,
                        // jamais au-dessus du couple max réglé.
                        let ceiling = if td_cap.is_some() { td_torque_cap } else { f64::INFINITY };
                        let (guarded, limit) = torque_guard(out, previous, l.torque, ceiling, s.rate, s.max_opening, dt);
                        u.at_cap = td_cap.is_some() && l.torque.is_some_and(|t| t >= td_torque_cap - TD_AT_CAP_BAND);
                        if guarded != out {
                            out = guarded;
                            u.power_pid.track(out);
                        }
                        // Pression trop basse dans le GV : il manque de vapeur, on n'ouvre pas davantage.
                        if let (Some(pressure), Some(prev)) = (l.sg_pressure, previous)
                            && limit.is_none()
                            && pressure < s.min_steam_pressure
                            && out > prev
                        {
                            out = prev;
                            u.power_pid.track(prev);
                            if u.notch.is_some() {
                                u.notch = Some(prev.round_ties_even());
                            }
                            blocked.push(text!("turbine {n} (GV à {pressure:.0} bar)"));
                        }
                        if out >= s.max_opening - 0.5 && mw < u.load_sp - SHORT_AT_MAX_MW * cap.scale(i) {
                            at_max = true;
                        }
                        detail = text!(
                            " (consigne {:.0} MW{}{})",
                            if u.notch.is_some() { goal } else { u.load_sp },
                            torque_text(l.torque, limit),
                            match &notch_text {
                                Some(text) if limit.is_none() => text.clone(),
                                _ => Text::default(),
                            }
                        );
                        let at_floor = u.load_sp <= min_load + 0.5 && l.torque.is_some_and(|t| t <= UNLOADED_TORQUE);
                        // Une fois déchargée, elle le reste : sa charge oscille d'un cran de vanne autour du
                        // minimum, et la demande de découplage ne doit pas clignoter avec elle.
                        u.unloaded |= step == TurbineStep::Unloading && (mw <= min_load + UNLOADED_MARGIN || at_floor);
                        if u.unloaded {
                            actions.push(text!("découpler la turbine {n}"));
                            if core == Some(CoreProgram::Stop) {
                                unloaded.push(i);
                            } else {
                                ctx.alerts.push(super::Alert {
                                    level: Level::Info,
                                    subsystem: Subsystem::Turbine,
                                    message: text!(
                                        "Turbine {n} déchargée ({mw:.0} MW) : ouvre son disjoncteur pour la découpler du réseau"
                                    ),
                                });
                            }
                        }
                        out
                    }
                };

                // Survitesse d'une turbine découplée : admission fermée d'un coup.
                if !l.coupled && rpm > s.overspeed_rpm {
                    out = 0.0;
                    u.speed_pid.track(0.0);
                    ctx.alerts.push(super::Alert {
                        level: Level::Warning,
                        subsystem: Subsystem::Turbine,
                        message: text!("Turbine {n} en survitesse ({rpm:.0} tr/min) : admission fermée"),
                    });
                }
                if rpm > s.trip_rpm {
                    if s.trip_enabled && !self.trip_sent {
                        trip_now = Some((n, rpm));
                    } else if self.trip_sent {
                        ctx.alerts.push(super::Alert {
                            level: Level::Critical,
                            subsystem: Subsystem::Turbine,
                            message: text!("Turbine {n} à {rpm:.0} tr/min malgré le déclenchement : vérifie-la dans le jeu"),
                        });
                    }
                }
                u.last_out = Some(out);
                // Turbine améliorée : pas minimal plus fin d'autant (même finesse en MW).
                let step_size = if matches!(step, TurbineStep::Rolling | TurbineStep::Synchronizing) { STEP_SPEED } else { STEP_LOAD }
                    / ctx.factors.turbines[i].max(1.0);
                ctx.out.number(Subsystem::Turbine, &mscv_var(i), out, step_size, clock);

                // Admission ouverte mais aucune production : alternateur pas vraiment couplé ?
                let silent = l.breaker_open == Some(false) && mw <= 1.0 && out > 20.0;
                if u.no_output.check(silent, clock, 30.0) {
                    ctx.alerts.push(super::Alert {
                        level: Level::Warning,
                        subsystem: Subsystem::Turbine,
                        message: text!("Turbine {n} : admission ouverte mais aucune production"),
                    });
                }

                // --- Contournement : le jeu le sert avant la turbine. Une turbine qui tourne et manque de
                // vapeur alors qu'il est ouvert : son plafond baisse jusqu'à ce qu'elle reprenne.
                let uses_steam = matches!(
                    step,
                    TurbineStep::Rolling | TurbineStep::Synchronizing | TurbineStep::Loaded | TurbineStep::Unloading
                );
                let max_allowed = if matches!(step, TurbineStep::Rolling | TurbineStep::Synchronizing) {
                    s.roll_max_opening
                } else {
                    s.max_opening
                };
                if step != TurbineStep::Loaded {
                    u.at_cap = false;
                }
                // Au couple max réglé (Demande totale), une turbine sous sa consigne ne manque pas de vapeur.
                let short_at_max =
                    step == TurbineStep::Loaded && !u.at_cap && out >= s.max_opening - 0.5 && mw < u.load_sp - SHORT_AT_MAX_MW * cap.scale(i);
                // En charge, production en dessous de sa consigne avec l'admission bien ouverte : le
                // contournement lui prend sa vapeur (avec un plancher de couple à 4 %, le couple seul ne
                // le dit plus : turbine à 4 % de couple et 67 % d'admission pour 21 MW visés).
                // Production qui monte encore (le PID suit une rampe de la consigne) : elle a sa vapeur. Au
                // cran près, c'est le sélecteur de cran qui juge (la production peut rester un demi-cran
                // sous une consigne fixe).
                let short_loaded = step == TurbineStep::Loaded
                    && !u.at_cap
                    && u.notch.is_none()
                    && out >= STARVED_OPENING
                    && mw < u.load_sp - SHORT_MW.max(SHORT_PCT / 100.0 * u.load_sp)
                    && mw <= u.last_mw + SHORT_RISING_MW_S * dt;
                // Une turbine qui tourne réagit vite (sous 2 % de couple, elle perd ≈ 60 tr/min par
                // seconde) ; une turbine qui se lance laisse au couple le temps de suivre l'admission.
                let turning = rpm > TURNING_RPM;
                let starving = uses_steam
                    && l.bypass_actual.is_some_and(|b| b > 1.0)
                    && (l.torque.is_some_and(|t| {
                        let low = if turning { TORQUE_FLOOR } else { GAME_TORQUE_MIN };
                        t < low && out >= STARVED_OPENING.min(max_allowed - 0.5) || t < TORQUE_FLOOR && out >= max_allowed - 0.5
                    }) || short_at_max
                        || short_loaded);
                // Sous le seuil du jeu (la turbine ralentit) ou admission au maximum : le contournement cède
                // vite ; entre le seuil du jeu et le plancher (elle accélère encore), il cède doucement, pour
                // ne pas lui rendre d'un coup bien plus de vapeur qu'il n'en faut.
                let hard = l.torque.is_some_and(|t| t < REOPEN_TORQUE) || short_at_max || out >= max_allowed - 0.5;
                if starving {
                    u.starved_at = clock;
                }
                let gv_high = l.sg_pressure.is_some_and(|pressure| pressure >= dump_pressure + GV_HIGH_BAR);
                let margin = match l.torque {
                    None => true,
                    Some(t) if t >= TORQUE_FLOOR + BYPASS_RETURN_MARGIN => true,
                    Some(t) => !l.coupled && t >= TORQUE_FLOOR && out < max_allowed - 5.0,
                };
                if !uses_steam {
                    u.starved.reset();
                    u.bypass_ceiling = 100.0;
                } else if u.starved.check(starving, clock, if turning { STARVED_TURNING_S } else { STARVED_S }) {
                    // Sous l'ouverture réelle d'emblée (la vanne du jeu est lente), puis de plus en plus bas.
                    let actual = l.bypass_actual.unwrap_or(TURNING_BYPASS_MAX);
                    let (yield_step, yield_rate) = if hard { (BYPASS_YIELD_STEP, BYPASS_YIELD_RATE) } else { (0.0, BYPASS_YIELD_SOFT_RATE) };
                    u.bypass_ceiling =
                        (u.bypass_ceiling.min(actual - yield_step) - yield_rate * dt).clamp(0.0, TURNING_BYPASS_MAX);
                } else if clock - u.starved_at >= BYPASS_RETURN_DELAY_S
                    && margin
                    && !(step == TurbineStep::Loaded && out >= s.max_opening - 5.0)
                {
                    u.bypass_ceiling = (u.bypass_ceiling + BYPASS_RETURN_RATE * dt).min(TURNING_BYPASS_MAX);
                }
                if uses_steam {
                    // Une turbine qui tourne passe avant le contournement, même GV haut : ouvrir davantage
                    // ne ferait pas baisser le GV (sa sortie est au plafond), seulement tomber la turbine.
                    u.bypass_ceiling = u.bypass_ceiling.min(TURNING_BYPASS_MAX);
                }
                // Turbine couplée : le contournement lui laisse d'avance la place de son admission (sortie
                // du GV plafonnée, contournement servi en premier), sans attendre qu'elle manque de vapeur.
                let room = if matches!(step, TurbineStep::Loaded | TurbineStep::Unloading) {
                    (100.0 - out.ceil() - BYPASS_HEADROOM).max(0.0)
                } else {
                    100.0
                };
                let bypass_ceiling = u.bypass_ceiling.min(room);
                if bypass_ceiling < TURNING_BYPASS_MAX - 0.5 {
                    yielding.push(text!("{bypass_ceiling:.0} % au plus pour la turbine {n}"));
                }
                if gv_high && uses_steam && !cooling && !ctx.adapts_steam() {
                    ctx.alerts.push(super::Alert {
                        level: Level::Info,
                        subsystem: Subsystem::Turbine,
                        message: text!(
                            "GV {n} à {:.0} bar, au-dessus des {dump_pressure:.0} bar du contournement : le cœur fait plus de \
                             vapeur que le GV ne peut en sortir, c'est sa température qui fixe la pression du GV. La \
                             turbine {n} garde sa vapeur (contournement à {:.0} % au plus) ; baisse la température cible du \
                             cœur pour des GV plus bas (l'évent du GV reste la soupape)",
                            l.sg_pressure.unwrap_or(0.0),
                            bypass_ceiling
                        ),
                    });
                }

                // --- Contournement : tient la pression du GV, si le condenseur peut prendre la vapeur,
                // ou si la SMSI fait le vide avec sa vapeur (plancher pour la SMSI).
                if s.bypass_control {
                    if let Some(pressure) = l.sg_pressure {
                        let pid = &mut u.bypass_pid;
                        pid.configure(s.bypass_gains, 0.0, bypass_ceiling, None, None);
                        if !u.bypass_ready {
                            pid.reset(l.bypass_actual.unwrap_or(0.0));
                            u.bypass_ready = true;
                        }
                        let b = if dump_ok && flush {
                            // À fond, à la vitesse de la vanne ; le PID suit pour reprendre de là ensuite.
                            u.bypass_kick = None;
                            let open = (pid.output().unwrap_or(0.0) + BYPASS_RATE * dt).min(bypass_ceiling);
                            pid.track(open);
                            open
                        } else if dump_ok || raising {
                            if dump_ok && let Some(kick) = u.bypass_kick.take() {
                                pid.reset(kick.max(pid.output().unwrap_or(0.0)));
                            }
                            // Effet inverse : le contournement s'ouvre quand la pression dépasse la consigne.
                            let regulated = rate_limited(pid, -dump_pressure, -pressure, dt, BYPASS_RATE, BYPASS_RATE);
                            // Plancher pour la SMSI, sous le plafond laissé à une turbine qui manque de vapeur.
                            regulated.max(smsi_floor.min(bypass_ceiling))
                        } else {
                            u.bypass_kick = None;
                            pid.reset(0.0);
                            if pressure > dump_pressure {
                                ctx.alerts.push(super::Alert {
                                    level: Level::Warning,
                                    subsystem: Subsystem::Turbine,
                                    message: text!(
                                        "GV {n} à {pressure:.0} bar : contournement fermé car le condenseur n'a pas son vide \
                                         (les évents des GV s'ouvriront en surpression)"
                                    ),
                                });
                            }
                            0.0
                        };
                        ctx.out.number(Subsystem::Turbine, &bypass_var(i), b, STEP_BYPASS, clock);
                        bypass_text.push(text!("{b:.0} %"));
                    }
                } else {
                    u.bypass_ready = false;
                }
            }

            // Au joueur de coupler.
            if step == TurbineStep::Synchronizing && (rpm - s.sync_rpm).abs() <= s.sync_band && house != Some(i) {
                let message = if p.city_idle {
                    actions.push(text!("demander le démarrage à la ville avant de coupler la turbine {n}"));
                    text!(
                        "Turbine {n} à {rpm:.0} tr/min, prête à coupler, mais la ville n'attend pas de courant : demande-lui le \
                         démarrage si ce n'est pas fait, et couple à l'heure qu'elle annonce"
                    )
                } else {
                    actions.push(text!("coupler la turbine {n}"));
                    text!(
                        "Turbine {n} à {rpm:.0} tr/min, prête à coupler : amène le synchroscope en haut, puis ferme son disjoncteur"
                    )
                };
                ctx.alerts.push(super::Alert { level: Level::Info, subsystem: Subsystem::Turbine, message });
            }
            if let Some((text, until)) = &u.note {
                if clock <= *until {
                    detail.push(text!(" · {text}"));
                    if text.starts_with("découplée en charge") {
                        ctx.alerts.push(super::Alert {
                            level: Level::Warning,
                            subsystem: Subsystem::Turbine,
                            message: text!("Turbine {n} {text}, vapeur envoyée au contournement"),
                        });
                    }
                } else {
                    u.note = None;
                }
            }
            u.last_mw = mw;
            let label = if step == TurbineStep::Player && !l.in_service {
                text!("circuit pas en service")
            } else if step == TurbineStep::Loaded && td_on {
                text!("couplée, Demande totale : produit au maximum")
            } else if house == Some(i) {
                text!("découplée, garde sa vitesse pour donner du courant aux pompes pendant l'arrêt")
            } else {
                step.label()
            };
            rep.line(
                text!("Turbine {n}"),
                text!(
                    "{}{detail} · {} · {} · admission {} · contournement {} · {}",
                    label,
                    show_rpm(l.rpm),
                    show(l.generator_kw.map(|kw| kw / 1000.0), 1, "MW"),
                    show(l.mscv_actual, 1, "%"),
                    show(l.bypass_actual, 0, "%"),
                    breaker_text(l.breaker_open)
                ),
            );
        }

        for i in unloaded {
            self.ask_to_open(i, ctx);
        }

        // --- Déclenchement des turbines, en dernier recours.
        if let Some((n, rpm)) = trip_now {
            ctx.out.press(Subsystem::Turbine, TRIP_VAR, clock);
            self.trip_sent = true;
            for u in &mut self.units {
                if u.step != TurbineStep::Player {
                    u.step = TurbineStep::Tripped;
                }
            }
            ctx.alerts.push(super::Alert {
                level: Level::Critical,
                subsystem: Subsystem::Turbine,
                message: text!("Turbine {n} à {rpm:.0} tr/min : turbines déclenchées (STEAM_TURBINE_TRIP)"),
            });
        }

        if trip_now.is_none() && self.tripped() {
            ctx.alerts.push(super::Alert {
                level: Level::Critical,
                subsystem: Subsystem::Turbine,
                message: text!("Turbines déclenchées (survitesse) : vérifie-les dans le jeu, puis réarme-les sur la carte des turbines"),
            });
        }
        if !actions.is_empty() {
            rep.line(text!("À toi"), actions.joined(" ; "));
        }
        if s.bypass_control {
            let turbines_first = (0..LOOPS).any(|i| {
                p.loops[i].turbine_installed
                    && matches!(
                        self.units[i].step,
                        TurbineStep::Rolling | TurbineStep::Synchronizing | TurbineStep::Loaded | TurbineStep::Unloading
                    )
            });
            let mut smsi_text = if smsi_floor > 0.0 {
                text!(" · au moins {smsi_floor:.0} % pour la SMSI (elle prend sa vapeur sur le contournement)")
            } else {
                Text::default()
            };
            if turbines_first {
                smsi_text.push(text!(
                    " · {TURNING_BYPASS_MAX:.0} % au plus quand la turbine de son GV tourne : elle passe avant"
                ));
            }
            rep.line(
                text!("Contournement"),
                if raising {
                    text!(
                        "ouvert pour la SMSI pendant que le condenseur fait son vide (au moins {smsi_floor:.0} %, GV tenus sous {dump_pressure:.0} bar) : {}",
                        bypass_text.joined(", ")
                    )
                } else if dump_ok {
                    if flush {
                        text!("à fond pour refroidir le cœur : {}", bypass_text.joined(", "))
                    } else {
                        text!("tient les GV sous {:.0} bar : {}{smsi_text}", s.steam_pressure_max, bypass_text.joined(", "))
                    }
                } else {
                    text!("fermé : le condenseur n'a pas son vide")
                },
            );
            if !yielding.is_empty() {
                rep.line(
                    text!("Vapeur aux turbines"),
                    text!(
                        "contournement limité ({}) : dans le jeu il se sert avant la turbine, il lui laisse sa vapeur",
                        yielding.joined(", ")
                    ),
                );
            }
        } else {
            rep.line(text!("Contournement"), text!("laissé au joueur"));
        }
        // --- Courant des alternateurs découplés : seulement les bancs de résistances pour le prendre.
        let spinning_mw: f64 = unabsorbed.iter().map(|(_, mw)| mw).sum();
        if !unabsorbed.is_empty() {
            let list: Vec<Text> = unabsorbed.iter().map(|(n, mw)| text!("turbine {n} : {mw:.0} MW")).collect();
            let capacity = match resistor_cap {
                Some(c) => text!(
                    "capacité annoncée par le jeu : {c:.0} MW, le pilote en vise {:.0} % au plus, soit {:.0} MW par turbine découplée",
                    s.resistor_share_pct,
                    c * res_share / n_spinning.max(1) as f64
                ),
                None => text!("capacité inconnue"),
            };
            rep.line(
                text!("Courant à vide"),
                text!(
                    "{} vers les bancs de résistances ({capacity}) ; couple de montée entre {TORQUE_FLOOR:.0} et {:.0} %",
                    list.joined(", "),
                    s.roll_torque_max.max(TORQUE_FLOOR + 1.0)
                ),
            );
        }
        // Bancs de résistances trop petits pour le couple plancher près de la synchro : la turbine produira
        // quand même ce minimum (en dessous, elle ralentirait).
        if let Some(cap) = resistor_cap
            && cap >= 1.0
            && n_spinning > 0
        {
            let k = (0..LOOPS)
                .filter(|&i| matches!(self.units[i].step, TurbineStep::Rolling | TurbineStep::Synchronizing))
                .map(|i| self.units[i].k())
                .fold(0.0, f64::max);
            let floor_mw = k * TORQUE_FLOOR;
            let allowed = cap * res_share / n_spinning as f64;
            if allowed < floor_mw {
                ctx.alerts.push(super::Alert {
                    level: Level::Warning,
                    subsystem: Subsystem::Turbine,
                    message: text!(
                        "Bancs de résistances petits ({cap:.0} MW) : près de la synchro, une turbine découplée produit au \
                         moins {floor_mw:.0} MW (couple plancher {TORQUE_FLOOR:.0} %, en dessous elle ralentirait). Ajoute ou \
                         répare des barres de résistance, ou couple vite"
                    ),
                });
            }
        }
        if !roll_waits.is_empty() {
            rep.line(text!("Lancement en attente"), roll_waits.joined(" ; "));
            if resistor_cap.is_some_and(|c| c < 1.0) {
                ctx.alerts.push(super::Alert {
                    level: Level::Warning,
                    subsystem: Subsystem::Turbine,
                    message: text!("Bancs de résistances à 0 MW : turbines pas lancées. Branche les bancs (interrupteur principal et \
                              bancs, barres de résistance en place et pas grillées) : une turbine découplée y envoie son courant"),
                });
            }
        }
        let over = match p.resistor_capacity_mw {
            Some(c) => spinning_mw > c.max(0.0) + UNABSORBED_ALERT_MW,
            None => false,
        };
        if self.unabsorbed.check(over, clock, UNABSORBED_ALERT_S) {
            let capacity = p.resistor_capacity_mw.unwrap_or(0.0);
            let message = if capacity <= 0.5 {
                text!(
                    "Alternateur découplé : {spinning_mw:.0} MW sans sortie, le jeu annonce 0 MW de capacité pour les bancs \
                     de résistances. Ce courant use l'alternateur : branche les bancs (interrupteur principal et bancs, \
                     barres de résistance en place et pas grillées)"
                )
            } else {
                text!(
                    "Alternateurs découplés : {spinning_mw:.0} MW pour {capacity:.0} MW de capacité des bancs de résistances : \
                     ils chauffent, et le reste use l'alternateur"
                )
            };
            ctx.alerts.push(super::Alert { level: Level::Warning, subsystem: Subsystem::Turbine, message });
        }
        if held {
            rep.line(text!("Charge tenue"), text!("le cœur est repassé sous sa température de puissance : pas de charge en plus en attendant"));
        }
        if let Some(min_load) = below_min {
            let several = if n_loaded > 1 {
                text!(" ; avec {n_loaded} turbines couplées, ces minimums s'ajoutent : tu peux en découpler une")
            } else {
                Text::default()
            };
            rep.line(
                text!("Charge minimale"),
                text!(
                    "la demande est sous la charge minimale d'une turbine ({min_load:.0} MW, {TORQUE_FLOOR:.0} % de couple, le \
                     double du minimum du jeu) : elle tient ce minimum, l'excédent part aux bancs de résistances{several}"
                ),
            );
        }

        // --- Capacité de la centrale face à la demande : au fil de la partie, la ville demande de plus en
        // plus. Ce que peuvent donner les turbines couplées : leur alternateur à 100 % de couple (mesuré
        // couplé, sinon annoncé par le jeu).
        let coupled_units: Vec<usize> = (0..LOOPS)
            .filter(|&i| p.loops[i].turbine_installed && matches!(self.units[i].step, TurbineStep::Loaded | TurbineStep::Unloading))
            .collect();
        let coupled_max: f64 = coupled_units.iter().map(|&i| self.units[i].k() * 100.0).sum();
        let need = if s.follow_demand { p.awaited_mw().map(|d| d + consumption) } else { Some(s.target_mw) };
        let mut capacity_text = cap.summary();
        if coupled_max > 0.0 {
            capacity_text.push(text!(" · les turbines couplées donnent au plus ≈ {coupled_max:.0} MW (100 % de couple)"));
        }
        rep.line(text!("Capacité"), capacity_text);
        let near = !td_on && coupled_max > 0.0 && need.is_some_and(|n| n > CAPACITY_NEAR_PCT / 100.0 * coupled_max);
        if self.capacity_watch.check(near, clock, CAPACITY_ALERT_S)
            && let Some(need) = need
        {
            let over = need > coupled_max;
            // Ce qui peut donner plus : une turbine lancée à coupler, un circuit à mettre en service, une
            // turbine laissée au joueur ; sinon, la centrale est à sa puissance installée.
            let mut next: Vec<Text> = Vec::new();
            for i in 0..LOOPS {
                let l = &p.loops[i];
                if !l.turbine_installed || coupled_units.contains(&i) {
                    continue;
                }
                let n = i + 1;
                match self.units[i].step {
                    TurbineStep::Rolling | TurbineStep::Synchronizing => next.push(text!("couple la turbine {n} quand elle est à la synchro")),
                    TurbineStep::Player if l.held => next.push(text!("remets en service le circuit {n}, en maintenance")),
                    TurbineStep::Player if !l.in_service => next.push(text!(
                        "mets en service le circuit {n} (allume ses pompes primaire et secondaire) : le pilote lancera sa turbine"
                    )),
                    TurbineStep::Player => next.push(text!("coche la turbine {n} sous « Turbines en service », ou conduis-la toi-même")),
                    TurbineStep::Tripped => next.push(text!("réarme la turbine {n}")),
                    _ => next.push(text!("la turbine {n} attend pour se lancer (voir « Lancement en attente » et l'état de la carte)")),
                }
            }
            let what = if !next.is_empty() {
                next.joined(" ; ")
            } else {
                match cap.installed_mw {
                    Some(installed) => text!(
                        "toutes les turbines installées sont couplées ({installed:.0} MW installés) : il faudra une turbine de plus, ou \
                         améliorer les alternateurs"
                    ),
                    None => text!("toutes les turbines installées sont couplées : il faudra une turbine de plus, ou améliorer les alternateurs"),
                }
            };
            ctx.alerts.push(super::Alert {
                level: if over { Level::Warning } else { Level::Info },
                subsystem: Subsystem::Turbine,
                message: if over {
                    text!(
                        "Demande ({need:.0} MW avec la consommation de la centrale) au-delà de ce que donnent les turbines couplées \
                         (≈ {coupled_max:.0} MW) : {what}"
                    )
                } else {
                    text!(
                        "Demande ({need:.0} MW avec la consommation de la centrale) à plus de {CAPACITY_NEAR_PCT:.0} % de ce que donnent \
                         les turbines couplées (≈ {coupled_max:.0} MW) : {what}"
                    )
                },
            });
        }
        if !notch_lines.is_empty() {
            rep.line(text!("Au cran près"), notch_lines.joined(" ; "));
        }
        if !blocked.is_empty() {
            rep.line(text!("Admission bloquée"), text!("{} : sous {:.0} bar, il manque de vapeur", blocked.joined(", "), s.min_steam_pressure));
        }

        // --- Alertes de production.
        if p.city_idle && s.follow_demand && n_loaded > 0 {
            ctx.alerts.push(super::Alert {
                level: Level::Info,
                subsystem: Subsystem::Turbine,
                message: text!(
                    "La ville n'attend pas de courant : les turbines couplées restent à leur charge minimale, et ce qu'elles \
                     produisent part aux bancs de résistances"
                ),
            });
        }
        if n_coupled > 0
            && let Some(power) = power
        {
            let sp: f64 = self
                .units
                .iter()
                .filter(|u| matches!(u.step, TurbineStep::Loaded | TurbineStep::Unloading))
                .map(|u| u.load_sp)
                .sum();
            let tolerance = (sp.abs() * s.drift_alert_pct / 100.0).max(DRIFT_MIN_MW * cap.typical_scale()) + notch_slack;
            if self.drift.check((power - sp).abs() > tolerance, clock, 60.0) {
                ctx.alerts.push(super::Alert {
                    level: Level::Warning,
                    subsystem: Subsystem::Turbine,
                    message: text!("Production loin de la consigne : {power:.0} MW pour {sp:.0} MW"),
                });
            }
        } else {
            self.drift.reset();
        }
        // Vapeur envoyée au condenseur en production : le cœur fait plus de vapeur que les turbines
        // n'en prennent (c'est de l'énergie perdue). Rien à dire si le pilote s'en occupe déjà
        // ([`super::core_target`], [`super::pump_speed`]) : il garde exprès une réserve.
        let dump_open = (0..LOOPS)
            .filter(|&i| p.loops[i].turbine_installed && self.units[i].step == TurbineStep::Loaded)
            .filter_map(|i| p.loops[i].bypass_actual)
            .fold(0.0_f64, f64::max);
        let handled = ctx.adapts_steam() && !td_on;
        if self.dumping.check(s.bypass_control && n_loaded > 0 && dump_open > DUMPING_PCT && !handled, clock, DUMPING_S) {
            ctx.alerts.push(super::Alert {
                level: Level::Info,
                subsystem: Subsystem::Turbine,
                message: if td_on && by_transformers {
                    text!(
                        "Contournement ouvert à {dump_open:.0} % pendant la Demande totale : les transformateurs sont à leur \
                         maximum, le reste de la vapeur part au condenseur (un transformateur de plus, ou amélioré, \
                         laisserait produire davantage)"
                    )
                } else if td_on {
                    text!(
                        "Contournement ouvert à {dump_open:.0} % pendant la Demande totale : les turbines couplées sont à \
                         leur maximum, le reste de la vapeur part au condenseur (une turbine de plus en produirait davantage)"
                    )
                } else {
                    text!(
                    "Contournement ouvert à {dump_open:.0} % en production : de la vapeur part au condenseur au lieu des \
                     turbines, les GV en font plus que la demande. Pour que le pilote s'en occupe : pompes primaires sur AUTO \
                     avec « Vitesse automatique » cochée, ou cœur sur AUTO avec le profil « Éco »"
                    )
                },
            });
        }
        // (Le pilote monte lui-même la température jusqu'au maximum réglé, et la vitesse des pompes primaires.)
        let rising = ctx.core_target.adapting && ctx.core_target.goal < settings.plan().core_max || ctx.pump_speeds.can_rise.contains(&true);
        if at_max && !rising {
            ctx.alerts.push(super::Alert {
                level: Level::Info,
                subsystem: Subsystem::Turbine,
                message: text!("Admission vapeur au maximum : pas assez de vapeur (monte la température du cœur ou la puissance du réacteur)"),
            });
        }

        // --- État de la carte.
        let steps: Vec<TurbineStep> =
            (0..LOOPS).filter(|&i| p.loops[i].turbine_installed).map(|i| self.units[i].step).collect();
        let running = steps.iter().any(|st| {
            matches!(st, TurbineStep::Rolling | TurbineStep::Synchronizing | TurbineStep::Loaded | TurbineStep::Unloading)
        });
        rep.state = if self.tripped() {
            LoopState::Forced(text!("turbines déclenchées (survitesse) : réarme-les sur cette carte une fois vérifiées"))
        } else if !any_installed {
            LoopState::Waiting(text!("aucune turbine installée"))
        } else if !actions.is_empty() {
            LoopState::Waiting(text!("à toi : {}", actions.joined(", ")))
        } else if running {
            LoopState::Active
        } else if steps.iter().all(|st| *st == TurbineStep::Player) {
            if p.loops.iter().any(|l| l.turbine_installed && l.in_service) {
                LoopState::Waiting(text!("toutes les turbines sont laissées au joueur"))
            } else {
                LoopState::Waiting(text!("aucun circuit en service"))
            }
        } else if !wants_power {
            LoopState::Waiting(text!("{} : turbines arrêtées jusqu'à la puissance (cœur à sa température)", ph.label()))
        } else if !cond_ready {
            LoopState::Waiting(text!("condenseur pas prêt : le vide doit être fait avant d'admettre la vapeur"))
        } else if !p.loops.iter().any(|l| l.turbine_installed && l.in_service && l.sg_pressure.is_some_and(|x| x >= s.roll_pressure)) {
            LoopState::Waiting(text!("pression des GV sous {:.0} bar : pas encore assez de vapeur", s.roll_pressure))
        } else if !roll_waits.is_empty() {
            LoopState::Waiting(roll_waits.joined(" ; "))
        } else {
            LoopState::Active
        };
        rep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximum_de_la_turbine_juste_malgre_le_couple_fige() {
        // Journal de l'auteur du 30/12/2026, un aller-retour de 183 s de jeu pendant la Demande totale : heure,
        // admission (%), couple (%), production (MW). À 52 % d'admission le couple exact est de 93,3 %, à 55 % de
        // 98,7 % ; entre les deux, le jeu le garde figé.
        const LOG: &[(f64, f64, f64, f64)] = &[
            (0.0, 52.0, 95.8, 328.4), (1.0, 52.0, 95.6, 328.4), (2.0, 52.0, 95.3, 328.4), (3.0, 52.0, 95.1, 328.4),
            (4.0, 52.0, 94.9, 328.4), (5.0, 52.0, 94.7, 328.3), (6.0, 52.0, 94.5, 328.4), (7.0, 52.0, 94.3, 328.4),
            (8.0, 52.0, 94.1, 328.4), (9.0, 53.0, 93.9, 328.4), (10.0, 53.0, 93.7, 334.7), (11.0, 53.0, 93.5, 334.7),
            (12.0, 53.0, 93.3, 334.6), (25.0, 54.0, 93.2, 334.7), (25.0, 54.0, 93.2, 341.0), (39.0, 55.0, 93.2, 341.0),
            (39.0, 55.0, 93.8, 347.3), (41.0, 55.0, 94.2, 347.3), (41.0, 55.0, 94.7, 347.3), (42.0, 55.0, 95.1, 347.3),
            (43.0, 55.0, 95.4, 347.3), (44.0, 55.0, 95.7, 347.3), (45.0, 55.0, 96.0, 347.3), (46.0, 55.0, 96.3, 347.3),
            (48.0, 55.0, 96.5, 347.3), (48.0, 55.0, 96.7, 347.3), (50.0, 55.0, 96.9, 347.3), (50.0, 55.0, 97.1, 347.3),
            (52.0, 55.0, 97.3, 347.3), (52.0, 55.0, 97.5, 347.3), (54.0, 55.0, 97.7, 347.3), (54.0, 55.0, 97.9, 347.3),
            (55.0, 55.0, 98.1, 347.3), (57.0, 55.0, 98.3, 347.3), (57.0, 55.0, 98.5, 347.3), (86.0, 54.0, 98.6, 347.3),
            (87.0, 54.0, 98.6, 341.0), (132.0, 53.0, 98.6, 341.1), (133.0, 53.0, 98.6, 334.8), (180.0, 52.0, 98.6, 334.9),
            (180.0, 52.0, 98.1, 328.4), (181.0, 52.0, 97.6, 328.5), (182.0, 52.0, 97.2, 328.5),
        ];
        let mut unit = Unit { nominal_k: 4.0, ..Unit::default() };
        let (mut low, mut high) = (f64::INFINITY, 0.0_f64);
        for second in 0..183 * 4 {
            let t = f64::from(second % 183);
            let &(_, opening, torque, mw) = LOG.iter().rev().find(|row| row.0 <= t).unwrap();
            unit.learn_torque(Some(opening), torque, mw, f64::from(second));
            if second >= 183 {
                let max = unit.total_demand_cap(3060.0, 3060.0, 100.0);
                (low, high) = (low.min(max), high.max(max));
            }
        }
        assert!(low > 349.0 && high < 355.0, "maximum estimé de {low:.1} à {high:.1} MW");
    }

    #[test]
    fn pause_pendant_la_montee_en_vitesse_sans_plantage() {
        // Plantage du 17/12 : admission en butée (20 %), jeu en pause (dt nul), baisse sans limite
        // (vitesse infinie) : infini × 0 = NaN, puis `clamp(NaN, 20)` arrêtait la télémétrie.
        let mut pid = Pid::new(PidGains::new(0.1, 0.002, 0.0), 0.0, 20.0);
        pid.reset(20.0);
        assert_eq!(rate_limited(&mut pid, 3057.0, 3037.0, 0.1, 1.0, f64::INFINITY), 20.0);
        assert_eq!(rate_limited(&mut pid, 3057.0, 3037.0, 0.0, 1.0, f64::INFINITY), 20.0);
        assert_eq!(rate_limited(&mut pid, 3057.0, 3037.0, 0.0, 1.0, f64::INFINITY), 20.0);
        // Hors pause, rien ne change : baisse sans limite, hausse à 1 %/s au plus.
        let down = rate_limited(&mut pid, 0.0, 3037.0, 0.1, 1.0, f64::INFINITY);
        assert_eq!(down, 0.0);
        let up = rate_limited(&mut pid, 10_000.0, 0.0, 1.0, 1.0, f64::INFINITY);
        assert!(up > 0.0 && up <= down + 1.0 + 1e-9, "{up}");
    }
}
