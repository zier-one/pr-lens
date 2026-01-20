# 半自动化 PR Review CLI 工具需求文档（Gitea + Codex）

## 1. 背景与目标

在以 PR（Pull Request）为核心的协作流程中，Reviewer 的主要成本通常集中在：
- 快速理解 PR 的意图、改动范围与潜在影响面
- 识别风险点（正确性/安全/兼容/性能/可维护性）并给出可执行的改进建议
- 制定高效的人工 Review 路线（先看什么、怎么验证、需要问什么）

本工具的目标是提供一个面向生产环境的、可重复执行的半自动化 PR Review 辅助能力：
- 输入一个 Gitea PR 地址，自动拉取 PR 元信息与代码变更
- 基于代码变更与 PR 上下文，调用 Codex 生成：
  - 一组“可执行”的 Review 意见（尽量结构化，便于落地与追踪）
  - 一份“给人看的”Review 指南（帮助人更快理解 PR 并规划 Review 路线）
- 提示词内置默认值，同时允许通过配置进行覆盖，适配不同团队的风格与标准

工具定位：提升人工 Review 的效率与一致性；不替代最终的工程判断与合并决策。

## 2. 术语与范围

### 2.1 术语
- PR：Pull Request / Merge Request，同义，本文统一使用 PR
- Base：PR 的目标分支/目标提交（通常为主干分支最新提交）
- Head：PR 的源分支/源提交（作者提交集合的最新提交）
- Diff/Patch：代码差异，包含文件变更与 hunks（`@@` 段落）
- Review 意见：针对改动的具体问题/风险/建议（应可执行，可被验证）
- Review 指南：帮助 Reviewer 快速理解、聚焦、验证的阅读路线与检查清单

### 2.2 范围（MVP）
- 平台：仅支持 Gitea
- 形式：命令行工具（Rust 实现）
- 输入：PR URL；命令执行时的当前目录必须位于待 Review 项目的本地 Git 克隆仓库中
- 输出：Review 意见 + Review 指南（仅导出 Markdown 文件；终端不直接展示报告正文）
- AI：通过 Codex（LLM）进行分析与生成（可配置模型与服务端点）

### 2.3 明确不在范围（MVP 不做）
- 自动向 PR 回写评论（避免权限与团队流程耦合；作为后续可选增强）
- 自动 clone 仓库（要求在本地已 clone 的 Git 仓库中执行）
- 全仓级静态分析/全量扫描（默认只基于 PR 变更 + 相关上下文）
- 复杂的交互式 TUI（以简单 CLI + Markdown 输出为主）

## 3. 典型使用场景

1) 本地快速预审  
Reviewer 在打开 PR 页面前，先在本地生成一份 review pack（意见 + 指南），快速定位高风险点。

2) 团队统一 Review 标准  
通过可配置提示词与输出格式，将团队的 review checklist、风险偏好、代码风格约束固化下来。

3) PR 体量较大时的分段 Review  
工具按文件/模块生成分块摘要与风险标注，帮助 Reviewer 分批次完成审查。

## 4. 总体方案概览

### 4.1 端到端流程（ASCII）

```
+-------------+        +-------------------+
| CLI (Rust)  |  HTTPS |     Gitea API      |
| pr url + cfg+------->| meta/files/patch   |
+------+------+        +---------+---------+
       |                          |
       |                          v
       |                 +------------------+
       |                 |  Local Git Repo  |
       |                 |  apply patch &   |
       |                 |  read full ctx   |
       |                 +---------+--------+
       |                           |
       |                           v
       |                 +------------------+
       |                 | Prompt Assembly  |
       |                 | meta+diff+ctx    |
       |                 +---------+--------+
       |                           |
       |  HTTPS (LLM)              v
       +------------------->+----------------+
                            |  Codex (LLM)   |
                            +--------+-------+
                                     |
                                     v
                            +------------------+
                            | Render & Export  |
                            | markdown files   |
                            +------------------+
```

### 4.2 产物定义（Review Pack）
- `review_opinions.md`：Review 意见（Markdown）
- `review_guide.md`：Review 指南（Markdown）
- `context.md`：用于复现的输入快照（PR 元信息、过滤后的 diff、配置摘要；必须导出）

## 5. 功能需求

### 5.1 命令行接口（CLI）

#### 5.1.1 基本命令
- `reviewer review "<pr_url>"`：核心命令；必须在待 Review 项目的本地 Git 仓库中执行，生成 Review 意见与 Review 指南
- 分析深度固定为 deep：不提供 `quick/standard` 等模式选择

#### 5.1.2 常用参数（建议）
- `--config "<path>"`：指定配置文件路径（默认按约定路径自动发现）
- `--output-dir "<dir>"`：输出目录（默认 `./reviewer-out` 或 `./.codex/out`）
- `--max-files <n>` / `--max-diff-bytes <n>`：输入体量上限，避免超大 PR 失控
- `--verbose`：输出执行阶段与耗时（不输出报告正文）
- `--log-file "<path>"`（可选）：写入日志文件（不得包含 token）

#### 5.1.3 退出码约定（便于自动化）
- `0`：成功生成输出
- `2`：参数/配置错误（如 URL 无法解析等）
- `3`：Gitea 拉取失败（网络/鉴权/权限/找不到 PR）
- `4`：LLM 调用失败或输出不可用（超时/解析失败/额度不足）

### 5.2 PR URL 解析与 Gitea 支持

#### 5.2.1 URL 解析
- 必须支持 Gitea 常见 PR URL 形态（示例）：
  - `https://gitea.example.com/<owner>/<repo>/pulls/<index>`
- 解析结果至少包含：
  - `base_url`（例如 `https://gitea.example.com`）
  - `owner`、`repo`、`pr_index`

#### 5.2.2 Gitea API 交互（最小集合）
- 拉取 PR 元信息：标题、描述、作者、目标/源分支、base/head commit、状态等
- 拉取文件变更列表：文件路径、变更类型（新增/修改/删除/重命名）、增删行统计（若可得）
- 拉取 diff/patch：
  - 用于在本地临时工作区重放 PR 改动、生成可对比的变更集，并结合本地源码补充上下文
  - 需处理分页与大 PR 限制（必要时降级为“仅文件列表 + 部分 patch”）

#### 5.2.3 认证与私有仓库
- 仅支持通过环境变量 `GITEA_TOKEN` 提供访问令牌（推荐 Personal Access Token）
- 不提供 CLI 参数与配置文件的 token 注入路径
- 输出与日志中不得回显 token；发生错误时也不得泄漏认证信息

### 5.3 代码变更获取与预处理

#### 5.3.0 本地仓库约束
- `review` 命令执行时的当前目录必须位于待 Review 项目的本地 Git 克隆仓库中（工具应自动定位仓库根目录）
- 工具应尽可能校验本地仓库与 PR 所属仓库一致（例如比对远端 URL/仓库名）；不一致时应中止并给出明确提示
- 工具必须利用本地仓库获取更完整的上下文（例如读取变更文件的完整内容、关联文件、配置文件等）
- 工具默认不得污染用户当前工作区（不修改当前分支、不写入工作区文件）；如需应用 PR diff，应在临时工作区/工作树中完成

#### 5.3.1 Diff 规范化
对用于分析的 diff（来自 Gitea patch/diff 或本地 `git diff`）做最少但必要的规范化，保证后续处理稳定：
- 统一换行符（LF）
- 在每个文件块前补充明确的文件头信息（如 `diff --git a/... b/...`）
- 标记二进制文件/不可读 patch 文件并跳过内容，仅保留元信息

#### 5.3.2 过滤策略（降低噪音）
应支持一组默认过滤规则，并允许配置覆盖：
- 忽略生成/第三方文件（如 `vendor/`、`dist/`、`*.min.*`）
- 可选忽略锁文件（`package-lock.json`/`pnpm-lock.yaml`/`Cargo.lock` 等）或使用“低关注度”策略
- 针对大文件变更做截断并提示（例如每文件最多 N 行 diff）

#### 5.3.3 结构化切分（为 LLM 上下文管理服务）
当 PR diff 超出模型上下文窗口时，必须采用可控策略切分输入：
- 工具仍需实现最基础的“输入预算控制”（否则无法将内容发送给 LLM）：按文件切分 + 必要时对单文件 diff 截断
- 可将“优先级判断/需要额外上下文的请求”交给 Codex（例如两阶段分析：先基于文件列表与摘要判断重点，再按需补充 diff 与本地源码上下文）
- 工具需要在输出中标注“哪些内容被截断/未分析”，避免错误的确定性表达

### 5.4 基于 Codex 的生成能力

#### 5.4.1 输入上下文构成（建议最小集合）
- PR 元信息：标题、描述、目标/源分支、base/head commit、labels（若有）
- 变更统计：文件数、总增删行、按目录分布（若可计算）
- 过滤后的 diff（必要时切分/截断）
- 本地源码上下文（按需、最小化）：
  - 变更文件在 base/head 两侧的关键片段（例如 hunk 周边上下文）
  - 项目约束与规范相关配置（例如 lint/format 配置）
- 可选上下文文件（按需，避免全量）：
  - `README*`、`CONTRIBUTING*`、`docs/` 的关键入口
  - 团队约定的 review checklist（由配置提供）

#### 5.4.2 Review 意见（Markdown 输出）
工具必须生成一份 Markdown 形式的 Review 意见，要求可读、可执行、可定位。建议固定模板，至少包含：
- 严重度：`low|medium|high|critical`
- 分类：`correctness|security|performance|maintainability|testing|documentation|style|api|compatibility`
- 定位：文件路径 +（若可得）行号/函数/模块；引用必要的 diff 片段作为证据
- 分析：为什么是问题、可能后果、触发条件/边界
- 建议：可执行的改法与验证方式（测试建议优先）
- 置信度：`low|medium|high`（区分事实与推断；缺少上下文时输出需要确认的问题）

#### 5.4.3 Review 指南（面向人类阅读）
工具必须生成一份 Markdown 文档，建议结构固定，以利于团队形成阅读习惯：
1) PR 一句话摘要（目的/收益）
2) 改动地图（目录/模块维度，列出关键文件）
3) 关键路径与行为变化（请求链路/状态机/数据结构变化）
4) 风险区与建议关注点（按严重度与影响面）
5) 推荐 Review 路线（先看什么后看什么）
6) 建议的验证方式
   - 单元测试补充点
   - 手工回归步骤（若适用）
   - 监控/指标关注点（若适用）
7) 需要向作者确认的问题清单（不确定点、兼容性假设等）
8) 变更超出分析范围声明（截断/二进制/缺失上下文等）

#### 5.4.4 提示词（Prompts）内置与可配置
- 代码内必须提供默认提示词（Review 意见、Review 指南至少各 1 份）
- 两类提示词必须可分别配置覆盖（见 5.6）
- 提示词设计要求：
  - 明确输出格式要求（固定 Markdown 模板）
  - 强制“引用证据/定位信息”，避免空泛
  - 要求区分事实与推断，并输出 `confidence`
  - 要求在不确定或缺失上下文时提出问题而不是编造结论

### 5.5 输出、导出与可读性

#### 5.5.1 终端输出（仅进度与路径）
- 终端仅输出执行阶段、错误信息、以及导出目录/文件路径
- 终端不直接打印 Review 意见与 Review 指南的正文内容（避免刷屏与复制粘贴误用）

#### 5.5.2 文件导出（必须开启）
- `review_opinions.md`：Review 意见（按严重度与文件分组排版）
- `review_guide.md`：Review 指南
- `context.md`：复现输入快照（必须导出）

#### 5.5.3 可重复性与版本信息
- 输出中应包含：
  - 工具版本、配置摘要（敏感信息脱敏）
  - 使用的模型、温度、时间戳（便于追溯差异）
- 默认避免不可控随机性（如温度默认偏低），并允许配置

### 5.6 配置体系与优先级

#### 5.6.1 配置发现顺序（建议）
1) CLI 参数
2) 环境变量
3) 配置文件（默认按以下路径查找，找到即用）：
   - `./reviewer.toml`
   - `./.reviewer.toml`
   - `~/.config/reviewer/reviewer.toml`
4) 代码内默认值

#### 5.6.2 配置文件格式（建议 TOML）
示例（字段可裁剪，但需覆盖核心需求）：

```toml
[gitea]
insecure_skip_tls_verify = false

[llm]
provider = "openai" # 或 "compatible"
base_url = "https://api.openai.com/v1"
api_key_env = "OPENAI_API_KEY"
model = "gpt-5"     # 示例
temperature = 0.2
timeout_seconds = 90
max_concurrency = 2

[prompts]
review_opinions_path = "./prompts/review_opinions.md"
review_guide_path = "./prompts/review_guide.md"

[filters]
ignore_globs = ["vendor/**", "dist/**", "**/*.min.*"]
max_diff_lines_per_file = 800
max_total_diff_bytes = 800000
```

## 6. 非功能需求

### 6.1 性能与资源
- 对中小 PR（例如 < 50 文件、diff < 300KB）应在可接受时间内完成（例如 1~3 分钟，取决于 LLM）
- 必须有明确的体量保护（文件数、diff 字节数、单文件 diff 行数）
- 支持并发但需可控（避免触发 API 限流或本机资源耗尽）

### 6.2 可靠性
- 网络请求需要超时、重试与退避（对 LLM 与 Gitea 分别配置）
- 失败时输出清晰的错误信息与下一步建议（例如缺 token、URL 解析失败、权限不足）
- LLM 输出若未遵循约定的 Markdown 模板，应在导出文件中标注“格式不符合预期”，并保留原始输出以便人工查看

### 6.3 安全与隐私
- 默认最小化发送给 LLM 的内容：
  - 仅发送 diff + PR 描述 + 必要上下文，不发送 token/敏感配置
- 日志中不得输出：
  - token、API key

### 6.4 可观测性
- 至少提供：
  - `--verbose`：打印请求阶段与耗时
  - `--log-file "<path>"`（可选）：写入日志文件，便于排查
- 输出中应提示：
  - 输入被截断/跳过的文件与原因
  - LLM 调用次数与每次输入规模（字节/行数）

### 6.5 兼容性
- OS：优先支持 Linux/macOS（Windows 可作为后续目标）
- 网络：支持企业内网场景（自定义 Gitea/LLM base_url、代理环境变量）

## 7. 验收标准（可执行）

### 7.1 核心链路
- 在 PR 对应仓库的本地 Git 克隆目录中，给定一个有效的 Gitea PR URL：
  - 能正确解析 owner/repo/index
  - 能拉取 PR 元信息与 diff
  - 不污染用户当前工作区（临时工作区/工作树内完成 diff 应用与对比）
  - 能生成并导出：
    - `review_opinions.md`
    - `review_guide.md`
    - `context.md`
  - 终端至少输出导出目录/文件路径与执行结果（成功/失败）

### 7.2 可配置性
- 在不改代码的情况下：
  - 可通过配置文件覆盖两类提示词
  - 可通过环境变量提供 `GITEA_TOKEN` 与 API key
  - CLI 参数优先级最高（但不包含 token 注入）

### 7.3 体量与降级
- 当 diff 超过上限：
  - 工具必须拒绝或降级（按配置）
  - 输出必须明确声明“哪些内容未被分析”

### 7.4 安全基线
- 任意错误路径下，输出/日志中不得出现 token/api_key 明文

## 8. 风险与对策

- LLM 幻觉/过度自信：要求固定模板 + `confidence` + 证据引用 + 缺失上下文时输出问题清单
- 超大 PR：强制切分、截断与范围声明（工具默认 deep 分析，但必须有体量保护）
- Diff 与行号定位不稳定：优先 hunk header 定位；行号解析作为增强但需清晰标注“近似/基于 diff”
- 企业网络与代理：支持自定义 base_url 与标准代理环境变量

## 9. 后续演进（非 MVP）

在保持 KISS/YAGNI 的前提下，可作为后续版本选择性引入：
- 回写评论到 Gitea（按文件/行号定位，尊重团队流程）
- 结合本地测试/静态分析结果（例如 `cargo test`/`clippy`）作为额外证据输入
- 增强上下文抓取（按需读取相关源文件，而不是仅 diff）
- 多平台支持（GitHub/GitLab）以抽象“PR 提供方”接口实现扩展
