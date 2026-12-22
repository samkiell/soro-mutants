//! Regression tests for issue #322: a package scope written into
//! `--test-command` must not contradict the CLI `-p`/`--package` selection.
//! Conflicts are reported before discovery or execution; an exactly matching
//! scope runs as written without being appended a second time.

use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static NEXT_WORKSPACE: AtomicU64 = AtomicU64::new(0);

/// A two-package workspace copied into a temp directory, so a run can be
/// checked for scratch state and source changes in the original checkout.
struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sequence = NEXT_WORKSPACE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "soro-package-scope-{}-{nonce}-{sequence}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"package-a\", \"package-b\"]\nresolver = \"2\"\n",
        )
        .unwrap();
        for package in ["package-a", "package-b"] {
            let dir = root.join(package);
            fs::create_dir_all(dir.join("src")).unwrap();
            fs::write(
                dir.join("Cargo.toml"),
                format!(
                    "[package]\nname = \"{package}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"
                ),
            )
            .unwrap();
            fs::write(
                dir.join("src/lib.rs"),
                "pub struct Address;\n\nimpl Address {\n    pub fn require_auth(&self) {}\n}\n\npub fn action(user: Address) {\n    user.require_auth();\n}\n",
            )
            .unwrap();
        }
        Self(root)
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_cargo-soro-mutants"))
            .arg("test")
            .arg(&self.0)
            .args(args)
            .output()
            .expect("cargo-soro-mutants should run")
    }

    fn source(&self, package: &str) -> String {
        fs::read_to_string(self.0.join(package).join("src/lib.rs")).unwrap()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn contradictory_package_scope_is_reported_before_execution() {
    let workspace = Workspace::new();
    let original = workspace.source("package-a");

    for (args, command_scope) in [
        (
            vec![
                "-p",
                "package-a",
                "--test-command",
                "cargo test -q -p package-b",
            ],
            "package-b",
        ),
        (
            vec![
                "--package",
                "package-a",
                "--package",
                "package-b",
                "--test-command",
                "cargo test -q --package package-a",
            ],
            "package-a",
        ),
        (
            vec![
                "-p",
                "package-a",
                "--test-command",
                "cargo test -q --workspace",
            ],
            "--workspace",
        ),
        (
            vec![
                "-p",
                "package-a",
                "--test-command",
                "cargo test -q --manifest-path Cargo.toml",
            ],
            "--manifest-path Cargo.toml",
        ),
    ] {
        let output = workspace.run(&args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("conflicting package scopes"),
            "{args:?}: {stderr}"
        );
        assert!(stderr.contains("package-a"), "{args:?}: {stderr}");
        assert!(stderr.contains(command_scope), "{args:?}: {stderr}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }

    // Nothing ran: no scratch/target state, original source untouched.
    assert!(!workspace.0.join(".soro-mutants-target").exists());
    assert!(!workspace.0.join(".soro-mutants-worktree").exists());
    assert_eq!(workspace.source("package-a"), original);
}

#[test]
fn matching_package_scope_runs_without_double_scoping() {
    let workspace = Workspace::new();
    let output = workspace.run(&[
        "-p",
        "package-a",
        "--test-command",
        "cargo test -q -p package-a",
        "--json",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    // The user's command is recorded exactly as written, not re-scoped.
    assert_eq!(
        report["metadata"]["test_command"],
        "cargo test -q -p package-a"
    );
    let mutants = report["results"].as_array().unwrap();
    assert_eq!(mutants.len(), 1);
    assert!(
        mutants[0]["mutant"]["file"]
            .as_str()
            .unwrap()
            .contains("package-a"),
        "{mutants:?}"
    );
}

#[test]
fn unscoped_custom_command_and_default_scoping_are_preserved() {
    let workspace = Workspace::new();

    // Custom command without package flags still runs as written.
    let custom = workspace.run(&["-p", "package-a", "--test-command", "true", "--json"]);
    assert!(
        custom.status.success(),
        "{}",
        String::from_utf8_lossy(&custom.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&custom.stdout).unwrap();
    assert_eq!(report["metadata"]["test_command"], "true");
    assert_eq!(report["results"].as_array().unwrap().len(), 1);

    // The default command still gains the CLI selection exactly once.
    let default = workspace.run(&["-p", "package-a", "--json"]);
    assert!(
        default.status.success(),
        "{}",
        String::from_utf8_lossy(&default.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&default.stdout).unwrap();
    assert_eq!(
        report["metadata"]["test_command"],
        "cargo test -q -p package-a"
    );
}
