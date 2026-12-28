//! Télémétrie : dialogue avec le serveur web du jeu.
//!
//! - [`client`] : requêtes HTTP (`WEBSERVER_BATCH_GET`, `WEBSERVER_LIST_VARIABLES`), connexion gardée ouverte ;
//! - [`poller`] : threads de lecture (toutes les variables, 10 fois par seconde à ×1, plus souvent
//!   en ×2 / ×3), d'envoi des commandes (POST) et de relecture des vannes ;
//! - [`bench`] : mesure de la liaison (`--mesure`) ;
//! - [`state`] : dernières valeurs et santé de la liaison, côté interface ;
//! - [`values`] : typage des valeurs et lecture du JSON ;
//! - [`saves`] : sauvegardes du jeu, lues pour l'événement « Demande totale » ;
//! - [`export`] : enregistrement des réponses brutes dans `data/` ;
//! - [`journal`] : journal complet de chaque partie (toutes les variables, état du pilote, commandes),
//!   écrit dans son propre thread, compressé ; [`logbook`] : tableurs `coeur.csv` et `commandes.csv`.
//!
//! Aucune commande n'est envoyée tant qu'aucun sous-système n'est en AUTO, ni en mode essai.

pub mod bench;
pub mod client;
pub mod export;
pub mod journal;
pub mod logbook;
pub mod poller;
pub mod saves;
pub mod state;
pub mod values;

pub use client::GameClient;
pub use journal::{JournalMonitor, JournalStatus};
pub use poller::{Poller, PollerCommand};
pub use state::{LinkStatus, TelemetryState};
pub use values::{Value, group_of};
