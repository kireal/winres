-- Keep older load evidence as additive, per-session UTC hours indefinitely.
INSERT INTO load
SELECT host, (bucket_ms/3600000)*3600000 AS hour, session, 3600000,
    min(first_ms), max(last_ms), sum(observed_ms), sum(cpu_ms),
    sum(busy_core_ms), sum(capacity_core_ms), max(peak_pct), sum(hot_ms),
    sum(ram_ms), sum(available_byte_ms), min(min_available_ram), sum(total_byte_ms),
    min(min_free_disk), max(total_disk), sum(space_ms),
    sum(disk_ms), sum(read_bytes), sum(write_bytes),
    sum(network_ms), sum(down_bytes), sum(up_bytes), sum(digests)
FROM load WHERE bucket_ms < ?1 AND width_ms=60000
GROUP BY host, hour, session
