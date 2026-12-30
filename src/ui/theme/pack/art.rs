use eframe::egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions, Vec2};
use std::{
    io::Cursor,
    sync::{Arc, OnceLock},
};

/// Per-window texture. Dropping a replaced pack releases the previous image.
/// PNG text, metadata and file contents never become UI strings.
pub(in crate::ui) struct Artwork {
    image: Arc<ColorImage>,
    texture: OnceLock<TextureHandle>,
    pub frames: usize,
}

impl Artwork {
    pub(super) fn decode(bytes: &[u8], frames: u8) -> Result<Self, &'static str> {
        const INVALID: &str = "Expected a complete, non-animated PNG.";
        let mut decoder =
            png::Decoder::new_with_limits(Cursor::new(bytes), png::Limits { bytes: 12 << 20 });
        decoder.set_ignore_text_chunk(true);
        decoder.set_ignore_iccp_chunk(true);
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().map_err(|_| INVALID)?;
        let info = reader.info();
        if info.animation_control.is_some() {
            return Err(INVALID);
        }
        let (w, h) = (info.width as usize, info.height as usize);
        if !(1..=4096).contains(&w) || !(1..=4096).contains(&h) || w * h > 2_097_152 {
            return Err("PNG must be at most 4096 pixels per side and 2,097,152 pixels total.");
        }
        if !h.is_multiple_of(frames as usize) {
            return Err("The portrait height must divide into five equal frames.");
        }
        let mut pixels = vec![0; reader.output_buffer_size().ok_or(INVALID)?];
        let result = reader.next_frame(&mut pixels).map_err(|_| INVALID)?;
        reader.finish().map_err(|_| INVALID)?;
        let image = match result.color_type {
            png::ColorType::Rgba => ColorImage::from_rgba_unmultiplied([w, h], &pixels),
            png::ColorType::Rgb => ColorImage::from_rgb([w, h], &pixels),
            png::ColorType::Grayscale => ColorImage::from_gray([w, h], &pixels),
            png::ColorType::GrayscaleAlpha => {
                let rgba = pixels
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .flat_map(|p| [p[0], p[0], p[0], p[1]])
                    .collect::<Vec<_>>();
                ColorImage::from_rgba_unmultiplied([w, h], &rgba)
            }
            png::ColorType::Indexed => return Err(INVALID),
        };
        Ok(Self {
            image: Arc::new(image),
            texture: OnceLock::new(),
            frames: frames.into(),
        })
    }

    pub fn resolution(&self) -> [usize; 2] {
        self.image.resolution()
    }
    pub fn pixels(&self) -> &[u8] {
        self.image.as_raw()
    }

    pub fn matches(&self, other: &Self) -> bool {
        self.frames == other.frames
            && self.resolution() == other.resolution()
            && self.pixels() == other.pixels()
    }

    pub fn upload(&self, ctx: &Context, name: &str, sampling: TextureOptions) -> TextureHandle {
        let limit = ctx.input(|i| i.max_texture_side);
        let [w, h] = self.resolution();
        let image = if w.max(h) > limit {
            let step = w.max(h).div_ceil(limit);
            let width = w.div_ceil(step);
            let height = (h / self.frames).div_ceil(step).min(limit / self.frames);
            Arc::new(self.scaled(width, height, false))
        } else {
            self.image.clone()
        };
        ctx.load_texture(name, image, sampling)
    }

    pub fn texture(&self, ctx: &Context) -> TextureId {
        self.texture
            .get_or_init(|| self.upload(ctx, "Local theme PNG", TextureOptions::LINEAR))
            .id()
    }

    /// Sample each pose separately so adjacent frames cannot bleed together.
    /// The original dimensions still determine the crop and aspect ratio.
    pub fn scaled(&self, width: usize, frame_height: usize, crop: bool) -> ColorImage {
        let [w, h] = self.resolution();
        let height = frame_height * self.frames;
        let scale = (w as f32 / width as f32).min(h as f32 / height as f32);
        let coordinate = |i: usize, len: usize, size: usize| {
            let step = if crop {
                scale
            } else {
                len as f32 / size as f32
            };
            let start = (len as f32 - size as f32 * step) * 0.5;
            let at = (start + (i as f32 + 0.5) * step - 0.5).clamp(0., (len - 1) as f32);
            (at as usize, (at as usize + 1).min(len - 1), at.fract())
        };
        let mut pixels = Vec::with_capacity(width * height);
        let rows = h / self.frames;
        for y in 0..height {
            let (a, b, t) = coordinate(y % frame_height, rows, frame_height);
            let origin = (y / frame_height) * rows;
            for x in 0..width {
                let (i, j, u) = coordinate(x, w, width);
                let row =
                    |n| self.image[(i, origin + n)].lerp_to_gamma(self.image[(j, origin + n)], u);
                pixels.push(row(a).lerp_to_gamma(row(b), t));
            }
        }
        ColorImage::new([width, height], pixels)
    }

    /// Fill an opening from the center, without stretching arbitrary PNGs.
    pub fn uv(&self, aspect: f32, pose: usize) -> eframe::egui::Rect {
        let frames = self.frames as f32;
        let [w, h] = self.image.resolution();
        let relative = aspect * h as f32 / (w as f32 * frames);
        let center = eframe::egui::pos2(0.5, ((pose % self.frames) as f32 + 0.5) / frames);
        eframe::egui::Rect::from_center_size(
            center,
            Vec2::new(relative.min(1.), relative.recip().min(1.) / frames),
        )
    }
}
