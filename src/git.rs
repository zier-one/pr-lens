use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use tracing::{debug, warn};

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRepo {
    pub host: String,
    pub owner: String,
    pub repo: String,
}

pub fn repo_root(cwd: &Path) -> Result<PathBuf> {
    let out = git(cwd, ["rev-parse", "--show-toplevel"])?;
    let root = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if root.is_empty() {
        return Err(Error::NotAGitRepo);
    }
    Ok(PathBuf::from(root))
}

pub fn origin_remote(cwd: &Path) -> Result<String> {
    let out = git(cwd, ["remote", "get-url", "origin"])?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn parse_remote_repo(url: &str) -> Result<RemoteRepo> {
    if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("ssh://") {
        return parse_remote_url_like(url);
    }
    if let Some(repo) = parse_scp_like(url) {
        return Ok(repo);
    }
    Err(Error::Git(format!("无法解析 remote URL：{url}")))
}

fn parse_remote_url_like(url: &str) -> Result<RemoteRepo> {
    let u = url::Url::parse(url).map_err(Error::Url)?;
    let host = u
        .host_str()
        .ok_or_else(|| Error::Git(format!("remote URL 缺少 host：{url}")))?
        .to_string();

    let segments: Vec<&str> = u
        .path_segments()
        .ok_or_else(|| Error::Git(format!("remote URL path 解析失败：{url}")))?
        .filter(|s| !s.is_empty())
        .collect();
    let (owner, repo) = last_owner_repo(&segments).ok_or_else(|| {
        Error::Git(format!("remote URL path 不符合 owner/repo：{url}"))
    })?;

    Ok(RemoteRepo { host, owner, repo })
}

fn parse_scp_like(url: &str) -> Option<RemoteRepo> {
    // 兼容：git@host:owner/repo.git
    let (left, right) = url.split_once(':')?;
    let host = left.split_once('@').map(|(_, h)| h).unwrap_or(left);

    let segments: Vec<&str> = right.split('/').filter(|s| !s.is_empty()).collect();
    let (owner, repo) = last_owner_repo(&segments)?;
    Some(RemoteRepo {
        host: host.to_string(),
        owner,
        repo,
    })
}

fn last_owner_repo(segments: &[&str]) -> Option<(String, String)> {
    if segments.len() < 2 {
        return None;
    }
    let owner = segments[segments.len() - 2].to_string();
    let mut repo = segments[segments.len() - 1].to_string();
    if let Some(stripped) = repo.strip_suffix(".git") {
        repo = stripped.to_string();
    }
    Some((owner, repo))
}

pub fn validate_repo_matches_pr(repo_root: &Path, pr_host: &str, pr_owner: &str, pr_repo: &str) -> Result<()> {
    let origin = origin_remote(repo_root)?;
    let remote = parse_remote_repo(&origin)?;
    if remote.host != pr_host || remote.owner != pr_owner || remote.repo != pr_repo {
        return Err(Error::RepoMismatch {
            expected: format!("{pr_host}/{pr_owner}/{pr_repo}"),
            actual: format!("{}/{}/{}", remote.host, remote.owner, remote.repo),
        });
    }
    Ok(())
}

/// 判断某个 commit SHA 是否在本地对象库中可用（不触发网络 fetch）。
pub fn commit_exists(repo_root: &Path, sha: &str) -> Result<bool> {
    let spec = format!("{sha}^{{commit}}");
    let out = Command::new("git")
        .current_dir(repo_root)
        .args(["cat-file", "-e"])
        .arg(spec)
        .output()?;
    Ok(out.status.success())
}

/// 计算两个 commit 的 merge-base（要求两侧 commit 都已在本地存在）。
pub fn merge_base(repo_root: &Path, a: &str, b: &str) -> Result<String> {
    let out = git(repo_root, ["merge-base", a, b])?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// 生成 three-dot diff：等价于 `git diff <merge-base(base, head)>..<head>`。
pub fn diff_three_dot(repo_root: &Path, base_sha: &str, head_sha: &str) -> Result<String> {
    let range = format!("{base_sha}...{head_sha}");
    let out = git(repo_root, ["-c", "color.ui=false", "diff", &range])?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub struct TempWorktree {
    repo_root: PathBuf,
    path: PathBuf,
    removed: bool,
}

impl TempWorktree {
    pub fn add_detached(repo_root: &Path, path: PathBuf, base_sha: &str) -> Result<Self> {
        if path.exists() {
            return Err(Error::Git(format!(
                "临时 worktree 目录已存在：{}",
                path.display()
            )));
        }

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let out = Command::new("git")
            .current_dir(repo_root)
            .args(["worktree", "add", "--detach"])
            .arg(&path)
            .arg(base_sha)
            .output()?;
        if !out.status.success() {
            return Err(Error::Git(String::from_utf8_lossy(&out.stderr).trim().to_string()));
        }

        Ok(Self {
            repo_root: repo_root.to_path_buf(),
            path,
            removed: false,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn apply_patch(&self, patch_path: &Path) -> Result<()> {
        let out = Command::new("git")
            .current_dir(self.path())
            // `--3way` 提升在基线发生漂移时的成功率；失败时仍会返回非 0。
            .args(["apply", "--whitespace=nowarn", "--3way"])
            .arg(patch_path)
            .output()?;
        if !out.status.success() {
            return Err(Error::Git(String::from_utf8_lossy(&out.stderr).trim().to_string()));
        }
        Ok(())
    }

    pub fn diff(&self) -> Result<String> {
        // `git apply --3way` 可能会把改动写入 index；用 `diff HEAD` 同时覆盖 staged/unstaged。
        let out = git(self.path(), ["-c", "color.ui=false", "diff", "HEAD"])?;
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn remove(mut self) -> Result<()> {
        self.try_remove()?;
        Ok(())
    }

    fn try_remove(&mut self) -> Result<()> {
        if self.removed {
            return Ok(());
        }
        debug!("清理 worktree：{}", self.path.display());
        let _ = Command::new("git")
            .current_dir(&self.repo_root)
            .args(["worktree", "remove", "--force"])
            .arg(&self.path)
            .output();
        self.removed = true;
        Ok(())
    }
}

impl Drop for TempWorktree {
    fn drop(&mut self) {
        if self.removed {
            return;
        }
        if let Err(e) = self.try_remove() {
            warn!("清理临时 worktree 失败：{e}");
        }
    }
}

fn git<I, S>(cwd: &Path, args: I) -> Result<Output>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut cmd = Command::new("git");
    cmd.current_dir(cwd);
    cmd.args(args);
    let out = cmd.output()?;
    if out.status.success() {
        return Ok(out);
    }

    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if stderr.contains("not a git repository") {
        return Err(Error::NotAGitRepo);
    }
    Err(Error::Git(stderr))
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn parse_remote_variants() {
        let r = parse_remote_repo("https://gitea.example.com/owner/repo.git").expect("parse");
        assert_eq!(r.host, "gitea.example.com");
        assert_eq!(r.owner, "owner");
        assert_eq!(r.repo, "repo");

        let r = parse_remote_repo("ssh://git@gitea.example.com/prefix/owner/repo").expect("parse");
        assert_eq!(r.host, "gitea.example.com");
        assert_eq!(r.owner, "owner");
        assert_eq!(r.repo, "repo");

        let r = parse_remote_repo("git@gitea.example.com:owner/repo.git").expect("parse");
        assert_eq!(r.host, "gitea.example.com");
        assert_eq!(r.owner, "owner");
        assert_eq!(r.repo, "repo");
    }

    #[test]
    fn worktree_apply_and_diff() {
        let dir = TempDir::new().expect("tmp");
        let repo = dir.path().join("repo");
        fs::create_dir_all(&repo).expect("mkdir");

        run_git(&repo, ["init"]);
        run_git(&repo, ["config", "user.email", "test@example.com"]);
        run_git(&repo, ["config", "user.name", "test"]);

        fs::write(repo.join("a.txt"), "old\n").expect("write");
        run_git(&repo, ["add", "."]);
        run_git(&repo, ["commit", "-m", "base"]);
        let base = run_git_out(&repo, ["rev-parse", "HEAD"]).trim().to_string();

        fs::write(repo.join("a.txt"), "new\n").expect("write");
        run_git(&repo, ["add", "."]);
        run_git(&repo, ["commit", "-m", "change"]);
        let head = run_git_out(&repo, ["rev-parse", "HEAD"]).trim().to_string();

        let patch = run_git_out(&repo, ["diff", &format!("{base}..{head}")]);
        let patch_file = dir.path().join("pr.patch");
        fs::write(&patch_file, patch).expect("write patch");

        let worktree_dir = dir.path().join("worktree");
        let wt = TempWorktree::add_detached(&repo, worktree_dir.clone(), &base).expect("add");
        wt.apply_patch(&patch_file).expect("apply");
        let got = wt.diff().expect("diff");
        assert!(got.contains("diff --git a/a.txt b/a.txt"));
        assert!(got.contains("-old"));
        assert!(got.contains("+new"));

        wt.remove().expect("remove");
        assert!(!worktree_dir.exists());
    }

    #[test]
    fn commit_exists_true_and_false() {
        let dir = TempDir::new().expect("tmp");
        let repo = dir.path().join("repo");
        fs::create_dir_all(&repo).expect("mkdir");

        run_git(&repo, ["init"]);
        run_git(&repo, ["config", "user.email", "test@example.com"]);
        run_git(&repo, ["config", "user.name", "test"]);

        fs::write(repo.join("a.txt"), "v1\n").expect("write");
        run_git(&repo, ["add", "."]);
        run_git(&repo, ["commit", "-m", "c1"]);
        let c1 = run_git_out(&repo, ["rev-parse", "HEAD"]).trim().to_string();

        assert!(commit_exists(&repo, &c1).expect("exists"));
        assert!(!commit_exists(&repo, "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef").expect("missing"));
    }

    #[test]
    fn diff_three_dot_uses_merge_base() {
        let dir = TempDir::new().expect("tmp");
        let repo = dir.path().join("repo");
        fs::create_dir_all(&repo).expect("mkdir");

        run_git(&repo, ["init"]);
        run_git(&repo, ["config", "user.email", "test@example.com"]);
        run_git(&repo, ["config", "user.name", "test"]);

        // A: merge base
        fs::write(repo.join("a.txt"), "base\n").expect("write");
        run_git(&repo, ["add", "."]);
        run_git(&repo, ["commit", "-m", "A"]);
        let a = run_git_out(&repo, ["rev-parse", "HEAD"]).trim().to_string();

        // branch head B
        run_git(&repo, ["checkout", "-b", "feature"]);
        fs::write(repo.join("a.txt"), "feature\n").expect("write");
        run_git(&repo, ["add", "."]);
        run_git(&repo, ["commit", "-m", "B"]);
        let b = run_git_out(&repo, ["rev-parse", "HEAD"]).trim().to_string();

        // base head C (advance main)
        // `git checkout -` 回到创建 feature 前的分支，避免依赖默认分支名（master/main）。
        run_git(&repo, ["checkout", "-"]);
        fs::write(repo.join("b.txt"), "main\n").expect("write");
        run_git(&repo, ["add", "."]);
        run_git(&repo, ["commit", "-m", "C"]);
        let c = run_git_out(&repo, ["rev-parse", "HEAD"]).trim().to_string();

        let mb = merge_base(&repo, &c, &b).expect("merge-base");
        assert_eq!(mb, a);

        let d = diff_three_dot(&repo, &c, &b).expect("diff");
        assert!(d.contains("diff --git a/a.txt b/a.txt"));
        assert!(d.contains("-base"));
        assert!(d.contains("+feature"));
        // three-dot diff 不应包含 main 分支新增的 b.txt
        assert!(!d.contains("diff --git a/b.txt b/b.txt"));
    }

    fn run_git<const N: usize>(cwd: &Path, args: [&str; N]) {
        let out = Command::new("git")
            .current_dir(cwd)
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn run_git_out<const N: usize>(cwd: &Path, args: [&str; N]) -> String {
        let out = Command::new("git")
            .current_dir(cwd)
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}
