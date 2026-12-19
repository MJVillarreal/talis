//! Global shortcuts written as text ("Ctrl+Shift+S"), as `RegisterHotKey` takes them.

/// Modifiers (the `MOD_*` values of Windows) and virtual key. A key that types needs Ctrl, Alt or Win.
pub fn keys(text: &str) -> Option<(u32, u32)> {
    let mut parts: Vec<&str> = text.split('+').collect();
    let key = parts.pop()?.to_ascii_uppercase();
    let mut modifiers = 0;
    for part in parts {
        modifiers |= match part.to_ascii_lowercase().as_str() {
            "alt" => 1,
            "ctrl" => 2,
            "shift" => 4,
            "win" => 8,
            _ => return None,
        };
    }
    let function = key.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n));
    let vk = match function {
        Some(n) => 0x6F + n,
        None if key == "PRINTSCREEN" => 0x2C,
        None => match key.as_bytes() {
            [c] if c.is_ascii_alphanumeric() && modifiers & !4 != 0 => u32::from(*c),
            _ => return None,
        },
    };
    Some((modifiers, vk))
}

/// The text of a key pressed with those modifiers, if it can be a shortcut.
pub fn text(modifiers: u32, vk: u32) -> Option<String> {
    let mut text = String::new();
    for (bit, name) in [(2, "Ctrl+"), (1, "Alt+"), (4, "Shift+"), (8, "Win+")] {
        if modifiers & bit != 0 {
            text.push_str(name);
        }
    }
    match vk {
        0x2C => text.push_str("PrintScreen"),
        0x70..=0x87 => text.push_str(&format!("F{}", vk - 0x6F)),
        0x30..=0x39 | 0x41..=0x5A => text.push(char::from(vk as u8)),
        _ => return None,
    }
    keys(&text).map(|_| text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_go_to_keys_and_back() {
        for written in ["PrintScreen", "Ctrl+PrintScreen", "F9", "Ctrl+Alt+S", "Shift+Win+5"] {
            let (modifiers, vk) = keys(written).unwrap();
            assert_eq!(text(modifiers, vk).as_deref(), Some(written));
        }
        // A key that types cannot be taken alone, nor with only Shift.
        assert!(keys("S").is_none() && keys("Shift+S").is_none() && text(0, 0x41).is_none());
    }
}
