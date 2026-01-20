use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub gitea: GiteaConfig,
    pub codex: CodexConfig,
    pub prompts: PromptsConfig,
    pub filters: FiltersConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            gitea: GiteaConfig::default(),
            codex: CodexConfig::default(),
            prompts: PromptsConfig::default(),
            filters: FiltersConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct GiteaConfig {
    pub api_base_url: String,
    pub insecure_skip_tls_verify: bool,
    pub timeout_seconds: u64,
    pub max_retries: u32,
}

impl Default for GiteaConfig {
    fn default() -> Self {
        Self {
            api_base_url: String::new(),
            insecure_skip_tls_verify: false,
            timeout_seconds: 30,
            max_retries: 3,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct CodexConfig {
    pub bin: String,
    pub timeout_seconds: u64,
    pub extra_args: Vec<String>,
}

impl Default for CodexConfig {
    fn default() -> Self {
        Self {
            bin: "codex".to_string(),
            timeout_seconds: 10800,
            extra_args: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct PromptsConfig {
    pub review_opinions_path: String,
    pub review_guide_path: String,
}

impl Default for PromptsConfig {
    fn default() -> Self {
        Self {
            review_opinions_path: String::new(),
            review_guide_path: String::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct FiltersConfig {
    pub ignore_globs: Vec<String>,
    pub max_diff_lines_per_file: usize,
    pub max_total_diff_bytes: usize,
}

impl Default for FiltersConfig {
    fn default() -> Self {
        Self {
            ignore_globs: vec![
                "vendor/**".to_string(),
                "dist/**".to_string(),
                "**/*.min.*".to_string(),
                ".git/**".to_string(),
                ".env*".to_string(),
                "**/*.pem".to_string(),
                "**/*.key".to_string(),
                "Cargo.lock".to_string(),
                "package-lock.json".to_string(),
                "pnpm-lock.yaml".to_string(),
                "yarn.lock".to_string(),
            ],
            max_diff_lines_per_file: 800,
            max_total_diff_bytes: 800_000,
        }
    }
}

pub fn load(cli_path: Option<&Path>) -> Result<Config> {
    let config_path = if let Some(path) = cli_path {
        Some(path.to_path_buf())
    } else {
        discover_default_config()
    };

    let Some(path) = config_path else {
        return Ok(Config::default());
    };

    let raw = fs::read_to_string(&path).map_err(|e| Error::Config(format!("{}: {}", path.display(), e)))?;
    let cfg: Config = toml::from_str(&raw)?;
    Ok(cfg)
}

fn discover_default_config() -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("./prlens.toml"), PathBuf::from("./.prlens.toml")];
    if let Some(home) = home_config_path() {
        candidates.push(home);
    }

    for path in candidates.into_iter() {
        if path.exists() {
            return Some(path);
        }
    }
    None
}

fn home_config_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".config/prlens/prlens.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    use tempfile::TempDir;

    #[test]
    fn default_config_roundtrip_toml() {
        let cfg = Config::default();
        let s = toml::to_string(&cfg).expect("serialize");
        let parsed: Config = toml::from_str(&s).expect("deserialize");
        assert_eq!(parsed.filters.max_total_diff_bytes, 800_000);
        assert_eq!(parsed.gitea.timeout_seconds, 30);
        assert_eq!(parsed.codex.bin, "codex");
    }

    #[test]
    fn load_from_explicit_path() {
        let dir = TempDir::new().expect("tmp");
        let path = dir.path().join("prlens.toml");
        fs::write(
            &path,
            r#"
                [gitea]
                timeout_seconds = 10

                [codex]
                bin = "codex-x"
            "#,
        )
        .expect("write");

        let cfg = load(Some(&path)).expect("load");
        assert_eq!(cfg.gitea.timeout_seconds, 10);
        assert_eq!(cfg.codex.bin, "codex-x");
    }
}
