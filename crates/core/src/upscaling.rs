//! Upscaling presets and the mpv properties behind them.

use serde::{Deserialize, Serialize};

use crate::mpv::Node;

/// How brightness detail is upscaled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Upscaler {
    /// mpv's default scaler.
    #[default]
    Off,
    Bilinear,
    Lanczos,
    EwaLanczosSharp,
    Anime4kFast,
    Anime4kQuality,
    Fsrcnnx8,
    Fsrcnnx16,
    RavuLite,
    RavuZoom,
}

/// How colour is upscaled to the brightness plane's size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChromaUpscaler {
    #[default]
    Off,
    KrigBilateral,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Upscaling {
    pub upscaler: Upscaler,
    pub chroma: ChromaUpscaler,
    /// Strength of Adaptive Sharpen from 0 (off) to 2.
    pub sharpen: f64,
}

impl Upscaler {
    pub const ALL: [Self; 10] = [
        Self::Off,
        Self::Bilinear,
        Self::Lanczos,
        Self::EwaLanczosSharp,
        Self::Anime4kFast,
        Self::Anime4kQuality,
        Self::Fsrcnnx8,
        Self::Fsrcnnx16,
        Self::RavuLite,
        Self::RavuZoom,
    ];

    /// The name and a short hint for the menu.
    pub fn label(self) -> (&'static str, &'static str) {
        todo!("task B")
    }
}

impl ChromaUpscaler {
    pub const ALL: [Self; 2] = [Self::Off, Self::KrigBilateral];

    pub fn label(self) -> (&'static str, &'static str) {
        todo!("task B")
    }
}

impl Upscaling {
    /// The mpv properties to set, in order. They fully replace those of any earlier choice.
    pub fn properties(&self) -> Vec<(&'static str, Node)> {
        todo!("task B")
    }
}
