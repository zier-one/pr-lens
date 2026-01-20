# 半自动化 PR Review CLI 工具详细设计（Gitea + Codex）

本文档给出一个面向生产环境的 Rust CLI 方案：输入一个 Gitea PR URL，在本地对应仓库的 Git 克隆目录中执行，自动拉取 PR 元信息与代码变更，调用 Codex（LLM）生成两份 Markdown 产物（Review 意见、Review 指南），并强制导出可复现的 `context.md` 输入快照。

需求来源：`.codex/design/pr-reviewer-requirements.md`；Gitea OpenAPI：`gitea-api.yaml`。

---

## 1. 范围与关键约束（MVP）

### 1.1 必做能力
- 平台仅支持 Gitea。
- 形式为 Rust 命令行工具：`reviewer review "<pr_url>"`。
- 命令执行时的当前目录必须位于待 Review 项目的本地 Git 克隆仓库中（工具自动定位仓库根目录）。
- 输出仅导出 Markdown 文件（终端只打印进度与导出路径，不直接刷屏报告正文）：
  - `review_opinions.md`
  - `review_guide.md`
  - `context.md`（必须导出，用于复现输入）
- AI 通过可配置的 Codex/LLM 服务端点调用（模型、base_url、温度等可配置）。
- Gitea 认证仅支持环境变量 `GITEA_TOKEN`（输出/日志不得泄漏 token）。

### 1.2 明确不做（MVP）
- 不回写评论到 PR。
- 不自动 clone 仓库（要求在本地已有 clone 的仓库内运行）。
- 不做全仓静态扫描（默认只基于 PR 变更 + 最小必要上下文）。
- 不提供 `quick|standard|deep` 模式选择（固定为 deep；但仍需体量保护与必要降级）。

---

## 2. 端到端流程概览

### 2.1 端到端 ASCII 架构

```
------------------+     HTTPS      +---------------------+
| reviewer (Rust) |--------------->| Gitea API (api/v1)  |
|  PR URL + cfg   |                |  PR/meta/files/patch |
+--------+---------+                +----------+----------+
         |                                     |
         | (git)                                |
         v                                     v
 +------------------+                  +-------------------+
 | Local Git Repo   |                  | Patch/Diff Text   |
 | (safe temp worktree)                | (may be truncated)|
 +---------+--------+                  +---------+---------+
           |                                     |
           +------------------+------------------+
                              |
                              v
                    +----------------------+
                    | Prompt Assembly      |
                    | meta + stats + diff  |
                    | + local context      |
                    +----------+-----------+
                               |
                               | HTTPS (LLM)
                               v
                       +---------------+
                       | Codex / LLM   |
                       +-------+-------+
                               |
                               v
                    +----------------------+
                    | Render & Export      |
                    | opinions/guide/context|
                    +----------------------+
```

### 2.2 顺序流程（Sequence）

```
CLI
 |-- load config (cli/env/file/default)
 |-- parse PR URL -> {scheme, host, prefix, owner, repo, index}
 |-- locate local git root + validate remote matches PR repo
 |-- call Gitea: GET pull request meta
 |-- call Gitea: GET pull request files (paged)
 |-- call Gitea: GET pull request patch/diff (best-effort)
 |-- create temp git worktree at base sha (safe, no污染当前工作区)
 |-- apply patch to temp worktree (best-effort)
 |-- produce normalized + filtered diff (with budgets & truncation markers)
 |-- assemble prompt inputs (opinions & guide)
 |-- call LLM twice (opinions / guide)
 |-- validate output format (lightweight) + export md files
 |-- cleanup temp worktree
```

---

## 3. CLI 设计

### 3.1 命令与参数

核心命令：
- `reviewer review "<pr_url>"`

建议参数（与需求一致，保持少而清晰）：
- `--config "<path>"`：配置文件路径（可选，未提供则按约定路径发现）。
- `--output-dir "<dir>"`：导出目录（默认 `./reviewer-out`）。
- `--max-files <n>`：文件数上限（用于保护体量，默认例如 `500`）。
- `--max-diff-bytes <n>`：diff 总字节上限（默认例如 `800000`）。
- `--verbose`：更详细的阶段与耗时输出。
- `--log-file "<path>"`：可选写入日志文件（避免把细节刷到终端）。

说明：
- 不提供 `--format`（固定 Markdown）。
- 不提供 token 注入参数（仅环境变量）。
- 不提供模式选择（固定 deep），但仍允许通过体量阈值控制截断/降级行为。

### 3.2 终端输出约定
- 仅打印阶段、关键错误、最终导出目录与文件路径。
- 不直接打印 `review_opinions.md` 与 `review_guide.md` 正文。

---

## 4. 配置体系

### 4.1 配置发现优先级
1) CLI 参数  
2) 环境变量（仅用于 token / API key 等敏感项；也可用于少量运行时开关）  
3) 配置文件（找到即用）：
   - `./reviewer.toml`
   - `./.reviewer.toml`
   - `~/.config/reviewer/reviewer.toml`
4) 代码默认值

### 4.2 配置结构（TOML）

```toml
[gitea]
api_base_url = ""                # 可选：空表示由 PR URL 推导（支持有前缀路径的部署）
insecure_skip_tls_verify = false # 仅在企业内网自签名场景使用
timeout_seconds = 30
max_retries = 3

[llm]
provider = "openai"              # "openai" | "compatible"
base_url = "https://api.openai.com/v1"
api_key_env = "OPENAI_API_KEY"
model = "gpt-5"
temperature = 0.2
timeout_seconds = 90
max_retries = 3

[prompts]
review_opinions_path = ""        # 可选：空表示使用内置默认 prompt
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
]
max_diff_lines_per_file = 800
max_total_diff_bytes = 800000
```

敏感信息策略：
- `GITEA_TOKEN` 只从环境变量读取；`OPENAI_API_KEY`（或 `llm.api_key_env` 指定）只从环境变量读取。
- `context.md` 与日志中仅记录“使用了哪个 env key 名称”，不得记录实际值。

---

## 5. Gitea 集成设计

### 5.1 URL 解析与 API Base 推导

目标：从 Gitea PR 页面 URL 推导 `{owner, repo, index}`，并尽可能兼容“带前缀路径”的部署方式。

支持示例：
- `https://gitea.example.com/owner/repo/pulls/123`
- `https://gitea.example.com/gitea/owner/repo/pulls/123/files`

解析规则（推荐）：
1) 使用标准 URL 解析（scheme/host/path/query）。  
2) 将 path 按 `/` 分段，定位 `"pulls"` 段：`[..., owner, repo, "pulls", index, ...]`。  
3) prefix 为 owner 之前的所有段（可为空）。  
4) `api_base_url`：
   - 若配置 `gitea.api_base_url` 非空则使用配置；
   - 否则使用 `"{scheme}://{host}/{prefix}/api/v1"`（prefix 为空则为 `"{scheme}://{host}/api/v1"`）。

失败策略：
- URL 不符合预期结构时直接失败，提示“仅支持 Gitea PR URL（.../owner/repo/pulls/index）”。

### 5.2 API 端点（来自 `gitea-api.yaml`）

MVP 需要的端点：
- PR 元信息：`GET /repos/{owner}/{repo}/pulls/{index}`（响应 `PullRequest`，包含 `base.sha`/`head.sha` 等字段）。
- 变更文件列表：`GET /repos/{owner}/{repo}/pulls/{index}/files`（响应 `ChangedFileList`，分页通过 `page/limit` + `X-HasMore` 等 header）。
- PR diff/patch：`GET /repos/{owner}/{repo}/pulls/{index}.{diffType}`，其中 `diffType` 为 `diff|patch`，并支持 query `binary`：
  - 优先拉取 `patch`（用于 `git apply`）；必要时可回退为 `diff`（仅用于分析输入，无法应用）。

认证方式：
- `Authorization: token <GITEA_TOKEN>`（当 `GITEA_TOKEN` 存在时附加；不存在则匿名访问，私有仓库会失败）。

重试与超时：
- 对 Gitea API 采用短超时（如 30s）+ 有限重试（如 3 次）+ 指数退避（带随机抖动），仅对网络/5xx/429 等可恢复错误重试。

---

## 6. 本地 Git 集成与“无污染”实现

### 6.1 仓库定位与一致性校验

仓库根目录定位：
- `git rev-parse --show-toplevel`

一致性校验（尽可能严格，失败则中止）：
- 读取本地 `origin` 的 remote URL（`git remote get-url origin`），解析为 host + `owner/repo`。
- 与 PR URL 解析出的 `{host, owner, repo}` 对比：
  - host 与 owner/repo 都不一致时：中止并提示“请在对应仓库的本地克隆目录中运行”。

说明：此校验不依赖 Gitea API，避免额外权限问题；只做最小必要检查。

### 6.2 临时 worktree 策略

目标：不修改用户当前分支、不写入工作区文件；所有 patch 应用与 diff 生成都在临时 worktree 中完成。

推荐实现（git worktree）：
1) 在系统临时目录（或输出 pack 目录下的临时子目录）创建唯一工作目录 `tmp_worktree_dir`。
2) `git worktree add --detach "<tmp_worktree_dir>" "<base_sha>"`
3) 在 `tmp_worktree_dir` 内执行 `git apply` 应用 patch（不更新 index；必要时增加 `--whitespace=nowarn`，避免纯格式问题导致失败）。
4) 生成用于分析的 diff：在 `tmp_worktree_dir` 内执行  
   `git diff --no-color --patch --full-index --unified=8`
5) 完成后清理：`git worktree remove --force "<tmp_worktree_dir>"`（并处理异常路径上的清理保证）。

失败/降级：
- 若 base sha 在本地不存在导致无法创建 worktree：直接失败并提示用户先 `git fetch` 更新本地仓库。
- 若 patch 下载失败或 `git apply` 失败：降级为“仅基于 Gitea diff/patch 文本（若有）+ 文件列表”进行分析，并在所有输出中声明“未成功重放 PR 改动，部分上下文缺失”。

---

## 7. Diff 规范化、过滤与体量控制

### 7.1 规范化（最少但必要）
- 统一换行符为 LF。
- 以 `diff --git a/... b/...` 为文件块边界进行切分（便于 per-file 截断与统计）。
- 对二进制/不可读 patch：
  - 不把二进制内容发送给 LLM；
  - 仅保留元信息（文件名、状态、大小（若可得）、提示“binary”）。

### 7.2 默认过滤策略（可配置覆盖）
目标：减少噪音，避免把明显不适合交给 LLM 的内容发送出去。

实现要点：
- `filters.ignore_globs` 基于 glob 匹配文件路径（建议用 `globset`）。
- 被忽略的文件仍出现在 `context.md` 的“文件清单”里，但其 diff 内容不会进入 LLM 输入，并明确标注“ignored”原因。

### 7.3 体量预算与截断策略

预算来源：
- CLI：`--max-files` / `--max-diff-bytes`
- 配置：`filters.max_total_diff_bytes` / `filters.max_diff_lines_per_file`

截断策略（推荐默认“降级而非硬失败”，但需明确声明范围）：
1) 文件数超过上限：仅保留前 N 个（可按路径稳定排序），其余记为 omitted（原因：too_many_files）。
2) 单文件 diff 超过 `max_diff_lines_per_file`：截断后追加哨兵行，例如：
   - `... [TRUNCATED: diff lines exceeded max_diff_lines_per_file]`
3) 总 diff 字节超过 `max_total_diff_bytes`：停止追加后续文件 diff，并把剩余文件标记 omitted（原因：max_total_diff_bytes）。

输出要求：
- `review_opinions.md` / `review_guide.md` / `context.md` 都必须列出：
  - 被忽略/被截断/未分析的文件清单与原因。
- Prompts 中必须显式告知模型“输入可能不完整”，避免过度确定性表达。

---

## 8. Prompt 设计与 LLM 调用

### 8.1 两类输出与两次调用

为降低单次输出的复杂度与漂移，固定两次调用：
- 调用 A：生成 `review_opinions.md`
- 调用 B：生成 `review_guide.md`

两次调用共享同一份输入快照（PR 元信息、文件列表摘要、过滤后的 diff、范围声明），但使用不同的 prompt 模板约束输出结构。

### 8.2 输入快照（context）结构（建议）

```
<PR_META>
title, body, base/head, sha, labels, draft/merged...
</PR_META>

<CHANGE_SUMMARY>
files count, additions/deletions, dir distribution
</CHANGE_SUMMARY>

<CHANGED_FILES>
- path | status | +additions/-deletions | previous_filename?
</CHANGED_FILES>

<DIFF>
... filtered + truncated diff (diff --git blocks)
</DIFF>

<SCOPE_NOTICE>
ignored/truncated/omitted files + reasons
</SCOPE_NOTICE>
```

本地上下文（按需、最小化）：
- MVP 以 diff 为主；额外上下文优先用“增加 unified 行数”的本地 `git diff --unified=8` 解决，避免再读取整文件导致爆上下文。
- 对少量高价值配置文件（如 `Cargo.toml`、`package.json`、`README*`）可在体量允许时附加完整内容或关键片段（同样受预算限制）。

### 8.3 输出格式约束（必须）

Review 意见：固定 Markdown 模板，单条意见必须包含：
- 严重度：`low|medium|high|critical`
- 分类：`correctness|security|performance|maintainability|testing|documentation|style|api|compatibility`
- 定位：文件路径 +（若可得）行号/函数/模块；引用必要 diff 片段作为证据
- 分析：原因、后果、触发条件/边界
- 建议：可执行修改 + 验证方式
- 置信度：`low|medium|high`

Review 指南：固定结构（摘要、改动地图、关键路径、风险区、推荐路线、验证方式、待确认问题、范围声明）。

### 8.4 输出校验（轻量）
不做复杂解析（避免过度工程化），仅做最少检查：
- 是否包含关键标题/字段关键字（例如“严重度/分类/置信度”或约定的 section 标题）。
- 不满足时：
  - 在导出文件顶部标注“格式不符合预期”；
  - 保留原始输出内容，便于人工查看与追溯。

### 8.5 LLM 客户端（OpenAI/兼容）

配置项：
- provider/base_url/model/temperature/timeout/max_retries
- API key 从 `llm.api_key_env` 指定的环境变量读取

可靠性：
- 超时、重试与退避（与 Gitea 分开配置）。
- 输出中记录：模型名、温度、时间戳、调用次数、每次输入规模（字节/行数）。

---

## 9. 导出产物与文件布局

### 9.1 输出目录与 pack 目录

为避免覆盖与便于追溯，推荐每次运行创建独立 pack 目录：
- 输出根目录：`--output-dir`（默认 `./reviewer-out`）
- pack 目录名：`pr-<index>-<owner>-<repo>-<yyyyMMdd-HHmmss>`

pack 内固定文件名：
- `review_opinions.md`
- `review_guide.md`
- `context.md`

### 9.2 `context.md` 内容约定（可复现）
必须包含（按固定顺序）：
- 工具版本与构建信息（例如 git commit、编译时间，若可得）
- 配置摘要（脱敏；仅记录启用项与阈值、prompt 路径、llm base_url/model 等）
- PR 元信息（来自 Gitea）
- 文件清单与统计（来自 Gitea files + 本地计算）
- 用于分析的 diff 文本（过滤/截断后的最终版本）
- ignored/truncated/omitted 清单（含原因）
- 两次 LLM 调用的输入规模与调用参数（脱敏）

---

## 10. 模块划分与代码结构（建议）

目标：在不引入过度抽象的前提下，保持单一职责与可测性。

建议单 crate 结构：
- `Cargo.toml`
- `src/main.rs`：入口、错误码、进度输出
- `src/cli.rs`：clap 定义与参数解析
- `src/config.rs`：配置加载、优先级合并、脱敏摘要
- `src/pr_url.rs`：Gitea PR URL 解析与 api_base 推导
- `src/gitea.rs`：Gitea API 客户端（含分页与重试）
- `src/git.rs`：本地 Git 操作（定位、remote 校验、worktree、apply、diff）
- `src/diff.rs`：diff 切分、过滤、截断、统计、范围声明构建
- `src/prompts.rs`：内置默认 prompts + 覆盖加载
- `src/llm.rs`：LLM 客户端（openai/compatible）、重试与超时
- `src/render.rs`：把 LLM 输出与范围声明拼装成最终 Markdown（含轻量校验标记）
- `src/output.rs`：输出目录创建、写文件、原子写入（先写临时文件再 rename）
- `src/logging.rs`：tracing 初始化、--verbose、--log-file

依赖建议（均为常见稳定库）：
- `clap`、`serde`、`toml`、`reqwest`、`url`
- `tokio`（异步）+ `tracing`
- `globset`（忽略规则）
- `tempfile`（临时目录）
- `anyhow` 或 `thiserror`（错误处理；推荐对外用友好错误码/信息）

---

## 11. 关键失败场景与处理

- `GITEA_TOKEN` 缺失且仓库私有：明确提示需要设置 `GITEA_TOKEN`，且不得打印 token。
- PR URL 无法解析：提示期望格式与示例。
- 本地不在 git 仓库：提示需要在仓库 clone 目录内运行。
- 本地 origin 与 PR 仓库不一致：中止并提示切换到正确仓库。
- PR patch 下载失败：降级为“仅元信息 + 文件列表”（并强声明 diff 缺失）。
- `git worktree`/`git apply` 失败：降级并在输出中列出原因；同时保留已获取的 patch/diff 文本到 `context.md` 便于排查。
- diff 被截断/忽略：三份输出都要列出范围声明，且 prompts 强制模型输出不确定项与问题清单。
- LLM 输出不符合模板：在导出文件顶部标记并保留原文。

---

## 12. 验收与测试策略（面向可执行）

### 12.1 验收对照（核心链路）
在 PR 对应仓库的本地克隆目录中，给定有效 Gitea PR URL：
- 能解析 owner/repo/index 并推导 api_base_url
- 能拉取 PR 元信息、文件列表、patch/diff（允许在大 PR 场景降级）
- 不污染当前工作区（worktree 内应用 patch；执行前后当前分支与工作区文件不变）
- 导出 `review_opinions.md` / `review_guide.md` / `context.md`
- 终端输出导出路径与结果

### 12.2 单元测试（建议）
- `pr_url`：多种 URL 形态解析、带前缀路径、尾部多余段落、非法 URL。
- `config`：优先级合并与默认值、敏感项不落盘。
- `diff`：按 `diff --git` 切分、glob 过滤、行数与字节截断、范围声明生成稳定。

### 12.3 集成测试（建议）
- 用固定的 patch fixture + 本地临时 git 仓库，验证：
  - worktree 创建/清理
  - `git apply` + `git diff` 生成的 diff 结构可被切分/过滤
- Gitea API 采用 mock server（如 `wiremock`）覆盖：
  - 分页 headers（`X-HasMore`）
  - 401/403/404/5xx 重试策略

---

## 13. 实施顺序建议（最小可交付）

1) CLI + 配置加载（含默认值与优先级）  
2) PR URL 解析 + Gitea 客户端（PR meta/files/patch）  
3) 本地 git 校验 + worktree + patch apply + 生成本地 diff  
4) diff 切分/过滤/截断 + `context.md` 组装与导出  
5) prompts（内置 + 覆盖）+ LLM 调用（两次）  
6) Markdown 导出与轻量格式校验 + 错误路径完善  
7) 测试与验收脚本（按 12 章逐项固化）  

