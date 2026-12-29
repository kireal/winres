# Run continuously with POSIX awk. Names require a ranking, digest or tree request.
# Open procfs and sysfs afresh for each sample; keep stdin for SSH.
function first(file,    line) {
    if ((getline line < file) <= 0) line = ""
    close(file)
    return line
}

function field(file, key,    line, f, value) {
    while ((getline line < file) > 0) {
        split(line, f)
        if (f[1] == key) { value = f[2]; break }
    }
    close(file)
    return value
}

function uint(x) { return x ~ /^[0-9]+$/ }

function space(    cmd, line, n, f, size, avail) {
    cmd = "df -Pk / 2>/dev/null"
    while ((cmd | getline line) > 0) {
        n = split(line, f)
        if (n < 6 || !uint(f[n-4]) || !uint(f[n-2])) continue
        size = f[n-4] * 1024
        avail = f[n-2] * 1024
    }
    close(cmd)
    if (size > 0 && avail <= size) return sprintf("F%.0f,%.0f", avail, size)
    return "-"
}

# Virtual ARM machines often expose only a CPU vendor and architecture.
function model(    line, result, vendor) {
    while ((getline line < "/proc/cpuinfo") > 0) {
        if (line == "") break
        if (line ~ /^model name[ \t]*:/) {
            sub(/^[^:]*:[ \t]*/, "", line)
            result = line
            break
        }
        if (line ~ /^CPU implementer[ \t]*:[ \t]*0x61$/) vendor = "Apple "
    }
    close("/proc/cpuinfo")
    if (result == "" || result == "-")
        result = vendor (mr_arch == "aarch64" ? "ARM64" : mr_arch)
    gsub(/[^ -~]|[|~]/, " ", result)
    return result != "" ? "~" substr(result, 1, 96) : ""
}

function capacity(cores,    sets, n, i, range, count, limit) {
    n = split(first(cg "cpuset.cpus.effective"), sets, ",")
    for (i = 1; i <= n; i++) {
        if (sets[i] !~ /^[0-9]+(-[0-9]+)?$/) return 0
        if (split(sets[i], range, "-") == 2) count += range[2] - range[1] + 1
        else count++
    }
    if (count > 0 && count < cores) cores = count
    split(first(cg "cpu.max"), limit)
    if (uint(limit[1]) && limit[2] > 0 && limit[1] / limit[2] < cores)
        cores = limit[1] / limit[2]
    return cores
}

# The wire format carries idle percent. The host CPU line includes guest
# ticks in user and nice already. Linux can adjust iowait down, so clamp
# that component independently. Stolen cycles did no work in this guest.
function idle(    line, f, n, cores, busy, rest, cap, delta, span, pct, wait_ticks) {
    while ((getline line < "/proc/stat") > 0) {
        n = split(line, f)
        if (f[1] == "cpu" && n >= 8) {
            busy = f[2] + f[3] + f[4] + f[7] + f[8]
            rest = f[5] + f[9]
            wait_ticks = f[6] + 0
        } else if (f[1] ~ /^cpu[0-9]+$/) cores++
        else break
    }
    close("/proc/stat")
    tick_total = busy + rest + wait_ticks
    cap = cores
    if (scoped) {
        cap = capacity(cores)
        busy = field(cg "cpu.stat", "usage_usec")
        if (!uint(busy)) cap = 0
        span = (stamp - prev_time) * 1000000 * cap
    } else {
        if (busy == "" || rest < prev_rest) span = 0
        else span = busy - prev_busy + rest - prev_rest + (wait_ticks > prev_wait ? wait_ticks - prev_wait : 0)
    }
    tick_scale = cap > 0 ? cores / cap : 0
    delta = busy - prev_busy
    pct = "-"
    if (seq && cap > 0 && cap == prev_cap && span > 0 && delta >= 0) {
        pct = 100 - 100 * delta / span
        pct = sprintf("%.4f", pct < 0 ? 0 : pct)
    }
    prev_cap = cap
    prev_busy = busy
    prev_rest = rest
    prev_wait = wait_ticks
    return pct
}

function memory(    physical, avail, limit, current, inactive) {
    physical = field("/proc/meminfo", "MemTotal:")
    if (!uint(physical) || !physical) exit 71
    total = physical * 1024
    used = "-"
    if (scoped) {
        limit = first(cg "memory.max")
        if (uint(limit) && limit > 0 && limit < total) total = limit
        current = first(cg "memory.current")
        inactive = field(cg "memory.stat", "inactive_file")
        if (uint(current)) {
            used = current
            if (uint(inactive) && inactive < current) used -= inactive
            if (used > total) used = total
        }
    } else {
        avail = field("/proc/meminfo", "MemAvailable:")
        if (uint(avail) && avail <= physical) used = total - avail * 1024
    }
    if (used != "-") used = sprintf("%.0f", used)
    total = sprintf("%.0f", total)
}

# Device names never leave this process. A changed device set, a reset or
# a missing counter invalidates the pair until the next complete interval.
function add(kind, id, a, b, scale,    key) {
    key = kind SUBSEP id
    count[kind]++
    if (!uint(a) || !uint(b)) { gap[kind] = 1; return }
    # Force numeric comparison also for substrings from io.stat.
    a += 0
    b += 0
    if (!(key in seen) || a < prior_a[key] || b < prior_b[key]) gap[kind] = 1
    else {
        x[kind] += (a - prior_a[key]) * scale
        y[kind] += (b - prior_b[key]) * scale
    }
    seen[key] = seq
    prior_a[key] = a
    prior_b[key] = b
}

function pair(kind,    result) {
    result = "- -"
    if (count[kind] && count[kind] == previous[kind] && !gap[kind])
        result = sprintf("%.0fB %.0fB", x[kind], y[kind])
    previous[kind] = count[kind]
    x[kind] = y[kind] = count[kind] = gap[kind] = 0
    return result
}

function network(    line, name, f, path, idx) {
    while ((getline line < "/proc/net/dev") > 0) {
        if (!index(line, ":")) continue
        sub(/^[ \t]*/, "", line)
        name = substr(line, 1, index(line, ":") - 1)
        if (name == "lo") continue
        path = "/sys/class/net/" name "/"
        # Count the backing devices once. Do not also add a VPN, bridge,
        # bond, VLAN or container endpoint sitting above an uplink. In a
        # network namespace the endpoint can itself be the only uplink.
        if (first(path "type") != 1 || first(path "bridge/bridge_id") != "" ||
            first(path "tun_flags") != "") continue
        if (!scoped && first(path "device/uevent") == "") continue
        if (scoped && (first(path "master/ifindex") != "" || name ~ /^(veth|cali|lxc|docker|virbr|cni|flannel[.])|[.][0-9]+$/)) continue
        idx = first(path "ifindex")
        split(substr(line, length(name) + 2), f)
        add("net", name ":" idx, f[1], f[9], 1)
    }
    close("/proc/net/dev")
    return pair("net")
}

function disk(    cmd, id, file, line, f, i, n, a, b) {
    # Whole disks with a backing device only. Partitions, virtual overlays,
    # loop devices and device-mapper layers would double count storage I/O.
    cmd = "for d in /sys/block/*/device; do [ -d \"$d\" ] || continue; read -r id < \"${d%/*}/dev\" && echo \"$id\"; done"
    if (seq == 0 || stamp - last_devices >= 10) {
        for (id in devices) delete devices[id]
        while ((cmd | getline id) > 0) devices[id] = 1
        close(cmd)
        last_devices = stamp
    }
    file = scoped ? cg "io.stat" : "/proc/diskstats"
    while ((getline line < file) > 0) {
        n = split(line, f)
        id = scoped ? f[1] : (f[1] ":" f[2])
        if (!(id in devices)) continue
        if (!scoped) {
            # diskstats reports conventional 512-byte sectors.
            add("disk", id, f[6], f[10], 512)
        } else {
            a = b = ""
            for (i = 2; i <= n; i++) {
                if (f[i] ~ /^rbytes=/) a = substr(f[i], 8)
                if (f[i] ~ /^wbytes=/) b = substr(f[i], 8)
            }
            add("disk", id, a, b, 1)
        }
    }
    close(file)
    return pair("disk")
}

# Read only comm, PID, PPID, CPU ticks, start time and resident pages. Paths are
# derived from procfs directory names, never from process-supplied text.
function tasks(    cmd,path,line,pid,name,f,n,ticks,delta,i,j,span,scale,rss,result,rows,ready,pct) {
    span = tick_total - last_ticks
    scale = span > 0 && last_scale == tick_scale ? 100 * tick_scale / span : 0
    if (tree && !page_checked) {
        cmd = "getconf PAGESIZE 2>/dev/null"
        if ((cmd | getline page_size) < 1 || !uint(page_size)) page_size = 0
        close(cmd)
        page_checked = 1
    }
    cmd = "printf \"%s\\n\" /proc/[0-9]*/stat"
    while ((cmd | getline path) > 0) {
        if (path !~ /^\/proc\/[0-9]+\/stat$/) continue
        if (++rows > 16384) { partial = 1; continue }
        pid = substr(path, 7, length(path) - 11)
        line = first(path)
        if (index(line, pid " (") != 1 || !match(line, /\) [A-Za-z] /)) continue
        # Find the final delimiter even if comm contains a right parenthesis.
        match(line, /^.*\) /)
        name = substr(line, length(pid) + 3, RLENGTH - length(pid) - 4)
        n = split(substr(line, RLENGTH + 1), f)
        if (n < 22 || f[1] == "Z" || !uint(f[12]) || !uint(f[13]) || !uint(f[20]) || !uint(f[22])) continue
        ticks = f[12] + f[13]
        delta = ticks - past_cpu[pid]
        ready = scale && pid in task_seen && past_start[pid] == f[20] && delta >= 0
        gsub(/[^ -~]|[|\/\\]/, "_", name)
        name = substr(name, 1, 63)
        sub(/^ +/, "", name)
        sub(/ +$/, "", name)
        if (tree && name ~ /[^ ]/ && uint(f[2]) && pid != f[2] && f[20] > 0) {
            if (num_nodes < 4096) {
                pct = delta * scale
                nodes[++num_nodes] = sprintf("|%d,%s,%s,%s,%s,%s", pid, f[2], f[20],
                    ready ? sprintf("%.3f", pct > 100 ? 100 : pct) : "-",
                    page_size ? sprintf("%.0f", f[22] * page_size) : "-", name)
            } else partial = 1
        }
        if (ready && name ~ /[^ ]/) {
            for (i = 1; i <= 5; i++)
                if (!(i in best) || delta > best[i] || (delta == best[i] && f[22] > pages[i])) break
            if (i <= 5) {
                for (j = 5; j > i; j--) {
                    if (!((j - 1) in best)) continue
                    best[j] = best[j-1]
                    ids[j] = ids[j-1]
                    pages[j] = pages[j-1]
                    names[j] = names[j-1]
                }
                best[i] = delta
                ids[i] = pid
                pages[i] = f[22] + 0
                names[i] = name
            }
        }
        task_seen[pid] = seq
        past_cpu[pid] = ticks
        past_start[pid] = f[20]
    }
    close(cmd)
    for (i = 1; i <= 5 && i in best; i++) {
        pid = ids[i]
        rss = field("/proc/" pid "/status", "VmRSS:")
        if (uint(rss)) {
            delta = best[i] * scale
            result = result sprintf("|%d,%.3f,%.0f,%s", pid, delta > 100 ? 100 : delta, rss * 1024, names[i])
        }
        delete best[i]
        delete ids[i]
        delete pages[i]
        delete names[i]
    }
    last_ticks = tick_total
    last_scale = tick_scale
    return result
}

BEGIN {
    cg = "/sys/fs/cgroup/"
    # cpu.max and memory.max exist on non-root v2 cgroups. In particular
    # OrbStack machines can share /proc counters with the surrounding VM.
    scoped = first(cg "cpu.max") != "" || first(cg "memory.max") != ""
    for (seq = 0; ; seq++) {
        split(first("/proc/uptime"), clock)
        stamp = clock[1]
        if (!(stamp > 0)) exit 71
        cpu = idle()
        memory()
        net = network()
        io = disk()
        for (key in seen) if (seen[key] != seq) {
            delete seen[key]
            delete prior_a[key]
            delete prior_b[key]
        }
        tree = request == "p"
        partial = num_nodes = 0
        inspecting = request == "t" || request == "h" || tree
        if (inspecting) { retain = request == "h" || tree; last_scan = stamp }
        else if (stamp - last_scan > 12) retain = 0
        top = inspecting ? tasks() : ""
        if (inspecting || !retain) for (pid in task_seen) if (task_seen[pid] != seq) {
            delete task_seen[pid]
            delete past_cpu[pid]
            delete past_start[pid]
        }
        cpus = prev_cap > 0 ? sprintf("C%.6f", prev_cap) : "-"
        brand = seq == 0 ? model() : ""
        if (seq == 0 || stamp - space_time >= 10) {
            storage = space()
            space_time = stamp
        }
        printf "%s %d %s %s %s %s %s %s %s %s%s%s", scoped ? "LC1" : "LR1", seq, stamp, cpu, used, total, net, io, cpus, storage, brand, top
        if (tree) {
            printf "|P1%s", partial ? "+" : ""
            for (idx = 1; idx <= num_nodes; idx++) {
                printf "%s", nodes[idx]
                delete nodes[idx]
            }
        }
        printf "\n"
        fflush()
        prev_time = stamp
        # Stay idle until a single byte from the client. No queue of stale
        # frames, and no sampler left running on a broken connection.
        cmd = "timeout 15 dd bs=1 count=1 2>/dev/null"
        ok = (cmd | getline request)
        close(cmd)
        if (ok != 1 || (request != "s" && request != "t" && request != "h" && request != "p")) exit
    }
}
