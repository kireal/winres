//! Discover a running Docker Desktop or Windows Engine through its local pipe.
//! No PATH lookup, user contexts, engine startup, or per-container commands.

use super::{Container, Engine, run};
use std::{
    collections::HashMap,
    fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, ERROR_SEM_TIMEOUT, GetLastError, MAX_PATH,
        },
        Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW},
        System::{
            Pipes::{NMPWAIT_NOWAIT, WaitNamedPipeW},
            WindowsProgramming::DRIVE_FIXED,
        },
        UI::Shell::{
            CSIDL_FLAG_DONT_VERIFY, CSIDL_PROGRAM_FILES, SHGFP_TYPE_CURRENT, SHGetFolderPathW,
        },
    },
    core::w,
};

const HOST: &str = "npipe:////./pipe/docker_engine";
const LIST: &[&str] = &[
    "-H",
    HOST,
    "ps",
    "--no-trunc",
    "--format",
    "{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.Status}}",
];
const STATS: &[&str] = &[
    "-H",
    HOST,
    "stats",
    "--no-stream",
    "--no-trunc",
    "--format",
    "{{.ID}}\t{{.CPUPerc}}\t{{.MemUsage}}\t{{.PIDs}}\t{{.BlockIO}}",
];

fn local_pipe() -> Result<(), u32> {
    // SAFETY: w! produces a terminated local pipe name. The availability
    // probe waits at most 1 ms, and returns immediately if no pipe exists.
    if unsafe { WaitNamedPipeW(w!("\\\\.\\pipe\\docker_engine"), NMPWAIT_NOWAIT) } == 0 {
        // SAFETY: Inspect the failure on the same thread before another call.
        return Err(unsafe { GetLastError() });
    }
    Ok(())
}

pub(super) fn collect() -> Vec<Engine> {
    if let Err(code) = local_pipe() {
        return match code {
            ERROR_ACCESS_DENIED => unavailable("Local Docker access denied"),
            ERROR_PIPE_BUSY | ERROR_SEM_TIMEOUT => unavailable("Local Docker engine busy"),
            _ => Vec::new(),
        };
    }
    let Some((cli, name)) = docker_cli() else {
        return unavailable("System Docker CLI unavailable");
    };
    let listing = run(&cli, LIST, Duration::from_millis(1500));
    vec![query(name, listing, || {
        // Docker can exit between the listing and the optional sample.
        local_pipe().ok()?;
        run(&cli, STATS, Duration::from_millis(2500))
    })]
}

fn query(name: &str, listing: Option<Vec<u8>>, stats: impl FnOnce() -> Option<Vec<u8>>) -> Engine {
    let mut engine = Engine {
        name: name.into(),
        ..Default::default()
    };
    match listing {
        None => engine.status = Some("Local Docker engine unavailable".into()),
        Some(output) => match parse(&output) {
            Some(rows) => engine.rows = rows,
            None => engine.status = Some("Incomplete Docker response".into()),
        },
    }
    // Docker collects a CPU delta even in no-stream mode. Give that single
    // batch a separate budget and retain the listing on timeout or failure.
    if !engine.rows.is_empty()
        && let Some(output) = stats()
        && let Ok(text) = std::str::from_utf8(&output)
    {
        engine.sampled_at = Some(Instant::now());
        merge_stats(&mut engine.rows, text);
    }
    engine
}

fn unavailable(message: &str) -> Vec<Engine> {
    vec![Engine {
        name: "Windows · Docker".into(),
        status: Some(message.into()),
        ..Default::default()
    }]
}

fn docker_cli() -> Option<(String, &'static str)> {
    let mut folder = [0_u16; MAX_PATH as usize];
    // SAFETY: The shell writes at most MAX_PATH UTF-16 units. Do not create
    // or verify directories until we know the path is on a fixed local drive.
    let hr = unsafe {
        SHGetFolderPathW(
            null_mut(),
            (CSIDL_PROGRAM_FILES | CSIDL_FLAG_DONT_VERIFY) as i32,
            null_mut(),
            SHGFP_TYPE_CURRENT as u32,
            folder.as_mut_ptr(),
        )
    };
    if hr != 0 || folder[1..3] != [b':' as u16, b'\\' as u16] {
        return None;
    }
    let root = [folder[0], folder[1], folder[2], 0];
    // SAFETY: root is a terminated drive root with a trailing backslash.
    if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
        return None;
    }
    let end = folder.iter().position(|&c| c == 0)?;
    let base = PathBuf::from(String::from_utf16(&folder[..end]).ok()?);
    [
        (r"Docker\Docker\resources\bin\docker.exe", "Docker Desktop"),
        (r"Docker\docker.exe", "Windows · Docker"),
    ]
    .into_iter()
    .find_map(|(suffix, name)| {
        let path = base.join(suffix);
        regular_file(&path).then_some(())?;
        Some((path.into_os_string().into_string().ok()?, name))
    })
}

// Check each directory before entering it, including Docker Desktop's bin
// directory. A junction could otherwise point outside Program Files.
fn regular_file(path: &Path) -> bool {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        if current.parent().is_some()
            && !fs::symlink_metadata(&current)
                .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
        {
            return false;
        }
    }
    current.is_file()
}

fn tab_fields<const N: usize>(line: &str) -> Option<[&str; N]> {
    let mut fields = line.split('\t');
    let mut values = [""; N];
    for value in &mut values {
        *value = fields.next()?;
    }
    fields.next().is_none().then_some(values)
}

fn parse(output: &[u8]) -> Option<Vec<Container>> {
    let text = std::str::from_utf8(output).ok()?;
    let mut rows = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let [id, name, image, status] = tab_fields(line)?;
        if id.len() != 64
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || [name, image, status]
                .iter()
                .any(|v| v.is_empty() || v.contains(char::is_control))
        {
            return None;
        }
        rows.push(Container {
            id: id.into(),
            name: name.into(),
            image: image.into(),
            status: status.into(),
            ..Default::default()
        });
    }
    Some(rows)
}

fn merge_stats(rows: &mut [Container], text: &str) {
    // The two calls may differ in order or membership. Never attach a new
    // container's measurements to its predecessor with the same name.
    let mut samples = HashMap::new();
    for line in text.lines() {
        if let Some([id, cpu, memory, pids, io]) = tab_fields(line)
            && id.len() == 64
        {
            samples.insert(id, (cpu, memory, pids, io));
        }
    }
    for row in rows {
        let Some((cpu, memory, pids, io)) = samples.remove(row.id.as_str()) else {
            continue;
        };
        // Linux: Docker's working set excludes inactive file cache. Native
        // Windows containers report just a private working set, without PIDs.
        if let Some((used, limit)) = memory.split_once('/') {
            let (used, limit) = (bytes(used), bytes(limit));
            // A container that exited mid-query can yield a zeroed sample.
            if used == Some(0) && limit == Some(0) {
                continue;
            }
            row.memory = used;
            row.limit = limit.filter(|&n| n != 0);
        } else {
            row.memory = bytes(memory);
        }
        row.cpu_pct = cpu
            .strip_suffix('%')
            .and_then(|n| n.parse::<f32>().ok())
            .filter(|n| n.is_finite() && *n >= 0.0);
        row.pids = pids.parse().ok();
        if let Some((read, write)) = io.split_once('/') {
            // The CLI rounds cumulative I/O to three significant digits.
            // Rates derived from successive snapshots are approximate.
            row.read = bytes(read);
            row.write = bytes(write);
        }
    }
}

fn bytes(text: &str) -> Option<u64> {
    let text = text.trim();
    let end = text.rfind(|c: char| c.is_ascii_digit())? + 1;
    let value = text[..end].parse::<f64>().ok()?;
    let scale: u64 = match text[end..].trim() {
        "B" => 1,
        "kB" | "KB" => 1000,
        "MB" => 1000_u64.pow(2),
        "GB" => 1000_u64.pow(3),
        "TB" => 1000_u64.pow(4),
        "PB" => 1000_u64.pow(5),
        "EB" => 1000_u64.pow(6),
        "KiB" | "kiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        "TiB" => 1 << 40,
        "PiB" => 1 << 50,
        "EiB" => 1 << 60,
        _ => return None,
    };
    let n = (value * scale as f64).round();
    (value >= 0.0 && n < u64::MAX as f64).then_some(n as u64)
}

#[cfg(test)]
mod tests;
