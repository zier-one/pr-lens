use std::path::PathBuf;

use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("无效的 PR URL：{0}")]
    InvalidPrUrl(String),

    #[error("当前目录不在 Git 仓库中")]
    NotAGitRepo,

    #[error("本地仓库与 PR 仓库不一致：期望 {expected}，实际 {actual}")]
    RepoMismatch { expected: String, actual: String },

    #[error("缺少环境变量 GITEA_TOKEN，且匿名访问失败（可能为私有仓库）")]
    MissingGiteaToken,

    #[error("读取配置失败：{0}")]
    Config(String),

    #[error("请求 Gitea API 失败：{0}")]
    Gitea(String),

    #[error("Git 命令失败：{0}")]
    Git(String),

    #[error("Codex CLI 调用失败：{0}")]
    Codex(String),

    #[error("I/O 失败：{0}")]
    Io(#[from] std::io::Error),

    #[error("HTTP 失败：{0}")]
    Http(#[from] reqwest::Error),

    #[error("URL 解析失败：{0}")]
    Url(#[from] url::ParseError),

    #[error("时间格式化失败：{0}")]
    Time(#[from] time::error::Format),

    #[error("时间格式描述解析失败：{0}")]
    TimeFormatDescription(#[from] time::error::InvalidFormatDescription),

    #[error("Glob 解析失败：{0}")]
    Glob(#[from] globset::Error),

    #[error("TOML 解析失败：{0}")]
    Toml(#[from] toml::de::Error),

    #[error("TOML 序列化失败：{0}")]
    TomlSer(#[from] toml::ser::Error),

    #[error("输出目录无效：{0}")]
    InvalidOutputDir(PathBuf),
}
