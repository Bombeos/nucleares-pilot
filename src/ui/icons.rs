//! Pictogrammes de l'écran : police Phosphor Icons (licence MIT), réduite à ceux-ci. À écrire avec
//! `theme::icon`.

use crate::control::Subsystem;

pub const ATOM: &str = "\u{e5e4}";
pub const FAN: &str = "\u{e9f2}";
pub const WAVES: &str = "\u{e6de}";
pub const SNOWFLAKE: &str = "\u{e5aa}";
pub const LIGHTNING: &str = "\u{e2de}";
pub const FLASK: &str = "\u{e79e}";
pub const GAUGE: &str = "\u{e628}";
pub const SHIELD_CHECK: &str = "\u{e40c}";
pub const ARROWS_CLOCKWISE: &str = "\u{e094}";
pub const SQUARES_FOUR: &str = "\u{e464}";
pub const LIST_DASHES: &str = "\u{e2f4}";
pub const TABLE: &str = "\u{e476}";
pub const GEAR_SIX: &str = "\u{e272}";
pub const PAUSE: &str = "\u{e39e}";
pub const PLAY: &str = "\u{e3d0}";
pub const WARNING: &str = "\u{e4e0}";
pub const INFO: &str = "\u{e2ce}";
pub const CHECK_CIRCLE: &str = "\u{e184}";
pub const X_CIRCLE: &str = "\u{e4f8}";
/// Absent de la police réduite : dessiné par [`super::widgets::wrench`].
pub const WRENCH: &str = "\u{e5d4}";

/// Pictogramme d'un élément de la centrale.
pub fn of(sub: Subsystem) -> &'static str {
    match sub {
        Subsystem::Rods => ATOM,
        Subsystem::Turbine => FAN,
        Subsystem::SteamGen => WAVES,
        Subsystem::Condenser => SNOWFLAKE,
        Subsystem::Grid => LIGHTNING,
        Subsystem::Boron => FLASK,
        Subsystem::Primary => ARROWS_CLOCKWISE,
        Subsystem::Pressurizer => GAUGE,
        Subsystem::Safety => SHIELD_CHECK,
    }
}
