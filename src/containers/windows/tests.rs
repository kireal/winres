use super::*;

#[test]
fn docker_ps_keeps_full_ids_health_and_registry_references() {
    let id = "df38".repeat(16);
    let other = "12ab".repeat(16);
    let output = format!(
        "{id}\tapi-1\tregistry:5000/team/api:v3\tUp 3 hours (healthy)\r\n\
         {other}\tworker-1\tsha256:{id}\tUp 1 day (Paused)\n"
    );
    let rows = parse(output.as_bytes()).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id, id);
    assert_eq!(rows[0].name, "api-1");
    assert_eq!(rows[0].image, "registry:5000/team/api:v3");
    assert_eq!(rows[0].status, "Up 3 hours (healthy)");
    assert_eq!(rows[1].id, other);
    assert_eq!(rows[1].status, "Up 1 day (Paused)");
    assert_eq!(rows[1].cpu_pct, None);
    assert_eq!(rows[1].memory, None);
}

#[test]
fn empty_listing_is_distinct_from_invalid_or_truncated_output() {
    assert!(parse(b"").unwrap().is_empty());
    assert!(parse(b"\r\n").unwrap().is_empty());
    let id = "a".repeat(64);
    for bad in [
        "1234\tapp\timg\tUp".to_owned(),
        format!("{id}\tapp\timg"),
        format!("{id}\tapp\timg\tUp\n{id}\tother"),
        format!("{id}\tapp\timg\tUp\textra"),
        format!("{id}\tapp\timg\t\u{1b}Up"),
        format!("{}\tapp\timg\tUp", "z".repeat(64)),
    ] {
        assert!(parse(bad.as_bytes()).is_none());
    }
    assert!(parse(&[0xff]).is_none());
}

#[test]
fn optional_stats_only_run_after_a_nonempty_valid_listing() {
    for listing in [None, Some(Vec::new()), Some(b"bad response".to_vec())] {
        let engine = query("Desktop", listing, || panic!("unexpected stats call"));
        assert!(engine.rows.is_empty());
        assert!(engine.sampled_at.is_none());
    }
    let listing = format!("{}\tapi\timg\tUp 2 hours\n", "a".repeat(64)).into_bytes();
    let engine = query("Desktop", Some(listing), || None);
    assert_eq!(engine.rows[0].name, "api");
    assert_eq!(engine.rows[0].status, "Up 2 hours");
    assert_eq!(engine.rows[0].cpu_pct, None);
    assert!(engine.sampled_at.is_none());
}

#[test]
fn stats_match_full_ids_across_row_reordering_and_container_churn() {
    let id = "a".repeat(64);
    let second = format!("{}2", &id[..63]);
    let gone = "b".repeat(64);
    let new = format!("{}3", &id[..63]);
    let listing = format!("{id}\tapi\timg\tUp\n{second}\tdb\timg\tUp\n{gone}\told\timg\tUp\n");
    let stats = format!(
        "{second}\t0.00%\t512KiB / 1GiB\t2\t0B / 0B\r\n\
         {new}\t45.00%\t12MiB / 2GiB\t9\t1kB / 4B\r\n\
         {id}\t234.56%\t1.5MiB / 2GiB\t45\t2.51MB / 3.37kB\r\n"
    );
    let engine = query("Desktop", Some(listing.into_bytes()), || {
        Some(stats.into_bytes())
    });
    assert!(engine.sampled_at.is_some());
    assert_eq!(engine.rows.len(), 3);
    let row = &engine.rows[0];
    assert_eq!(row.cpu_pct, Some(234.56));
    assert_eq!(row.cpu_usec, None);
    assert_eq!((row.memory, row.limit), (Some(1_572_864), Some(2 << 30)));
    assert_eq!(row.pids, Some(45));
    assert_eq!((row.read, row.write), (Some(2_510_000), Some(3370)));
    let idle = &engine.rows[1];
    assert_eq!(idle.cpu_pct, Some(0.0));
    assert_eq!((idle.read, idle.write), (Some(0), Some(0)));
    assert_eq!(engine.rows[2].cpu_pct, None);
}

#[test]
fn private_working_set_and_partial_fields_preserve_missing_values() {
    let id = "9".repeat(64);
    let sample = |fields| {
        let mut row = Container {
            id: id.clone(),
            ..Default::default()
        };
        merge_stats(std::slice::from_mut(&mut row), &format!("{id}\t{fields}"));
        row
    };
    let windows = sample("3.21%\t25.5MiB\t--\t1.25GB / 0B");
    assert_eq!(windows.memory, Some(26_738_688));
    assert_eq!((windows.limit, windows.pids), (None, None));
    assert_eq!(windows.read, Some(1_250_000_000));
    let partial = sample("NaN%\t-- / 512MiB\t--\t-- / 64kB");
    assert_eq!((partial.cpu_pct, partial.memory), (None, None));
    assert_eq!(partial.limit, Some(512 << 20));
    assert_eq!((partial.read, partial.write), (None, Some(64_000)));
    for line in [
        "--\t-- / --\t--\t--",
        "0.00%\t0B / 0B\t0\t0B / 0B",
        "-2.00%\tbad\t-1\tbroken",
        "100.00%\t512KiB",
    ] {
        let r = sample(line);
        assert_eq!((r.cpu_pct, r.memory, r.limit), (None, None, None));
        assert_eq!((r.pids, r.read, r.write), (None, None, None));
    }
}

#[test]
fn cli_numbers_reject_overflow_unknown_units_and_invalid_values() {
    for value in [
        "", "--", "1", "1xb", "1TB/s", "-1MiB", "NaNB", "1e300GiB", "20EB",
    ] {
        assert_eq!(bytes(value), None, "{value}");
    }
    assert_eq!(bytes("1e+03kB"), Some(1_000_000));
    assert_eq!(bytes(" 4.5 KiB "), Some(4608));
}
