//! Side-specific modifier hotkeys (#476): `lctrl`, `rctrl`, `lshift`,
//! `rshift`, `lalt`, `ralt`/`altgr` as distinct modifiers. The global
//! shortcut plugin only knows generic Ctrl/Shift/Alt, so these combinations
//! are matched by the Windows low-level keyboard hook instead. Plain
//! combinations (no side token) are left untouched by `parse_side`.

#![cfg_attr(not(windows), allow(dead_code))]

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModReq {
    Any,
    Side(Side),
}

/// Parsed side-specific combination. Absent kinds must not be held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideCombo {
    ctrl: Option<ModReq>,
    shift: Option<ModReq>,
    alt: Option<ModReq>,
    super_mod: bool,
    pub key: String,
}

/// Currently held modifiers (both sides tracked separately).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PressedMods {
    pub ctrl_left: bool,
    pub ctrl_right: bool,
    pub shift_left: bool,
    pub shift_right: bool,
    pub alt_left: bool,
    pub alt_right: bool,
    pub super_down: bool,
}

impl PressedMods {
    fn kind_ok(req: Option<ModReq>, left: bool, right: bool) -> bool {
        match req {
            None => !left && !right,
            Some(ModReq::Any) => left || right,
            Some(ModReq::Side(Side::Left)) => left,
            Some(ModReq::Side(Side::Right)) => right,
        }
    }

    /// Exact-kind match: every modifier not named in the combo must be up.
    pub fn matches(&self, combo: &SideCombo) -> bool {
        Self::kind_ok(combo.ctrl, self.ctrl_left, self.ctrl_right)
            && Self::kind_ok(combo.shift, self.shift_left, self.shift_right)
            && Self::kind_ok(combo.alt, self.alt_left, self.alt_right)
            && (self.super_down == combo.super_mod)
    }
}

fn mod_token(token: &str) -> Option<(char, Option<Side>)> {
    match token {
        "ctrl" | "control" => Some(('c', None)),
        "lctrl" | "ctrlleft" | "leftctrl" => Some(('c', Some(Side::Left))),
        "rctrl" | "ctrlright" | "rightctrl" => Some(('c', Some(Side::Right))),
        "shift" => Some(('s', None)),
        "lshift" | "shiftleft" | "leftshift" => Some(('s', Some(Side::Left))),
        "rshift" | "shiftright" | "rightshift" => Some(('s', Some(Side::Right))),
        "alt" | "option" => Some(('a', None)),
        "lalt" | "altleft" | "leftalt" => Some(('a', Some(Side::Left))),
        "ralt" | "altright" | "rightalt" | "altgr" => Some(('a', Some(Side::Right))),
        "super" | "cmd" | "command" | "meta" | "win" => Some(('w', None)),
        _ => None,
    }
}

fn set_req(slot: &mut Option<ModReq>, side: Option<Side>) -> Result<bool, String> {
    if slot.is_some() {
        return Err("duplicate modifier".into());
    }
    *slot = Some(match side {
        Some(side) => ModReq::Side(side),
        None => ModReq::Any,
    });
    Ok(side.is_some())
}

/// Parse a shortcut string. `Ok(None)` means it has no side token and is
/// handled by the global shortcut plugin as before; `Ok(Some)` is a side
/// combo; `Err` is a malformed side combo.
pub fn parse_side(combo: &str) -> Result<Option<SideCombo>, String> {
    if combo.trim().is_empty() {
        return Ok(None);
    }
    let tokens: Vec<&str> = combo.split('+').map(str::trim).collect();
    if tokens.iter().any(|token| token.is_empty()) {
        return Err("empty token".into());
    }
    let has_side = tokens.iter().any(|token| {
        matches!(
            token.to_ascii_lowercase().as_str(),
            "lctrl"
                | "ctrlleft"
                | "leftctrl"
                | "rctrl"
                | "ctrlright"
                | "rightctrl"
                | "lshift"
                | "shiftleft"
                | "leftshift"
                | "rshift"
                | "shiftright"
                | "rightshift"
                | "lalt"
                | "altleft"
                | "leftalt"
                | "ralt"
                | "altright"
                | "rightalt"
                | "altgr"
        )
    });
    if !has_side {
        return Ok(None);
    }
    if tokens.len() < 2 {
        return Err("a side modifier needs a main key".into());
    }
    let key_token = tokens[tokens.len() - 1];
    if mod_token(&key_token.to_ascii_lowercase()).is_some() {
        return Err("a side modifier needs a main key".into());
    }
    let mut ctrl = None;
    let mut shift = None;
    let mut alt = None;
    let mut super_mod = false;
    let mut saw_side = false;
    for token in &tokens[..tokens.len() - 1] {
        let lower = token.to_ascii_lowercase();
        let Some((kind, side)) = mod_token(&lower) else {
            return Err(format!("unknown modifier '{token}'"));
        };
        match kind {
            'c' => saw_side |= set_req(&mut ctrl, side)?,
            's' => saw_side |= set_req(&mut shift, side)?,
            'a' => saw_side |= set_req(&mut alt, side)?,
            'w' => {
                if super_mod {
                    return Err("duplicate modifier".into());
                }
                super_mod = true;
            }
            _ => unreachable!(),
        }
    }
    if !saw_side {
        return Ok(None);
    }
    Ok(Some(SideCombo {
        ctrl,
        shift,
        alt,
        super_mod,
        key: key_token.to_ascii_lowercase(),
    }))
}

/// Rewrite side tokens to their generic form so the shortcut plugin can
/// validate the key part (`rctrl+space` → `ctrl+space`).
pub fn to_generic(combo: &str) -> String {
    combo
        .split('+')
        .map(|raw| {
            let token = raw.trim();
            match token.to_ascii_lowercase().as_str() {
                "lctrl" | "ctrlleft" | "leftctrl" | "rctrl" | "ctrlright" | "rightctrl" => "ctrl",
                "lshift" | "shiftleft" | "leftshift" | "rshift" | "shiftright" | "rightshift" => {
                    "shift"
                }
                "lalt" | "altleft" | "leftalt" | "ralt" | "altright" | "rightalt" | "altgr" => {
                    "alt"
                }
                _ => token,
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Windows virtual-key code for a key token, used by the low-level hook.
pub fn vk_for_key(key: &str) -> Option<u32> {
    let lower = key.to_ascii_lowercase();
    if let Some(num) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        if (1..=24).contains(&num) && lower == format!("f{num}") {
            return Some(0x6F + num as u32);
        }
    }
    if let Some(letter) = lower
        .strip_prefix("key")
        .filter(|rest| rest.len() == 1)
        .or_else(|| (lower.len() == 1).then_some(lower.as_str()))
    {
        let ch = letter.chars().next()?;
        if ch.is_ascii_alphabetic() {
            return Some(ch.to_ascii_uppercase() as u32);
        }
    }
    if let Some(digit) = lower
        .strip_prefix("digit")
        .filter(|rest| rest.len() == 1)
        .or_else(|| (lower.len() == 1).then_some(lower.as_str()))
    {
        if let Some(ch) = digit.chars().next().filter(|c| c.is_ascii_digit()) {
            return Some(ch as u32);
        }
    }
    Some(match lower.as_str() {
        "space" => 0x20,
        "escape" | "esc" => 0x1B,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" | "ins" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" => 0x21,
        "pagedown" | "pgdn" => 0x22,
        "arrowleft" | "left" => 0x25,
        "arrowup" | "up" => 0x26,
        "arrowright" | "right" => 0x27,
        "arrowdown" | "down" => 0x28,
        "capslock" => 0x14,
        "numlock" => 0x90,
        "scrolllock" => 0x91,
        "printscreen" => 0x2C,
        "pause" => 0x13,
        "minus" | "-" => 0xBD,
        "equal" | "=" => 0xBB,
        "bracketleft" | "[" => 0xDB,
        "bracketright" | "]" => 0xDD,
        "backslash" | "\\" => 0xDC,
        "semicolon" | ";" => 0xBA,
        "quote" | "'" => 0xDE,
        "backquote" | "`" => 0xC0,
        "comma" | "," => 0xBC,
        "period" | "." => 0xBE,
        "slash" | "/" => 0xBF,
        _ => return None,
    })
}

impl SideCombo {
    pub fn matches_vk(&self, vk: u32, mods: &PressedMods) -> bool {
        vk_for_key(&self.key) == Some(vk) && mods.matches(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods() -> PressedMods {
        PressedMods::default()
    }

    #[test]
    fn plain_combos_stay_with_the_plugin() {
        assert_eq!(parse_side("ctrl+space"), Ok(None));
        assert_eq!(parse_side("f9"), Ok(None));
        assert_eq!(parse_side(""), Ok(None));
        assert_eq!(to_generic("ctrl+alt+y"), "ctrl+alt+y");
    }

    #[test]
    fn right_ctrl_does_not_fire_from_left_ctrl() {
        let combo = parse_side("rctrl+space").unwrap().unwrap();
        let mut right = mods();
        right.ctrl_right = true;
        let mut left = mods();
        left.ctrl_left = true;
        assert!(combo.matches_vk(0x20, &right));
        assert!(!combo.matches_vk(0x20, &left));
        assert!(!combo.matches_vk(0x41, &right));
    }

    #[test]
    fn altgr_is_right_alt_and_left_alt_does_not_match() {
        let combo = parse_side("altgr+k").unwrap().unwrap();
        let mut right = mods();
        right.alt_right = true;
        let mut left = mods();
        left.alt_left = true;
        assert!(combo.matches_vk('K' as u32, &right));
        assert!(!combo.matches_vk('K' as u32, &left));
    }

    #[test]
    fn mixed_side_and_generic_modifiers_match_exactly() {
        let combo = parse_side("lshift+rctrl+f9").unwrap().unwrap();
        let mut good = mods();
        good.shift_left = true;
        good.ctrl_right = true;
        assert!(combo.matches_vk(0x78, &good));
        let mut wrong_shift = good;
        wrong_shift.shift_left = false;
        wrong_shift.shift_right = true;
        assert!(!combo.matches_vk(0x78, &wrong_shift));
        let mut extra_alt = good;
        extra_alt.alt_left = true;
        assert!(!combo.matches_vk(0x78, &extra_alt));
    }

    #[test]
    fn malformed_side_combos_are_rejected() {
        assert!(parse_side("rctrl").is_err());
        assert!(parse_side("rctrl+space+").is_err());
        assert!(parse_side("space+rctrl").is_err());
        assert!(parse_side("rctrl+a+b").is_err());
        assert!(parse_side("lctrl+rctrl+space").is_err());
        assert!(parse_side("lctrl+a+b").is_err());
        assert!(parse_side("ctrl+space+").is_err());
    }

    #[test]
    fn generic_form_and_virtual_keys_are_mapped() {
        assert_eq!(to_generic("rctrl+lshift+space"), "ctrl+shift+space");
        assert_eq!(vk_for_key("space"), Some(0x20));
        assert_eq!(vk_for_key("KeyA"), Some(0x41));
        assert_eq!(vk_for_key("a"), Some(0x41));
        assert_eq!(vk_for_key("Digit7"), Some(0x37));
        assert_eq!(vk_for_key("f24"), Some(0x87));
        assert_eq!(vk_for_key("nope"), None);
    }
}
