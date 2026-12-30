use crate::history::Metric;

pub const DASH: &str = "—";
pub const GIB: f64 = (1u64 << 30) as f64;
pub fn hosts(total: usize) -> &'static str {
    if total == 1 { "host" } else { "hosts" }
}
pub fn gb(value: u64) -> String {
    format!("{:.1} GiB", value as f64 / GIB)
}
pub fn pair(used: u64, total: u64) -> String {
    if total == 0 {
        return DASH.into();
    }
    if total < (1 << 30) {
        return format!(
            "{:.1} / {:.0} MiB",
            used as f64 / 1_048_576.0,
            total as f64 / 1_048_576.0
        );
    }
    if used > 0 && used < 54_000_000 {
        return format!("{} / {}", sized(used), gb(total));
    }
    format!("{:.1} / {:.1} GiB", used as f64 / GIB, total as f64 / GIB)
}
pub fn sized(value: u64) -> String {
    match value {
        n if n >= 1 << 40 => format!("{:.2} TiB", n as f64 / (1u64 << 40) as f64),
        n if n >= 1 << 30 => format!("{:.2} GiB", n as f64 / GIB),
        n if n >= 1 << 20 => format!("{:.1} MiB", n as f64 / 1_048_576.0),
        n if n >= 1 << 10 => format!("{:.1} KiB", n as f64 / 1024.0),
        n => format!("{n} B"),
    }
}
pub fn rate(value: u64) -> String {
    format!("{}/s", sized(value))
}
pub fn rate_parts(value: u64) -> (String, &'static str) {
    let units = ["B/s", "KiB/s", "MiB/s", "GiB/s", "TiB/s"];
    let mut mantissa = value as f64;
    let mut i = 0;
    while mantissa >= 1024.0 && i < units.len() - 1 {
        i += 1;
        mantissa /= 1024.0;
    }
    let decimals = if i == 0 || mantissa >= 100.0 {
        0
    } else if mantissa >= 10.0 {
        1
    } else {
        2
    };
    (format!("{mantissa:.decimals$}"), units[i])
}
pub fn cores(value: f32) -> String {
    format!("{value:.2}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}
pub fn percent(value: Option<f32>) -> String {
    value.map_or_else(|| DASH.into(), |v| format!("{v:.1}%"))
}
pub fn watts(value: Option<f32>) -> String {
    value.map_or_else(|| DASH.into(), |v| format!("{v:.1} W"))
}
pub fn temp(value: Option<f32>) -> String {
    value.map_or_else(|| DASH.into(), |v| format!("{v:.0}°C"))
}
pub fn clock(mhz: u32) -> String {
    if mhz == 0 {
        DASH.into()
    } else if mhz < 1000 {
        format!("{mhz} MHz")
    } else {
        format!("{:.2} GHz", mhz as f32 / 1000.0)
    }
}
pub fn duration(t: u64) -> String {
    let d = t / 86400;
    let h = t / 3600 % 24;
    let m = t / 60 % 60;
    let s = t % 60;
    if d > 0 {
        format!("{d}d {h:02}h {m:02}m")
    } else {
        format!("{h:02}h {m:02}m {s:02}s")
    }
}
pub fn span(sec: u64) -> String {
    if sec >= 3600 && sec.is_multiple_of(3600) {
        format!("{}h", sec / 3600)
    } else if sec >= 60 && sec.is_multiple_of(60) {
        format!("{}m", sec / 60)
    } else if sec >= 60 {
        format!("{}m {:02}s", sec / 60, sec % 60)
    } else {
        format!("{sec}s")
    }
}
pub fn refresh(ms: u64) -> String {
    if ms < 1000 {
        format!("{} s", ms as f32 / 1000.0)
    } else {
        format!("{} s", ms / 1000)
    }
}
pub fn metric(kind: Metric, v: Option<f32>) -> String {
    match kind {
        Metric::Cpu | Metric::Gpu(_) | Metric::Memory | Metric::Commit | Metric::Vram(_) => {
            percent(v)
        }
        Metric::CpuTemp => temp(v),
        Metric::Power(_) | Metric::CpuPower | Metric::GpuPower => watts(v),
        _ => v.map_or_else(|| DASH.into(), |v| rate(v as u64)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn units_are_explicit_and_distinguish_idle_from_missing() {
        assert_eq!(rate_parts(0), ("0".into(), "B/s"));
        assert_eq!(rate_parts(1536), ("1.50".into(), "KiB/s"));
        assert_eq!(sized(2048), "2.0 KiB");
        assert_eq!(metric(Metric::Vram((0, 0)), None), DASH);
        assert_eq!(metric(Metric::CpuTemp, Some(64.9)), "65°C");
        assert_eq!(metric(Metric::CpuTemp, None), DASH);
        assert_eq!(percent(Some(0.0)), "0.0%");
        assert_eq!(span(900), "15m");
        assert_eq!(span(1800), "30m");
        assert_eq!(span(1803), "30m 03s");
        assert_eq!(span(3599), "59m 59s");
        assert_eq!(span(3600), "1h");
    }
}
