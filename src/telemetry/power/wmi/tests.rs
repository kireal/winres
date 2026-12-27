use super::*;

fn sensor(parent: &str, kind: &str, name: &str, value: f32) -> Sensor {
    Sensor {
        parent: parent.into(),
        kind: kind.into(),
        name: name.into(),
        value,
    }
}

#[test]
fn amd_uses_the_die_instead_of_offset_control_or_hottest_ccd() {
    let mut rows = [
        sensor("/amdcpu/0", "Temperature", "Core (Tctl)", 82.),
        sensor("/amdcpu/0", "Temperature", "CCD1 (Tdie)", 91.),
        sensor("/amdcpu/0", "Temperature", "Core (Tdie)", 62.),
        sensor("/amdcpu/0", "Power", "Package", 79.),
    ];
    let result = select(Provider::Libre, &rows);
    assert_eq!(result.cpu_temp_c, Some((62., "LHM CPU Tdie")));
    assert_eq!(result.cpu_watts, Some((79., "LHM CPU package")));
    assert_eq!(result.total_watts, None);
    rows[2].name = "Core (Tctl/Tdie)".into();
    assert_eq!(
        select(Provider::Libre, &rows).cpu_temp_c,
        Some((62., "LHM CPU Tctl/Tdie"))
    );
}

#[test]
fn both_monitors_supply_package_values_with_provenance() {
    for (provider, label) in [
        (Provider::Open, "OHM CPU package"),
        (Provider::Libre, "LHM CPU package"),
    ] {
        let rows = [
            sensor("/intelcpu/0", "Temperature", "CPU Package", 54.),
            sensor("/intelcpu/0", "Power", "CPU Package", 48.),
            sensor("/intelcpu/0", "Power", "CPU Platform", 96.),
            sensor("/intelcpu/0", "Temperature", "CPU Core #1", 88.),
        ];
        assert_eq!(
            select(provider, &rows),
            Readings {
                cpu_temp_c: Some((54., label)),
                cpu_watts: Some((48., label)),
                total_watts: None
            }
        );
    }
}

#[test]
fn psu_output_requires_a_unique_direct_hardware_meter() {
    let mut rows = vec![
        sensor("/psu/corsair/0", "Power", "Total Output", 204.),
        sensor("/psu/corsair/0", "Power", "+12V", 196.),
        sensor("/psu/corsair/0", "Voltage", "Input", 230.),
        sensor("/gpu-nvidia/0", "Power", "Total watts", 108.),
    ];
    assert_eq!(select(Provider::Libre, &rows), Readings::default());
    rows.push(sensor("/psu/corsair/0", "Power", "Total watts", 207.));
    assert_eq!(
        select(Provider::Libre, &rows).total_watts,
        Some((207., "LHM PSU output"))
    );
    assert_eq!(select(Provider::Open, &rows), Readings::default());
    rows.push(sensor("/psu/msi/0", "Power", "PSU Out", 302.));
    assert_eq!(select(Provider::Libre, &rows).total_watts, None);
    assert_eq!(
        select(Provider::Libre, &rows[5..]).total_watts,
        Some((302., "LHM PSU output"))
    );
}

#[test]
fn malformed_foreign_and_unsupported_values_do_not_create_readings() {
    let rows = [
        sensor("/amdcpu/0/ccd/1", "Temperature", "CPU Package", 78.),
        sensor("/lpc/0", "Temperature", "CPU Package", 85.),
        sensor("/intelcpu/0", "Temperature", "CPU Package", 0.),
        sensor("/amdcpu/0", "Temperature", "Core (Tdie)", f32::NAN),
        sensor("/intelcpu/0", "Temperature", "CPU Package", 255.),
        sensor("/amdcpu/0", "Power", "Package", f32::INFINITY),
        sensor("/psu/msi/0", "Power", "PSU Out", -50.),
        sensor("/psu/corsair/xyz", "Power", "Total watts", 52.),
    ];
    assert_eq!(select(Provider::Libre, &rows), Readings::default());
}

#[test]
fn hottest_package_but_no_ambiguous_package_watts_on_multiple_sockets() {
    let rows = [
        sensor("/intelcpu/0", "Temperature", "CPU Package", 62.),
        sensor("/intelcpu/1", "Temperature", "CPU Package", 72.),
        sensor("/intelcpu/0", "Power", "CPU Package", 44.),
        sensor("/intelcpu/1", "Power", "CPU Package", 38.),
    ];
    let result = select(Provider::Libre, &rows);
    assert_eq!(result.cpu_temp_c, Some((72., "LHM CPU package")));
    assert_eq!(result.cpu_watts, None);
}

#[test]
fn disconnect_or_empty_query_clears_readings_and_slows_discovery() {
    let mut feed = Feed::default();
    let now = Instant::now();
    let live = Readings {
        cpu_temp_c: Some((54., "LHM CPU package")),
        ..Default::default()
    };
    for lost in [None, Some(Readings::default())] {
        feed.update(now, Some(live));
        assert_eq!(feed.next, Some(now + Duration::from_secs(2)));
        assert_eq!(feed.latest, live);
        feed.update(now + ACTIVE, lost);
        assert_eq!(feed.latest, Readings::default());
        let backoff = if lost.is_none() { ACTIVE } else { DISCOVERY };
        assert_eq!(feed.next, Some(now + ACTIVE + backoff));
        feed.update(now + ACTIVE + backoff, None);
        assert_eq!(feed.next, Some(now + ACTIVE + backoff + DISCOVERY));
    }
}

#[test]
#[ignore = "optional local WMI availability and cadence check"]
fn local_wmi_smoke() {
    let started = Instant::now();
    let mut sampler = Sampler::new();
    assert!(sampler.apartment.is_some());
    let first = sampler.sample();
    println!(
        "first {:?}, temperature={}, package={}, PSU={}",
        started.elapsed(),
        first.cpu_temp_c.is_some(),
        first.cpu_watts.is_some(),
        first.total_watts.is_some()
    );
    let due = (sampler.libre.next, sampler.open.next);
    let instant = Instant::now();
    for _ in 0..10000 {
        std::hint::black_box(sampler.sample());
    }
    println!("10,000 cached samples {:?}", instant.elapsed());
    assert_eq!(due, (sampler.libre.next, sampler.open.next));
    for (name, provider) in [("LHM", Provider::Libre), ("OHM", Provider::Open)] {
        let start = Instant::now();
        let Some(service) = connect(provider) else {
            println!("{name} not connected");
            continue;
        };
        let rows = query(&service).expect("sensor query failed");
        println!(
            "{name}: {} sensor rows in {:?}",
            rows.len(),
            start.elapsed()
        );
    }
}
