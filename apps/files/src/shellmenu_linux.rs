//! The commands the system adds to the right click menu. Windows has them in its shell; Linux file managers do
//! that with their own plugins, which nobody else can ask, so here there are none: the menu is the program's own.

#![allow(dead_code)]

use std::{path::{Path, PathBuf}, sync::Arc};

use gpui::RenderImage;

/// Number of the first command of a "New" menu, so ids tell the two menus apart.
pub const NEW_FIRST: u32 = 0x4000;

/// The icon of a command, already an image GPUI can paint.
#[derive(Clone)]
pub struct Icon(pub Arc<RenderImage>);

impl std::fmt::Debug for Icon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Icon")
    }
}

impl PartialEq for Icon {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// A menu command ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Separator,
    Command { id: u32, label: String, enabled: bool, icon: Option<Icon> },
    Submenu { label: String, items: Vec<Entry>, enabled: bool },
}

/// Nothing is asked of the system on Linux: there is never a menu of the system.
pub struct ShellMenu;

impl ShellMenu {
    pub fn new(_paths: &[PathBuf]) -> Option<Self> {
        None
    }

    pub fn new_menu(_dir: &Path) -> Option<Self> {
        None
    }

    pub fn entries(&self) -> Vec<Entry> {
        Vec::new()
    }

    pub fn invoke(&self, _id: u32, _window: isize) {}
}
