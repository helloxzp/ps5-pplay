//! The settings with a list of choices (`SettingOption`): each one's choices, and how the one
//! chosen is kept. The game's menus, Settings and a console's Edit list the same ones.

use crate::mac::controller::pad;
use crate::mac::settings;
use crate::tr::tr;

/// `StreamQuality`, lightest to sharpest after Automatic.
pub const QUALITIES: [&str; 4] = ["auto", "light", "balanced", "sharp"];

pub fn quality_title(q: &str) -> String {
    tr(match q {
        "light" => "Smooth",
        "balanced" => "Balanced",
        "sharp" => "Sharp",
        _ => "Automatic",
    })
}

/// A setting's choices, in groups each under its title (`SettingOption.sections`): the raw value
/// stored and the catalog key of its title.
pub type Options = &'static [(Option<&'static str>, &'static [(&'static str, &'static str)])];

pub const RANGES: Options = &[(None, &[("0", "Automatic"), ("1", "Limited Range"), ("2", "Full Range")])];
pub const GAMUTS: Options = &[(None, &[("0", "Standard"), ("1", "sRGB"), ("2", "Display P3"), ("3", "Adobe RGB"), ("4", "Vivid")])];
pub const SHARPEN: Options = &[(None, &[("0", "Disabled"), ("1", "Low"), ("2", "Medium"), ("3", "High"), ("4", "Very High")])];
/// Raw values are what Settings stores; the order is the menu's.
pub const SUPER_RESOLUTION: Options = &[(
    None,
    &[("0", "Disabled"), ("6", "Match Window"), ("1", "2K"), ("2", "2.5K"), ("3", "3K"), ("4", "4K"), ("5", "5K")],
)];
pub const SUPER_SAMPLING: Options = &[(None, &[("0", "Disabled"), ("1", "Low"), ("2", "Medium"), ("3", "High"), ("4", "Ultra")])];
pub const FITS: Options = &[
    (Some("Follow the Screen"), &[("fit", "Fit"), ("safeZoom", "Safe zoom"), ("fill", "Fill")]),
    (Some("Fixed Shape"), &[("16:9", "16:9"), ("16:10", "16:10"), ("4:3", "4:3"), ("5:4", "5:4")]),
];
pub const MONITORS: Options = &[(None, &[("0", "Off"), ("1", "Minimal"), ("2", "Detailed"), ("3", "Metal HUD")])];

/// `FeedbackLevel`, for vibration and the triggers: kept as a switch and a strength apart
/// (`feedback::level_raw`, `feedback::set_level`), not by [`store`].
pub const FEEDBACK: Options = &[(None, &[("off", "Disabled"), ("light", "Weak"), ("medium", "Medium"), ("strong", "Strong")])];
pub const GYRO: Options = &[(
    None,
    &[("off", "Disabled"), ("controller", "Controller Gyroscope"), ("corrected", "Controller Gyroscope, Corrected")],
)];
pub const TOUCHPAD: Options = &[(None, &[("full", "Full Touch"), ("pressOnly", "Touchpad Press Only")])];
pub const STICK: Options = &[(None, &[("none", "No Correction"), ("zeroing", "Zeroing Correction")])];
/// The settings stored as strings, not numbers.
const STRING_KEYS: &[&str] = &[settings::PICTURE_FIT, pad::GYRO, pad::TOUCHPAD, pad::STICK];

/// The raw value of `key`'s choice now, among `options`.
pub fn stored(key: &str, options: Options) -> String {
    if STRING_KEYS.contains(&key) {
        // The default: Fit, Controller Gyroscope (the second), Full Touch, No Correction.
        settings::string(key, options[0].1[if key == pad::GYRO { 1 } else { 0 }].0)
    } else {
        settings::int(key, 0).to_string()
    }
}

/// Writes `raw` as `key`'s choice, as Settings and the menus store it.
pub fn store(key: &str, raw: &str) {
    if STRING_KEYS.contains(&key) {
        settings::set_string(key, raw);
    } else if let Ok(value) = raw.parse::<i64>() {
        settings::set_int(key, value);
    } else if let Ok(on) = raw.parse::<bool>() {
        settings::set_bool(key, on);
    }
}

/// The moving looks (`settings::BACKDROP`, and a console's own `Backdrop::look`), with their symbols.
pub(in crate::mac) fn looks() -> [(&'static str, String, &'static str); 4] {
    use crate::tr::system;
    [
        ("auto", system("Automatic", "自动"), "shuffle"),
        ("liquid", system("Liquid", "液态"), "drop"),
        ("blades", system("Blades", "百叶"), "blinds.vertical.closed"),
        ("aurora", system("Aurora", "极光"), "sparkles"),
    ]
}

/// What can move over the person's picture (`Backdrop::effect`), with their symbols. The
/// backdrop's shader knows each by its place here (`gloss`).
pub(in crate::mac) fn effects() -> [(&'static str, String, &'static str); 6] {
    use crate::tr::system;
    [
        ("none", system("None", "无"), "circle.slash"),
        ("water", system("Water", "水波"), "water.waves"),
        ("snow", system("Snow", "下雪"), "snowflake"),
        ("rain", system("Rain", "下雨"), "cloud.rain"),
        ("aurora", system("Aurora", "极光"), "sparkles"),
        ("symbols", system("Controller", "手柄"), "gamecontroller"),
    ]
}
