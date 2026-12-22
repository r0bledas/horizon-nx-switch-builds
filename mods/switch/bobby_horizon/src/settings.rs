//! The mod's options, on its page in Options > Mods (its Config button).
//! The game draws them with its own widgets and keeps the player's values in
//! `horizon-mods/.horizon-mod-data/bobby_horizon/`; the labels come from
//! `assets/bobby_horizon/lang/*.json`.
use mod_api::{ClientHost, Registrar, SettingSpec};
use std::time::Duration;

pub const ENABLED: &str = "enabled";
pub const DISTANCE: &str = "distance";
pub const DELETE_AFTER_DAYS: &str = "delete_after_days";

/// Off until the player turns it on: some servers don't allow seeing terrain past their view
/// distance (the registry's rule for such features), so the player checks first.
const ENABLED_DEFAULT: bool = false;
const DISTANCE_DEFAULT: f64 = 32.0;

/// Declares every setting. Called from `Hooks::register`; a refused spec is a bug in this
/// file, so it is reported and the others are still registered.
pub fn register(registrar: &mut dyn Registrar) {
    let specs = [
        SettingSpec::toggle(ENABLED, "bobby_horizon.settings.enabled", ENABLED_DEFAULT)
            .tooltip("bobby_horizon.settings.enabled.tooltip"),
        SettingSpec::range(DISTANCE, "bobby_horizon.settings.distance", 2.0, 64.0, 1.0, DISTANCE_DEFAULT)
            .tooltip("bobby_horizon.settings.distance.tooltip"),
        SettingSpec::range(DELETE_AFTER_DAYS, "bobby_horizon.settings.delete_after_days", 0.0, 365.0, 1.0, 0.0)
            .tooltip("bobby_horizon.settings.delete_after_days.tooltip"),
    ];
    for spec in specs {
        if let Err(e) = registrar.register_setting(spec) {
            eprintln!("bobby_horizon: setting refused: {e:?}");
        }
    }
}

/// The options as one hook sees them. Typed reads are cached by the game, so reading them
/// every tick is cheap and a change on the Mods page applies at once.
pub struct Settings {
    pub enabled: bool,
    /// Chunks around the player kept and filled from the cache.
    pub distance: i32,
    /// `None`: keep cached chunks forever (the slider at 0).
    pub delete_after: Option<Duration>,
}

impl Settings {
    pub fn read(host: &dyn ClientHost) -> Self {
        let days = host.setting_f64(DELETE_AFTER_DAYS).unwrap_or(0.0).round();
        Settings {
            enabled: host.setting_bool(ENABLED).unwrap_or(ENABLED_DEFAULT),
            distance: host.setting_f64(DISTANCE).unwrap_or(DISTANCE_DEFAULT).round() as i32,
            delete_after: (days >= 1.0).then(|| Duration::from_secs(days as u64 * 86_400)),
        }
    }
}
