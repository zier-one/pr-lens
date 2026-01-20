use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use time::{format_description, OffsetDateTime};

use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct OutputPack {
    pub dir: PathBuf,
    pub review_opinions: PathBuf,
    pub review_guide: PathBuf,
    pub context: PathBuf,
}

pub fn create_pack_dir(output_root: &Path, owner: &str, repo: &str, index: u64) -> Result<OutputPack> {
    if output_root.exists() && !output_root.is_dir() {
        return Err(Error::InvalidOutputDir(output_root.to_path_buf()));
    }
    fs::create_dir_all(output_root)?;

    let ts = format_timestamp()?;
    let base = format!("pr-{index}-{owner}-{repo}-{ts}");
    let dir = unique_dir(output_root, &base)?;
    fs::create_dir_all(&dir)?;

    Ok(OutputPack {
        dir: dir.clone(),
        review_opinions: dir.join("review_opinions.md"),
        review_guide: dir.join("review_guide.md"),
        context: dir.join("context.md"),
    })
}

pub fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| Error::Io(io::Error::new(io::ErrorKind::InvalidInput, "missing parent dir")))?;
    fs::create_dir_all(parent)?;

    let tmp = parent.join(format!(
        ".{}.tmp-{}-{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file"),
        std::process::id(),
        fastrand::u64(..),
    ));

    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
    }

    fs::rename(&tmp, path)?;
    Ok(())
}

fn format_timestamp() -> Result<String> {
    let now = OffsetDateTime::now_utc();
    let fmt = format_description::parse("[year][month][day]-[hour][minute][second]")?;
    Ok(now.format(&fmt)?)
}

fn unique_dir(root: &Path, base: &str) -> Result<PathBuf> {
    let mut candidate = root.join(base);
    if !candidate.exists() {
        return Ok(candidate);
    }
    for _ in 0..100 {
        candidate = root.join(format!("{base}-{}", fastrand::u64(..)));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(Error::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "无法生成唯一输出目录",
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    use tempfile::TempDir;

    #[test]
    fn write_atomic_creates_file() {
        let dir = TempDir::new().expect("tmp");
        let file = dir.path().join("a.md");
        write_atomic(&file, "hello").expect("write");
        let got = fs::read_to_string(&file).expect("read");
        assert_eq!(got, "hello");
    }
}
