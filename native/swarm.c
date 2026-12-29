// MacRes Swarm sampler. This short-lived, unprivileged program reads local
// counters only. It has no network code. One request yields one line on
// stdout. A closed or idle SSH channel ends the program.
#include <CoreFoundation/CoreFoundation.h>
#include <IOKit/IOKitLib.h>
#include <inttypes.h>
#include <mach/mach.h>
#include <math.h>
#include <net/if.h>
#include <net/if_mib.h>
#include <net/if_types.h>
#include <poll.h>
#include <stdbool.h>
#include <stdio.h>
#include <string.h>
#include <sys/sysctl.h>
#include <time.h>
#include <unistd.h>
#include "volume.h"
#include "tasks.h"

#define DEVICES 96
typedef struct {
    uint64_t id, in, out;
} Entry;

typedef struct {
    size_t n;
    Entry entries[DEVICES];
    bool incomplete;
} Devices;

static void add(Devices *set, uint64_t id, uint64_t in, uint64_t out) {
    if (set->n == DEVICES) set->incomplete = true;
    else set->entries[set->n++] = (Entry){id, in, out};
}

static void traffic(Devices *net) {
    int count = 0;
    size_t size = sizeof(count);
    int root[] = {CTL_NET, PF_LINK, NETLINK_GENERIC, IFMIB_SYSTEM, IFMIB_IFCOUNT};
    if (sysctl(root, 5, &count, &size, NULL, 0)) return;
    for (int i = 1; i <= count; ++i) {
        int mib[] = {CTL_NET, PF_LINK, NETLINK_GENERIC, IFMIB_IFDATA, i, IFDATA_GENERAL};
        struct ifmibdata data = {0};
        size = sizeof(data);
        if (sysctl(mib, 6, &data, &size, NULL, 0) || size != sizeof(data)) continue;
        if (data.ifmd_data.ifi_type == IFT_ETHER && (data.ifmd_flags & IFF_UP)
            && strncmp(data.ifmd_name, "vmenet", 6) != 0)
            add(net, i, data.ifmd_data.ifi_ibytes, data.ifmd_data.ifi_obytes);
    }
}

static bool counter(CFDictionaryRef stats, CFStringRef name, uint64_t *out) {
    CFNumberRef n = CFDictionaryGetValue(stats, name);
    return n && CFGetTypeID(n) == CFNumberGetTypeID()
        && CFNumberGetValue(n, kCFNumberSInt64Type, out);
}

static void storage(Devices *disk) {
    io_iterator_t drivers;
    if (IOServiceGetMatchingServices(kIOMainPortDefault,
        IOServiceMatching("IOBlockStorageDriver"), &drivers) != KERN_SUCCESS) return;
    io_object_t driver;
    while ((driver = IOIteratorNext(drivers))) {
        CFTypeRef details = IORegistryEntrySearchCFProperty(driver, kIOServicePlane,
            CFSTR("Device Characteristics"), NULL,
            kIORegistryIterateRecursively | kIORegistryIterateParents);
        CFTypeRef model = details && CFGetTypeID(details) == CFDictionaryGetTypeID()
            ? CFDictionaryGetValue(details, CFSTR("Product Name")) : NULL;
        if (!model || !CFEqual(model, CFSTR("Disk Image"))) {
            CFTypeRef stats = IORegistryEntryCreateCFProperty(driver, CFSTR("Statistics"), NULL, 0);
            uint64_t id, in, out;
            if (stats && CFGetTypeID(stats) == CFDictionaryGetTypeID()
                && counter(stats, CFSTR("Bytes (Read)"), &in)
                && counter(stats, CFSTR("Bytes (Write)"), &out)
                && IORegistryEntryGetRegistryEntryID(driver, &id) == KERN_SUCCESS)
                add(disk, id, in, out);
            if (stats) CFRelease(stats);
        }
        if (details) CFRelease(details);
        IOObjectRelease(driver);
    }
    if (!IOIteratorIsValid(drivers)) disk->incomplete = true;
    IOObjectRelease(drivers);
}

// Calculate deltas per device so hot-plugging a drive or reconnecting a link
// can never turn a cumulative counter into a throughput spike.
static void print_delta(const Devices *now, const Devices *prev) {
    uint64_t in = 0, out = 0;
    if (!now->n || now->n != prev->n || now->incomplete || prev->incomplete) goto missing;
    for (size_t i = 0; i < now->n; ++i) {
        Entry a = now->entries[i];
        size_t j = 0;
        while (j < prev->n && prev->entries[j].id != a.id) ++j;
        if (j == prev->n) goto missing;
        Entry b = prev->entries[j];
        if (a.in < b.in || a.out < b.out) goto missing;
        in += a.in - b.in;
        out += a.out - b.out;
    }
    printf(" %" PRIu64 "B %" PRIu64 "B", in, out);
    return;
missing:
    printf(" - -");
}

static void print_cpu(mach_port_t host) {
    // Use the same per-core source as the app. The aggregate
    // HOST_CPU_LOAD_INFO call can repeat a cached result at 0.5 s.
    static host_cpu_load_info_data_t prev;
    static natural_t previous_cores;
    host_cpu_load_info_data_t now = {0};
    processor_info_array_t raw = NULL;
    mach_msg_type_number_t count = 0;
    natural_t cores = 0;
    if (host_processor_info(host, PROCESSOR_CPU_LOAD_INFO, &cores, &raw, &count) != KERN_SUCCESS) {
        previous_cores = 0;
        printf("-");
        return;
    }
    bool valid = cores && count == (uint64_t)cores * CPU_STATE_MAX;
    if (valid) {
        for (size_t i = 0; i < count; ++i)
            now.cpu_ticks[i % CPU_STATE_MAX] += (uint32_t)raw[i];
    }
    vm_deallocate(mach_task_self(), (vm_address_t)raw, count * sizeof(*raw));
    uint64_t total = 0;
    uint32_t idle = now.cpu_ticks[CPU_STATE_IDLE] - prev.cpu_ticks[CPU_STATE_IDLE];
    for (size_t i = 0; i < CPU_STATE_MAX; ++i)
        total += (uint32_t)(now.cpu_ticks[i] - prev.cpu_ticks[i]);
    if (valid && previous_cores == cores && total) printf("%.4f", 100.0 * idle / total);
    else printf("-");
    prev = now;
    previous_cores = valid ? cores : 0;
}

static void print_memory(mach_port_t host, uint64_t total) {
    vm_statistics64_data_t v;
    mach_msg_type_number_t len = HOST_VM_INFO64_COUNT;
    if (host_statistics64(host, HOST_VM_INFO64, (host_info64_t)&v, &len) != KERN_SUCCESS) {
        printf(" - %" PRIu64, total);
        return;
    }
    // Same physical-memory formula as the bundled macmon sampler.
    uint64_t pages = (uint64_t)v.active_count + v.inactive_count + v.wire_count
        + v.speculative_count + v.compressor_page_count;
    uint64_t excluded = (uint64_t)v.purgeable_count + v.external_page_count;
    uint64_t used = pages > excluded ? (pages - excluded) * vm_kernel_page_size : 0;
    printf(" %" PRIu64 " %" PRIu64, used < total ? used : total, total);
}

static void print_model(void) {
    char brand[256] = {0};
    size_t n = sizeof(brand);
    if (sysctlbyname("machdep.cpu.brand_string", brand, &n, NULL, 0) || !brand[0]) return;
    brand[96] = 0;
    for (char *p = brand; *p; ++p)
        if (*p < 32 || *p > 126 || *p == '|' || *p == '~') *p = ' ';
    printf("~%s", brand);
}

int main(void) {
    uint64_t total;
    size_t size = sizeof(total);
    long cores = sysconf(_SC_NPROCESSORS_ONLN);
    if (cores < 1 || sysctlbyname("hw.memsize", &total, &size, NULL, 0) || !total) return 71;
    mach_port_t host = mach_host_self();
    Devices net[2] = {0}, disk[2] = {0};
    ProcessMeter meter = {0};
    bool details = false, retain = false, tree = false;
    for (uint64_t seq = 0; ; ++seq) {
        size_t i = seq % 2;
        net[i] = (Devices){0};
        disk[i] = (Devices){0};
        double now = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW) / 1e9;
        traffic(&net[i]);
        storage(&disk[i]);
        printf("MR1 %" PRIu64 " %.6f ", seq, now);
        print_cpu(host);
        print_memory(host, total);
        print_delta(&net[i], &net[1-i]);
        print_delta(&disk[i], &disk[1-i]);
        printf(" C%ld", cores);
        uint64_t space[2];
        if (system_space(space)) printf(" F%" PRIu64 ",%" PRIu64, space[0], space[1]);
        else printf(" -");
        if (!seq) print_model();
        if (details) print_tasks(&meter, cores, tree);
        else if (!retain || now - meter.at > 12.) meter.prior.used = 0;
        if (putchar('\n') == EOF || fflush(stdout)) break;

        // Only accept fixed, one-byte requests. A missing or interrupted
        // client must not leave a sampler behind.
        struct pollfd fd = {STDIN_FILENO, POLLIN, 0};
        char request;
        if (poll(&fd, 1, 15000) <= 0 || read(STDIN_FILENO, &request, 1) != 1) break;
        if (request != 's' && request != 't' && request != 'h' && request != 'p') break;
        details = request != 's';
        tree = request == 'p';
        if (details) retain = request == 'h' || tree;
    }
    free(meter.prior.tasks);
    free(meter.next.tasks);
    mach_port_deallocate(mach_task_self(), host);
    return 0;
}
