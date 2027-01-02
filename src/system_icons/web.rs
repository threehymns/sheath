//! A browser tab has no desktop icon theme, so the built-in glyphs draw every row.

use crate::app::Entry;
use rune::{Image, ImageCache};
use std::sync::Arc;

use super::IconPoll;

#[derive(Default)]
pub struct SystemIcons;

impl SystemIcons {
    pub fn attach(&mut self, _cache: Arc<ImageCache>) {}

    pub fn image(&self, _entry: &Entry) -> Option<Image> {
        None
    }

    pub fn sync(&mut self, _enabled: bool, _wake: Option<rune::Waker>) -> bool {
        false
    }

    pub fn poll(&mut self, _now: std::time::Instant) -> IconPoll {
        IconPoll::default()
    }

    pub fn generation(&self) -> u64 {
        0
    }
}
