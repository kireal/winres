//! Only called from the encoder thread, never inside an egui callback.
use eframe::egui::ColorImage;

// A 6K display fits. Reject unreasonable sizes before asking the GPU for pixels.
pub(super) fn fits([w, h]: [usize; 2]) -> bool {
    (1..=8192).contains(&w) && (1..=8192).contains(&h) && w * h <= 24 * 1024 * 1024
}

pub(super) fn encode(image: &ColorImage) -> Option<Vec<u8>> {
    let [width, height] = image.resolution();
    if !fits([width, height]) {
        return None;
    }
    // Preserve native text and lines in smaller windows. For a Retina
    // dashboard, average adjacent pixels instead of dropping one-pixel lines.
    let mut step = 1;
    let [w, h] = loop {
        let w = width.div_ceil(step);
        let h = height.div_ceil(step);
        if w <= 2400 && h <= 1800 && w * h <= 2_700_000 {
            break [w, h];
        }
        step += 1;
    };
    let bytes = image.as_raw();
    let mut scaled;
    let source = if step == 1 {
        bytes
    } else {
        scaled = vec![0; w * h * 4];
        let stride = width * 4;
        let offset = (step - 2) / 2;
        for (y, out) in scaled.chunks_exact_mut(w * 4).enumerate() {
            let row = (y * step + offset).min(height - 1);
            let a = &bytes[row * stride..][..stride];
            let b = &bytes[(row + 1).min(height - 1) * stride..][..stride];
            for (x, pixel) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let col = (x * step + offset).min(width - 1);
                let i = col * 4;
                let j = (col + 1).min(width - 1) * 4;
                for (c, channel) in pixel.iter_mut().enumerate() {
                    let sum = a[i + c] as u16 + a[j + c] as u16 + b[i + c] as u16 + b[j + c] as u16;
                    *channel = ((sum + 2) / 4) as u8;
                }
            }
        }
        &scaled
    };
    let mut output = Vec::new();
    let mut encoder = png::Encoder::new(&mut output, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fastest);
    // Paeth handles both horizontal and vertical runs in the dashboard.
    encoder.set_filter(png::Filter::Paeth);
    encoder.write_header().ok()?.write_image_data(source).ok()?;
    (output.len() <= 4 * 1024 * 1024).then_some(output)
}
