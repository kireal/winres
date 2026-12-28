-- The accumulator holds the complete minute, including any previously
-- flushed fractions. Keep the primary key and time index untouched.
INSERT INTO load (
    host, bucket_ms, session, width_ms, first_ms, last_ms, observed_ms,
    cpu_ms, busy_core_ms, capacity_core_ms, peak_pct, hot_ms,
    ram_ms, available_byte_ms, min_available_ram, total_byte_ms,
    min_free_disk, total_disk, space_ms, disk_ms, read_bytes, write_bytes,
    network_ms, down_bytes, up_bytes, digests
) VALUES (
    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
    ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26
) ON CONFLICT DO UPDATE SET
    first_ms=excluded.first_ms, last_ms=excluded.last_ms, observed_ms=excluded.observed_ms,
    cpu_ms=excluded.cpu_ms, busy_core_ms=excluded.busy_core_ms,
    capacity_core_ms=excluded.capacity_core_ms, peak_pct=excluded.peak_pct, hot_ms=excluded.hot_ms,
    ram_ms=excluded.ram_ms, available_byte_ms=excluded.available_byte_ms,
    min_available_ram=excluded.min_available_ram, total_byte_ms=excluded.total_byte_ms,
    min_free_disk=excluded.min_free_disk, total_disk=excluded.total_disk, space_ms=excluded.space_ms,
    disk_ms=excluded.disk_ms, read_bytes=excluded.read_bytes, write_bytes=excluded.write_bytes,
    network_ms=excluded.network_ms, down_bytes=excluded.down_bytes, up_bytes=excluded.up_bytes,
    digests=excluded.digests
