use super::{GIB, Value};

fn number(v: &Value, scale: f64, suffix: &str) -> String {
    v.as_f64()
        .map_or_else(|| "—".to_owned(), |n| format!("{:.1}{suffix}", n / scale))
}

fn date(v: &Value) -> String {
    let Some(ms) = v.as_i64() else {
        return "—".into();
    };
    stamp(ms)
}

pub(super) fn stamp(ms: i64) -> String {
    let Some(t) = crate::platform::timestamp(ms, false) else {
        return "—".into();
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}Z",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

pub(super) fn human(data: &Value) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    let query = data["command"].as_str().unwrap_or_default();
    let _ = writeln!(text, "Swarm · {query} · {}", date(&data["as_of_ms"]));
    if let Some(window) = data.get("window") {
        let _ = writeln!(
            text,
            "Window   {} → {}",
            date(&window["start_ms"]),
            date(&window["end_ms"])
        );
    }
    if let Some(need) = data.get("requirements") {
        let _ = writeln!(
            text,
            "{}   {} cores   {} GiB RAM   {} GiB disk   {} minimum coverage",
            need["profile"].as_str().unwrap_or("Requirements"),
            number(&need["cores"], 1., ""),
            number(&need["ram_gib"], 1., ""),
            number(&need["disk_gib"], 1., ""),
            number(&need["min_coverage_pct"], 1., "%")
        );
        if need["profile"].is_string() {
            let _ = writeln!(text, "Check GPU, software and operating system separately.");
        }
    }
    if let Some(note) = data["summary"].as_str() {
        let _ = writeln!(text, "{note}");
        for h in data["hosts"].as_array().into_iter().flatten() {
            let s = &h["summary"];
            let _ = write!(
                text,
                "#{} {}   {} CPU   {} CPU coverage",
                h["id"],
                h["name"].as_str().unwrap_or(""),
                number(&s["avg_cpu_pct"], 1., "%"),
                number(&s["cpu_coverage_pct"], 1., "%")
            );
            if s["fit_minutes"].is_number() {
                let _ = write!(
                    text,
                    "   {} of {} measured minutes fit   {} spare core-hours",
                    s["fit_minutes"],
                    s["eligible_minutes"],
                    number(&s["spare_core_hours"], 1., "")
                );
            } else {
                let _ = write!(text, "   {} min with process samples", s["process_minutes"]);
            }
            text.push('\n');
        }
        for e in data["events"].as_array().into_iter().flatten() {
            if let Some(line) = e["description"].as_str().filter(|line| *line != note) {
                let _ = writeln!(text, "  {line}");
            }
        }
        if let Some(apps) = data["apps"].as_array().filter(|v| !v.is_empty()) {
            let _ = writeln!(
                text,
                "Sampled CPU leaders by executable name · CPU is a share of each host when seen"
            );
            for app in apps {
                let _ = writeln!(
                    text,
                    "  {}   {} appearances",
                    app["name"].as_str().unwrap_or(""),
                    app["appearances"]
                );
                for h in app["hosts"].as_array().into_iter().flatten() {
                    let _ = writeln!(
                        text,
                        "    #{}   {} min   {} mean CPU   {} peak CPU   {} peak RAM",
                        h["id"],
                        h["minutes"],
                        number(&h["mean_pct_when_seen"], 1., "%"),
                        number(&h["peak_cpu_pct"], 1., "%"),
                        number(&h["peak_memory_bytes"], 1_048_576., " MiB")
                    );
                    if let Some(m) = h["memory_comparison"].as_object() {
                        let _ = writeln!(
                            text,
                            "      Mean sampled minute peaks   {} → {}   ({} / {} min seen in each half)",
                            number(&m["first_mean_peak_bytes"], 1_048_576., " MiB"),
                            number(&m["second_mean_peak_bytes"], 1_048_576., " MiB"),
                            m["first_minutes"],
                            m["second_minutes"]
                        );
                    }
                }
            }
        }
        return text;
    }
    if let Some(runs) = data["runs"].as_array() {
        for r in runs {
            let _ = writeln!(
                text,
                "#{}   {}   {} → {}   v{}   {} dropped",
                r["run"],
                r["state"].as_str().unwrap_or_default(),
                date(&r["started_ms"]),
                if r["ended_ms"].is_null() {
                    format!("last seen {}", date(&r["heartbeat_ms"]))
                } else {
                    date(&r["ended_ms"])
                },
                r["version"].as_str().unwrap_or(""),
                r["dropped"]
            );
        }
        return text;
    }
    let s = &data["swarm_latest"];
    if !s.is_null() {
        let _ = writeln!(
            text,
            "{} fresh   CPU {}   {} spare cores   {} RAM available   {} disk free",
            s["fresh_hosts"],
            number(&s["cpu_pct"], 1., "%"),
            number(&s["spare_cores"], 1., ""),
            number(&s["available_ram_bytes"], GIB, " GiB"),
            number(&s["free_disk_bytes"], GIB, " GiB")
        );
    }
    let s = &data["swarm"];
    if !s.is_null() {
        let _ = writeln!(
            text,
            "Measured across {} hosts   CPU {}   {} busy / {} observed core hours   RAM {} used",
            s["hosts_contributing"],
            number(&s["avg_cpu_pct"], 1., "%"),
            number(&s["busy_core_hours"], 1., ""),
            number(&s["observed_core_hours"], 1., ""),
            number(&s["avg_ram_used_pct"], 1., "%")
        );
        let _ = writeln!(
            text,
            "  Disk read {} / wrote {}   Network received {} / sent {}",
            number(&s["read_bytes"], GIB, " GiB"),
            number(&s["write_bytes"], GIB, " GiB"),
            number(&s["down_bytes"], GIB, " GiB"),
            number(&s["up_bytes"], GIB, " GiB")
        );
    }
    for h in data["hosts"].as_array().into_iter().flatten() {
        let _ = writeln!(
            text,
            "\n{}  #{}  {}  {}",
            h["name"].as_str().unwrap_or(""),
            h["id"],
            h["platform"].as_str().unwrap_or(""),
            h["processor"].as_str().unwrap_or("")
        );
        if h["nested"] == true {
            let _ = writeln!(text, "  Guest · excluded from Swarm totals");
        }
        if let Some(list) = h["sessions"].as_array() {
            for s in list {
                let _ = writeln!(
                    text,
                    "  Session #{}  run #{}   {} → {}   {}",
                    s["session"],
                    s["run"],
                    date(&s["started_ms"]),
                    date(&s["last_seen_ms"]),
                    s["reason"].as_str().unwrap_or_default()
                );
            }
        }
        if let Some(top) = h["processes"].as_array() {
            for p in top {
                let _ = writeln!(
                    text,
                    "  {:<25} {:>6} peak CPU   {:>10} peak RAM   last {}",
                    p["name"].as_str().unwrap_or(""),
                    number(&p["peak_cpu_pct"], 1., "%"),
                    number(&p["peak_memory_bytes"], GIB, " GiB"),
                    date(&p["last_ms"])
                );
            }
        }
        if !h["latest"].is_null() {
            let l = &h["latest"];
            let _ = writeln!(
                text,
                "  {} · {} ago   CPU {}   {} spare cores   {} RAM available   {} disk free",
                l["state"].as_str().unwrap_or(""),
                number(&l["age_seconds"], 1., "s"),
                number(&l["cpu_pct"], 1., "%"),
                number(&l["spare_cores"], 1., ""),
                number(&l["available_ram_bytes"], GIB, " GiB"),
                number(&l["free_disk_bytes"], GIB, " GiB")
            );
            let _ = writeln!(
                text,
                "  Disk ↓{} ↑{}   Network ↓{} ↑{}",
                number(&l["read_bps"], 1_048_576., " MiB/s"),
                number(&l["write_bps"], 1_048_576., " MiB/s"),
                number(&l["down_bps"], 1_048_576., " MiB/s"),
                number(&l["up_bps"], 1_048_576., " MiB/s")
            );
        }
        if let Some(spare) = h.get("spare_cores") {
            let _ = write!(
                text,
                "  Placement   {} spare cores   {} RAM   {} disk after recent load and holds",
                number(spare, 1., ""),
                number(&h["available_ram_gib"], 1., " GiB"),
                number(&h["free_disk_gib"], 1., " GiB")
            );
            if let Some(held) = h.get("reserved") {
                let _ = write!(
                    text,
                    "   reserved {} cores / {} RAM / {} disk",
                    number(&held["cores"], 1., ""),
                    number(&held["ram_gib"], 1., " GiB"),
                    number(&held["disk_gib"], 1., " GiB")
                );
            }
            text.push('\n');
        }
        let mut load = |r: &Value| {
            let _ = writeln!(
                text,
                "  {}   CPU {} avg / {} peak   {} spare cores avg   {} RAM minimum available   {} disk minimum free   {} covered",
                date(&r["start_ms"]),
                number(&r["avg_cpu_pct"], 1., "%"),
                number(&r["peak_cpu_pct"], 1., "%"),
                number(&r["avg_spare_cores"], 1., ""),
                number(&r["min_available_ram_bytes"], GIB, " GiB"),
                number(&r["min_free_disk_bytes"], GIB, " GiB"),
                number(&r["coverage_pct"], 1., "%")
            );
        };
        if !h["load"].is_null() {
            load(&h["load"]);
        }
        for r in h["buckets"].as_array().into_iter().flatten() {
            load(r);
        }
    }
    text
}
