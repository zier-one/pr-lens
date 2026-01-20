use std::path::{Path, PathBuf};

use clap::Parser;
use tracing::{info, warn};

use crate::{
    codex_cli,
    config,
    diff::{self, DiffBudgets},
    gitea::{DiffType, GiteaClient},
    git,
    output, pr_url,
    prompts,
    render::{self, ReviewKind, RunDiagnostics},
    Error, Result,
};

#[derive(Debug, Parser)]
#[command(name = "prlens", version, about = "半自动化 PR Review CLI（Gitea + 本地 Codex CLI）")]
pub struct Cli {
    /// Gitea PR 页面 URL，例如：https://gitea.example.com/owner/repo/pulls/123
    pub pr_url: String,

    /// 配置文件路径（可选；未提供则按约定路径发现）
    #[arg(long, value_name = "path")]
    pub config: Option<PathBuf>,

    /// 导出目录（默认 ./prlens-out）
    #[arg(long, value_name = "dir", default_value = "./prlens-out")]
    pub output_dir: PathBuf,

    /// 文件数上限（用于体量保护；未提供则使用默认值）
    #[arg(long, value_name = "n")]
    pub max_files: Option<usize>,

    /// diff 总字节上限（用于体量保护；未提供则使用配置/默认值）
    #[arg(long, value_name = "n")]
    pub max_diff_bytes: Option<usize>,

    /// 更详细的阶段与耗时输出
    #[arg(long)]
    pub verbose: bool,

    /// 可选写入日志文件（避免把细节刷到终端）
    #[arg(long, value_name = "path")]
    pub log_file: Option<PathBuf>,
}

impl Cli {
    pub fn parse() -> Self {
        <Self as Parser>::parse()
    }
}

pub fn run(cli: Cli) -> Result<()> {
    let cfg = config::load(cli.config.as_deref())?;
    let pr = pr_url::parse(&cli.pr_url)?;

    if !Path::new(&cli.output_dir).is_dir() && cli.output_dir.exists() {
        return Err(Error::InvalidOutputDir(cli.output_dir));
    }

    let cwd = std::env::current_dir()?;
    let repo_root = git::repo_root(&cwd)?;
    git::validate_repo_matches_pr(&repo_root, &pr.host, &pr.owner, &pr.repo)?;

    let output_pack = output::create_pack_dir(&cli.output_dir, &pr.owner, &pr.repo, pr.index)?;
    info!("输出目录：{}", output_pack.dir.display());

    let api_base_url = if cfg.gitea.api_base_url.trim().is_empty() {
        pr.api_base_url.clone()
    } else {
        cfg.gitea.api_base_url.clone()
    };
    let gitea = GiteaClient::new(&cfg.gitea, &api_base_url)?;
    info!("拉取 PR 元信息...");
    let pr_meta = gitea.get_pull_request(&pr.owner, &pr.repo, pr.index)?;
    info!("拉取 PR 文件列表...");
    let changed_files = gitea.get_pull_files(&pr.owner, &pr.repo, pr.index)?;

    let max_total_diff_bytes = cli
        .max_diff_bytes
        .unwrap_or(cfg.filters.max_total_diff_bytes);
    let budgets = DiffBudgets {
        max_files: cli.max_files.unwrap_or(500),
        max_diff_lines_per_file: cfg.filters.max_diff_lines_per_file,
        max_total_diff_bytes,
    };

    let mut diagnostics = RunDiagnostics {
        diff_source: "unknown".to_string(),
        ..RunDiagnostics::default()
    };

    // best-effort: 下载 patch/diff
    info!("拉取 PR patch/diff...");
    let downloaded = gitea.download_pull_patch_or_diff(&pr.owner, &pr.repo, pr.index, 20 * 1024 * 1024)?;

    // best-effort: worktree（优先 head_sha，其次 base_sha + git apply）
    let mut worktree: Option<git::TempWorktree> = None;
    let raw_diff = {
        if let Some(d) = &downloaded {
            if d.truncated {
                diagnostics.warnings.push(format!(
                    "Gitea {} 下载被截断（{} bytes），将无法完整重放改动",
                    d.diff_type.as_str(),
                    d.bytes
                ));
            }
        } else {
            diagnostics.warnings.push("Gitea patch/diff 拉取失败，diff 快照可能为空".to_string());
        }

        // 1) 若 head_sha 在本地存在：直接 checkout head_sha（不依赖 patch 重放），并用 three-dot diff 生成快照。
        if git::commit_exists(&repo_root, &pr_meta.head.sha)? {
            let worktree_dir = output_pack.dir.join(".tmp-worktree");
            match git::TempWorktree::add_detached(&repo_root, worktree_dir, &pr_meta.head.sha) {
                Ok(wt) => {
                    diagnostics.patch_replay_ok = true;
                    worktree = Some(wt);
                }
                Err(e) => {
                    diagnostics.warnings.push(single_line(&format!(
                        "创建 head_sha worktree 失败，降级为使用当前工作区：{e}"
                    )));
                }
            }

            match git::diff_three_dot(&repo_root, &pr_meta.base.sha, &pr_meta.head.sha) {
                Ok(s) => {
                    diagnostics.diff_source = "git_three_dot".to_string();
                    s
                }
                Err(e) => {
                    diagnostics.warnings.push(single_line(&format!(
                        "git diff three-dot 失败，回退到 Gitea patch/diff：{e}"
                    )));
                    read_downloaded_text(downloaded.as_ref())
                }
            }
        } else {
            // 2) head_sha 不在本地：创建 base_sha worktree（避免受当前分支影响），并在可用时尝试 git apply patch。
            let worktree_dir = output_pack.dir.join(".tmp-worktree");
            match git::TempWorktree::add_detached(&repo_root, worktree_dir, &pr_meta.base.sha) {
                Ok(wt) => {
                    // 仅 patch 且未截断才尝试 apply；diff 仅用于文本快照。
                    if let Some(d) = &downloaded {
                        if d.diff_type == DiffType::Patch && !d.truncated {
                            match wt.apply_patch(d.file.path()) {
                                Ok(()) => {
                                    diagnostics.patch_replay_ok = true;
                                }
                                Err(e) => {
                                    diagnostics.warnings.push(single_line(&format!(
                                        "git apply 失败，降级为使用 Gitea diff/patch 文本：{e}"
                                    )));
                                    // 保留 worktree 以供 Codex 读取仓库结构，但标记 replay 失败
                                }
                            }
                        }
                    }

                    // 优先用 worktree 的 `git diff`（仅当 patch apply 成功且产生变更）。
                    if diagnostics.patch_replay_ok {
                        match wt.diff() {
                            Ok(s) if !s.trim().is_empty() => {
                                diagnostics.diff_source = "git_diff".to_string();
                                worktree = Some(wt);
                                s
                            }
                            Ok(_) => {
                                diagnostics.warnings.push("git diff 为空，尝试回退到 Gitea patch/diff".to_string());
                                worktree = Some(wt);
                                read_downloaded_text(downloaded.as_ref())
                            }
                            Err(e) => {
                                diagnostics.warnings.push(single_line(&format!(
                                    "git diff 失败，回退到 Gitea patch/diff：{e}"
                                )));
                                worktree = Some(wt);
                                read_downloaded_text(downloaded.as_ref())
                            }
                        }
                    } else {
                        worktree = Some(wt);
                        read_downloaded_text(downloaded.as_ref())
                    }
                }
                Err(e) => {
                    return Err(Error::Git(format!(
                        "{e}\n提示：base_sha 可能尚未在本地存在，请先执行 `git fetch` 更新仓库后重试。"
                    )));
                }
            }
        }
    };

    if diagnostics.diff_source == "unknown" {
        diagnostics.diff_source = if raw_diff.trim().is_empty() {
            "none".to_string()
        } else {
            "gitea_patch_or_diff".to_string()
        };
    }

    let diff_snapshot = diff::build_snapshot(
        &changed_files,
        &raw_diff,
        &cfg.filters.ignore_globs,
        budgets,
    )?;

    let prompts = prompts::load_prompts(&cfg.prompts)?;
    let snapshot = render::build_codex_snapshot(
        &cli.pr_url,
        &api_base_url,
        &pr_meta,
        &diff_snapshot,
        &diagnostics,
    );

    let workdir_for_codex = worktree
        .as_ref()
        .map(|w| w.path().to_path_buf())
        .unwrap_or_else(|| repo_root.clone());

    info!("调用本地 codex 生成 review_opinions...");
    let opinions_input = format!("{}\n\n{}", prompts.review_opinions.trim_end(), snapshot);
    let opinions_inv = match codex_cli::run_codex(
        &cfg.codex.bin,
        &cfg.codex.extra_args,
        &workdir_for_codex,
        &opinions_input,
        cfg.codex.timeout_seconds,
        "review_opinions",
        Some("## Review 意见"),
    ) {
        Ok(inv) => {
            if inv.exit_code != Some(0) {
                diagnostics.warnings.push(format!(
                    "codex(review_opinions) 退出码非 0：{:?}",
                    inv.exit_code
                ));
            }
            Some(inv)
        }
        Err(e) => {
            diagnostics
                .warnings
                .push(format!("codex(review_opinions) 调用失败：{e}"));
            None
        }
    };

    info!("调用本地 codex 生成 review_guide...");
    let guide_input = format!("{}\n\n{}", prompts.review_guide.trim_end(), snapshot);
    let guide_inv = match codex_cli::run_codex(
        &cfg.codex.bin,
        &cfg.codex.extra_args,
        &workdir_for_codex,
        &guide_input,
        cfg.codex.timeout_seconds,
        "review_guide",
        Some("## 摘要"),
    ) {
        Ok(inv) => {
            if inv.exit_code != Some(0) {
                diagnostics.warnings.push(format!(
                    "codex(review_guide) 退出码非 0：{:?}",
                    inv.exit_code
                ));
            }
            Some(inv)
        }
        Err(e) => {
            diagnostics
                .warnings
                .push(format!("codex(review_guide) 调用失败：{e}"));
            None
        }
    };

    if let Some(wt) = worktree.take() {
        if let Err(e) = wt.remove() {
            diagnostics.warnings.push(format!("清理 worktree 失败：{e}"));
        }
    }

    // context.md
    let tool_version = env!("CARGO_PKG_VERSION");
    let context_md = render::render_context_md(
        tool_version,
        &cfg,
        &prompts,
        &cli.pr_url,
        &api_base_url,
        &pr_meta,
        &diff_snapshot,
        &diagnostics,
        opinions_inv.as_ref(),
        guide_inv.as_ref(),
    )?;
    output::write_atomic(&output_pack.context, &context_md)?;

    // review outputs
    let opinions_body = opinions_inv
        .as_ref()
        .map(|i| i.stdout.as_str())
        .unwrap_or_else(|| {
            warn!("review_opinions 未生成成功，将导出失败占位内容");
            "（codex 调用失败，详见 context.md 的 warnings 与 stderr）\n"
        });
    let opinions_md = render::render_review_md(
        tool_version,
        ReviewKind::Opinions,
        opinions_body,
        &diff_snapshot.scope,
        &diagnostics,
    );
    output::write_atomic(&output_pack.review_opinions, &opinions_md)?;

    let guide_body = guide_inv
        .as_ref()
        .map(|i| i.stdout.as_str())
        .unwrap_or_else(|| {
            warn!("review_guide 未生成成功，将导出失败占位内容");
            "（codex 调用失败，详见 context.md 的 warnings 与 stderr）\n"
        });
    let guide_md = render::render_review_md(
        tool_version,
        ReviewKind::Guide,
        guide_body,
        &diff_snapshot.scope,
        &diagnostics,
    );
    output::write_atomic(&output_pack.review_guide, &guide_md)?;

    println!("导出完成：");
    println!("- {}", output_pack.review_opinions.display());
    println!("- {}", output_pack.review_guide.display());
    println!("- {}", output_pack.context.display());

    Ok(())
}

fn read_downloaded_text(downloaded: Option<&crate::gitea::DownloadedDiff>) -> String {
    let Some(d) = downloaded else {
        return String::new();
    };

    let (text, truncated) = match d.read_to_string_limited(5 * 1024 * 1024) {
        Ok(v) => v,
        Err(_) => return String::new(),
    };
    if truncated || d.truncated {
        // 仍然返回内容，截断信息由 scope notice / warnings 传递
        text
    } else {
        text
    }
}

fn single_line(s: &str) -> String {
    // 适配 git/codex 的多行错误输出，避免把 warnings 列表打碎。
    s.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" | ")
}
