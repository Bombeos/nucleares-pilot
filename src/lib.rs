//! Nucleares Pilot : tableau de bord et pilote automatique pour le jeu Nucleares.
//!
//! Architecture :
//! - [`config`]    : adresse du jeu, cadence, options de la ligne de commande ;
//! - [`telemetry`] : client HTTP, thread de lecture et de commande, état des variables, export dans `data/` ;
//! - [`pid`]       : régulateur PID générique ;
//! - [`control`]   : automatismes par sous-système (réacteur, bore, primaire, pressuriseur, GV,
//!   turbines, condenseur, sécurités), chacun avec son interrupteur AUTO / MANUEL ;
//! - [`sim`]       : faux jeu (modèle simplifié de centrale) pour tester sans risque ;
//! - [`update`]    : mise à jour en un clic (code changé → compilation → redémarrage) ;
//! - [`lang`]      : langues de l'écran ;
//! - [`ui`]        : fenêtre egui.

pub mod config;
pub mod control;
pub mod lang;
pub mod pid;
pub mod sim;
pub mod telemetry;
pub mod ui;
pub mod update;
