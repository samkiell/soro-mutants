# Soro Mutants

[![CI](https://github.com/Ay-obami/soro-mutants/actions/workflows/ci.yml/badge.svg)](https://github.com/Ay-obami/soro-mutants/actions/workflows/ci.yml)

Soroban-aware semantic mutation testing for Stellar smart contracts.

Soro Mutants injects realistic Soroban faults into Rust contract source and runs the existing test suite against each mutant. The goal is not to find vulnerabilities in the current source. The goal is to answer a different question:

> Would your tests notice if a security-critical Soroban behavior were accidentally changed or removed?

## Why this exists

Generic Rust mutation tools are useful for language-level mutations such as arithmetic and boolean changes. Soroban contracts also rely on semantics that generic Rust tooling does not understand:

- which `Address` must authorize an operation;
- whether state TTL extension is part of the intended lifecycle;
- whether contract events are part of the observable API;
- whether value moves from the correct sender to the correct recipient.

Soro Mutants targets those semantics.

## Current operators

| Operator | Mutation |
| --- | --- |
| `AUTH-001` | Remove a require_auth() call |
| `AUTH-002` | Replace require_auth() receiver with a different Address parameter |
| `AUTH-003` | Replace require_auth_for_args(...) argument set with an empty Soroban Vec |
| `AUTH-004` | Skip or redirect authorization through a simple local require_auth() helper |
| `AUTH-005` | Replace a stored admin/owner authority Address with another Address parameter |
| `AUTH-006` | Remove or redirect authorization in a recognized Soroban initialization entrypoint |
| `AUTH-007` | Remove or redirect authorization in a recognized Soroban contract upgrade entrypoint |
| `CALL-001` | Replace direct Env::invoke_contract dependency address with another typed Address parameter |
| `CALL-002` | Replace a generated contract-client call argument with another compatible typed parameter |
| `CALL-003` | Remove a supported generated contract-client return mismatch check |
| `EVENT-001` | Remove a Soroban event publication (env.events().publish(...)) |
| `EVENT-002` | Remove a standalone #[contractevent] typed event publication |
| `EVENT-003` | Replace an Address field in a typed Soroban event with another Address parameter |
| `EVENT-004` | Replace a numeric field in a typed Soroban event with zero |
| `EVENT-005` | Replace a typed Soroban event topic Address with another Address parameter |
| `STORAGE-001` | Replace a direct Soroban storage class accessor with another storage class |
| `TOKEN-001` | Swap the sender and recipient arguments of a token transfer |
| `TOKEN-002` | Swap the owner and spender Address arguments of a token allowance call |
| `TOKEN-003` | Replace a typed token transfer amount with zero or one |
| `TOKEN-004` | Replace a recognized token client receiver with another in-scope token client |
| `TTL-001` | Remove an extend_ttl() call on a Soroban storage accessor |
| `TTL-002` | Renew storage TTL even when remaining lifetime exceeds threshold |
| `TTL-003` | Shorten storage TTL extension target to its threshold |

The v0.1 recognizers are intentionally conservative. Generic methods that merely share names such as `require_auth`, `transfer`, `extend_ttl`, or `publish` are ignored unless the surrounding AST matches a supported Soroban pattern. See [the operator specification](docs/operators.md) for exact boundaries, and [semantic accuracy, SDK aliases, lexical shadowing, and original-source spans](docs/semantic-accuracy.md) for regression guarantees and worked examples.

## Deterministic discovery, UTF-8 and SDK re-exports

Discovery resolves conflicting, partially overlapping edits **within the same
semantic operator** by stable file/offset/operator ordering and records an
`overlapping source span` suppression reason. Mutants from distinct operators
remain independent experiments even when their spans intersect (for example,
TTL-001 versus TTL-002). Exact-span alternative edits also remain valid.
Duplicate edits are removed and IDs assigned after suppression.

Source replacements preserve the UTF-8 bytes outside their selected range.
Report locations use 1-based lines and **1-based UTF-8 byte columns**; emoji
and non-ASCII Rust identifiers do not shift mutation offsets.

The recognizer also accepts explicit local
`pub use soroban_sdk::Address as Account;` and `Env` aliases, plus
`soroban_sdk::token::Client` aliases in the current parsed file/inline
modules. Glob imports, external module loading and general Rust name
resolution remain unsupported. See
[semantic discovery guarantees](docs/semantic-discovery-quality.md)
for examples and edge cases.

## Install and CLI

Install the v0.1.5 pre-release directly from its Git tag:

```bash
cargo install --git https://github.com/Ay-obami/soro-mutants --tag v0.1.5 --locked
```

Or install from a local checkout:

```bash
cargo install --path . --locked
```

The installed binary follows Cargo's subcommand convention, so it can be invoked as `cargo soro-mutants`.

### Shell completions

Generate completions directly from the CLI's Clap command definition (Bash, Zsh, and Fish):

```bash
# Bash: load for the current session
source <(cargo soro-mutants completions bash)

# Zsh: install to a directory in your fpath (before compinit)
mkdir -p ~/.zfunc
cargo soro-mutants completions zsh > ~/.zfunc/_cargo-soro-mutants
# Add `fpath=(~/.zfunc $fpath)` before `autoload -Uz compinit && compinit` in ~/.zshrc

# Fish: install for your user
cargo soro-mutants completions fish > ~/.config/fish/completions/cargo-soro-mutants.fish
```

Create the Fish completions directory first if it does not exist. The generated scripts complete the executable `cargo-soro-mutants` (which Cargo invokes through `cargo soro-mutants`). They are not checked into the repository.

Set `NO_COLOR` (for example, `NO_COLOR=1 cargo soro-mutants --help`) to disable
ANSI color in Soro Mutants output, including help and argument errors. Any value,
including an empty value, disables color. Mutation reports are already plain text;
`--json` output is unchanged.

List semantic mutants without executing them:

```bash
cargo soro-mutants list /path/to/project
```

For scripts that only need the number of matching mutants:

```bash
count=$(cargo soro-mutants list /path/to/project --operator AUTH-001 --count-only)
```

Filter by operator, file, or function:

```bash
cargo soro-mutants list /path/to/project \
  --operator AUTH-001 \
  --file contracts/pool/src/contract.rs \
  --function propose_admin
```

Execute matching mutants:

```bash
cargo soro-mutants test /path/to/project \
  --file contracts/pool/src/contract.rs \
  --function propose_admin \
  --test-command 'cargo test -q -p phoenix-pool admin_change'
```

### Common CI workflows

Run a focused mutation gate for files changed in a pull request:

```bash
cargo soro-mutants list . --diff-base origin/main --changed-functions --json > mutants.json
cargo soro-mutants test . --diff-base origin/main --changed-functions --min-score 80 --no-progress
```

Run the complete workspace suite and retain a machine-readable result for later steps:

```bash
cargo soro-mutants test . --package my-contract --test-command 'cargo test -q -p my-contract' \
  --json --output soro-mutants.json
```

For a matrix job, split discovery into deterministic shards and pass the shard specification to
each runner:

```bash
cargo soro-mutants test . --shard "${{ matrix.shard }}/4" --json \
  --output "artifacts/mutants-${{ matrix.shard }}.json"
```

The `operators --json` command emits a versioned operator catalog for CI tooling. Consumers should
check `schema_version` before reading the `operators` array.

For different compile and test budgets, use `--compile-timeout` and `--test-timeout` (seconds):

```bash
cargo soro-mutants test /path/to/project \
  --compile-timeout 300 \
  --test-timeout 60
```

The existing `--timeout` option defaults to 120 seconds and remains the fallback for both phases. A phase-specific option overrides it only for that phase. The baseline uses the test timeout; a mutant's separate Cargo `--no-run` compile gate uses the compile timeout; mutant test execution uses the test timeout. Custom commands without a recognizable Cargo compile gate run entirely within the test timeout (including any compilation they perform). A timeout during either mutant phase still produces `TIMEOUT`.

### Parallel mutant execution

Mutants run serially by default. Use `--jobs N` (or `-j N`) to execute up to N mutants concurrently:

```bash
cargo soro-mutants test /path/to/project --jobs 4
```

Each worker uses its own scratch worktree and its own Cargo target directory under `.soro-mutants-target/mutants-parallel/`, so mutants cannot leak into each other or into the baseline cache. Results are always reported in mutant ID order, so reports are identical to serial runs. Each worker needs its own full dependency build, which costs extra disk space and makes the first (cold-cache) run more expensive. See [parallel mutant execution](docs/architecture.md#parallel-mutant-execution) for the isolation model and disk/CPU trade-offs.

### Markdown reports

Use `--markdown` with `test` to produce a deterministic Markdown summary suitable for pasting into an issue or PR. It includes generated/killed/survived/unviable/timeout counts, the semantic score (`killed / (killed + survived)`), and outcome sections with project-relative source-line links:

```bash
cargo soro-mutants test /path/to/project --markdown --output mutation-report.md
```

`--markdown` and `--json` are mutually exclusive. Without `--output`, the Markdown report is written to stdout. Empty successful runs include zero counts and all outcome sections. Relative links assume the report is viewed at the project repository root; adjust their prefix if pasting into a different context.

### Standalone HTML reports

Use `--html` to generate one self-contained HTML file with inline CSS, no scripts, and no external runtime assets:

```bash
cargo soro-mutants test /path/to/project --html --output mutation-report.html
```

The report includes outcome counts, semantic score, a per-operator breakdown, and each mutant's status, location, description, original code, and replacement code. Source and descriptions are HTML-escaped. `--html`, `--markdown`, and `--json` are mutually exclusive. With no `--output`, the HTML is written to stdout; empty successful runs still produce a valid HTML page.

To retain reports from GitHub Actions, run `cargo soro-mutants test . --html --output mutation-report.html`, then add an artifact upload step (set `if: always()` if you need reports from failed score thresholds):

```yaml
- uses: actions/upload-artifact@v4
  if: always()
  with:
    name: soro-mutants-html
    path: mutation-report.html
```

Download and open the artifact locally in a browser; no dashboard or web server is necessary.

### GitHub Actions job summary

Use `--github-summary` with `test` to append a Markdown report to the file named by `GITHUB_STEP_SUMMARY`. GitHub Actions sets this variable automatically. The summary contains all outcome counts, the semantic mutation score, and surviving mutants with source links. Existing stdout or `--output` behavior is unchanged, including when `--json` is selected. Outside Actions, an unset or empty `GITHUB_STEP_SUMMARY` makes this option a no-op; an invalid or unwritable configured path produces an actionable error. The flag is opt-in.

For a Soroban project, add `.github/workflows/mutation-summary.yml`:

```yaml
name: Semantic mutation summary
on:
  workflow_dispatch:
  pull_request:
jobs:
  mutation-test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - name: Install Soro Mutants
        run: cargo install --git https://github.com/Ay-obami/soro-mutants --branch main --locked
      - name: Run Soroban mutation tests
        run: cargo soro-mutants test . --github-summary
```

This workflow uses the current `main` branch for illustration; pin the tool to a reviewed commit or a release that includes `--github-summary` for reproducible CI. The command still runs the normal baseline and mutant tests, so its exit status is preserved. The GitHub summary file is appended to, not replaced.

### Workspace package selection

In Cargo workspaces, scope mutation testing to one or more packages using `-p` / `--package`:

```bash
# List mutants in a specific workspace package
cargo soro-mutants list /path/to/workspace -p my-contract

# Execute mutants across multiple selected packages
cargo soro-mutants test /path/to/workspace -p contract-a -p contract-b
```

For repositories with several workspaces or standalone projects, see the [monorepo invocation patterns](docs/monorepo.md).

Unselected packages in the workspace are completely excluded from mutation discovery.
During test execution:
- When using the default test command (`cargo test -q`), `-p <package>` is automatically appended for each selected package for both baseline and mutant test execution.
- When using `cargo nextest` (`--runner nextest`), `-p <package>` is similarly passed to `cargo nextest run`.
- When an explicit custom `--test-command` is provided, Soro Mutants executes the user's custom command as specified, while mutation discovery remains scoped strictly to the selected packages.
- Package flags written into a custom `--test-command` (`-p`/`--package`, `--workspace`, `--exclude`, or a bare `--manifest-path` on a Cargo invocation) must match the `--package` selection exactly. A contradictory scope, such as `-p contract-a` with `--test-command 'cargo test -q -p contract-b'`, is reported as a conflicting package scope before anything runs, instead of mutating one package while testing another. A matching scope, such as `-p my-contract --test-command 'cargo test -q -p my-contract'`, runs as written without the selection being appended a second time.

### Cache isolation and invalidation

Soro Mutants isolates Cargo build artifacts and prevents contamination between clean baselines and mutated runs:
- Baseline artifacts are stored in `<target-dir>/baseline/` and tagged with `.soro-baseline-artifact`.
- Mutant artifacts are stored in `<target-dir>/mutants-shared/` and tagged with `.soro-mutant-artifact`.
- If an artifact marker from one phase is detected in the other's directory, the contaminated directory is immediately cleared.
- A deterministic `cache-identity.json` file records run identity, covering source files (cryptographic hash of source `.rs` and manifest files), active mutation operators, test-command arguments, Rust/Cargo toolchain versions, and workspace packages.
- Whenever source code, operators, test commands, toolchains, or workspaces change, stale caches are automatically invalidated and purged before execution.
- No remote cache backend is used; all cache isolation and invalidation occurs deterministically on local disk.

### Persistent mutation-result cache (opt-in)

Reuse unchanged mutation outcomes with `--cache`. This is separate from the
Cargo build cache above and is **off by default**:

```bash
# First run populates <target-dir>/result-cache.json.
cargo soro-mutants test . --operator AUTH-001 --cache

# Identical later runs report "(cache hit)" and skip re-execution.
cargo soro-mutants test . --operator AUTH-001 --cache

# Disable reads/writes, or delete stored results before a run.
cargo soro-mutants test . --no-cache
cargo soro-mutants test . --cache --clear-cache
```

The key includes source identity, the full workspace, lockfile and toolchain
files, the resolved test command, rustc/cargo versions, all selection filters,
relevant environment variables, timeouts, and concurrency. A baseline always
runs before cache reuse; timeouts and tampered entries are never reused. See
[the result-cache documentation](docs/result-cache.md) for the complete key,
invalidation rules, and examples.

### Resuming interrupted mutation runs

Long-running mutation suites can be interrupted and safely resumed using `--resume`:

```bash
# Resume an interrupted run from the local progress file
cargo soro-mutants test /path/to/project --resume

# Specify a custom progress file path
cargo soro-mutants test /path/to/project --resume --progress-file /path/to/progress.json
```

- Local progress is saved atomically to `<target-dir>/progress.json` (or the path passed to `--progress-file`) after each completed mutant.
- Only mutants with valid completed results are skipped upon resume; interrupted or partially completed mutants are re-executed.
- Resuming is refused with a clear diagnostic if the source code, toolchain, test command, operator configuration, or workspace changes between runs.
- Malformed or incompatible progress files are rejected safely.
- The progress file is automatically cleaned up when running `cargo soro-mutants clean`.

### Versioned mutation corpus manifest

Corpus contributors can describe generalized Soroban source patterns, mutation operators, expected weak/strong test outcomes, and provenance using the [version 1 JSON manifest format](docs/corpus-manifest.md). A [JSON Schema](docs/corpus-manifest.schema.json) and [two-entry example](docs/corpus-example.json) are included.

```bash
cargo soro-mutants validate-corpus docs/corpus-example.json
```

The validator checks required fields, supported schema versions, unique identifiers, operator format, source snippets, expectations, and provenance without running mutations. Unknown optional fields remain compatible within version 1; breaking changes require a new major version.

### Opt-in benchmark matrix

The [benchmark matrix](docs/benchmark-matrix.md) reproduces documented local
and public-fixture benchmarks from a [machine-readable manifest](docs/benchmark-matrix.json).
It is never part of unit CI, and external repositories are fetched only with an
explicit `--allow-external` flag and a pinned revision:

```bash
# Safe default: local fixtures only, no network access.
cargo soro-mutants benchmark-matrix docs/benchmark-matrix.json --local-only

# Opt in to pinned public checkouts and write a structured summary.
cargo soro-mutants benchmark-matrix docs/benchmark-matrix.json \
  --allow-external --output /tmp/benchmark-summary.md
```

Every target's baseline must pass before it is scored; failed baselines are
reported without mutation results. The summary records commands, exit codes,
outcomes, timing, and revisions, and is intended for manual review before
updating `docs/benchmark.md`. It is not a security finding.

### Supported-platform policy

The versioned [v1.0 supported-platform policy](docs/supported-platforms.md)
defines supported OS/architecture, Rust MSRV 1.85, Cargo compatibility,
best-effort environments, unsupported environments, limitations, troubleshooting,
and release-readiness checks. Verify a host with:

```bash
cargo soro-mutants check-platform --json
```

The command exits non-zero with a structured report when the environment is
unsupported.

### Deterministic mutant ordering

Discovery sorts mutants by project-relative file path, source start byte, operator ID, and replacement text. Remaining ties are resolved using the source end byte, original text, function name, and description. IDs (`M0001`, `M0002`, …) are assigned only after this sort. Filesystem traversal order does not determine report or shard order.

Both text and JSON listings preserve the same sequence; repeated runs on unchanged source produce the same ordering. Shards select from this ordered list, so changing source or discovery filters may change shard membership.

### CI mutation-score thresholds

Pass `--min-score PERCENT` to `test` to make CI fail when the semantic mutation score drops below a required percentage:

```bash
cargo soro-mutants test . --min-score 80 --github-summary
```

`PERCENT` is a finite number from 0 through 100, inclusive (fractional thresholds are accepted). The score is `100 × KILLED / (KILLED + SURVIVED)`; `UNVIABLE` and `TIMEOUT` results are counted in the report but **excluded** from that denominator. With no viable mutants, the score is defined as **0%**: threshold 0 passes, while any positive threshold fails. Equality to the threshold passes. The full report is written before the threshold is evaluated, including JSON, Markdown, output files, and an optional GitHub Actions job summary. Omitting `--min-score` preserves existing exit behavior.

### Quiet output and diagnostics for CI

Pass `--no-progress` to `test` to omit the `Baseline` lines and the per-mutant progress lines from the text report; only the final summary is printed. JSON, Markdown, HTML, and SARIF output, exit codes, and `--output` are unchanged.

Diagnostics go to stderr with a lowercase `error: `, `warning: `, or `note: ` prefix, and reports go to stdout or `--output`. When a selection is empty, stderr lists the active filters and says whether the result is a valid empty selection or a possible discovery problem (no Rust sources, or files that failed to parse). Releases before this one printed fatal errors as `Error: ...`. See [troubleshooting](docs/troubleshooting.md#message-format).

### Exit codes for CI

| Code | Meaning |
| --- | --- |
| `0` | Command completed successfully; individual `KILLED` or `SURVIVED` mutant outcomes do not change this status. |
| `1` | Operational error (such as an unreadable project or failed report write). |
| `2` | Invalid CLI arguments (Clap validation). |
| `3` | Clean baseline test command failed or timed out; mutation outcomes cannot be trusted. |
| `4` | Opt-in `--min-score` threshold failed; actual semantic score is below the requested minimum. |

Treat these as command-level statuses, not codes for individual mutant outcomes. Existing scripts checking only zero versus nonzero continue to work.

### Discovery filters and CI shards

Both `list` and `test` validate `--operator` before accessing the project. IDs are
case-sensitive: `AUTH-001`, `AUTH-002`, `EVENT-001`, `TOKEN-001`, and `TTL-001`.
Unknown IDs exit with code 2 and list valid IDs; a valid ID with no matches succeeds.

Exclude generated or vendored sources from discovery with repeatable globs:

```bash
cargo soro-mutants list /path/to/project \
  --exclude-path 'vendor' --exclude-path 'generated/**' \
  --exclude-path '**/*_generated.rs'
```

Patterns match the entire project-relative path, using `/` separators. `*` matches
within one path component, `?` matches one non-separator character, and `**/`
matches zero or more directory levels. Character classes (`[ab]`) and alternatives
(`{generated,vendor}/**`) are supported; backslash escapes a literal metacharacter.
Quote patterns to prevent shell expansion. A matching directory is pruned with all
its descendants, so `vendor` excludes the root vendor directory, while `**/vendor`
also matches nested vendor directories. `*.rs` matches only root Rust files;
`**/*.rs` matches Rust files at any depth. These are globs, not gitignore rules:
there is no negation/re-inclusion, and directory patterns need no trailing slash.
Malformed patterns exit with code 2.

Exclusions apply before reading/parsing source and win over `--file`, `--function`,
and `--operator` filters. Existing ignored directories (`.git`, `target`,
`.soro-mutants-target`, `.soro-mutants-worktree`, `mutants.out`, `node_modules`)
remain ignored. Excluded source is still copied into mutation worktrees so builds
and tests can use it; exclusions change mutation discovery only.

Use `--shard INDEX/TOTAL` to divide a filtered mutant set into CI jobs:

```bash
cargo soro-mutants list /path/to/project --shard 1/4 --json
cargo soro-mutants test /path/to/project --shard 1/4 --json --output shard-1.json
```

Shard numbers are one-based (`1 <= INDEX <= TOTAL`); invalid values exit with code
2. After all discovery filters, mutants are sorted by relative file path, source
byte offset, operator ID, and replacement text, then assigned IDs. The mutant at
zero-based position `i` belongs to shard `(i % TOTAL) + 1`. IDs are retained rather
than renumbered within each shard. For identical source and filters, shards are
repeatable and disjoint, and their union equals the unsharded set. Changing the
source or filters can change IDs and shard membership.

`list`, `test`, text, JSON, and `--output` use the same selected order; `--count-only`
counts only the selected shard. JSON schema and mutant fields remain unchanged.
Empty shards succeed with no mutants and do not run a baseline. Each nonempty
shard runs its own baseline, then executes its mutants (serially unless `--jobs` is set). Run concurrent
shards in **separate project checkouts and cache directories** (for example, separate
CI jobs); the runner's scratch directory is shared within one checkout. Keep the
same source revision, filters, and total shard count across all jobs. Scores in
individual reports describe only that shard; aggregate results for a whole-run score.

Soro Mutants removes each temporary source worktree automatically. Baseline and mutant Cargo build caches are intentionally retained for reuse between runs. Preview exactly which Soro Mutants-managed paths would be removed before reclaiming disk space:

```bash
cargo soro-mutants clean /path/to/project --dry-run
cargo soro-mutants clean /path/to/project
```

The dry run prints every path the real clean would remove without deleting anything, and succeeds when there is nothing to clean. A normal clean only removes its scratch worktree and its own build-cache directories; it may also remove the empty default cache parent. It never cleans global Cargo caches.

If `--target-dir` was used for mutation runs, pass the same value to both preview and cleanup; only Soro Mutants' `baseline`, `mutants-shared`, and `mutants-parallel` subdirectories are removed from that target directory:

```bash
cargo soro-mutants clean /path/to/project --target-dir ./custom-cache --dry-run
cargo soro-mutants clean /path/to/project --target-dir ./custom-cache
```

See the [troubleshooting guide](docs/troubleshooting.md) for disk-usage checks and Soroban dependency/toolchain failures.

Machine-readable output is available on both commands:

```bash
cargo soro-mutants list /path/to/project --json
cargo soro-mutants test /path/to/project --json
```

Save text or JSON reports directly to a file with `--output <path>` (the file is created or overwritten):

```bash
cargo soro-mutants list /path/to/project --output mutants.txt
cargo soro-mutants list /path/to/project --json --output mutants.json
cargo soro-mutants test /path/to/project --output results.txt
cargo soro-mutants test /path/to/project --json --output results.json
```

Without `--output`, all existing stdout behavior remains unchanged. With `--output`, the selected report is written to the specified file instead of stdout; missing parent directories or unwritable destinations produce an error. The `list --count-only` result can also be saved to a file.

In JSON mode, stdout (when no `--output` is set) is reserved for JSON so it can be piped directly into `jq` or CI tooling. Compiler/test diagnostics may still appear on stderr.

JSON reports include `schema_version: 1` and a `mutants` array (`list`) or `results`
array (`test`). See the [JSON compatibility policy and example](docs/json-output.md),
including how to update consumers of the earlier unversioned arrays.

Results are classified as:

- `KILLED`: at least one configured test failed after the mutation.
- `SURVIVED`: the configured tests still passed.
- `UNVIABLE`: the mutated source did not compile.
- `TIMEOUT`: compile or test execution exceeded the configured timeout.

A surviving mutant is **not automatically a vulnerability**. It means the configured tests did not distinguish the mutant from the original program and needs human review.

## Proof-of-concept result

The controlled fixtures demonstrate the intended behavior:

- weak auth fixture: `AUTH-001` and `AUTH-002` both survive;
- strong auth fixture: both mutants are killed by an explicit authorization assertion.

Those opposite outcomes are enforced by the `semantic-fixtures` GitHub Actions job so the core signal cannot silently regress.

Real-repository benchmarks now show both sides of the signal:

- **Phoenix Protocol** (`aa9bfc0`): admin-change auth/event mutants survive, while explicit TTL and token-balance tests kill their corresponding mutants.
- **Soroswap Core** (`6eade00`): the focused token auth test kills both removal of `from.require_auth()` and authentication of `to` instead.
- **Stellar `soroban-examples`** (`03d42aa`): the official `single_offer` tests kill removal of `seller.require_auth()` and all three token-direction reversals in `trade()`.
- **RWA Toolkit Stellar contracts** (`a92ad6a`): sender-auth mutants are killed, while transfer-event deletion mutants survive.

Broken baselines are excluded rather than scored. Blend's integration baseline is therefore not counted as benchmark evidence in the current environment.

See [docs/benchmark.md](docs/benchmark.md) for exact commands, commit hashes, exclusions, and interpretation.

## Design principles

1. **Semantic over generic.** Do not duplicate arithmetic/comparison mutations already handled well by generic Rust mutation tools.
2. **Low false-positive pressure.** Prefer narrow recognizers and compile viability checks over broad regex mutation.
3. **Preserve source.** Parse with `syn`, but patch the original text so line numbers, formatting, and comments stay meaningful.
4. **Do not call survivors vulnerabilities.** Mutation testing evaluates test strength, not production exploitability.
5. **Respect the target repo.** Use its own Rust toolchain and configured test command.

## Project docs

- [Architecture](docs/architecture.md)
- [Operator specification](docs/operators.md)
- [Interpreting surviving mutants](docs/surviving-mutants.md)
- [Compile-only SDK compatibility matrix](docs/sdk-compatibility.md)
- [Benchmark evidence](docs/benchmark.md)
- [Benchmark matrix runner](docs/benchmark-matrix.md)
- [Persistent result cache](docs/result-cache.md)
- [Supported-platform policy](docs/supported-platforms.md)
- [Troubleshooting](docs/troubleshooting.md)
- [CI integration](docs/ci-integration.md)
- [Monorepo invocation patterns](docs/monorepo.md)
- [Performance tuning](docs/performance-tuning.md)
- [Report consumer guide](docs/report-consumer.md)
- [Roadmap](docs/roadmap.md)
- [CLI Filter Fuzzing](docs/fuzzing.md)
- [Fixture Conventions](docs/fixture-conventions.md)
- [Fixture Coverage Matrix](docs/fixture-coverage-matrix.md)
- [Compile Viability Suite](docs/compile-viability.md)
- [Drips / Stellar Wave maintainer brief](docs/drips-application.md)
- [Contributing](CONTRIBUTING.md)
- [Security policy](SECURITY.md)

## Status

[`v0.1.0`](https://github.com/Ay-obami/soro-mutants/releases/tag/v0.1.0) is the first public pre-release. The core hypothesis has been validated against controlled fixtures and multiple public Soroban codebases; the current focus is keeping the shipped operators narrow, reproducible, and low-noise.

## v1.0 release readiness

The objective release gate is documented in [docs/v1-release-checklist.md](docs/v1-release-checklist.md).

## Custom operator extension prototype

A versioned compile-time extension boundary is documented in [docs/extensions.md](docs/extensions.md), with a runnable example in `examples/custom_operator.rs`.
## Maintainer and security guides

- [v1.0 maintainer architecture overview](docs/v1-maintainer-architecture.md) — parser, discovery, runner, isolation, reporting and CLI boundaries.
- [v1.0 operator authoring guide](docs/operator-authoring.md) — conservative recognizers, fixtures and false-positive tests.
- [Dependency advisory scanning](docs/dependency-auditing.md) — continuous RustSec audit and reviewed exception policy.
- [Security policy](SECURITY.md) — reporting and diagnostic secret-redaction boundary.
