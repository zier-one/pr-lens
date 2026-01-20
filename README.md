# prlens

English | [中文](README_zh.md)

`prlens` is a semi-automated PR review CLI for Gitea. Given a Gitea Pull Request URL, it:

- fetches PR metadata / changed files / patch (or diff) from Gitea,
- builds a filtered and size-bounded diff snapshot,
- invokes your local `codex` CLI twice to generate:
  - `review_opinions.md`
  - `review_guide.md`
- exports a reproducible `context.md` containing the exact input snapshot.

`prlens` itself **does not call any LLM HTTP APIs directly**. All model/provider/auth details are delegated to your local `codex` CLI.

## How It Works (Principles)

- Reproducibility first: always exports `context.md` (prompts + PR meta + file list + filtered diff + scope notice).
- Workspace safety: uses a temporary `git worktree` (best-effort) so your current branch and working tree stay untouched.
- Budgeted context: protects you from huge PRs with explicit limits and a clear `ignored / truncated / omitted` scope notice in outputs.
- Best-effort diff replay:
  - if PR `head_sha` exists locally, it uses `git diff base...head` (three-dot) without applying a patch,
  - otherwise it checks out `base_sha` in a temp worktree and tries `git apply` (patch),
  - otherwise it falls back to the downloaded patch/diff text (may be missing or truncated).
- Local Codex only: runs `codex exec -` and captures the final message via `--output-last-message`.

## Requirements

- Rust toolchain (edition 2021)
- `git`
- A working local `codex` CLI in `$PATH` (or configure `codex.bin`)
- Access to your Gitea instance
- `GITEA_TOKEN` if the repo/PR is not publicly accessible

## Install

Build from source:

```bash
cargo build --release
./target/release/prlens --help
```

Or install to Cargo bin:

```bash
cargo install --path "."
```

## Usage

Run inside the local clone of the repo referenced by the PR URL (`prlens` validates your `origin` remote against the URL).

```bash
export GITEA_TOKEN="..."
prlens "https://gitea.example.com/owner/repo/pulls/123"
```

Outputs are written to `./prlens-out/pr-<index>-<owner>-<repo>-<timestamp>/`:

- `review_opinions.md`: actionable review comments (severity/category/evidence/suggestions)
- `review_guide.md`: a reading guide for humans (change map, key paths, risks, validation)
- `context.md`: reproducible snapshot + diagnostics (including `ignored/truncated/omitted`)

### CLI Options

- `--config "<path>"`: config file path (optional)
- `--output-dir "<dir>"`: output root dir (default `./prlens-out`)
- `--max-files <n>`: cap number of files considered (default 500)
- `--max-diff-bytes <n>`: cap total diff bytes (default from config; `800000` by default)
- `--verbose`: debug logging
- `--log-file "<path>"`: write logs to a file (instead of stderr)

## Configuration

Config discovery order:

1. `--config "<path>"`
2. `./prlens.toml`
3. `./.prlens.toml`
4. `"~/.config/prlens/prlens.toml"`

Example `prlens.toml`:

```toml
[gitea]
api_base_url = ""                # empty => derived from PR URL
insecure_skip_tls_verify = false
timeout_seconds = 30
max_retries = 3

[codex]
bin = "codex"
timeout_seconds = 10800
extra_args = []

[prompts]
review_opinions_path = ""        # empty => use built-in default prompt
review_guide_path = ""

[filters]
ignore_globs = [
  "vendor/**",
  "dist/**",
  "**/*.min.*",
  ".git/**",
  ".env*",
  "**/*.pem",
  "**/*.key",
  "Cargo.lock",
  "package-lock.json",
  "pnpm-lock.yaml",
  "yarn.lock",
]
max_diff_lines_per_file = 800
max_total_diff_bytes = 800000
```

## Security Notes

- `GITEA_TOKEN` is only used for Gitea API requests.
- The `codex` subprocess is spawned with `GITEA_TOKEN` removed from its environment.
- `context.md` records prompts, inputs, and diagnostics, but does not include the token.

## Limitations

- Gitea only.
- Does not post back to PRs; it only writes Markdown.
- Does not clone/fetch automatically; you must run it in an existing local clone.
- Large PRs may be partially reviewed due to budgets; always check the scope notice and `context.md`.

## Contributing

- Keep changes small and testable (KISS / DRY).
- Run:

```bash
cargo fmt
cargo test
```

- Add/adjust unit tests for parsing, diff filtering/budgets, and the Codex/Gitea adapters.
- If you change output contracts, update the design docs under `.codex/design/`.

## Vibecoding

This project was built end-to-end with vibecoding (LLM-assisted development). The evolving requirements and work logs live in `.codex/`.
