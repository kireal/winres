use super::{Activity::*, *};

#[test]
fn tool_names_are_exact_and_accept_windows_case_and_suffixes() {
    for (name, activity) in [
        ("data-loader", DataLoad),
        ("pt_data_worker", DataLoad),
        ("pg_restore", DataLoad),
        ("pytest", Test),
        ("RUSTC.EXE", Build),
        ("clang++", Build),
        ("rsync", Transfer),
        ("git", VersionControl),
        ("Claude.exe", Agent),
        ("agy", Agent),
        ("codex-app-server", Agent),
        ("Codex (Aperitif)", Agent),
        ("sshd-session", Ssh),
        ("PowerShell.EXE", Shell),
    ] {
        assert_eq!(classify(name, None), Some(activity), "{name}");
        assert_eq!(agent_tool(name), activity == Agent);
        assert_eq!(activity.is_work(), !matches!(activity, Agent | Ssh | Shell));
        assert!(!activity.label().is_empty() && activity.label().len() <= 9);
    }
}

#[test]
fn paired_command_hints_distinguish_work_on_the_same_tool() {
    for (name, token, expected) in [
        ("python", "load_data.py", DataLoad),
        ("python3.12", "dataloader.py", DataLoad),
        ("Python3.EXE", "train.py", Training),
        ("python3", "pytest", Test),
        ("torchrun", "fine_tune.py", Training),
        ("node", "ingest.js", DataLoad),
        ("dbt", "seed", DataLoad),
        ("zsh", "build.sh", Build),
        ("cargo", "build", Build),
        ("cargo", "test", Test),
        ("npm", "test", Test),
        ("git", "clone", Transfer),
        ("git", "commit", VersionControl),
        ("rclone", "sync", Transfer),
    ] {
        assert!(valid_command(name, token));
        assert_eq!(
            classify(name, Some(token)),
            Some(expected),
            "{name} {token}"
        );
    }
}

#[test]
fn generic_tools_and_partial_name_matches_do_not_imply_work() {
    for name in [
        "",
        "python3",
        "node",
        "cargo",
        "make",
        "torchrun",
        "ssh-agent",
        "agent",
        "gitlab",
        "myclaude",
        "pytest-helper",
        "claude.exe.old",
        "bash -c",
        "/bin/ssh",
        "test-data-loader",
        "xcodebuild",
    ] {
        assert_eq!(classify(name, None), None, "{name}");
    }
}

#[test]
fn command_tokens_are_allow_listed_for_the_specific_executable() {
    for (name, token) in [
        ("python3", ""),
        ("python3", "load.py"),
        ("python3", "private_load_data.py"),
        ("python3", "/tmp/train.py"),
        ("python3", r"C:\data\train.py"),
        ("python3", "train.py --flag"),
        ("python3", "train.py\n"),
        ("python3.foo", "train.py"),
        ("python3.12-worker", "train.py"),
        ("node", "load_data.py"),
        ("sh", "build.sh; echo"),
        ("cargo", "test --lib"),
        ("git", "test"),
        ("git", "COMMIT"),
        ("git", "push --force"),
        ("ssh", "build"),
    ] {
        assert!(!valid_command(name, token), "{name} {token}");
        assert_eq!(classify(name, Some(token)), None);
    }
}

#[test]
fn windows_tools_use_only_the_exact_image_or_a_supplied_operation() {
    use super::Activity::*;
    for (name, activity) in [
        ("MSBuild.exe", Build),
        ("cl.EXE", Build),
        ("csc.exe", Build),
        ("VSTest.Console.exe", Test),
        ("testhost.exe", Test),
        ("robocopy.exe", Transfer),
        ("PowerShell.exe", Shell),
    ] {
        assert_eq!(super::classify(name, None), Some(activity), "{name}");
    }
    assert_eq!(super::classify("dotnet.exe", None), None);
    assert_eq!(super::classify("dotnet.EXE", Some("test")), Some(Test));
    assert_eq!(super::classify("dotnet.EXE", Some("publish")), Some(Build));
    assert_eq!(super::classify("my-MSBuild.exe", None), None);
}
