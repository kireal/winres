use super::*;
use serde_json::{Value, json};
use std::path::Path;

fn sample() -> Value {
    json!({"schema_version":1,"id":"harbor","name":"Harbor","base":"studio"})
}

fn resolve(data: Value) -> Result<Design, String> {
    Source::resolve(data.to_string().into_bytes(), None, |_| {
        panic!("unexpected file")
    })
    .map(|source| source.design)
}

#[test]
fn shipped_packs_validate_and_forks_keep_assets_and_rendering() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
    let schema: Value =
        serde_json::from_slice(&std::fs::read(root.join("schema.json")).unwrap()).unwrap();
    let roles = &schema["properties"]["colors"]["propertyNames"]["enum"];
    assert_eq!(schema["properties"]["base"]["enum"], json!(Skin::ALL));
    for skin in Skin::ALL {
        let dir = root.join(skin.key());
        let original = Source::open_path(&dir, Some(skin.into())).unwrap();
        let design = &original.design;
        assert!(design.same(&skin.design()));
        assert!(design.warnings().is_empty());
        assert_eq!(design.guide.skin, skin);
        let portrait = design.portrait.as_ref().unwrap();
        assert_eq!(portrait.frames, 5);
        let expected = match skin {
            Skin::Night | Skin::Winamp => [160, 280],
            _ => [480, 840],
        };
        assert_eq!(portrait.resolution(), expected);
        if matches!(skin, Skin::Night | Skin::Cascade) {
            assert!(design.mark.is_some());
        }
        if !matches!(skin, Skin::Winamp | Skin::Studio) {
            let size = if skin == Skin::Night {
                [480, 40]
            } else {
                [1440, 120]
            };
            assert_eq!(design.banner.as_ref().unwrap().resolution(), size);
        }
        let palette = design.hex_colors();
        assert_eq!(roles.as_array().unwrap().len(), palette.len());
        assert!(
            roles
                .as_array()
                .unwrap()
                .iter()
                .all(|k| palette.contains_key(k.as_str().unwrap()))
        );
        let copy = Source::starter("my-copy", skin).unwrap();
        assert_eq!(copy.design.name, "My Copy");
        assert_eq!(copy.design.hex_colors(), palette);
        assert_eq!(copy.design.graphs, design.graphs);
        assert_eq!(copy.design.guide.hello(), design.guide.hello());
        assert!(copy.design.portrait.is_none() && copy.design.banner.is_none());
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "png") {
                let image = copy
                    .file(path.file_name().unwrap().to_str().unwrap())
                    .unwrap();
                assert_eq!(image, std::fs::read(path).unwrap());
            }
        }
    }
}

#[test]
fn contrast_warnings_include_selected_rows_and_control_backgrounds() {
    for (role, surface) in [
        ("muted", "selected"),
        ("accent", "active_bg"),
        ("secondary", "alt_bg"),
        ("text", "bubble_bg"),
    ] {
        let mut data = sample();
        data["colors"] = json!({(surface): Skin::Studio.palette().hex_colors()[role]});
        let warnings = resolve(data).unwrap().warnings();
        let pair = format!("{role} on {surface} has 1.00:1");
        assert!(
            warnings.iter().any(|w| w.starts_with(&pair)),
            "{warnings:?}"
        );
    }
}

#[test]
fn winamp_toolbar_icons_stay_legible_when_the_inset_matches_the_steel() {
    use crate::ui::{glyph::Glyph, style::button};
    use eframe::egui::{Context, RawInput, Rect, Shape, pos2, vec2};
    let mut data = sample();
    data["base"] = json!("winamp");
    data["colors"] = json!({"inset": "#b5b8c9"});
    let design = Arc::new(resolve(data).unwrap());
    let ctx = Context::default();
    design.install(&ctx);
    let r = Rect::from_center_size(pos2(96., 96.), vec2(34., 34.));
    for glyph in [Glyph::Settings, Glyph::Pause] {
        let mut out = ctx.run_ui(RawInput::default(), |ui| {
            button(ui, r, "toolbar", glyph, false, "Hint");
        });
        out.textures_delta.clear();
        let ink = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Mesh(m) if r.shrink(3.).contains_rect(m.calc_bounds()) => Some(m),
                _ => None,
            })
            .expect("toolbar glyph");
        let steel = super::super::light(design.inset);
        assert!(
            ink.vertices
                .iter()
                .all(|v| steel / super::super::light(v.color) >= 4.5)
        );
    }
}

#[test]
fn custom_ids_are_path_free_and_round_trip_as_strings() {
    for s in [
        "",
        "-a",
        "3",
        "help",
        "quill",
        "skye",
        "cascade",
        "con",
        "nul",
        "aux",
        "prn",
        "lpt1",
        "com9",
        "byte",
        "NiGHT",
        "studio",
        "a/b",
        "a.b",
        "a b",
        "a\n",
        "é",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    ] {
        assert!(Slug::parse(s).is_err(), "{s:?}");
    }
    for s in ["a", "a-1", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"] {
        let key = Key::parse(s).unwrap();
        assert_eq!(key.key(), s);
        assert_eq!(serde_json::to_value(key).unwrap(), s);
        assert_eq!(serde_json::from_value::<Key>(json!(s)).unwrap(), key);
    }
    assert!(serde_json::from_value::<Key>(json!("../theme.json")).is_err());
}

#[test]
fn partial_designs_inherit_and_can_change_the_voice_and_graphs_independently() {
    let mut data = sample();
    let studio = resolve(data.clone()).unwrap();
    assert_eq!(studio.hex_colors(), Skin::Studio.palette().hex_colors());
    data["graphs"] = json!("levels");
    data["guide"] = json!({"voice":"skye","name":"Pip","greeting":"Hello from {name}."});
    data["colors"] = json!({"accent":"#ffffff"});
    let theme = resolve(data).unwrap();
    assert_eq!(theme.graphs, GraphStyle::Levels);
    assert_eq!(theme.guide.skin, Skin::Cascade);
    assert_eq!(theme.guide.hello(), "Hello from Pip.");
    assert!(theme.guide.waiting.contains("Pip"));
    assert_eq!(theme.guide.role(), Skin::Cascade.guide().role());
    assert_eq!(theme.accent, Color32::WHITE);
    assert_ne!(theme.revision, studio.revision);
    assert!(theme.warnings().iter().any(|v| v.starts_with("accent on ")));
    assert_eq!(theme.panel, studio.panel);
}

#[test]
fn reject_misspelled_fields_unsafe_art_and_mismatched_resources_before_inheritance() {
    for (k, value) in [
        ("schema_version", json!(2)),
        ("base", json!("custom")),
        ("id", json!("night")),
        ("name", json!("a\nb")),
        ("name", json!(" x")),
        ("colors", json!({"acccent":"#112233"})),
        ("colors", json!({"accent":"#abcdefef"})),
        ("colors", json!({"accent":"#fff"})),
        ("guide", json!({"voice":"nobody"})),
        ("guide", json!({"frames":5})),
        ("guide", json!({"name":"Hi,there"})),
        ("guide", json!({"name":"abcdefghx"})),
        ("guide", json!({"portrait":"test.png","frames":2})),
        ("command", json!("touch me")),
        ("header", json!("../secret.png")),
        ("header", json!("https://example.com/art.png")),
        ("mark", json!(".hidden.png")),
        ("mark", json!("art.svg")),
        ("mark", json!("CON.png")),
        ("mark", json!("NUL.spare.png")),
        ("mark", json!("COM1.png")),
        ("header", json!("lpt4.png")),
        ("header", json!(r"C:\image.png")),
        ("header", json!(r"..\image.png")),
        ("header", json!("note:photo.png")),
    ] {
        let mut data = sample();
        data[k] = value;
        assert!(resolve(data.clone()).is_err(), "{data}");
    }
    assert!(
        Source::resolve(
            sample().to_string().into_bytes(),
            Some(Skin::Studio.into()),
            |_| panic!("unexpected file")
        )
        .is_err()
    );
}

#[test]
fn artwork_validates_frames_crops_without_stretch_and_invalidates_on_image_only_edits() {
    let png = preset(Skin::Night).file("byte.png").unwrap();
    let poses = Artwork::decode(png, 5).unwrap();
    let uv = poses.uv(1., 4);
    assert!((uv.width() - 0.35).abs() < 0.001 && (uv.top() - 0.8).abs() < 0.001);
    assert!(Artwork::decode(&png[..png.len() / 2], 1).is_err());
    assert!(Artwork::decode(b"not a png", 1).is_err());
    let mut data = sample();
    data["guide"] = json!({"portrait":"custom.png"});
    let read = |bytes: &[u8]| {
        Source::resolve(data.to_string().into_bytes(), None, |_| Ok(bytes.to_vec())).unwrap()
    };
    let a = read(png);
    let b = read(preset(Skin::Winamp).file("riff.png").unwrap());
    assert!(a.design.same(&read(png).design));
    assert!(!a.design.same(&b.design));
    assert_eq!(a.design.portrait.as_ref().unwrap().frames, 1);
}

#[test]
fn windows_theme_import_reads_bom_and_rejects_filename_aliases() {
    let mut fields = sample();
    fields["header"] = json!("Summit.png");
    fields["mark"] = json!("summit.png");
    let mut manifest = b"\xef\xbb\xbf".to_vec();
    manifest.extend(fields.to_string().as_bytes());
    let error = Source::resolve(manifest, None, |name| {
        assert_eq!(name, "Summit.png");
        Ok(preset(Skin::Cascade).file("summit.png").unwrap().to_vec())
    })
    .err()
    .unwrap();
    assert!(error.contains("case-insensitive"));
    let mut bom = b"\xef\xbb\xbf".to_vec();
    bom.extend(sample().to_string().as_bytes());
    let source = Source::resolve(bom, None, |_| unreachable!()).unwrap();
    assert_eq!(source.design.name, "Harbor");
}

#[test]
fn windows_theme_install_is_additive_and_keeps_unreferenced_files_out() {
    use std::fs;
    let dir = root().unwrap();
    let from = dir.join("a folder with spaces");
    let supplied = Source::starter("glacier", Skin::Cascade).unwrap();
    supplied.write(Some(&from), false).unwrap();
    fs::write(from.join("personal.txt"), "not part of a theme").unwrap();
    let source = Source::open(&from.join("theme.json")).unwrap();
    let dest = dir.join("glacier");
    source.write(None, true).unwrap();
    assert!(!dest.exists());
    source.write(None, false).unwrap();
    assert!(!dest.join("personal.txt").exists());
    let key = Key::parse("glacier").unwrap();
    assert!(Source::installed(key).unwrap().design.same(&source.design));
    assert!(source.write(None, false).is_err());
    // Never follow an alias to a file outside the new pack.
    fs::hard_link(from.join("skye.png"), dir.join("alias.png")).unwrap();
    assert!(Source::open(&from).is_err());
    assert!(Source::installed(key).is_ok());
    fs::remove_dir_all(dir).unwrap();
}
