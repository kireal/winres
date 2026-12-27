//! Local display preferences only. Process names, filters, measurements and
//! window contents never enter this file. Snapshots don't read or save it.
use super::{CADENCES, WINDOWS};
use crate::process::{Column, Sort};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Preferences {
    pub millis: u64,
    pub history: u64,
    pub sensors: bool,
    pub motion: bool,
    pub byte_reactions: bool,
    pub byte: bool,
    pub lookback: u64,
    pub grouped: bool,
    pub topmost: bool,
    pub sort: Sort,
}
fn system_motion() -> bool {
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
            millis: 1000,
            history: 60,
            sensors: true,
            motion: system_motion(),
            // Existing motion=false settings apply only to chart transitions.
            byte_reactions: true,
            byte: true,
            lookback: 900,
            grouped: false,
            topmost: false,
            sort: Sort::default(),
        }
    }
}
fn location() -> Option<PathBuf> {
    let base = PathBuf::from(env::var_os("LOCALAPPDATA")?);
    base.is_absolute()
        .then(|| base.join("WinRes").join("preferences.ini"))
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
                "interval_ms" => {
                    p.millis = val
                        .parse()
                        .ok()
                        .filter(|v| CADENCES.contains(v))
                        .unwrap_or(p.millis)
                }
                "history_s" => {
                    p.history = val
                        .parse()
                        .ok()
                        .filter(|v| WINDOWS.contains(v))
                        .unwrap_or(p.history)
                }
                "gpu_sensors" => p.sensors = val.parse().unwrap_or(p.sensors),
                "motion" => p.motion = val.parse().unwrap_or(p.motion),
                "byte_reactions" => p.byte_reactions = val.parse().unwrap_or(p.byte_reactions),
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
            .and_then(|p| fs::read_to_string(p).ok())
            .map_or_else(Self::default, |text| Self::parse(&text))
    }
    fn encode(self) -> String {
        format!(
            "interval_ms={}\nhistory_s={}\ngpu_sensors={}\nmotion={}\nbyte_reactions={}\nbyte={}\nlookback_s={}\ngroup={}\npin={}\nsort={}\ndescending={}\n",
            self.millis,
            self.history,
            self.sensors,
            self.motion,
            self.byte_reactions,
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
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, self.encode())?;
        if let Err(err) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
        Ok(())
    }
    pub fn save(self) {
        if let Some(path) = location()
            && let Err(err) = self.save_to(&path)
        {
            eprintln!("Could not save WinRes preferences: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unrecognized_settings_do_not_change_defaults() {
        assert_eq!(
            Preferences::parse(
                "interval_ms=0\nhistory_s=-8\ngpu_sensors=e\ngrouping=1\nsort=TDP\n"
            ),
            Preferences::default()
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
    fn older_preferences_with_still_charts_keep_byte_interactive() {
        let p = Preferences::parse("interval_ms=5000\nhistory_s=3600\nmotion=false\nbyte=true\n");
        assert!(!p.motion && p.byte && p.byte_reactions);
        assert_eq!((p.millis, p.history), (5000, 3600));
        assert_eq!(Preferences::parse(&p.encode()), p);
    }
    #[test]
    fn local_settings_round_trip_even_with_sensor_opt_out() {
        let mut settings = Preferences {
            history: 900,
            sensors: false,
            motion: false,
            byte_reactions: false,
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
