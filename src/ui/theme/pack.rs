//! A local theme is data. Only a short identifier crosses IPC or enters
//! preferences. Both sides resolve it independently under the same profile.
mod art;
mod files;
mod presets;
#[cfg(test)]
mod tests;
use super::{Design, GraphStyle, Guide, Palette, Skin};
pub(in crate::ui) use art::Artwork;
use eframe::egui::Color32;
#[cfg(test)]
pub(in crate::ui) use files::root;
pub(crate) use files::{Source, installed};
pub(crate) use presets::preset;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

const ID_RULE: &str = "Use 1–32 lowercase letters, digits or hyphens, starting with a letter. Built-in IDs, guide names, Windows device names and help are reserved.";

// DOS device names remain reserved even with a file extension.
fn reserved(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(stem.as_str(), "aux" | "con" | "nul" | "prn")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit())
}

/// A fixed-size ID keeps the typed settings protocol small and path-free.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Slug([u8; 32]);

impl Slug {
    fn parse(s: &str) -> Result<Self, &'static str> {
        let mut bytes = [0; 32];
        if s.len() > bytes.len()
            || !s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            || !s
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            || s == "help"
            || reserved(s)
            || Skin::parse(s).is_some()
            || Skin::ALL
                .iter()
                .any(|k| k.voice().name().eq_ignore_ascii_case(s))
        {
            return Err(ID_RULE);
        }
        bytes[..s.len()].copy_from_slice(s.as_bytes());
        Ok(Self(bytes))
    }

    fn as_str(&self) -> &str {
        let n = self.0.iter().position(|&c| c == 0).unwrap_or(self.0.len());
        std::str::from_utf8(&self.0[..n]).expect("validated ASCII key")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Preset(Skin),
    Local(Slug),
}

impl Default for Key {
    fn default() -> Self {
        Skin::default().into()
    }
}
impl From<Skin> for Key {
    fn from(value: Skin) -> Self {
        Self::Preset(value)
    }
}
impl Serialize for Key {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.key())
    }
}
impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom(Skin::USAGE))
    }
}

impl Key {
    pub fn key(&self) -> &str {
        match self {
            Self::Preset(skin) => skin.key(),
            Self::Local(id) => id.as_str(),
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Skin::parse(value)
            .map(Self::Preset)
            .or_else(|| Slug::parse(value).ok().map(Self::Local))
    }

    pub fn available(value: &str) -> Option<Self> {
        let key = Self::parse(value)?;
        if let Self::Local(_) = key {
            key.load().ok()?;
        }
        Some(key)
    }

    pub fn load(self) -> Result<Arc<Design>, String> {
        match self {
            Self::Preset(skin) => Ok(skin.design()),
            Self::Local(_) => Ok(Arc::new(Source::installed(self)?.design)),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: u32,
    id: String,
    name: String,
    base: Skin,
    graphs: Option<GraphStyle>,
    #[serde(default)]
    colors: BTreeMap<String, String>,
    #[serde(default)]
    guide: Companion,
    header: Option<String>,
    mark: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Companion {
    voice: Option<String>,
    name: Option<String>,
    role: Option<String>,
    greeting: Option<String>,
    waiting: Option<String>,
    portrait: Option<String>,
    frames: Option<u8>,
}

fn label(value: &str, field: &str, limit: usize) -> Result<(), String> {
    if value.is_empty()
        || value.trim() != value
        || value.chars().count() > limit
        || value.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err(format!(
            "{field} must have 1–{limit} visible characters on one line."
        ));
    }
    Ok(())
}

impl Companion {
    fn resolve(&self, base: Skin, preset: bool) -> Result<Guide, String> {
        let skin = match &self.voice {
            None if preset => return Err("A preset needs a guide.voice.".into()),
            None => base.guide().skin,
            Some(v) => Skin::ALL
                .into_iter()
                .find(|s| s.voice().name().to_ascii_lowercase() == *v)
                .ok_or("guide.voice must be byte, vega, riff, skye or quill.")?,
        };
        // Presets are self-contained. Never resolve a preset by recursively
        // asking for its base, even when checking a malformed manifest.
        let inherited = (!preset).then(|| skin.guide());
        let name = self
            .name
            .as_deref()
            .or_else(|| inherited.map(Guide::name))
            .ok_or("A preset needs a guide.name.")?;
        label(name, "guide.name", 8)?;
        if name.contains([',', ':']) {
            return Err("Use a guide.name without commas or colons.".into());
        }
        let role = self
            .role
            .as_deref()
            .or_else(|| inherited.map(Guide::role))
            .ok_or("A preset needs a guide.role.")?;
        label(role, "guide.role", 24)?;
        let greeting = inherited.filter(|g| g.name() == name);
        let hello = self
            .greeting
            .as_deref()
            .or_else(|| greeting.map(Guide::hello))
            .unwrap_or("Hi, I’m {name}. Choose a reading or ask me about your PC.")
            .replace("{name}", name);
        let waiting = self
            .waiting
            .as_deref()
            .or_else(|| greeting.map(|g| g.waiting.as_str()))
            .unwrap_or("{name} here. I’m waiting for the first readings.")
            .replace("{name}", name);
        label(&hello, "guide.greeting", 200)?;
        label(&waiting, "guide.waiting", 200)?;
        let guide = Guide {
            skin,
            name: name.into(),
            role: role.into(),
            hello,
            waiting,
            title: if base.light() {
                name.into()
            } else {
                name.to_uppercase()
            },
        };
        if self.frames.is_some() && (self.portrait.is_none() || !matches!(self.frames, Some(1 | 5)))
        {
            return Err("guide.frames requires a portrait and must be 1 or 5.".into());
        }
        Ok(guide)
    }
}

// The same allowlist drives import, generated starter files and the viewer.
// A misspelling is an error instead of silently falling through to the base.
macro_rules! roles {
    ($($field:ident),+ $(,)?) => {
        impl Palette {
            pub fn hex_colors(&self) -> BTreeMap<&'static str, String> {
                // Adding a palette field must also expose it to packs and the viewer.
                let Palette { id: _, $($field),+ } = self;
                [$( (stringify!($field), format!("#{:02x}{:02x}{:02x}",
                    $field.r(), $field.g(), $field.b())) ),+].into()
            }
            fn set_color(&mut self, role: &str, color: Color32) -> Result<(), String> {
                match role {
                    $( stringify!($field) => self.$field = color, )+
                    _ => return Err(format!("Unknown color role {role:?}.")),
                }
                Ok(())
            }
        }
    };
}
roles! {
    base, header, panel, raised, inset, edge, readout_edge, line, bright, text, muted, dim,
    accent, secondary, memory, warning, network, danger, upload, positive, grid_x, grid_y,
    axis, stripe, hover, selected, active_bg, active_edge, alt_bg, alt_edge, bubble_bg,
    bubble_edge, readout, selection,
}

impl Manifest {
    fn resolve(&self) -> Result<Design, String> {
        if self.schema_version != 1 {
            return Err("Unsupported theme schema_version. Expected 1.".into());
        }
        label(&self.name, "name", 32)?;
        let preset = Skin::parse(&self.id);
        let key = if let Some(skin) = preset {
            if self.id != skin.key()
                || self.base != skin
                || self.guide.frames != Some(5)
                || self.guide.portrait.is_none()
                || self.graphs.is_none()
            {
                return Err(
                    "A preset needs its own base, graph style and five-frame portrait.".into(),
                );
            }
            Key::Preset(skin)
        } else {
            Key::Local(Slug::parse(&self.id)?)
        };
        let colors = if preset.is_some() {
            let blank = Palette {
                id: self.base,
                ..Default::default()
            };
            if self.colors.len() != blank.hex_colors().len() {
                return Err("A preset needs all the palette roles.".into());
            }
            blank
        } else {
            self.base.palette().clone()
        };
        let mut theme = Design {
            key,
            name: self.name.clone(),
            colors,
            graphs: self.graphs.unwrap_or_else(|| self.base.graph_style()),
            guide: Arc::new(self.guide.resolve(self.base, preset.is_some())?),
            portrait: None,
            banner: None,
            mark: None,
            revision: 0,
        };
        for (role, value) in &self.colors {
            let hex = value
                .strip_prefix('#')
                .filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .ok_or_else(|| format!("colors.{role} must be #RRGGBB."))?;
            theme.colors.set_color(role, super::rgb(hex))?;
        }
        Ok(theme)
    }
}

impl Design {
    /// Reuse the same contrast target as the curated themes. Keep intentional
    /// low-contrast palettes usable, but give authors actionable diagnostics.
    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        let surface = [
            ("base", self.base),
            ("panel", self.panel),
            ("inset", self.inset),
            ("stripe", self.stripe),
            ("raised", self.raised),
            ("selected", self.selected),
            ("hover", self.hover),
        ];
        for (role, ink) in [
            ("bright", self.bright),
            ("text", self.text),
            ("muted", self.muted),
            ("dim", self.dim),
            ("accent", self.accent),
            ("secondary", self.secondary),
            ("memory", self.memory),
            ("warning", self.warning),
            ("network", self.network),
            ("danger", self.danger),
            ("upload", self.upload),
            ("positive", self.positive),
        ] {
            let extra = match role {
                "accent" => Some(("active_bg", self.active_bg)),
                "secondary" => Some(("alt_bg", self.alt_bg)),
                "text" => Some(("bubble_bg", self.bubble_bg)),
                _ => None,
            };
            let worst = surface
                .into_iter()
                .chain(extra)
                .map(|(name, bg)| {
                    let ratio = super::light(ink) / super::light(bg);
                    (name, ratio.max(1.0 / ratio))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((name, ratio)) = worst
                && ratio < 4.5
            {
                warnings.push(format!(
                    "{role} on {name} has {ratio:.2}:1 contrast. Aim for 4.5:1."
                ));
            }
        }
        warnings
    }
}
