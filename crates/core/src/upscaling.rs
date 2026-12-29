//! Upscaling presets and the mpv properties behind them.

use serde::{Deserialize, Serialize};

use crate::{mpv::Node, paths};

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
        match self {
            Self::Off => ("Off", "Standard scaling"),
            Self::Bilinear => ("Bilinear", "Softest, easiest on the GPU"),
            Self::Lanczos => ("Lanczos", "mpv's default, same as Off"),
            Self::EwaLanczosSharp => ("EWA Lanczos sharp", "Smoother diagonal edges"),
            Self::Anime4kFast => ("Anime4K fast", "For anime, mid-range GPUs"),
            Self::Anime4kQuality => ("Anime4K quality", "For anime, strong GPUs"),
            Self::Fsrcnnx8 => ("FSRCNNX 8", "Crisper live action"),
            Self::Fsrcnnx16 => ("FSRCNNX 16", "Finest detail, strong GPUs"),
            Self::RavuLite => ("RAVU lite", "Sharp edges, light on the GPU"),
            Self::RavuZoom => ("RAVU zoom", "Sharp edges at any size"),
        }
    }

    /// The bundled shaders, in the order they run.
    fn shaders(self) -> &'static [&'static str] {
        match self {
            Self::Off | Self::Bilinear | Self::Lanczos | Self::EwaLanczosSharp => &[],
            // Anime4K's "mode A" lists from its mpv instructions.
            Self::Anime4kFast => &[
                "Anime4K_Clamp_Highlights.glsl",
                "Anime4K_Restore_CNN_M.glsl",
                "Anime4K_Upscale_CNN_x2_M.glsl",
                "Anime4K_AutoDownscalePre_x2.glsl",
                "Anime4K_AutoDownscalePre_x4.glsl",
                "Anime4K_Upscale_CNN_x2_S.glsl",
            ],
            Self::Anime4kQuality => &[
                "Anime4K_Clamp_Highlights.glsl",
                "Anime4K_Restore_CNN_VL.glsl",
                "Anime4K_Upscale_CNN_x2_VL.glsl",
                "Anime4K_AutoDownscalePre_x2.glsl",
                "Anime4K_AutoDownscalePre_x4.glsl",
                "Anime4K_Upscale_CNN_x2_M.glsl",
            ],
            Self::Fsrcnnx8 => &["FSRCNNX_x2_8-0-4-1.glsl"],
            Self::Fsrcnnx16 => &["FSRCNNX_x2_16-0-4-1.glsl"],
            Self::RavuLite => &["ravu-lite-ar-r3.hook"],
            Self::RavuZoom => &["ravu-zoom-ar-r3.hook"],
        }
    }
}

impl ChromaUpscaler {
    pub const ALL: [Self; 2] = [Self::Off, Self::KrigBilateral];

    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Off => ("Off", "Standard colour scaling"),
            Self::KrigBilateral => ("KrigBilateral", "Cleaner colour edges"),
        }
    }
}

impl Upscaling {
    /// The mpv properties to set, in order. They fully replace those of any earlier choice.
    pub fn properties(&self) -> Vec<(&'static str, Node)> {
        let scale = match self.upscaler {
            Upscaler::Bilinear => "bilinear",
            Upscaler::EwaLanczosSharp => "ewa_lanczossharp",
            // mpv's default, which also finishes whatever a shader's fixed factor leaves over.
            _ => "lanczos",
        };
        let mut shaders = Vec::new();
        if self.chroma == ChromaUpscaler::KrigBilateral {
            shaders.push("KrigBilateral.glsl");
        }
        shaders.extend(self.upscaler.shaders());
        let mut options = Vec::new();
        // A settings file may hold anything; NaN and negative values count as off.
        if self.sharpen > 0.0 {
            shaders.push("adaptive-sharpen.glsl");
            options.push(("adaptive-sharpen/curve_height".into(), self.sharpen.min(2.0).to_string().into()));
        }
        let directory = paths::shader_dir();
        // A list, because a joined string would need the separator escaped in paths.
        let shaders: Vec<_> = shaders.iter().map(|file| directory.join(file).to_string_lossy().into_owned()).collect();
        vec![("scale", scale.into()), ("glsl-shader-opts", Node::Map(options)), ("glsl-shaders", shaders.into())]
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn combinations() -> impl Iterator<Item = Upscaling> {
        Upscaler::ALL.into_iter().flat_map(|upscaler| {
            ChromaUpscaler::ALL
                .into_iter()
                .flat_map(move |chroma| [0.0, 1.0].map(|sharpen| Upscaling { upscaler, chroma, sharpen }))
        })
    }

    fn property(upscaling: Upscaling, name: &str) -> Node {
        upscaling.properties().into_iter().find(|(key, _)| *key == name).unwrap().1
    }

    #[test]
    fn default_clears_earlier_choices() {
        let default = Upscaling::default();
        assert_eq!(property(default, "scale"), Node::String("lanczos".into()));
        assert_eq!(property(default, "glsl-shaders"), Node::Array(vec![]));
        assert_eq!(property(default, "glsl-shader-opts"), Node::Map(vec![]));
        for upscaling in combinations() {
            let names =
                |upscaling: Upscaling| upscaling.properties().into_iter().map(|(name, _)| name).collect::<Vec<_>>();
            assert_eq!(names(upscaling), names(default), "{upscaling:?}");
        }
    }

    #[test]
    fn every_shader_exists() {
        for upscaling in combinations() {
            for path in property(upscaling, "glsl-shaders").items() {
                assert!(Path::new(path.as_str().unwrap()).is_file(), "{path:?}");
            }
        }
    }

    #[test]
    fn strength_reaches_adaptive_sharpen() {
        for (sharpen, expected) in
            [(0.5, Some("0.5")), (2.0, Some("2")), (9.0, Some("2")), (-1.0, None), (f64::NAN, None)]
        {
            let upscaling = Upscaling { sharpen, ..Default::default() };
            let option = property(upscaling, "glsl-shader-opts");
            assert_eq!(option.get("adaptive-sharpen/curve_height").as_str(), expected, "{sharpen}");
            assert_eq!(property(upscaling, "glsl-shaders").items().len(), usize::from(expected.is_some()), "{sharpen}");
        }
        // The option only arrives if the shader declares the parameter.
        let shader = std::fs::read_to_string(paths::shader_dir().join("adaptive-sharpen.glsl")).unwrap();
        assert!(shader.contains("//!PARAM curve_height") && !shader.contains("#define curve_height"));
    }

    #[test]
    fn every_variant_round_trips() {
        for upscaling in combinations() {
            let json = serde_json::to_string(&upscaling).unwrap();
            assert_eq!(serde_json::from_str::<Upscaling>(&json).unwrap(), upscaling, "{json}");
        }
    }
}
