use std::{
    io::{self, Read, Write},
    time::Duration,
};

use reqwest::blocking::{Client, Response};
use serde::Deserialize;
use tempfile::NamedTempFile;
use tracing::{debug, warn};
use url::Url;

use crate::{config::GiteaConfig, Error, Result};

#[derive(Debug, Clone)]
pub struct GiteaClient {
    base_url: Url,
    http: Client,
    token: Option<String>,
    max_retries: u32,
}

impl GiteaClient {
    pub fn new(cfg: &GiteaConfig, pr_api_base_url: &str) -> Result<Self> {
        let base = if cfg.api_base_url.is_empty() {
            pr_api_base_url
        } else {
            cfg.api_base_url.as_str()
        };
        let base_url = {
            let mut s = base.trim_end_matches('/').to_string();
            s.push('/');
            Url::parse(&s)?
        };

        let mut builder = Client::builder().timeout(Duration::from_secs(cfg.timeout_seconds));
        if cfg.insecure_skip_tls_verify {
            builder = builder.danger_accept_invalid_certs(true);
        }

        let http = builder.build()?;
        let token = std::env::var("GITEA_TOKEN").ok();

        Ok(Self {
            base_url,
            http,
            token,
            max_retries: cfg.max_retries,
        })
    }

    pub fn get_pull_request(&self, owner: &str, repo: &str, index: u64) -> Result<PullRequest> {
        let url = self.endpoint(&format!("/repos/{owner}/{repo}/pulls/{index}"))?;
        self.get_json_with_retry(url)
    }

    pub fn get_pull_files(&self, owner: &str, repo: &str, index: u64) -> Result<Vec<ChangedFile>> {
        let mut all = Vec::new();
        let mut page = 1u32;
        let limit = 100u32;

        loop {
            let url = self.endpoint(&format!("/repos/{owner}/{repo}/pulls/{index}/files"))?;
            let resp = self.get_with_retry(url, |rb| {
                Ok(rb.query(&[("page", page), ("limit", limit)]))
            })?;
            let has_more = header_true(&resp, "X-HasMore");
            let mut page_items: Vec<ChangedFile> = resp.json().map_err(Error::Http)?;
            all.append(&mut page_items);

            if !has_more {
                break;
            }
            page = page.saturating_add(1);
        }

        Ok(all)
    }

    pub fn download_pull_patch_or_diff(
        &self,
        owner: &str,
        repo: &str,
        index: u64,
        max_bytes: usize,
    ) -> Result<Option<DownloadedDiff>> {
        match self.download_pull_diff_internal(owner, repo, index, DiffType::Patch, true, max_bytes) {
            Ok(d) => return Ok(Some(d)),
            Err(e) => warn!("下载 patch 失败，尝试 diff 兜底：{e}"),
        }

        match self.download_pull_diff_internal(owner, repo, index, DiffType::Diff, false, max_bytes) {
            Ok(d) => Ok(Some(d)),
            Err(e) => {
                warn!("下载 diff 也失败：{e}");
                Ok(None)
            }
        }
    }

    fn download_pull_diff_internal(
        &self,
        owner: &str,
        repo: &str,
        index: u64,
        diff_type: DiffType,
        binary: bool,
        max_bytes: usize,
    ) -> Result<DownloadedDiff> {
        let url = self.endpoint(&format!(
            "/repos/{owner}/{repo}/pulls/{index}.{}",
            diff_type.as_str()
        ))?;

        let resp = self.get_with_retry(url, |rb| Ok(rb.query(&[("binary", binary)])))?;
        let mut file = NamedTempFile::new()?;
        let (bytes, truncated) = copy_to_limit(resp, &mut file, max_bytes)?;

        Ok(DownloadedDiff {
            diff_type,
            file,
            bytes,
            truncated,
        })
    }

    fn endpoint(&self, path: &str) -> Result<Url> {
        self.base_url
            .join(path.trim_start_matches('/'))
            .map_err(Error::Url)
    }

    fn get_json_with_retry<T: for<'de> Deserialize<'de>>(&self, url: Url) -> Result<T> {
        let resp = self.get_with_retry(url, |rb| Ok(rb))?;
        resp.json().map_err(Error::Http)
    }

    fn get_with_retry(
        &self,
        url: Url,
        apply: impl Fn(reqwest::blocking::RequestBuilder) -> Result<reqwest::blocking::RequestBuilder>,
    ) -> Result<Response> {
        let mut attempt = 0u32;
        let mut last_err: Option<Error> = None;

        loop {
            let mut rb = self.http.get(url.clone());
            if let Some(token) = &self.token {
                rb = rb.header("Authorization", format!("token {token}"));
            }
            rb = apply(rb)?;

            match rb.send() {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        return Ok(resp);
                    }

                    if self.token.is_none() && (status.as_u16() == 401 || status.as_u16() == 403) {
                        return Err(Error::MissingGiteaToken);
                    }

                    let body = read_body_snippet(resp, 4096).unwrap_or_else(|_| "<body 读取失败>".into());
                    let err = Error::Gitea(format!("HTTP {}: {}", status.as_u16(), body));
                    if should_retry_status(status.as_u16()) && attempt < self.max_retries {
                        let delay = backoff_delay(attempt);
                        warn!("Gitea 请求失败，{delay:?} 后重试（attempt={attempt}）：{err}");
                        std::thread::sleep(delay);
                        attempt += 1;
                        last_err = Some(err);
                        continue;
                    }
                    return Err(err);
                }
                Err(e) => {
                    let err = Error::Http(e);
                    if attempt < self.max_retries {
                        let delay = backoff_delay(attempt);
                        warn!("Gitea 网络错误，{delay:?} 后重试（attempt={attempt}）：{err}");
                        std::thread::sleep(delay);
                        attempt += 1;
                        last_err = Some(err);
                        continue;
                    }
                    return Err(last_err.unwrap_or(err));
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffType {
    Patch,
    Diff,
}

impl DiffType {
    pub fn as_str(self) -> &'static str {
        match self {
            DiffType::Patch => "patch",
            DiffType::Diff => "diff",
        }
    }
}

#[derive(Debug)]
pub struct DownloadedDiff {
    pub diff_type: DiffType,
    pub file: NamedTempFile,
    pub bytes: u64,
    pub truncated: bool,
}

impl DownloadedDiff {
    pub fn read_to_string_limited(&self, max_bytes: usize) -> Result<(String, bool)> {
        let mut f = std::fs::File::open(self.file.path())?;
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let mut buf = Vec::new();
        buf.reserve(max_bytes.min(64 * 1024));

        let mut limited = (&mut f).take(max_bytes as u64);
        limited.read_to_end(&mut buf)?;
        let truncated = len > buf.len() as u64;
        let text = String::from_utf8_lossy(&buf).into_owned();
        Ok((text, truncated))
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct PullRequest {
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub base: PrBranchInfo,
    pub head: PrBranchInfo,
    #[serde(default)]
    pub additions: i64,
    #[serde(default)]
    pub deletions: i64,
    #[serde(default)]
    pub changed_files: i64,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub merged: bool,
    #[serde(default)]
    pub number: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PrBranchInfo {
    pub sha: String,
    #[serde(default)]
    pub r#ref: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChangedFile {
    pub filename: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub additions: i64,
    #[serde(default)]
    pub deletions: i64,
    #[serde(default)]
    pub previous_filename: Option<String>,
}

fn should_retry_status(status: u16) -> bool {
    status == 429 || (500..600).contains(&status)
}

fn backoff_delay(attempt: u32) -> Duration {
    let base_ms = 200u64;
    let max_ms = 2_000u64;
    let exp = 1u64 << attempt.min(10);
    let without_jitter = (base_ms.saturating_mul(exp)).min(max_ms);
    let jitter = fastrand::u64(0..100);
    Duration::from_millis(without_jitter + jitter)
}

fn header_true(resp: &Response, name: &str) -> bool {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

fn read_body_snippet(resp: Response, max_bytes: usize) -> io::Result<String> {
    let mut reader = resp.take(max_bytes as u64);
    let mut out = Vec::with_capacity(max_bytes.min(4096));
    reader.read_to_end(&mut out)?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

fn copy_to_limit(mut resp: Response, out: &mut NamedTempFile, max_bytes: usize) -> Result<(u64, bool)> {
    let mut buf = [0u8; 16 * 1024];
    let mut written = 0u64;
    let mut truncated = false;

    loop {
        let n = resp.read(&mut buf).map_err(Error::Io)?;
        if n == 0 {
            break;
        }

        let remaining = max_bytes.saturating_sub(written as usize);
        if remaining == 0 {
            truncated = true;
            debug!("diff 体量超过上限，停止下载：max_bytes={max_bytes}");
            break;
        }

        let to_write = n.min(remaining);
        out.write_all(&buf[..to_write]).map_err(Error::Io)?;
        written += to_write as u64;

        if to_write < n {
            truncated = true;
            debug!("diff 体量超过上限，停止下载：max_bytes={max_bytes}");
            break;
        }
    }

    out.flush().map_err(Error::Io)?;
    Ok((written, truncated))
}
