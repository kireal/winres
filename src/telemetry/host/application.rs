//! Map known Windows app helpers and command trees without opening processes,
//! resolving paths or reading arguments. Unknown images retain name grouping.
use super::ProcessSample;
use std::{collections::HashMap, sync::Arc};

fn family(image: &str) -> Option<&'static str> {
    Some(match image {
        "codex"
        | "codex-cli"
        | "codex-app-server"
        | "codex-code-mode-host"
        | "codex-computer-use"
        | "codex-windows-sandbox"
        | "codex-command-runner" => "Codex",
        "code" => "Visual Studio Code",
        "code - insiders" => "Visual Studio Code Insiders",
        "cursor" => "Cursor",
        "devenv" => "Visual Studio",
        "msedge" => "Microsoft Edge",
        "chrome" => "Google Chrome",
        "firefox" => "Firefox",
        "ms-teams" => "Teams",
        "docker desktop" | "com.docker.backend" | "com.docker.build" | "com.docker.proxy"
        | "com.docker.service" => "Docker Desktop",
        _ => return None,
    })
}

// Classify once per image. Most processes are neither known applications
// nor helpers, so they never need a parent index or a second name lookup.
enum Helper {
    Common,
    Development,
    Command,
}
impl Helper {
    fn from_image(image: &str) -> Option<Self> {
        Some(match image {
            "msedgewebview2" | "crashpad_handler" | "crashreporter" | "conhost" => Self::Common,
            "git" | "rg" | "git-remote-https" | "node" | "npm" | "tsserver" | "dotnet"
            | "msbuild" | "rust-analyzer" => Self::Development,
            "cmd" | "powershell" | "pwsh" | "bash" | "sh" | "wsl" | "uv" | "python" | "python3"
            | "py" | "cargo" | "rustc" | "rustup" | "cmake" | "ninja" | "cl" | "link" | "csc"
            | "make" | "java" | "go" | "deno" | "bun" | "gh" => Self::Command,
            _ => return None,
        })
    }
    fn inherits(&self, owner: &str) -> bool {
        match self {
            Self::Common => true,
            Self::Development => matches!(
                owner,
                "Codex"
                    | "Visual Studio Code"
                    | "Visual Studio Code Insiders"
                    | "Visual Studio"
                    | "Cursor"
            ),
            Self::Command => owner == "Codex",
        }
    }
}

pub(super) fn assign(rows: &mut [ProcessSample]) {
    let mut children = HashMap::<u32, Vec<(usize, Helper)>>::new();
    let mut names = HashMap::<&str, Arc<str>>::new();
    let mut steps = Vec::new();
    let mut image = String::new();
    for (idx, p) in rows.iter_mut().enumerate() {
        p.application = None;
        image.clear();
        image.push_str(&p.name);
        image.make_ascii_lowercase();
        let image = image.strip_suffix(".exe").unwrap_or(&image);
        if let Some(family) = family(image) {
            p.application = Some(names.entry(family).or_insert_with(|| family.into()).clone());
            if p.started != 0 {
                steps.push(idx);
            }
        } else if p.parent_pid > 4
            && p.started != 0
            && let Some(kind) = Helper::from_image(image)
        {
            children.entry(p.parent_pid).or_default().push((idx, kind));
        }
    }
    while let Some(i) = steps.pop() {
        let Some(indices) = children.remove(&rows[i].pid) else {
            continue;
        };
        for (j, kind) in indices {
            if rows[i].started > rows[j].started {
                continue;
            }
            if let Some(app) = rows[i].application.as_ref()
                && kind.inherits(app)
            {
                rows[j].application = Some(app.clone());
                steps.push(j);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn task(pid: u32, parent: u32, started: u64, name: &str) -> ProcessSample {
        ProcessSample {
            pid,
            parent_pid: parent,
            started,
            name: name.into(),
            ..Default::default()
        }
    }
    #[test]
    fn follows_verified_command_trees_only_and_respects_application_boundaries() {
        let mut rows = [
            task(14, 13, 103, "rustc.exe"),
            task(13, 12, 102, "cargo.exe"),
            task(12, 11, 101, "PWSH.EXE"),
            task(11, 0, 100, "Codex.exe"),
            task(15, 12, 101, "Code.exe"),
            task(16, 15, 109, "rg.exe"),
            task(17, 15, 112, "pwsh.exe"),
            task(18, 11, 99, "node.exe"),
            task(19, 11, 0, "node.exe"),
            task(20, 11, 110, "explorer.exe"),
            task(21, 20, 111, "cmd.exe"),
            task(22, 11, 111, "chrome.exe"),
            task(23, 0, 100, "pwsh.exe"),
        ];
        assign(&mut rows);
        let label = |i: usize| rows[i].application.as_deref();
        for i in 0..4 {
            assert_eq!(label(i), Some("Codex"));
        }
        assert_eq!(label(4), Some("Visual Studio Code"));
        assert_eq!(label(5), Some("Visual Studio Code"));
        assert_eq!(label(11), Some("Google Chrome"));
        for i in [6, 7, 8, 9, 10, 12] {
            assert!(label(i).is_none());
        }
    }
}
