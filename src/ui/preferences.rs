//! Local display preferences only. Process names, filters, measurements and
//! window contents never enter this file. Snapshots don't read or save it.
use super::{CADENCES, Skin, ThemeKey, WINDOWS, tiles::Tiles};
use crate::process::{Column, Sort};
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
};

type Monitoring = (crate::archive::Mode, bool);

#[derive(Default)]
pub(super) struct MonitoringSave {
    failed: Option<(Monitoring, &'static str)>,
}
impl MonitoringSave {
    // Retry only on an explicit click. Keep the original pair across failures
    // so a second change also saves any outstanding edit to the other field.
    pub fn apply(
        &mut self,
        previous: Monitoring,
        selected: Monitoring,
        save: impl FnOnce(Monitoring) -> Result<(), &'static str>,
    ) {
        let baseline = self.failed.take().map_or(previous, |(before, _)| before);
        if baseline != selected
            && let Err(error) = save(baseline)
        {
            self.failed = Some((baseline, error));
        }
    }

    pub fn error(&self) -> Option<&'static str> {
        self.failed.map(|(_, error)| error)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Preferences {
    pub theme: ThemeKey,
    pub tiles: Tiles,
    pub millis: u64,
    pub history: u64,
    pub recording: crate::archive::Mode,
    pub background_swarm: bool,
    pub local_containers: bool,
    pub viewer_port: u16,
    pub viewer_host: String,
    pub sensors: bool,
    /// None follows Windows animation settings across launches.
    pub motion: Option<bool>,
    pub byte_reactions: Option<bool>,
    pub byte: bool,
    pub lookback: u64,
    pub grouped: bool,
    pub topmost: bool,
    pub sort: Sort,
}
pub(super) fn system_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut enabled = 1i32;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes a BOOL to the supplied pointer.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        )
    };
    ok == 0 || enabled != 0
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: ThemeKey::default(),
            tiles: Tiles::default(),
            millis: 1000,
            history: 60,
            recording: crate::archive::Mode::default(),
            background_swarm: false,
            local_containers: false,
            viewer_port: 8787,
            viewer_host: String::new(),
            sensors: true,
            motion: None,
            byte_reactions: Some(true),
            byte: true,
            lookback: 900,
            grouped: false,
            topmost: false,
            sort: Sort::default(),
        }
    }
}
fn location() -> Option<PathBuf> {
    Some(crate::support_dir().ok()?.join("preferences.ini"))
}

impl ThemeKey {
    /// Reading a theme for an agent must distinguish a new profile from
    /// an inaccessible one. In particular a dry run never creates a file.
    pub(crate) fn saved() -> Result<Self, &'static str> {
        let path = location().ok_or("Cannot find WinRes settings.")?;
        match Preferences::read(&path) {
            Ok(prefs) => Ok(prefs.theme),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err("Cannot read saved WinRes settings."),
        }
    }

    pub(crate) fn save(self) -> Result<bool, &'static str> {
        Preferences::save_settings(&crate::control::settings::Request {
            settings: crate::control::settings::Operation::Configure,
            theme: Some(self),
            ..Default::default()
        })
    }
}

impl Preferences {
    fn parse(text: &str) -> Self {
        let mut p = Self::default();
        for line in text.lines() {
            let Some((key, val)) = line.split_once('=') else {
                continue;
            };
            let val = val.trim();
            match key.trim() {
                "tiles" => p.tiles = Tiles::parse(val).unwrap_or(p.tiles),
                // A damaged or temporarily absent pack must not erase the
                // saved ID when an unrelated setting is written.
                "theme" => {
                    p.theme = val
                        .strip_prefix("local:")
                        .and_then(ThemeKey::parse)
                        .or_else(|| Skin::parse(val).map(Into::into))
                        .unwrap_or(p.theme);
                }
                "interval_ms" => {
                    p.millis = val
                        .parse()
                        .ok()
                        .filter(|v| CADENCES.contains(v))
                        .unwrap_or(p.millis)
                }
                "local_containers" => p.local_containers = val.parse().unwrap_or(false),
                "background_swarm" => p.background_swarm = val.parse().unwrap_or(false),
                "viewer_port" => {
                    p.viewer_port = val
                        .parse::<u16>()
                        .ok()
                        .filter(|n| *n >= 1024)
                        .unwrap_or(p.viewer_port)
                }
                "viewer_host" if crate::viewer::valid_host(val) => p.viewer_host = val.into(),
                "recording" => {
                    p.recording = crate::archive::Mode::parse(val).unwrap_or(p.recording)
                }
                "history_s" => {
                    p.history = val
                        .parse()
                        .ok()
                        .filter(|v| WINDOWS.contains(v))
                        .unwrap_or(p.history)
                }
                "gpu_sensors" => p.sensors = val.parse().unwrap_or(p.sensors),
                "motion" => p.motion = val.parse().ok(),
                "byte_reactions" => p.byte_reactions = val.parse().ok(),
                "byte" => p.byte = val.parse().unwrap_or(p.byte),
                "lookback_s" => {
                    p.lookback = val
                        .parse()
                        .ok()
                        .filter(|v| super::byte::WINDOWS.contains(v))
                        .unwrap_or(p.lookback)
                }
                "group" => p.grouped = val.parse().unwrap_or(p.grouped),
                "pin" => p.topmost = val.parse().unwrap_or(p.topmost),
                "sort" => {
                    if let Some(c) = Column::ALL.into_iter().find(|c| c.label() == val) {
                        p.sort.column = c
                    }
                }
                "descending" => p.sort.desc = val.parse().unwrap_or(p.sort.desc),
                _ => (),
            }
        }
        p
    }
    pub fn load() -> Self {
        location()
            .and_then(|path| Self::read(&path).ok())
            .unwrap_or_default()
    }
    fn read(path: &Path) -> io::Result<Self> {
        // A damaged line should not invalidate other settings.
        let bytes = fs::read(path)?;
        Ok(Self::parse(&String::from_utf8_lossy(&bytes)))
    }
    fn encode(&self) -> String {
        format!(
            "theme={}{}\ntiles={}\ninterval_ms={}\nhistory_s={}\nrecording={}\nbackground_swarm={}\nlocal_containers={}\nviewer_port={}\nviewer_host={}\ngpu_sensors={}\nmotion={}\nbyte_reactions={}\nbyte={}\nlookback_s={}\ngroup={}\npin={}\nsort={}\ndescending={}\n",
            if matches!(self.theme, ThemeKey::Local(_)) {
                "local:"
            } else {
                ""
            },
            self.theme.key(),
            self.tiles.encode(),
            self.millis,
            self.history,
            self.recording.label(),
            self.background_swarm,
            self.local_containers,
            self.viewer_port,
            self.viewer_host,
            self.sensors,
            self.motion
                .map_or("system", |on| if on { "true" } else { "false" }),
            self.byte_reactions
                .map_or("system", |on| if on { "true" } else { "false" }),
            self.byte,
            self.lookback,
            self.grouped,
            self.topmost,
            self.sort.column.label(),
            self.sort.desc
        )
    }
    fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            crate::platform::ensure_dir(parent)?;
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let tmp = path.with_extension(format!("{}.{stamp}.tmp", std::process::id()));
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        if let Err(err) = f
            .write_all(self.encode().as_bytes())
            .and_then(|_| fs::rename(&tmp, path))
        {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
        Ok(())
    }
    // An atomic rename protects readers. The directory lock also covers
    // reading and merging, so concurrent app windows keep disjoint edits.
    fn update_at(path: &Path, edit: impl FnOnce(&mut Self)) -> io::Result<()> {
        let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        crate::platform::ensure_dir(parent)?;
        let _guard = crate::config_lock::ConfigLock::acquire(parent)?;
        let mut current = match Self::read(path) {
            Ok(prefs) => prefs,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(err) => return Err(err),
        };
        let before = current.clone();
        edit(&mut current);
        if current != before {
            current.save_to(path)?;
        }
        Ok(())
    }

    fn update(edit: impl FnOnce(&mut Self)) -> Result<(), &'static str> {
        let path = location().ok_or("Cannot find WinRes settings.")?;
        Self::update_at(&path, edit).map_err(|err| match err.kind() {
            io::ErrorKind::WouldBlock => "Another WinRes change is in progress. Retry.",
            io::ErrorKind::PermissionDenied => {
                "Cannot save settings. Check the folder permissions."
            }
            _ => "Could not save settings. Check the WinRes folder and available space.",
        })
    }

    pub fn apply_settings(&mut self, r: &crate::control::settings::Request) {
        if let Some(v) = r.theme {
            self.theme = v;
        }
        if let Some(v) = r.interval_ms {
            self.millis = v;
        }
        if let Some(v) = r.recording {
            self.recording = v;
        }
        if let Some(v) = r.monitor {
            self.background_swarm = v == crate::control::settings::Monitor::Always;
        }
        if let Some(v) = r.byte {
            self.byte = v;
        }
        if let Some(v) = r.local_containers {
            self.local_containers = v;
        }
    }

    pub fn save_settings(r: &crate::control::settings::Request) -> Result<bool, &'static str> {
        let mut changed = false;
        Self::update(|p| {
            let before = p.clone();
            p.apply_settings(r);
            changed = *p != before;
        })?;
        Ok(changed)
    }

    pub fn save_local_containers(on: bool) -> Result<(), &'static str> {
        Self::update(|p| p.local_containers = on)
    }

    pub fn save_monitoring(
        previous: (crate::archive::Mode, bool),
        mode: crate::archive::Mode,
        background: bool,
    ) -> Result<(), &'static str> {
        Self::update(|p| {
            if previous.0 != mode {
                p.recording = mode;
            }
            if previous.1 != background {
                p.background_swarm = background;
            }
        })
    }

    pub fn save_viewer(port: u16, host: &str) -> Result<(), &'static str> {
        Self::update(|p| {
            p.viewer_port = port;
            p.viewer_host = host.to_owned();
        })
    }

    fn merge_display(&mut self, initial: &Self, closing: &Self) {
        // Only fields actually changed in this window are saved at exit.
        // Monitoring and viewer choices are already saved when applied.
        macro_rules! merge {
            ($($key:ident),+) => {
                $(if initial.$key != closing.$key { self.$key = closing.$key; })+
            };
        }
        merge!(
            theme,
            tiles,
            millis,
            history,
            sensors,
            motion,
            byte_reactions,
            byte,
            lookback,
            grouped,
            topmost,
            sort
        );
    }

    fn save_display_at(&self, path: &Path, initial: &Self) -> io::Result<()> {
        // At quit a simultaneous CLI edit might still be syncing its file.
        // Allow more time than an interactive edit, but still bound shutdown.
        let until = std::time::Instant::now() + std::time::Duration::from_millis(250);
        loop {
            match Self::update_at(path, |p| p.merge_display(initial, self)) {
                Err(e)
                    if e.kind() == io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < until =>
                {
                    continue;
                }
                other => return other,
            }
        }
    }
    /// Returns whether the file now holds these choices.
    pub fn save_display(&self, initial: &Self) -> bool {
        if self == initial {
            return true;
        }
        let Some(path) = location() else {
            return false;
        };
        self.save_display_at(&path, initial)
            .inspect_err(|e| eprintln!("Could not save WinRes display preferences: {e}"))
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_history_edit_can_be_retried_combined_or_undone() {
        use crate::archive::Mode;
        let mut pending = MonitoringSave::default();
        let initial = (Mode::Processes, true);
        let off = (Mode::Off, true);
        for target in [off, (Mode::Off, false)] {
            pending.apply(initial, off, |_| Err("busy"));
            assert_eq!(pending.error(), Some("busy"));
            let mut attempted = None;
            pending.apply(off, target, |baseline| {
                attempted = Some(baseline);
                Ok(())
            });
            assert_eq!(attempted, Some(initial));
            assert_eq!(pending.error(), None);
        }
        pending.apply(initial, off, |_| Err("busy"));
        pending.apply(off, initial, |_| panic!("undo should not write"));
        assert_eq!(pending.error(), None);
    }

    #[test]
    fn unrecognized_settings_do_not_change_defaults() {
        assert_eq!(
            Preferences::parse(
                "theme=missing\ninterval_ms=0\nhistory_s=-8\ngpu_sensors=e\ngrouping=1\nsort=TDP\n"
            ),
            Preferences::default()
        );
    }
    #[test]
    fn guide_starts_visible_and_respects_saved_visibility_across_themes() {
        assert!(Preferences::default().byte);
        assert!(Preferences::parse("interval_ms=5000\n").byte);
        for visible in [false, true] {
            let mut prefs = Preferences::parse(&format!("byte={visible}\n"));
            for theme in Skin::ALL {
                prefs.apply_settings(&crate::control::settings::Request {
                    theme: Some(theme.into()),
                    ..Default::default()
                });
                prefs = Preferences::parse(&prefs.encode());
                assert_eq!(prefs.byte, visible);
            }
        }
    }

    #[test]
    fn retired_theme_falls_back_without_losing_the_dashboard() {
        let saved =
            "tiles=-gpu:S,cpu:L,disk:M,network:L,power:M,memory:S\nbyte=false\nhistory_s=900\n";
        let prefs = Preferences::parse(&format!("theme=terminal\n{saved}"));
        assert_eq!(prefs.theme, Skin::Night.into());
        assert_eq!(prefs, Preferences::parse(saved));
        assert_eq!(prefs.history, 900);
        assert!(!prefs.byte);
        assert_ne!(prefs.tiles, Tiles::default());
        assert_eq!(Preferences::parse(&prefs.encode()), prefs);
    }

    #[test]
    fn theme_round_trips_and_only_an_explicit_change_wins_the_merge() {
        let legacy = Preferences::parse("interval_ms=5000\nbyte=false\n");
        assert_eq!(legacy.theme, Skin::Night.into());
        for theme in Skin::ALL {
            let mut disk = legacy.clone();
            disk.apply_settings(&crate::control::settings::Request {
                theme: Some(theme.into()),
                ..Default::default()
            });
            let mut closing = legacy.clone();
            closing.history = 900;
            disk.merge_display(&legacy, &closing);
            assert_eq!(disk.theme, theme.into());
            assert_eq!(Preferences::parse(&disk.encode()), disk);
            closing.theme = Skin::Expanse.into();
            disk.merge_display(&legacy, &closing);
            assert_eq!(disk.theme, Skin::Expanse.into());
            assert_eq!(disk.history, 900);
            assert_eq!(disk.millis, 5000);
            assert!(!disk.byte);
        }
    }
    #[test]
    fn layout_merges_independently_of_theme_and_cli_settings() {
        let initial = Preferences::default();
        let layout = Preferences::parse("tiles=-gpu:S,cpu:L,disk:M,network:L,power:M,memory:S");
        assert_ne!(layout.tiles, initial.tiles);
        let mut changed = initial.clone();
        changed.apply_settings(&crate::control::settings::Request {
            theme: Some(Skin::Winamp.into()),
            interval_ms: Some(500),
            ..Default::default()
        });
        for (mut disk, closing) in [(layout.clone(), &changed), (changed.clone(), &layout)] {
            disk.merge_display(&initial, closing);
            assert_eq!(disk.tiles, layout.tiles);
            assert_eq!(disk.theme, Skin::Winamp.into());
            assert_eq!(disk.millis, 500);
            assert_eq!(Preferences::parse(&disk.encode()), disk);
        }
        assert_eq!(
            Preferences::parse("tiles=cpu:S,cpu:L\ninterval_ms=500").tiles,
            initial.tiles
        );
    }

    #[test]
    fn every_graph_range_is_saved_independently_of_byte() {
        for seconds in WINDOWS {
            let prefs = Preferences::parse(&format!("history_s={seconds}\n"));
            assert_eq!(prefs.history, seconds);
            assert_eq!(prefs.lookback, Preferences::default().lookback);
        }
    }
    #[test]
    fn unrelated_changes_preserve_system_motion_and_explicit_overrides() {
        for motion in [None, Some(false), Some(true)] {
            let settings = Preferences {
                millis: 500,
                motion,
                ..Default::default()
            };
            assert_eq!(Preferences::parse(&settings.encode()), settings);
        }
        assert_eq!(Preferences::parse("motion=bad").motion, None);
        assert_eq!(Preferences::parse("motion=system").motion, None);
    }
    #[test]
    fn older_preferences_keep_byte_independent_of_chart_motion() {
        let mut prefs =
            Preferences::parse("interval_ms=5000\nhistory_s=3600\nmotion=false\nbyte=true\n");
        assert_eq!(prefs.motion, Some(false));
        assert_eq!(prefs.byte_reactions, Some(true));
        assert!(prefs.byte);
        assert!(!prefs.background_swarm);
        assert_eq!(prefs.recording, crate::archive::Mode::Off);
        assert_eq!((prefs.millis, prefs.history), (5000, 3600));
        for choice in [None, Some(true), Some(false)] {
            prefs.byte_reactions = choice;
            assert_eq!(Preferences::parse(&prefs.encode()), prefs);
        }
    }
    #[test]
    fn two_windows_merge_independent_edits_and_a_busy_lock_fails_closed() {
        let dir = std::env::temp_dir().join(format!("winres-edit-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("preferences.ini");
        let original = Preferences::default();
        original.save_to(&path).unwrap();
        let closing = Preferences {
            millis: 5000,
            grouped: true,
            ..original.clone()
        };
        let guard = crate::config_lock::ConfigLock::acquire(&dir).unwrap();
        let busy = Preferences::update_at(&path, |_| panic!("edit without a lock"));
        assert_eq!(busy.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        drop(guard);
        let edits: [fn(&mut Preferences); 3] = [
            |p| p.background_swarm = true,
            |p| p.viewer_port = 9777,
            |p| p.history = 900,
        ];
        let begin = std::sync::Barrier::new(edits.len());
        std::thread::scope(|threads| {
            for edit in edits {
                let path = &path;
                let begin = &begin;
                threads.spawn(move || {
                    begin.wait();
                    for _ in 0..10 {
                        match Preferences::update_at(path, edit) {
                            Ok(()) => return,
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                            Err(e) => panic!("{e}"),
                        }
                    }
                    panic!("settings never became available");
                });
            }
        });
        let lock = crate::config_lock::ConfigLock::acquire(&dir).unwrap();
        std::thread::scope(|threads| {
            threads.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(35));
                drop(lock);
            });
            closing.save_display_at(&path, &original).unwrap();
        });
        let result = Preferences::parse(&fs::read_to_string(&path).unwrap());
        assert_eq!(
            result,
            Preferences {
                background_swarm: true,
                viewer_port: 9777,
                history: 900,
                ..closing
            }
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_text_preserves_valid_preferences_on_edit() {
        let dir = std::env::temp_dir().join(format!("winres-pref-damage-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("preferences.ini");
        fs::write(
            &file,
            b"history_s=900\nviewer_host=\xff\ninterval_ms=5000\n",
        )
        .unwrap();
        Preferences::update_at(&file, |p| p.viewer_port = 9000).unwrap();
        let after = Preferences::read(&file).unwrap();
        assert_eq!(
            (after.history, after.millis, after.viewer_port),
            (900, 5000, 9000)
        );
        assert!(after.viewer_host.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn local_settings_round_trip_even_with_sensor_opt_out() {
        let mut settings = Preferences {
            history: 900,
            recording: crate::archive::Mode::Processes,
            viewer_port: 9800,
            viewer_host: "monitor.example.org".into(),
            background_swarm: true,
            sensors: false,
            motion: Some(false),
            millis: 500,
            grouped: true,
            ..Default::default()
        };
        let file =
            std::env::temp_dir().join(format!("winres-pref-check-{}.ini", std::process::id()));
        for column in Column::ALL {
            settings.sort.column = column;
            settings.save_to(&file).unwrap();
            assert_eq!(
                Preferences::parse(&fs::read_to_string(&file).unwrap()),
                settings
            );
        }
        fs::remove_file(file).unwrap();
    }
}
