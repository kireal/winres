-- ?1 host, ?2 inclusive start, ?3 exclusive end, ?4 UTC report width or 0.
-- ?5 includes guests in a host-specific report.
-- Clip an overlapping edge bucket proportionally by observed duration.
-- Minima and peaks stay conservative for partially covered minutes.
WITH slices AS (
  SELECT l.*,s.run,s.nested,
      CASE WHEN ?4=0 THEN ?2 ELSE (bucket_ms / ?4) * ?4 END AS interval_ms,
      1.0*(min(last_ms,?3)-max(first_ms,?2))/(last_ms-first_ms) AS w
  FROM load l JOIN sessions s ON s.id=l.session
  WHERE l.host=?1 AND (?5 OR NOT s.nested) AND bucket_ms>=?2-3600000 AND bucket_ms<?3
    AND last_ms>?2 AND first_ms<?3 AND last_ms>first_ms
)
SELECT interval_ms AS start_ms,
  CASE WHEN ?4=0 THEN ?3 ELSE min(?3,interval_ms+?4) END AS end_ms,
  max(?2,min(first_ms)) AS first_observation_ms,
  min(?3,max(last_ms)) AS last_observation_ms,
  round(sum(w*observed_ms)/1000.0,3) AS observed_s,
  round(100.0*sum(w*observed_ms) /
    (CASE WHEN ?4=0 THEN ?3-?2 ELSE min(?3,interval_ms+?4)-max(?2,interval_ms) END),2) AS coverage_pct,
  round(sum(w*cpu_ms)/1000.0,3) AS cpu_observed_s,
  round(sum(w*busy_core_ms)/1000.0,6) AS busy_core_s,
  round(sum(w*capacity_core_ms)/1000.0,6) AS capacity_core_s,
  round(100.0*sum(w*busy_core_ms)/nullif(sum(w*capacity_core_ms),0),3) AS avg_cpu_pct,
  round(sum(w*(capacity_core_ms-busy_core_ms))/nullif(sum(w*cpu_ms),0),3) AS avg_spare_cores,
  round(max(peak_pct),3) AS peak_cpu_pct,
  CASE WHEN sum(cpu_ms)>0 THEN round(sum(w*hot_ms)/1000.0,2) END AS cpu_at_least_80_s,
  round(sum(w*ram_ms)/1000.0,3) AS ram_observed_s,
  round(sum(w*total_byte_ms)/1073741824000.0,6) AS total_ram_gib_s,
  round(sum(w*available_byte_ms)/1073741824000.0,6) AS available_ram_gib_s,
  round(100.0*(1-sum(w*available_byte_ms)/nullif(sum(w*total_byte_ms),0)),3) AS avg_ram_used_pct,
  CAST(round(sum(w*available_byte_ms)/nullif(sum(w*ram_ms),0)) AS INTEGER) AS avg_available_ram_bytes,
  min(min_available_ram) AS min_available_ram_bytes,
  min(min_free_disk) AS min_free_disk_bytes,
  round(sum(w*space_ms)/1000.0,3) AS space_observed_s,
  round(sum(w*disk_ms)/1000.0,3) AS disk_observed_s,
  CASE WHEN sum(disk_ms)>0 THEN CAST(round(sum(w*read_bytes)) AS INTEGER) END AS read_bytes,
  CAST(round(1000.0*sum(w*read_bytes)/nullif(sum(w*disk_ms),0)) AS INTEGER) AS avg_read_bps,
  CASE WHEN sum(disk_ms)>0 THEN CAST(round(sum(w*write_bytes)) AS INTEGER) END AS write_bytes,
  CAST(round(1000.0*sum(w*write_bytes)/nullif(sum(w*disk_ms),0)) AS INTEGER) AS avg_write_bps,
  round(sum(w*network_ms)/1000.0,3) AS network_observed_s,
  CASE WHEN sum(network_ms)>0 THEN CAST(round(sum(w*down_bytes)) AS INTEGER) END AS down_bytes,
  CAST(round(1000.0*sum(w*down_bytes)/nullif(sum(w*network_ms),0)) AS INTEGER) AS avg_down_bps,
  CASE WHEN sum(network_ms)>0 THEN CAST(round(sum(w*up_bytes)) AS INTEGER) END AS up_bytes,
  CAST(round(1000.0*sum(w*up_bytes)/nullif(sum(w*network_ms),0)) AS INTEGER) AS avg_up_bps,
  max(width_ms)/1000 AS coarsest_bucket_s,
  max(w<1) AS includes_partial_bucket,
  count(DISTINCT session) AS session_count,
  count(DISTINCT run) AS run_count,
  min(nested) AS all_nested, max(nested) AS any_nested,
  sum(digests) AS process_samples
FROM slices GROUP BY interval_ms ORDER BY interval_ms
