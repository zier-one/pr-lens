use std::collections::HashMap;

use globset::{Glob, GlobSet, GlobSetBuilder};

use crate::{gitea::ChangedFile, Result};

#[derive(Debug, Clone)]
pub struct DiffBudgets {
    pub max_files: usize,
    pub max_diff_lines_per_file: usize,
    pub max_total_diff_bytes: usize,
}

#[derive(Debug, Clone)]
pub struct DiffSnapshot {
    pub change_summary: ChangeSummary,
    pub changed_files: Vec<ChangedFileEntry>,
    pub diff: String,
    pub scope: ScopeNotice,
}

#[derive(Debug, Clone)]
pub struct ChangeSummary {
    pub files_total: usize,
    pub files_included: usize,
    pub additions: i64,
    pub deletions: i64,
    pub dirs_top_level: Vec<(String, usize)>,
}

#[derive(Debug, Clone)]
pub struct ChangedFileEntry {
    pub path: String,
    pub status: String,
    pub additions: i64,
    pub deletions: i64,
    pub previous_filename: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ScopeNotice {
    pub ignored: Vec<FileNotice>,
    pub truncated: Vec<FileNotice>,
    pub omitted: Vec<FileNotice>,
}

#[derive(Debug, Clone)]
pub struct FileNotice {
    pub path: String,
    pub reason: String,
}

pub fn build_snapshot(
    changed_files: &[ChangedFile],
    raw_diff: &str,
    ignore_globs: &[String],
    budgets: DiffBudgets,
) -> Result<DiffSnapshot> {
    let globset = compile_globs(ignore_globs)?;
    let diff_blocks = split_diff_blocks(raw_diff);
    let block_map = index_blocks(&diff_blocks);

    let mut entries: Vec<ChangedFileEntry> = changed_files
        .iter()
        .map(|f| ChangedFileEntry {
            path: f.filename.clone(),
            status: f.status.clone(),
            additions: f.additions,
            deletions: f.deletions,
            previous_filename: f.previous_filename.clone(),
        })
        .collect();
    entries.sort_by(|a, b| a.path.cmp(&b.path));

    let mut change_summary = build_change_summary(&entries);

    let mut scope = ScopeNotice::default();

    if entries.len() > budgets.max_files {
        for e in entries.iter().skip(budgets.max_files) {
            scope.omitted.push(FileNotice {
                path: e.path.clone(),
                reason: "too_many_files".to_string(),
            });
        }
        entries.truncate(budgets.max_files);
    }
    change_summary.files_included = entries.len();

    let mut out = String::with_capacity(budgets.max_total_diff_bytes.min(raw_diff.len()));
    let mut used = 0usize;
    let mut stopped_by_total_budget = false;

    for (idx, e) in entries.iter().enumerate() {
        if globset.is_match(&e.path) {
            scope.ignored.push(FileNotice {
                path: e.path.clone(),
                reason: "ignored_by_glob".to_string(),
            });
            continue;
        }

        let Some(block) = block_map.get(e.path.as_str()) else {
            scope.omitted.push(FileNotice {
                path: e.path.clone(),
                reason: "no_diff_available".to_string(),
            });
            continue;
        };

        let (slice, truncated_lines) = truncate_block_lines(block, budgets.max_diff_lines_per_file);
        let sentinel = if truncated_lines {
            "... [TRUNCATED: diff lines exceeded max_diff_lines_per_file]\n"
        } else {
            ""
        };
        let want = slice.len() + sentinel.len();

        if used + want > budgets.max_total_diff_bytes {
            stopped_by_total_budget = true;
            // 当前文件及后续未处理文件统一标记 omitted
            scope.omitted.push(FileNotice {
                path: e.path.clone(),
                reason: "max_total_diff_bytes".to_string(),
            });
            for rest in entries.iter().skip(idx + 1) {
                if globset.is_match(&rest.path) {
                    scope.ignored.push(FileNotice {
                        path: rest.path.clone(),
                        reason: "ignored_by_glob".to_string(),
                    });
                } else {
                    scope.omitted.push(FileNotice {
                        path: rest.path.clone(),
                        reason: "max_total_diff_bytes".to_string(),
                    });
                }
            }
            break;
        }

        out.push_str(slice);
        out.push_str(sentinel);
        used += want;

        if truncated_lines {
            scope.truncated.push(FileNotice {
                path: e.path.clone(),
                reason: "max_diff_lines_per_file".to_string(),
            });
        }
    }

    if stopped_by_total_budget && out.len() > budgets.max_total_diff_bytes {
        out.truncate(budgets.max_total_diff_bytes);
    }

    Ok(DiffSnapshot {
        change_summary,
        changed_files: entries,
        diff: out,
        scope,
    })
}

fn compile_globs(globs: &[String]) -> Result<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    for g in globs {
        builder.add(Glob::new(g)?);
    }
    Ok(builder.build()?)
}

struct DiffBlock<'a> {
    path: String,
    text: &'a str,
}

fn index_blocks<'a>(blocks: &'a [DiffBlock<'a>]) -> HashMap<&'a str, &'a str> {
    let mut map = HashMap::with_capacity(blocks.len());
    for b in blocks {
        map.insert(b.path.as_str(), b.text);
    }
    map
}

fn split_diff_blocks(raw_diff: &str) -> Vec<DiffBlock<'_>> {
    let bytes = raw_diff.as_bytes();
    let mut blocks = Vec::new();

    let mut block_start: Option<usize> = None;
    let mut block_path: Option<String> = None;

    let mut line_start = 0usize;
    let mut i = 0usize;
    while i <= bytes.len() {
        if i == bytes.len() {
            let line = &raw_diff[line_start..i];
            if line.starts_with("diff --git ") {
                if let (Some(start), Some(path)) = (block_start.take(), block_path.take()) {
                    blocks.push(DiffBlock {
                        path,
                        text: &raw_diff[start..line_start],
                    });
                }
                block_start = Some(line_start);
                block_path = parse_diff_git_path(line);
            }
            break;
        }

        if bytes[i] != b'\n' {
            i += 1;
            continue;
        }

        let line_end = i + 1;
        let line = &raw_diff[line_start..line_end];

        if line.starts_with("diff --git ") {
            if let (Some(start), Some(path)) = (block_start.take(), block_path.take()) {
                blocks.push(DiffBlock {
                    path,
                    text: &raw_diff[start..line_start],
                });
            }

            block_start = Some(line_start);
            block_path = parse_diff_git_path(line);
        }

        line_start = line_end;
        i = line_end;
    }

    if let (Some(start), Some(path)) = (block_start, block_path) {
        blocks.push(DiffBlock {
            path,
            text: &raw_diff[start..],
        });
    }

    blocks
}

fn parse_diff_git_path(line: &str) -> Option<String> {
    let mut it = line.split_whitespace();
    let _diff = it.next()?;
    let _git = it.next()?;
    let a = it.next()?;
    let b = it.next()?;

    let a = a.strip_prefix("a/").unwrap_or(a);
    let b = b.strip_prefix("b/").unwrap_or(b);
    let pick = if b != "dev/null" { b } else { a };
    Some(pick.trim_end_matches('\n').to_string())
}

fn truncate_block_lines<'a>(block: &'a str, max_lines: usize) -> (&'a str, bool) {
    if max_lines == 0 {
        return ("", !block.is_empty());
    }
    let mut lines = 0usize;
    for (idx, b) in block.as_bytes().iter().enumerate() {
        if *b != b'\n' {
            continue;
        }
        lines += 1;
        if lines == max_lines {
            let cut = idx + 1;
            if cut < block.len() {
                return (&block[..cut], true);
            }
            return (block, false);
        }
    }
    (block, false)
}

fn build_change_summary(entries: &[ChangedFileEntry]) -> ChangeSummary {
    let mut additions = 0i64;
    let mut deletions = 0i64;
    for e in entries {
        additions = additions.saturating_add(e.additions);
        deletions = deletions.saturating_add(e.deletions);
    }

    let mut dir_counts: HashMap<String, usize> = HashMap::new();
    for e in entries {
        let top = top_level_dir(&e.path);
        *dir_counts.entry(top).or_insert(0) += 1;
    }
    let mut dirs_top_level: Vec<(String, usize)> = dir_counts.into_iter().collect();
    dirs_top_level.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    if dirs_top_level.len() > 20 {
        dirs_top_level.truncate(20);
    }

    ChangeSummary {
        files_total: entries.len(),
        files_included: entries.len(),
        additions,
        deletions,
        dirs_top_level,
    }
}

fn top_level_dir(path: &str) -> String {
    match path.split_once('/') {
        Some((dir, _)) if !dir.is_empty() => dir.to_string(),
        _ => ".".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use indoc::indoc;

    fn cf(path: &str, status: &str, add: i64, del: i64) -> ChangedFile {
        ChangedFile {
            filename: path.to_string(),
            status: status.to_string(),
            additions: add,
            deletions: del,
            previous_filename: None,
        }
    }

    #[test]
    fn split_blocks_and_filter_and_budget() {
        let diff = indoc! {r#"
            diff --git a/src/a.rs b/src/a.rs
            index 111..222 100644
            --- a/src/a.rs
            +++ b/src/a.rs
            @@
            -old
            +new
            diff --git a/vendor/x.js b/vendor/x.js
            index 111..222 100644
            --- a/vendor/x.js
            +++ b/vendor/x.js
            @@
            -a
            +b
            diff --git a/src/b.rs b/src/b.rs
            index 111..222 100644
            --- a/src/b.rs
            +++ b/src/b.rs
            @@
            -x
            +y
        "#};

        let files = vec![
            cf("src/a.rs", "modified", 1, 1),
            cf("vendor/x.js", "modified", 1, 1),
            cf("src/b.rs", "modified", 1, 1),
        ];

        let budgets = DiffBudgets {
            max_files: 2,
            max_diff_lines_per_file: 4,
            max_total_diff_bytes: 2000,
        };
        let snap = build_snapshot(&files, diff, &["vendor/**".to_string()], budgets).expect("snap");

        // max_files=2 => 1 个 omitted
        assert!(snap
            .scope
            .omitted
            .iter()
            .any(|n| n.path == "vendor/x.js" && n.reason == "too_many_files"));

        // entries 按 path 排序后取前 2 个：src/a.rs, src/b.rs
        assert_eq!(snap.changed_files.len(), 2);
        assert_eq!(snap.changed_files[0].path, "src/a.rs");
        assert_eq!(snap.changed_files[1].path, "src/b.rs");

        // per-file lines 被截断并追加 sentinel
        assert!(snap.diff.contains("[TRUNCATED: diff lines exceeded max_diff_lines_per_file]"));
        assert!(snap
            .scope
            .truncated
            .iter()
            .any(|n| n.path == "src/a.rs" && n.reason == "max_diff_lines_per_file"));
    }

    #[test]
    fn max_total_bytes_omits_remaining() {
        let diff = indoc! {r#"
            diff --git a/a.txt b/a.txt
            index 111..222 100644
            --- a/a.txt
            +++ b/a.txt
            @@
            -old
            +new
            diff --git a/b.txt b/b.txt
            index 111..222 100644
            --- a/b.txt
            +++ b/b.txt
            @@
            -x
            +y
        "#};
        let files = vec![cf("a.txt", "modified", 1, 1), cf("b.txt", "modified", 1, 1)];
        let budgets = DiffBudgets {
            max_files: 10,
            max_diff_lines_per_file: 100,
            max_total_diff_bytes: 20, // 强制触发
        };
        let snap = build_snapshot(&files, diff, &[], budgets).expect("snap");
        assert!(snap.scope.omitted.iter().any(|n| n.reason == "max_total_diff_bytes"));
        assert!(snap.diff.len() <= 20);
    }
}
