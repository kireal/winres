//! A theme belongs to one WinRes window. Keep the active ID in its egui
//! context so painters share the resolved colors, guide and artwork.
//! No global theme, frame recoloring or sampler state is involved.
pub(crate) mod pack;
mod viewer;
use super::{byte::Guide, style::rgb};
use eframe::egui::{Color32, Context, Id};
pub(crate) use pack::Key;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Skin {
    #[default]
    Night,
    Expanse,
    Winamp,
    Cascade,
    Studio,
}

/// Rendering policy for single and mirrored instrument histories.
/// Multiple readings on the same axis always use curves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum GraphStyle {
    Curve,
    Levels,
}

impl Skin {
    pub const ALL: [Self; 5] = [
        Self::Night,
        Self::Expanse,
        Self::Winamp,
        Self::Cascade,
        Self::Studio,
    ];
    pub const USAGE: &str = "Choose a theme ID from winres theme list.";

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|id| value.eq_ignore_ascii_case(id.key()))
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Night => "night",
            Self::Expanse => "expanse",
            Self::Winamp => "winamp",
            Self::Cascade => "cascade",
            Self::Studio => "studio",
        }
    }

    pub fn name(self) -> &'static str {
        &pack::preset(self).design.name
    }

    pub fn guide(self) -> &'static Guide {
        &pack::preset(self).design.guide
    }

    pub fn palette(self) -> &'static Palette {
        &pack::preset(self).design.colors
    }

    pub(super) const fn light(self) -> bool {
        matches!(self, Self::Cascade | Self::Studio)
    }

    pub(super) fn graph_style(self) -> GraphStyle {
        pack::preset(self).design.graphs
    }

    pub fn design(self) -> Arc<Design> {
        Arc::new(Design::builtin(self))
    }

    #[cfg(test)]
    pub fn install(self, ctx: &Context) {
        self.design().install(ctx);
    }
}

/// The built-in style remains the layout/font policy. A local pack can
/// replace presentation data without installing callbacks or new code.
pub(crate) struct Design {
    pub key: Key,
    pub name: String,
    pub graphs: GraphStyle,
    pub guide: Arc<Guide>,
    pub revision: u64,
    colors: Palette,
    pub(super) portrait: Option<pack::Artwork>,
    pub(super) banner: Option<pack::Artwork>,
    pub(super) mark: Option<pack::Artwork>,
}

impl std::ops::Deref for Design {
    type Target = Palette;

    fn deref(&self) -> &Palette {
        &self.colors
    }
}

impl Design {
    pub(crate) fn builtin(skin: Skin) -> Self {
        Self {
            key: skin.into(),
            name: skin.name().into(),
            graphs: skin.graph_style(),
            guide: pack::preset(skin).design.guide.clone(),
            colors: skin.palette().clone(),
            revision: pack::preset(skin).design.revision,
            portrait: None,
            banner: None,
            mark: None,
        }
    }

    /// Bundled guides have five poses. A one-frame pack needs no blink timer.
    pub(super) fn reactive_guide(&self) -> bool {
        self.portrait.as_ref().is_none_or(|art| art.frames > 1)
    }

    pub fn same(&self, other: &Self) -> bool {
        self.key == other.key && self.revision == other.revision
    }

    pub fn install(self: &Arc<Self>, ctx: &Context) {
        let id = Id::unique("winres-theme");
        let first = ctx.data_mut(|d| {
            let first = d.get_temp::<Arc<Design>>(id).is_none();
            d.insert_temp(id, Arc::clone(self));
            first
        });
        if first {
            super::style::install_fonts(ctx);
        }
        super::style::apply_visuals(ctx, self);
        ctx.request_repaint();
    }
}

pub(super) fn palette(ctx: &Context) -> Arc<Design> {
    ctx.data(|d| d.get_temp::<Arc<Design>>(Id::unique("winres-theme")))
        .unwrap_or_else(|| Skin::default().design())
}

// Store the meaning of a cached message or a frozen row, never the old RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Neutral,
    Live,
    Info,
    Warning,
    Error,
}
impl Tone {
    pub fn color(self, pal: &Palette) -> Color32 {
        match self {
            Self::Neutral => pal.muted,
            Self::Live => pal.positive,
            Self::Info => pal.network,
            Self::Warning => pal.warning,
            Self::Error => pal.danger,
        }
    }
}

/// Surface, text and series roles are shared by every view, from the
/// dashboard to the history and fleet sheets. CPU and GPU also identify
/// the two primary groups of controls.
#[derive(Clone, Default)]
pub(crate) struct Palette {
    pub id: Skin,
    pub base: Color32,
    pub header: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub inset: Color32,
    pub edge: Color32,
    pub readout_edge: Color32,
    pub line: Color32,
    pub bright: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub secondary: Color32,
    pub memory: Color32,
    pub warning: Color32,
    pub network: Color32,
    pub danger: Color32,
    pub upload: Color32,
    pub positive: Color32,
    pub grid_x: Color32,
    pub grid_y: Color32,
    pub axis: Color32,
    pub stripe: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub active_bg: Color32,
    pub active_edge: Color32,
    pub alt_bg: Color32,
    pub alt_edge: Color32,
    pub bubble_bg: Color32,
    pub bubble_edge: Color32,
    pub readout: Color32,
    pub selection: Color32,
}

// Relative luminance in linear sRGB. Include the offset for contrast.
fn light(c: Color32) -> f32 {
    let linear = |channel: u8| {
        let v = channel as f32 / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.05 + 0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_ids_are_shared_by_launch_preferences_and_control() {
        for skin in Skin::ALL {
            let key = skin.key();
            assert_eq!(Skin::parse(key), Some(skin));
            assert_eq!(serde_json::to_value(skin).unwrap(), key);
            let args = ["--theme", key, "--snapshot", "example.png", "--still"];
            let launch = crate::Launch::read(args.into_iter().map(Into::into)).unwrap();
            assert_eq!(launch.theme, Some(skin.into()));
            assert!(launch.snapshot.is_some() && launch.still);
        }
        assert!(crate::Launch::read(["--theme"].into_iter().map(Into::into)).is_err());
        assert!(crate::Launch::read(["--theme", "../bad"].into_iter().map(Into::into)).is_err());
    }
}
