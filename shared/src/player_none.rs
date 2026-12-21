//! No media engine here yet: a file is said to have no preview. The bar and the types are the same as on Windows,
//! so the programs do not tell the difference.

use std::path::Path;
use std::sync::Arc;

use gpui::RenderImage;

use super::Shown;

pub struct Player {
    /// A picture is on its way. Never, here.
    pub waiting: bool,
}

impl Player {
    pub fn open(_clip: &Path) -> std::io::Result<Self> {
        Err(std::io::Error::other("no media engine"))
    }
    pub fn failed(&self) -> bool {
        true
    }
    pub fn unplayable(&self) -> bool {
        true
    }
    pub fn duration(&self) -> f32 {
        0.0
    }
    pub fn toggle(&mut self) {}
    pub fn grab(&mut self, _share: f32) {}
    pub fn release(&mut self) {}
    pub fn shown(&self) -> Shown {
        Shown::default()
    }
    pub fn at(&self) -> f32 {
        0.0
    }
    pub fn playing(&self) -> bool {
        false
    }
    pub fn muted(&self) -> bool {
        false
    }
    pub fn mute(&mut self) {}
    pub fn volume(&self) -> f32 {
        1.0
    }
    pub fn set_volume(&mut self, _volume: f32) {}
    pub fn play(&mut self) {}
    pub fn pause(&mut self) {}
    pub fn seek(&mut self, _seconds: f32) {}
    pub fn has_picture(&self) -> bool {
        false
    }
    pub fn picture(&mut self, _room: (u32, u32)) -> Option<Arc<RenderImage>> {
        None
    }
}
