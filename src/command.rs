//! Safe construction and validation of process and shell command lines.
//!
//! `--test-command` is intentionally evaluated by a shell, so shell operators
//! inside it are a documented feature, not a bug. The security boundary is
//! narrower and explicit:
//!
//! - values *derived* from CLI flags or benchmark manifests and interpolated
//!   into a shell string must be single, inert words;
//! - every string handed to `bash -lc` must be free of NUL and control bytes
//!   that could truncate or reinterpret the command;
//! - no validation path may panic, and every rejection is a structured,
//!   deterministic error that names the offending field and value.

use std::{collections::BTreeSet, fmt};

/// Maximum accepted length of a single shell word (e.g. a Cargo package name).
pub const MAX_SHELL_WORD_BYTES: usize = 256;

/// Maximum accepted length of a complete shell command line.
pub const MAX_SHELL_COMMAND_BYTES: usize = 65_536;

/// Structured, actionable error returned when a command cannot be built safely.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandConstructionError {
    Empty {
        field: &'static str,
    },
    NulByte {
        field: &'static str,
    },
    ControlCharacter {
        field: &'static str,
        byte: u8,
    },
    TooLong {
        field: &'static str,
        limit: usize,
    },
    UnsafeShellWord {
        field: &'static str,
        value: String,
    },
    LeadingDash {
        field: &'static str,
        value: String,
    },
    PackageScopeConflict {
        selected: String,
        command_scope: String,
    },
}

impl fmt::Display for CommandConstructionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty { field } => {
                write!(f, "empty {field}; pass a non-empty value")
            }
            Self::NulByte { field } => {
                write!(f, "nul byte in {field}; remove control bytes")
            }
            Self::ControlCharacter { field, byte } => {
                write!(
                    f,
                    "control byte 0x{byte:02x} in {field}; remove control bytes"
                )
            }
            Self::TooLong { field, limit } => {
                write!(f, "{field} exceeds the maximum length of {limit} bytes")
            }
            Self::UnsafeShellWord { field, value } => {
                write!(
                    f,
                    "unsafe shell word in {field}: {value:?}; use a plain value made of letters, digits, '-' or '_'"
                )
            }
            Self::LeadingDash { field, value } => {
                write!(
                    f,
                    "option-like value in {field}: {value:?}; a leading '-' can be confused with a command flag"
                )
            }
            Self::PackageScopeConflict {
                selected,
                command_scope,
            } => {
                write!(
                    f,
                    "conflicting package scopes: --package selects [{selected}] but --test-command selects [{command_scope}]; make the package selection in --test-command match --package exactly, or remove the package flags from one of them"
                )
            }
        }
    }
}

impl std::error::Error for CommandConstructionError {}

fn first_control_byte(value: &str) -> Option<u8> {
    value
        .bytes()
        .find(|byte| *byte == 0 || *byte < 0x20 || *byte == 0x7f)
}

/// Reject a value that will be interpolated as exactly one word into a shell
/// string. The allowlist mirrors `benchmark_id_is_safe`: only ASCII letters,
/// digits, `-`, `_`, `.` and `+` are accepted. This prevents `;`, `&&`, `$()`,
/// backticks, quotes, whitespace and glob characters from changing the command.
pub fn validate_shell_word(
    value: &str,
    field: &'static str,
) -> Result<(), CommandConstructionError> {
    if value.is_empty() {
        return Err(CommandConstructionError::Empty { field });
    }
    if value.len() > MAX_SHELL_WORD_BYTES {
        return Err(CommandConstructionError::TooLong {
            field,
            limit: MAX_SHELL_WORD_BYTES,
        });
    }
    if let Some(byte) = first_control_byte(value) {
        return Err(if byte == 0 {
            CommandConstructionError::NulByte { field }
        } else {
            CommandConstructionError::ControlCharacter { field, byte }
        });
    }
    if value.starts_with('-') {
        return Err(CommandConstructionError::LeadingDash {
            field,
            value: value.to_owned(),
        });
    }
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'+'))
    {
        return Err(CommandConstructionError::UnsafeShellWord {
            field,
            value: value.to_owned(),
        });
    }
    Ok(())
}

/// Validate a complete command line just before it is executed by `bash -lc`.
/// Shell syntax is allowed; only bytes that can corrupt or truncate the string
/// are rejected.
pub fn validate_shell_command(
    command: &str,
    field: &'static str,
) -> Result<(), CommandConstructionError> {
    if command.is_empty() {
        return Err(CommandConstructionError::Empty { field });
    }
    if command.len() > MAX_SHELL_COMMAND_BYTES {
        return Err(CommandConstructionError::TooLong {
            field,
            limit: MAX_SHELL_COMMAND_BYTES,
        });
    }
    // Tab and newline are legitimate shell separators; everything else in the
    // C0 range and DEL is a control byte with no place in a command line.
    if let Some(byte) = command.bytes().find(|byte| {
        *byte == 0 || (*byte < 0x20 && *byte != b'\t' && *byte != b'\n') || *byte == 0x7f
    }) {
        return Err(if byte == 0 {
            CommandConstructionError::NulByte { field }
        } else {
            CommandConstructionError::ControlCharacter { field, byte }
        });
    }
    Ok(())
}

/// Package scope written into a user-supplied `--test-command`, if any.
#[derive(Default)]
struct CommandPackageScope {
    /// Original `-p`/`--package` specs, in command order.
    packages: Vec<String>,
    workspace: bool,
    excludes: Vec<String>,
    manifest_paths: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum ShellToken {
    Word(String),
    Separator,
}

/// Split a shell command into words and command separators.
///
/// This is deliberately a small recogniser, not a shell: it understands
/// quoting, escapes, comments and the operators that separate commands so
/// package flags can be attributed to the Cargo invocation that carries
/// them. Expansions such as `$PKG` are kept verbatim, so an unverifiable
/// package spec compares unequal to the CLI selection and is reported
/// instead of silently trusted.
#[allow(unused_assignments)] // the final flush!() resets state that is then dropped
fn shell_tokens(command: &str) -> Vec<ShellToken> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut has_current = false;
    let mut chars = command.chars().peekable();

    macro_rules! flush {
        () => {
            if has_current {
                tokens.push(ShellToken::Word(std::mem::take(&mut current)));
                has_current = false;
            }
        };
    }

    while let Some(ch) = chars.next() {
        match ch {
            ch if ch.is_whitespace() => {
                flush!();
                if ch == '\n' {
                    tokens.push(ShellToken::Separator);
                }
            }
            '#' if !has_current => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        break;
                    }
                }
                tokens.push(ShellToken::Separator);
            }
            ';' | '|' | '&' | '(' | ')' | '`' | '<' | '>' => {
                flush!();
                tokens.push(ShellToken::Separator);
            }
            '$' if chars.peek() == Some(&'(') => {
                flush!();
                chars.next();
                tokens.push(ShellToken::Separator);
            }
            '\'' => {
                has_current = true;
                for next in chars.by_ref() {
                    if next == '\'' {
                        break;
                    }
                    current.push(next);
                }
            }
            '"' => {
                has_current = true;
                while let Some(next) = chars.next() {
                    match next {
                        '"' => break,
                        '\\' => match chars.peek() {
                            Some('"' | '\\' | '$' | '`') => {
                                current.push(chars.next().expect("peeked character"));
                            }
                            Some('\n') => {
                                chars.next();
                            }
                            _ => current.push('\\'),
                        },
                        _ => current.push(next),
                    }
                }
            }
            '\\' => match chars.next() {
                Some('\n') | None => {}
                Some(next) => {
                    has_current = true;
                    current.push(next);
                }
            },
            _ => {
                has_current = true;
                current.push(ch);
            }
        }
    }
    flush!();
    tokens
}

fn is_env_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && !name.starts_with(|ch: char| ch.is_ascii_digit())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Arguments after `cargo` when a command segment invokes Cargo, allowing
/// leading environment assignments and common wrappers (`env`, `command`).
fn cargo_args(segment: &[String]) -> Option<&[String]> {
    let mut index = 0;
    let mut after_env = false;
    while let Some(word) = segment.get(index) {
        if is_env_assignment(word) {
            index += 1;
        } else if matches!(word.as_str(), "env" | "command" | "exec" | "time" | "!") {
            after_env = word == "env";
            index += 1;
        } else if after_env && (word == "-u" || word == "--unset") {
            index += 2;
        } else if after_env && word.starts_with('-') {
            index += 1;
        } else {
            break;
        }
    }
    let program = segment.get(index)?;
    let basename = program.rsplit('/').next().unwrap_or(program);
    (basename == "cargo").then(|| &segment[index + 1..])
}

/// Long Cargo options whose separate value must not be read as a flag.
const VALUE_OPTIONS: &[&str] = &[
    "--bench",
    "--bin",
    "--build-jobs",
    "--color",
    "--config",
    "--example",
    "--features",
    "--filter-expr",
    "--jobs",
    "--message-format",
    "--partition",
    "--profile",
    "--retries",
    "--run-ignored",
    "--slow-timeout",
    "--success-output",
    "--failure-output",
    "--final-status-level",
    "--target",
    "--target-dir",
    "--test",
    "--test-threads",
    "--timeout",
    "--timings",
];

fn command_package_scope(command: &str) -> CommandPackageScope {
    let mut scope = CommandPackageScope::default();
    let mut segment: Vec<String> = Vec::new();
    // A trailing separator makes the final segment go through the same path.
    let tokens = shell_tokens(command)
        .into_iter()
        .chain(std::iter::once(ShellToken::Separator));

    for token in tokens {
        match token {
            ShellToken::Word(word) => segment.push(word),
            ShellToken::Separator => {
                collect_segment_scope(&segment, &mut scope);
                segment.clear();
            }
        }
    }
    scope
}

fn collect_segment_scope(segment: &[String], scope: &mut CommandPackageScope) {
    let Some(args) = cargo_args(segment) else {
        return;
    };
    let mut index = 0;
    // `cargo +stable test ...`
    if args.get(index).is_some_and(|word| word.starts_with('+')) {
        index += 1;
    }
    let Some(subcommand) = args.get(index).map(String::as_str) else {
        return;
    };
    index += 1;
    match subcommand {
        "nextest" => {
            // `cargo nextest run ...`; consume the nextest subcommand.
            if args.get(index).is_some_and(|word| !word.starts_with('-')) {
                index += 1;
            }
        }
        "test" | "t" | "bench" | "build" | "b" | "check" | "c" | "clippy" | "run" | "r" | "doc" => {
        }
        _ => return,
    }

    while index < args.len() {
        let word = args[index].as_str();
        index += 1;
        match word {
            // Everything after `--` belongs to the test binary, not Cargo.
            "--" => break,
            "--workspace" | "--all" => scope.workspace = true,
            "--package" => {
                scope
                    .packages
                    .push(args.get(index).cloned().unwrap_or_default());
                index += 1;
            }
            "--exclude" => {
                scope
                    .excludes
                    .push(args.get(index).cloned().unwrap_or_default());
                index += 1;
            }
            "--manifest-path" => {
                scope
                    .manifest_paths
                    .push(args.get(index).cloned().unwrap_or_default());
                index += 1;
            }
            _ if word.starts_with("--workspace=") || word.starts_with("--all=") => {
                scope.workspace = true;
            }
            _ if word.starts_with("--package=") => {
                scope.packages.push(word["--package=".len()..].to_owned());
            }
            _ if word.starts_with("--exclude=") => {
                scope.excludes.push(word["--exclude=".len()..].to_owned());
            }
            _ if word.starts_with("--manifest-path=") => {
                scope
                    .manifest_paths
                    .push(word["--manifest-path=".len()..].to_owned());
            }
            _ if word.starts_with("--") => {
                if !word.contains('=') && VALUE_OPTIONS.contains(&word) {
                    index += 1;
                }
            }
            _ if word.starts_with('-') && word.len() > 1 => {
                // Short-flag cluster, e.g. `-qp package-a` or `-qppackage-a`.
                // A value-taking flag ends the cluster: its remainder (or the
                // next word) is its value, never another flag.
                let cluster = &word[1..];
                for (offset, flag) in cluster.char_indices() {
                    let rest = &cluster[offset + flag.len_utf8()..];
                    match flag {
                        'p' => {
                            if rest.is_empty() {
                                scope
                                    .packages
                                    .push(args.get(index).cloned().unwrap_or_default());
                                index += 1;
                            } else {
                                scope.packages.push(rest.to_owned());
                            }
                            break;
                        }
                        'j' | 'F' | 'Z' | 'E' | 'P' => {
                            if rest.is_empty() {
                                index += 1;
                            }
                            break;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// Package name inside a Cargo package spec: `name`, `name@version` or
/// `<url>#name@version` all select the package `name`.
fn package_name_from_spec(spec: &str) -> &str {
    let after_hash = spec.rsplit('#').next().unwrap_or(spec);
    after_hash.split('@').next().unwrap_or(after_hash)
}

/// Reject a `--test-command` whose own Cargo package selection contradicts
/// the CLI `--package` selection (#322).
///
/// Mutants are discovered only in the CLI-selected packages, so a test
/// command scoped to different (or only some, or extra) packages would
/// compile and test a different scope than the one being mutated, and
/// surviving mutants could simply be untested ones. A bare
/// `--manifest-path` without the matching package selection is rejected for
/// the same reason: which package it selects cannot be verified here. The
/// conflict is
/// reported before discovery or execution. A command with no package flags
/// keeps the existing behaviour (run as written), a package-scoped command
/// without a CLI selection is left alone, and an exactly matching scope is
/// accepted without appending the selection a second time. Split commands
/// such as `cargo test -p a && cargo test -p b` are judged on their union.
pub fn validate_package_scope(
    test_command: &str,
    selected: &[String],
) -> Result<(), CommandConstructionError> {
    if selected.is_empty() {
        return Ok(());
    }
    let scope = command_package_scope(test_command);
    if scope.packages.is_empty()
        && !scope.workspace
        && scope.excludes.is_empty()
        && scope.manifest_paths.is_empty()
    {
        return Ok(());
    }

    let selected_set: BTreeSet<&str> = selected.iter().map(String::as_str).collect();
    let command_set: BTreeSet<&str> = scope
        .packages
        .iter()
        .map(|spec| package_name_from_spec(spec))
        .collect();
    if !scope.workspace && scope.excludes.is_empty() && command_set == selected_set {
        return Ok(());
    }

    let mut command_scope: Vec<String> = Vec::new();
    if scope.workspace {
        command_scope.push("--workspace".to_owned());
    }
    for exclude in &scope.excludes {
        command_scope.push(format!("--exclude {exclude}"));
    }
    for manifest_path in &scope.manifest_paths {
        command_scope.push(format!("--manifest-path {manifest_path}"));
    }
    for package in &scope.packages {
        if !command_scope.contains(package) {
            command_scope.push(package.clone());
        }
    }
    Err(CommandConstructionError::PackageScopeConflict {
        selected: selected_set.into_iter().collect::<Vec<_>>().join(", "),
        command_scope: command_scope.join(", "),
    })
}

/// Build the `-p <package>` fragment used by the default test commands.
/// Each package name is validated before it becomes part of a shell string.
pub fn package_words(packages: &[String]) -> Result<String, CommandConstructionError> {
    let mut words = Vec::with_capacity(packages.len());
    for package in packages {
        validate_shell_word(package, "--package")?;
        words.push(format!("-p {package}"));
    }
    Ok(words.join(" "))
}

/// Panic-free entry point for fuzzing arbitrary CLI/benchmark strings.
/// Reached from the fuzz target through the library crate, not the binary.
#[allow(dead_code)]
pub fn fuzz_command_construction(value: &str) {
    let _ = validate_shell_command(value, "fuzz command");
    let _ = validate_shell_word(value, "fuzz word");
    let _ = package_words(&[value.to_owned()]);
    let _ = validate_package_scope(value, &["package-a".to_owned()]);
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIELD: &str = "test field";

    #[test]
    fn shell_words_accept_plain_names() {
        for name in ["my-contract", "pool_v2", "pkg.v2", "a+b", "A1"] {
            assert_eq!(validate_shell_word(name, FIELD), Ok(()), "{name}");
        }
    }

    #[test]
    fn shell_words_reject_injection_and_argument_confusion() {
        for value in [
            "pkg; rm -rf /",
            "pkg && touch /tmp/pwn",
            "$(id)",
            "`id`",
            "pkg|cat",
            "a b",
            "a'b",
            "a\"b",
            "-pkg",
            "../etc/passwd",
            "pkg*",
        ] {
            assert!(validate_shell_word(value, FIELD).is_err(), "{value}");
        }
        assert_eq!(
            validate_shell_word("", FIELD),
            Err(CommandConstructionError::Empty { field: FIELD })
        );
        assert_eq!(
            validate_shell_word("a\u{0000}b", FIELD),
            Err(CommandConstructionError::NulByte { field: FIELD })
        );
        assert_eq!(
            validate_shell_word("a\nb", FIELD),
            Err(CommandConstructionError::ControlCharacter {
                field: FIELD,
                byte: 0x0a
            })
        );
        assert_eq!(
            validate_shell_word(&"a".repeat(MAX_SHELL_WORD_BYTES + 1), FIELD),
            Err(CommandConstructionError::TooLong {
                field: FIELD,
                limit: MAX_SHELL_WORD_BYTES
            })
        );
    }

    #[test]
    fn shell_commands_keep_documented_syntax_but_reject_control_bytes() {
        for command in [
            "cargo test -q",
            "cd contracts && cargo +stable test auth",
            "RUSTFLAGS='-Dwarnings' cargo test -q -- --nocapture",
            "cargo test -q -p my-contract",
        ] {
            assert_eq!(validate_shell_command(command, FIELD), Ok(()), "{command}");
        }
        assert_eq!(
            validate_shell_command("cargo\0 test", FIELD),
            Err(CommandConstructionError::NulByte { field: FIELD })
        );
        assert_eq!(
            validate_shell_command("cargo\r test", FIELD),
            Err(CommandConstructionError::ControlCharacter {
                field: FIELD,
                byte: 0x0d
            })
        );
        assert_eq!(
            validate_shell_command("", FIELD),
            Err(CommandConstructionError::Empty { field: FIELD })
        );
    }

    #[test]
    fn package_words_are_validated_before_interpolation() {
        assert_eq!(
            package_words(&["one".to_owned(), "two".to_owned()]),
            Ok("-p one -p two".to_owned())
        );
        assert_eq!(
            package_words(&["one".to_owned(), "two; id".to_owned()]),
            Err(CommandConstructionError::UnsafeShellWord {
                field: "--package",
                value: "two; id".to_owned()
            })
        );
    }

    #[test]
    fn package_scope_accepts_matching_unscoped_and_cli_free_commands() {
        let selected = vec!["package-a".to_owned(), "package-b".to_owned()];
        for command in [
            // Exactly matching scope, in every spelling Cargo accepts.
            "cargo test -q -p package-a -p package-b",
            "cargo test -q --package package-b --package=package-a",
            "cargo +stable test -qp package-a -ppackage-b",
            "RUSTFLAGS='-Dwarnings' cargo test -q -p 'package-a' -p \"package-b\"",
            "cargo test -q -p package-a@0.1.0 --package package-b",
            // Split across invocations: the union is the selection.
            "cargo test -q -p package-a && cargo test -q -p package-b",
            "cargo nextest run -p package-a -p package-b",
            "cargo test -q --manifest-path Cargo.toml -p package-a -p package-b",
            // No package flags: the custom command runs as written.
            "cargo test -q --locked",
            "true",
            // `-p` for another program, or after `--`, is not Cargo scope.
            "mkdir -p target && cargo test -q",
            "cargo test -q -- -p package-b",
        ] {
            assert_eq!(
                validate_package_scope(command, &selected),
                Ok(()),
                "{command}"
            );
        }
        // A package-scoped command without a CLI selection is untouched.
        assert_eq!(
            validate_package_scope("cargo test -q -p package-b", &[]),
            Ok(())
        );
    }

    #[test]
    fn package_scope_rejects_contradictory_selection() {
        let selected = vec!["package-a".to_owned()];
        for command in [
            "cargo test -q -p package-b",
            "cargo test -q -p package-a -p package-b",
            "cargo test -q --workspace",
            "cargo test -q --all",
            "cargo test -q --workspace --exclude package-b",
            "cargo nextest run --package package-b",
            "cd contracts && cargo test -q -p package-b",
            // An expansion cannot be verified against the selection.
            "cargo test -q -p \"$PKG\"",
            "cargo test -q -p",
            // A bare manifest path replaces the selection unverifiably.
            "cargo test -q --manifest-path contracts/Cargo.toml",
            "cargo test -q --manifest-path=contracts/Cargo.toml",
        ] {
            let error = validate_package_scope(command, &selected)
                .expect_err(&format!("{command} should conflict"));
            let message = error.to_string();
            assert!(
                message.contains("conflicting package scopes") && message.contains("[package-a]"),
                "{command}: {message}"
            );
        }
        // Selecting two packages but testing only one is also a conflict.
        assert!(validate_package_scope(
            "cargo test -q -p package-a",
            &["package-a".to_owned(), "package-b".to_owned()]
        )
        .is_err());
    }

    #[test]
    fn fuzz_entry_point_never_panics() {
        for value in ["", "\0", "\n", "a;b", "-flag", &"x".repeat(300)] {
            fuzz_command_construction(value);
        }
    }
}
