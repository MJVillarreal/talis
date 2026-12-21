//! The monitors the launcher can open on, named like Talis Replay names them (`talis_shared::screens`).

use std::rc::Rc;

use gpui::{App, PlatformDisplay};
use talis_shared::screens::Screen;

/// What is saved to remember a monitor: its output on Windows, the identifier GPUI keeps stable elsewhere.
fn key(display: &dyn PlatformDisplay) -> String {
    #[cfg(windows)]
    if let Some(name) = talis_shared::screens::output_name(u64::from(display.id()) as isize) {
        return name;
    }
    display.uuid().map_or_else(|_| u64::from(display.id()).to_string(), |id| id.to_string())
}

/// Is `output` (what the system calls the monitor) the one saved as `name`? On Windows they are the same text;
/// elsewhere the name saved is the id GPUI makes from the connector.
fn same_output(output: &str, name: &str) -> bool {
    #[cfg(windows)]
    return output == name;
    #[cfg(not(windows))]
    return uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_DNS, output.as_bytes()).to_string() == name;
}

/// The connected monitors, in the order the system lists them.
pub fn list(cx: &App) -> Vec<Screen> {
    let titles = talis_shared::screens::titles();
    let primary = cx.primary_display().map(|d| d.id());
    cx.displays()
        .iter()
        .map(|d| {
            let bounds = d.bounds();
            let name = key(d.as_ref());
            let title = titles.iter().find(|(output, _)| same_output(output, &name)).map(|(_, title)| title.clone()).unwrap_or_default();
            Screen { name, title, width: f32::from(bounds.size.width) as u32, height: f32::from(bounds.size.height) as u32, main: Some(d.id()) == primary }
        })
        .collect()
}

/// The chosen monitor, if it is still connected.
pub fn find(cx: &App, saved: &str) -> Option<Rc<dyn PlatformDisplay>> {
    (!saved.is_empty()).then(|| cx.displays().into_iter().find(|d| key(d.as_ref()) == saved)).flatten()
}

#[cfg(all(test, not(windows)))]
mod tests {
    #[test]
    fn the_connector_matches_the_id_gpui_makes() {
        let id = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_DNS, b"HDMI-A-2").to_string();
        assert!(super::same_output("HDMI-A-2", &id));
        assert!(!super::same_output("HDMI-A-1", &id));
    }
}
