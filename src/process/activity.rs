//! Activity hints for process trees. Only exact executable basenames and
//! known command tokens are recognized. Never parse a shell command, job
//! description or path for a keyword.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Activity {
    DataLoad,
    Training,
    Test,
    Build,
    Transfer,
    VersionControl,
    Agent,
    Ssh,
    Shell,
}

impl Activity {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::DataLoad => "Data load",
            Self::Training => "Training",
            Self::Test => "Test",
            Self::Build => "Build",
            Self::Transfer => "Transfer",
            Self::VersionControl => "VCS",
            Self::Agent => "Agent",
            Self::Ssh => "SSH",
            Self::Shell => "Shell",
        }
    }

    pub(crate) fn is_work(self) -> bool {
        !matches!(self, Self::Agent | Self::Ssh | Self::Shell)
    }
}

pub(crate) fn agent_tool(name: &str) -> bool {
    classify(name, None) == Some(Activity::Agent)
}

/// Use the same allow-list for validation and classification. A supplied
/// token must match its executable even when the name alone is recognized.
pub(crate) fn valid_command(executable: &str, token: &str) -> bool {
    classify(executable, Some(token)).is_some()
}

pub(crate) fn classify(executable: &str, command: Option<&str>) -> Option<Activity> {
    use Activity::*;
    // Most tool names already arrive in lowercase. Avoid an allocation
    // for each process on every tree refresh.
    let lower;
    let name = if executable.bytes().any(|c| c.is_ascii_uppercase()) {
        lower = executable.to_ascii_lowercase();
        lower.as_str()
    } else {
        executable
    };
    let name = name.strip_suffix(".exe").unwrap_or(name);
    if let Some(token) = command {
        return operation(name, token);
    }
    Some(match name {
        "data-loader" | "data_loader" | "dataloader" | "pt_data_worker" | "pgloader"
        | "pg_restore" | "mysqlimport" | "mongoimport" => DataLoad,
        "pytest" | "py.test" | "ctest" | "xctest" | "cargo-nextest" | "jest" | "vitest"
        | "mocha" | "vstest.console" | "testhost" | "mstest" => Test,
        "rustc" | "rust-lld" | "clang" | "clang++" | "gcc" | "g++" | "swift-frontend" | "javac"
        | "ninja" | "esbuild" | "msbuild" | "cl" | "clang-cl" | "csc" | "vbc" | "lld-link" => Build,
        "scp" | "sftp" | "rsync" | "robocopy" | "xcopy" | "curl" | "wget" | "git-remote-https"
        | "git-remote-http" => Transfer,
        "git" | "hg" | "svn" => VersionControl,
        "claude" | "claude-code" | "claude-agent" | "codex" | "codex-cli" | "codex-app-server"
        | "codexcli" | "codex (aperitif)" | "cursor" | "aider" | "opencode" | "gemini"
        | "goose" | "agy" | "antigravity" => Agent,
        "ssh" | "sshd" | "sshd-session" => Ssh,
        "sh" | "bash" | "zsh" | "fish" | "dash" | "ksh" | "tcsh" | "pwsh" | "powershell"
        | "cmd" => Shell,
        _ => return None,
    })
}

fn python(name: &str) -> bool {
    matches!(name, "python" | "python3" | "pythonw")
        || name.strip_prefix("python3.").is_some_and(|minor| {
            (1..=2).contains(&minor.len()) && minor.bytes().all(|b| b.is_ascii_digit())
        })
}

/// Runtimes identify a dispatch, but do not by themselves identify its purpose.
pub(super) fn runtime(executable: &str) -> Option<&'static str> {
    let lower = executable.to_ascii_lowercase();
    let name = lower.strip_suffix(".exe").unwrap_or(&lower);
    Some(match name {
        n if python(n) => "Python job",
        "node" | "nodejs" => "Node job",
        "cargo" => "Cargo job",
        "dotnet" => ".NET job",
        "go" | "make" | "npm" | "pnpm" | "yarn" | "bun" | "swift" | "xcodebuild" | "torchrun"
        | "java" => "Command",
        _ => return None,
    })
}

fn operation(name: &str, token: &str) -> Option<Activity> {
    use Activity::*;
    Some(match (name, token) {
        (
            n,
            "load_data.py" | "load_dataset.py" | "data_loader.py" | "dataloader.py"
            | "import_data.py" | "ingest_data.py" | "ingest.py",
        ) if python(n) => DataLoad,
        ("sh" | "bash" | "zsh", "load_data.sh" | "import_data.sh" | "ingest.sh")
        | ("node", "load-data.js" | "import-data.js" | "ingest.js")
        | ("dbt", "seed") => DataLoad,
        (n, "train.py" | "train_model.py" | "pretrain.py" | "finetune.py" | "fine_tune.py")
            if python(n) || n == "torchrun" =>
        {
            Training
        }
        ("sh" | "bash" | "zsh", "train.sh" | "finetune.sh") => Training,
        (n, "pytest" | "unittest") if python(n) => Test,
        (
            "cargo" | "go" | "swift" | "xcodebuild" | "npm" | "pnpm" | "yarn" | "bun" | "make"
            | "mvn" | "gradle" | "playwright" | "dotnet" | "dbt",
            "test",
        )
        | ("sh" | "bash" | "zsh", "test.sh" | "run_tests.sh") => Test,
        (
            "cargo" | "go" | "swift" | "xcodebuild" | "npm" | "pnpm" | "yarn" | "bun" | "make"
            | "gradle",
            "build",
        )
        | ("dotnet", "build" | "publish" | "pack")
        | ("cargo", "check")
        | ("make", "all")
        | ("mvn", "compile" | "package")
        | ("sh" | "bash" | "zsh", "build.sh") => Build,
        ("git", "clone" | "fetch" | "pull" | "push")
        | ("rclone", "sync" | "copy" | "copyto" | "move") => Transfer,
        (
            "git",
            "add" | "branch" | "checkout" | "commit" | "diff" | "log" | "merge" | "rebase"
            | "restore" | "show" | "status" | "switch" | "tag",
        ) => VersionControl,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
