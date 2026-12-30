//! Both the app and standalone CLI embed the checked-in packs. The bundle
//! ships the same folders as readable examples. Local packs stay editable.
use super::{Key, Skin, Source};
use std::sync::OnceLock;

pub(crate) fn preset(skin: Skin) -> &'static Source {
    static PACKS: [OnceLock<Source>; Skin::ALL.len()] =
        [const { OnceLock::new() }; Skin::ALL.len()];
    PACKS[skin as usize].get_or_init(|| embedded(skin))
}

fn embedded(skin: Skin) -> Source {
    macro_rules! files {
        ($id:literal, $($name:literal),+) => {{
            const DIR: &str = $id;
            let json = include_bytes!(concat!("../../../../themes/",$id,"/theme.json"));
            Source::resolve(json.to_vec(), Some(Key::Preset(skin)), |name| match name {
                $( $name => Ok(include_bytes!(concat!("../../../../themes/",$id,"/",$name)).to_vec()), )+
                _ => Err(format!("Missing {DIR} asset {name}")),
            }).expect("validated bundled theme")
        }}
    }
    match skin {
        Skin::Night => files!("night", "byte.png", "skyline.png", "mark.png"),
        Skin::Expanse => files!("expanse", "vega.png", "orbit.png"),
        Skin::Winamp => files!("winamp", "riff.png"),
        Skin::Cascade => files!("cascade", "skye.png", "summit.png", "mark.png"),
        Skin::Studio => files!("studio", "quill.png"),
    }
}
