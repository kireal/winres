//! Only sent with an authenticated Explore snapshot. Never serve local files,
//! paths, the original PNG bytes, arbitrary style rules or a manifest.
use super::{Design, GraphStyle, Key, pack::Artwork};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize)]
pub(crate) struct Appearance<'a> {
    colors: BTreeMap<&'static str, String>,
    graphs: GraphStyle,
    guide: Companion<'a>,
    portrait: Option<Vec<u8>>,
    header: Option<Vec<u8>>,
    mark: Option<Vec<u8>>,
}

#[derive(Serialize)]
struct Companion<'a> {
    name: &'a str,
    role: &'a str,
    waiting: &'a str,
    voice: String,
    frames: usize,
}

impl Design {
    pub(crate) fn local_revision(&self) -> Option<String> {
        matches!(self.key, Key::Local(_)).then(|| format!("{:016x}", self.revision))
    }

    // A worker builds small previews from decoded pixels. One pose for
    // static scenes, at most five for a reactive guide.
    pub(crate) fn viewer_appearance(&self) -> Appearance<'_> {
        Appearance {
            graphs: self.graphs,
            colors: self.hex_colors(),
            guide: Companion {
                name: self.guide.name(),
                role: self.guide.role(),
                waiting: &self.guide.waiting,
                voice: self.guide.skin.voice().name().to_ascii_lowercase(),
                frames: self.portrait.as_ref().map_or(5, |a| a.frames),
            },
            portrait: preview(self.portrait.as_ref(), 160, 56),
            header: preview(self.banner.as_ref(), 400, 52),
            mark: preview(self.mark.as_ref(), 48, 48),
        }
    }
}

fn preview(art: Option<&Artwork>, width: usize, height: usize) -> Option<Vec<u8>> {
    let image = art?.scaled(width, height, true);
    let rgba: Vec<_> = image
        .pixels()
        .iter()
        .flat_map(|p| p.to_srgba_unmultiplied())
        .collect();
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width as u32, image.height() as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fastest);
    encoder.write_header().ok()?.write_image_data(&rgba).ok()?;
    Some(bytes)
}
