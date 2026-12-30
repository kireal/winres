use super::{Artwork, Design, Key, Manifest, Skin, Slug};
use crate::platform::{self, check_dir};
use std::{
    fs::{self, OpenOptions},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, MoveFileW};

const MANIFEST: &str = "theme.json";
const NO_FOLDER: &str = "Cannot read the WinRes Themes folder.";

pub(crate) fn root() -> Result<PathBuf, String> {
    // Unit tests drive the real picker in parallel. Keep its discovery and
    // any test imports out of the user's library, even during cargo test.
    #[cfg(test)]
    let dir = std::env::temp_dir().join(format!(
        "winres-themes-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    #[cfg(not(test))]
    let dir = crate::support_dir().map_err(|_| NO_FOLDER)?.join("Themes");
    if let Some(p) = dir.parent()
        && p.try_exists().map_err(|_| NO_FOLDER)?
    {
        check_dir(p).map_err(|_| NO_FOLDER)?;
    }
    match check_dir(&dir) {
        Ok(()) => Ok(dir),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(dir),
        _ => Err(NO_FOLDER.into()),
    }
}

/// Only enumerate names. The picker decodes the visible page, the CLI drops
/// each pack after emitting its metadata. Never retain the whole collection.
pub(crate) fn installed() -> Result<Vec<Key>, String> {
    let entries = match fs::read_dir(root()?) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        _ => return Err(NO_FOLDER.into()),
    };
    let mut keys = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| NO_FOLDER)?;
        if let Some(value) = entry.file_name().to_str()
            && let Ok(slug) = Slug::parse(value)
        {
            keys.push(Key::Local(slug));
        }
    }
    keys.sort_unstable_by(|a, b| a.key().cmp(b.key()));
    Ok(keys)
}

fn read(path: &Path, max: usize) -> Result<Vec<u8>, &'static str> {
    const ERROR: &str = "Expected a readable regular file, without symlinks.";
    let file = platform::open_file(path, false).map_err(|_| ERROR)?;
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ERROR)?;
    if bytes.len() > max {
        return Err("theme.json is limited to 64 KiB and each PNG to 4 MiB.");
    }
    Ok(bytes)
}

/// Import only the validated bytes used to resolve the theme, even if the
/// original folder changes or contains unrelated files.
pub(crate) struct Source {
    pub design: Design,
    files: Vec<(String, Vec<u8>)>,
}

impl Source {
    pub fn installed(key: Key) -> Result<Self, String> {
        let dir = root()?.join(key.key());
        Self::open_path(&dir, Some(key))
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        Self::open_path(path, None)
    }

    pub(super) fn open_path(path: &Path, expected: Option<Key>) -> Result<Self, String> {
        let meta = fs::symlink_metadata(path).map_err(|_| "Theme file or folder not found.")?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("Theme folders and manifests cannot be symlinks.".into());
        }
        if expected.is_some() && !meta.is_dir() {
            return Err("Installed themes must be folders containing theme.json.".into());
        }
        let manifest = if meta.is_dir() {
            path.join(MANIFEST)
        } else {
            path.to_owned()
        };
        let dir = manifest.parent().ok_or("Missing theme folder.")?;
        if !dir.as_os_str().is_empty() && check_dir(dir).is_err() {
            return Err("Theme folders cannot be symlinks.".into());
        }
        let bytes = read(&manifest, 64 << 10).map_err(|e| format!("theme.json: {e}"))?;
        Self::resolve(bytes, expected, |name| {
            read(&dir.join(name), 4 << 20).map_err(|e| format!("{name}: {e}"))
        })
    }

    pub(super) fn resolve(
        bytes: Vec<u8>,
        expected: Option<Key>,
        get: impl Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Self, String> {
        let manifest: Manifest =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
                .map_err(|e| format!("Invalid theme.json: {e}"))?;
        // Check before resolving inheritance. A mislabeled bundled pack
        // must never request its own OnceLock as a local theme's base.
        if let Some(key) = expected
            && key.key() != manifest.id
        {
            return Err("The installed folder name must match the theme ID.".into());
        }
        let mut design = manifest.resolve()?;
        let mut files = vec![(MANIFEST.to_string(), bytes)];
        for (name, frames, target) in [
            (manifest.header, 1, &mut design.banner),
            (manifest.mark, 1, &mut design.mark),
            (
                manifest.guide.portrait,
                manifest.guide.frames.unwrap_or(1),
                &mut design.portrait,
            ),
        ] {
            let Some(name) = name else { continue };
            if name.len() > 96
                || !name.ends_with(".png")
                || name.starts_with('.')
                || super::reserved(&name)
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
            {
                return Err(
                    "Use a plain .png filename beside theme.json. No links, paths or URLs.".into(),
                );
            }
            let index = if let Some(i) = files.iter().position(|(file, _)| file == &name) {
                i
            } else {
                if files
                    .iter()
                    .any(|(file, _)| file.eq_ignore_ascii_case(&name))
                {
                    return Err(
                        "PNG names must also be unique on case-insensitive file systems.".into(),
                    );
                }
                let data = get(&name)?;
                files.push((name.clone(), data));
                files.len() - 1
            };
            *target =
                Some(Artwork::decode(&files[index].1, frames).map_err(|e| format!("{name}: {e}"))?);
        }
        // A fork that keeps the original drawings also keeps their exact
        // sampling, framing and reactions. Replacing a PNG drops the overlay.
        if let Key::Local(_) = design.key {
            let base = &super::preset(design.id).design;
            let voice = &super::preset(design.guide.skin).design;
            for (slot, original) in [
                (&mut design.portrait, &voice.portrait),
                (&mut design.banner, &base.banner),
                (&mut design.mark, &base.mark),
            ] {
                if let (Some(art), Some(source)) = (slot.as_ref(), original.as_ref())
                    && art.matches(source)
                {
                    *slot = None;
                }
            }
        }
        // Detect edits even if an author replaces only one image under the
        // same filename. This is a local cache key, not a trust decision.
        let mut hash = DefaultHasher::new();
        files.hash(&mut hash);
        design.revision = hash.finish();
        Ok(Self { design, files })
    }

    pub fn starter(id: &str, base: Skin) -> Result<Self, String> {
        Slug::parse(id)?;
        let title = id
            .split('-')
            .filter(|s| !s.is_empty())
            .map(|s| s[..1].to_uppercase() + &s[1..])
            .collect::<Vec<_>>()
            .join(" ");
        let base = super::preset(base);
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&base.files[0].1).map_err(|_| "Cannot read template.")?;
        manifest["id"] = id.into();
        manifest["name"] = title.into();
        let mut data =
            serde_json::to_vec_pretty(&manifest).map_err(|_| "Cannot create theme starter.")?;
        data.push(b'\n');
        Self::resolve(data, None, |name| {
            base.file(name)
                .map(<[u8]>::to_vec)
                .ok_or_else(|| format!("Template is missing {name}."))
        })
    }

    pub fn file(&self, name: &str) -> Option<&[u8]> {
        self.files
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, data)| data.as_slice())
    }

    pub fn write(&self, destination: Option<&Path>, preview: bool) -> Result<(), String> {
        let target = match destination {
            Some(p) => p.to_owned(),
            None if matches!(self.design.key, Key::Preset(_)) => {
                return Err("That ID is reserved. Use theme new NEW_ID --base BUILTIN to make an editable copy.".into());
            }
            None => root()?.join(self.design.key.key()),
        };
        let parent = target.parent().ok_or("Choose a new folder.")?;
        let conflict = "That theme folder already exists. Edit it in place or choose a new ID.";
        match fs::symlink_metadata(&target) {
            Ok(_) => return Err(conflict.into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(_) => return Err("Cannot check the destination folder.".into()),
        }
        if preview {
            return Ok(());
        }
        let write = || -> io::Result<()> {
            if !parent.as_os_str().is_empty() {
                if destination.is_none()
                    && let Some(profile) = parent.parent()
                {
                    platform::ensure_dir(profile)?;
                }
                platform::ensure_dir(parent)?;
            }
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let tmp = parent.join(format!(".theme-{}-{stamp}", std::process::id()));
            fs::create_dir(&tmp)?;
            let result = self.publish(&tmp, &target);
            if result.is_err() {
                let _ = fs::remove_dir_all(&tmp);
            }
            result
        };
        write().map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                conflict.into()
            } else {
                "Could not write the new theme folder. Check permissions and free space.".into()
            }
        })
    }

    fn publish(&self, tmp: &Path, target: &Path) -> io::Result<()> {
        for (name, data) in &self.files {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(tmp.join(name))?
                .write_all(data)?;
        }
        let from = platform::wide(tmp.as_os_str());
        let to = platform::wide(target.as_os_str());
        // SAFETY: both paths are live, nul-terminated UTF-16 buffers.
        // MoveFileW refuses an existing destination, including a racing install.
        if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}
