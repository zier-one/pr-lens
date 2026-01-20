use std::{
    fs::OpenOptions,
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use tracing_subscriber::EnvFilter;

use crate::{Error, Result};

pub fn init(verbose: bool, log_file: Option<&Path>) -> Result<()> {
    let filter = if verbose {
        EnvFilter::new("debug")
    } else {
        EnvFilter::new("info")
    };

    match log_file {
        Some(path) => init_file_logger(filter, path),
        None => init_stderr_logger(filter),
    }
}

fn init_stderr_logger(filter: EnvFilter) -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_writer(io::stderr)
        .init();
    Ok(())
}

fn init_file_logger(filter: EnvFilter, log_file: &Path) -> Result<()> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_file)
        .map_err(|e| Error::Config(format!("无法打开日志文件 {}: {e}", log_file.display())))?;

    let file = Arc::new(file);
    let writer = move || {
        file.try_clone()
            .expect("log file should be cloneable")
    };

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_writer(writer)
        .init();
    Ok(())
}

pub fn anonymous_workdir_hint(path: &Path) -> PathBuf {
    if path.is_absolute() {
        PathBuf::from("<worktree>")
    } else {
        path.to_path_buf()
    }
}

