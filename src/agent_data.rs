//! Shared file and display-label rules for local agent submissions.
use std::{
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    path::Path,
};

pub(crate) fn valid_label(s: &str) -> bool {
    !s.trim().is_empty()
        && s.chars().count() <= 120
        && !s.chars().any(|c| {
            c.is_control() || matches!(c, '\u{061c}' | '\u{200b}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
        })
}

pub(crate) fn read(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let file = match crate::platform::open_file(path, false) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    let meta = file.metadata()?;
    if meta.len() > limit as u64 {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(Some(bytes))
}

/// Call while holding the parent directory's ConfigLock. Reclaim only our
/// own private staging file if a previous write was interrupted.
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    // After a crash, only reclaim a regular file under the same directory
    // lock. Reject reparse points and aliases to another file.
    if tmp.symlink_metadata().is_ok() {
        crate::platform::open_file(&tmp, false)?;
        fs::remove_file(&tmp)?;
    }
    let mut file = File::options().write(true).create_new(true).open(&tmp)?;
    let result = file
        .write_all(bytes)
        .and_then(|_| file.sync_all())
        .and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
