use super::super::PowerSample;
use super::*;

const NOW: u64 = 1_700_000_000;

fn put_u32(to: &mut [u8], pos: usize, n: u32) {
    to[pos..pos + 4].copy_from_slice(&n.to_le_bytes());
}

/// Packed fixtures use the published SM2 layouts, with a gap between tables
/// so these tests also catch code that assumes contiguous sections.
fn fixture(v: u32, sensors: &[&str], rows: &[(u32, &str, &str, f64)]) -> Vec<u8> {
    let (header, sensor, reading) = if v == 1 {
        (44, 264, 316)
    } else {
        (48, 392, 460)
    };
    let readings = header + sensors.len() * sensor + 12;
    let mut data = vec![0; readings + rows.len() * reading];
    data[..4].copy_from_slice(b"HWiS");
    put_u32(&mut data, 4, v);
    put_u32(&mut data, 8, v - 1);
    data[12..20].copy_from_slice(&NOW.to_le_bytes());
    for (index, n) in [header, sensor, sensors.len(), readings, reading, rows.len()]
        .into_iter()
        .enumerate()
    {
        put_u32(&mut data, 20 + index * 4, n as u32);
    }
    if v == 2 {
        put_u32(&mut data, 44, 2000);
    }
    for (index, name) in sensors.iter().enumerate() {
        let start = header + index * sensor + 8;
        data[start..start + name.len()].copy_from_slice(name.as_bytes());
    }
    for (index, &(id, name, unit, value)) in rows.iter().enumerate() {
        let row = &mut data[readings + index * reading..];
        put_u32(row, 0, if unit.ends_with('W') { 5 } else { 1 });
        put_u32(row, 4, id);
        row[12..12 + name.len()].copy_from_slice(name.as_bytes());
        row[268..268 + unit.len()].copy_from_slice(unit.as_bytes());
        row[284..292].copy_from_slice(&value.to_le_bytes());
    }
    data
}

#[test]
fn package_and_psu_are_distinct_in_both_layouts() {
    for v in [1, 2] {
        let data = fixture(
            v,
            &[
                "CPU [#0]: Ryzen 9: Enhanced",
                "CPU [#0]: Ryzen 9",
                "CPU [#1]: Ryzen 9",
                "Corsair HX1500i",
            ],
            &[
                (0, "CPU Package Power", "W", 85.0),
                (0, "CPU (Tctl/Tdie)", "°C", 70.0),
                (1, "CPU Package Power", "W", 85.0),
                (2, "CPU Package Power (SMU)", "W", 50.0),
                (2, "CPU Package", "°F", 167.0),
                (3, "PSU Power Out", "W", 175.0),
                (3, "PSU Power In", "W", 190.0),
                (3, "PSU Power In (est)", "W", 195.0),
            ],
        );
        let values = parse(&data, NOW).unwrap();
        assert_eq!(values.cpu_watts, Some(135.0));
        assert_eq!(values.cpu_temp_c, Some(75.0));
        assert_eq!(values.total, Some((190.0, "HWiNFO PSU input")));
    }
}

#[test]
fn instantaneous_ryzen_temperature_precedes_average_and_excludes_unrelated_probes() {
    let groups = ["CPU [#0]: AMD Ryzen 9 9950X3D: Enhanced", "Motherboard EC"];
    let mut rows = [
        (0, "CPU (Tctl/Tdie)", "°C", 57.5),
        (0, "CPU Die (average)", "°C", 65.),
        (0, "CPU CCD1 (Tdie)", "°C", 80.),
        (0, "CPU (Tctl)", "°C", 90.),
        (0, "SoC Temperature", "°C", 93.),
        (1, "CPU Package", "°C", 99.),
    ];
    for _ in 0..2 {
        let values = parse(&fixture(2, &groups, &rows), NOW).unwrap();
        assert_eq!(values.cpu_temp_c, Some(57.5));
        assert_eq!(values.temp_source, Some("HWiNFO Tctl/Tdie"));
        rows.reverse();
    }
    let average = parse(&fixture(2, &groups, &rows[1..]), NOW).unwrap();
    assert_eq!(average.cpu_temp_c, Some(65.));
    assert_eq!(average.temp_source, Some("HWiNFO die average"));
    assert_eq!(
        parse(&fixture(2, &groups, &rows[2..]), NOW)
            .unwrap()
            .cpu_temp_c,
        None
    );
}

#[test]
fn sm2_uses_utf8_units_original_names_and_the_advertised_update_period() {
    let mut data = fixture(2, &["CPU [#0]: Ryzen"], &[(0, "CPU (Tdie)", "C", 122.)]);
    put_u32(&mut data, 8, 0);
    put_u32(&mut data, 44, 10_000);
    let row = u32_at(&data, 32).unwrap() as usize;
    data[row + 444..row + 447].copy_from_slice("°F".as_bytes());
    data[row + 316..row + 320].copy_from_slice(b"User");
    assert_eq!(parse(&data, NOW + 40).unwrap().cpu_temp_c, Some(50.));
    assert!(parse(&data, NOW + 41).is_none());
    // A label changed by the user cannot turn an unrelated channel into a die sensor.
    data[row + 12..row + 15].copy_from_slice(b"GPU");
    data[row + 316..row + 326].copy_from_slice(b"CPU (Tdie)");
    assert_eq!(parse(&data, NOW).unwrap().cpu_temp_c, None);
    for (field, size) in [(24, 391), (36, 459)] {
        let mut partial = data.clone();
        put_u32(&mut partial, field, size);
        assert!(parse(&partial, NOW).is_none());
    }
    assert_eq!(temperature(77., b"\xb0F"), Some(25.));
    assert_eq!(temperature(75., b"mC"), None);
    assert_eq!(temperature(0., b"C"), None);
    assert_eq!(temperature(32., b"F"), None);
    assert_eq!(temperature(-1., b"C"), None);
}

#[test]
fn psys_case_and_metered_psu_inputs_are_distinct_from_component_draw() {
    let groups = ["CPU [#0]: AMD APU", "Corsair HX1500i", "GPU [#0]: Graphics"];
    for label in ["Total System Power (Psys)", "Total System Power (PSys)"] {
        let rows = [
            (0, label, "W", 46.),
            (0, "CPU Package Power", "W", 24.),
            (1, "PSU Power In (est)", "W", 99.),
            (2, "Platform Power", "W", 66.),
        ];
        let values = parse(&fixture(2, &groups, &rows), NOW).unwrap();
        assert_eq!(values.total, Some((46., "HWiNFO Psys")));
        assert_eq!(values.cpu_watts, Some(24.));
        assert_eq!(
            parse(&fixture(2, &groups, &rows[1..]), NOW).unwrap().total,
            None
        );
    }

    let mut rows = [
        (1, "PSU Power in", "W", 310.),
        (1, "PSU Power Out", "W", 290.),
        (1, "PSU Power", "W", 285.),
        (1, "PSU Power (sum)", "W", 283.),
        (0, "CPU (Tctl/Tdie)", "°C", 63.),
    ];
    let native = PowerSample {
        total_watts: Some(275.),
        total_source: Some("Windows system rail"),
        cpu_temp_c: Some(41.),
        temp_source: Some("ACPI CPU zone"),
        ..Default::default()
    };
    for _ in 0..2 {
        let mut sample = native.clone();
        sample.merge_hwinfo(parse(&fixture(2, &groups, &rows), NOW).unwrap());
        assert_eq!(sample.total_watts, Some(310.));
        assert_eq!(sample.total_source, Some("HWiNFO PSU input"));
        assert_eq!(sample.cpu_temp_c, Some(63.));
        assert_eq!(sample.temp_source, Some("HWiNFO Tctl/Tdie"));
        rows.reverse();
    }
    let out = parse(&fixture(2, &groups, &rows[1..]), NOW).unwrap();
    assert_eq!(out.total, Some((290., "HWiNFO PSU output")));
    let sum = parse(&fixture(2, &groups, &rows[3..]), NOW).unwrap();
    assert_eq!(sum.total, Some((283., "HWiNFO PSU output sum")));
    let mut sample = native;
    sample.merge_hwinfo(sum);
    assert_eq!(sample.total_watts, Some(275.));
}

#[test]
fn rejects_partial_rails_unknown_values_and_ambiguous_psus() {
    let data = fixture(
        2,
        &["CPU [#0]: Ryzen 9", "GPU [#0]: Radeon", "PSU", "PSU 2"],
        &[
            (0, "CPU Package Power", "W", f64::NAN),
            (0, "CPU Package Power", "mW", 1500.0),
            (0, "CPU (Tctl/Tdie)", "°C", f64::INFINITY),
            (0, "Power (Input)", "W", 100.0),
            (1, "GPU Power", "W", 60.0),
            (2, "PSU Power (sum)", "W", 500.0),
            (2, "PSU Power Out", "W", 240.0),
            (3, "PSU Power Out", "W", 220.0),
        ],
    );
    let values = parse(&data, NOW).unwrap();
    assert_eq!(values.cpu_watts, None);
    assert_eq!(values.cpu_temp_c, None);
    assert_eq!(values.total, None);
}

#[test]
fn matches_only_unique_gpu_models_and_prefers_board_power() {
    let data = fixture(
        2,
        &[
            "GPU [#0]: NVIDIA GeForce RTX 5090",
            "GPU [#1]: Radeon RX 7800 XT",
            "GPU [#2]: Radeon RX 7800 XT",
        ],
        &[
            (0, "GPU ASIC Power", "W", 65.0),
            (0, "GPU Total Board Power", "W", 74.0),
            (0, "GPU Temperature", "°C", 42.0),
            (1, "GPU Power", "W", 55.0),
        ],
    );
    let sample = PowerSample {
        hwinfo_gpus: parse(&data, NOW).unwrap().gpus,
        ..Default::default()
    };
    let gpu = sample.gpu_fallback("nvidia geforce rtx 5090").unwrap();
    assert_eq!(gpu.power, Some((74.0, "HWiNFO board")));
    assert_eq!(gpu.temp_c, Some(42.0));
    assert!(sample.gpu_fallback("RTX 5090").is_none());
    assert!(sample.gpu_fallback("Radeon RX 7800 XT").is_none());
}

#[test]
fn gpu_scope_survives_merge_without_changing_native_or_system_readings() {
    use crate::telemetry::{Rail, Sample, gpu::GpuAdapter};
    let data = fixture(
        2,
        &["GPU [#0]: Graphics"],
        &[
            (0, "Total Board Power", "W", 74.0),
            (0, "GPU ASIC Power", "W", 55.0),
            (0, "GPU Temperature", "°C", 42.0),
        ],
    );
    let mut sample = Sample::default();
    sample.power.sharing = Sharing::Connected;
    sample.power.cpu_watts = Some(30.0);
    sample.power.hwinfo_gpus = parse(&data, NOW).unwrap().gpus;
    assert_eq!(
        sample.power.hwinfo_gpus[0].power,
        Some((74.0, "HWiNFO board"))
    );
    sample.gpu.adapters.push(GpuAdapter {
        name: "Graphics".into(),
        dedicated: true,
        ..Default::default()
    });
    for (label, expected) in [
        ("Total Board Power", "HWiNFO board"),
        ("GPU Total Board Power", "HWiNFO board"),
        ("GPU ASIC Power", "HWiNFO ASIC"),
        ("GPU Power", "HWiNFO GPU"),
    ] {
        let mut reading = sample.clone();
        let data = fixture(2, &["GPU [#0]: Graphics"], &[(0, label, "W", 53.0)]);
        reading.power.hwinfo_gpus = parse(&data, NOW).unwrap().gpus;
        reading.merge_sensors();
        let gpu = &reading.gpu.adapters[0];
        assert_eq!(gpu.power_source, Some(expected));
        assert_eq!(gpu.power_w, Some(53.0));
        assert_eq!(reading.power_reading(), (Rail::Components, Some(83.0)));
        assert_eq!(reading.power.total_watts, None);
    }
    // Native power remains authoritative even if HWiNFO fills temperature.
    for source in ["AMD ADL ASIC", "AMD ADL board", "NVIDIA NVML"] {
        let mut native = sample.clone();
        native.gpu.adapters[0].power_source = Some(source);
        native.gpu.adapters[0].power_w = Some(63.0);
        native.merge_sensors();
        let gpu = &native.gpu.adapters[0];
        assert_eq!(gpu.power_source, Some(source));
        assert_eq!(gpu.power_w, Some(63.0));
        assert_eq!(gpu.temp_c, Some(42.0));
    }
    sample.gpu.adapters[0].dedicated = false;
    sample.merge_sensors();
    let apu = &sample.gpu.adapters[0];
    assert_eq!(apu.temp_c, Some(42.0));
    assert_eq!((apu.power_w, apu.power_source), (None, None));
    assert_eq!(sample.power_reading(), (Rail::Package, Some(30.0)));
}

#[test]
fn ambiguous_gpu_aliases_do_not_hide_cpu_readings() {
    let mut data = fixture(
        2,
        &[
            "CPU [#0]: Intel(R) Core",
            "GPU [#0]: Graphics A",
            "GPU [#0]: Graphics B",
        ],
        &[
            (0, "CPU Package Power", "W", 83.5),
            (1, "GPU Power", "W", 45.0),
        ],
    );
    // A Windows-1252 registered sign is not valid UTF-8 on its own.
    data[48 + 8 + "CPU [#0]: Intel".len()] = 0xae;
    let values = parse(&data, NOW).unwrap();
    assert_eq!(values.cpu_watts, Some(83.5));
    assert!(values.gpus.is_empty());
}

#[test]
fn malformed_stale_or_unpublished_data_never_becomes_a_reading() {
    let data = fixture(2, &["PSU"], &[(0, "PSU Power", "W", 205.0)]);
    for end in 0..data.len() {
        assert!(parse(&data[..end], NOW).is_none());
    }
    for (offset, value) in [
        (0, 0x4445_4144),
        (4, 999),
        (20, 0),
        (24, 8),
        (28, u32::MAX),
        (32, 48),
        (36, 64),
        (40, u32::MAX),
        (48 + 392 + 12 + 4, 12),
    ] {
        let mut corrupt = data.clone();
        put_u32(&mut corrupt, offset, value);
        assert!(parse(&corrupt, NOW).is_none(), "offset {offset}");
    }
    assert!(parse(&data, NOW + 16).is_none());
    assert!(parse(&data, NOW - 10).is_none());
    assert_eq!(
        parse(&data, NOW).unwrap().total,
        Some((205.0, "HWiNFO PSU output"))
    );
}

#[test]
fn windows_mapping_is_reopened_after_a_producer_restart() {
    use std::ptr::null;
    use windows_sys::Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, INVALID_HANDLE_VALUE},
        System::{
            Memory::{CreateFileMappingW, FILE_MAP_WRITE, PAGE_READWRITE},
            Threading::CreateMutexW,
        },
    };
    let name = |kind: &str| {
        format!("Local\\WinresTest_{kind}_{}", std::process::id())
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let mutex = name("mutex");
    let mapping = name("mapping");
    // SAFETY: All objects belong to this test process. Create an isolated
    // pagefile-backed view (never the real HWiNFO mapping), copy a fixture
    // into it while no reader is active and close every handle and view.
    unsafe {
        let h = CreateMutexW(null(), 0, mutex.as_ptr());
        assert!(!h.is_null());
        let _owner = OwnedHandle::from_raw_handle(h);
        assert_ne!(GetLastError(), ERROR_ALREADY_EXISTS);
        let read = || snapshot(mutex.as_ptr(), mapping.as_ptr(), NOW);
        for watts in [42.0, 63.0] {
            assert_eq!(read().unwrap_err(), Sharing::Missing);
            let data = fixture(2, &["System"], &[(0, "Total System Power", "W", watts)]);
            let h = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null(),
                PAGE_READWRITE,
                0,
                data.len() as u32,
                mapping.as_ptr(),
            );
            assert!(!h.is_null());
            let file = OwnedHandle::from_raw_handle(h);
            assert_ne!(GetLastError(), ERROR_ALREADY_EXISTS);
            let v = MapViewOfFile(file.as_raw_handle(), FILE_MAP_WRITE, 0, 0, data.len());
            assert!(!v.Value.is_null());
            std::ptr::copy_nonoverlapping(data.as_ptr(), v.Value.cast(), data.len());
            UnmapViewOfFile(v);
            let output = parse(&read().unwrap(), NOW).unwrap();
            assert_eq!(output.total, Some((watts as f32, "HWiNFO system")));
        }
    }
}

#[test]
fn shared_memory_status_distinguishes_open_errors() {
    assert_eq!(open_error(ERROR_ACCESS_DENIED), Sharing::Denied);
    assert_eq!(open_error(ERROR_FILE_NOT_FOUND), Sharing::Missing);
    assert_eq!(open_error(1234), Sharing::Waiting);
    assert_ne!(Sharing::Waiting.label(), Sharing::Connected.label());
}
