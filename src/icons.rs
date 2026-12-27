//! Load application icons for visible rows, entirely off the UI thread.
//! A process is identified by PID and creation time. The worker shares one
//! texture per full executable path, including across multiple app instances.

use eframe::egui::{Color32, ColorImage, Context, TextureHandle, TextureId, TextureOptions};
use std::collections::HashMap;
use std::hash::Hash;
use std::ptr::null_mut;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::Duration;
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, FreeLibrary, HMODULE},
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GdiFlush, SelectObject,
    },
    Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, GetFileAttributesW,
    },
    System::{
        LibraryLoader::{EnumResourceNamesW, LOAD_LIBRARY_AS_DATAFILE, LoadLibraryExW},
        Threading::{
            GetProcessTimes, OpenProcess, PROCESS_NAME_NATIVE, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
    },
    UI::WindowsAndMessaging::{
        DI_NORMAL, DestroyIcon, DrawIconEx, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW,
        RT_GROUP_ICON,
    },
};

const SIDE: usize = 32;
const PIXELS: usize = SIDE * SIDE;
const QUEUE: usize = 64;
type Process = (u32, u64);
type Icon = Option<TextureHandle>;

pub struct IconCache {
    requests: SyncSender<Process>,
    replies: Receiver<(Process, Icon)>,
    processes: Cache<Process, Icon, 512>,
}

impl IconCache {
    pub fn new(ctx: &Context) -> Self {
        let (requests, jobs) = sync_channel(QUEUE);
        let (done, replies) = sync_channel(QUEUE);
        let ctx = ctx.clone();
        // Dropping the UI disconnects both channels and ends the worker.
        // If thread creation fails the table simply keeps its fallback sprites.
        let _ = std::thread::Builder::new()
            .name("winres-icons".into())
            .spawn(move || {
                let mut images = Cache::<String, Icon, 192>::new();
                while let Ok(key) = jobs.recv() {
                    let image = process_path(key).and_then(|path| {
                        if let Some(cached) = images.get(&path) {
                            return cached.clone();
                        }
                        let texture = extract(&path).map(|pixels| {
                            ctx.load_texture("process icon", pixels, TextureOptions::LINEAR)
                        });
                        images.insert(path, texture.clone());
                        texture
                    });
                    if done.send((key, image)).is_err() {
                        break;
                    }
                    ctx.request_repaint_after(Duration::from_millis(16));
                }
            });
        Self {
            requests,
            replies,
            processes: Cache::new(),
        }
    }

    /// Nonblocking, including the first call for an executable. Pending and
    /// unavailable icons use the same fallback and never requeue every frame.
    pub fn get(&mut self, pid: u32, started: u64, name: &str) -> Option<TextureId> {
        while let Ok((key, image)) = self.replies.try_recv() {
            if let Some(slot) = self.processes.get(&key) {
                *slot = image;
            }
        }
        if pid <= 4 || started == 0 || name.is_empty() {
            return None;
        }
        let key = (pid, started);
        if let Some(cached) = self.processes.get(&key) {
            return cached.as_ref().map(TextureHandle::id);
        }
        if self.requests.try_send(key).is_ok() {
            self.processes.insert(key, None);
        }
        None
    }
}

// Touches are O(1). Search for the oldest entry only on a miss at capacity.
struct Cache<K, V, const LIMIT: usize> {
    entries: HashMap<K, (u64, V)>,
    clock: u64,
}

impl<K: Clone + Eq + Hash, V, const LIMIT: usize> Cache<K, V, LIMIT> {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
        }
    }

    fn get(&mut self, key: &K) -> Option<&mut V> {
        let (last_used, value) = self.entries.get_mut(key)?;
        self.clock += 1;
        *last_used = self.clock;
        Some(value)
    }

    fn insert(&mut self, key: K, value: V) {
        if self.entries.len() >= LIMIT
            && !self.entries.contains_key(&key)
            && let Some((oldest, _)) = self.entries.iter().min_by_key(|(_, (age, _))| *age)
        {
            self.entries.remove(&oldest.clone());
        }
        self.clock += 1;
        self.entries.insert(key, (self.clock, value));
    }
}

fn process_path((pid, started): Process) -> Option<String> {
    // SAFETY: Query-only handle. The single exit below releases it.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let mut path = [0u16; 4096];
    let mut len = path.len() as u32;
    // SAFETY: All time fields are writable and path has len UTF-16 slots.
    // Verify identity before resolving the image of a potentially reused PID.
    let ok = unsafe {
        let matches = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user)
            != 0
            && (u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
                == started;
        let ok = matches
            && QueryFullProcessImageNameW(handle, PROCESS_NAME_NATIVE, path.as_mut_ptr(), &mut len)
                != 0;
        CloseHandle(handle);
        ok
    };
    if !ok {
        return None;
    }
    String::from_utf16(path.get(..len as usize)?).ok()
}

// Resolve the NT path to its local volume directly. A mapped network drive has
// a different device prefix (e.g. Mup), even if the Win32 name starts "Z:\".
fn local_executable(path: &str) -> Option<&str> {
    let (volume, rest) = path
        .strip_prefix(r"\Device\HarddiskVolume")?
        .split_once('\\')?;
    (!volume.is_empty()
        && volume.bytes().all(|b| b.is_ascii_digit())
        && !rest.contains([':', '/', '\0'])
        && rest.split('\\').all(|s| !matches!(s, "" | "." | ".."))
        && rest
            .as_bytes()
            .last_chunk::<4>()
            .is_some_and(|ext| ext.eq_ignore_ascii_case(b".exe")))
    .then_some(rest)
}

fn extract(path: &str) -> Option<ColorImage> {
    const ROOT: &str = r"\\?\GLOBALROOT";
    let relative = local_executable(path)?;
    // The prefix through the volume separator is guaranteed ASCII.
    let start = ROOT.len() + path.len() - relative.len();
    let mut file: Vec<_> = ROOT
        .encode_utf16()
        .chain(path.encode_utf16())
        .chain([0])
        .collect();
    // Reject links, mount points and offline/cloud placeholders before
    // traversing each component. GetFileAttributes failure also sets all bits.
    let skip = FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    for i in start..file.len() {
        if file[i] == b'\\' as u16 || file[i] == 0 {
            let delimiter = std::mem::replace(&mut file[i], 0);
            // SAFETY: The current prefix is a NUL-terminated local path.
            let attributes = unsafe { GetFileAttributesW(file.as_ptr()) };
            file[i] = delimiter;
            if attributes & skip != 0 {
                return None;
            }
        }
    }
    // SAFETY: Absolute local filename. AS_DATAFILE maps resources without
    // loading imports or executing code. No shell icon handlers are invoked.
    let module = unsafe { LoadLibraryExW(file.as_ptr(), null_mut(), LOAD_LIBRARY_AS_DATAFILE) };
    if module.is_null() {
        return None;
    }
    let mut icon: HICON = null_mut();
    // SAFETY: The enumeration callback is synchronous. It returns a private
    // HICON, which remains valid after releasing this resource-only mapping.
    unsafe {
        EnumResourceNamesW(
            module,
            RT_GROUP_ICON,
            Some(first_icon),
            (&raw mut icon) as isize,
        );
        FreeLibrary(module);
    }
    if icon.is_null() {
        return None;
    }
    let image = render(icon);
    // SAFETY: LoadImageW was called without LR_SHARED. We own this handle.
    unsafe { DestroyIcon(icon) };
    image
}

unsafe extern "system" fn first_icon(
    module: HMODULE,
    _: *const u16,
    name: *const u16,
    out: isize,
) -> i32 {
    // SAFETY: Windows provides a valid group resource ID while enumerating.
    // The caller supplied the address of a writable HICON in out.
    let icon = unsafe {
        LoadImageW(
            module,
            name,
            IMAGE_ICON,
            SIDE as i32,
            SIDE as i32,
            LR_DEFAULTCOLOR,
        )
    };
    unsafe { *(out as *mut HICON) = icon };
    i32::from(icon.is_null())
}

fn render(icon: HICON) -> Option<ColorImage> {
    // Render against both black and white. Their difference gives coverage
    // even for older AND-mask icons, which do not have an alpha channel.
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIDE as i32,
            biHeight: -((SIDE * 2) as i32), // top-down BGRA
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = null_mut();
    // SAFETY: This memory DC belongs to the worker. The selected DIB has
    // exactly two SIDE² images, each with DWORD-aligned rows. It is restored
    // and released before deleting the DC, including on a failed draw.
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() {
            DeleteDC(dc);
            return None;
        }
        let previous = SelectObject(dc, bitmap);
        let mut image = None;
        if !previous.is_null() && !bits.is_null() {
            let ptr = bits.cast::<u32>();
            std::slice::from_raw_parts_mut(ptr, PIXELS).fill(0xff000000);
            std::slice::from_raw_parts_mut(ptr.add(PIXELS), PIXELS).fill(0xffffffff);
            let side = SIDE as i32;
            let black = DrawIconEx(dc, 0, 0, icon, side, side, 0, null_mut(), DI_NORMAL);
            let white = DrawIconEx(dc, 0, side, icon, side, side, 0, null_mut(), DI_NORMAL);
            if GdiFlush() != 0 && black != 0 && white != 0 {
                let pixels = std::slice::from_raw_parts(ptr, PIXELS * 2);
                let (black, white) = pixels.split_at(PIXELS);
                let colors = black
                    .iter()
                    .zip(white)
                    .map(|(&b, &w)| composite(b, w))
                    .collect();
                image = Some(ColorImage::new([SIDE, SIDE], colors));
            }
        }
        if !previous.is_null() {
            SelectObject(dc, previous);
        }
        DeleteObject(bitmap);
        DeleteDC(dc);
        image
    }
}

fn composite(black: u32, white: u32) -> Color32 {
    let [b, g, r, _] = black.to_le_bytes();
    let [wb, wg, wr, _] = white.to_le_bytes();
    let alpha = 255
        - wb.saturating_sub(b)
            .max(wg.saturating_sub(g))
            .max(wr.saturating_sub(r));
    Color32::from_rgba_premultiplied(r.min(alpha), g.min(alpha), b.min(alpha), alpha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accepts_local_volume_executable_paths() {
        let path = r"\Device\HarddiskVolume17\Program Files\アプリ\Monitor.EXE";
        assert_eq!(
            local_executable(path),
            Some(r"Program Files\アプリ\Monitor.EXE")
        );
        for invalid in [
            r"\\server\share\monitor.exe",
            r"\Device\Mup\server\share\monitor.exe",
            r"\Device\HarddiskVolume\monitor.exe",
            r"\Device\HarddiskVolume2\..\Mup\monitor.exe",
            r"\Device\HarddiskVolume2\tools\monitor.exe:stream.exe",
            r"\Device\HarddiskVolume2\tools\monitor.dll",
            r"C:\Windows\explorer.exe",
        ] {
            assert!(local_executable(invalid).is_none());
        }
    }

    #[test]
    fn color_and_coverage_survive_black_white_composition() {
        assert_eq!(composite(0xff000000, 0xffffffff), Color32::TRANSPARENT);
        assert_eq!(
            composite(0x00ee7722, 0x00ee7722),
            Color32::from_rgb(238, 119, 34)
        );
        assert_eq!(
            composite(0x00804020, 0x00ffbf9f),
            Color32::from_rgba_premultiplied(128, 64, 32, 128)
        );
    }

    #[test]
    fn cache_evicts_the_cold_process_and_separates_reused_pids() {
        let mut cache = Cache::<Process, u8, 2>::new();
        cache.insert((21, 100), 1);
        cache.insert((34, 100), 2);
        assert_eq!(cache.get(&(21, 100)), Some(&mut 1));
        cache.insert((21, 200), 3);
        assert!(cache.get(&(34, 100)).is_none());
        assert_eq!(cache.get(&(21, 100)), Some(&mut 1));
        assert_eq!(cache.get(&(21, 200)), Some(&mut 3));
        assert_eq!(cache.entries.len(), 2);
    }

    #[test]
    fn mismatched_creation_time_never_resolves_a_reused_pid() {
        assert!(process_path((std::process::id(), u64::MAX)).is_none());
    }
}
