use crate::{
    codex_cli::CodexInvocation,
    config::Config,
    diff::{DiffSnapshot, FileNotice, ScopeNotice},
    gitea::PullRequest,
    logging,
    prompts::Prompts,
    Result,
};

#[derive(Debug, Clone, Default)]
pub struct RunDiagnostics {
    pub warnings: Vec<String>,
    pub diff_source: String,
    pub patch_replay_ok: bool,
}

pub fn build_codex_snapshot(
    pr_url: &str,
    api_base_url: &str,
    pr: &PullRequest,
    diff: &DiffSnapshot,
    diagnostics: &RunDiagnostics,
) -> String {
    let mut out = String::with_capacity(32 * 1024 + diff.diff.len());

    out.push_str("<PR_META>\n");
    out.push_str(&format!("pr_url: {pr_url}\n"));
    out.push_str(&format!("api_base_url: {api_base_url}\n"));
    out.push_str(&format!("title: {}\n", pr.title.trim()));
    out.push_str(&format!("number: {}\n", pr.number));
    out.push_str(&format!("draft: {}\n", pr.draft));
    out.push_str(&format!("merged: {}\n", pr.merged));
    out.push_str(&format!("base_sha: {}\n", pr.base.sha));
    out.push_str(&format!("head_sha: {}\n", pr.head.sha));
    if !pr.body.trim().is_empty() {
        out.push_str("\nbody:\n");
        out.push_str(pr.body.trim_end());
        out.push('\n');
    }
    out.push_str("</PR_META>\n\n");

    out.push_str("<CHANGE_SUMMARY>\n");
    out.push_str(&format!("files_total: {}\n", diff.change_summary.files_total));
    out.push_str(&format!(
        "files_included: {}\n",
        diff.change_summary.files_included
    ));
    out.push_str(&format!("additions: {}\n", diff.change_summary.additions));
    out.push_str(&format!("deletions: {}\n", diff.change_summary.deletions));
    out.push_str("top_level_dirs:\n");
    for (dir, count) in &diff.change_summary.dirs_top_level {
        out.push_str(&format!("- {dir}: {count}\n"));
    }
    out.push_str("</CHANGE_SUMMARY>\n\n");

    out.push_str("<CHANGED_FILES>\n");
    for f in &diff.changed_files {
        out.push_str(&format!(
            "- {} | {} | +{}/-{}",
            f.path, f.status, f.additions, f.deletions
        ));
        if let Some(prev) = &f.previous_filename {
            out.push_str(&format!(" | previous: {prev}"));
        }
        out.push('\n');
    }
    out.push_str("</CHANGED_FILES>\n\n");

    out.push_str("<DIFF>\n");
    if diff.diff.trim().is_empty() {
        out.push_str("[NO_DIFF_AVAILABLE]\n");
    } else {
        out.push_str(diff.diff.trim_end());
        out.push('\n');
    }
    out.push_str("</DIFF>\n\n");

    out.push_str("<SCOPE_NOTICE>\n");
    out.push_str(&format!("diff_source: {}\n", diagnostics.diff_source));
    out.push_str(&format!("patch_replay_ok: {}\n", diagnostics.patch_replay_ok));
    if !diagnostics.warnings.is_empty() {
        out.push_str("warnings:\n");
        for w in &diagnostics.warnings {
            out.push_str(&format!("- {w}\n"));
        }
    }
    out.push_str(&scope_notice_text(&diff.scope));
    out.push_str("</SCOPE_NOTICE>\n");

    out
}

pub fn render_context_md(
    tool_version: &str,
    config: &Config,
    prompts: &Prompts,
    pr_url: &str,
    api_base_url: &str,
    pr: &PullRequest,
    diff: &DiffSnapshot,
    diagnostics: &RunDiagnostics,
    codex_opinions: Option<&CodexInvocation>,
    codex_guide: Option<&CodexInvocation>,
) -> Result<String> {
    let mut out = String::with_capacity(64 * 1024 + diff.diff.len());

    out.push_str("# context.md\n\n");
    out.push_str(&format!("- prlens_version: {tool_version}\n"));
    out.push_str(&format!("- pr_url: {pr_url}\n"));
    out.push_str(&format!("- api_base_url: {api_base_url}\n"));
    out.push('\n');

    out.push_str("## 配置摘要（脱敏）\n\n");
    out.push_str("```toml\n");
    out.push_str(&toml::to_string(config)?);
    out.push_str("```\n\n");

    out.push_str("## Prompts\n\n");
    out.push_str("### review_opinions\n\n");
    out.push_str("```text\n");
    out.push_str(prompts.review_opinions.trim_end());
    out.push_str("\n```\n\n");
    out.push_str("### review_guide\n\n");
    out.push_str("```text\n");
    out.push_str(prompts.review_guide.trim_end());
    out.push_str("\n```\n\n");

    out.push_str("## Codex 输入快照（共享）\n\n");
    out.push_str("```text\n");
    out.push_str(build_codex_snapshot(
        pr_url,
        api_base_url,
        pr,
        diff,
        diagnostics,
    )
    .trim_end());
    out.push_str("\n```\n\n");

    out.push_str("## PR 元信息\n\n");
    out.push_str(&format!("- title: {}\n", pr.title.trim()));
    out.push_str(&format!("- number: {}\n", pr.number));
    out.push_str(&format!("- draft: {}\n", pr.draft));
    out.push_str(&format!("- merged: {}\n", pr.merged));
    out.push_str(&format!("- base_sha: {}\n", pr.base.sha));
    out.push_str(&format!("- head_sha: {}\n", pr.head.sha));
    out.push('\n');
    if !pr.body.trim().is_empty() {
        out.push_str("### body\n\n");
        out.push_str(pr.body.trim_end());
        out.push_str("\n\n");
    }

    out.push_str("## 文件清单与统计\n\n");
    out.push_str(&format!("- files_total: {}\n", diff.change_summary.files_total));
    out.push_str(&format!(
        "- files_included: {}\n",
        diff.change_summary.files_included
    ));
    out.push_str(&format!(
        "- diff_stats: +{} / -{}\n",
        diff.change_summary.additions, diff.change_summary.deletions
    ));
    out.push_str("- top_level_dirs:\n");
    for (dir, count) in &diff.change_summary.dirs_top_level {
        out.push_str(&format!("  - {dir}: {count}\n"));
    }
    out.push('\n');
    out.push_str("### changed_files\n\n");
    for f in &diff.changed_files {
        out.push_str(&format!(
            "- {} | {} | +{}/-{}",
            f.path, f.status, f.additions, f.deletions
        ));
        if let Some(prev) = &f.previous_filename {
            out.push_str(&format!(" | previous: {prev}"));
        }
        out.push('\n');
    }
    out.push('\n');

    out.push_str("## Diff 快照（已过滤/截断）\n\n");
    out.push_str("```diff\n");
    out.push_str(diff.diff.trim_end());
    out.push_str("\n```\n\n");

    out.push_str("## 范围声明（ignored/truncated/omitted）\n\n");
    out.push_str(&scope_notice_markdown(&diff.scope));
    out.push('\n');

    out.push_str("## 运行信息\n\n");
    out.push_str(&format!("- diff_source: {}\n", diagnostics.diff_source));
    out.push_str(&format!("- patch_replay_ok: {}\n", diagnostics.patch_replay_ok));
    if !diagnostics.warnings.is_empty() {
        out.push_str("- warnings:\n");
        for w in &diagnostics.warnings {
            out.push_str(&format!("  - {w}\n"));
        }
    }
    out.push('\n');

    out.push_str("## Codex 调用元信息\n\n");
    if let Some(inv) = codex_opinions {
        out.push_str("### review_opinions\n\n");
        out.push_str(&codex_invocation_markdown(inv));
        out.push('\n');
    } else {
        out.push_str("### review_opinions\n\n- (未执行)\n\n");
    }
    if let Some(inv) = codex_guide {
        out.push_str("### review_guide\n\n");
        out.push_str(&codex_invocation_markdown(inv));
        out.push('\n');
    } else {
        out.push_str("### review_guide\n\n- (未执行)\n\n");
    }

    Ok(out)
}

pub fn render_review_md(
    tool_version: &str,
    kind: ReviewKind,
    codex_output: &str,
    scope: &ScopeNotice,
    diagnostics: &RunDiagnostics,
) -> String {
    let required = match kind {
        ReviewKind::Opinions => &[
            "## Review 意见",
            "## 待确认问题",
            "## 范围声明",
            "严重度",
            "置信度",
        ][..],
        ReviewKind::Guide => &[
            "## 摘要",
            "## 改动地图",
            "## 关键路径",
            "## 风险区",
            "## 推荐路线",
            "## 验证方式",
            "## 待确认问题",
            "## 范围声明",
        ][..],
    };

    let missing: Vec<&str> = required
        .iter()
        .copied()
        .filter(|k| !codex_output.contains(k))
        .collect();

    let mut out = String::with_capacity(codex_output.len() + 4096);
    out.push_str(&format!("<!-- Generated by prlens v{tool_version} -->\n"));
    out.push_str("## 范围声明（工具生成）\n\n");
    out.push_str(&scope_notice_markdown(scope));
    out.push('\n');

    out.push_str("## 运行信息（工具生成）\n\n");
    out.push_str(&format!("- diff_source: {}\n", diagnostics.diff_source));
    out.push_str(&format!("- patch_replay_ok: {}\n", diagnostics.patch_replay_ok));
    if !diagnostics.warnings.is_empty() {
        out.push_str("- warnings:\n");
        for w in &diagnostics.warnings {
            out.push_str(&format!("  - {w}\n"));
        }
    }
    out.push('\n');

    if !missing.is_empty() {
        out.push_str("> ⚠️ 格式不符合预期：缺少关键段落/字段：");
        for (i, k) in missing.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(k);
        }
        out.push_str("\n\n");
    }

    out.push_str("---\n\n");
    out.push_str(codex_output.trim_start());
    if !codex_output.ends_with('\n') {
        out.push('\n');
    }
    out
}

#[derive(Debug, Clone, Copy)]
pub enum ReviewKind {
    Opinions,
    Guide,
}

fn scope_notice_markdown(scope: &ScopeNotice) -> String {
    let mut out = String::with_capacity(1024);
    write_notice_list(&mut out, "ignored", &scope.ignored);
    write_notice_list(&mut out, "truncated", &scope.truncated);
    write_notice_list(&mut out, "omitted", &scope.omitted);
    out
}

fn write_notice_list(out: &mut String, title: &str, items: &[FileNotice]) {
    out.push_str(&format!("- {title}:\n"));
    if items.is_empty() {
        out.push_str("  - (none)\n");
        return;
    }
    for n in items {
        out.push_str(&format!("  - {} ({})\n", n.path, n.reason));
    }
}

fn scope_notice_text(scope: &ScopeNotice) -> String {
    let mut out = String::with_capacity(1024);
    out.push_str("ignored:\n");
    for n in &scope.ignored {
        out.push_str(&format!("- {} ({})\n", n.path, n.reason));
    }
    out.push_str("truncated:\n");
    for n in &scope.truncated {
        out.push_str(&format!("- {} ({})\n", n.path, n.reason));
    }
    out.push_str("omitted:\n");
    for n in &scope.omitted {
        out.push_str(&format!("- {} ({})\n", n.path, n.reason));
    }
    out
}

fn codex_invocation_markdown(inv: &CodexInvocation) -> String {
    let mut out = String::with_capacity(2048);
    out.push_str(&format!("- argv: `{}`\n", inv.argv.join(" ")));
    out.push_str(&format!(
        "- workdir: `{}`\n",
        logging::anonymous_workdir_hint(inv.workdir.as_path()).display()
    ));
    out.push_str(&format!(
        "- input: {} bytes, {} lines\n",
        inv.input_bytes, inv.input_lines
    ));
    out.push_str(&format!("- duration_ms: {}\n", inv.duration_ms));
    out.push_str(&format!(
        "- exit_code: {}\n",
        inv.exit_code.map(|c| c.to_string()).unwrap_or_else(|| "unknown".to_string())
    ));
    if !inv.stderr.trim().is_empty() {
        out.push_str("\n### stderr（截断）\n\n```text\n");
        out.push_str(inv.stderr.trim_end());
        out.push_str("\n```\n");
    }
    out
}
