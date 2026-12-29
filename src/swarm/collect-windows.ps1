# This constant is quoted by the POSIX dispatcher. Use double-quoted strings.
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$clock = [Diagnostics.Stopwatch]::StartNew()
$inv = [Globalization.CultureInfo]::InvariantCulture
$cores = [Environment]::ProcessorCount
$stdin = [Console]::OpenStandardInput()
$byte = [byte[]]::new(1)
try { $volume = [IO.DriveInfo]::new($env:SystemDrive) } catch { $volume = $null }

# Windows physical totals. WSL has its own CPU count and memory ceiling.
try {
    $os = Get-CimInstance -ClassName Win32_OperatingSystem -OperationTimeoutSec 4
    $total = 1024L * $os.TotalVisibleMemorySize
    $free = [Diagnostics.PerformanceCounter]::new("Memory","Available Bytes",$true)
    $cpu = [Diagnostics.PerformanceCounter]::new("Processor","% Processor Time","_Total",$true)
    if ($total -le 0) { exit 71 }
} catch { exit 71 }
try {
    $disks = [Diagnostics.PerformanceCounterCategory]::new("PhysicalDisk")
} catch { $disks = $null }
try {
    $hardware = @(Get-CimInstance -ClassName Win32_NetworkAdapter -Filter "PhysicalAdapter=TRUE" -OperationTimeoutSec 4 |
        ForEach-Object { $_.GUID })
} catch { $hardware = @() }
try {
    $model = Get-CimInstance -ClassName Win32_Processor -OperationTimeoutSec 4 | Select-Object -First 1 -ExpandProperty Name
    $model = ($model -replace "[^ -~]|[|~]", " ").Trim()
    if ($model) { $model = "~" + $model.Substring(0,[Math]::Min(96,$model.Length)) }
} catch { $model = "" }

function Network {
    $links = @{}
    if ($hardware.Count -gt 0) {
        foreach ($nic in [Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces()) {
            if ($nic.Id -in $hardware -and $nic.OperationalStatus -eq "Up") {
                $stats = $nic.GetIPStatistics()
                $links[$nic.Id] = @($stats.BytesReceived,$stats.BytesSent)
            }
        }
    }
    return $links
}

function Deltas($before, $after) {
    if (!$after -or !$after.Count -or $before.Count -ne $after.Count) { return "- -" }
    $one = 0L
    $two = 0L
    foreach ($k in $after.Keys) {
        if (!$before.ContainsKey($k)) { return "- -" }
        $a = $after[$k][0] - $before[$k][0]
        $b = $after[$k][1] - $before[$k][1]
        if ($a -lt 0 -or $b -lt 0) { return "- -" }
        $one += $a
        $two += $b
    }
    return "$($one)B $($two)B"
}

# One snapshot of Windows process performance counters on demand. The raw
# elapsed counter is the start timestamp and protects against PID reuse.
function Processes {
    $table = [Diagnostics.PerformanceCounterCategory]::new("Process").ReadCategory()
    # Time at the counter snapshot, independent of enumeration and scheduling lag.
    $ticks = $table["% Processor Time"]["_Total"].Sample.TimeStamp100nSec
    if (!$ticks) { $ticks = $clock.Elapsed.Ticks }
    $elapsed = ($ticks - $script:lastTicks) * $cores
    $script:lastTicks = $ticks
    $script:lastScan = $clock.Elapsed.TotalSeconds
    $seen = @{}
    $best = @()
    if ($request -eq 112 -and $table["Creating Process ID"]) {
        $tree = [Text.StringBuilder]::new()
        $count = 0
        $partial = ""
    }
    foreach ($entry in $table["ID Process"].Values) {
        $id = $entry.RawValue
        if ($id -le 0) { continue }
        $instance = $entry.InstanceName
        $born = $table["Elapsed Time"][$instance].RawValue
        $busy = $table["% Processor Time"][$instance].RawValue
        if ($null -eq $born -or $null -eq $busy) { continue }
        $key = "$id-$born"
        $seen[$key] = $busy
        $delta = -1
        if ($elapsed -gt 0 -and $script:previous -and $script:previous.ContainsKey($key)) {
            $delta = $busy - $script:previous[$key]
        }
        $rss = $table["Working Set"][$instance].RawValue
        if ($null -eq $rss -or $rss -lt 0) { continue }
        $name = ($instance -replace "#\d+$","" -replace "[^a-zA-Z0-9._+ -]","_").Trim()
        if (!$name) { $name = "process" }
        $name = $name.Substring(0,[Math]::Min(48,$name.Length)).TrimEnd()
        $pct = "-"
        if ($delta -ge 0) { $pct = [Math]::Min(100.0,100.0 * $delta / $elapsed).ToString("F2",$inv) }
        if ($tree -and $born -gt 0) {
            $parent = $table["Creating Process ID"][$instance].RawValue
            if ($null -eq $parent -or $parent -eq $id -or $count -ge 4096) { $partial = "+" }
            else {
                [void]$tree.Append("|$id,$parent,$born,$pct,$rss,$name")
                $count++
            }
        }
        if ($delta -lt 0 -or ($best.Count -eq 5 -and $delta -le $best[4].delta)) { continue }
        $best += [pscustomobject]@{delta=$delta; text="|$id,$pct,$rss,$name"}
        $best = @($best | Sort-Object delta -Descending | Select-Object -First 5)
    }
    $script:previous = $seen
    $text = ""
    foreach ($item in $best) { $text += $item.text }
    if ($tree) { $text += "|P1$partial" + $tree.ToString() }
    return $text
}

$seq = 0L
$request = 0
$net = $disk = $previous = $null
try {
    while ($true) {
        $load = $cpu.NextValue()
        $idle = "-"
        if ($seq -gt 0 -and $load -ge 0 -and $load -le 100) {
            $idle = (100.0 - $load).ToString("F4",$inv)
        }
        $available = $free.RawValue
        $used = $total - $available
        if ($null -eq $available -or $used -lt 0 -or $used -gt $total) { $used = "-" }
        try { $links = Network } catch { $links = $null }
        $drive = $null
        try {
            if ($disks) {
                $physical = $disks.ReadCategory()
                $drive = @{}
                foreach ($entry in $physical["Disk Read Bytes/sec"].Values) {
                    $key = $entry.InstanceName
                    if ($key -eq "_Total") { continue }
                    $a = $entry.RawValue
                    $b = $physical["Disk Write Bytes/sec"][$key].RawValue
                    if ($null -ne $a -and $null -ne $b) { $drive[$key] = @($a,$b) }
                }
            }
        } catch { $drive = $null }
        $stamp = $clock.Elapsed.TotalSeconds.ToString("F6",$inv)
        $downUp = Deltas $net $links
        $readWrite = Deltas $disk $drive
        $net = $links
        $disk = $drive
        $top = ""
        if ($request -in 116,104,112) {
            $retain = $request -ne 116
            try { $top = Processes } catch { $previous = $null }
        } elseif (!$retain -or $clock.Elapsed.TotalSeconds - $lastScan -gt 12) {
            $previous = $null
        }
        $space = "-"
        try {
            if ($volume) { $space = "F$($volume.AvailableFreeSpace),$($volume.TotalSize)" }
        } catch { $space = "-" }
        [Console]::Out.Write("WR1 $seq $stamp $idle $used $total $downUp $readWrite C$cores $space$model$top" + [char]10)
        $model = ""
        [Console]::Out.Flush()
        $op = $stdin.ReadAsync($byte,0,1)
        if (!$op.Wait(15000) -or $op.Result -ne 1) { break }
        $request = $byte[0]
        if ($request -notin 115,116,104,112) { break }
        $seq++
    }
} catch { exit 72 }
