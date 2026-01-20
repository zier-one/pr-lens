# prlens

[English](README.md) | 中文

`prlens` 是一个面向 Gitea 的半自动化 PR Review 命令行工具。给定一个 Gitea Pull Request 页面 URL，它会：

- 从 Gitea 拉取 PR 元信息 / 变更文件清单 / patch（或 diff）；
- 构建“已过滤 + 受体量约束”的 diff 快照；
- 调用本地 `codex` CLI 两次生成：
  - `review_opinions.md`
  - `review_guide.md`
- 导出可复现的 `context.md`（包含完整输入快照）。

`prlens` 本身**不会直接调用任何 LLM 的 HTTP API**；模型/提供方/鉴权等细节完全交由你本地的 `codex` CLI 处理。

## 基本原理

- 可复现优先：始终导出 `context.md`（prompts + PR 元信息 + 文件清单 + 过滤后的 diff + 范围声明）。
- 工作区安全：best-effort 使用临时 `git worktree`，尽量保证不污染你当前分支与工作区。
- 体量受控：为大 PR 提供显式预算，并在输出中明确标注 `ignored / truncated / omitted` 的范围声明。
- best-effort 重放改动：
  - 若 PR 的 `head_sha` 在本地可用：直接用 `git diff base...head`（three-dot）生成快照，无需 apply patch；
  - 否则：在临时 worktree 中 checkout `base_sha`，并尝试 `git apply`（patch）；
  - 再否则：回退到下载到的 patch/diff 文本（可能缺失或被截断）。
- 仅使用本地 Codex：通过 `codex exec -` 调用，并使用 `--output-last-message` 捕获最终消息。

## 运行要求

- Rust 工具链（edition 2021）
- `git`
- 本地可运行的 `codex` CLI（在 `$PATH` 中，或通过 `codex.bin` 配置）
- 可访问对应 Gitea 实例
- 若仓库/PR 非公开，需要环境变量 `GITEA_TOKEN`

## 安装

从源码构建：

```bash
cargo build --release
./target/release/prlens --help
```

或安装到 Cargo bin：

```bash
cargo install --path "."
```

## 使用方法

必须在 PR 对应仓库的本地 clone 目录内运行（`prlens` 会校验你的 `origin` remote 与 PR URL 是否一致）。

```bash
export GITEA_TOKEN="..."
prlens "https://gitea.example.com/owner/repo/pulls/123"
```

输出将写入 `./prlens-out/pr-<index>-<owner>-<repo>-<timestamp>/`：

- `review_opinions.md`：可执行的 Review 意见（严重度/分类/证据/建议）
- `review_guide.md`：给人看的 Review 指南（改动地图/关键路径/风险/验证方式）
- `context.md`：可复现输入快照 + 诊断信息（含 `ignored/truncated/omitted`）

### CLI 参数

- `--config "<path>"`：配置文件路径（可选）
- `--output-dir "<dir>"`：导出根目录（默认 `./prlens-out`）
- `--max-files <n>`：参与分析的文件数上限（默认 500）
- `--max-diff-bytes <n>`：diff 总字节上限（默认使用配置；缺省为 `800000`）
- `--verbose`：debug 日志
- `--log-file "<path>"`：把日志写入文件（避免刷到 stderr）

## 配置

配置文件发现顺序：

1. `--config "<path>"`
2. `./prlens.toml`
3. `./.prlens.toml`
4. `"~/.config/prlens/prlens.toml"`

示例 `prlens.toml`：

```toml
[gitea]
api_base_url = ""                # 留空 => 由 PR URL 推导
insecure_skip_tls_verify = false
timeout_seconds = 30
max_retries = 3

[codex]
bin = "codex"
timeout_seconds = 10800
extra_args = []

[prompts]
review_opinions_path = ""        # 留空 => 使用内置默认 prompt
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

## 安全性说明

- `GITEA_TOKEN` 仅用于发起 Gitea API 请求。
- 调用 `codex` 子进程时会主动移除其环境变量中的 `GITEA_TOKEN`。
- `context.md` 会记录 prompts/输入/诊断信息，但不会包含 token。

## 限制

- 仅支持 Gitea。
- 不回写评论到 PR；只导出 Markdown 文件。
- 不会自动 clone/fetch；你需要在已有 clone 中运行。
- 大型 PR 可能因为体量预算而只做部分分析；务必查看输出中的范围声明与 `context.md`。

## 如何贡献

- 保持改动小而可测（KISS / DRY）。
- 运行：

```bash
cargo fmt
cargo test
```

- 为解析、diff 过滤/截断、Codex/Gitea 适配等逻辑补充/调整单元测试。
- 若调整输出契约，请同步更新 `.codex/design/` 下的设计文档。

## Vibecoding

本项目完全通过 vibecoding（LLM 辅助开发）迭代完成；需求与工作记录见 `.codex/`。
