use std::{fs, path::Path};

use crate::{config::PromptsConfig, Error, Result};

#[derive(Debug, Clone)]
pub struct Prompts {
    pub review_opinions: String,
    pub review_guide: String,
}

/// 加载 prompts：优先使用配置中的文件路径，否则回退到内置默认 prompt。
pub fn load_prompts(cfg: &PromptsConfig) -> Result<Prompts> {
    let review_opinions = if cfg.review_opinions_path.trim().is_empty() {
        DEFAULT_REVIEW_OPINIONS_PROMPT.to_string()
    } else {
        read_prompt_file(Path::new(&cfg.review_opinions_path))?
    };

    let review_guide = if cfg.review_guide_path.trim().is_empty() {
        DEFAULT_REVIEW_GUIDE_PROMPT.to_string()
    } else {
        read_prompt_file(Path::new(&cfg.review_guide_path))?
    };

    Ok(Prompts {
        review_opinions,
        review_guide,
    })
}

fn read_prompt_file(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|e| Error::Config(format!("读取 prompt 失败 {}: {e}", path.display())))
}

const DEFAULT_REVIEW_OPINIONS_PROMPT: &str = r#"
你是一名资深软件工程师，请基于提供的 PR 元信息与 diff，输出“Review 意见（review_opinions.md）”。

硬性要求：
- 输出必须是 Markdown（不要输出 JSON / YAML / 代码块包裹的整篇文档）。
- 不要修改任何文件；不要假设自己能联网；只能使用输入内容与本地仓库（如果有）。
- 如果上下文缺失，必须明确写入“待确认问题”，不要编造结论。
- 每条意见必须包含：严重度、分类、定位、证据、分析、建议、置信度。
- 严重度：low|medium|high|critical
- 分类：correctness|security|performance|maintainability|testing|documentation|style|api|compatibility
- 置信度：low|medium|high

输出模板（严格遵循标题名）：

## Review 意见

### 1) <标题>
- 严重度：
- 分类：
- 定位：<文件路径>:<行号/函数/模块（如无法确定写 unknown）>
- 证据：<引用必要 diff 片段或关键行>
- 分析：<原因、后果、触发条件/边界>
- 建议：<可执行修改 + 验证方式>
- 置信度：

（重复若干条，按优先级排序）

## 待确认问题
- <问题 1>

## 范围声明
- 请复述输入中的范围声明，并说明可能缺失的上下文会如何影响结论。
"#;

const DEFAULT_REVIEW_GUIDE_PROMPT: &str = r#"
你是一名资深软件工程师，请基于提供的 PR 元信息与 diff，输出“Review 指南（review_guide.md）”，帮助人类快速理解改动与 review 重点。

硬性要求：
- 输出必须是 Markdown（不要输出 JSON / YAML / 代码块包裹的整篇文档）。
- 不要修改任何文件；不要假设自己能联网；只能使用输入内容与本地仓库（如果有）。
- 如果上下文缺失，必须明确写入“待确认问题”，不要编造结论。

输出结构（严格遵循标题名）：

## 摘要

## 改动地图
- 主要目录/模块 -> 变更点简述（结合文件清单与 diff）

## 关键路径
- 人类 review 时优先看的链路（按优先级）

## 风险区
- 可能的正确性/安全/性能/兼容风险点（结合证据）

## 推荐路线
- 建议的 review 顺序与每一步关注点

## 验证方式
- 建议的测试/手工验证清单

## 待确认问题
- <问题 1>

## 范围声明
- 请复述输入中的范围声明，并说明可能缺失的上下文会如何影响指南的可靠性。
"#;

