use std::env;
use std::fs;
use std::path::PathBuf;

#[path = "assets/lookout.rs"]
mod lookout;
#[path = "assets/mascot.rs"]
mod mascot;
#[path = "assets/skyline.rs"]
mod skyline;

fn rgba_png(data: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut png = png::Encoder::new(&mut out, width, height);
        png.set_color(png::ColorType::Rgba);
        png.set_depth(png::BitDepth::Eight);
        png.write_header().unwrap().write_image_data(data).unwrap();
    }
    out
}

// Store a native-size image for each common Windows display scale.
fn icon() -> Vec<u8> {
    const SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 96, 256];
    let mut directory = vec![0, 0, 1, 0, SIZES.len() as u8, 0];
    let mut images = Vec::new();
    for size in SIZES {
        let image = rgba_png(&mascot::logo(size), size, size);
        // The ICO header encodes a 256px image with a zero dimension.
        directory.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        directory.extend((image.len() as u32).to_le_bytes());
        directory.extend((6 + 16 * SIZES.len() as u32 + images.len() as u32).to_le_bytes());
        images.extend(image);
    }
    directory.extend(images);
    directory
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/mascot.rs");
    println!("cargo:rerun-if-changed=assets/lookout.rs");
    println!("cargo:rerun-if-changed=assets/skyline.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // The Windows SSH client takes the complete collector as one argument.
    // Preserve AWK statement boundaries, including continuation lines.
    println!("cargo:rerun-if-changed=src/swarm/collect-linux.awk");
    let mut collector = String::new();
    for line in include_str!("src/swarm/collect-linux.awk")
        .lines()
        .map(str::trim)
    {
        if !line.is_empty() && !line.starts_with('#') {
            collector.push_str(line);
            collector.push('\n');
        }
    }
    fs::write(out.join("collect-linux.awk"), collector).unwrap();
    let ico = out.join("WinRes.ico");
    fs::write(&ico, icon()).unwrap();
    fs::write(out.join("mascot.rgba"), mascot::logo(96)).unwrap();
    fs::write(out.join("skyline.rgba"), skyline::render()).unwrap();
    let poses: Vec<u8> = (0..5).flat_map(lookout::render).collect();
    assert_eq!(poses.len(), 160 * 56 * 4 * 5);
    // The viewer reuses the same artwork and does not fetch external assets.
    fs::write(out.join("icon.png"), rgba_png(&mascot::logo(512), 512, 512)).unwrap();
    fs::write(
        out.join("skyline.png"),
        rgba_png(&skyline::render(), 480, 40),
    )
    .unwrap();
    fs::write(out.join("byte.png"), rgba_png(&poses, 160, 56 * 5)).unwrap();
    fs::write(out.join("byte.rgba"), poses).unwrap();
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon(ico.to_str().unwrap())
            .set("FileDescription", "WinRes - Windows Resource Monitor")
            .set("ProductName", "WinRes")
            .set("OriginalFilename", "WinRes.exe")
            .set("InternalName", "winres")
            .set_manifest(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security><requestedPrivileges>
      <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
    </requestedPrivileges></security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
</assembly>"#)
            .compile().expect("the Windows SDK resource compiler (rc.exe) is required");
    }
}
