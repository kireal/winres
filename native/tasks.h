// On-demand, interval-based top processes for the temporary Mac sampler.
// ps has read access to protected system services that proc_pidinfo omits.
// Keep only numeric baselines and start stamps between calls. Never request
// arguments, executable paths, users, or the environment.
#include <stdlib.h>
#define TASK_LIMIT 16384

typedef struct {
    int pid;
    char birth[24];
    double seconds;
} CpuTime;

typedef struct {
    CpuTime *tasks;
    size_t used, allocated;
} CpuTable;

typedef struct {
    CpuTable prior, next;
    double at;
} ProcessMeter;

typedef struct {
    int pid;
    char name[64];
    double busy;
    uint64_t kib;
} Leader;

static int compare_pid(const void *a, const void *b) {
    int x = ((const CpuTime *)a)->pid, y = ((const CpuTime *)b)->pid;
    return (x > y) - (x < y);
}

static bool append_cpu(CpuTable *table, CpuTime row) {
    if (table->used >= TASK_LIMIT) return false;
    if (table->used == table->allocated) {
        size_t n = table->allocated ? table->allocated*2 : 512;
        CpuTime *p = realloc(table->tasks, n * sizeof(*p));
        if (!p) return false;
        table->tasks = p;
        table->allocated = n;
    }
    table->tasks[table->used++] = row;
    return true;
}

static void print_tasks(ProcessMeter *meter, long cores) {
    FILE *ps = popen("exec /bin/ps -A -o pid=,lstart=,time=,rss=,ucomm= </dev/null", "r");
    if (!ps) return;
    CpuTable *prior = &meter->prior, *next = &meter->next;
    next->used = 0;
    Leader best[5] = {0};
    char line[512];
    double now = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW) / 1e9;
    double span = now - meter->at;
    size_t count = 0;
    while (fgets(line, sizeof(line), ps)) {
        CpuTime row = {0};
        Leader task = {0};
        uint64_t minutes;
        if (sscanf(line, "%d %24c %" SCNu64 ":%lf %" SCNu64 " %63[^\n]",
                   &row.pid, row.birth, &minutes, &row.seconds, &task.kib, task.name) != 6) continue;
        if (row.pid < 0 || !isfinite(row.seconds) || row.seconds < 0 || task.kib > UINT64_MAX / 1024) continue;
        row.seconds += 60. * minutes;
        if (!append_cpu(next, row) || !prior->used || span < 0.2 || span > 12.) continue;
        const CpuTime *old = bsearch(&row, prior->tasks, prior->used, sizeof(row), compare_pid);
        if (!old || memcmp(row.birth, old->birth, sizeof(row.birth)) || row.seconds < old->seconds) continue;
        task.pid = row.pid;
        task.busy = row.seconds - old->seconds;
        size_t i = 0;
        while (i < count && (best[i].busy > task.busy ||
               (best[i].busy == task.busy && best[i].kib >= task.kib))) ++i;
        if (i == 5) continue;
        size_t n = strlen(task.name);
        while (n && task.name[n-1] == ' ') task.name[--n] = 0;
        if (!n) continue;
        for (size_t j = 0; j < n; ++j)
            if (task.name[j] < 32 || task.name[j] > 126 || task.name[j] == '|' ||
                task.name[j] == '/' || task.name[j] == '\\') task.name[j] = '_';
        if (count < 5) ++count;
        for (size_t j = count - 1; j > i; --j) best[j] = best[j-1];
        best[i] = task;
    }
    if (pclose(ps) != 0 || !next->used) {
        prior->used = 0;
        return;
    }
    qsort(next->tasks, next->used, sizeof(CpuTime), compare_pid);
    CpuTable temp = *prior;
    *prior = *next;
    *next = temp;
    meter->at = now;
    for (size_t i = 0; i < count; ++i) {
        double load = fmin(100., 100. * best[i].busy / (cores * span));
        printf("|%d,%.3f,%" PRIu64 ",%s", best[i].pid, load, best[i].kib * 1024, best[i].name);
    }
}
