//! Monitors as the user sees them: how each is named in a list. Shared by every program that offers a choice of screen.

use crate::trf;

/// A monitor that can be chosen.
pub struct Screen {
    /// What identifies it across runs: on Windows what it calls its output, such as \\.\DISPLAY1.
    pub name: String,
    /// What the monitor calls itself; empty on some built in panels.
    pub title: String,
    pub width: u32,
    pub height: u32,
    /// The one at 0, 0.
    pub main: bool,
}

/// How each monitor is listed: its own name, or its number without one, or with a twin.
pub fn labels(screens: &[Screen]) -> Vec<String> {
    screens
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let numbered = trf!("Screen {}", "Pantalla {}", i + 1);
            let name = match s.title.as_str() {
                "" => numbered,
                title if screens.iter().filter(|other| other.title == title).count() > 1 => format!("{title}, {}", numbered.to_lowercase()),
                title => title.to_owned(),
            };
            format!("{name} ({} x {})", s.width, s.height)
        })
        .collect()
}

/// The names monitors give themselves, by what Windows calls their output.
#[cfg(windows)]
pub fn titles() -> Vec<(String, String)> {
    use windows::Win32::Devices::Display::*;
    let text = |wide: &[u16]| String::from_utf16_lossy(&wide[..wide.iter().position(|&c| c == 0).unwrap_or(wide.len())]);
    unsafe {
        let (mut paths, mut modes) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes).is_err() {
            return Vec::new();
        }
        let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut paths, path.as_mut_ptr(), &mut modes, mode.as_mut_ptr(), None).is_err() {
            return Vec::new();
        }
        path.truncate(paths as usize);
        path.iter()
            .filter_map(|path| {
                let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                    header: DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32, adapterId: path.sourceInfo.adapterId, id: path.sourceInfo.id },
                    ..Default::default()
                };
                let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                    header: DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32, adapterId: path.targetInfo.adapterId, id: path.targetInfo.id },
                    ..Default::default()
                };
                (DisplayConfigGetDeviceInfo(&mut source.header) == 0 && DisplayConfigGetDeviceInfo(&mut target.header) == 0)
                    .then(|| (text(&source.viewGdiDeviceName), text(&target.monitorFriendlyDeviceName)))
            })
            .collect()
    }
}

/// The name a monitor gives itself in its EDID block (the data it reports about itself), if it has one.
pub fn edid_name(edid: &[u8]) -> Option<String> {
    // Four descriptors of 18 bytes from the byte 54: the one tagged 0xFC is the model name, ended by a line break.
    (0..4).find_map(|i| {
        let at = 54 + 18 * i;
        let block = edid.get(at..at + 18)?;
        (block[..4] == [0, 0, 0, 0xFC]).then(|| String::from_utf8_lossy(&block[5..]).split('\n').next().unwrap_or_default().trim().to_owned())
    })
    .filter(|name| !name.is_empty())
}

/// The names monitors give themselves, by the connector they hang from (`HDMI-A-2`, as Wayland names the output).
#[cfg(not(windows))]
pub fn titles() -> Vec<(String, String)> {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else { return Vec::new() };
    entries
        .flatten()
        .filter_map(|entry| {
            // `card1-HDMI-A-2`: the card, then the connector.
            let name = entry.file_name().to_string_lossy().into_owned();
            let connector = name.strip_prefix("card")?.split_once('-')?.1.to_owned();
            Some((connector, edid_name(&std::fs::read(entry.path().join("edid")).ok()?)?))
        })
        .collect()
}

/// What Windows calls the output of a monitor handle (`\\.\DISPLAY1`).
#[cfg(windows)]
pub fn output_name(monitor: isize) -> Option<String> {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO, MONITORINFOEXW};
    let mut info = MONITORINFOEXW { monitorInfo: MONITORINFO { cbSize: size_of::<MONITORINFOEXW>() as u32, ..Default::default() }, ..Default::default() };
    unsafe { GetMonitorInfoW(HMONITOR(monitor as *mut _), &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() }
        .then(|| String::from_utf16_lossy(&info.szDevice[..info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len())]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitors_go_by_their_name_and_twins_get_a_number() {
        let screen = |title: &str| Screen { name: String::new(), title: title.into(), width: 2, height: 1, main: false };
        let found = labels(&[screen("LG"), screen(""), screen("Dell"), screen("Dell")]);
        assert_eq!(found[0], "LG (2 x 1)");
        assert!(found[1].ends_with(" 2 (2 x 1)"));
        assert!(found[2].starts_with("Dell, ") && found[2] != found[3]);
    }

    #[test]
    fn the_name_is_read_from_the_edid() {
        let mut edid = vec![0u8; 128];
        edid[54 + 18 * 2..54 + 18 * 2 + 5].copy_from_slice(&[0, 0, 0, 0xFC, 0]);
        edid[54 + 18 * 2 + 5..54 + 18 * 2 + 16].copy_from_slice(b"LF22T35\n   ");
        assert_eq!(edid_name(&edid).as_deref(), Some("LF22T35"));
        assert_eq!(edid_name(&[0; 128]), None);
        assert_eq!(edid_name(&[]), None);
    }
}
