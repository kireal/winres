//! Exercise the shipped awk collector without a VM or network. The private
//! fixtures stand in for procfs, sysfs and df. All parsing is production code.
use super::{
    Platform,
    protocol::{Decoder, split_frame},
};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
};

struct Files(PathBuf);
impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Files {
    fn put(&self, file: &str, body: impl AsRef<[u8]>) {
        let p = self.0.join(file);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
}
#[test]
fn bare_host_and_cgroup_report_their_own_scope_and_reject_recycled_tasks() {
    for scoped in [false, true] {
        let root =
            std::env::temp_dir().join(format!("winres-proc-{}-{scoped}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let f = Files(root);
        f.put(
            ".proc/meminfo",
            "MemTotal: 4096 kB\nMemAvailable: 3000 kB\n",
        );
        f.put(".proc/cpuinfo", "model name : Fixture CPU\n");
        f.put(".sys/block/disk/device/f", "1");
        f.put(".sys/block/disk/dev", "8:0\n");
        f.put(".sys/class/net/eth0/ifindex", "3");
        f.put(".sys/class/net/eth0/type", "1");
        f.put(".sys/class/net/eth0/device/uevent", "DRIVER=fixture");
        f.put(".sys/class/net/tun0/type", "1");
        f.put(".sys/class/net/tun0/tun_flags", "1");
        f.put(".space", "/dev/root 1000 200 750 25% /\n");
        f.put(".proc/13/status", "VmRSS: 1024 kB\n");
        f.put(
            ".proc/1/stat",
            "1 (claude) S 0 1 1 1 1 1 1 1 1 1 0 0 0 0 0 0 1 0 10 0 1\n",
        );
        if scoped {
            f.put(".sys/fs/cgroup/cpuset.cpus.effective", "0-1");
            f.put(".sys/fs/cgroup/cpu.max", "50000 100000");
            f.put(".sys/fs/cgroup/memory.max", "1048576");
            f.put(".sys/fs/cgroup/memory.current", "500000");
            f.put(".sys/fs/cgroup/memory.stat", "inactive_file 1000\n");
        }
        let input = include_str!(concat!(env!("OUT_DIR"), "/collect-linux.awk"))
            .replace("/proc/", ".proc/")
            .replace(r"\/proc\/", r"\.proc\/")
            .replace("/sys/", ".sys/")
            .replace("df -Pk /", "cat .space")
            .replace("getconf PAGESIZE", "echo 4096")
            .replace("timeout 15 dd", "dd");
        let update = |seq: i64| {
            f.put(".proc/uptime", format!("{} 0\n", 100 + seq));
            f.put(
                ".proc/stat",
                format!(
                    "cpu {} 0 0 {} {} 0 0 0\ncpu0 0\ncpu1 0\n",
                    100 + 50 * seq,
                    400 + 150 * seq,
                    20 - seq
                ),
            );
            f.put(".proc/net/dev",format!(" eth0: {} 0 0 0 0 0 0 0 {} 0 0 0 0 0 0 0\ntun0: {} 0 0 0 0 0 0 0 99 0 0 0 0 0 0 0\n",950+seq*100,seq*50,seq*500));
            f.put(
                ".proc/diskstats",
                format!(
                    "8 0 disk 1 0 {} 0 1 0 {} 0\n8 1 partition 1 0 {} 0 1 0 0 0\n",
                    99 + seq * 2,
                    50 + seq,
                    seq * 100
                ),
            );
            f.put(
                ".sys/fs/cgroup/io.stat",
                format!(
                    "8:0 wbytes={} rbytes={} rios=1\n",
                    900 + seq * 120,
                    95 + seq * 10
                ),
            );
            f.put(
                ".sys/fs/cgroup/cpu.stat",
                format!("usage_usec {}\n", 500_000 * seq),
            );
            // Fields 14/15, 22 and 24, with a closing parenthesis in comm.
            f.put(
                ".proc/13/stat",
                format!(
                    "13 (a) task) R 1 1 1 1 1 1 1 1 1 1 {} 0 0 0 0 0 1 0 {} 0 256\n",
                    seq * 25,
                    if seq == 3 { 987 } else { 123 }
                ),
            );
        };
        update(0);
        // Use the same Git for Windows tools as the shell transport tests.
        // A file avoids any argument length or MSYS path translation.
        f.put("fixture.awk", input);
        let tools = PathBuf::from(std::env::var_os("ProgramFiles").unwrap()).join(r"Git\usr\bin");
        let mut child = Command::new(tools.join("awk.exe"))
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .current_dir(&f.0)
            .env("LC_ALL", "C")
            .env("PATH", &tools)
            .env_remove("BASH_ENV")
            .env_remove("ENV")
            .args(["-f", "fixture.awk"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut decoder = Decoder::default();
        for seq in 0..4 {
            if seq != 0 {
                update(seq);
                child.stdin.as_mut().unwrap().write_all(b"p").unwrap();
            }
            let line = lines.next().expect("awk closed unexpectedly").unwrap();
            let frame = if seq > 0 {
                let (frame, extension) = line.split_once("|P1").unwrap();
                let tree = super::protocol::tree(extension).unwrap();
                assert_eq!(tree.nodes.len(), 2, "{line}");
                let task = tree.nodes.iter().find(|n| n.task.pid == 13).unwrap();
                assert_eq!(tree.nodes[task.parent.unwrap()].task.name, "claude");
                assert_eq!(task.task.name, "a) task");
                assert_eq!(task.task.memory_bytes, Some(1 << 20));
                assert_eq!(task.task.cpu_pct.is_some(), seq == 2);
                frame
            } else {
                &line
            };
            let (frame, top) = split_frame(frame, true).unwrap();
            let data = decoder.parse(frame.split('~').next().unwrap()).unwrap();
            if seq == 0 {
                assert!(line.ends_with("~Fixture CPU"));
                assert!(data.is_none());
                continue;
            }
            let v = data.unwrap();
            assert_eq!(
                v.platform,
                if scoped {
                    Platform::LinuxGroup
                } else {
                    Platform::Linux
                }
            );
            assert_eq!(v.cpu, Some(if scoped { 100. } else { 25. }), "{line}");
            assert_eq!(v.capacity, Some(if scoped { 0.5 } else { 2. }));
            assert_eq!(
                v.memory,
                Some(if scoped {
                    [499000, 1048576]
                } else {
                    [1096 * 1024, 4096 * 1024]
                })
            );
            assert_eq!(v.network, Some([100, 50]), "{line}");
            assert_eq!(
                v.disk,
                Some(if scoped { [10, 120] } else { [1024, 512] }),
                "{line}"
            );
            assert_eq!(v.system_space, Some([750 * 1024, 1000 * 1024]));
            if seq == 2 {
                assert_eq!(top.len(), 1, "{line}");
                assert_eq!(top[0].name, "a) task");
                assert_eq!(top[0].rss, 1 << 20);
            } else {
                assert!(top.is_empty(), "{line}");
            }
        }
        child.stdin.take();
        assert!(child.wait().unwrap().success());
    }
}
