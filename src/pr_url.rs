use url::Url;

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrUrl {
    pub scheme: String,
    pub host: String,
    pub prefix: String,
    pub owner: String,
    pub repo: String,
    pub index: u64,
    pub api_base_url: String,
}

pub fn parse(input: &str) -> Result<PrUrl> {
    let url = Url::parse(input)?;
    let scheme = url.scheme().to_string();

    let host = url
        .host_str()
        .ok_or_else(|| Error::InvalidPrUrl("URL 缺少 host".to_string()))?
        .to_string();

    let port = url.port();
    let origin = match port {
        Some(p) => format!("{scheme}://{host}:{p}"),
        None => format!("{scheme}://{host}"),
    };

    let segments: Vec<&str> = url
        .path_segments()
        .ok_or_else(|| Error::InvalidPrUrl("URL path 解析失败".to_string()))?
        .filter(|s| !s.is_empty())
        .collect();

    let pulls_pos = segments
        .iter()
        .position(|s| *s == "pulls")
        .ok_or_else(|| Error::InvalidPrUrl("URL path 不包含 pulls 段".to_string()))?;

    if pulls_pos < 2 {
        return Err(Error::InvalidPrUrl(
            "URL path 结构不符合 .../owner/repo/pulls/index".to_string(),
        ));
    }

    let owner = segments[pulls_pos - 2].to_string();
    let repo = segments[pulls_pos - 1].to_string();
    let index_raw = segments
        .get(pulls_pos + 1)
        .ok_or_else(|| Error::InvalidPrUrl("URL pulls 后缺少 index".to_string()))?;
    let index: u64 = index_raw.parse().map_err(|_| {
        Error::InvalidPrUrl(format!(
            "URL pulls/index 无法解析为整数：{index_raw}"
        ))
    })?;

    let prefix = if pulls_pos > 2 {
        segments[..pulls_pos - 2].join("/")
    } else {
        String::new()
    };

    let api_base_url = if prefix.is_empty() {
        format!("{origin}/api/v1")
    } else {
        format!("{origin}/{prefix}/api/v1")
    };

    Ok(PrUrl {
        scheme,
        host,
        prefix,
        owner,
        repo,
        index,
        api_base_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_simple_pr_url() {
        let pr = parse("https://gitea.example.com/owner/repo/pulls/123").expect("parse");
        assert_eq!(pr.owner, "owner");
        assert_eq!(pr.repo, "repo");
        assert_eq!(pr.index, 123);
        assert_eq!(pr.prefix, "");
        assert_eq!(pr.api_base_url, "https://gitea.example.com/api/v1");
    }

    #[test]
    fn parse_prefixed_pr_url() {
        let pr =
            parse("https://gitea.example.com/gitea/owner/repo/pulls/123/files").expect("parse");
        assert_eq!(pr.owner, "owner");
        assert_eq!(pr.repo, "repo");
        assert_eq!(pr.index, 123);
        assert_eq!(pr.prefix, "gitea");
        assert_eq!(pr.api_base_url, "https://gitea.example.com/gitea/api/v1");
    }

    #[test]
    fn parse_with_port() {
        let pr = parse("http://localhost:3000/owner/repo/pulls/9").expect("parse");
        assert_eq!(pr.api_base_url, "http://localhost:3000/api/v1");
    }

    #[test]
    fn reject_missing_pulls() {
        let err = parse("https://gitea.example.com/owner/repo/pull/1")
            .expect_err("should fail");
        let msg = err.to_string();
        assert!(msg.contains("pulls"));
    }
}

