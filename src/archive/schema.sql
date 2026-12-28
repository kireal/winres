-- All timestamps and durations are milliseconds. UTC bucket, host and session
-- form the reporting key. Separate coverage columns distinguish idle from
-- missing samples. Rates integrate into bytes, CPU into logical-core ms.
PRAGMA application_id = 0x4d525331;
PRAGMA user_version = 1;
CREATE TABLE runs(
    id INTEGER PRIMARY KEY,
    started_ms INTEGER NOT NULL, heartbeat_ms INTEGER NOT NULL,
    ended_ms INTEGER, version TEXT NOT NULL, dropped INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE hosts(
    id INTEGER PRIMARY KEY,
    token BLOB NOT NULL UNIQUE,
    name TEXT NOT NULL, platform TEXT NOT NULL, model TEXT, first_ms INTEGER NOT NULL
) STRICT;
CREATE TABLE sessions(
    id INTEGER PRIMARY KEY, host INTEGER NOT NULL REFERENCES hosts(id),
    run INTEGER NOT NULL REFERENCES runs(id), nested INTEGER NOT NULL,
    started_ms INTEGER NOT NULL, last_seen_ms INTEGER NOT NULL,
    ended_ms INTEGER, reason TEXT
) STRICT;
CREATE INDEX sessions_by_host ON sessions(host,last_seen_ms);
CREATE TABLE latest(
    host INTEGER PRIMARY KEY REFERENCES hosts(id),
    run INTEGER NOT NULL REFERENCES runs(id),
    session INTEGER NOT NULL REFERENCES sessions(id),
    state TEXT NOT NULL, at_ms INTEGER NOT NULL, period_ms INTEGER NOT NULL,
    cpus REAL, cpu_pct REAL, available_ram INTEGER, total_ram INTEGER,
    free_disk INTEGER, total_disk INTEGER,
    read_bps INTEGER, write_bps INTEGER, down_bps INTEGER, up_bps INTEGER
) STRICT;
CREATE TABLE load(
    host INTEGER NOT NULL REFERENCES hosts(id),
    bucket_ms INTEGER NOT NULL, session INTEGER NOT NULL REFERENCES sessions(id),
    width_ms INTEGER NOT NULL, first_ms INTEGER NOT NULL, last_ms INTEGER NOT NULL,
    observed_ms INTEGER NOT NULL, cpu_ms INTEGER NOT NULL,
    busy_core_ms REAL NOT NULL, capacity_core_ms REAL NOT NULL,
    peak_pct REAL, hot_ms INTEGER NOT NULL,
    ram_ms INTEGER NOT NULL, available_byte_ms REAL NOT NULL,
    min_available_ram INTEGER, total_byte_ms REAL NOT NULL,
    min_free_disk INTEGER, total_disk INTEGER, space_ms INTEGER NOT NULL,
    disk_ms INTEGER NOT NULL, read_bytes INTEGER NOT NULL, write_bytes INTEGER NOT NULL,
    network_ms INTEGER NOT NULL, down_bytes INTEGER NOT NULL, up_bytes INTEGER NOT NULL,
    digests INTEGER NOT NULL,
    PRIMARY KEY(host,bucket_ms,session,width_ms)
) WITHOUT ROWID, STRICT;
CREATE INDEX load_by_time ON load(bucket_ms);
CREATE TABLE processes(
    host INTEGER NOT NULL REFERENCES hosts(id), bucket_ms INTEGER NOT NULL,
    session INTEGER NOT NULL REFERENCES sessions(id), rank INTEGER NOT NULL,
    name TEXT NOT NULL, appearances INTEGER NOT NULL, last_ms INTEGER NOT NULL,
    cpu_pct_sum REAL NOT NULL, peak_pct REAL NOT NULL, peak_memory INTEGER NOT NULL,
    PRIMARY KEY(host,bucket_ms,session,rank)
) WITHOUT ROWID, STRICT;
CREATE INDEX processes_by_time ON processes(bucket_ms);
