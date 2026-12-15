//! What each controller button sends to the console (ButtonMap.swift): the player's map per
//! kind of controller, kept in the same form as the SwiftUI app's (`controls.buttons.<kind>`,
//! `{"pad.a": "circle"}`, only what differs from the standard layout).
//!
//! ponytail: the keyboard and mouse kind (`key.`, `mouse.`) isn't carried over; keyboard and
//! mouse play isn't either.

use std::collections::HashMap;

use rp_session::controller::*;

use crate::tr::tr;

/// `PadButton`, in its order: a button's place is its bit in a pressed mask.
pub const PAD: &[&str] = &[
    "a", "b", "x", "y", "up", "down", "left", "right", "l1", "r1", "l3", "r3", "menu", "options", "touchpad", "share", "paddle1",
    "paddle2", "paddle3", "paddle4",
];

/// `PSButton`: what a button can send, and the console's bit for it (0 for the analog ones).
pub const TARGETS: &[(&str, &str, u32)] = &[
    ("cross", "Cross", BUTTON_CROSS),
    ("circle", "Circle", BUTTON_MOON),
    ("square", "Square", BUTTON_BOX),
    ("triangle", "Triangle", BUTTON_PYRAMID),
    ("up", "D-pad up", BUTTON_DPAD_UP),
    ("down", "D-pad down", BUTTON_DPAD_DOWN),
    ("left", "D-pad left", BUTTON_DPAD_LEFT),
    ("right", "D-pad right", BUTTON_DPAD_RIGHT),
    ("l1", "L1", BUTTON_L1),
    ("r1", "R1", BUTTON_R1),
    ("l2", "L2", 0),
    ("r2", "R2", 0),
    ("l3", "L3 (press left stick)", BUTTON_L3),
    ("r3", "R3 (press right stick)", BUTTON_R3),
    ("options", "Options", BUTTON_OPTIONS),
    ("create", "Create", BUTTON_SHARE),
    ("touchpad", "Touchpad press", BUTTON_TOUCHPAD),
    ("ps", "PS button", BUTTON_PS),
    ("stickUp", "Left stick up", 0),
    ("stickDown", "Left stick down", 0),
    ("stickLeft", "Left stick left", 0),
    ("stickRight", "Left stick right", 0),
    ("off", "Nothing", 0),
];

/// `InputSource.standard`: the DualSense layout; Xbox Share and the first Elite paddle on the
/// touchpad (where Share sits), View on Create.
pub fn standard(button: &str) -> &'static str {
    match button {
        "a" => "cross",
        "b" => "circle",
        "x" => "square",
        "y" => "triangle",
        "up" | "down" | "left" | "right" | "l1" | "r1" | "l3" | "r3" => TARGETS.iter().find(|t| t.0 == button).map_or("off", |t| t.0),
        "menu" => "options",
        "options" => "create",
        "touchpad" | "share" | "paddle1" => "touchpad",
        _ => "off",
    }
}

/// `ControllerKind`, the pad kinds.
pub const KINDS: &[&str] = &["dualSense", "dualShock", "xbox", "other"];

/// `ControllerKind.buttons`: the buttons a kind has, in Settings' order.
pub fn buttons(kind: &str) -> Vec<&'static str> {
    let mut list = PAD[..14].to_vec();
    match kind {
        "dualSense" | "dualShock" => list.push("touchpad"),
        "xbox" => list.extend(["share", "paddle1", "paddle2", "paddle3", "paddle4"]),
        _ => {}
    }
    list
}

/// `ControllerKind.title`.
pub fn kind_title(kind: &str) -> String {
    match kind {
        "dualSense" => "DualSense".into(),
        "dualShock" => tr("DualShock 4"),
        "xbox" => tr("Xbox"),
        _ => tr("Other controllers"),
    }
}

/// `ControllerKind.name(of:)`: the name printed on this kind of controller.
pub fn name(kind: &str, button: &str) -> String {
    let playstation = kind == "dualSense" || kind == "dualShock";
    let plain = |s: &str| s.to_owned();
    match button {
        "a" if playstation => tr("Cross"),
        "b" if playstation => tr("Circle"),
        "x" if playstation => tr("Square"),
        "y" if playstation => tr("Triangle"),
        "menu" if playstation => tr("Options"),
        "options" if kind == "dualSense" => tr("Create"),
        "options" if kind == "dualShock" => tr("Share"),
        "l1" if playstation => plain("L1"),
        "r1" if playstation => plain("R1"),
        "l3" if playstation => tr("L3 (press left stick)"),
        "r3" if playstation => tr("R3 (press right stick)"),
        "a" | "b" | "x" | "y" => button.to_uppercase(),
        "l1" => plain("LB"),
        "r1" => plain("RB"),
        "l3" => tr("Press left stick"),
        "r3" => tr("Press right stick"),
        "menu" => tr("Menu"),
        "options" => tr("View"),
        "up" => tr("D-pad up"),
        "down" => tr("D-pad down"),
        "left" => tr("D-pad left"),
        "right" => tr("D-pad right"),
        "touchpad" => tr("Touchpad press"),
        "share" => tr("Share"),
        _ => tr(&format!("Paddle P{}", button.trim_start_matches("paddle"))),
    }
}

/// `PSButton.title`.
pub fn target_title(target: &str) -> String {
    TARGETS.iter().find(|t| t.0 == target).map_or_else(String::new, |t| tr(t.1))
}

pub const PADDLES: &[&str] = &["paddle1", "paddle2", "paddle3", "paddle4"];

/// `ButtonMap.nintendoPairs`.
const NINTENDO: &[(&str, &str)] = &[("a", "circle"), ("b", "cross"), ("x", "triangle"), ("y", "square")];

/// One kind's map: only what differs from `standard`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Map(HashMap<String, String>);

impl Map {
    /// The saved JSON; an entry this version can't read is skipped, the rest still load.
    pub fn decode(data: Option<&[u8]>) -> Self {
        let raw: HashMap<String, serde_json::Value> = data.and_then(|d| serde_json::from_slice(d).ok()).unwrap_or_default();
        let mut map = Map::default();
        for (key, value) in raw {
            if let (Some(button), Some(target)) = (key.strip_prefix("pad."), value.as_str())
                && PAD.contains(&button)
                && TARGETS.iter().any(|t| t.0 == target)
            {
                map.set(button, target);
            }
        }
        map
    }

    pub fn encode(&self) -> Vec<u8> {
        let out: HashMap<String, &String> = self.0.iter().map(|(b, t)| (format!("pad.{b}"), t)).collect();
        serde_json::to_vec(&out).unwrap_or_default()
    }

    pub fn is_standard(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, button: &str) -> &str {
        self.0.get(button).map_or_else(|| standard(button), String::as_str)
    }

    pub fn set(&mut self, button: &str, target: &str) {
        if target == standard(button) {
            self.0.remove(button);
        } else {
            self.0.insert(button.to_owned(), target.to_owned());
        }
    }

    pub fn nintendo(&self) -> bool {
        NINTENDO.iter().all(|(b, t)| self.get(b) == *t)
    }

    /// The four face buttons swapped or back to standard, every other remap kept.
    pub fn set_nintendo(&mut self, on: bool) {
        for (b, t) in NINTENDO {
            self.set(b, if on { t } else { standard(b) });
        }
    }

    /// `ButtonMap.state`: the buttons held (`pressed`, a mask of `PAD` places) as the console's
    /// bits, the triggers pulled all the way and the left stick pushed by those mapped to them.
    pub fn state(&self, pressed: u32) -> Sent {
        let mut out = Sent::default();
        let (mut up, mut down, mut left, mut right) = (false, false, false, false);
        for (i, button) in PAD.iter().enumerate() {
            if pressed & (1 << i) == 0 {
                continue;
            }
            match self.get(button) {
                "l2" => out.l2 = true,
                "r2" => out.r2 = true,
                "stickUp" => up = true,
                "stickDown" => down = true,
                "stickLeft" => left = true,
                "stickRight" => right = true,
                target => out.buttons |= TARGETS.iter().find(|t| t.0 == target).map_or(0, |t| t.2),
            }
        }
        // Opposite directions cancel.
        let axis = |plus: bool, minus: bool| f32::from(u8::from(plus)) - f32::from(u8::from(minus));
        let (x, y) = (axis(right, left), axis(up, down));
        // `Stick.pushed`: a diagonal reaches the edge of the circle, not past it.
        let k = if x != 0.0 && y != 0.0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
        out.stick = (x * k, y * k);
        out
    }
}

/// What a map makes of the buttons held. The stick is -1...1 with +y up.
#[derive(Debug, Default, PartialEq)]
pub struct Sent {
    pub buttons: u32,
    pub l2: bool,
    pub r2: bool,
    pub stick: (f32, f32),
}

/// The settings key of `kind`'s map.
pub fn key(kind: &str) -> String {
    format!("controls.buttons.{kind}")
}

/// `ButtonMap.saved`: a DualShock 4 counted as "other" before it had its own kind.
pub fn saved(kind: &str) -> Map {
    use crate::mac::settings::data;
    let found = data(&key(kind)).or_else(|| if kind == "dualShock" { data(&key("other")) } else { None });
    Map::decode(found.as_deref())
}

pub fn save(kind: &str, map: &Map) {
    if map.is_standard() {
        crate::mac::settings::remove(&key(kind));
    } else {
        crate::mac::settings::set_data(&key(kind), &map.encode());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bit(button: &str) -> u32 {
        1 << PAD.iter().position(|b| *b == button).unwrap()
    }

    #[test]
    fn a_map_keeps_only_changes_and_sends_what_it_says() {
        let mut map = Map::default();
        assert_eq!(map.state(bit("a")).buttons, BUTTON_CROSS);
        map.set_nintendo(true);
        assert!(map.nintendo());
        assert_eq!(map.state(bit("a")).buttons, BUTTON_MOON);
        map.set("l1", "r2");
        map.set("x", "stickUp");
        map.set("y", "stickRight");
        let sent = map.state(bit("l1") | bit("x") | bit("y"));
        assert!(sent.r2 && !sent.l2);
        assert!((sent.stick.0 - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        map.set("b", "stickDown");
        assert_eq!(map.state(bit("b") | bit("x")).stick, (0.0, 0.0));
        map.set("b", "circle");
        // Saved and read back the SwiftUI app's way; a damaged entry drops only itself.
        let mut json: serde_json::Value = serde_json::from_slice(&map.encode()).unwrap();
        assert_eq!(json["pad.a"], "circle");
        json["pad.zz"] = "cross".into();
        json["pad.b"] = 7.into();
        let back = Map::decode(Some(&serde_json::to_vec(&json).unwrap()));
        assert_eq!(back.get("a"), "circle");
        assert_eq!(back.get("b"), "circle");
        map.set_nintendo(false);
        map.set("l1", "l1");
        map.set("x", "square");
        map.set("y", "triangle");
        assert!(map.is_standard());
    }
}
