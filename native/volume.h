// Report the user-writable startup volume. External disks and APFS
// siblings can share capacity, so never sum them to place a workload.
#pragma once
#include <stdbool.h>
#include <stdint.h>
#include <sys/mount.h>

static inline bool system_space(uint64_t out[2]) {
    struct statfs data;
    if (statfs("/System/Volumes/Data", &data) && statfs("/", &data)) return false;
    if (!data.f_bsize || !data.f_blocks || data.f_bavail > data.f_blocks ||
        data.f_blocks > UINT64_MAX / data.f_bsize) return false;
    out[0] = data.f_bavail * data.f_bsize;
    out[1] = data.f_blocks * data.f_bsize;
    return true;
}
