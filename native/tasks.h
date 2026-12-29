// On-demand, interval-based top processes for the temporary Mac sampler.
// ps has read access to protected system services that proc_pidinfo omits.
// Keep only numeric baselines and start stamps between calls. Never request
// arguments, executable paths, users, or the environment.
#include <stdlib.h>
#define TASK_LIMIT 16384
#define TREE_LIMIT 4096

typedef struct {
    int pid;
    char birth[25];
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
    int pid, ppid;
    time_t started;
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

static void print_tasks(ProcessMeter *meter, long cores, bool tree) {
    FILE *ps = popen("TZ=UTC0 LC_ALL=C exec /bin/ps -A -o pid=,ppid=,lstart=,time=,rss=,ucomm= </dev/null", "r");
    if (!ps) return;
    CpuTable *prior = &meter->prior, *next = &meter->next;
    next->used = 0;
    Leader best[5] = {0};
    Leader *nodes = tree ? calloc(TREE_LIMIT, sizeof(*nodes)) : NULL;
    size_t used = 0;
    bool partial = false;
    char line[512];
    double now = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW) / 1e9;
    double span = now - meter->at;
    size_t count = 0;
    while (fgets(line, sizeof(line), ps)) {
        CpuTime row = {0};
        Leader task = {0};
        uint64_t minutes;
        if (sscanf(line, "%d %d %24c %" SCNu64 ":%lf %" SCNu64 " %63[^\n]",
                   &row.pid, &task.ppid, row.birth, &minutes, &row.seconds, &task.kib, task.name) != 7 ||
            row.pid < 0 || !isfinite(row.seconds) || row.seconds < 0 || task.kib > UINT64_MAX / 1024) {
            partial = true;
            continue;
        }
        row.seconds += 60. * minutes;
        if (!append_cpu(next, row)) { partial = true; continue; }
        task.pid = row.pid;
        task.busy = -1.;
        if (prior->used && span >= 0.2 && span <= 12.) {
            const CpuTime *old = bsearch(&row, prior->tasks, prior->used, sizeof(row), compare_pid);
            if (old && !memcmp(row.birth, old->birth, sizeof(row.birth)) && row.seconds >= old->seconds)
                task.busy = row.seconds - old->seconds;
        }
        size_t n = strlen(task.name);
        while (n && task.name[n-1] == ' ') task.name[--n] = 0;
        if (!n) { partial = true; continue; }
        for (size_t j = 0; j < n; ++j)
            if (task.name[j] < 32 || task.name[j] > 126 || task.name[j] == '|' ||
                task.name[j] == '/' || task.name[j] == '\\') task.name[j] = '_';
        if (nodes && task.pid > 0) {
            struct tm tm = {0};
            if (used == TREE_LIMIT || task.ppid < 0 || task.ppid == task.pid ||
                !strptime(row.birth, "%a %b %e %H:%M:%S %Y", &tm) || (task.started = timegm(&tm)) <= 0)
                partial = true;
            else nodes[used++] = task;
        }
        if (task.busy < 0.) continue;
        size_t i = 0;
        while (i < count && (best[i].busy > task.busy ||
               (best[i].busy == task.busy && best[i].kib >= task.kib))) ++i;
        if (i == 5) continue;
        if (count < 5) ++count;
        for (size_t j = count - 1; j > i; --j) best[j] = best[j-1];
        best[i] = task;
    }
    if (pclose(ps) != 0 || !next->used) {
        free(nodes);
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
    if (nodes) {
        printf("|P1%s", partial ? "+" : "");
        for (size_t i = 0; i < used; ++i) {
            Leader *p = &nodes[i];
            printf("|%d,%d,%lld,", p->pid, p->ppid, (long long)p->started);
            if (p->busy < 0.) putchar('-');
            else printf("%.3f", fmin(100., 100. * p->busy / (cores * span)));
            printf(",%" PRIu64 ",%s", p->kib * 1024, p->name);
        }
        free(nodes);
    }
}
